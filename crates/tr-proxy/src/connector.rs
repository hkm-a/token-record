//! 上游出站连接器：
//! - 配置了上游代理（系统代理 / `--upstream`）时，先向它发 `CONNECT host:port` 建立隧道，
//!   再在其上做 TLS 握手（目标仍是真实 API 域名，端到端证书校验不受代理影响）；
//! - 上游代理连不上或超时，自动改为直连，保证不影响正常网络；
//! - ALPN 只协商 `http/1.1`（hudsucker 内部客户端只发 HTTP/1.1）。

use hudsucker::hyper::Uri;
use hudsucker::hyper_util::client::legacy::connect::{Connected, Connection};
use hudsucker::hyper_util::rt::TokioIo;
use hudsucker::rustls::pki_types::ServerName;
use hudsucker::rustls::{ClientConfig, RootCertStore};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tower_service::Service;

const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(8);
const DIRECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONNECT_RESPONSE: usize = 16 * 1024;

#[derive(Clone)]
pub struct UpstreamConnector {
    upstream: Option<String>,
    tls: tokio_rustls::TlsConnector,
}

impl UpstreamConnector {
    /// `upstream`: 形如 `127.0.0.1:7890`；`None` 表示直连。
    pub fn new(upstream: Option<String>) -> Self {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = hudsucker::rustls::crypto::aws_lc_rs::default_provider();
        let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("rustls 默认协议版本可用")
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config));
        Self { upstream, tls }
    }

    pub fn upstream(&self) -> Option<&str> {
        self.upstream.as_deref()
    }

    async fn connect(&self, uri: Uri) -> io::Result<TokioIo<UpstreamStream>> {
        let host = uri
            .host()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "请求 URI 缺少主机名"))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let is_https = uri.scheme_str() == Some("https");
        let port = uri
            .port_u16()
            .unwrap_or(if is_https { 443 } else { 80 });
        let host = host.trim_end_matches('.').to_ascii_lowercase();

        let tcp = match &self.upstream {
            Some(proxy) => match tokio::time::timeout(
                UPSTREAM_TIMEOUT,
                connect_via_proxy(proxy, &host, port),
            )
            .await
            {
                Ok(Ok(stream)) => stream,
                Ok(Err(e)) => {
                    eprintln!("[trproxy] 上游代理 {proxy} 不可用（{e}），本次直连 {host}:{port}");
                    connect_direct(&host, port).await?
                }
                Err(_) => {
                    eprintln!("[trproxy] 上游代理 {proxy} 连接超时，本次直连 {host}:{port}");
                    connect_direct(&host, port).await?
                }
            },
            None => connect_direct(&host, port).await?,
        };

        let stream = if is_https {
            let server_name = ServerName::try_from(host.clone()).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("无效的 TLS 主机名 {host}: {e}"))
            })?;
            let tls = self.tls.connect(server_name, tcp).await?;
            UpstreamStream::Tls(Box::new(tls))
        } else {
            UpstreamStream::Plain(tcp)
        };

        Ok(TokioIo::new(stream))
    }
}

impl Service<Uri> for UpstreamConnector {
    type Response = TokioIo<UpstreamStream>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let this = self.clone();
        Box::pin(async move { this.connect(uri).await })
    }
}

async fn connect_direct(host: &str, port: u16) -> io::Result<TcpStream> {
    let stream = tokio::time::timeout(DIRECT_TIMEOUT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("连接 {host}:{port} 超时"),
            )
        })??;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn connect_via_proxy(proxy: &str, host: &str, port: u16) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect(proxy).await?;
    let _ = stream.set_nodelay(true);

    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nProxy-Connection: keep-alive\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;

    let mut buf = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "上游代理在 CONNECT 握手期间关闭连接",
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(end) = find_header_end(&buf) {
            let head = String::from_utf8_lossy(&buf[..end]);
            let status_line = head.lines().next().unwrap_or("").trim();
            let ok = status_line
                .split_whitespace()
                .nth(1)
                .is_some_and(|code| code.starts_with('2'));
            if ok {
                return Ok(stream);
            }
            return Err(io::Error::other(format!(
                "上游代理拒绝 CONNECT {target}: {status_line}"
            )));
        }
        if buf.len() > MAX_CONNECT_RESPONSE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "上游代理 CONNECT 响应头过长",
            ));
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// 发往上游的连接流：明文 TCP 或 TLS。
pub enum UpstreamStream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl Connection for UpstreamStream {
    fn connected(&self) -> Connected {
        Connected::new()
    }
}

impl AsyncRead for UpstreamStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            UpstreamStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            UpstreamStream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for UpstreamStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            UpstreamStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            UpstreamStream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            UpstreamStream::Plain(s) => Pin::new(s).poll_flush(cx),
            UpstreamStream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            UpstreamStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            UpstreamStream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            UpstreamStream::Plain(s) => Pin::new(s).poll_write_vectored(cx, bufs),
            UpstreamStream::Tls(s) => Pin::new(s.as_mut()).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            UpstreamStream::Plain(s) => s.is_write_vectored(),
            UpstreamStream::Tls(s) => s.is_write_vectored(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_header_end() {
        assert_eq!(find_header_end(b"HTTP/1.1 200 Connection established\r\n\r\nrest"), Some(39));
        assert_eq!(find_header_end(b"HTTP/1.1 200 OK\r\n"), None);
    }
}
