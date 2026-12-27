//! 来源展示元数据（名称、强调色、顺序），对齐旧前端 app.js。

pub struct ToolMeta {
    pub key: &'static str,
    pub name: &'static str,
    /// 0xRRGGBB
    pub accent: u32,
}

pub const TOOLS: [ToolMeta; 8] = [
    ToolMeta { key: "claude", name: "Claude Code", accent: 0xD97757 },
    ToolMeta { key: "codex", name: "Codex", accent: 0x10A37F },
    ToolMeta { key: "pi", name: "Pi", accent: 0x5EBDCF },
    ToolMeta { key: "grok", name: "Grok Build", accent: 0x9B8CFF },
    ToolMeta { key: "teleagent", name: "TeleAgent", accent: 0x4D6BFE },
    ToolMeta { key: "qwenwork", name: "千问办公", accent: 0x5B7CFA },
    ToolMeta { key: "raccoon", name: "商汤小浣熊", accent: 0xFF7A45 },
    ToolMeta { key: "freecode", name: "Freecode", accent: 0x22C55E },
];

pub const NETWORK_PROVIDERS: [ToolMeta; 21] = [
    ToolMeta { key: "anthropic", name: "Anthropic", accent: 0xD97757 },
    ToolMeta { key: "openai", name: "OpenAI", accent: 0x10A37F },
    ToolMeta { key: "codex", name: "Codex", accent: 0x10A37F },
    ToolMeta { key: "gemini", name: "Gemini", accent: 0x4285F4 },
    ToolMeta { key: "vertex-gemini", name: "Vertex Gemini", accent: 0x4285F4 },
    ToolMeta { key: "deepseek", name: "DeepSeek", accent: 0x4D6BFE },
    ToolMeta { key: "moonshot", name: "Moonshot", accent: 0x7C6CF6 },
    ToolMeta { key: "zhipu", name: "智谱 GLM", accent: 0x2F6BFF },
    ToolMeta { key: "dashscope", name: "通义千问", accent: 0x615CED },
    ToolMeta { key: "siliconflow", name: "硅基流动", accent: 0x8B5CF6 },
    ToolMeta { key: "openrouter", name: "OpenRouter", accent: 0x6B7280 },
    ToolMeta { key: "groq", name: "Groq", accent: 0xF55036 },
    ToolMeta { key: "mistral", name: "Mistral", accent: 0xFF7000 },
    ToolMeta { key: "xai", name: "xAI", accent: 0x9B8CFF },
    ToolMeta { key: "volcengine-ark", name: "火山方舟", accent: 0x2F7CF6 },
    ToolMeta { key: "baidu-qianfan", name: "百度千帆", accent: 0x3B82F6 },
    ToolMeta { key: "minimax", name: "MiniMax", accent: 0xE85D75 },
    ToolMeta { key: "freecode", name: "Freecode", accent: 0x22C55E },
    ToolMeta { key: "workbuddy", name: "WorkBuddy", accent: 0xF59E0B },
    ToolMeta { key: "wb", name: "WB", accent: 0xF59E0B },
    ToolMeta { key: "xingchiapi", name: "Xingchi API", accent: 0x06B6D4 },
];

/// 卡片展示信息
#[derive(Clone)]
pub struct CardMeta {
    pub name: String,
    pub accent: u32,
    pub network: bool,
    pub order: usize,
}

pub fn card_meta(key: &str, network_order: usize) -> CardMeta {
    if let Some(raw) = key.strip_prefix("provider:") {
        if let Some(pos) = NETWORK_PROVIDERS.iter().position(|p| p.key == raw) {
            let p = &NETWORK_PROVIDERS[pos];
            return CardMeta {
                name: p.name.to_string(),
                accent: p.accent,
                network: true,
                order: pos,
            };
        }
        let fallback = if raw.is_empty() {
            "未知".to_string()
        } else {
            let mut chars = raw.chars();
            let first = chars.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
            format!("{first}{}", chars.as_str())
        };
        return CardMeta {
            name: fallback,
            accent: 0x8B93A7,
            network: true,
            order: network_order,
        };
    }
    if let Some(pos) = TOOLS.iter().position(|t| t.key == key) {
        let t = &TOOLS[pos];
        return CardMeta {
            name: t.name.to_string(),
            accent: t.accent,
            network: false,
            order: pos,
        };
    }
    CardMeta {
        name: key.to_string(),
        accent: 0x8B93A7,
        network: false,
        order: usize::MAX,
    }
}

/// 卡片排序：本地来源按 TOOLS 顺序在前，网络 provider 按 NETWORK_ORDER 在后。
pub fn sort_keys(keys: &mut Vec<String>) {
    let local_len = TOOLS.len();
    keys.sort_by(|a, b| {
        let ma = card_meta(a, NETWORK_PROVIDERS.len());
        let mb = card_meta(b, NETWORK_PROVIDERS.len());
        let bucket = |m: &CardMeta| -> usize {
            if m.network {
                local_len + m.order.min(NETWORK_PROVIDERS.len())
            } else {
                m.order.min(local_len)
            }
        };
        bucket(&ma)
            .cmp(&bucket(&mb))
            .then_with(|| a.cmp(b))
    });
}

pub fn tidy_model(m: &str, strip_provider: bool) -> String {
    let mut s: &str = m;
    if strip_provider {
        if let Some((_, rest)) = s.split_once('/') {
            s = rest;
        }
    }
    if let Some(rest) = s.strip_prefix("claude-") {
        s = rest;
    }
    if let Some(rest) = s.strip_prefix("grok-") {
        let prefix: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if !prefix.is_empty() {
            return format!("grok-{prefix}");
        }
    }
    s.to_string()
}

/// 取用量最大的模型作为主模型；多于一个模型时追加 "+N"。
pub fn pick_main_model(models: &std::collections::HashMap<String, token_record_lib::core::types::ModelStats>, strip_provider: bool) -> String {
    let mut entries: Vec<(&String, &token_record_lib::core::types::ModelStats)> = models.iter().collect();
    entries.sort_by(|a, b| b.1.total.cmp(&a.1.total).then_with(|| a.0.cmp(b.0)));
    let Some((first, _)) = entries.first() else {
        return String::new();
    };
    let main = tidy_model(first, strip_provider);
    if entries.len() > 1 {
        format!("{main} +{}", entries.len() - 1)
    } else {
        main
    }
}
