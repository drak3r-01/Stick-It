//! Windows integration: look of the windows, notes resting on the desktop, system services.
mod desktop;
mod first_paint;
mod system;

pub use desktop::{raise_among_notes, set_note_pinned, watch_session_end};
pub use first_paint::hide_windows_until_painted;
pub use system::{
    claim_single_instance, open, pick_folder, set_starts_with_session, starts_with_session, watch_folder,
};

use super::WindowKind;
use crate::app::Area;
use crate::colors::Rgb;
use slint::winit_030::winit;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClassNameW, GetSystemMetrics, GetWindowLongPtrW, SM_CXSMICON, STYLESTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WM_STYLECHANGING,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use winit::dpi::PhysicalSize;
use winit::monitor::MonitorHandle;
use winit::platform::windows::{
    Color, CornerPreference, IconExtWindows, MonitorHandleExtWindows, WindowAttributesExtWindows, WindowExtWindows,
};
use winit::window::{Icon, Window, WindowAttributes};

pub fn has_tray_icon() -> bool {
    true
}

pub fn has_folder_picker() -> bool {
    true
}

pub fn prepare_environment() {}

/// Window class of the notes and the menu.
const POPUP_CLASS: &str = "StickIt.Popup";
const TOOL_WINDOW_SUBCLASS_ID: usize = 2;

/// Notes belong to an invisible window: they never get a taskbar button. The menu has no owner, because a window
/// owned by one that is not topmost would stay behind the notes while the desktop is shown.
pub fn window_attributes(attributes: WindowAttributes, kind: WindowKind) -> WindowAttributes {
    if kind == WindowKind::Standard {
        return attributes;
    }
    let attributes = attributes.with_skip_taskbar(true).with_class_name(POPUP_CLASS);
    match kind {
        WindowKind::Note => attributes.with_owner_window(desktop::notes_owner()),
        WindowKind::QuietNote => attributes.with_owner_window(desktop::notes_owner()).with_active(false),
        WindowKind::Message => attributes.with_active(false),
        _ => attributes,
    }
}

fn handle_of(window: &Window) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

fn class_name(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length])
}

fn to_winit_color([r, g, b]: Rgb) -> Color {
    Color::from_rgb(r, g, b)
}

/// Rounded corners and shadow of Windows 11, no taskbar button, and visible when the desktop is shown.
pub fn style_note_window(window: &Window, border: Rgb, pinned: bool) {
    window.set_undecorated_shadow(true);
    window.set_corner_preference(CornerPreference::Round);
    set_note_border(window, border);
    let Some(handle) = handle_of(window) else { return };
    unsafe {
        // Do not fade to glass when hovering the "Show desktop" button.
        let excluded = 1i32;
        let _ = DwmSetWindowAttribute(handle, DWMWA_EXCLUDED_FROM_PEEK, &excluded as *const i32 as *const _, 4);
    }
    make_tool_window(handle);
    desktop::add_note(handle);
    set_note_pinned(window, pinned);
}

/// Area of a screen without the taskbar.
pub fn work_area(screen: &MonitorHandle) -> Area {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let is_known = unsafe { GetMonitorInfoW(HMONITOR(screen.hmonitor() as *mut _), &mut info) }.as_bool();
    if !is_known {
        let (position, size) = (screen.position(), screen.size());
        info.rcWork = RECT {
            left: position.x,
            top: position.y,
            right: position.x + size.width as i32,
            bottom: position.y + size.height as i32,
        };
    }
    let RECT { left, top, right, bottom } = info.rcWork;
    Area { left, top, right, bottom }
}

pub fn style_menu_window(window: &Window) {
    window.set_undecorated_shadow(true);
    window.set_corner_preference(CornerPreference::Round);
    if let Some(handle) = handle_of(window) {
        make_tool_window(handle);
        desktop::set_menu(handle);
    }
}

pub fn style_message_window(window: &Window) {
    window.set_undecorated_shadow(true);
    window.set_corner_preference(CornerPreference::Round);
    if let Some(handle) = handle_of(window) {
        make_tool_window(handle);
    }
}

/// The title bar takes the color of the window, as in the applications of Windows 11.
pub fn style_list_window(window: &Window, background: Rgb) {
    window.set_title_background_color(Some(to_winit_color(background)));
    // The executable contains the icon drawn for each size: sharper than a big one reduced by Windows.
    let icon = |size: f64| {
        let size = (size * window.scale_factor()).round() as u32;
        Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
    };
    window.set_window_icon(icon(16.0));
    window.set_taskbar_icon(icon(32.0));
}

/// Width of the icons of the notification area, in pixels.
pub fn tray_icon_size() -> i32 {
    unsafe { GetSystemMetrics(SM_CXSMICON) }
}

pub fn set_note_border(window: &Window, border: Rgb) {
    window.set_border_color(Some(to_winit_color(border)));
}

/// Tool window: no taskbar button, not listed by Alt+Tab. winit resets the style now and then, hence the subclass.
fn make_tool_window(window: HWND) {
    unsafe extern "system" fn keep_tool_style(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        unsafe {
            if message == WM_STYLECHANGING && wparam.0 as i32 == GWL_EXSTYLE.0 {
                let style = &mut *(lparam.0 as *mut STYLESTRUCT);
                style.styleNew = (style.styleNew | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
            }
            DefSubclassProc(window, message, wparam, lparam)
        }
    }
    unsafe {
        let _ = SetWindowSubclass(window, Some(keep_tool_style), TOOL_WINDOW_SUBCLASS_ID, 0);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let tool_style = (style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(window, GWL_EXSTYLE, tool_style);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags);
    }
}
