// 核心模块集成测试：pricing + aggregator + jsonl/collectors
// 对应原始 JS 测试：calculator.test.js, aggregator.test.js, collectors.test.js, sources.test.js

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

// 被测模块
use token_record_lib::core::pricing;
use token_record_lib::core::types::*;
use token_record_lib::core::jsonl;
use token_record_lib::core::aggregator;
use token_record_lib::core::collectors;

// ── 辅助函数 ──

fn ev(overrides: HashMap<&str, &str>) -> TokenEvent {
    let mut e = TokenEvent {
        tool: "claude".to_string(),
        model: "claude-opus-4-8".to_string(),
        model_label: String::new(),
        input: 100,
        output: 0,
        cache_write: 0,
        cache_read: 0,
        cost: 0.0,
        estimated: false,
        day_key: chrono::Local::now().format("%Y-%m-%d").to_string(),
        dedupe_key: "k1".to_string(),
        session_id: String::new(),
        timestamp: 0,
    };
    for (k, v) in overrides {
        match k {
            "tool" => e.tool = v.to_string(),
            "model" => e.model = v.to_string(),
            "dedupe_key" => e.dedupe_key = v.to_string(),
            "session_id" => e.session_id = v.to_string(),
            "day_key" => e.day_key = v.to_string(),
            "input" => e.input = v.parse().unwrap_or(100),
            "output" => e.output = v.parse().unwrap_or(0),
            "cache_write" => e.cache_write = v.parse().unwrap_or(0),
            "cache_read" => e.cache_read = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    e.cost = pricing::calc_cost(e.input, e.output, e.cache_write, e.cache_read, &e.model);
    e.estimated = pricing::is_estimated(&e.model);
    e
}

fn tmp_file(name: &str, lines: &[serde_json::Value]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tokenrec-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    let mut f = std::fs::File::create(&path).unwrap();
    for line in lines {
        writeln!(f, "{}", serde_json::to_string(line).unwrap()).unwrap();
    }
    path
}

// ═══════════════════════════════════════════════════════
// Pricing / 计价器
// ═══════════════════════════════════════════════════════

#[test]
fn test_pricing_match_claude_opus() {
    let matched = pricing::match_model("claude-opus-4-2026");
    assert_eq!(matched, "claude-opus-4");
}

#[test]
fn test_pricing_match_supplier_claude_opus() {
    let matched = pricing::match_model("claude-opus-4-8");
    assert_eq!(matched, "claude-opus-4-8");
}

#[test]
fn test_pricing_match_claude_fable() {
    let matched = pricing::match_model("claude-fable-5-20260609");
    assert_eq!(matched, "claude-fable-5");
    assert!(!pricing::is_estimated("claude-fable-5-20260609"));
}

#[test]
fn test_pricing_match_gpt_custom() {
    let matched = pricing::match_model("gpt-5.6-terra");
    assert_eq!(matched, "gpt-5");
}

#[test]
fn test_pricing_is_free() {
    assert_eq!(pricing::is_free("grok-4.5-build-free"), true);
}

#[test]
fn test_pricing_default_fallback() {
    let matched = pricing::match_model("totally-unknown-model-xyz");
    assert_eq!(matched, "default");
    assert_eq!(pricing::is_free("default"), false);
    assert!(pricing::is_estimated("totally-unknown-model-xyz"));
}

#[test]
fn test_pricing_calc_claude_opus() {
    let cost = pricing::calc_cost(76498, 63838, 222615, 1615445, "claude-opus-4-2026");
    // 76498*15 + 63838*75 + 222615*18.75 + 1615445*1.5 = 12,532,518.75 (per million)
    let expected = 12.53251875;
    assert!((cost - expected).abs() < 0.0001, "cost={} expected={}", cost, expected);
}

#[test]
fn test_pricing_calc_supplier_claude_opus() {
    let cost = pricing::calc_cost(2, 272, 350, 413851, "claude-opus-4-8");
    assert!(
        (cost - 0.215923).abs() < f64::EPSILON,
        "cost={} expected=0.215923",
        cost
    );
}

#[test]
fn test_pricing_calc_claude_fable() {
    let cost = pricing::calc_cost(2, 272, 350, 413851, "claude-fable-5-20260609");
    assert!(
        (cost - 0.431846).abs() < f64::EPSILON,
        "cost={} expected=0.431846",
        cost
    );
}

#[test]
fn test_pricing_free_cost_zero() {
    let cost = pricing::calc_cost(1000, 2000, 0, 5000, "grok-4.5-build-free");
    assert_eq!(cost, 0.0);
}

// ═══════════════════════════════════════════════════════
// Aggregator / 聚合器
// ═══════════════════════════════════════════════════════

#[test]
fn test_aggregator_dedup_same_key_once() {
    let events = vec![ev(HashMap::new()), ev(HashMap::new())];
    let snap = aggregator::aggregate(&events);
    assert_eq!(snap.tools.get("claude").unwrap().tokens.input, 100);
}

#[test]
fn test_aggregator_dedup_keeps_later_complete_streaming_event() {
    let early = ev(HashMap::from([
        ("dedupe_key", "streaming-message"),
        ("input", "16896"),
    ]));
    let mut complete = ev(HashMap::from([
        ("dedupe_key", "streaming-message"),
        ("input", "41709"),
        ("output", "108"),
        ("cache_read", "38016"),
    ]));
    complete.timestamp = 1;

    let snap = aggregator::aggregate(&[early, complete]);
    let tokens = &snap.tools.get("claude").unwrap().tokens;
    assert_eq!(tokens.input, 41709);
    assert_eq!(tokens.output, 108);
    assert_eq!(tokens.cache_read, 38016);
    assert_eq!(tokens.total, 79833);
}

#[test]
fn test_aggregator_dedup_keeps_more_complete_same_timestamp_event() {
    let early = ev(HashMap::from([
        ("dedupe_key", "same-timestamp-message"),
        ("input", "10"),
    ]));
    let complete = ev(HashMap::from([
        ("dedupe_key", "same-timestamp-message"),
        ("input", "10"),
        ("output", "20"),
        ("cache_read", "30"),
    ]));

    let snap = aggregator::aggregate(&[early, complete]);
    assert_eq!(snap.tools.get("claude").unwrap().total, 60);
}

#[test]
fn test_aggregator_per_tool_and_grand() {
    let events = vec![
        ev(HashMap::from([("tool", "claude"), ("dedupe_key", "a"), ("input", "100")])),
        ev(HashMap::from([("tool", "grok"), ("model", "grok-4.5-build-free"), ("dedupe_key", "b"), ("input", "200")])),
    ];
    let snap = aggregator::aggregate(&events);
    assert_eq!(snap.tools.get("claude").unwrap().tokens.input, 100);
    assert_eq!(snap.tools.get("grok").unwrap().tokens.input, 200);
    assert_eq!(snap.grand.tokens.input, 300);
}

#[test]
fn test_aggregator_session_count() {
    let events = vec![
        ev(HashMap::from([("dedupe_key", "x"), ("session_id", "s1")])),
        ev(HashMap::from([("dedupe_key", "y"), ("session_id", "s1")])),
        ev(HashMap::from([("dedupe_key", "z"), ("session_id", "s2")])),
    ];
    let snap = aggregator::aggregate(&events);
    assert_eq!(snap.tools.get("claude").unwrap().session_count, 2);
}

#[test]
fn test_aggregator_estimated_flag() {
    let events = vec![
        ev(HashMap::from([("tool", "codex"), ("model", "gpt-5.6-terra"), ("dedupe_key", "e")])),
    ];
    let snap = aggregator::aggregate(&events);
    assert_eq!(snap.tools.get("codex").unwrap().estimated, true);
    assert_eq!(snap.grand.estimated, true);
}

#[test]
fn test_aggregator_by_day() {
    let today_key = chrono::Local::now().format("%Y-%m-%d").to_string();
    let yesterday_key = (chrono::Local::now() - chrono::Duration::days(1))
        .format("%Y-%m-%d").to_string();

    let events = vec![
        ev(HashMap::from([("dedupe_key", "d1"), ("input", "100"), ("tool", "claude"), ("day_key", &today_key)])),
        ev(HashMap::from([("dedupe_key", "d2"), ("input", "400"), ("tool", "codex"), ("model", "gpt-5"), ("day_key", &yesterday_key)])),
    ];
    let snap = aggregator::aggregate(&events);

    assert!(snap.by_day.contains_key(&today_key));
    assert!(snap.by_day.contains_key(&yesterday_key));
    assert_eq!(snap.by_day[&today_key].total, 100);
    assert_eq!(snap.by_day[&yesterday_key].total, 400);
    assert_eq!(snap.by_day[&today_key].tools.get("claude").unwrap().total, 100);
    assert_eq!(snap.by_day[&yesterday_key].tools.get("codex").unwrap().total, 400);
}

#[test]
fn test_aggregator_period() {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let yesterday = (chrono::Local::now() - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();
    let three_days_ago = (chrono::Local::now() - chrono::Duration::days(3)).format("%Y-%m-%d").to_string();

    let events = vec![
        ev(HashMap::from([("dedupe_key", "t"), ("input", "100"), ("tool", "claude"), ("day_key", &today)])),
        ev(HashMap::from([("dedupe_key", "y1"), ("input", "200"), ("tool", "claude"), ("day_key", &yesterday)])),
        ev(HashMap::from([("dedupe_key", "y3"), ("input", "300"), ("model", "grok-4.5-build-free"), ("tool", "grok"), ("day_key", &three_days_ago)])),
    ];
    let snap = aggregator::aggregate(&events);

    // today
    assert_eq!(snap.period.today.total, 100);
    assert_eq!(snap.period.today_key, today);

    // last7 = sum of events within 7 days = 100 + 200 + 300 = 600
    assert_eq!(snap.period.last7.total, 600);
}

#[test]
fn test_build_period_uses_supplied_today_key_for_day_window() {
    let mut by_day = HashMap::new();
    by_day.insert(
        "2024-02-23".to_string(),
        DayData {
            tokens: ToolTokens {
                input: 10,
                total: 10,
                ..Default::default()
            },
            total: 10,
            cost: 0.1,
            ..Default::default()
        },
    );
    by_day.insert(
        "2024-02-29".to_string(),
        DayData {
            tokens: ToolTokens {
                input: 70,
                total: 70,
                ..Default::default()
            },
            total: 70,
            cost: 0.7,
            ..Default::default()
        },
    );

    let period = aggregator::build_period(&by_day, "2024-02-29");

    assert_eq!(period.today_key, "2024-02-29");
    assert_eq!(period.days.len(), 7);
    assert_eq!(period.days.first().unwrap().date, "2024-02-23");
    assert_eq!(period.days.last().unwrap().date, "2024-02-29");
    assert_eq!(period.today.total, 70);
    assert_eq!(period.last7.total, 80);
    assert!((period.last7_cost - 0.8).abs() < f64::EPSILON);
}

// ═══════════════════════════════════════════════════════
// JSONL / 采集器
// ═══════════════════════════════════════════════════════

#[test]
fn test_jsonl_read_empty_file() {
    let p = tmp_file("empty.jsonl", &[]);
    let result = jsonl::read_jsonl(&p);
    assert_eq!(result.len(), 0);
}

#[test]
fn test_jsonl_read_valid_lines() {
    let p = tmp_file("valid.jsonl", &[
        serde_json::json!({"a": 1}),
        serde_json::json!({"b": 2}),
    ]);
    let result = jsonl::read_jsonl(&p);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["a"], 1);
}

#[test]
fn test_jsonl_skip_empty_lines() {
    let path = {
        let dir = std::env::temp_dir().join(format!("tokenrec-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("mixed.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, "{{\"a\":1}}").unwrap();
        writeln!(f, "").unwrap();
        writeln!(f, "{{\"b\":2}}").unwrap();
        p
    };
    let result = jsonl::read_jsonl(&path);
    assert_eq!(result.len(), 2);
}

fn codex_token_count(last: serde_json::Value, total: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "type": "event_msg",
        "timestamp": "2026-07-30T12:00:00Z",
        "payload": {
            "type": "token_count",
            "info": {
                "last_token_usage": last,
                "total_token_usage": total
            }
        }
    })
}

fn codex_session_meta() -> serde_json::Value {
    serde_json::json!({
        "type": "session_meta",
        "timestamp": "2026-07-30T12:00:00Z",
        "payload": { "model": "gpt-5", "session_id": "codex-test" }
    })
}

#[test]
fn test_codex_complete_replay_counted_once_and_reasoning_is_output() {
    let last = serde_json::json!({
        "input_tokens": 100,
        "cached_input_tokens": 20,
        "cache_write_input_tokens": 30,
        "output_tokens": 40,
        "reasoning_output_tokens": 50,
        "total_tokens": 240
    });
    let total = serde_json::json!({
        "input_tokens": 100,
        "cached_input_tokens": 20,
        "cache_write_input_tokens": 30,
        "output_tokens": 40,
        "reasoning_output_tokens": 50,
        "total_tokens": 240
    });
    let p = tmp_file("codex-complete-replay.jsonl", &[
        codex_session_meta(),
        codex_token_count(last.clone(), total.clone()),
        codex_token_count(last, total),
    ]);

    let events = collectors::parse_codex_file(&p);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event.input, 80);
    assert_eq!(event.cache_write, 30);
    assert_eq!(event.cache_read, 20);
    assert_eq!(event.output, 90, "推理 token 必须计入输出");
    assert_eq!(event.cost, pricing::calc_cost(80, 90, 30, 20, "gpt-5"));
}

#[test]
fn test_codex_same_total_with_different_last_is_not_deduplicated() {
    let total = serde_json::json!({
        "input_tokens": 300,
        "cached_input_tokens": 0,
        "cache_write_input_tokens": 0,
        "output_tokens": 0,
        "reasoning_output_tokens": 0,
        "total_tokens": 300
    });
    let p = tmp_file("codex-same-total-different-last.jsonl", &[
        codex_session_meta(),
        codex_token_count(serde_json::json!({
            "input_tokens": 100, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
            "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": 100
        }), total.clone()),
        codex_token_count(serde_json::json!({
            "input_tokens": 200, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
            "output_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": 200
        }), total),
    ]);

    let events = collectors::parse_codex_file(&p);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].input, 300);
}

#[test]
fn test_grok_reasoning_is_output() {
    let p = tmp_file("grok-reasoning.jsonl", &[serde_json::json!({
        "timestamp": 1785412800,
        "params": {
            "update": {
                "sessionUpdate": "turn_completed",
                "usage": {
                    "modelUsage": {
                        "grok-4": {
                            "inputTokens": 100,
                            "cachedReadTokens": 20,
                            "outputTokens": 30,
                            "reasoningTokens": 40
                        }
                    }
                }
            }
        }
    })]);

    let events = collectors::parse_grok_file(&p);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].input, 80);
    assert_eq!(events[0].output, 70, "推理 token 必须计入输出");
    assert_eq!(events[0].cost, pricing::calc_cost(80, 70, 0, 20, "grok-4"));
}

// ── TeleAgent 日志采集 ──

fn tmp_raw(name: &str, content: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tokenrec-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn test_teleagent_usage_enqueue_parsed_and_deduped() {
    let p = tmp_raw(
        "ais-2026-12-22-v-3.3.0.000.log",
        concat!(
            "[2026-12-22T13:20:47.955Z] [INFO] 2026-12-22 21:20:47.955|-|[usage_enqueue] session_id=\"ses_a\" message_id=\"msg_1\" provider_id=\"p\" model_id=\"deepseek-v4.1-flash-1214-free\" input=65532 output=637 total=66169 persisted=true\n",
            "[2026-12-22T13:20:48.000Z] [INFO] 2026-12-22 21:20:48.000|-|[usage_observed] session_id=\"ses_a\" message_id=\"msg_1\" provider_id=\"p\" model_id=\"deepseek-v4.1-flash-1214-free\" recorder_enabled=true\n",
            "[2026-12-22T14:44:04.849Z] [INFO] 2026-12-22 22:44:04.849|-|[usage_enqueue] session_id=\"ses_a\" message_id=\"msg_1\" provider_id=\"p\" model_id=\"deepseek-v4.1-flash-1214-free\" input=65532 output=637 total=66169 persisted=true\n",
            "[2026-12-22T14:45:00.000Z] [INFO] 2026-12-22 22:45:00.000|-|[usage_enqueue] session_id=\"ses_a\" message_id=\"msg_2\" provider_id=\"p\" model_id=\"deepseek-v4.1-flash-1214-free\" input=100 output=50 total=150 persisted=true\n",
        ),
    );

    let events = collectors::parse_teleagent_file(&p);
    assert_eq!(events.len(), 2, "重复 enqueue 与 usage_observed 行应忽略");

    let first = &events[0];
    assert_eq!(first.tool, "teleagent");
    assert_eq!(first.model, "deepseek-v4.1-flash-1214-free");
    assert_eq!(first.input, 65532);
    assert_eq!(first.output, 637);
    assert_eq!(first.session_id, "ses_a");
    assert_eq!(first.dedupe_key, "teleagent:msg_1");
    assert_eq!(
        first.timestamp,
        chrono::DateTime::parse_from_rfc3339("2026-12-22T13:20:47.955Z")
            .unwrap()
            .timestamp_millis()
    );
    let expected_day = chrono::DateTime::parse_from_rfc3339("2026-12-22T13:20:47.955Z")
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string();
    assert_eq!(first.day_key, expected_day);
    assert_eq!(first.cost, 0.0, "免费模型费用为 0");
    assert!(!first.estimated);

    assert_eq!(events[1].dedupe_key, "teleagent:msg_2");
    assert_eq!(events[1].input, 100);
    assert_eq!(events[1].output, 50);
}

#[test]
fn test_pricing_teleagent_free_model() {
    assert!(pricing::is_free("deepseek-v4.1-flash-1214-free"));
    assert_eq!(
        pricing::match_model("deepseek-v4.1-flash-1214-free"),
        "deepseek-v4.1-flash-1214-free"
    );
    assert!(!pricing::is_estimated("deepseek-v4.1-flash-1214-free"));
}

// ── 千问办公 / 商汤小浣熊 采集 ──

#[test]
fn test_qwenwork_db_parses_message_tokens() {
    let dir = std::env::temp_dir().join(format!("tokenrec-qwen-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let db = dir.join("qwenwork.db");
    let _ = std::fs::remove_file(&db);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
             CREATE TABLE session (id TEXT PRIMARY KEY, cost REAL, tokens_input INTEGER);",
        )
        .unwrap();
        let insert = "INSERT INTO message (id, session_id, time_created, data) VALUES (?1, ?2, ?3, ?4)";
        conn.execute(insert, rusqlite::params!["msg_a", "ses_1", 1797766594984i64,
            r#"{"role":"assistant","modelID":"deepseek-flash","cost":0.1,"time":{"created":1797766594984},"tokens":{"total":1265,"input":1000,"output":50,"reasoning":10,"cache":{"write":5,"read":200}}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_user", "ses_1", 1797766594900i64,
            r#"{"role":"user","modelID":"deepseek-flash"}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_zero", "ses_1", 1797766595000i64,
            r#"{"role":"assistant","modelID":"deepseek-flash","tokens":{"total":0,"input":0,"output":0,"reasoning":0,"cache":{"write":0,"read":0}}}"#]).unwrap();
    }

    let events = collectors::parse_qwenwork_db(&db);
    assert_eq!(events.len(), 1, "只保留有 token 的 assistant 消息");
    let e = &events[0];
    assert_eq!(e.tool, "qwenwork");
    assert_eq!(e.model, "qwenwork-deepseek-flash");
    assert_eq!(e.input, 1000);
    assert_eq!(e.output, 60, "推理 token 计入输出");
    assert_eq!(e.cache_write, 5);
    assert_eq!(e.cache_read, 200);
    assert_eq!(e.session_id, "ses_1");
    assert_eq!(e.dedupe_key, "qwenwork:msg_a");
    assert_eq!(e.timestamp, 1797766594984);
    assert_eq!(e.cost, pricing::calc_cost(1000, 60, 5, 200, "qwenwork-deepseek-flash"));
    assert!(!e.estimated);
}

#[test]
fn test_freecode_db_parses_session_message_tokens() {
    let dir = std::env::temp_dir().join(format!("tokenrec-freecode-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let db = dir.join("opencode.db");
    let _ = std::fs::remove_file(&db);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE TABLE session_part (message_id TEXT, ordinal INTEGER, type TEXT, data TEXT);",
        )
        .unwrap();
        let insert = "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
        conn.execute(insert, rusqlite::params!["msg_a", "ses_1", "assistant", 10i64, 1798390600956i64, 1798390620977i64,
            r#"{"time":{"created":1798390600956},"agent":"build","model":{"id":"free","providerID":"freecode","variant":"default"},"content":[],"finish":"tool-calls","cost":0,"tokens":{"input":48785,"output":1300,"reasoning":23,"cache":{"read":0,"write":0}}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_user", "ses_1", "user", 9i64, 1798390600000i64, 1798390600000i64,
            r#"{"time":{"created":1798390600000},"model":{"id":"free","providerID":"freecode"}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_compaction", "ses_1", "compaction", 11i64, 1798390690000i64, 1798390691000i64,
            r#"{"time":{"created":1798390690000},"model":{"id":"free","providerID":"freecode"},"tokens":{"input":100,"output":10}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_zero", "ses_1", "assistant", 12i64, 1798390700000i64, 1798390701000i64,
            r#"{"time":{"created":1798390700000},"model":{"id":"free","providerID":"freecode"},"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_notokens", "ses_1", "assistant", 13i64, 1798390710000i64, 1798390711000i64,
            r#"{"time":{"created":1798390710000},"model":{"id":"free","providerID":"freecode"}}"#]).unwrap();
    }

    let events = collectors::parse_freecode_db(&db);
    assert_eq!(events.len(), 1, "只保留有 token 的 assistant 消息");
    let e = &events[0];
    assert_eq!(e.tool, "freecode");
    assert_eq!(e.model, "freecode-free");
    assert_eq!(e.input, 48785);
    assert_eq!(e.output, 1323, "推理 token 计入输出");
    assert_eq!(e.cache_write, 0);
    assert_eq!(e.cache_read, 0);
    assert_eq!(e.session_id, "ses_1");
    assert_eq!(e.dedupe_key, "freecode:msg_a");
    assert_eq!(e.timestamp, 1798390600956);
    assert_eq!(e.cost, pricing::calc_cost(48785, 1323, 0, 0, "freecode-free"));
    assert!(e.estimated);
    assert!(e.day_key.starts_with("2026-12-"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_freecode_db_falls_back_to_legacy_message_table() {
    let dir = std::env::temp_dir().join(format!("tokenrec-freecode-legacy-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let db = dir.join("opencode.db");
    let _ = std::fs::remove_file(&db);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);",
        )
        .unwrap();
        let insert = "INSERT INTO message (id, session_id, time_created, data) VALUES (?1, ?2, ?3, ?4)";
        conn.execute(insert, rusqlite::params!["msg_old", "ses_old", 1798000000000i64,
            r#"{"role":"assistant","modelID":"free","providerID":"freecode","time":{"created":1798000000000},"tokens":{"input":1000,"output":50,"reasoning":5,"cache":{"read":20,"write":10}}}"#]).unwrap();
        conn.execute(insert, rusqlite::params!["msg_old_user", "ses_old", 1798000000001i64,
            r#"{"role":"user","modelID":"free"}"#]).unwrap();
    }
    let events = collectors::parse_freecode_db(&db);
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!(e.tool, "freecode");
    assert_eq!(e.model, "freecode-free");
    assert_eq!(e.input, 1000);
    assert_eq!(e.output, 55);
    assert_eq!(e.cache_write, 10);
    assert_eq!(e.cache_read, 20);
    assert_eq!(e.dedupe_key, "freecode:msg_old");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_qwenwork_pricing_matches_recorded_billing() {
    assert_eq!(pricing::match_model("qwenwork-deepseek-flash"), "qwenwork-deepseek-flash");
    let cost = pricing::calc_cost(1_000_000, 1_000_000, 0, 1_000_000, "qwenwork-deepseek-flash");
    assert!((cost - 0.753).abs() < 1e-9, "cost={}", cost);
    assert!(!pricing::is_estimated("qwenwork-deepseek-flash"));
    assert!(pricing::is_free("qwenwork-flash"));
    assert!(pricing::is_free("qwenwork-pro"));
}

#[test]
fn test_raccoon_session_usage_parsed() {
    let dir = std::env::temp_dir().join(format!("tokenrec-raccoon-test-{}/sess-x", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("session.jsonl");
    std::fs::write(
        &p,
        concat!(
            r#"{"type":"request/header","seq":11,"time":1797857022982,"data":{"header":{"config":{"model":"raccoon-090dd3"}}}}"#,
            "\n",
            r#"{"type":"assistant/message","seq":16,"time":1797857030571,"data":{"message":{"role":"assistant","usage":{"prompt_tokens":15800,"completion_tokens":291,"total_tokens":16091}}}}"#,
            "\n",
            r#"{"type":"assistant/message","seq":17,"time":1797857031000,"data":{"message":{"role":"assistant","usage":{"prompt_tokens":19148,"completion_tokens":309,"total_tokens":19457}}}}"#,
            "\n",
            r#"{"type":"assistant/message","seq":18,"time":1797857032000,"data":{"message":{"role":"assistant","usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}}}}"#,
        ),
    )
    .unwrap();

    let events = collectors::parse_raccoon_file(&p);
    assert_eq!(events.len(), 2, "零用量消息应忽略");
    let e = &events[0];
    assert_eq!(e.tool, "raccoon");
    assert_eq!(e.model, "raccoon-090dd3");
    assert_eq!(e.input, 15800);
    assert_eq!(e.output, 291);
    assert_eq!(e.timestamp, 1797857030571);
    assert_eq!(e.session_id, "sess-x");
    assert_eq!(e.dedupe_key, "raccoon:sess-x:16");
    assert!(e.estimated, "内部模型无公开单价，按默认费率估算");
    assert_eq!(e.cost, pricing::calc_cost(15800, 291, 0, 0, "raccoon-090dd3"));
    assert_eq!(events[1].dedupe_key, "raccoon:sess-x:17");
    assert_eq!(events[1].input, 19148);
}

// ── 按日历史合并语义 ──

fn day_tool(total: u64, cost: f64) -> token_record_lib::core::types::DayToolStat {
    token_record_lib::core::types::DayToolStat {
        input: total,
        output: 0,
        cache_write: 0,
        cache_read: 0,
        total,
        cost,
        estimated: false,
    }
}

fn day_data(tool: &str, total: u64, cost: f64) -> token_record_lib::core::types::DayData {
    let mut d = token_record_lib::core::types::DayData::default();
    d.tools.insert(tool.to_string(), day_tool(total, cost));
    d.total = total;
    d.cost = cost;
    d
}

#[test]
fn test_history_merge_new_day_added() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    let by_day = HashMap::from([("2026-07-28".to_string(), day_data("claude", 100, 1.0))]);
    history::merge(&mut hist, &by_day, 1000);
    assert_eq!(hist["2026-07-28"].tools["claude"].total, 100);
    assert_eq!(hist["2026-07-28"].updated_at, 1000);
}

#[test]
fn test_history_merge_pruned_day_kept() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    let old = HashMap::from([("2026-06-01".to_string(), day_data("codex", 500, 5.0))]);
    history::merge(&mut hist, &old, 1);
    // 源清理后，当前扫描不再包含 2026-06-01
    let now = HashMap::from([("2026-07-28".to_string(), day_data("codex", 100, 1.0))]);
    history::merge(&mut hist, &now, 2);
    assert_eq!(hist["2026-06-01"].tools["codex"].total, 500, "被源清理的天必须保留");
    assert_eq!(hist["2026-07-28"].tools["codex"].total, 100);
}

#[test]
fn test_history_merge_growth_replaces_shrink_keeps() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    let first = HashMap::from([("2026-07-28".to_string(), day_data("pi", 300, 3.0))]);
    history::merge(&mut hist, &first, 1);
    // 正常追加：磁盘值增大 → 覆盖
    let grow = HashMap::from([("2026-07-28".to_string(), day_data("pi", 450, 4.5))]);
    history::merge(&mut hist, &grow, 2);
    assert_eq!(hist["2026-07-28"].tools["pi"].total, 450);
    // 源被部分清理：磁盘值变小 → 保留较大已记录值
    let shrink = HashMap::from([("2026-07-28".to_string(), day_data("pi", 50, 0.5))]);
    history::merge(&mut hist, &shrink, 3);
    assert_eq!(hist["2026-07-28"].tools["pi"].total, 450, "缩水的磁盘值不得覆盖历史");
}

#[test]
fn test_history_merge_multi_tool_same_day() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    let a = HashMap::from([("2026-07-28".to_string(), day_data("claude", 100, 1.0))]);
    history::merge(&mut hist, &a, 1);
    let b = HashMap::from([("2026-07-28".to_string(), day_data("grok", 200, 2.0))]);
    history::merge(&mut hist, &b, 2);
    assert_eq!(hist["2026-07-28"].tools["claude"].total, 100);
    assert_eq!(hist["2026-07-28"].tools["grok"].total, 200);
}

#[test]
fn test_history_merge_network_provider_overwrites_and_removes() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    let first = HashMap::from([(
        "2026-12-24".to_string(),
        day_data("provider:anthropic", 500, 5.0),
    )]);
    history::merge(&mut hist, &first, 1);
    assert_eq!(hist["2026-12-24"].tools["provider:anthropic"].total, 500);

    // 网络工具历史完全以实时扫描为准：值变小也覆盖（例如部分记录被台账抑制/文件被精简）。
    let smaller = HashMap::from([(
        "2026-12-24".to_string(),
        day_data("provider:anthropic", 200, 2.0),
    )]);
    history::merge(&mut hist, &smaller, 2);
    assert_eq!(hist["2026-12-24"].tools["provider:anthropic"].total, 200);

    // 实时扫描里不再出现该 provider → 从历史移除，避免去重后仍留旧条目双计。
    let gone = HashMap::from([("2026-12-24".to_string(), day_data("claude", 200, 2.0))]);
    history::merge(&mut hist, &gone, 3);
    assert!(!hist["2026-12-24"].tools.contains_key("provider:anthropic"));
    assert_eq!(hist["2026-12-24"].tools["claude"].total, 200);

    // 仅含被移除 provider 的日期，若实时也无该日期，则整日清理。
    let mut hist2 = history::History::new();
    history::merge(
        &mut hist2,
        &HashMap::from([(
            "2026-12-25".to_string(),
            day_data("provider:openai", 900, 9.0),
        )]),
        1,
    );
    history::merge(&mut hist2, &HashMap::new(), 2);
    assert!(!hist2.contains_key("2026-12-25"));
}

#[test]
fn test_history_merge_network_dedupe_keeps_local_and_drops_provider_copy() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    // 第一轮：只有网络记录（本地日志尚未写入）。
    history::merge(
        &mut hist,
        &HashMap::from([(
            "2026-12-27".to_string(),
            day_data("provider:codex", 400, 4.0),
        )]),
        1,
    );
    // 第二轮：本地 Codex 日志到达，网络记录被同日去重抑制，只剩本地 codex。
    history::merge(
        &mut hist,
        &HashMap::from([("2026-12-27".to_string(), day_data("codex", 400, 4.0))]),
        2,
    );
    assert!(!hist["2026-12-27"].tools.contains_key("provider:codex"));
    assert_eq!(hist["2026-12-27"].tools["codex"].total, 400);

    // 且本地工具仍保留“较大值不被清理缩水”的旧语义。
    let shrink = HashMap::from([("2026-12-27".to_string(), day_data("codex", 50, 0.5))]);
    history::merge(&mut hist, &shrink, 3);
    assert_eq!(hist["2026-12-27"].tools["codex"].total, 400);
}

#[test]
fn test_merge_with_local_dedupes_and_persists_ledger() {
    use token_record_lib::core::proxy_usage;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ENV_LOCK.lock().unwrap();
    let old_env = std::env::var_os("TOKENREC_CONFIG_DIR");

    let dir = std::env::temp_dir().join(format!(
        "tokenrec-proxy-merge-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("TOKENREC_CONFIG_DIR", &dir);

    let mut usage = std::fs::File::create(dir.join("proxy_usage.jsonl")).unwrap();
    writeln!(usage, r#"{{"tool":"provider:anthropic","model":"anthropic/claude-sonnet-4-20250514","model_label":"claude-sonnet-4-20250514","input":100,"output":20,"cost":0.01,"day_key":"2026-12-27","dedupe_key":"network:anthropic:msg_abc","timestamp":1798363717677}}"#).unwrap();
    writeln!(usage, r#"{{"tool":"provider:anthropic","model":"anthropic/claude-sonnet-4-20250514","model_label":"claude-sonnet-4-20250514","input":50,"output":5,"cost":0.005,"day_key":"2026-12-27","dedupe_key":"network:anthropic:msg_other","timestamp":1798363718000}}"#).unwrap();
    writeln!(usage, r#"{{"tool":"provider:codex","model":"codex/gpt-5","model_label":"gpt-5","input":400,"output":40,"cost":0.02,"day_key":"2026-12-27","dedupe_key":"network:codex:resp_1","timestamp":1798363719000}}"#).unwrap();
    drop(usage);

    let event = |tool: &str, dedupe_key: &str, day_key: &str| token_record_lib::core::types::TokenEvent {
        tool: tool.to_string(),
        model: "m".to_string(),
        model_label: "m".to_string(),
        input: 1,
        output: 1,
        cache_write: 0,
        cache_read: 0,
        cost: 0.0,
        estimated: false,
        day_key: day_key.to_string(),
        dedupe_key: dedupe_key.to_string(),
        session_id: String::new(),
        timestamp: 0,
    };

    let local = vec![
        event("claude", "claude:msg_abc:req_123", "2026-12-27"),
        event("codex", "codex:sess:2026-12-27", "2026-12-27"),
    ];
    let merged = proxy_usage::merge_with_local(local);
    let keys: Vec<&str> = merged.iter().map(|e| e.dedupe_key.as_str()).collect();
    assert_eq!(keys.len(), 3, "keys={:?}", keys);
    assert!(keys.contains(&"claude:msg_abc:req_123"));
    assert!(keys.contains(&"codex:sess:2026-12-27"));
    assert!(keys.contains(&"network:anthropic:msg_other"));
    assert!(!keys.contains(&"network:anthropic:msg_abc"));
    assert!(!keys.contains(&"network:codex:resp_1"));

    let ledger = std::fs::read_to_string(dir.join("proxy-dedupe.txt")).unwrap();
    assert!(ledger.contains("network:anthropic:msg_abc"));
    assert!(ledger.contains("network:codex:resp_1"));
    assert!(!ledger.contains("network:anthropic:msg_other"));

    // 本地日志随后被清理：已入台账的网络事件不再冒出来，只有未被抑制的那条保留。
    let second = proxy_usage::merge_with_local(Vec::new());
    let keys: Vec<&str> = second.iter().map(|e| e.dedupe_key.as_str()).collect();
    assert_eq!(keys, vec!["network:anthropic:msg_other"]);

    match old_env {
        Some(v) => std::env::set_var("TOKENREC_CONFIG_DIR", v),
        None => std::env::remove_var("TOKENREC_CONFIG_DIR"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_history_correct_codex_records_allows_verified_decrease() {
    use token_record_lib::core::history;
    let mut hist = history::History::new();
    history::merge(
        &mut hist,
        &HashMap::from([("2026-07-28".to_string(), day_data("codex", 900, 9.0))]),
        1,
    );
    let visible = HashMap::from([("2026-07-28".to_string(), day_data("codex", 600, 6.0))]);

    assert!(history::correct_codex_records(&mut hist, &visible, 2));
    assert_eq!(hist["2026-07-28"].tools["codex"].total, 600);
    assert_eq!(hist["2026-07-28"].tools["codex"].cost, 6.0);
}

#[test]
fn test_preferences_deserialize_partial_and_legacy_snake_case() {
    use token_record_lib::core::types::Preferences;

    // 只带 compact 的局部对象：其余字段取默认值（此前会因缺 openAtLogin 反序列化失败）
    let partial: Preferences = serde_json::from_str(r#"{"compact":true}"#).unwrap();
    assert!(partial.compact);
    assert!(!partial.open_at_login);
    assert!(!partial.version.is_empty());

    // 旧版前端写下的 snake_case 字段不报错、不丢 version
    let legacy: Preferences =
        serde_json::from_str(r#"{"compact":false,"open_at_login":false,"version":"1.6.5"}"#).unwrap();
    assert!(!legacy.compact);
    assert!(!legacy.open_at_login);
    assert_eq!(legacy.version, "1.6.5");
}
