//! Win32 平台封装：圆角窗口区域、系统亚克力、置顶、提示音。
#![cfg(windows)]

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWM_SYSTEMBACKDROP_TYPE,
    DWMWA_SYSTEMBACKDROP_TYPE,
};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, MB_OK, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE,
};

#[inline]
fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// 从 eframe CreationContext / Frame 取出 Win32 HWND。
pub fn hwnd_of(window: &impl HasWindowHandle) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// 当前窗口客户区尺寸（物理像素）。
pub fn window_size(raw: isize) -> Option<(i32, i32)> {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd(raw), &mut rect).ok()?;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

/// 用圆角区域裁剪整个窗口（含系统亚克力与阴影），否则亚克力会铺满矩形窗口，
/// 从内容圆角外露出一圈矩形底纹。radius_px 是物理像素。
pub fn set_round_region(raw: isize, radius_px: i32) -> bool {
    let Some((w, h)) = window_size(raw) else {
        return false;
    };
    let hw = hwnd(raw);
    unsafe {
        if radius_px > 0 {
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius_px * 2, radius_px * 2);
            if rgn.is_invalid() {
                return false;
            }
            // 成功后区域归系统所有，不需要 DeleteObject
            let _ = SetWindowRgn(hw, Some(rgn), true);
        } else {
            let _ = SetWindowRgn(hw, None, true);
        }
    }
    true
}

/// 切换系统亚克力毛玻璃（Win11 22H2+ 使用 DWM 系统背景材质）。
pub fn set_acrylic(raw: isize, on: bool) {
    let value: DWM_SYSTEMBACKDROP_TYPE = if on {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd(raw),
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );
    }
}

pub fn set_topmost(raw: isize, on: bool) {
    let insert_after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            hwnd(raw),
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// 数值增长提示音。
pub fn beep() {
    unsafe {
        let _ = MessageBeep(MB_OK);
    }
}
