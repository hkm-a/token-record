//! 网络用量记录：行格式与旧原型 `proxy_usage.jsonl` 保持一致，
//! 便于主程序直接聚合，也便于与旧数据混用。

use crate::pricing;
use crate::usage::Usage;
use chrono::{Local, Utc};
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct NetworkRecord {
    /// `provider:<名称>`，例如 `provider:anthropic`
    pub tool: String,
    /// `<provider>/<原始模型名>`
    pub model: String,
    pub model_label: String,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub cost: f64,
    pub estimated: bool,
    pub day_key: String,
    pub dedupe_key: String,
    pub session_id: String,
    /// Unix 毫秒时间戳
    pub timestamp: i64,
}

pub struct Recorder {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Recorder {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    pub fn default_path() -> PathBuf {
        crate::config_dir().join("proxy_usage.jsonl")
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// 追加一条记录；解析不到用量时不应调用。
    pub fn append(&self, rec: &NetworkRecord) -> std::io::Result<()> {
        let line = serde_json::to_string(rec).map_err(std::io::Error::other)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
        file.flush()
    }
}

/// 根据一次响应解析结果构造并写入记录；返回写入的记录（便于日志/测试）。
///
/// `request_id` 优先级：响应体里的 id → 响应头 request-id → 请求头 request-id。
pub fn record_usage(
    recorder: &Recorder,
    provider: &str,
    host: &str,
    path: &str,
    usage: &Usage,
    request_id: Option<&str>,
) -> std::io::Result<NetworkRecord> {
    let rec = build_record(provider, host, path, usage, request_id);
    recorder.append(&rec)?;
    Ok(rec)
}

pub fn build_record(
    provider: &str,
    host: &str,
    path: &str,
    usage: &Usage,
    request_id: Option<&str>,
) -> NetworkRecord {
    let now = Utc::now().timestamp_millis();
    let raw_model = usage
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or("unknown")
        .to_string();

    let id_part = usage
        .response_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| request_id.filter(|s| !s.trim().is_empty()))
        .map(sanitize_id)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let seed = format!(
                "{provider}|{host}|{path}|{raw_model}|{}|{}|{}|{}|{now}",
                usage.input, usage.output, usage.cache_write, usage.cache_read
            );
            format!("{:032x}", fnv1a_128(seed.as_bytes()))
        });

    let dedupe_key = format!("network:{provider}:{id_part}");
    let session_id = format!("{:032x}", fnv1a_128(dedupe_key.as_bytes()));

    let cost = (pricing::calc_cost(
        usage.input,
        usage.output,
        usage.cache_write,
        usage.cache_read,
        &raw_model,
    ) * 10_000_000.0)
        .round()
        / 10_000_000.0;

    let estimated = raw_model == "unknown" || pricing::is_estimated(&raw_model);

    NetworkRecord {
        tool: format!("provider:{provider}"),
        model: format!("{provider}/{raw_model}"),
        model_label: raw_model,
        input: usage.input,
        output: usage.output,
        cache_write: usage.cache_write,
        cache_read: usage.cache_read,
        cost,
        estimated,
        day_key: Local::now().format("%Y-%m-%d").to_string(),
        dedupe_key,
        session_id,
        timestamp: now,
    }
}

/// 允许字母数字与 `- _ . :`，其余替换为 `_`；限制长度避免异常超长 ID。
fn sanitize_id(id: &str) -> String {
    id.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect()
}

/// 128 位 FNV-1a，用于生成与旧原型同样 32 位十六进制的 id。
fn fnv1a_128(data: &[u8]) -> u128 {
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in data {
        hash ^= *byte as u128;
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_matches_legacy_shape() {
        let usage = Usage {
            input: 100,
            output: 50,
            cache_write: 10,
            cache_read: 20,
            model: Some("claude-sonnet-4-20250514".to_string()),
            response_id: Some("msg_abc".to_string()),
        };
        let rec = build_record("anthropic", "api.anthropic.com", "/v1/messages", &usage, Some("req_1"));
        assert_eq!(rec.tool, "provider:anthropic");
        assert_eq!(rec.model, "anthropic/claude-sonnet-4-20250514");
        assert_eq!(rec.model_label, "claude-sonnet-4-20250514");
        assert_eq!(rec.dedupe_key, "network:anthropic:msg_abc");
        assert_eq!(rec.session_id.len(), 32);
        assert_eq!(rec.day_key.len(), 10);
        assert!(rec.cost > 0.0);

        let v = serde_json::to_value(&rec).unwrap();
        for key in [
            "tool", "model", "model_label", "input", "output", "cache_write", "cache_read",
            "cost", "estimated", "day_key", "dedupe_key", "session_id", "timestamp",
        ] {
            assert!(v.get(key).is_some(), "缺少字段 {key}");
        }
    }

    #[test]
    fn record_fallbacks_to_request_id_then_hash() {
        let usage = Usage {
            input: 1,
            output: 2,
            ..Default::default()
        };
        let rec = build_record("openai", "api.openai.com", "/v1/chat/completions", &usage, Some("req_9"));
        assert_eq!(rec.dedupe_key, "network:openai:req_9");
        assert_eq!(rec.model, "openai/unknown");
        assert!(rec.estimated);

        let rec2 = build_record("openai", "api.openai.com", "/v1/chat/completions", &usage, None);
        let suffix = rec2.dedupe_key.strip_prefix("network:openai:").unwrap();
        assert_eq!(suffix.len(), 32);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn append_writes_jsonl() {
        let dir = std::env::temp_dir().join(format!("trproxy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("proxy_usage.jsonl");
        let rec = Recorder::new(path.clone());
        let usage = Usage { input: 5, output: 6, ..Default::default() };
        record_usage(&rec, "deepseek", "api.deepseek.com", "/chat/completions", &usage, Some("x")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1);
        let v: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(v["input"], 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
