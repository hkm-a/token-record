//! 定价：编译期复用仓库唯一的 `src-tauri/pricing.json`（不复制第二份表），
//! 并支持与主程序相同语义的用户覆盖文件。

use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

const PRICING_JSON: &str = include_str!("../../../src-tauri/pricing.json");

#[derive(Debug, Clone)]
pub struct Entry {
    pub input: f64,
    pub output: f64,
    pub cache_write: f64,
    pub cache_read: f64,
    pub free: bool,
    pub estimated: bool,
}

struct Table {
    models: HashMap<String, Entry>,
    default: Entry,
}

static TABLE: OnceLock<Table> = OnceLock::new();

fn override_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("TOKENREC_PRICING_OVERRIDE") {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    dirs::home_dir().map(|h| h.join(".token-record").join("pricing.override.json"))
}

fn entry_from_json(obj: &serde_json::Map<String, Value>) -> Entry {
    Entry {
        input: obj.get("input").and_then(Value::as_f64).unwrap_or(15.0),
        output: obj.get("output").and_then(Value::as_f64).unwrap_or(75.0),
        cache_write: obj.get("cacheWrite").and_then(Value::as_f64).unwrap_or(15.0),
        cache_read: obj.get("cacheRead").and_then(Value::as_f64).unwrap_or(7.5),
        free: obj.get("free").and_then(Value::as_bool).unwrap_or(false),
        estimated: obj.get("estimated").and_then(Value::as_bool).unwrap_or(false),
    }
}

fn merge_fields(target: &mut Entry, obj: &serde_json::Map<String, Value>) {
    if let Some(v) = obj.get("input").and_then(Value::as_f64) {
        target.input = v;
    }
    if let Some(v) = obj.get("output").and_then(Value::as_f64) {
        target.output = v;
    }
    if let Some(v) = obj.get("cacheWrite").and_then(Value::as_f64) {
        target.cache_write = v;
    }
    if let Some(v) = obj.get("cacheRead").and_then(Value::as_f64) {
        target.cache_read = v;
    }
    if let Some(v) = obj.get("free").and_then(Value::as_bool) {
        target.free = v;
    }
    if let Some(v) = obj.get("estimated").and_then(Value::as_bool) {
        target.estimated = v;
    }
}

fn load_table() -> Table {
    let mut models = HashMap::new();
    let mut default = Entry {
        input: 15.0,
        output: 75.0,
        cache_write: 15.0,
        cache_read: 7.5,
        free: false,
        estimated: true,
    };

    if let Ok(val) = serde_json::from_str::<Value>(PRICING_JSON) {
        if let Some(map) = val.get("models").and_then(Value::as_object) {
            for (key, entry) in map {
                if let Some(obj) = entry.as_object() {
                    models.insert(key.clone(), entry_from_json(obj));
                }
            }
        }
        if let Some(obj) = val.get("default").and_then(Value::as_object) {
            default = entry_from_json(obj);
        }
    }

    if let Some(path) = override_path() {
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<Value>(&text) {
                Ok(val) => {
                    if let Some(map) = val.get("models").and_then(Value::as_object) {
                        for (key, entry) in map {
                            let Some(obj) = entry.as_object() else { continue };
                            let mut merged = models
                                .get(key)
                                .cloned()
                                .unwrap_or_else(|| entry_from_json(obj));
                            merge_fields(&mut merged, obj);
                            models.insert(key.clone(), merged);
                        }
                    }
                    if let Some(obj) = val.get("default").and_then(Value::as_object) {
                        merge_fields(&mut default, obj);
                    }
                }
                Err(e) => eprintln!("[trproxy] 价目覆盖文件解析失败，已忽略 {}: {}", path.display(), e),
            }
        }
    }

    Table { models, default }
}

fn table() -> &'static Table {
    TABLE.get_or_init(load_table)
}

/// 与主程序一致：最长子串匹配模型名。
pub fn match_model(model: &str) -> Option<&'static str> {
    let t = table();
    let mut best: Option<&'static str> = None;
    for key in t.models.keys() {
        if model.contains(key.as_str()) {
            match best {
                Some(b) if b.len() >= key.len() => {}
                _ => best = Some(key.as_str()),
            }
        }
    }
    best
}

fn entry_for(model: &str) -> &'static Entry {
    let t = table();
    match_model(model).and_then(|k| t.models.get(k)).unwrap_or(&t.default)
}

pub fn is_free(model: &str) -> bool {
    entry_for(model).free
}

pub fn is_estimated(model: &str) -> bool {
    entry_for(model).estimated
}

pub fn calc_cost(input: u64, output: u64, cache_write: u64, cache_read: u64, model: &str) -> f64 {
    let e = entry_for(model);
    if e.free {
        return 0.0;
    }
    (input as f64 / 1_000_000.0) * e.input
        + (output as f64 / 1_000_000.0) * e.output
        + (cache_write as f64 / 1_000_000.0) * e.cache_write
        + (cache_read as f64 / 1_000_000.0) * e.cache_read
}
