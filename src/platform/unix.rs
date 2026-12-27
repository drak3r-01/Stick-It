//! Linux (and other Unix systems). Windows-only refinements do nothing here.
use super::WindowKind;
use crate::app::Area;
use crate::colors::Rgb;
use slint::winit_030::winit::monitor::MonitorHandle;
use slint::winit_030::winit::window::{Window, WindowAttributes};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::Command;

pub fn hide_windows_until_painted() {}
pub fn style_note_window(_: &Window, _: Rgb, _: bool) {}
pub fn style_menu_window(_: &Window) {}
pub fn style_message_window(_: &Window) {}
pub fn style_list_window(_: &Window, _: Rgb) {}
pub fn set_note_border(_: &Window, _: Rgb) {}
pub fn set_note_pinned(_: &Window, _: bool) {}
pub fn raise_among_notes(_: &Window) {}

/// The panel reduces the icon to its own size.
pub fn tray_icon_size() -> i32 {
    32
}

#[cfg(not(target_os = "linux"))]
mod no_desktop {
    pub fn has_tray_icon() -> bool {
        false
    }
    pub fn has_folder_picker() -> bool {
        false
    }
    pub fn pick_folder(_: &std::path::Path, _: impl FnOnce(std::path::PathBuf) + Send + 'static) {}
    pub fn starts_with_session() -> bool {
        false
    }
    pub fn set_starts_with_session(_: bool) {}
    pub fn watch_session_end(_: impl Fn() + Send + 'static) {}
}
#[cfg(not(target_os = "linux"))]
pub use no_desktop::*;

/// Wayland does not let a window remember its place or stay above the others: a sticky note needs both. X11 programs
/// run there too.
pub fn prepare_environment() {
    if std::env::var_os("DISPLAY").is_some() {
        // SAFETY: called at the beginning of `main`, before anything reads the environment from another thread.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
}

/// On X11, "utility" windows do not appear in the taskbar.
pub fn window_attributes(attributes: WindowAttributes, kind: WindowKind) -> WindowAttributes {
    #[cfg(target_os = "linux")]
    if kind != WindowKind::Standard {
        use slint::winit_030::winit::platform::x11::{WindowAttributesExtX11, WindowType};
        let kind = if kind == WindowKind::Message { WindowType::Notification } else { WindowType::Utility };
        return attributes.with_x11_window_type(vec![kind]);
    }
    let _ = kind;
    attributes
}

/// winit does not know the place of the panels on Linux.
pub fn work_area(screen: &MonitorHandle) -> Area {
    let (position, size) = (screen.position(), screen.size());
    Area {
        left: position.x,
        top: position.y,
        right: position.x + size.width as i32,
        bottom: position.y + size.height as i32,
    }
}

/// Opens a web address or a folder with the default application.
pub fn open(target: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut child) = Command::new(opener).arg(target).spawn() {
        // Wait for it, otherwise it would stay in the process table until we stop.
        std::thread::spawn(move || child.wait());
    }
}

/// Returns false when Stick-It already runs: the running one is then told to show its notes (`on_wake`).
pub fn claim_single_instance(on_wake: impl Fn() + Send + 'static) -> bool {
    let folder = dirs::runtime_dir().or_else(|| dirs::data_local_dir().map(|data| data.join("stick-it")));
    let Some(folder) = folder else { return true };
    let socket = folder.join("stick-it.sock");
    if UnixStream::connect(&socket).is_ok() {
        return false;
    }
    // Nobody answers: the file was left by an instance that is gone.
    let _ = std::fs::create_dir_all(&folder);
    let _ = std::fs::remove_file(&socket);
    if let Ok(listener) = UnixListener::bind(&socket) {
        std::thread::spawn(move || {
            while listener.accept().is_ok() {
                on_wake();
            }
        });
    }
    true
}

/// Calls `on_change` once at the beginning, then after each change in the folder, until it returns false.
#[cfg(target_os = "linux")]
pub fn watch_folder(folder: &Path, mut on_change: impl FnMut() -> bool) {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let events = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_FROM | WatchFlags::MOVED_TO | WatchFlags::DELETE;
    let Ok(watcher) = inotify::init(CreateFlags::CLOEXEC) else { return };
    if inotify::add_watch(&watcher, folder, events).is_err() {
        return;
    }
    let mut buffer = [0u8; 4096];
    // What happened does not matter, a scan finds out.
    while on_change() && rustix::io::read(&watcher, &mut buffer).is_ok_and(|length| length > 0) {}
}

#[cfg(not(target_os = "linux"))]
pub fn watch_folder(_: &Path, mut on_change: impl FnMut() -> bool) {
    on_change();
}
