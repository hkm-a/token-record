use super::collectors::{
    freecode_root, home_dir, list_jsonl_files_recursive, list_raccoon_sessions, list_teleagent_logs,
    qwenwork_root, raccoon_root, teleagent_root,
};
use super::types::{SourceInfo, SourcesResult};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

enum ProbeKind {
    JsonlRecursive,
    TeleagentLogs,
    QwenWorkDb,
    RaccoonSessions,
    FreecodeDb,
}

impl ProbeKind {
    fn count(&self, root: &Path) -> u64 {
        match self {
            ProbeKind::JsonlRecursive => list_jsonl_files_recursive(root).len() as u64,
            ProbeKind::TeleagentLogs => list_teleagent_logs(root).len() as u64,
            ProbeKind::QwenWorkDb => {
                if root.join("qwenwork.db").is_file() { 1 } else { 0 }
            }
            ProbeKind::RaccoonSessions => list_raccoon_sessions(root).len() as u64,
            ProbeKind::FreecodeDb => {
                if root.join("opencode.db").is_file() { 1 } else { 0 }
            }
        }
    }
}

struct ProbeDef {
    key: &'static str,
    label: &'static str,
    root: fn() -> PathBuf,
    hint: &'static str,
    how: &'static str,
    kind: ProbeKind,
}

const PROBES: &[ProbeDef] = &[
    ProbeDef {
        key: "claude",
        label: "Claude Code",
        root: || home_dir().join(".claude").join("projects"),
        hint: "~/.claude/projects/*/*.jsonl",
        how: "使用 Claude Code 产生会话后会出现用量",
        kind: ProbeKind::JsonlRecursive,
    },
    ProbeDef {
        key: "codex",
        label: "Codex",
        root: || home_dir().join(".codex").join("sessions"),
        hint: "~/.codex/sessions/**/*.jsonl",
        how: "使用 Codex 产生会话后会出现用量",
        kind: ProbeKind::JsonlRecursive,
    },
    ProbeDef {
        key: "pi",
        label: "Pi",
        root: || home_dir().join(".pi").join("agent").join("sessions"),
        hint: "~/.pi/agent/sessions/**/*.jsonl",
        how: "使用 Pi 产生会话后会出现用量",
        kind: ProbeKind::JsonlRecursive,
    },
    ProbeDef {
        key: "grok",
        label: "Grok Build",
        root: || home_dir().join(".grok").join("sessions"),
        hint: "~/.grok/sessions/**/updates.jsonl",
        how: "使用 Grok Build 产生会话后会出现用量",
        kind: ProbeKind::JsonlRecursive,
    },
    ProbeDef {
        key: "teleagent",
        label: "TeleAgent",
        root: teleagent_root,
        hint: "~/.local/share/TeleAgent/users/*/log/ais-*.log",
        how: "使用 TeleAgent（3.3.0+）产生对话后会出现用量",
        kind: ProbeKind::TeleagentLogs,
    },
    ProbeDef {
        key: "qwenwork",
        label: "千问办公",
        root: qwenwork_root,
        hint: "~/.qwenworkcn/.harness/flash-cli/qwenwork/qwenwork.db",
        how: "使用千问办公产生对话后会出现用量",
        kind: ProbeKind::QwenWorkDb,
    },
    ProbeDef {
        key: "raccoon",
        label: "商汤小浣熊",
        root: raccoon_root,
        hint: "~/.office-raccoon/agent/sessions/*/session.jsonl",
        how: "使用商汤小浣熊产生对话后会出现用量",
        kind: ProbeKind::RaccoonSessions,
    },
    ProbeDef {
        key: "freecode",
        label: "Freecode",
        root: freecode_root,
        hint: "~/.freecode/native/data/opencode/opencode.db",
        how: "使用 Freecode 产生对话后会出现用量",
        kind: ProbeKind::FreecodeDb,
    },
];

pub fn probe_sources() -> SourcesResult {
    let mut tools = HashMap::new();
    let mut total_files = 0u64;
    let mut missing = 0u64;
    let mut empty = 0u64;
    let errors = 0u64;
    let issues: Vec<String> = Vec::new();
    let mut all_quiet = true;

    for probe in PROBES {
        let root = (probe.root)();
        let exists = root.exists();

        let file_count = if exists { probe.kind.count(&root) } else { 0 };

        let (status, message) = if !exists {
            missing += 1;
            all_quiet = false;
            ("missing".to_string(), format!("目录 {} 未创建", root.display()))
        } else if file_count == 0 {
            empty += 1;
            ("empty".to_string(), "目录已创建但尚未有会话文件".to_string())
        } else {
            ("ok".to_string(), format!("{} 个会话文件", file_count))
        };

        tools.insert(
            probe.key.to_string(),
            SourceInfo {
                key: probe.key.to_string(),
                label: probe.label.to_string(),
                root: root.display().to_string(),
                hint: probe.hint.to_string(),
                how: probe.how.to_string(),
                exists,
                file_count,
                status,
                message,
            },
        );

        total_files += file_count;
    }

    let banner = if all_quiet && total_files == 0 {
        "暂无数据：所有数据源均为空状态。请先使用 AI 编码工具产生一些会话记录。".to_string()
    } else {
        String::new()
    };

    SourcesResult {
        tools,
        total_files,
        missing,
        empty,
        errors,
        all_quiet,
        banner,
        issues,
    }
}
