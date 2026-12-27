pub mod core;
pub mod config;

use core::types::{Delta, Snapshot, SnapshotOutput, ToolDelta};
use core::collectors;
use core::sources;
use core::aggregator;
use std::sync::Mutex;

/// 全局状态：缓存上一次快照用于 delta 计算
static LAST_SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);

/// 刷新串行锁：轮询与手动刷新可能并发触发，串行执行避免重复扫盘与 delta 错乱
static REFRESH_LOCK: Mutex<()> = Mutex::new(());

/// 采集全部本地来源，再并入去重后的网络层用量（未扣除重置基线）。
fn collect_raw_events() -> Vec<core::types::TokenEvent> {
    let mut events = Vec::new();
    events.extend(collectors::collect_claude_events());
    events.extend(collectors::collect_codex_events());
    events.extend(collectors::collect_pi_events());
    events.extend(collectors::collect_grok_events());
    events.extend(collectors::collect_teleagent_events());
    events.extend(collectors::collect_qwenwork_events());
    events.extend(collectors::collect_raccoon_events());
    events.extend(collectors::collect_freecode_events());
    // 网络层采集（trproxy -> proxy_usage.jsonl）：与本地日志重叠的部分按 ID / 日期去重后再并入。
    core::proxy_usage::merge_with_local(events)
}

/// 刷新数据（核心 tick 逻辑）— 被 GUI 和 CLI 共用
pub fn refresh() -> SnapshotOutput {
    let _serial = REFRESH_LOCK.lock().unwrap();
    let events = collect_raw_events();

    let mut snapshot = aggregator::aggregate(&events);
    // 若用户执行过“清空并从现在开始记录”，先扣除重置基线，再合并历史。
    if let Some(baseline) = core::reset::load_baseline() {
        core::reset::apply(&mut snapshot, &baseline, &events);
    }
    snapshot.sources = sources::probe_sources();
    // 合并按日历史：总量终身累计，不随各工具清理本地会话文件而缩水
    core::history::apply(&mut snapshot);

    // 计算 delta：与上一次快照对比
    let (is_first, delta) = {
        let last = LAST_SNAPSHOT.lock().unwrap();
        match last.as_ref() {
            None => (true, Delta::default()),
            Some(prev) => (false, compute_delta(prev, &snapshot)),
        }
    };

    // 保存当前快照
    {
        let mut last = LAST_SNAPSHOT.lock().unwrap();
        *last = Some(snapshot.clone());
    }

    SnapshotOutput {
        snapshot,
        delta,
        is_first,
    }
}

/// 清空卡片并从现在开始重新记录。
///
/// 以当前原始扫描结果为基线写入 reset.json，备份并清空 history.json；
/// 不删除任何本地会话日志或 proxy_usage.jsonl。之后刷新只显示基线之后的新增用量。
pub fn reset_recording_baseline() -> Result<(), String> {
    let _serial = REFRESH_LOCK.lock().unwrap();
    let events = collect_raw_events();
    let raw = aggregator::aggregate(&events);
    let baseline = core::reset::Baseline::from_snapshot(&raw, &events);
    let now = chrono::Utc::now().timestamp_millis();

    let backup = core::reset::backup_history(now)?;
    core::reset::save_baseline(&baseline)?;
    if let Err(e) = core::reset::clear_history() {
        // 回滚基线，避免留下“清空了一半”的状态。
        let _ = std::fs::remove_file(core::reset::baseline_path());
        return Err(e);
    }
    *LAST_SNAPSHOT.lock().unwrap() = None;
    match backup {
        Some(path) => eprintln!(
            "[token-record] 已清空卡片并从现在开始记录；旧历史已备份到 {}",
            path.display()
        ),
        None => eprintln!("[token-record] 已清空卡片并从现在开始记录。"),
    }
    Ok(())
}

/// 计算两次快照的增量
fn compute_delta(prev: &Snapshot, curr: &Snapshot) -> Delta {
    let mut tools = std::collections::HashMap::new();
    let mut grand_token_delta: u64 = 0;
    let mut grand_cost_delta: f64 = 0.0;

    for (key, curr_tool) in &curr.tools {
        let prev_token = prev.tools.get(key).map(|t| t.total).unwrap_or(0);
        let prev_cost = prev.tools.get(key).map(|t| t.cost).unwrap_or(0.0);
        let token_delta = curr_tool.total.saturating_sub(prev_token);
        let cost_delta = (curr_tool.cost - prev_cost).max(0.0);

        if token_delta > 0 || cost_delta.abs() > 0.001 {
            tools.insert(
                key.clone(),
                ToolDelta {
                    token_delta,
                    cost_delta,
                },
            );
        }
        grand_token_delta += token_delta;
        grand_cost_delta += cost_delta;
    }

    Delta {
        tools,
        grand_token_delta,
        grand_cost_delta,
    }
}
