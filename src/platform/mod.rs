//! Everything that depends on the operating system, behind the same functions on all of them.
#[cfg(target_os = "linux")]
mod linux_desktop;
#[cfg(not(windows))]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux_desktop::*;
#[cfg(not(windows))]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

/// Given to the program when it starts with the session: the list of the notes does not open by itself.
pub const BACKGROUND_OPTION: &str = "--background";

/// Kind of window being created: notes and menus have no taskbar button.
#[derive(Clone, Copy, PartialEq)]
pub enum WindowKind {
    Standard,
    Note,
    /// A note that appears while the user is busy elsewhere.
    QuietNote,
    Menu,
    /// Never takes the focus.
    Message,
}
