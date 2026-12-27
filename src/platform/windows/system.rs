//! Services of Windows used by the application: single instance, links, folder picker, start with the session.
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
    SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// Returns false when Stick-It already runs: the running one is then told to show its notes (`on_wake`).
pub fn claim_single_instance(on_wake: impl Fn() + Send + 'static) -> bool {
    const WAKE_EVENT: PCWSTR = w!("Local\\StickIt-wake");
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\StickIt-instance"));
        if mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, WAKE_EVENT) {
                let _ = SetEvent(event);
            }
            return false;
        }
        // The mutex is never closed: it lives as long as the process.
        if let Ok(event) = CreateEventW(None, false, false, WAKE_EVENT) {
            let event = event.0 as usize;
            std::thread::spawn(move || {
                while WaitForSingleObject(HANDLE(event as *mut _), INFINITE) == WAIT_OBJECT_0 {
                    on_wake();
                }
            });
        }
        true
    }
}

/// Calls `on_change` once at the beginning, then after each change in the folder, until it returns false.
pub fn watch_folder(folder: &Path, mut on_change: impl FnMut() -> bool) {
    let changes = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    unsafe {
        let Ok(notification) = FindFirstChangeNotificationW(&HSTRING::from(folder.as_os_str()), false, changes) else {
            return;
        };
        while on_change()
            && WaitForSingleObject(notification, INFINITE) == WAIT_OBJECT_0
            && FindNextChangeNotification(notification).is_ok()
        {}
        let _ = FindCloseChangeNotification(notification);
    }
}

/// Calls `on_picked` if the user chooses a folder.
pub fn pick_folder(start: &Path, on_picked: impl FnOnce(PathBuf) + Send + 'static) {
    show_folder_picker(start).map(on_picked);
}

/// Native folder picker.
fn show_folder_picker(start: &Path) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetTitle(w!("Notes folder")).ok()?;
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None) {
            let _ = dialog.SetFolder(&folder);
        }
        dialog.Show(None).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// Opens a web address or a folder with the default application.
pub fn open(target: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Programs started when the user signs in (no administrator rights needed).
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: PCWSTR = w!("Stick-It");

/// False when the program was moved since: the option then has to be chosen again to work.
pub fn starts_with_session() -> bool {
    let mut value = [0u16; 1024];
    let mut size = size_of_val(&value) as u32;
    let (data, length) = (Some(value.as_mut_ptr().cast()), Some(&mut size as *mut u32));
    let result = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, data, length) };
    let command = String::from_utf16_lossy(&value[..(size as usize / 2).min(value.len())]);
    let program = std::env::current_exe().map(|program| format!("\"{}\"", program.display())).unwrap_or_default();
    result.is_ok() && command.to_lowercase().starts_with(&program.to_lowercase())
}

pub fn set_starts_with_session(enabled: bool) {
    unsafe {
        if !enabled {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            return;
        }
        let Ok(program) = std::env::current_exe() else { return };
        // Quoted: the path may contain spaces.
        let command = format!("\"{}\" {}", program.display(), crate::platform::BACKGROUND_OPTION);
        let command: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let bytes = (command.len() * 2) as u32;
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(command.as_ptr().cast()), bytes);
    }
}
