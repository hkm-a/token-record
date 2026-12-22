use super::types::PricingEntry;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

/// 编译时嵌入 pricing.json
const PRICING_JSON: &str = include_str!("../../pricing.json");

struct Pricing {
    entries: HashMap<String, PricingEntry>,
    default_entry: PricingEntry,
}

static PRICING: OnceLock<Pricing> = OnceLock::new();

fn parse_entry(key: &str, e: &serde_json::Map<String, serde_json::Value>) -> PricingEntry {
    PricingEntry {
        model: key.to_string(),
        input: e.get("input").and_then(|v| v.as_f64()).unwrap_or(15.0),
        output: e.get("output").and_then(|v| v.as_f64()).unwrap_or(75.0),
        cache_write: e.get("cacheWrite").and_then(|v| v.as_f64()).unwrap_or(15.0),
        cache_read: e.get("cacheRead").and_then(|v| v.as_f64()).unwrap_or(7.5),
        free: e.get("free").and_then(|v| v.as_bool()).unwrap_or(false),
        estimated: e.get("estimated").and_then(|v| v.as_bool()).unwrap_or(false),
    }
}

/// 用户价目覆盖文件：TOKENREC_PRICING_OVERRIDE 优先，否则 ~/.token-record/pricing.override.json。
fn override_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("TOKENREC_PRICING_OVERRIDE") {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    dirs::home_dir().map(|h| h.join(".token-record").join("pricing.override.json"))
}

/// 将覆盖表合并到内置表（与 JS mergeTables 语义一致）：
/// models 同名键按字段合并（未给出的字段沿用原值，新模型缺失字段取默认费率）；
/// default 按字段合并。
fn apply_override(pricing: &mut Pricing, val: &serde_json::Value) {
    if let Some(models) = val.get("models").and_then(|m| m.as_object()) {
        for (key, entry) in models {
            let Some(e) = entry.as_object() else { continue };
            let mut merged = match pricing.entries.get(key) {
                Some(existing) => existing.clone(),
                None => parse_entry(key, e),
            };
            merged.model = key.clone();
            if let Some(v) = e.get("input").and_then(|v| v.as_f64()) {
                merged.input = v;
            }
            if let Some(v) = e.get("output").and_then(|v| v.as_f64()) {
                merged.output = v;
            }
            if let Some(v) = e.get("cacheWrite").and_then(|v| v.as_f64()) {
                merged.cache_write = v;
            }
            if let Some(v) = e.get("cacheRead").and_then(|v| v.as_f64()) {
                merged.cache_read = v;
            }
            if let Some(v) = e.get("free").and_then(|v| v.as_bool()) {
                merged.free = v;
            }
            if let Some(v) = e.get("estimated").and_then(|v| v.as_bool()) {
                merged.estimated = v;
            }
            pricing.entries.insert(key.clone(), merged);
        }
    }
    if let Some(d) = val.get("default").and_then(|d| d.as_object()) {
        let def = &mut pricing.default_entry;
        if let Some(v) = d.get("input").and_then(|v| v.as_f64()) {
            def.input = v;
        }
        if let Some(v) = d.get("output").and_then(|v| v.as_f64()) {
            def.output = v;
        }
        if let Some(v) = d.get("cacheWrite").and_then(|v| v.as_f64()) {
            def.cache_write = v;
        }
        if let Some(v) = d.get("cacheRead").and_then(|v| v.as_f64()) {
            def.cache_read = v;
        }
    }
}

fn get_pricing() -> &'static Pricing {
    PRICING.get_or_init(|| {
        let val: serde_json::Value = match serde_json::from_str(PRICING_JSON) {
            Ok(v) => v,
            Err(_) => return Pricing {
                entries: HashMap::new(),
                default_entry: PricingEntry {
                    model: "default".to_string(),
                    input: 15.0,
                    output: 75.0,
                    cache_write: 15.0,
                    cache_read: 7.5,
                    free: false,
                    estimated: true,
                },
            },
        };
        let models = val.get("models").and_then(|m| m.as_object());
        let mut entries = HashMap::new();
        if let Some(models) = models {
            for (key, entry) in models {
                let e = match entry.as_object() {
                    Some(e) => e,
                    None => continue,
                };
                entries.insert(key.clone(), parse_entry(key, e));
            }
        }
        let default_entry = val.get("default").and_then(|d| d.as_object()).map(|d| PricingEntry {
            model: "default".to_string(),
            input: d.get("input").and_then(|v| v.as_f64()).unwrap_or(15.0),
            output: d.get("output").and_then(|v| v.as_f64()).unwrap_or(75.0),
            cache_write: d.get("cacheWrite").and_then(|v| v.as_f64()).unwrap_or(15.0),
            cache_read: d.get("cacheRead").and_then(|v| v.as_f64()).unwrap_or(7.5),
            free: false,
            estimated: d.get("estimated").and_then(|v| v.as_bool()).unwrap_or(true),
        }).unwrap_or(PricingEntry {
            model: "default".to_string(),
            input: 15.0,
            output: 75.0,
            cache_write: 15.0,
            cache_read: 7.5,
            free: false,
            estimated: true,
        });
        let mut pricing = Pricing { entries, default_entry };
        if let Some(path) = override_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(val) => apply_override(&mut pricing, &val),
                    Err(e) => eprintln!(
                        "[token-record] 价目覆盖文件解析失败，已忽略 {}: {}",
                        path.display(),
                        e
                    ),
                }
            }
        }
        pricing
    })
}

/// 根据最长子串匹配模型名称
pub fn match_model(model_name: &str) -> String {
    let pricing = get_pricing();
    let mut best_len = 0;
    let mut best = "default";

    for key in pricing.entries.keys() {
        if model_name.contains(key.as_str()) && key.len() > best_len {
            best_len = key.len();
            best = key;
        }
    }
    best.to_string()
}

/// 获取定价条目（基于 match_model 的最长子串匹配结果）
fn get_entry(model_name: &str) -> &PricingEntry {
    let pricing = get_pricing();
    let matched = match_model(model_name);
    if matched != "default" {
        if let Some(entry) = pricing.entries.get(&matched) {
            return entry;
        }
    }
    &pricing.default_entry
}

/// 判断是否免费
pub fn is_free(model_name: &str) -> bool {
    get_entry(model_name).free
}

/// 判断费率是否为估算值。
pub fn is_estimated(model_name: &str) -> bool {
    get_entry(model_name).estimated
}

/// 计算费用
pub fn calc_cost(
    input: u64,
    output: u64,
    cache_write: u64,
    cache_read: u64,
    model_name: &str,
) -> f64 {
    let entry = get_entry(model_name);
    if entry.free {
        return 0.0;
    }
    (input as f64 / 1_000_000.0) * entry.input
        + (output as f64 / 1_000_000.0) * entry.output
        + (cache_write as f64 / 1_000_000.0) * entry.cache_write
        + (cache_read as f64 / 1_000_000.0) * entry.cache_read
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_pricing() -> Pricing {
        Pricing {
            entries: HashMap::new(),
            default_entry: PricingEntry {
                model: "default".to_string(),
                input: 15.0,
                output: 75.0,
                cache_write: 15.0,
                cache_read: 7.5,
                free: false,
                estimated: true,
            },
        }
    }

    #[test]
    fn override_merges_models_and_default() {
        let mut pricing = empty_pricing();
        let val: serde_json::Value = serde_json::from_str(
            r#"{
                "models": {
                    "my-model": { "input": 1, "output": 2, "cacheWrite": 0.5, "cacheRead": 0.1 }
                },
                "default": { "input": 10, "output": 20 }
            }"#,
        )
        .unwrap();
        apply_override(&mut pricing, &val);

        let e = pricing.entries.get("my-model").expect("override model inserted");
        assert_eq!(e.input, 1.0);
        assert_eq!(e.output, 2.0);
        assert_eq!(e.cache_write, 0.5);
        assert_eq!(e.cache_read, 0.1);
        assert!(!e.free);
        // default 只覆盖给出的字段，未给出的保持原值
        assert_eq!(pricing.default_entry.input, 10.0);
        assert_eq!(pricing.default_entry.output, 20.0);
        assert_eq!(pricing.default_entry.cache_write, 15.0);
        assert_eq!(pricing.default_entry.cache_read, 7.5);
        assert!(pricing.default_entry.estimated);
    }

    #[test]
    fn override_merges_existing_model_fields() {
        let mut pricing = empty_pricing();
        pricing.entries.insert(
            "claude-opus-4".to_string(),
            parse_entry(
                "claude-opus-4",
                &serde_json::json!({"input": 15, "output": 75, "cacheWrite": 18.75, "cacheRead": 1.5})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        );
        let val: serde_json::Value = serde_json::from_str(
            r#"{"models":{"claude-opus-4":{"input":3,"output":15}}}"#,
        )
        .unwrap();
        apply_override(&mut pricing, &val);

        let e = pricing.entries.get("claude-opus-4").unwrap();
        assert_eq!(e.input, 3.0);
        assert_eq!(e.output, 15.0);
        // 只覆盖给出的字段，未给出的沿用原值（与 JS mergeTables 一致）
        assert_eq!(e.cache_write, 18.75);
        assert_eq!(e.cache_read, 1.5);
    }
}
