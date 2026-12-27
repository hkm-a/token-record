//! 从响应体旁路提取 token 用量。支持：
//! - Anthropic Messages（JSON / SSE：message_start + message_delta）
//! - OpenAI Chat Completions（JSON / SSE 末尾 usage 块）
//! - OpenAI Responses（JSON / SSE：response.completed）
//! - Gemini generateContent（JSON / SSE：usageMetadata 累计值）
//! 解析器只读字节，不修改、不缓存整段响应（SSE 只保留半行缓冲）。

use crate::rules::Protocol;
use serde_json::Value;

const MAX_JSON_BODY: usize = 8 * 1024 * 1024;
const MAX_LINE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub model: Option<String>,
    pub response_id: Option<String>,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_write + self.cache_read
    }
}

enum Mode {
    Unknown,
    Sse,
    Json,
}

pub struct ResponseParser {
    hint: Option<Protocol>,
    mode: Mode,
    line_buf: Vec<u8>,
    body_buf: Vec<u8>,
    truncated: bool,
    anthropic: Option<Usage>,
    openai_chat: Option<Usage>,
    openai_responses: Option<Usage>,
    gemini: Option<Usage>,
}

impl ResponseParser {
    pub fn new(hint: Option<Protocol>, content_type: Option<&str>) -> Self {
        let mode = match content_type {
            Some(ct) if ct.to_ascii_lowercase().contains("text/event-stream") => Mode::Sse,
            _ => Mode::Unknown,
        };
        Self {
            hint,
            mode,
            line_buf: Vec::new(),
            body_buf: Vec::new(),
            truncated: false,
            anthropic: None,
            openai_chat: None,
            openai_responses: None,
            gemini: None,
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        if matches!(self.mode, Mode::Unknown) {
            if let Some(first) = chunk.iter().find(|b| !b.is_ascii_whitespace()) {
                // 以 '{' 或 '[' 开头的是普通 JSON；其余（data:/event:/:）按 SSE 处理
                self.mode = if *first == b'{' || *first == b'[' { Mode::Json } else { Mode::Sse };
            }
        }
        match self.mode {
            Mode::Sse => self.feed_sse(chunk),
            Mode::Json => {
                if self.body_buf.len() + chunk.len() <= MAX_JSON_BODY {
                    self.body_buf.extend_from_slice(chunk);
                } else {
                    self.truncated = true;
                }
            }
            Mode::Unknown => {}
        }
    }

    fn feed_sse(&mut self, chunk: &[u8]) {
        self.line_buf.extend_from_slice(chunk);
        // 防止异常数据撑爆内存：只保留最后一行以内
        loop {
            let Some(pos) = self.line_buf.iter().position(|b| *b == b'\n') else {
                if self.line_buf.len() > MAX_LINE {
                    let cut = self.line_buf.len() - MAX_LINE / 2;
                    self.line_buf.drain(..cut);
                }
                break;
            };
            let mut line: Vec<u8> = self.line_buf.drain(..=pos).collect();
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Ok(text) = std::str::from_utf8(&line) {
                self.handle_sse_line(text.trim_start());
            }
        }
    }

    fn handle_sse_line(&mut self, line: &str) {
        let Some(rest) = line.strip_prefix("data:") else { return };
        let data = rest.trim();
        if data.is_empty() || data == "[DONE]" {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(data) {
            self.handle_json(&v);
        }
    }

    /// 流结束（或响应中断）时调用，返回解析到的用量。
    pub fn finish(mut self) -> Option<Usage> {
        if matches!(self.mode, Mode::Json) && !self.truncated {
            if let Ok(v) = serde_json::from_slice::<Value>(&self.body_buf) {
                self.handle_json(&v);
            }
        }
        self.resolve()
    }

    fn resolve(self) -> Option<Usage> {
        let mut candidates: Vec<(Protocol, Usage)> = Vec::new();
        if let Some(u) = self.anthropic {
            candidates.push((Protocol::Anthropic, u));
        }
        if let Some(u) = self.openai_responses {
            candidates.push((Protocol::OpenAiResponses, u));
        }
        if let Some(u) = self.openai_chat {
            candidates.push((Protocol::OpenAiChat, u));
        }
        if let Some(u) = self.gemini {
            candidates.push((Protocol::Gemini, u));
        }
        if candidates.is_empty() {
            return None;
        }
        if let Some(hint) = self.hint {
            if let Some((_, u)) = candidates.iter().find(|(p, _)| *p == hint) {
                return Some(u.clone());
            }
        }
        candidates.into_iter().max_by_key(|(_, u)| u.total()).map(|(_, u)| u)
    }

    fn handle_json(&mut self, v: &Value) {
        let ty = v.get("type").and_then(Value::as_str);

        // ---- Anthropic SSE / JSON ----
        if ty == Some("message_start") {
            if let Some(msg) = v.get("message") {
                let mut u = Usage::default();
                if let Some(usage) = msg.get("usage") {
                    u.input = u64_of(usage, "input_tokens");
                    u.output = u64_of(usage, "output_tokens");
                    u.cache_write = anthropic_cache_write(usage);
                    u.cache_read = u64_of(usage, "cache_read_input_tokens");
                }
                u.model = msg.get("model").and_then(Value::as_str).map(str::to_string);
                u.response_id = msg.get("id").and_then(Value::as_str).map(str::to_string);
                let entry = self.anthropic.get_or_insert_with(Usage::default);
                let model = u.model.clone().or_else(|| entry.model.clone());
                let id = u.response_id.clone().or_else(|| entry.response_id.clone());
                *entry = u;
                entry.model = model;
                entry.response_id = id;
            }
            return;
        }
        if ty == Some("message_delta") {
            if let Some(usage) = v.get("usage") {
                let entry = self.anthropic.get_or_insert_with(Usage::default);
                if let Some(o) = usage.get("output_tokens").and_then(Value::as_u64) {
                    entry.output = o;
                }
                if let Some(i) = usage.get("input_tokens").and_then(Value::as_u64) {
                    if i > 0 {
                        entry.input = i;
                    }
                }
                let cw = anthropic_cache_write(usage);
                if cw > 0 {
                    entry.cache_write = cw;
                }
                let cr = u64_of(usage, "cache_read_input_tokens");
                if cr > 0 {
                    entry.cache_read = cr;
                }
            }
            return;
        }

        // ---- OpenAI Responses SSE ----
        if matches!(ty, Some("response.completed") | Some("response.incomplete")) {
            if let Some(resp) = v.get("response") {
                self.parse_responses_object(resp);
            }
            return;
        }

        // ---- Gemini（JSON 或 SSE chunk）----
        if let Some(meta) = v.get("usageMetadata") {
            if let Some(u) = parse_gemini(meta, v) {
                // SSE 中 usageMetadata 是累计值，保留最新
                self.gemini = Some(u);
            }
            return;
        }

        // ---- 形态识别：Anthropic 非流式 ----
        let is_anthropic_shape = v.get("usage").is_some_and(|u| {
            ty == Some("message")
                || (u.get("input_tokens").is_some()
                    && (u.get("cache_creation_input_tokens").is_some()
                        || u.get("cache_read_input_tokens").is_some()
                        || u.get("cache_creation").is_some()))
                || self.hint == Some(Protocol::Anthropic)
        });
        if is_anthropic_shape {
            if let Some(usage) = v.get("usage") {
                let u = Usage {
                    input: u64_of(usage, "input_tokens"),
                    output: u64_of(usage, "output_tokens"),
                    cache_write: anthropic_cache_write(usage),
                    cache_read: u64_of(usage, "cache_read_input_tokens"),
                    model: v.get("model").and_then(Value::as_str).map(str::to_string),
                    response_id: v.get("id").and_then(Value::as_str).map(str::to_string),
                };
                self.anthropic = Some(u);
            }
            return;
        }

        // ---- OpenAI Chat Completions（非流式或 SSE 末尾 chunk）----
        if v.get("usage").is_some_and(|u| u.get("prompt_tokens").is_some())
            || (v.get("choices").is_some() && v.get("object").and_then(Value::as_str) == Some("chat.completion.chunk"))
        {
            if let Some(usage) = v.get("usage").filter(|u| !u.is_null()) {
                if let Some(u) = parse_chat(usage, v) {
                    // SSE 可能多个 chunk 带累计 usage，取最后一个
                    self.openai_chat = Some(u);
                }
            }
            return;
        }

        // ---- OpenAI Responses（非流式）----
        if v.get("object").and_then(Value::as_str) == Some("response")
            || (v.get("usage").is_some_and(|u| u.get("input_tokens").is_some()) && self.hint == Some(Protocol::OpenAiResponses))
        {
            self.parse_responses_object(v);
            return;
        }

        // ---- 兜底：带 usage 的未知形态，按字段猜测 ----
        if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
            if usage.get("prompt_tokens").is_some() {
                if let Some(u) = parse_chat(usage, v) {
                    self.openai_chat = Some(u);
                }
            } else if usage.get("input_tokens").is_some() {
                if let Some(u) = parse_responses(v) {
                    self.openai_responses = Some(u);
                }
            }
        }
    }

    fn parse_responses_object(&mut self, resp: &Value) {
        if let Some(u) = parse_responses(resp) {
            self.openai_responses = Some(u);
        }
    }
}

fn u64_of(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn anthropic_cache_write(usage: &Value) -> u64 {
    if let Some(n) = usage.get("cache_creation_input_tokens").and_then(Value::as_u64) {
        if n > 0 {
            return n;
        }
    }
    // 新字段：cache_creation: { ephemeral_5m_input_tokens, ephemeral_1h_input_tokens }
    if let Some(obj) = usage.get("cache_creation").and_then(Value::as_object) {
        return obj.values().filter_map(Value::as_u64).sum();
    }
    0
}

fn parse_chat(usage: &Value, root: &Value) -> Option<Usage> {
    let prompt = u64_of(usage, "prompt_tokens");
    let completion = u64_of(usage, "completion_tokens");
    if prompt == 0 && completion == 0 {
        return None;
    }
    let cached = usage
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    let miss = usage.get("prompt_cache_miss_tokens").and_then(Value::as_u64);
    let input = match miss {
        Some(m) if m <= prompt => m,
        _ => prompt.saturating_sub(cached),
    };
    Some(Usage {
        input,
        output: completion,
        cache_write: 0,
        cache_read: cached.min(prompt),
        model: root.get("model").and_then(Value::as_str).map(str::to_string),
        response_id: root.get("id").and_then(Value::as_str).map(str::to_string),
    })
}

fn parse_responses(resp: &Value) -> Option<Usage> {
    let usage = resp.get("usage").filter(|u| u.is_object())?;
    let input_total = u64_of(usage, "input_tokens");
    let output = u64_of(usage, "output_tokens");
    if input_total == 0 && output == 0 {
        return None;
    }
    let cached = usage
        .get("input_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(input_total);
    Some(Usage {
        input: input_total.saturating_sub(cached),
        output,
        cache_write: 0,
        cache_read: cached,
        model: resp.get("model").and_then(Value::as_str).map(str::to_string),
        response_id: resp.get("id").and_then(Value::as_str).map(str::to_string),
    })
}

fn parse_gemini(meta: &Value, root: &Value) -> Option<Usage> {
    let prompt = u64_of(meta, "promptTokenCount");
    let candidates = u64_of(meta, "candidatesTokenCount");
    let thoughts = u64_of(meta, "thoughtsTokenCount");
    let cached = u64_of(meta, "cachedContentTokenCount").min(prompt);
    if prompt == 0 && candidates == 0 && thoughts == 0 {
        return None;
    }
    // thoughtsTokenCount 有时包含在 candidatesTokenCount 里、有时单列；用 totalTokenCount 判定
    let total = meta.get("totalTokenCount").and_then(Value::as_u64);
    let output = if thoughts > 0 {
        match total {
            Some(t) if t == prompt + candidates + thoughts => candidates + thoughts,
            Some(_) => candidates,
            None => candidates.max(thoughts),
        }
    } else {
        candidates
    };
    Some(Usage {
        input: prompt.saturating_sub(cached),
        output,
        cache_write: 0,
        cache_read: cached,
        model: root
            .get("modelVersion")
            .and_then(Value::as_str)
            .map(str::to_string),
        response_id: root.get("responseId").and_then(Value::as_str).map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(hint: Option<Protocol>, ct: &str, chunks: &[&str]) -> Option<Usage> {
        let mut p = ResponseParser::new(hint, Some(ct));
        for c in chunks {
            p.feed(c.as_bytes());
        }
        p.finish()
    }

    #[test]
    fn anthropic_sse_split_across_chunks() {
        let ct = "text/event-stream";
        let u = parse(
            Some(Protocol::Anthropic),
            ct,
            &[
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-sonnet-4-20250514\",\"usage\":{\"input_tokens\":100,\"cache_creation_input_tokens\":30,\"cache_read_input_tokens\":20,\"output_tokens\":1}}}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hi\"}}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":55}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n",
            ],
        )
        .unwrap();
        assert_eq!(u.input, 100);
        assert_eq!(u.cache_write, 30);
        assert_eq!(u.cache_read, 20);
        assert_eq!(u.output, 55);
        assert_eq!(u.model.as_deref(), Some("claude-sonnet-4-20250514"));
        assert_eq!(u.response_id.as_deref(), Some("msg_1"));

        // 逐字节喂入
        let s = "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"claude-x\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":9}}\n";
        let mut p = ResponseParser::new(Some(Protocol::Anthropic), Some(ct));
        for b in s.as_bytes() {
            p.feed(&[*b]);
        }
        let u = p.finish().unwrap();
        assert_eq!((u.input, u.output), (5, 9));
    }

    #[test]
    fn anthropic_json_nested_cache_creation() {
        let body = r#"{"id":"msg_2","type":"message","role":"assistant","model":"claude-opus-4-8","content":[],"usage":{"input_tokens":10,"output_tokens":40,"cache_read_input_tokens":100,"cache_creation":{"ephemeral_5m_input_tokens":7,"ephemeral_1h_input_tokens":3}}}"#;
        let u = parse(None, "application/json", &[body]).unwrap();
        assert_eq!(u.input, 10);
        assert_eq!(u.output, 40);
        assert_eq!(u.cache_read, 100);
        assert_eq!(u.cache_write, 10);
        assert_eq!(u.model.as_deref(), Some("claude-opus-4-8"));
    }

    #[test]
    fn openai_chat_json_and_sse() {
        let body = r#"{"id":"chatcmpl-1","object":"chat.completion","model":"gpt-4o","choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":50,"prompt_tokens_details":{"cached_tokens":200}}}"#;
        let u = parse(None, "application/json", &[body]).unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (800, 50, 200));
        assert_eq!(u.response_id.as_deref(), Some("chatcmpl-1"));

        // SSE：前面的 chunk 没有 usage，末尾 chunk 才有
        let ct = "text/event-stream";
        let u = parse(
            None,
            ct,
            &[
                "data: {\"id\":\"chatcmpl-2\",\"model\":\"gpt-4o\",\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n",
                "data: {\"id\":\"chatcmpl-2\",\"model\":\"gpt-4o\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20}}\n\n",
                "data: [DONE]\n\n",
            ],
        )
        .unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (100, 20, 0));

        // DeepSeek 字段
        let body = r#"{"id":"d1","model":"deepseek-chat","usage":{"prompt_tokens":900,"completion_tokens":10,"prompt_cache_hit_tokens":800,"prompt_cache_miss_tokens":100}}"#;
        let u = parse(None, "application/json", &[body]).unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (100, 10, 800));
    }

    #[test]
    fn openai_responses_json_and_sse() {
        let body = r#"{"id":"resp_1","object":"response","model":"gpt-5-codex","usage":{"input_tokens":500,"input_tokens_details":{"cached_tokens":300},"output_tokens":42,"output_tokens_details":{"reasoning_tokens":12}}}"#;
        let u = parse(None, "application/json", &[body]).unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (200, 42, 300));

        let ct = "text/event-stream";
        let u = parse(
            None,
            ct,
            &[
                "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_2\",\"model\":\"gpt-5\",\"usage\":null}}\n\n",
                "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_2\",\"model\":\"gpt-5\",\"usage\":{\"input_tokens\":80,\"input_tokens_details\":{\"cached_tokens\":20},\"output_tokens\":30}}}\n\n",
            ],
        )
        .unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (60, 30, 20));
        assert_eq!(u.response_id.as_deref(), Some("resp_2"));
    }

    #[test]
    fn gemini_json_and_sse() {
        let body = r#"{"candidates":[{"content":{"parts":[{"text":"hi"}]}}],"usageMetadata":{"promptTokenCount":100,"candidatesTokenCount":20,"cachedContentTokenCount":60,"thoughtsTokenCount":5,"totalTokenCount":125},"modelVersion":"gemini-2.5-pro","responseId":"r1"}"#;
        let u = parse(Some(Protocol::Gemini), "application/json", &[body]).unwrap();
        assert_eq!((u.input, u.output, u.cache_read), (40, 25, 60));
        assert_eq!(u.model.as_deref(), Some("gemini-2.5-pro"));

        let ct = "text/event-stream";
        let u = parse(
            Some(Protocol::Gemini),
            ct,
            &[
                "data: {\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":2,\"totalTokenCount\":12},\"modelVersion\":\"gemini-2.5-flash\"}\n\n",
                "data: {\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":8,\"totalTokenCount\":18},\"modelVersion\":\"gemini-2.5-flash\"}\n\n",
            ],
        )
        .unwrap();
        assert_eq!((u.input, u.output), (10, 8));
    }

    #[test]
    fn ignores_non_usage_and_errors() {
        assert!(parse(None, "application/json", &[r#"{"error":{"message":"bad key"}}"#]).is_none());
        assert!(parse(None, "text/event-stream", &["data: {\"type\":\"ping\"}\n\n"]).is_none());
        assert!(parse(None, "application/json", &["{not json"]).is_none());
        assert!(parse(None, "application/json", &[r#"{"usage":{"prompt_tokens":0,"completion_tokens":0}}"#]).is_none());
    }
}
