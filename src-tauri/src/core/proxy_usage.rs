use super::collectors::parse_file_cached;
use super::pricing;
use super::types::TokenEvent;
use chrono::{Local, TimeZone, Utc};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// 网络层用量记录的工具名前缀。tr-proxy 以 `provider:<规则名>` 写入，主程序据此与本地客户端卡片区分。
pub const NETWORK_TOOL_PREFIX: &str = "provider:";

/// 去重台账首行说明。台账按行记录“已由本地日志采集覆盖”的网络 dedupe_key。
const LEDGER_HEADER: &str =
    "# proxy_usage.jsonl 去重台账：以下 dedupe_key 已由本地日志采集覆盖，不再计入网络卡片";

pub fn is_network_tool(tool: &str) -> bool {
    tool.starts_with(NETWORK_TOOL_PREFIX)
}

pub fn usage_path() -> PathBuf {
    crate::config::config_dir().join("proxy_usage.jsonl")
}

pub fn ledger_path() -> PathBuf {
    crate::config::config_dir().join("proxy-dedupe.txt")
}

/// 读取 trproxy 写入的 `proxy_usage.jsonl`（文件不存在时返回空）。
/// 与本地采集器共用 (mtime, size) 解析缓存，未变化时不重复解析。
pub fn collect_proxy_events() -> Vec<TokenEvent> {
    let path = usage_path();
    if !path.is_file() {
        return Vec::new();
    }
    parse_file_cached(&path, parse_proxy_usage_file)
}

#[derive(Debug, Deserialize)]
struct RawProxyEvent {
    #[serde(default)]
    tool: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    model_label: String,
    #[serde(default)]
    input: u64,
    #[serde(default)]
    output: u64,
    #[serde(default)]
    cache_write: u64,
    #[serde(default)]
    cache_read: u64,
    #[serde(default)]
    cost: Option<f64>,
    #[serde(default)]
    estimated: bool,
    #[serde(default)]
    day_key: String,
    #[serde(default)]
    dedupe_key: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    timestamp: i64,
}

fn local_day_key(ts_ms: i64) -> String {
    if ts_ms > 0 {
        if let Some(dt) = Utc.timestamp_millis_opt(ts_ms).single() {
            return dt.with_timezone(&Local).format("%Y-%m-%d").to_string();
        }
    }
    Local::now().format("%Y-%m-%d").to_string()
}

/// 解析单个 `proxy_usage.jsonl` 文件。坏行、缺字段、非 `provider:` 记录与全零用量会被跳过。
pub fn parse_proxy_usage_file(path: &Path) -> Vec<TokenEvent> {
    let lines = super::jsonl::read_jsonl(path);
    let mut events = Vec::new();

    for (index, value) in lines.iter().enumerate() {
        let raw: RawProxyEvent = match serde_json::from_value(value.clone()) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let Some(provider) = raw.tool.strip_prefix(NETWORK_TOOL_PREFIX) else {
            continue;
        };
        let provider = provider.trim();
        if provider.is_empty() {
            continue;
        }
        if raw.input == 0 && raw.output == 0 && raw.cache_write == 0 && raw.cache_read == 0 {
            continue;
        }

        let raw_label = raw.model_label.trim();
        let raw_model = raw.model.trim();
        let model_label = if !raw_label.is_empty() {
            raw_label.to_string()
        } else if let Some((_, m)) = raw_model.split_once('/') {
            if m.is_empty() { "unknown".to_string() } else { m.to_string() }
        } else if !raw_model.is_empty() {
            raw_model.to_string()
        } else {
            "unknown".to_string()
        };
        let model = if raw_model.is_empty() {
            format!("{}/{}", provider, model_label)
        } else {
            raw_model.to_string()
        };

        let day_key = if raw.day_key.trim().is_empty() {
            local_day_key(raw.timestamp)
        } else {
            raw.day_key.trim().to_string()
        };
        let session_id = raw.session_id.trim().to_string();
        let dedupe_key = if !raw.dedupe_key.trim().is_empty() {
            raw.dedupe_key.trim().to_string()
        } else if !session_id.is_empty() {
            format!("network:{}:{}", provider, session_id)
        } else {
            format!(
                "network:{}:{}:{}:{}:{}",
                provider, raw.timestamp, raw.input, raw.output, index
            )
        };

        // 正常由 trproxy 算好 cost；旧记录缺 cost 时按主程序价目表补算。
        let (cost, estimated) = match raw.cost {
            Some(c) if c.is_finite() && c >= 0.0 => (c, raw.estimated),
            _ => (
                pricing::calc_cost(
                    raw.input,
                    raw.output,
                    raw.cache_write,
                    raw.cache_read,
                    &model_label,
                ),
                raw.estimated || pricing::is_estimated(&model_label),
            ),
        };

        events.push(TokenEvent {
            tool: format!("{}{}", NETWORK_TOOL_PREFIX, provider),
            model,
            model_label,
            input: raw.input,
            output: raw.output,
            cache_write: raw.cache_write,
            cache_read: raw.cache_read,
            cost,
            estimated,
            day_key,
            dedupe_key,
            session_id,
            timestamp: raw.timestamp,
        });
    }

    events
}

/// 从本地事件里提取可与网络响应 ID 对应的标识。
/// - Claude Code：`claude:<message.id>:<requestId>`，两段都可能是网络记录里的 ID；
/// - Pi / TeleAgent：`<tool>:<msg_id>`，消息 ID 本身可能就是上游响应 ID。
/// Codex 的本地记录是按会话/按日聚合，不含请求 ID，改用按日来源仲裁。
fn collect_local_match_ids(event: &TokenEvent, out: &mut HashSet<String>) {
    let key = event.dedupe_key.as_str();
    if let Some(rest) = key.strip_prefix("claude:") {
        for part in rest.split(':').filter(|p| !p.is_empty()) {
            out.insert(part.to_string());
        }
    } else if let Some(rest) = key
        .strip_prefix("pi:")
        .or_else(|| key.strip_prefix("teleagent:"))
    {
        let id = rest.trim();
        if !id.is_empty() {
            out.insert(id.to_string());
        }
    }
}

/// 从 `network:<provider>:<id>` 中取出响应/请求 ID，并校验 provider 与工具名一致。
fn network_response_id(event: &TokenEvent) -> Option<&str> {
    let provider = event.tool.strip_prefix(NETWORK_TOOL_PREFIX)?;
    let rest = event.dedupe_key.strip_prefix("network:")?;
    let (key_provider, id) = rest.split_once(':')?;
    if key_provider == provider && !id.is_empty() {
        Some(id)
    } else {
        None
    }
}

fn event_total(event: &TokenEvent) -> u64 {
    event.input + event.output + event.cache_write + event.cache_read
}

/// 与本地日志采集仲裁，返回 (保留的网络事件, 需要记入去重台账的 dedupe_key)。
///
/// 规则（本地日志优先，避免网络层与本地层双计）：
/// 1. 网络事件的响应/请求 ID 命中本地 Claude Code / Pi / TeleAgent 记录 → 抑制网络事件；
/// 2. `provider:codex` 与本地 `codex` 在同一天都有记录 → 抑制该日的网络 codex 事件
///    （Codex 本地日志按会话/按日聚合，无法逐请求比对，但流量来源同一客户端）。
/// 3. `provider:freecode` 与本地 `freecode` 在同一天都有记录 → 抑制该日的网络
///    freecode 事件（本地库覆盖全部引擎调用，网络层只能零星抓到 GET/回退请求）。
///
/// 抑制结果会写入持久台账：即使以后本地旧日志被清理，这些网络事件也不会重新冒出来，
/// 而本地历史已由 history.json 保留，因此不会双计。
pub fn arbitrate(local: &[TokenEvent], proxy: Vec<TokenEvent>) -> (Vec<TokenEvent>, Vec<String>) {
    if proxy.is_empty() {
        return (proxy, Vec::new());
    }

    let mut local_ids: HashSet<String> = HashSet::new();
    let mut local_codex_days: HashSet<String> = HashSet::new();
    let mut local_freecode_days: HashSet<String> = HashSet::new();
    for event in local {
        collect_local_match_ids(event, &mut local_ids);
        if event_total(event) == 0 || event.day_key.is_empty() {
            continue;
        }
        if event.tool == "codex" {
            local_codex_days.insert(event.day_key.clone());
        } else if event.tool == "freecode" {
            local_freecode_days.insert(event.day_key.clone());
        }
    }

    let mut kept = Vec::with_capacity(proxy.len());
    let mut suppressed = Vec::new();
    for event in proxy {
        let matched_id =
            network_response_id(&event).is_some_and(|id| local_ids.contains(id));
        let matched_codex_day =
            event.tool == "provider:codex" && local_codex_days.contains(&event.day_key);
        let matched_freecode_day =
            event.tool == "provider:freecode" && local_freecode_days.contains(&event.day_key);
        if matched_id || matched_codex_day || matched_freecode_day {
            suppressed.push(event.dedupe_key);
        } else {
            kept.push(event);
        }
    }
    (kept, suppressed)
}

pub fn load_suppressed_from(path: &Path) -> HashSet<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn append_suppressed_to(path: &Path, keys: &[String]) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    let existing = load_suppressed_from(path);
    let mut fresh: Vec<&String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for key in keys {
        if key.is_empty()
            || key.contains(['\n', '\r'])
            || existing.contains(key)
            || !seen.insert(key.as_str())
        {
            continue;
        }
        fresh.push(key);
    }
    if fresh.is_empty() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    if len == 0 {
        writeln!(file, "{}", LEDGER_HEADER).map_err(|e| e.to_string())?;
    }
    for key in fresh {
        writeln!(file, "{}", key).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 入口：把网络层用量合并进本地采集事件（先按台账过滤，再与本地事件仲裁，必要时追加台账）。
pub fn merge_with_local(mut local: Vec<TokenEvent>) -> Vec<TokenEvent> {
    let proxy = collect_proxy_events();
    if proxy.is_empty() {
        return local;
    }
    let ledger_file = ledger_path();
    let suppressed_before = load_suppressed_from(&ledger_file);
    let candidates: Vec<TokenEvent> = proxy
        .into_iter()
        .filter(|event| !suppressed_before.contains(&event.dedupe_key))
        .collect();
    if candidates.is_empty() {
        return local;
    }
    let (kept, newly_suppressed) = arbitrate(&local, candidates);
    if !newly_suppressed.is_empty() {
        if let Err(e) = append_suppressed_to(&ledger_file, &newly_suppressed) {
            eprintln!(
                "[token-record] 网络用量去重台账写盘失败（本次仍已去重，下次刷新可能重复计入）: {}",
                e
            );
        }
    }
    local.extend(kept);
    local
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "token-record-proxy-usage-{}-{}-{}",
            name,
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn ev(tool: &str, dedupe_key: &str, day_key: &str, input: u64, output: u64) -> TokenEvent {
        TokenEvent {
            tool: tool.to_string(),
            model: format!("{}/m", tool),
            model_label: "m".to_string(),
            input,
            output,
            cache_write: 0,
            cache_read: 0,
            cost: 0.0,
            estimated: false,
            day_key: day_key.to_string(),
            dedupe_key: dedupe_key.to_string(),
            session_id: String::new(),
            timestamp: 0,
        }
    }

    #[test]
    fn parses_proxy_usage_and_skips_bad_lines() {
        let dir = temp_dir("parse");
        let path = dir.join("proxy_usage.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(f, "{}", r#"{"tool":"provider:anthropic","model":"anthropic/claude-sonnet-4-20250514","model_label":"claude-sonnet-4-20250514","input":1200,"output":45,"cache_write":100,"cache_read":300,"cost":0.00474,"estimated":false,"day_key":"2026-12-27","dedupe_key":"network:anthropic:msg_1","session_id":"sess_1","timestamp":1798363717677}"#).unwrap();
        writeln!(f, "{}", r#"{"tool":"provider:deepseek","model":"deepseek/deepseek-chat","input":10,"output":5,"cache_read":2,"day_key":"2026-12-27","dedupe_key":"network:deepseek:req_2"}"#).unwrap();
        writeln!(f, "not json").unwrap();
        writeln!(f, "{}", r#"{"tool":"claude","input":10,"output":5,"dedupe_key":"x"}"#).unwrap();
        writeln!(f, "{}", r#"{"tool":"provider:openai","input":0,"output":0,"dedupe_key":"zero"}"#).unwrap();
        drop(f);

        let events = parse_proxy_usage_file(&path);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].tool, "provider:anthropic");
        assert_eq!(events[0].model, "anthropic/claude-sonnet-4-20250514");
        assert_eq!(events[0].model_label, "claude-sonnet-4-20250514");
        assert_eq!(events[0].input, 1200);
        assert_eq!(events[0].output, 45);
        assert_eq!(events[0].cache_write, 100);
        assert_eq!(events[0].cache_read, 300);
        assert_eq!(events[0].cost, 0.00474);
        assert!(!events[0].estimated);
        assert_eq!(events[0].dedupe_key, "network:anthropic:msg_1");
        assert_eq!(events[1].tool, "provider:deepseek");
        // 缺失 model_label 时从 model 的 provider/ 后截取；缺失 cost 时按价目表补算。
        assert_eq!(events[1].model_label, "deepseek-chat");
        assert!(events[1].cost > 0.0);
        assert_eq!(events[1].day_key, "2026-12-27");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arbitrates_claude_message_and_request_ids() {
        let local = vec![
            ev("claude", "claude:msg_abc:req_123", "2026-12-27", 100, 20),
            ev("claude", "claude:msg_def:req_456", "2026-12-27", 200, 30),
        ];
        let proxy = vec![
            ev("provider:anthropic", "network:anthropic:msg_abc", "2026-12-27", 100, 20),
            ev("provider:anthropic", "network:anthropic:req_456", "2026-12-27", 200, 30),
            ev("provider:anthropic", "network:anthropic:msg_other", "2026-12-27", 50, 5),
        ];
        let (kept, suppressed) = arbitrate(&local, proxy);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].dedupe_key, "network:anthropic:msg_other");
        assert_eq!(
            suppressed,
            vec![
                "network:anthropic:msg_abc".to_string(),
                "network:anthropic:req_456".to_string()
            ]
        );
    }

    #[test]
    fn arbitrates_pi_and_teleagent_message_ids() {
        let local = vec![
            ev("pi", "pi:msg_pi", "2026-12-27", 10, 2),
            ev("teleagent", "teleagent:msg_ta", "2026-12-27", 10, 2),
        ];
        let proxy = vec![
            ev("provider:anthropic", "network:anthropic:msg_pi", "2026-12-27", 10, 2),
            ev("provider:openai", "network:openai:msg_ta", "2026-12-27", 10, 2),
            ev("provider:openai", "network:openai:chatcmpl-other", "2026-12-27", 10, 2),
        ];
        let (kept, suppressed) = arbitrate(&local, proxy);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].dedupe_key, "network:openai:chatcmpl-other");
        assert_eq!(suppressed.len(), 2);
    }

    #[test]
    fn arbitrates_codex_by_day_only() {
        let local = vec![ev("codex", "codex:sess:2026-12-27", "2026-12-27", 500, 40)];
        let proxy = vec![
            ev("provider:codex", "network:codex:resp_1", "2026-12-27", 500, 40),
            ev("provider:codex", "network:codex:resp_2", "2026-12-26", 300, 20),
            ev("provider:openai", "network:openai:resp_3", "2026-12-27", 100, 10),
        ];
        let (kept, suppressed) = arbitrate(&local, proxy.clone());
        let kept_keys: Vec<&str> = kept.iter().map(|e| e.dedupe_key.as_str()).collect();
        assert_eq!(kept_keys, vec!["network:codex:resp_2", "network:openai:resp_3"]);
        assert_eq!(suppressed, vec!["network:codex:resp_1".to_string()]);
        // 没有本地 codex 的日期不抑制
        let (kept, suppressed) = arbitrate(&[], proxy);
        assert_eq!(kept.len(), 3);
        assert!(suppressed.is_empty());
    }

    #[test]
    fn arbitrates_freecode_by_day_only() {
        let local = vec![ev("freecode", "freecode:msg_local", "2026-12-28", 400, 30)];
        let proxy = vec![
            ev("provider:freecode", "network:freecode:msg_net_1", "2026-12-28", 400, 30),
            ev("provider:freecode", "network:freecode:msg_net_2", "2026-12-27", 300, 20),
            ev("provider:openai", "network:openai:resp_3", "2026-12-28", 100, 10),
        ];
        let (kept, suppressed) = arbitrate(&local, proxy);
        let kept_keys: Vec<&str> = kept.iter().map(|e| e.dedupe_key.as_str()).collect();
        assert_eq!(kept_keys, vec!["network:freecode:msg_net_2", "network:openai:resp_3"]);
        assert_eq!(suppressed, vec!["network:freecode:msg_net_1".to_string()]);
    }

    #[test]
    fn ledger_appends_once_and_ignores_comments() {
        let dir = temp_dir("ledger");
        let path = dir.join("proxy-dedupe.txt");
        assert!(load_suppressed_from(&path).is_empty());
        append_suppressed_to(&path, &["network:anthropic:msg_1".to_string()]).unwrap();
        append_suppressed_to(
            &path,
            &[
                "network:anthropic:msg_1".to_string(),
                "network:anthropic:msg_2".to_string(),
            ],
        )
        .unwrap();
        let loaded = load_suppressed_from(&path);
        assert_eq!(loaded.len(), 2);
        assert!(loaded.contains("network:anthropic:msg_1"));
        assert!(loaded.contains("network:anthropic:msg_2"));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.matches("network:anthropic:msg_1").count(), 1);
        assert!(raw.starts_with('#'));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
