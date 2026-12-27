//! hudsucker 请求/响应处理器：
//! - 在 [`should_intercept_connect`](HttpHandler::should_intercept_connect) /
//!   [`should_intercept_tls`](HttpHandler::should_intercept_tls) 按 host 白名单决定是否解密；
//!   未命中域名由 hudsucker 直接 TCP 隧道放行，不解析内容；
//! - 本机 `GET /proxy.pac` 动态返回 PAC（只把命中的 AI 域名指向本代理，其余保持原代理/直连）；
//! - `handle_request` 按 host + path 判断是否记账，`handle_response` 用 tee 流旁路解析响应体，
//!   字节原样透传，不整段缓存；客户端中途断开时也会在 Drop 里尽量记下已解析的用量。

use crate::recorder::{record_usage, Recorder};
use crate::rules::{split_host_port, Protocol, Rules};
use crate::usage::ResponseParser;
use futures_util::stream::{Stream, StreamExt};
use hudsucker::hyper::body::{Bytes, Frame};
use hudsucker::hyper::header::{HeaderValue, ACCEPT_ENCODING, CONTENT_TYPE};
use hudsucker::hyper::{Method, Request, Response, StatusCode};
use hudsucker::{Body, HttpContext, HttpHandler, RequestOrResponse};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, StreamBody};
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::Instant;

#[derive(Clone)]
pub struct Handler {
    /// 运行时可替换：规则文件热加载时整体换掉 Arc<Rules>。
    rules: Arc<RwLock<Arc<Rules>>>,
    recorder: Arc<Recorder>,
    listen_port: u16,
    upstream: Option<String>,
    bypass: Vec<String>,
    pending: Option<Pending>,
}

#[derive(Clone)]
struct Pending {
    provider: String,
    protocol: Option<Protocol>,
    host: String,
    path: String,
    started: Instant,
    request_id: Option<String>,
}

impl Handler {
    pub fn new(
        rules: Arc<Rules>,
        recorder: Arc<Recorder>,
        listen_port: u16,
        upstream: Option<String>,
        bypass: Vec<String>,
    ) -> Self {
        Self {
            rules: Arc::new(RwLock::new(rules)),
            recorder,
            listen_port,
            upstream,
            bypass,
            pending: None,
        }
    }

    fn current_rules(&self) -> Arc<Rules> {
        Arc::clone(&self.rules.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// 运行时替换规则（热加载）：后续的 CONNECT/TLS 判断、请求解析与 PAC 立即生效。
    pub fn replace_rules(&self, rules: Arc<Rules>) {
        *self.rules.write().unwrap_or_else(|e| e.into_inner()) = rules;
    }

    fn pac_script(&self) -> String {
        self.current_rules()
            .pac_script(self.listen_port, self.upstream.as_deref(), &self.bypass)
    }
}

impl HttpHandler for Handler {
    async fn handle_request(&mut self, _ctx: &HttpContext, req: Request<Body>) -> RequestOrResponse {
        self.process_request(req)
    }

    async fn handle_response(&mut self, _ctx: &HttpContext, res: Response<Body>) -> Response<Body> {
        self.process_response(res)
    }

    async fn handle_error(
        &mut self,
        _ctx: &HttpContext,
        err: hudsucker::hyper_util::client::legacy::Error,
    ) -> Response<Body> {
        eprintln!("[trproxy] 转发失败: {}", error_chain(&err));
        Response::builder()
            .status(StatusCode::BAD_GATEWAY)
            .header(CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Body::from("trproxy: 无法连接上游服务"))
            .expect("构造错误响应")
    }

    async fn should_intercept_connect(&mut self, _ctx: &HttpContext, req: &Request<Body>) -> bool {
        self.intercept_connect(req)
    }

    async fn should_intercept_tls(
        &mut self,
        _ctx: &HttpContext,
        client_hello: tokio_rustls::rustls::server::ClientHello<'_>,
    ) -> bool {
        match client_hello.server_name() {
            Some(name) => self.current_rules().intercepts_host(name),
            None => false,
        }
    }
}

impl Handler {
    fn process_request(&mut self, mut req: Request<Body>) -> RequestOrResponse {
        self.pending = None;

        // CONNECT 只负责建立隧道，真正的请求会在解密后再次进入这里。
        if req.method() == Method::CONNECT {
            return RequestOrResponse::Request(req);
        }

        let host = req
            .uri()
            .host()
            .map(str::to_string)
            .or_else(|| {
                req.headers()
                    .get(hudsucker::hyper::header::HOST)
                    .and_then(|v| v.to_str().ok())
                    .map(|h| split_host_port(h).0.to_string())
            })
            .unwrap_or_default();
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let path = req.uri().path().to_string();

        // 本机控制面：PAC 脚本与健康检查
        let is_local = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
        if is_local && req.method() == Method::GET {
            if path == "/proxy.pac" {
                let pac = self.pac_script();
                return RequestOrResponse::Response(pac_response(pac));
            }
            if path == "/health" {
                return RequestOrResponse::Response(text_response(StatusCode::OK, "ok"));
            }
        }

        let rules = self.current_rules();
        let matched = rules.match_request(&host, &path);
        if debug_logging() && rules.intercepts_host(&host) {
            eprintln!(
                "[trproxy][debug] {} {}{} -> {}",
                req.method(),
                host,
                path,
                matched.as_ref().map(|(r, _)| r.name.as_str()).unwrap_or("pass-through")
            );
        }
        if let Some((rule, protocol)) = matched {
            let request_id = header_str(req.headers(), &["x-request-id", "request-id", "x-ds-trace-id"])
                .map(str::to_string);
            self.pending = Some(Pending {
                provider: rule.name.clone(),
                protocol,
                host,
                path,
                started: Instant::now(),
                request_id,
            });
            // 只记录请求头位置提示；关闭压缩协商保证响应体可解析（不改请求语义）。
            req.headers_mut()
                .insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
        }

        RequestOrResponse::Request(req)
    }

    fn process_response(&mut self, res: Response<Body>) -> Response<Body> {
        let Some(pending) = self.pending.take() else {
            return res;
        };
        let status = res.status();
        if debug_logging() {
            eprintln!(
                "[trproxy][debug] response {} {}{} status={} content-type={:?}",
                pending.provider,
                pending.host,
                pending.path,
                status,
                header_str(res.headers(), &["content-type"])
            );
        }
        if !status.is_success() || status == StatusCode::NO_CONTENT || status == StatusCode::NOT_MODIFIED {
            return res;
        }

        let content_type = header_str(res.headers(), &["content-type"]).map(str::to_string);
        let response_request_id =
            header_str(res.headers(), &["x-request-id", "request-id", "openai-request-id", "x-ds-trace-id"])
                .map(str::to_string);
        let (parts, body) = res.into_parts();
        let parser = ResponseParser::new(pending.protocol, content_type.as_deref());
        let inner: Pin<Box<dyn Stream<Item = Result<Bytes, hudsucker::Error>> + Send>> =
            Box::pin(body.into_data_stream());

        let state = TeeState {
            inner,
            parser: Some(parser),
            pending,
            recorder: Arc::clone(&self.recorder),
            response_request_id,
            preview: Vec::new(),
            seen_bytes: 0,
        };
        let stream = futures_util::stream::unfold(state, |mut st| async move {
            match st.inner.next().await {
                Some(Ok(chunk)) => {
                    if let Some(parser) = st.parser.as_mut() {
                        parser.feed(&chunk);
                    }
                    st.seen_bytes += chunk.len();
                    if debug_logging() && st.preview.len() < 600 {
                        let take = (600 - st.preview.len()).min(chunk.len());
                        st.preview.extend_from_slice(&chunk[..take]);
                    }
                    Some((Ok(Frame::data(chunk)), st))
                }
                Some(Err(err)) => {
                    st.finalize();
                    Some((Err(err), st))
                }
                None => {
                    st.finalize();
                    None
                }
            }
        });

        let body = Body::from(BoxBody::new(StreamBody::new(SyncStream(Box::pin(stream)))));
        Response::from_parts(parts, body)
    }

    fn intercept_connect(&self, req: &Request<Body>) -> bool {
        let host = req
            .uri()
            .authority()
            .map(|a| a.host().to_string())
            .or_else(|| {
                req.uri()
                    .host()
                    .map(|h| split_host_port(h).0.to_string())
            })
            .unwrap_or_default();
        self.current_rules().intercepts_host(&host)
    }
}

/// TRPROXY_DEBUG=1/true/yes 时向 stderr 输出拦截/解析诊断日志。
fn debug_logging() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        matches!(
            std::env::var("TRPROXY_DEBUG").ok().as_deref().map(str::trim),
            Some("1") | Some("true") | Some("yes")
        )
    })
}

struct TeeState {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, hudsucker::Error>> + Send>>,
    parser: Option<ResponseParser>,
    pending: Pending,
    recorder: Arc<Recorder>,
    response_request_id: Option<String>,
    /// 仅调试模式（TRPROXY_DEBUG=1）下保留响应开头，用于排查“有响应但解析不到 usage”。
    preview: Vec<u8>,
    seen_bytes: usize,
}

impl TeeState {
    fn finalize(&mut self) {
        let Some(parser) = self.parser.take() else {
            return;
        };
        let usage = parser.finish();
        if usage.is_none() && debug_logging() {
            let preview: String = String::from_utf8_lossy(&self.preview).chars().take(400).collect();
            eprintln!(
                "[trproxy][debug] 未解析到 usage：{} {}{}（响应 {} 字节）；开头：{}",
                self.pending.provider,
                self.pending.host,
                self.pending.path,
                self.seen_bytes,
                preview.replace('\n', "\\n")
            );
        }
        let Some(usage) = usage else {
            return;
        };
        let request_id = self
            .response_request_id
            .as_deref()
            .or(self.pending.request_id.as_deref());
        let elapsed_ms = self.pending.started.elapsed().as_millis();
        match record_usage(
            &self.recorder,
            &self.pending.provider,
            &self.pending.host,
            &self.pending.path,
            &usage,
            request_id,
        ) {
            Ok(rec) => eprintln!(
                "[trproxy] {} {} in={} out={} cache_w={} cache_r={} model={} cost={:.7} ({} ms)",
                self.pending.provider,
                self.pending.path,
                rec.input,
                rec.output,
                rec.cache_write,
                rec.cache_read,
                rec.model_label,
                rec.cost,
                elapsed_ms
            ),
            Err(e) => eprintln!("[trproxy] 写入用量记录失败: {e}"),
        }
    }
}

impl Drop for TeeState {
    fn drop(&mut self) {
        // 客户端提前断开 / 流被取消时，尽量记下已解析到的部分用量。
        self.finalize();
    }
}

/// 把流包装成 `Sync`，仅用于满足 `BoxBody::new` 的约束（hudsucker::Body::from_stream 也要求 Sync）。
struct SyncStream<S: ?Sized>(Pin<Box<S>>);

// SAFETY: 该流只在单个连接任务内被 `Pin<&mut>` 轮询，从不跨线程共享引用；
// 这里只是绕过 `BoxBody` 对 `Sync` 的静态要求。
unsafe impl<S: ?Sized> Sync for SyncStream<S> {}

impl<S: Stream + ?Sized> Stream for SyncStream<S> {
    type Item = S::Item;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // SAFETY: SyncStream 不提供任何把内部数据移出的方法，且自身被 Pin 在 StreamBody 中。
        let this = unsafe { self.get_unchecked_mut() };
        this.0.as_mut().poll_next(cx)
    }
}

fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut out = err.to_string();
    let mut source = err.source();
    while let Some(e) = source {
        out.push_str(" <- ");
        out.push_str(&e.to_string());
        source = e.source();
    }
    out
}

fn header_str<'a>(
    headers: &'a hudsucker::hyper::HeaderMap,
    names: &[&str],
) -> Option<&'a str> {
    for name in names {
        if let Some(value) = headers.get(*name).and_then(|v| v.to_str().ok()) {
            if !value.trim().is_empty() {
                return Some(value.trim());
            }
        }
    }
    None
}

fn text_response(status: StatusCode, text: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(text))
        .expect("构造文本响应")
}

fn pac_response(pac: String) -> Response<Body> {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/x-ns-proxy-autoconfig")
        .header("cache-control", "no-store")
        .body(Body::from(pac))
        .expect("构造 PAC 响应")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::default_rules;

    fn handler() -> Handler {
        let recorder = Arc::new(Recorder::new(std::env::temp_dir().join("trproxy-handler-test.jsonl")));
        Handler::new(
            Arc::new(default_rules()),
            recorder,
            8787,
            Some("127.0.0.1:7890".to_string()),
            vec!["*zhihu.com".to_string()],
        )
    }

    #[tokio::test]
    async fn connect_interception_follows_host_whitelist() {
        let h = handler();
        let req = |uri: &str| {
            Request::builder()
                .method(Method::CONNECT)
                .uri(uri)
                .body(Body::empty())
                .unwrap()
        };
        assert!(h.intercept_connect(&req("api.anthropic.com:443")));
        assert!(h.intercept_connect(&req("api.openai.com:443")));
        assert!(h.intercept_connect(&req("api.freecode.sh:443")));
        assert!(!h.intercept_connect(&req("example.com:443")));
        assert!(!h.intercept_connect(&req("api.anthropic.com.evil.com:443")));
    }

    #[tokio::test]
    async fn replace_rules_takes_effect_immediately() {
        let h = handler();
        let req = |uri: &str| {
            Request::builder()
                .method(Method::CONNECT)
                .uri(uri)
                .body(Body::empty())
                .unwrap()
        };
        assert!(!h.intercept_connect(&req("api.new-provider.test:443")));
        let mut rules = default_rules();
        rules.providers.push(crate::rules::ProviderRule {
            name: "new-provider".to_string(),
            hosts: vec!["api.new-provider.test".to_string()],
            paths: vec!["/v1/chat/completions".to_string()],
            protocol: None,
        });
        h.replace_rules(Arc::new(rules));
        assert!(h.intercept_connect(&req("api.new-provider.test:443")));
        let pac = h.pac_script();
        assert!(pac.contains("host === \"api.new-provider.test\""));
    }

    #[tokio::test]
    async fn pac_and_health_are_served_locally() {
        let mut h = handler();
        let req = Request::builder()
            .method(Method::GET)
            .uri("http://127.0.0.1:8787/proxy.pac")
            .body(Body::empty())
            .unwrap();
        match h.process_request(req) {
            RequestOrResponse::Response(res) => {
                assert_eq!(res.status(), StatusCode::OK);
                let ct = res.headers().get(CONTENT_TYPE).unwrap().to_str().unwrap().to_string();
                assert!(ct.contains("proxy-autoconfig"));
                let bytes = res.into_body().collect().await.unwrap().to_bytes();
                let text = String::from_utf8(bytes.to_vec()).unwrap();
                assert!(text.contains("PROXY 127.0.0.1:8787; PROXY 127.0.0.1:7890"));
                assert!(text.contains("api.anthropic.com"));
            }
            _ => panic!("PAC 应由本地直接返回"),
        }

        let req = Request::builder()
            .method(Method::GET)
            .uri("/health")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())
            .unwrap();
        match h.process_request(req) {
            RequestOrResponse::Response(res) => assert_eq!(res.status(), StatusCode::OK),
            _ => panic!("health 应由本地直接返回"),
        }
    }

    #[tokio::test]
    async fn non_matching_path_passes_through_without_pending() {
        let mut h = handler();
        let req = Request::builder()
            .method(Method::GET)
            .uri("https://api.anthropic.com/v1/organizations")
            .body(Body::empty())
            .unwrap();
        assert!(matches!(h.process_request(req), RequestOrResponse::Request(_)));
        let res = Response::builder()
            .status(StatusCode::OK)
            .body(Body::from(r#"{"usage":{"prompt_tokens":1,"completion_tokens":1}}"#))
            .unwrap();
        let out = h.process_response(res);
        assert!(h.pending.is_none());
        let bytes = out.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&bytes).contains("prompt_tokens"));
    }

    #[tokio::test]
    async fn response_body_is_teed_and_recorded() {
        let dir = std::env::temp_dir().join(format!("trproxy-handler-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("proxy_usage.jsonl");
        let mut h = Handler::new(
            Arc::new(default_rules()),
            Arc::new(Recorder::new(path.clone())),
            8787,
            None,
            vec![],
        );
        let req = Request::builder()
            .method(Method::POST)
            .uri("https://api.anthropic.com/v1/messages")
            .header("content-type", "application/json")
            .header("accept-encoding", "gzip, br")
            .body(Body::empty())
            .unwrap();
        let req = match h.process_request(req) {
            RequestOrResponse::Request(r) => r,
            _ => panic!("非本地请求应继续转发"),
        };
        assert_eq!(
            req.headers().get(ACCEPT_ENCODING).and_then(|v| v.to_str().ok()),
            Some("identity")
        );

        let raw = b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_t\",\"model\":\"claude-sonnet-4-20250514\",\"usage\":{\"input_tokens\":200,\"cache_read_input_tokens\":50,\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":33}}\n\n";
        let res = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/event-stream")
            .body(Body::from(raw.to_vec()))
            .unwrap();
        let out = h.process_response(res);
        // 透传字节必须完全一致
        let bytes = out.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], &raw[..]);

        let text = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(v["tool"], "provider:anthropic");
        assert_eq!(v["model"], "anthropic/claude-sonnet-4-20250514");
        assert_eq!(v["model_label"], "claude-sonnet-4-20250514");
        assert_eq!(v["input"], 200);
        assert_eq!(v["output"], 33);
        assert_eq!(v["cache_read"], 50);
        assert_eq!(v["dedupe_key"], "network:anthropic:msg_t");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn dropping_stream_early_still_records_parsed_usage() {
        let dir = std::env::temp_dir().join(format!("trproxy-handler-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("proxy_usage.jsonl");
        let mut h = Handler::new(
            Arc::new(default_rules()),
            Arc::new(Recorder::new(path.clone())),
            8787,
            None,
            vec![],
        );
        let req = Request::builder()
            .method(Method::POST)
            .uri("https://api.anthropic.com/v1/messages")
            .body(Body::empty())
            .unwrap();
        let _ = h.process_request(req);

        let raw = "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_cut\",\"model\":\"claude-sonnet-4-20250514\",\"usage\":{\"input_tokens\":77,\"output_tokens\":1}}}\n\n";
        let res = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/event-stream")
            .body(Body::from(raw.to_string()))
            .unwrap();
        let out = h.process_response(res);
        // 只读第一个数据帧后丢弃，模拟客户端中途取消长流
        let mut body = out.into_body();
        let frame = body.frame().await.unwrap().unwrap();
        let chunk = frame.into_data().unwrap();
        assert_eq!(&chunk[..], raw.as_bytes());
        drop(body);
        let text = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(v["input"], 77);
        assert_eq!(v["dedupe_key"], "network:anthropic:msg_cut");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
