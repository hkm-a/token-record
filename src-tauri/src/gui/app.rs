//! egui 应用主体：状态管理、事件泵（worker / 托盘 / 更新）、窗口尺寸与圆角同步。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;
use token_record_lib::config;
use token_record_lib::core::types::SnapshotOutput;

use super::draw::{self, Action, DrawCtx, VersionKind};
use super::platform;
use super::tray::{self, Tray, TrayMsg};
use super::update::{self, UpdateEvent, UpdateInfo};
use super::view::ViewData;
use super::worker::{self, Worker, WorkerEvent};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone)]
enum VersionUi {
    Normal,
    Checking,
    Available(UpdateInfo),
    UpToDate(Instant),
    Failed(String, Instant),
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct UiState {
    #[serde(default)]
    muted: bool,
}

fn ui_state_path() -> PathBuf {
    config::config_dir().join("ui.json")
}

fn load_ui_state() -> UiState {
    std::fs::read_to_string(ui_state_path())
        .ok()
        .and_then(|s| serde_json::from_str::<UiState>(&s).ok())
        .unwrap_or_default()
}

fn save_ui_state(muted: bool) {
    let path = ui_state_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = serde_json::to_string_pretty(&UiState { muted }) {
        let _ = std::fs::write(path, s);
    }
}

pub struct App {
    ctx: egui::Context,
    hwnd: Option<isize>,

    worker: Worker,
    _tray: Option<Tray>,
    tray_tx: Sender<TrayMsg>,
    tray_rx: Receiver<TrayMsg>,
    update_tx: Sender<UpdateEvent>,
    update_rx: Receiver<UpdateEvent>,

    view: ViewData,
    prev_totals: HashMap<String, u64>,
    have_snapshot: bool,

    compact: bool,
    pinned: bool,
    muted: bool,
    visible: bool,
    quitting: bool,

    reset_armed_until: Option<Instant>,
    reset_in_flight: bool,
    reset_failed: Option<String>,

    version_ui: VersionUi,
    update_checking: bool,
    update_manual: bool,
    auto_check_at: Instant,
    auto_check_done: bool,

    last_size: Option<egui::Vec2>,
    last_region: Option<(i32, i32, i32)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        setup_fonts(&cc.egui_ctx);
        // 固定暗色主题：避免跟随系统浅色主题时弹层（tooltip 等）变成白底
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = egui::Color32::from_rgba_unmultiplied(16, 18, 25, 245);
        visuals.window_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28));
        visuals.window_corner_radius = egui::CornerRadius::same(8);
        cc.egui_ctx.set_visuals(visuals);

        let ctx = cc.egui_ctx.clone();
        let hwnd = platform::hwnd_of(cc);
        let prefs = config::load_prefs();
        let compact = prefs.compact;
        let ui_state = load_ui_state();

        if let Some(h) = hwnd {
            platform::set_acrylic(h, !compact);
            platform::set_topmost(h, true);
        }

        let worker = worker::spawn(ctx.clone());
        let (tray_tx, tray_rx) = mpsc::channel::<TrayMsg>();
        let tray = match tray::create(tray_tx.clone(), ctx.clone()) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("[token-record] 托盘创建失败: {e}");
                None
            }
        };
        let (update_tx, update_rx) = mpsc::channel::<UpdateEvent>();

        Ok(Self {
            ctx,
            hwnd,
            worker,
            _tray: tray,
            tray_tx,
            tray_rx,
            update_tx,
            update_rx,
            view: ViewData::default(),
            prev_totals: HashMap::new(),
            have_snapshot: false,
            compact,
            pinned: true,
            muted: ui_state.muted,
            visible: true,
            quitting: false,
            reset_armed_until: None,
            reset_in_flight: false,
            reset_failed: None,
            version_ui: VersionUi::Normal,
            update_checking: false,
            update_manual: false,
            auto_check_at: Instant::now() + Duration::from_secs(10),
            auto_check_done: false,
            last_size: None,
            last_region: None,
        })
    }

    // ── 窗口显示/隐藏/退出 ────────────────────────────────

    fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.reset_armed_until = None;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        self.worker.set_active(false);
        self.ctx.request_repaint();
    }

    fn show(&mut self) {
        if self.visible {
            return;
        }
        self.visible = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.worker.set_active(true);
        self.worker.refresh_now();
        self.ctx.request_repaint();
    }

    fn quit(&mut self) {
        self.quitting = true;
        if !self.visible {
            self.visible = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        self.ctx.request_repaint();
    }

    fn set_compact(&mut self, compact: bool) {
        if self.compact == compact {
            return;
        }
        self.compact = compact;
        // 持久化：保留其它偏好，仅更新 compact 与版本号
        let mut prefs = config::load_prefs();
        prefs.compact = compact;
        prefs.version = APP_VERSION.to_string();
        config::save_prefs(&prefs);
        if let Some(h) = self.hwnd {
            platform::set_acrylic(h, !compact);
        }
        self.last_size = None;
        self.ctx.request_repaint();
    }

    // ── 快照与更新 ────────────────────────────────────────

    fn on_snapshot(&mut self, out: SnapshotOutput) {
        let mut increased = false;
        for (key, tool) in &out.snapshot.tools {
            let prev = self.prev_totals.get(key).copied().unwrap_or(0);
            if tool.total > prev {
                increased = true;
            }
        }
        if self.have_snapshot && increased && !self.muted && self.visible {
            platform::beep();
        }
        self.prev_totals = out
            .snapshot
            .tools
            .iter()
            .map(|(k, t)| (k.clone(), t.total))
            .collect();
        self.have_snapshot = true;
        self.view = ViewData::from_output(&out);
    }

    fn on_version_click(&mut self) {
        match &self.version_ui {
            VersionUi::Available(info) => {
                update::open_url(&info.url);
            }
            VersionUi::Checking => {}
            _ => {
                if self.update_checking {
                    return;
                }
                self.update_checking = true;
                self.update_manual = true;
                self.version_ui = VersionUi::Checking;
                update::spawn_check(self.update_tx.clone(), self.ctx.clone());
                self.ctx.request_repaint();
            }
        }
    }

    fn version_display(&self) -> (String, VersionKind, String) {
        match &self.version_ui {
            VersionUi::Normal => (
                format!("v{APP_VERSION}"),
                VersionKind::Normal,
                "点击检查更新".to_string(),
            ),
            VersionUi::Checking => (
                "检查中…".to_string(),
                VersionKind::Normal,
                "正在检查更新…".to_string(),
            ),
            VersionUi::Available(info) => (
                format!("v{}", info.version),
                VersionKind::Update,
                format!("点击更新至 v{}", info.version),
            ),
            VersionUi::UpToDate(_) => (
                "已最新".to_string(),
                VersionKind::Normal,
                "已是最新版本".to_string(),
            ),
            VersionUi::Failed(e, _) => (
                "检查失败".to_string(),
                VersionKind::Normal,
                format!("检查失败：{e}"),
            ),
        }
    }

    // ── 事件泵 ────────────────────────────────────────────

    fn pump_worker(&mut self) {
        while let Ok(ev) = self.worker.rx.try_recv() {
            match ev {
                WorkerEvent::Snapshot(out) => self.on_snapshot(out),
                WorkerEvent::ResetDone(result) => {
                    self.reset_in_flight = false;
                    match result {
                        Ok(()) => self.reset_failed = None,
                        Err(e) => self.reset_failed = Some(e),
                    }
                }
            }
        }
    }

    fn pump_tray(&mut self) {
        while let Ok(msg) = self.tray_rx.try_recv() {
            match msg {
                TrayMsg::LeftClick => {
                    if self.visible {
                        self.hide();
                    } else {
                        self.show();
                    }
                }
                TrayMsg::Menu(id) => match id.as_str() {
                    "show" => {
                        if self.visible {
                            self.hide();
                        } else {
                            self.show();
                        }
                    }
                    "refresh" => {
                        if !self.visible {
                            self.show();
                        }
                        self.worker.refresh_now();
                    }
                    "toggle_compact" => {
                        if !self.visible {
                            self.show();
                        }
                        let next = !self.compact;
                        self.set_compact(next);
                    }
                    "quit" => self.quit(),
                    _ => {}
                },
            }
        }
        let _ = &self.tray_tx;
    }

    fn pump_update(&mut self) {
        while let Ok(UpdateEvent::Checked(result)) = self.update_rx.try_recv() {
            self.update_checking = false;
            let manual = self.update_manual;
            self.update_manual = false;
            self.version_ui = match result {
                Ok(Some(info)) => VersionUi::Available(info),
                Ok(None) => {
                    if manual {
                        VersionUi::UpToDate(Instant::now())
                    } else {
                        VersionUi::Normal
                    }
                }
                Err(e) => {
                    if manual {
                        VersionUi::Failed(e, Instant::now())
                    } else {
                        VersionUi::Normal
                    }
                }
            };
        }
    }

    fn tick_auto_update(&mut self, now: Instant) {
        if self.auto_check_done || now < self.auto_check_at {
            return;
        }
        self.auto_check_done = true;
        if !self.update_checking && !matches!(self.version_ui, VersionUi::Available(_)) {
            self.update_checking = true;
            self.update_manual = false;
            update::spawn_check(self.update_tx.clone(), self.ctx.clone());
        }
    }

    fn sync_region(&mut self, ctx: &egui::Context) {
        let Some(h) = self.hwnd else {
            return;
        };
        let Some((w, hgt)) = platform::window_size(h) else {
            return;
        };
        let radius =
            ((if self.compact { 13.0 } else { 18.0 }) * ctx.pixels_per_point()).round() as i32;
        let key = (w, hgt, radius);
        if self.last_region != Some(key) {
            platform::set_round_region(h, radius);
            self.last_region = Some(key);
        }
    }

    fn apply_action(&mut self, action: Action) {
        match action {
            Action::Refresh => {
                self.worker.refresh_now();
            }
            Action::ResetClick => {
                if self.reset_in_flight {
                    return;
                }
                let now = Instant::now();
                self.reset_failed = None;
                match self.reset_armed_until {
                    Some(t) if now < t => {
                        self.reset_armed_until = None;
                        self.reset_in_flight = true;
                        let (tx, _rx) = mpsc::channel();
                        self.worker.reset(tx);
                    }
                    _ => {
                        self.reset_armed_until = Some(now + Duration::from_secs(3));
                    }
                }
                self.ctx.request_repaint();
            }
            Action::ToggleCompact => {
                let next = !self.compact;
                self.set_compact(next);
            }
            Action::Close | Action::Hide => self.hide(),
            Action::Quit => self.quit(),
            Action::TogglePin => {
                self.pinned = !self.pinned;
                if let Some(h) = self.hwnd {
                    platform::set_topmost(h, self.pinned);
                }
                self.ctx.request_repaint();
            }
            Action::ToggleMute => {
                self.muted = !self.muted;
                save_ui_state(self.muted);
                if !self.muted {
                    platform::beep();
                }
                self.ctx.request_repaint();
            }
            Action::VersionClick => self.on_version_click(),
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();

        // 关闭请求：非退出操作一律拦截并隐藏到托盘
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide();
        }

        // 重置确认 3 秒超时
        if let Some(t) = self.reset_armed_until {
            if now >= t {
                self.reset_armed_until = None;
            }
        }

        // 版本提示的临时状态过期
        let expired = match &self.version_ui {
            VersionUi::UpToDate(t) => now.saturating_duration_since(*t) >= Duration::from_secs(2),
            VersionUi::Failed(_, t) => {
                now.saturating_duration_since(*t) >= Duration::from_millis(2500)
            }
            _ => false,
        };
        if expired {
            self.version_ui = VersionUi::Normal;
        }

        self.pump_worker();
        self.pump_tray();
        self.pump_update();
        self.tick_auto_update(now);
        self.sync_region(ctx);

        if self.visible {
            // 呼吸绿点 / 更新脉冲 / HUD hover 过渡需要持续重绘
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let time = ui.input(|i| i.time);
        let (version_text, version_kind, version_tooltip) = self.version_display();
        let reset_armed = self
            .reset_armed_until
            .map(|t| now < t)
            .unwrap_or(false);
        let dc = DrawCtx {
            data: &self.view,
            compact: self.compact,
            pinned: self.pinned,
            muted: self.muted,
            reset_armed,
            reset_in_flight: self.reset_in_flight,
            reset_failed: self.reset_failed.as_deref(),
            version_text: &version_text,
            version_kind,
            version_tooltip: &version_tooltip,
            time,
        };
        let mut actions: Vec<Action> = Vec::new();
        let desired = draw::draw(ui, &dc, &mut actions);

        let changed = match self.last_size {
            Some(prev) => (prev - desired).length() > 0.5,
            None => true,
        };
        if changed {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(desired));
            self.last_size = Some(desired);
        }

        for action in actions {
            self.apply_action(action);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

/// 加载系统微软雅黑（常规 + 粗体），粗体注册为自定义族 "bold"。
fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let reg_bytes = std::fs::read(r"C:\Windows\Fonts\msyh.ttc").ok();
    let bold_bytes = std::fs::read(r"C:\Windows\Fonts\msyhbd.ttc")
        .ok()
        .or_else(|| reg_bytes.clone());

    if let Some(bytes) = reg_bytes {
        fonts
            .font_data
            .insert("msyh".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "msyh".to_owned());
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("msyh".to_owned());
    }

    if let Some(bytes) = bold_bytes {
        fonts.font_data.insert(
            "msyh_bold".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut fam = vec!["msyh_bold".to_owned()];
        if fonts.font_data.contains_key("msyh") {
            fam.push("msyh".to_owned());
        }
        // 其余默认字体兜底
        if let Some(default_prop) = fonts.families.get(&egui::FontFamily::Proportional) {
            for name in default_prop {
                if name != "msyh" && !fam.contains(name) {
                    fam.push(name.clone());
                }
            }
        }
        fonts
            .families
            .insert(egui::FontFamily::Name(std::sync::Arc::from("bold")), fam);
    } else {
        fonts.families.insert(
            egui::FontFamily::Name(std::sync::Arc::from("bold")),
            fonts
                .families
                .get(&egui::FontFamily::Proportional)
                .cloned()
                .unwrap_or_default(),
        );
    }

    ctx.set_fonts(fonts);
}
