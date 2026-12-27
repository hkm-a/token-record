//! 特征白名单：按 host 后缀 + path 前缀 + 协议 决定
//! 1) 哪些域名需要 TLS 解密（host 命中）；
//! 2) 哪些请求需要解析并记账（host + path 同时命中）；
//! 3) 给 PAC 脚本生成同样的域名规则，未命中的流量根本不经过代理。

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Anthropic,
    OpenAiChat,
    OpenAiResponses,
    Gemini,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderRule {
    pub name: String,
    /// 精确主机名，或 "*.example.com"（同时匹配 example.com 与子域）
    pub hosts: Vec<String>,
    /// 路径前缀（不含查询串）；为空表示该主机所有路径都解析
    #[serde(default)]
    pub paths: Vec<String>,
    /// 协议提示；缺省时由响应内容自动识别
    #[serde(default)]
    pub protocol: Option<Protocol>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rules {
    pub providers: Vec<ProviderRule>,
}

fn p(name: &str, hosts: &[&str], paths: &[&str], protocol: Option<Protocol>) -> ProviderRule {
    ProviderRule {
        name: name.to_string(),
        hosts: hosts.iter().map(|s| s.to_string()).collect(),
        paths: paths.iter().map(|s| s.to_string()).collect(),
        protocol,
    }
}

pub fn default_rules() -> Rules {
    use Protocol::*;
    Rules {
        providers: vec![
            p("anthropic", &["api.anthropic.com"], &["/v1/messages"], Some(Anthropic)),
            p("openai", &["api.openai.com"], &["/v1/chat/completions", "/v1/responses", "/v1/completions"], None),
            // Codex 订阅登录走 chatgpt.com 的 backend-api；只解析 codex 路径
            p("codex", &["chatgpt.com"], &["/backend-api/codex/responses"], None),
            p("gemini", &["generativelanguage.googleapis.com"], &["/v1beta/models", "/v1/models"], Some(Gemini)),
            p("vertex-gemini", &["aiplatform.googleapis.com"], &["/v1/projects", "/v1beta1/projects"], Some(Gemini)),
            p("deepseek", &["api.deepseek.com"], &["/chat/completions", "/v1/chat/completions", "/beta/chat/completions"], None),
            p("moonshot", &["api.moonshot.cn", "api.moonshot.ai"], &["/v1/chat/completions"], None),
            p("zhipu", &["open.bigmodel.cn"], &["/api/paas/v4/chat/completions"], None),
            p("dashscope", &["dashscope.aliyuncs.com"], &["/compatible-mode/v1/chat/completions", "/api/v1/apps", "/api/v1/services"], None),
            p("siliconflow", &["api.siliconflow.cn"], &["/v1/chat/completions"], None),
            p("openrouter", &["openrouter.ai"], &["/api/v1/chat/completions", "/api/v1/responses"], None),
            p("groq", &["api.groq.com"], &["/openai/v1/chat/completions"], None),
            p("mistral", &["api.mistral.ai"], &["/v1/chat/completions"], None),
            p("xai", &["api.x.ai"], &["/v1/chat/completions", "/v1/responses"], None),
            p("volcengine-ark", &["ark.cn-beijing.volces.com", "ark.cn-shanghai.volces.com"], &["/api/v3/chat/completions", "/api/v3/responses"], None),
            p("baidu-qianfan", &["qianfan.baidubce.com"], &["/v2/chat/completions"], None),
            p("minimax", &["api.minimaxi.com", "api.minimax.chat"], &["/v1/text/chatcompletion_v2", "/v1/chat/completions"], None),
            // Freecode 桌面端：本地 runtime 把模型请求转发到 api.freecode.sh 的
            // /api/workspace/inference/v1/messages（Anthropic Messages 形态，SSE）。
            p("freecode", &["api.freecode.sh"], &["/api/workspace/inference/"], None),
        ],
    }
}

impl Rules {
    /// 加载内置规则，并合并默认位置的用户规则文件
    /// （`<配置目录>/proxy-rules.json`；同名 provider 整条替换，新增则追加）。
    pub fn load() -> Rules {
        let path = crate::config_dir().join("proxy-rules.json");
        Self::load_with(Some(&path))
    }

    /// 加载内置规则，并合并指定用户规则文件（`None` 表示只用内置规则）。
    /// 用户规则解析失败时打印错误并退回内置规则；热加载请用 Rules::try_load_with。
    pub fn load_with(path: Option<&Path>) -> Rules {
        match Self::try_load_with(path) {
            Ok(rules) => rules,
            Err(e) => {
                eprintln!("[trproxy] 用户规则文件解析失败，已忽略：{e}");
                default_rules()
            }
        }
    }

    /// 同 Rules::load_with，但用户规则解析失败时返回 Err（供运行时热加载保留旧规则）。
    /// 文件不存在视为没有用户规则，返回内置规则。
    pub fn try_load_with(path: Option<&Path>) -> Result<Rules, String> {
        let mut rules = default_rules();
        let Some(path) = path else {
            return Ok(rules);
        };
        if !path.exists() {
            return Ok(rules);
        }
        let user = Self::from_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        for rule in user.providers {
            if let Some(existing) = rules.providers.iter_mut().find(|r| r.name == rule.name) {
                *existing = rule;
            } else {
                rules.providers.push(rule);
            }
        }
        Ok(rules)
    }

    pub fn from_file(path: &Path) -> Result<Rules, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut rules = serde_json::from_str::<Rules>(&text).map_err(|e| e.to_string())?;
        // 只校验关键字段非空
        for rule in &rules.providers {
            if rule.name.trim().is_empty() || rule.hosts.is_empty() {
                return Err(format!("规则 {:?} 缺少 name 或 hosts", rule.name));
            }
        }
        rules.providers.shrink_to_fit();
        Ok(rules)
    }

    /// 该主机是否需要解密（CONNECT / TLS SNI 阶段判断）。
    pub fn intercepts_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.providers
            .iter()
            .any(|r| r.hosts.iter().any(|pat| host_matches(&host, pat)))
    }

    /// 该主机 + 路径是否需要解析记账。
    pub fn match_request(&self, host: &str, path: &str) -> Option<(&ProviderRule, Option<Protocol>)> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        for rule in &self.providers {
            if !rule.hosts.iter().any(|pat| host_matches(&host, pat)) {
                continue;
            }
            if rule.paths.is_empty()
                || rule.paths.iter().any(|prefix| path.starts_with(prefix.as_str()))
            {
                return Some((rule, rule.protocol));
            }
        }
        None
    }

    pub fn pac_script(&self, listen_port: u16, upstream: Option<&str>, bypass: &[String]) -> String {
        let mut js = String::new();
        js.push_str("// Generated by trproxy: only model API hosts go through the local proxy.\n");
        js.push_str("function FindProxyForURL(url, host) {\n");
        js.push_str("  host = host.toLowerCase();\n");

        // 本地与局域网直连
        js.push_str("  if (isPlainHostName(host) || host === \"localhost\" || host === \"127.0.0.1\") return \"DIRECT\";\n");
        let mut bypass_conds: Vec<String> = Vec::new();
        bypass_conds.push("shExpMatch(host, \"127.*\")".to_string());
        bypass_conds.push("shExpMatch(host, \"10.*\")".to_string());
        bypass_conds.push("shExpMatch(host, \"192.168.*\")".to_string());
        bypass_conds.push("shExpMatch(host, \"*.local\")".to_string());
        for i in 16..=31 {
            bypass_conds.push(format!("shExpMatch(host, \"172.{i}.*\")"));
        }
        for entry in bypass {
            let e = entry.trim().to_ascii_lowercase();
            if e.is_empty() || e == "<local>" {
                continue;
            }
            if e.contains('*') || e.contains('?') {
                bypass_conds.push(format!("shExpMatch(host, \"{}\")", js_escape(&e)));
            } else {
                bypass_conds.push(format!("host === \"{}\"", js_escape(&e)));
            }
        }
        js.push_str("  if (");
        js.push_str(&bypass_conds.join(" || "));
        js.push_str(") return \"DIRECT\";\n");

        let fallback = match upstream {
            Some(addr) => format!("PROXY {}", addr),
            None => "DIRECT".to_string(),
        };
        let mut ai_conds: Vec<String> = Vec::new();
        for rule in &self.providers {
            for pat in &rule.hosts {
                let pat = pat.trim().trim_end_matches('.').to_ascii_lowercase();
                if let Some(apex) = pat.strip_prefix("*.") {
                    ai_conds.push(format!("host === \"{}\"", js_escape(apex)));
                    ai_conds.push(format!("shExpMatch(host, \"*.{}\")", js_escape(apex)));
                } else if pat.contains('*') || pat.contains('?') {
                    ai_conds.push(format!("shExpMatch(host, \"{}\")", js_escape(&pat)));
                } else {
                    ai_conds.push(format!("host === \"{}\"", js_escape(&pat)));
                }
            }
        }
        if !ai_conds.is_empty() {
            js.push_str("  if (");
            js.push_str(&ai_conds.join(" || "));
            js.push_str(") return \"PROXY 127.0.0.1:");
            js.push_str(&listen_port.to_string());
            js.push_str("; ");
            js.push_str(&fallback);
            js.push_str("\";\n");
        }
        js.push_str("  return \"");
        js.push_str(&fallback);
        js.push_str("\";\n}\n");
        js
    }
}

fn js_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' | '*' | '?' => out.push(ch),
            _ => {}
        }
    }
    out
}

/// 主机匹配：纯主机名精确匹配；"*.example.com" 匹配 example.com 及任意子域。
pub fn host_matches(host: &str, pattern: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    if let Some(apex) = pattern.strip_prefix("*.") {
        host == apex || host.ends_with(&format!(".{apex}"))
    } else if pattern.contains('*') || pattern.contains('?') {
        wildcard_match(&host, &pattern)
    } else {
        host == pattern
    }
}

fn wildcard_match(text: &str, pattern: &str) -> bool {
    // 简单 glob：* 任意串，? 单字符
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 从 "host:port" / "host" 提取小写主机名（IPv6 方括号会被去掉）。
pub fn split_host_port(authority: &str) -> (&str, Option<u16>) {
    let authority = authority.trim();
    if let Some(rest) = authority.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = &rest[..end];
            let port = rest[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok());
            return (host, port);
        }
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h, p.parse().ok()),
        _ => (authority, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rules() {
        assert!(host_matches("api.anthropic.com", "api.anthropic.com"));
        assert!(!host_matches("evilapi.anthropic.com", "api.anthropic.com"));
        assert!(host_matches("api.anthropic.com", "*.anthropic.com"));
        assert!(host_matches("anthropic.com", "*.anthropic.com"));
        assert!(host_matches("a.b.anthropic.com", "*.anthropic.com"));
        assert!(!host_matches("notanthropic.com", "*.anthropic.com"));
        assert!(host_matches("API.Anthropic.com.", "api.anthropic.com"));
    }

    #[test]
    fn path_rules_and_defaults() {
        let rules = default_rules();
        assert!(rules.intercepts_host("api.anthropic.com"));
        assert!(!rules.intercepts_host("www.google.com"));
        let (rule, proto) = rules.match_request("api.anthropic.com", "/v1/messages").unwrap();
        assert_eq!(rule.name, "anthropic");
        assert_eq!(proto, Some(Protocol::Anthropic));
        assert!(rules.match_request("api.anthropic.com", "/v1/organizations").is_none());
        assert!(rules.match_request("chatgpt.com", "/backend-api/codex/responses").is_some());
        assert!(rules.match_request("chatgpt.com", "/").is_none());
        let (rule, _) = rules.match_request("generativelanguage.googleapis.com", "/v1beta/models/gemini-2.5-pro:streamGenerateContent").unwrap();
        assert_eq!(rule.name, "gemini");

        // Freecode：只解析推理路径，账号/遥测等同 host 路径保持透传
        assert!(rules.intercepts_host("api.freecode.sh"));
        let (rule, proto) = rules
            .match_request("api.freecode.sh", "/api/workspace/inference/v1/messages")
            .unwrap();
        assert_eq!(rule.name, "freecode");
        assert_eq!(proto, None);
        assert!(rules
            .match_request("api.freecode.sh", "/api/workspace/inference/v1/resume")
            .is_some());
        assert!(rules.match_request("api.freecode.sh", "/v1/alpha/telemetry").is_none());
        assert!(rules.match_request("api.freecode.sh", "/").is_none());
    }

    #[test]
    fn pac_contains_fallback_and_rules() {
        let rules = default_rules();
        let pac = rules.pac_script(8787, Some("127.0.0.1:7890"), &["*zhihu.com".to_string(), "localhost".to_string()]);
        assert!(pac.contains("PROXY 127.0.0.1:8787; PROXY 127.0.0.1:7890"));
        assert!(pac.contains("host === \"api.anthropic.com\""));
        assert!(pac.contains("host === \"api.freecode.sh\""));
        assert!(pac.contains("shExpMatch(host, \"*zhihu.com\")"));
        assert!(pac.contains("return \"PROXY 127.0.0.1:7890\";"));
        assert!(!pac.contains("DIRECT\";\n}"));
    }

    #[test]
    fn user_rules_merge_and_errors() {
        let dir = std::env::temp_dir().join(format!("trproxy-rules-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("proxy-rules.json");

        // 文件不存在：纯内置规则
        let base = Rules::try_load_with(Some(&path)).unwrap();
        assert_eq!(base.providers.len(), default_rules().providers.len());
        assert!(base.match_request("api.example-llm.test", "/v1/chat/completions").is_none());

        // 新增 provider + 同名覆盖；无需重新编译
        std::fs::write(
            &path,
            r#"{"providers":[
                {"name":"example-llm","hosts":["api.example-llm.test"],"paths":["/v1/chat/completions"]},
                {"name":"freecode","hosts":["override.freecode.test"],"paths":["/x"]}
            ]}"#,
        )
        .unwrap();
        let merged = Rules::try_load_with(Some(&path)).unwrap();
        assert!(merged.intercepts_host("api.example-llm.test"));
        let (rule, _) = merged.match_request("api.example-llm.test", "/v1/chat/completions").unwrap();
        assert_eq!(rule.name, "example-llm");
        assert!(merged.intercepts_host("override.freecode.test"));
        assert!(!merged.intercepts_host("api.freecode.sh")); // 同名整条替换
        let pac = merged.pac_script(8787, None, &[]);
        assert!(pac.contains("host === \"api.example-llm.test\""));

        // 非法 JSON：返回 Err，不污染调用方已有规则
        std::fs::write(&path, "{ not json").unwrap();
        assert!(Rules::try_load_with(Some(&path)).is_err());
        // 缺少关键字段：同样是 Err
        std::fs::write(&path, r#"{"providers":[{"name":"","hosts":[]}]}"#).unwrap();
        assert!(Rules::try_load_with(Some(&path)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serialized_rules_roundtrip() {
        let rules = default_rules();
        let json = serde_json::to_string(&rules).unwrap();
        let back: Rules = serde_json::from_str(&json).unwrap();
        assert_eq!(back.providers.len(), rules.providers.len());
        assert!(back.match_request("api.freecode.sh", "/api/workspace/inference/v1/messages").is_some());
    }

    #[test]
    fn split_hosts() {
        assert_eq!(split_host_port("api.openai.com:443"), ("api.openai.com", Some(443)));
        assert_eq!(split_host_port("example.com"), ("example.com", None));
        assert_eq!(split_host_port("[::1]:8787"), ("::1", Some(8787)));
    }
}
