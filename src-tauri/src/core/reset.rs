use super::aggregator;
use super::types::{DayData, DayToolStat, GrandTotal, ModelStats, Snapshot, TodayStats, TokenEvent, ToolStats, ToolTokens};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// “从现在开始记录”的基线。
///
/// 用户点清空/重置时，把当时原始扫描结果存入 reset.json；之后每次刷新都在
/// 原始聚合结果上减去这份基线，只展示新增用量。这样不删任何本地会话日志，
/// 对按日聚合的来源（如 Codex）也能精确计入重置之后的新增部分。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Baseline {
    #[serde(default)]
    pub reset_at: i64,
    /// 日期 -> 工具 -> 重置时的当日累计
    #[serde(default)]
    pub by_day: HashMap<String, HashMap<String, DayToolStat>>,
    /// 工具 -> 模型 -> 重置时的模型累计
    #[serde(default)]
    pub models: HashMap<String, HashMap<String, ModelStats>>,
    /// 工具 -> 重置时已存在的会话 ID，用于重置后会话计数只计新会话
    #[serde(default)]
    pub sessions: HashMap<String, Vec<String>>,
}

pub fn baseline_path() -> PathBuf {
    crate::config::config_dir().join("reset.json")
}

fn history_path() -> PathBuf {
    crate::config::config_dir().join("history.json")
}

pub fn load_baseline() -> Option<Baseline> {
    let path = baseline_path();
    if !path.exists() {
        return None;
    }
    match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str::<Baseline>(&s).map_err(|e| e.to_string()))
    {
        Ok(b) => Some(b),
        Err(e) => {
            eprintln!("[token-record] 重置基线读取失败，本轮按未重置处理: {}", e);
            None
        }
    }
}

pub fn save_baseline(baseline: &Baseline) -> Result<(), String> {
    let path = baseline_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let content = serde_json::to_string(baseline).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

/// 重置前备份 history.json，返回备份路径（原本没有历史文件时返回 None）。
pub fn backup_history(now_ms: i64) -> Result<Option<PathBuf>, String> {
    let source = history_path();
    if !source.exists() {
        return Ok(None);
    }
    if let Some(dir) = source.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let backup = source.with_file_name(format!("history.pre-reset-{}.json", now_ms));
    std::fs::copy(&source, &backup).map_err(|e| e.to_string())?;
    Ok(Some(backup))
}

/// 清空 history.json。重置后第一次刷新会以基线为起点重新累积。
pub fn clear_history() -> Result<(), String> {
    let path = history_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, "{}").map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

impl Baseline {
    /// 从重置时刻的原始扫描结果（未经基线扣减、未经历史重建）生成基线。
    pub fn from_snapshot(snapshot: &Snapshot, events: &[TokenEvent]) -> Self {
        let by_day = snapshot
            .by_day
            .iter()
            .filter_map(|(date, day)| {
                let tools: HashMap<String, DayToolStat> = day
                    .tools
                    .iter()
                    .filter(|(_, stat)| stat.total > 0 || stat.cost > 0.0)
                    .map(|(tool, stat)| (tool.clone(), stat.clone()))
                    .collect();
                if tools.is_empty() {
                    None
                } else {
                    Some((date.clone(), tools))
                }
            })
            .collect();

        let models = snapshot
            .tools
            .iter()
            .filter_map(|(tool, stats)| {
                if stats.models.is_empty() {
                    None
                } else {
                    Some((tool.clone(), stats.models.clone()))
                }
            })
            .collect();

        let mut session_sets: HashMap<String, HashSet<String>> = HashMap::new();
        for event in events {
            if !event.session_id.is_empty() {
                session_sets
                    .entry(event.tool.clone())
                    .or_default()
                    .insert(event.session_id.clone());
            }
        }
        let sessions = session_sets
            .into_iter()
            .map(|(tool, set)| {
                let mut list: Vec<String> = set.into_iter().collect();
                list.sort();
                (tool, list)
            })
            .collect();

        Baseline {
            reset_at: snapshot.generated_at,
            by_day,
            models,
            sessions,
        }
    }
}

fn sub_stat(live: &DayToolStat, base: &DayToolStat) -> DayToolStat {
    let input = live.input.saturating_sub(base.input);
    let output = live.output.saturating_sub(base.output);
    let cache_write = live.cache_write.saturating_sub(base.cache_write);
    let cache_read = live.cache_read.saturating_sub(base.cache_read);
    let total = input + output + cache_write + cache_read;
    let cost = if total == 0 {
        0.0
    } else {
        (live.cost - base.cost).max(0.0)
    };
    DayToolStat {
        input,
        output,
        cache_write,
        cache_read,
        total,
        cost,
        estimated: live.estimated,
    }
}

fn add_stat_to_tokens(target: &mut ToolTokens, stat: &DayToolStat) {
    target.input += stat.input;
    target.output += stat.output;
    target.cache_write += stat.cache_write;
    target.cache_read += stat.cache_read;
    target.total = target.input + target.output + target.cache_write + target.cache_read;
}

fn add_day_tool(day: &mut DayData, tool: &str, stat: DayToolStat) {
    add_stat_to_tokens(&mut day.tokens, &stat);
    day.total = day.tokens.total;
    day.cost += stat.cost;
    day.estimated |= stat.estimated;
    day.tools.insert(tool.to_string(), stat);
}

/// 在原始聚合快照上扣除基线，得到“重置之后”的快照。
/// 必须在 history::apply 之前调用。
pub fn apply(snapshot: &mut Snapshot, baseline: &Baseline, events: &[TokenEvent]) {
    // 1) 按日/工具扣减
    let mut by_day: HashMap<String, DayData> = HashMap::new();
    for (date, day) in &snapshot.by_day {
        let mut adjusted = DayData::default();
        for (tool, live) in &day.tools {
            let stat = match baseline.by_day.get(date).and_then(|m| m.get(tool)) {
                Some(base) => sub_stat(live, base),
                None => live.clone(),
            };
            if stat.total == 0 && stat.cost <= 0.0 {
                continue;
            }
            add_day_tool(&mut adjusted, tool, stat);
        }
        if !adjusted.tools.is_empty() {
            by_day.insert(date.clone(), adjusted);
        }
    }

    // 2) 重建工具汇总（token/cost 来自扣减后的 by_day）
    let today_key = snapshot.period.today_key.clone();
    let mut tools: HashMap<String, ToolStats> = HashMap::new();
    for day in by_day.values() {
        for (tool, stat) in &day.tools {
            let t = tools.entry(tool.clone()).or_insert_with(|| ToolStats {
                tokens: ToolTokens::default(),
                total: 0,
                cost: 0.0,
                estimated: false,
                session_count: 0,
                models: HashMap::new(),
                today: TodayStats::default(),
            });
            add_stat_to_tokens(&mut t.tokens, stat);
            t.total = t.tokens.total;
            t.cost += stat.cost;
            t.estimated |= stat.estimated;
        }
    }

    // 3) 模型分布：同样扣除基线里的模型累计，旧模型归零后移除
    for (tool, t) in tools.iter_mut() {
        if let Some(raw) = snapshot.tools.get(tool) {
            t.models = raw.models.clone();
        }
        if let Some(base_models) = baseline.models.get(tool) {
            let model_names: Vec<String> = base_models.keys().cloned().collect();
            for name in model_names {
                let Some(base) = base_models.get(&name) else { continue };
                let Some(m) = t.models.get_mut(&name) else { continue };
                m.tokens.input = m.tokens.input.saturating_sub(base.tokens.input);
                m.tokens.output = m.tokens.output.saturating_sub(base.tokens.output);
                m.tokens.cache_write = m.tokens.cache_write.saturating_sub(base.tokens.cache_write);
                m.tokens.cache_read = m.tokens.cache_read.saturating_sub(base.tokens.cache_read);
                m.tokens.total = m.tokens.input
                    + m.tokens.output
                    + m.tokens.cache_write
                    + m.tokens.cache_read;
                m.total = m.tokens.total;
                m.cost = if m.total == 0 {
                    0.0
                } else {
                    (m.cost - base.cost).max(0.0)
                };
                if m.total == 0 {
                    t.models.remove(&name);
                }
            }
        }
    }

    // 4) 会话数：只统计基线中未出现过的 session_id
    let mut live_sessions: HashMap<&str, HashSet<&str>> = HashMap::new();
    for event in events {
        if !event.session_id.is_empty() {
            live_sessions
                .entry(event.tool.as_str())
                .or_default()
                .insert(event.session_id.as_str());
        }
    }
    for (tool, t) in tools.iter_mut() {
        let base_sessions: HashSet<&str> = baseline
            .sessions
            .get(tool)
            .map(|list| list.iter().map(String::as_str).collect())
            .unwrap_or_default();
        t.session_count = live_sessions
            .get(tool.as_str())
            .map(|set| set.iter().filter(|id| !base_sessions.contains(**id)).count() as u64)
            .unwrap_or(0);
    }

    // 5) 今日统计
    if let Some(today) = by_day.get(&today_key) {
        for (tool, stat) in &today.tools {
            if let Some(t) = tools.get_mut(tool) {
                add_stat_to_tokens(&mut t.today.tokens, stat);
                t.today.total = t.today.tokens.total;
                t.today.cost += stat.cost;
                t.today.estimated |= stat.estimated;
            }
        }
    }

    // 6) 总计与周期
    let mut grand = GrandTotal::default();
    for t in tools.values() {
        grand.tokens.input += t.tokens.input;
        grand.tokens.output += t.tokens.output;
        grand.tokens.cache_write += t.tokens.cache_write;
        grand.tokens.cache_read += t.tokens.cache_read;
        grand.tokens.total = grand.tokens.input
            + grand.tokens.output
            + grand.tokens.cache_write
            + grand.tokens.cache_read;
        grand.total = grand.tokens.total;
        grand.cost += t.cost;
        grand.estimated |= t.estimated;
    }

    snapshot.period = aggregator::build_period(&by_day, &today_key);
    snapshot.by_day = by_day;
    snapshot.tools = tools;
    snapshot.grand = grand;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::aggregator;

    fn ev(tool: &str, model: &str, dedupe_key: &str, session: &str, day: &str, ts: i64, input: u64, output: u64, cost: f64) -> TokenEvent {
        TokenEvent {
            tool: tool.to_string(),
            model: model.to_string(),
            model_label: model.to_string(),
            input,
            output,
            cache_write: 0,
            cache_read: 0,
            cost,
            estimated: false,
            day_key: day.to_string(),
            dedupe_key: dedupe_key.to_string(),
            session_id: session.to_string(),
            timestamp: ts,
        }
    }

    #[test]
    fn apply_subtracts_baseline_and_keeps_only_new_usage() {
        // “今天”取本地当前日期，避免跨天后 period.today 断言失效
        let today_key = chrono::Local::now().format("%Y-%m-%d").to_string();
        let old_day = "2000-01-01";
        let old = vec![
            ev("claude", "claude-sonnet", "claude:m1:r1", "s_old", &today_key, 1000, 100, 20, 0.5),
            ev("codex", "gpt-5", "codex:s1:today", "s1", &today_key, 1000, 200, 40, 1.0),
            ev("claude", "claude-sonnet", "claude:m0:r0", "s_pruned", old_day, 500, 999, 1, 9.0),
        ];
        let old_snap = aggregator::aggregate(&old);
        let baseline = Baseline::from_snapshot(&old_snap, &old);

        // 重置后：Claude 新增一条新会话消息，Codex 同会话同一天继续增长，另加旧日期的历史（不应计入）
        let later = vec![
            ev("claude", "claude-sonnet", "claude:m1:r1", "s_old", &today_key, 1000, 100, 20, 0.5),
            ev("claude", "claude-opus", "claude:m2:r2", "s_new", &today_key, 2000, 30, 10, 0.2),
            ev("codex", "gpt-5", "codex:s1:today", "s1", &today_key, 2000, 250, 50, 1.25),
            ev("claude", "claude-sonnet", "claude:m0:r0", "s_pruned", old_day, 500, 999, 1, 9.0),
        ];
        let mut snap = aggregator::aggregate(&later);
        apply(&mut snap, &baseline, &later);

        assert!(!snap.by_day.contains_key(old_day), "重置前的旧日期必须归零移除");
        let today = &snap.by_day[&today_key];
        assert_eq!(today.tools["claude"].input, 30);
        assert_eq!(today.tools["claude"].output, 10);
        assert!((today.tools["claude"].cost - 0.2).abs() < 1e-9);
        assert_eq!(today.tools["codex"].input, 50);
        assert_eq!(today.tools["codex"].output, 10);
        assert!((today.tools["codex"].cost - 0.25).abs() < 1e-9);

        assert_eq!(snap.tools["claude"].total, 40);
        assert_eq!(snap.tools["claude"].session_count, 1, "旧会话不再计数");
        assert!(snap.tools["claude"].models.contains_key("claude-opus"));
        assert!(!snap.tools["claude"].models.contains_key("claude-sonnet"), "旧模型归零后移除");
        assert_eq!(snap.tools["codex"].total, 60);
        assert_eq!(snap.grand.total, 100);
        assert_eq!(snap.period.today.total, 100);
    }

    #[test]
    fn apply_removes_everything_when_no_new_events() {
        let old = vec![ev("provider:openai", "openai/gpt-5", "network:openai:resp_1", "s1", "2026-12-27", 1000, 70, 10, 0.3)];
        let old_snap = aggregator::aggregate(&old);
        let baseline = Baseline::from_snapshot(&old_snap, &old);
        let mut snap = aggregator::aggregate(&old);
        apply(&mut snap, &baseline, &old);
        assert!(snap.tools.is_empty());
        assert!(snap.by_day.is_empty());
        assert_eq!(snap.grand.total, 0);
        assert_eq!(snap.period.today.total, 0);
    }
}
