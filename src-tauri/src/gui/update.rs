//! 更新检查：读取仓库里的 latest.json，与当前版本比较。
//! 点击版本号可手动检查；发现新版本后在状态栏提示，点击打开下载页。

use std::sync::mpsc::Sender;
use std::time::Duration;

const LATEST_URL: &str =
    "https://raw.githubusercontent.com/hkm-a/token-record/main/public/latest.json";
const RELEASES_URL: &str = "https://github.com/hkm-a/token-record/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
}

pub enum UpdateEvent {
    Checked(Result<Option<UpdateInfo>, String>),
}

pub fn spawn_check(tx: Sender<UpdateEvent>, ctx: egui::Context) {
    let _ = std::thread::Builder::new()
        .name("tr-update".into())
        .spawn(move || {
            let result = check();
            let _ = tx.send(UpdateEvent::Checked(result));
            ctx.request_repaint();
        });
}

fn check() -> Result<Option<UpdateInfo>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(LATEST_URL)
            .header("User-Agent", "token-record")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let text = resp.text().await.map_err(|e| e.to_string())?;
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let latest = value
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .trim_start_matches('v')
            .to_string();
        if latest.is_empty() || !is_newer(&latest, env!("CARGO_PKG_VERSION")) {
            return Ok(None);
        }
        let url = value
            .pointer("/platforms/windows-x86_64/url")
            .and_then(|v| v.as_str())
            .unwrap_or(RELEASES_URL)
            .to_string();
        Ok(Some(UpdateInfo { version: latest, url }))
    })
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<u64>().ok())
            .collect()
    }
    let a = parts(latest);
    let b = parts(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        // cmd start 使用系统默认浏览器打开链接
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}
