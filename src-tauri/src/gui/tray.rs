//! 系统托盘：显示/隐藏、刷新、展开/折叠为 HUD、退出；左键点击切换显示。

use std::sync::mpsc::Sender;

use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone)]
pub enum TrayMsg {
    Menu(String),
    LeftClick,
}

pub struct Tray {
    pub _icon: TrayIcon,
    pub _items: Vec<MenuItem>,
}

pub fn create(tx: Sender<TrayMsg>, ctx: egui::Context) -> Result<Tray, String> {
    let show = MenuItem::with_id("show", "显示/隐藏", true, None);
    let refresh = MenuItem::with_id("refresh", "刷新", true, None);
    // HUD 默认不显示展开按钮，托盘里的这一项是回到完整面板的入口
    let toggle = MenuItem::with_id("toggle_compact", "展开/折叠为 HUD", true, None);
    let quit = MenuItem::with_id("quit", "退出", true, None);
    let menu = Menu::with_items(&[&show, &refresh, &toggle, &quit]).map_err(|e| e.to_string())?;

    let (rgba, w, h) = crate::gui::icon::load_rgba().ok_or_else(|| "无法解码应用图标".to_string())?;
    let (small, sw, sh) = crate::gui::icon::downscale(&rgba, w, h, 32);
    let icon = Icon::from_rgba(small, sw, sh).map_err(|e| e.to_string())?;

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        // 左键切换显示/隐藏，右键才弹出菜单
        .with_menu_on_left_click(false)
        .with_icon(icon)
        .with_tooltip("Token记录")
        .build()
        .map_err(|e| e.to_string())?;

    let tx_menu = tx.clone();
    let ctx_menu = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let _ = tx_menu.send(TrayMsg::Menu(event.id.0));
        ctx_menu.request_repaint();
    })));

    let ctx_tray = ctx;
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = tx.send(TrayMsg::LeftClick);
            ctx_tray.request_repaint();
        }
    }));

    Ok(Tray {
        _icon: tray_icon,
        _items: vec![show, refresh, toggle, quit],
    })
}
