//! Intégration Windows : style des fenêtres de notes, notes « posées sur le bureau »,
//! instance unique, sélecteur de dossier et ouverture de liens.
use slint::winit_030::winit;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    DefSubclassProc, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, RemoveWindowSubclass, SIGDN_FILESYSPATH,
    SetWindowSubclass, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_BOTTOM, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    STYLESTRUCT, SetWindowLongPtrW, SetWindowPos, WINDOWPOS, WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::{HSTRING, PCWSTR, w};

fn hwnd(win: &winit::window::Window) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match win.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Fenêtre de note : coins arrondis et ombre de Windows 11, absente de la barre des tâches et d'Alt+Tab.
pub fn style_note(win: &winit::window::Window, border: [u8; 3], pinned: bool) {
    use winit::platform::windows::{Color, CornerPreference, WindowExtWindows};
    win.set_undecorated_shadow(true);
    win.set_corner_preference(CornerPreference::Round);
    win.set_border_color(Some(Color::from_rgb(border[0], border[1], border[2])));
    let Some(h) = hwnd(win) else { return };
    unsafe {
        // winit réécrit le style étendu à chaque changement d'attribut : on le corrige au passage.
        let _ = SetWindowSubclass(h, Some(tool_style), 2, 0);
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize));
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
    set_desktop(win, !pinned);
}

pub fn set_border(win: &winit::window::Window, border: [u8; 3]) {
    use winit::platform::windows::{Color, WindowExtWindows};
    win.set_border_color(Some(Color::from_rgb(border[0], border[1], border[2])));
}

/// Note « posée sur le bureau » : elle reste sous les autres fenêtres, même quand on clique dessus.
pub fn set_desktop(win: &winit::window::Window, on: bool) {
    let Some(h) = hwnd(win) else { return };
    unsafe {
        if on {
            let _ = SetWindowSubclass(h, Some(keep_bottom), 1, 0);
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        } else {
            let _ = RemoveWindowSubclass(h, Some(keep_bottom), 1);
        }
    }
}

unsafe extern "system" fn tool_style(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if msg == WM_STYLECHANGING && wp.0 as i32 == GWL_EXSTYLE.0 {
            let s = &mut *(lp.0 as *mut STYLESTRUCT);
            s.styleNew = (s.styleNew | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

unsafe extern "system" fn keep_bottom(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        if msg == WM_WINDOWPOSCHANGING {
            let p = &mut *(lp.0 as *mut WINDOWPOS);
            p.flags &= !SWP_NOZORDER;
            p.hwndInsertAfter = HWND_BOTTOM;
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

/// Une seule instance : la seconde réveille la première (qui affiche ses notes) puis s'arrête.
pub fn single_instance(on_wake: impl Fn() + Send + 'static) -> bool {
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\StickIt-instance"));
        if mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\StickIt-wake")) { let _ = SetEvent(e); }
            return false;
        }
        std::mem::forget(mutex);
        if let Ok(ev) = CreateEventW(None, false, false, w!("Local\\StickIt-wake")) {
            let raw = ev.0 as usize;
            std::thread::spawn(move || loop {
                WaitForSingleObject(HANDLE(raw as *mut _), INFINITE);
                on_wake();
            });
        }
        true
    }
}

/// Sélecteur de dossier natif.
pub fn pick_folder(start: &Path) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        d.SetTitle(w!("Dossier des notes")).ok()?;
        if let Ok(item) = windows::Win32::UI::Shell::SHCreateItemFromParsingName::<_, _, windows::Win32::UI::Shell::IShellItem>(&HSTRING::from(start.as_os_str()), None) {
            let _ = d.SetFolder(&item);
        }
        d.Show(None).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Ouvre un lien ou un dossier avec l'application par défaut.
pub fn open(target: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}
