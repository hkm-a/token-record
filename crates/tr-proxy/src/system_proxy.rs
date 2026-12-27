//! 系统代理（PAC）与根证书信任的显式管理。
//!
//! 只有用户显式运行 `trproxy install` / `trproxy uninstall` 才会改动：
//! - 当前用户注册表 `HKCU\...\Internet Settings\AutoConfigURL`（PAC 地址）
//! - 当前用户受信任根证书（`certutil -user -addstore Root` / `-delstore`）
//!
//! 原始 AutoConfigURL 会备份到配置目录的 `pac-backup.json`（不覆盖旧的 `proxy-backup.json`），
//! 卸载时据此恢复。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const INTERNET_SETTINGS_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
const BACKUP_FILE: &str = "pac-backup.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PacBackup {
    /// 安装 trproxy 之前用户原本的 AutoConfigURL（None 表示原本没有）
    pub auto_config_url: Option<String>,
    /// 安装时记录的 PAC 地址
    pub pac_url: Option<String>,
    /// 安装时信任的 CA 证书 SHA1
    pub ca_sha1: Option<String>,
    /// 安装时间（Unix 毫秒）
    pub installed_at: Option<i64>,
}

fn backup_path() -> PathBuf {
    crate::config_dir().join(BACKUP_FILE)
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Option<std::process::Output> {
    Command::new(program).args(args).output().ok()
}

fn run_str(program: &str, args: &[&str]) -> Option<std::process::Output> {
    let os: Vec<&std::ffi::OsStr> = args.iter().map(|s| std::ffi::OsStr::new(*s)).collect();
    run(program, &os)
}

/// 解析 `reg query` 的输出：`名称 类型 值`。值内允许空格。
fn parse_reg_query(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 && parts[0].eq_ignore_ascii_case(name) && parts[1].starts_with("REG_") {
            return Some(parts[2..].join(" "));
        }
    }
    None
}

pub fn query_value(name: &str) -> Option<String> {
    let out = run_str("reg", &["query", INTERNET_SETTINGS_KEY, "/v", name])?;
    if !out.status.success() {
        return None;
    }
    parse_reg_query(&String::from_utf8_lossy(&out.stdout), name)
}

pub fn set_value(name: &str, value: &str) -> Result<(), String> {
    let out = run_str(
        "reg",
        &["add", INTERNET_SETTINGS_KEY, "/v", name, "/t", "REG_SZ", "/d", value, "/f"],
    )
    .ok_or_else(|| "无法启动 reg.exe".to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "reg add {name} 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn delete_value(name: &str) -> Result<(), String> {
    let out = run_str("reg", &["delete", INTERNET_SETTINGS_KEY, "/v", name, "/f"])
        .ok_or_else(|| "无法启动 reg.exe".to_string())?;
    if out.status.success() || query_value(name).is_none() {
        Ok(())
    } else {
        Err(format!(
            "reg delete {name} 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[derive(Debug, Clone)]
pub struct SystemProxyState {
    pub proxy_enable: Option<String>,
    pub proxy_server: Option<String>,
    pub proxy_override: Option<String>,
    pub auto_config_url: Option<String>,
}

impl SystemProxyState {
    pub fn read() -> Self {
        Self {
            proxy_enable: query_value("ProxyEnable"),
            proxy_server: query_value("ProxyServer"),
            proxy_override: query_value("ProxyOverride"),
            auto_config_url: query_value("AutoConfigURL"),
        }
    }

    pub fn proxy_enabled(&self) -> bool {
        matches!(self.proxy_enable.as_deref(), Some("0x1") | Some("1"))
    }
}

/// 读取用户在 `ProxyOverride` 中配置的绕过项（分号分隔）。
pub fn detect_bypass() -> Vec<String> {
    let raw = match query_value("ProxyOverride") {
        Some(v) => v,
        None => return Vec::new(),
    };
    raw.split(';')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "<local>")
        .collect()
}

/// 从 `ProxyServer` 字符串选择可用的 HTTP 代理地址。
/// 支持 `127.0.0.1:7890`、`http=127.0.0.1:7890;https=127.0.0.1:7890` 等形态；SOCKS 不支持，返回 None。
pub fn pick_http_proxy(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = if raw.contains('=') {
        let mut chosen: Option<&str> = None;
        let mut http: Option<&str> = None;
        for part in raw.split(';') {
            let Some((scheme, addr)) = part.split_once('=') else { continue };
            let scheme = scheme.trim().to_ascii_lowercase();
            let addr = addr.trim();
            if addr.is_empty() {
                continue;
            }
            match scheme.as_str() {
                "https" => chosen = Some(addr),
                "http" if http.is_none() => http = Some(addr),
                _ => {}
            }
        }
        chosen.or(http)?
    } else {
        raw
    };
    normalize_proxy_addr(candidate)
}

/// 归一化代理地址：去 scheme/路径，SOCKS 返回 None，缺端口时补 80。
pub fn normalize_proxy_addr(addr: &str) -> Option<String> {
    let mut s = addr.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    if let Some((scheme, rest)) = s.split_once("://") {
        if scheme.eq_ignore_ascii_case("socks") || scheme.eq_ignore_ascii_case("socks5") || scheme.eq_ignore_ascii_case("socks4") {
            return None;
        }
        s = rest;
    }
    if let Some((_, rest)) = s.rsplit_once('@') {
        s = rest;
    }
    let s = s.split('/').next().unwrap_or("").trim();
    if s.is_empty() {
        return None;
    }
    // 已是 host:port / [v6]:port
    if s.starts_with('[') {
        if s.contains("]:") {
            return Some(s.to_string());
        }
        return Some(format!("{s}:80"));
    }
    if let Some((host, port)) = s.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("{host}:{port}"));
        }
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("{s}:80"))
}

/// 自动探测上游代理：注册表系统代理（ProxyEnable=1）优先，其次环境变量。
/// 自动排除指向本代理自己的地址。
pub fn detect_upstream(own_port: u16) -> Option<String> {
    let state = SystemProxyState::read();
    if state.proxy_enabled() {
        if let Some(server) = state.proxy_server.as_deref() {
            if let Some(addr) = pick_http_proxy(server) {
                if !is_self(&addr, own_port) {
                    return Some(addr);
                }
            }
        }
    }
    for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(value) = std::env::var(key) {
            if let Some(addr) = normalize_proxy_addr(&value) {
                if !is_self(&addr, own_port) {
                    return Some(addr);
                }
            }
        }
    }
    None
}

fn is_self(addr: &str, own_port: u16) -> bool {
    match addr.rsplit_once(':') {
        Some((host, port)) => {
            port.parse::<u16>().ok() == Some(own_port)
                && matches!(host, "127.0.0.1" | "localhost" | "[::1]")
        }
        None => false,
    }
}

/// 计算证书文件（DER）的 SHA1，十六进制大写、无空格。
pub fn ca_sha1(cer_path: &Path) -> Option<String> {
    let out = run("certutil", &[std::ffi::OsStr::new("-hashfile"), cer_path.as_os_str(), std::ffi::OsStr::new("SHA1")])?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let compact: String = line.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if compact.len() == 40 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
            // 纯 hex 行才算（避免匹配到带其他内容的行）
            let trimmed = line.trim();
            if trimmed.chars().all(|c| c.is_ascii_hexdigit() || c == ' ') {
                return Some(compact.to_ascii_uppercase());
            }
        }
    }
    None
}

/// 把 SHA1 归一化为 40 位大写十六进制；不合法返回 None（避免把任意字符串拼进命令）。
fn clean_sha1(sha1: &str) -> Option<String> {
    let compact: String = sha1.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() == 40 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(compact.to_ascii_uppercase())
    } else {
        None
    }
}

/// 当前用户受信任根证书里是否存在该 SHA1。
///
/// 注：`certutil -user -store Root <sha1>` 在找不到或参数异常时也可能返回退出码 0，
/// 不能只看退出码；这里改用 PowerShell 直接检查证书存储路径。
pub fn is_ca_trusted(sha1: &str) -> bool {
    let Some(sha1) = clean_sha1(sha1) else {
        return false;
    };
    let cmd = format!(
        "if (Test-Path -LiteralPath 'Cert:\\CurrentUser\\Root\\{sha1}') {{ exit 0 }} else {{ exit 1 }}"
    );
    match run_str("powershell", &["-NoProfile", "-NonInteractive", "-Command", &cmd]) {
        Some(out) => out.status.success(),
        None => false,
    }
}

pub fn add_ca_to_trust_store(cer_path: &Path) -> Result<(), String> {
    let out = run("certutil", &[std::ffi::OsStr::new("-user"), std::ffi::OsStr::new("-addstore"), std::ffi::OsStr::new("Root"), cer_path.as_os_str()])
        .ok_or_else(|| "无法启动 certutil.exe".to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "certutil 添加根证书失败: {} {}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn remove_ca_from_trust_store(sha1: &str) -> Result<(), String> {
    if !is_ca_trusted(sha1) {
        return Ok(());
    }
    let out = run_str("certutil", &["-user", "-delstore", "Root", sha1])
        .ok_or_else(|| "无法启动 certutil.exe".to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "certutil 移除根证书失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn read_backup() -> Option<PacBackup> {
    let text = std::fs::read_to_string(backup_path()).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_backup(backup: &PacBackup) -> Result<(), String> {
    let dir = crate::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建 {} 失败: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(backup).map_err(|e| e.to_string())?;
    std::fs::write(backup_path(), text).map_err(|e| format!("写入 {} 失败: {e}", backup_path().display()))
}

pub fn pac_url_for(port: u16) -> String {
    format!("http://127.0.0.1:{port}/proxy.pac")
}

fn looks_like_our_pac(url: &str, backup_url: Option<&str>) -> bool {
    let url = url.trim();
    if let Some(b) = backup_url {
        if !b.is_empty() && url.eq_ignore_ascii_case(b) {
            return true;
        }
    }
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://127.0.0.1:") || lower.starts_with("http://localhost:"))
        && lower.ends_with("/proxy.pac")
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub pac_url: String,
    pub ca_sha1: String,
    pub ca_newly_trusted: bool,
    pub backup_created: bool,
    pub original_auto_config_url: Option<String>,
    pub backup_path: PathBuf,
}

/// 信任本地 CA 并设置当前用户 PAC。幂等；已有备份不会被覆盖。
pub fn install(port: u16) -> Result<InstallReport, String> {
    let files = crate::ca::ca_files();
    if !files.cert_der.exists() {
        return Err(format!(
            "找不到本地 CA 证书 {}（请先运行 trproxy print-ca 生成）",
            files.cert_der.display()
        ));
    }
    let sha1 = ca_sha1(&files.cert_der)
        .ok_or_else(|| format!("无法计算 {} 的 SHA1", files.cert_der.display()))?;

    let ca_newly_trusted = !is_ca_trusted(&sha1);
    if ca_newly_trusted {
        add_ca_to_trust_store(&files.cert_der)?;
        if !is_ca_trusted(&sha1) {
            return Err("certutil 报告成功，但在当前用户受信任根证书中仍找不到该证书".to_string());
        }
    }

    let state = SystemProxyState::read();
    let pac_url = pac_url_for(port);

    let (backup, backup_created) = match read_backup() {
        Some(existing) => {
            // 保留最原始的 auto_config_url；更新 pac_url / ca_sha1
            let mut b = existing;
            b.pac_url = Some(pac_url.clone());
            b.ca_sha1 = Some(sha1.clone());
            (b, false)
        }
        None => {
            let b = PacBackup {
                auto_config_url: state
                    .auto_config_url
                    .clone()
                    .filter(|s| !s.trim().is_empty()),
                pac_url: Some(pac_url.clone()),
                ca_sha1: Some(sha1.clone()),
                installed_at: Some(chrono::Utc::now().timestamp_millis()),
            };
            (b, true)
        }
    };

    // 先写备份再改注册表，避免中途失败丢失原值
    write_backup(&backup)?;
    set_value("AutoConfigURL", &pac_url)?;

    Ok(InstallReport {
        pac_url,
        ca_sha1: sha1,
        ca_newly_trusted,
        backup_created,
        original_auto_config_url: backup.auto_config_url.clone(),
        backup_path: backup_path(),
    })
}

#[derive(Debug, Clone)]
pub struct UninstallReport {
    pub restored_auto_config_url: Option<String>,
    pub auto_config_changed_externally: bool,
    pub ca_removed: bool,
}

/// 恢复安装前的 PAC 设置，并移除当前用户根证书里的本地 CA。幂等。
pub fn uninstall() -> Result<UninstallReport, String> {
    let backup = read_backup();
    let backup_pac = backup.as_ref().and_then(|b| b.pac_url.clone());
    let current = SystemProxyState::read().auto_config_url;
    let mut auto_config_changed_externally = false;
    let mut restored = None;

    if let Some(cur) = current.as_deref().filter(|s| !s.trim().is_empty()) {
        if looks_like_our_pac(cur, backup_pac.as_deref()) {
            if let Some(orig) = backup.as_ref().and_then(|b| b.auto_config_url.clone()) {
                if orig.trim().is_empty() {
                    delete_value("AutoConfigURL")?;
                } else {
                    set_value("AutoConfigURL", orig.trim())?;
                    restored = Some(orig.trim().to_string());
                }
            } else {
                // 没有备份但当前确实是 trproxy 的 PAC：直接清空
                delete_value("AutoConfigURL")?;
            }
        } else {
            // 用户后来改成了别的 PAC，不覆盖
            auto_config_changed_externally = true;
        }
    }

    let sha1 = backup
        .as_ref()
        .and_then(|b| b.ca_sha1.clone())
        .or_else(|| {
            let cer = crate::ca::ca_files().cert_der;
            if cer.exists() { ca_sha1(&cer) } else { None }
        });
    let mut ca_removed = false;
    if let Some(sha1) = sha1 {
        if is_ca_trusted(&sha1) {
            remove_ca_from_trust_store(&sha1)?;
            ca_removed = true;
        }
    }

    if backup.is_some() {
        let _ = std::fs::remove_file(backup_path());
    }

    Ok(UninstallReport {
        restored_auto_config_url: restored,
        auto_config_changed_externally,
        ca_removed,
    })
}

/// 检查本机端口是否已有服务在监听。
pub fn port_in_use(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reg_output() {
        let text = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\r\n    ProxyEnable    REG_DWORD    0x1\r\n    ProxyServer    REG_SZ    127.0.0.1:7890\r\n    AutoConfigURL    REG_SZ    http://a/b.pac\r\n";
        assert_eq!(parse_reg_query(text, "ProxyEnable").as_deref(), Some("0x1"));
        assert_eq!(parse_reg_query(text, "ProxyServer").as_deref(), Some("127.0.0.1:7890"));
        assert_eq!(parse_reg_query(text, "AutoConfigURL").as_deref(), Some("http://a/b.pac"));
        assert!(parse_reg_query(text, "Missing").is_none());
    }

    #[test]
    fn picks_http_proxy_from_server_string() {
        assert_eq!(pick_http_proxy("127.0.0.1:7890").as_deref(), Some("127.0.0.1:7890"));
        assert_eq!(
            pick_http_proxy("http=127.0.0.1:8080;https=127.0.0.1:8443").as_deref(),
            Some("127.0.0.1:8443")
        );
        assert_eq!(
            pick_http_proxy("http=127.0.0.1:8080;socks=127.0.0.1:1080").as_deref(),
            Some("127.0.0.1:8080")
        );
        assert_eq!(pick_http_proxy("socks=127.0.0.1:1080"), None);
        assert_eq!(pick_http_proxy(""), None);
    }

    #[test]
    fn normalizes_proxy_addresses() {
        assert_eq!(normalize_proxy_addr("http://127.0.0.1:7890/").as_deref(), Some("127.0.0.1:7890"));
        assert_eq!(normalize_proxy_addr("http://user:pw@127.0.0.1:7890").as_deref(), Some("127.0.0.1:7890"));
        assert_eq!(normalize_proxy_addr("socks5://127.0.0.1:1080"), None);
        assert_eq!(normalize_proxy_addr("proxy.local").as_deref(), Some("proxy.local:80"));
    }

    #[test]
    fn validates_sha1_input() {
        assert_eq!(
            clean_sha1("4aed5235356c05aac583fc04678a15504d3a57c3").as_deref(),
            Some("4AED5235356C05AAC583FC04678A15504D3A57C3")
        );
        assert_eq!(clean_sha1("4AED 5235 356C").is_none(), true);
        assert!(clean_sha1("zzzz").is_none());
        assert!(clean_sha1("' OR 1=1").is_none());
    }

    #[test]
    fn missing_root_cert_is_not_trusted() {
        assert!(!is_ca_trusted("0000000000000000000000000000000000000000"));
        assert!(!is_ca_trusted("not-a-sha1"));
    }

    #[test]
    fn detects_own_pac_url() {
        assert!(looks_like_our_pac("http://127.0.0.1:8787/proxy.pac", None));
        assert!(looks_like_our_pac("HTTP://LOCALHOST:8790/proxy.pac", None));
        assert!(!looks_like_our_pac("http://corp.example/proxy.pac", None));
        assert!(looks_like_our_pac("http://127.0.0.1:9999/x.pac", Some("http://127.0.0.1:9999/x.pac")));
    }
}
