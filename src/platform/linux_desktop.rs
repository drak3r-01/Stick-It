//! Services of a Linux desktop: notification area, folder picker, start with the session, end of the session.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Is there a notification area? KDE, XFCE, Cinnamon, MATE and Ubuntu have one; others need an extension.
pub fn has_tray_icon() -> bool {
    static HAS_TRAY_ICON: OnceLock<bool> = OnceLock::new();
    *HAS_TRAY_ICON.get_or_init(|| {
        let ask = || -> zbus::Result<bool> {
            const WATCHER: &str = "org.kde.StatusNotifierWatcher";
            let bus = zbus::blocking::Connection::session()?;
            if !zbus::blocking::fdo::DBusProxy::new(&bus)?.name_has_owner(WATCHER.try_into()?)? {
                return Ok(false);
            }
            let watcher = zbus::blocking::Proxy::new(&bus, WATCHER, "/StatusNotifierWatcher", WATCHER)?;
            watcher.get_property("IsStatusNotifierHostRegistered")
        };
        ask().unwrap_or(false)
    })
}

/// Program of the desktop that asks for a folder.
fn folder_picker() -> Option<&'static str> {
    static PICKER: OnceLock<Option<&str>> = OnceLock::new();
    *PICKER.get_or_init(|| {
        let folders = std::env::var_os("PATH")?;
        let is_installed = |name: &&str| std::env::split_paths(&folders).any(|folder| folder.join(name).is_file());
        ["kdialog", "zenity"].into_iter().find(is_installed)
    })
}

pub fn has_folder_picker() -> bool {
    folder_picker().is_some()
}

/// Calls `on_picked` from another thread if the user chooses a folder.
pub fn pick_folder(start: &Path, on_picked: impl FnOnce(PathBuf) + Send + 'static) {
    let Some(program) = folder_picker() else { return };
    let mut command = Command::new(program);
    if program == "kdialog" {
        command.args(["--title", "Notes folder", "--getexistingdirectory"]).arg(start);
    } else {
        // The slash at the end shows the content of the folder.
        command.args(["--file-selection", "--directory", "--title=Notes folder", "--filename"]).arg(start.join(""));
    }
    std::thread::spawn(move || {
        use std::os::unix::ffi::OsStringExt;
        let Ok(mut output) = command.output() else { return };
        if output.stdout.last() == Some(&b'\n') {
            output.stdout.pop();
        }
        let path = PathBuf::from(std::ffi::OsString::from_vec(output.stdout));
        if output.status.success() && path.is_absolute() {
            on_picked(path);
        }
    });
}

// ---------- Start with the session ----------

fn autostart_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart/stick-it.desktop"))
}

/// Command line in a `.desktop` file.
fn exec_line(program: &Path) -> String {
    let mut quoted = String::new();
    for c in program.to_string_lossy().chars() {
        match c {
            // The value is unescaped twice: as a string of the file, then as a quoted argument.
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => quoted.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!("Exec=\"{quoted}\" {}", super::BACKGROUND_OPTION)
}

pub fn starts_with_session() -> bool {
    let line = std::env::current_exe().map(|program| exec_line(&program)).unwrap_or_default();
    let file = autostart_file().and_then(|path| std::fs::read_to_string(path).ok());
    file.is_some_and(|file| file.lines().any(|other| other == line))
}

pub fn set_starts_with_session(enabled: bool) {
    let (Some(path), Ok(program)) = (autostart_file(), std::env::current_exe()) else { return };
    let _ = if enabled {
        let file =
            format!("[Desktop Entry]\nType=Application\nName=Stick-It\nIcon=stick-it\n{}\n", exec_line(&program));
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, file))
    } else {
        std::fs::remove_file(&path)
    };
}

// ---------- End of the session ----------

/// Calls `on_end` when the session closes, or when the process is asked to stop (`kill`, Ctrl+C in a terminal).
/// Must be called before any other thread starts, so that they all leave the signals to this one.
pub fn watch_session_end(on_end: impl Fn() + Send + 'static) {
    // SAFETY: `signals` is initialized by `sigemptyset`, then only read.
    let signals = unsafe {
        let mut signals = std::mem::zeroed::<libc::sigset_t>();
        libc::sigemptyset(&mut signals);
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            libc::sigaddset(&mut signals, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut());
        signals
    };
    std::thread::spawn(move || {
        let mut signal = 0;
        // SAFETY: both pointers are valid for the duration of the call.
        while unsafe { libc::sigwait(&signals, &mut signal) } == 0 {
            on_end();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_paths_are_quoted() {
        let line = |path: &str| exec_line(Path::new(path));
        assert_eq!(line("/opt/my apps/stick-it"), "Exec=\"/opt/my apps/stick-it\" --background");
        assert_eq!(line("/a$b%c\"d\\e"), r#"Exec="/a\\$b%%c\\"d\\\\e" --background"#);
    }
}
