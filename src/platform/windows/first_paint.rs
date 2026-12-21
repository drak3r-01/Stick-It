//! No window of Stick-It appears before it is painted. Otherwise Windows shows an empty frame (or the previous
//! content) for a moment between the display of the window and its first paint.
use crate::diagnostics::trace;
use std::cell::RefCell;
use std::collections::HashSet;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HCBT_CREATEWND, KillTimer, SetTimer, SetWindowsHookExW, WH_CBT, WM_NCDESTROY, WM_PAINT,
    WM_SHOWWINDOW, WM_TIMER,
};

/// Class name given by winit to its windows.
const WINIT_CLASS: &str = "Window Class";
const SUBCLASS_ID: usize = 3;

/// Safety net: the window appears even if the paint never comes.
const FALLBACK_TIMER: usize = 0x5354;
const FALLBACK_MS: u32 = 250;
/// The compositor may still show an empty frame right after the first paint (measured on the bench: about 50 ms for
/// a new window, 17 ms for one shown again): wait a little before revealing the window.
const SETTLE_TIMER: usize = 0x5355;
const SETTLE_NEW_WINDOW_MS: u32 = 90;
const SETTLE_MS: u32 = 35;

thread_local! {
    /// Windows already shown once.
    static SHOWN: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

/// Watches the creation of the windows of this thread. Each one is then hidden by the compositor ("cloaked") every
/// time it is shown, until its first paint.
pub fn hide_windows_until_painted() {
    unsafe extern "system" fn on_window_event(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            if code == HCBT_CREATEWND as i32 {
                let window = HWND(wparam.0 as *mut _);
                let class = super::class_name(window);
                let is_popup = class == super::POPUP_CLASS;
                if is_popup || class == WINIT_CLASS {
                    let _ = SetWindowSubclass(window, Some(cloak_until_painted), SUBCLASS_ID, is_popup as usize);
                    trace(format_args!("created {class} {:?}", window.0));
                }
            }
            CallNextHookEx(None, code, wparam, lparam)
        }
    }
    unsafe {
        let _ = SetWindowsHookExW(WH_CBT, Some(on_window_event), None, GetCurrentThreadId());
    }
}

fn set_cloaked(window: HWND, cloaked: bool) {
    let value = cloaked as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(window, DWMWA_CLOAK, &value as *const i32 as *const _, 4);
    }
}

unsafe extern "system" fn cloak_until_painted(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    is_popup: usize,
) -> LRESULT {
    unsafe {
        match message {
            // Shown by ShowWindow (lparam is 0), not because its owner window was restored.
            WM_SHOWWINDOW if wparam.0 != 0 && lparam.0 == 0 => {
                if is_popup != 0 {
                    let disabled = 1i32;
                    let value = &disabled as *const i32 as *const _;
                    let _ = DwmSetWindowAttribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, value, 4);
                }
                set_cloaked(window, true);
                let _ = KillTimer(Some(window), SETTLE_TIMER);
                SetTimer(Some(window), FALLBACK_TIMER, FALLBACK_MS, None);
                trace(format_args!("cloaked {:?}", window.0));
            }
            // Slint paints during WM_PAINT: the image is ready when it returns.
            WM_PAINT => {
                let result = DefSubclassProc(window, message, wparam, lparam);
                if KillTimer(Some(window), FALLBACK_TIMER).is_ok() {
                    let is_new = SHOWN.with(|shown| shown.borrow_mut().insert(window.0 as isize));
                    SetTimer(Some(window), SETTLE_TIMER, if is_new { SETTLE_NEW_WINDOW_MS } else { SETTLE_MS }, None);
                }
                return result;
            }
            WM_TIMER if wparam.0 == FALLBACK_TIMER || wparam.0 == SETTLE_TIMER => {
                let _ = KillTimer(Some(window), wparam.0);
                SHOWN.with(|shown| shown.borrow_mut().insert(window.0 as isize));
                set_cloaked(window, false);
                trace(format_args!("uncloaked {:?} (painted: {})", window.0, wparam.0 == SETTLE_TIMER));
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                SHOWN.with(|shown| shown.borrow_mut().remove(&(window.0 as isize)));
            }
            _ => {}
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}
