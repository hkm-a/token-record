//! 由快照生成的轻量视图数据：UI 只读这份，不直接遍历后端 HashMap。

use token_record_lib::core::types::{DaySummary, SnapshotOutput, ToolStats};

use super::format::{format_compact, format_money};
use super::meta::{self, CardMeta};

#[derive(Clone)]
pub struct ViewData {
    pub grand_tokens: String,
    pub grand_cost: String,
    pub sub_tokens: String,
    pub sub_cost: String,
    pub days: Vec<DayView>,
    pub cards: Vec<CardView>,
    /// 空态横幅（仅当总用量为 0 时显示）：(标题, 正文)
    pub banner: Option<(String, String)>,
    pub updated: String,
}

#[derive(Clone)]
pub struct DayView {
    pub total: u64,
    pub is_today: bool,
    pub tip: String,
}

#[derive(Clone)]
pub struct CardView {
    pub meta: CardMeta,
    pub tokens: String,
    pub cost: String,
    pub model: String,
    pub today: String,
    pub chip_in: String,
    pub chip_out: String,
    pub chip_cache: Option<String>,
    /// 占总量百分比（0–100）
    pub pct: f32,
}

impl Default for ViewData {
    fn default() -> Self {
        Self {
            grand_tokens: "0".to_string(),
            grand_cost: "$0".to_string(),
            sub_tokens: "今日 0 · 7日 0".to_string(),
            sub_cost: "今日 $0 · 7日 $0".to_string(),
            days: Vec::new(),
            cards: Vec::new(),
            banner: None,
            updated: "等待数据…".to_string(),
        }
    }
}

impl ViewData {
    pub fn from_output(out: &SnapshotOutput) -> Self {
        let snap = &out.snapshot;
        let period = &snap.period;

        let grand_tokens = format_compact(snap.grand.total);
        let grand_cost = format_money(snap.grand.cost);
        let sub_tokens = format!(
            "今日 {} · 7日 {}",
            format_compact(period.today.total),
            format_compact(period.last7.total)
        );
        let sub_cost = format!(
            "今日 {} · 7日 {}",
            format_money(period.today_cost),
            format_money(period.last7_cost)
        );

        // 只保留当前有用量的卡片；本地来源在前，网络 provider 在后。
        let mut keys: Vec<String> = snap
            .tools
            .iter()
            .filter(|(_, t)| t.total > 0)
            .map(|(k, _)| k.clone())
            .collect();
        meta::sort_keys(&mut keys);

        let grand_total = snap.grand.total.max(1);
        let cards: Vec<CardView> = keys
            .iter()
            .filter_map(|key| snap.tools.get(key).map(|d| card_view(key, d, grand_total)))
            .collect();

        let days: Vec<DayView> = period
            .days
            .iter()
            .map(|d| day_view(d, &period.today_key))
            .collect();

        let banner = empty_banner(snap.grand.total, snap);

        let updated = chrono::DateTime::from_timestamp_millis(snap.generated_at)
            .map(|dt| {
                dt.with_timezone(&chrono::Local)
                    .format("%H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| "等待数据…".to_string());

        Self {
            grand_tokens,
            grand_cost,
            sub_tokens,
            sub_cost,
            days,
            cards,
            banner,
            updated,
        }
    }
}

fn card_view(key: &str, d: &ToolStats, grand_total: u64) -> CardView {
    let cm = meta::card_meta(key, meta::NETWORK_PROVIDERS.len());
    let model = {
        let picked = meta::pick_main_model(&d.models, cm.network);
        if picked.is_empty() {
            "—".to_string()
        } else {
            picked
        }
    };
    let cache = d.tokens.cache_write + d.tokens.cache_read;
    CardView {
        meta: cm,
        tokens: format_compact(d.total),
        cost: format_money(d.cost),
        model,
        today: format!("今日 +{}", format_compact(d.today.total)),
        chip_in: format_compact(d.tokens.input),
        chip_out: format_compact(d.tokens.output),
        chip_cache: if cache > 0 {
            Some(format_compact(cache))
        } else {
            None
        },
        pct: if d.total > 0 {
            (d.total as f64 / grand_total as f64 * 100.0) as f32
        } else {
            0.0
        },
    }
}

fn day_view(d: &DaySummary, today_key: &str) -> DayView {
    let md = d.date.get(5..).unwrap_or(&d.date).to_string();
    let total_str = format_compact(d.total);
    let cost_str = format_money(d.cost);
    DayView {
        total: d.total,
        tip: format!("{md}: {total_str} · {cost_str}"),
        is_today: d.date == today_key,
    }
}

fn empty_banner(grand_total: u64, snap: &token_record_lib::core::types::Snapshot) -> Option<(String, String)> {
    if grand_total > 0 {
        return None;
    }
    let sources = &snap.sources;
    let title = if sources.all_quiet {
        "暂无用量数据".to_string()
    } else {
        "数据不完整".to_string()
    };
    let mut issues: Vec<(String, &'static str)> = sources
        .tools
        .values()
        .filter(|t| t.status != "ok")
        .map(|t| {
            let state = match t.status.as_str() {
                "missing" => "无目录",
                "empty" => "无会话",
                _ => "异常",
            };
            (t.label.clone(), state)
        })
        .collect();
    issues.sort_by(|a, b| a.0.cmp(&b.0));
    let joined = issues
        .iter()
        .map(|(label, state)| format!("{label}:{state}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let body = if !joined.is_empty() {
        joined
    } else if !sources.banner.is_empty() {
        sources.banner.clone()
    } else {
        "请先使用 Claude / Codex / Pi / Grok / TeleAgent / 千问办公 / 商汤小浣熊 产生本地会话，或通过 trproxy 采集模型调用".to_string()
    };
    Some((title, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_view_is_zeroed() {
        let v = ViewData::default();
        assert_eq!(v.grand_tokens, "0");
        assert_eq!(v.grand_cost, "$0");
        assert!(v.cards.is_empty());
        assert!(v.banner.is_none());
    }
}
