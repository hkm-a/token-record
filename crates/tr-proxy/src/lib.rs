//! Token Record 本地用量采集代理（trproxy）的核心库。
//!
//! 模块划分：
//! - [`rules`]：按特征白名单（host + path + 协议）决定是否解密/解析，并生成 PAC；
//! - [`usage`]：从响应体旁路提取 token 用量（JSON / SSE，多协议）；
//! - [`connector`]：上游出站连接（直连或经系统代理 CONNECT），复用系统已有代理；
//! - [`handler`]：hudsucker 请求/响应处理器（本地 PAC、流式透传、解析落盘）；
//! - [`recorder`]：把用量以旧 `proxy_usage.jsonl` 的行格式追加落盘；
//! - [`pricing`]：编译期复用 `src-tauri/pricing.json` 的定价；
//! - [`ca`]：本地根证书加载/生成（文件名与旧原型一致）；
//! - [`system_proxy`]：PAC 安装/卸载/状态（显式 CLI 调用，不自动改系统）。

pub mod ca;
pub mod connector;
pub mod handler;
pub mod pricing;
pub mod recorder;
pub mod rules;
pub mod system_proxy;
pub mod usage;

use std::path::PathBuf;

/// 与主程序一致的配置目录（Windows 下为 `%APPDATA%\token-record`）。
/// 可用环境变量 `TOKENREC_CONFIG_DIR` 覆盖（CLI `--config-dir` 与测试会用到）。
pub fn config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("TOKENREC_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("token-record")
}
