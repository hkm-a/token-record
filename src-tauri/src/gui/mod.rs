//! egui 界面层：窗口绘制、托盘、系统集成。

pub mod app;
pub mod draw;
pub mod format;
pub mod icon;
pub mod meta;
pub mod platform;
pub mod tray;
pub mod update;
pub mod view;
pub mod worker;

use std::sync::Arc;

use eframe::egui;
use token_record_lib::config;

/// 启动 egui 原生窗口应用。
pub fn run() {
    let prefs = config::load_prefs();
    let initial_size = if prefs.compact {
        [236.0, 26.0]
    } else {
        [420.0, 300.0]
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(initial_size)
        .with_min_inner_size([96.0, 26.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_has_shadow(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_title("Token 记录");

    if let Some((rgba, width, height)) = icon::load_rgba() {
        viewport = viewport.with_icon(Arc::new(egui::IconData {
            rgba,
            width,
            height,
        }));
    }

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };

    let result = eframe::run_native(
        "Token记录",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)?) as Box<dyn eframe::App>)),
    );
    if let Err(e) = result {
        eprintln!("[token-record] 启动失败: {e}");
    }
}
