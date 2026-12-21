//! Everything that depends on the operating system, behind the same functions on all of them.
#[cfg(not(windows))]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

/// Kind of window being created: notes and menus have no taskbar button.
#[derive(Clone, Copy, PartialEq)]
pub enum WindowKind {
    Standard,
    Note,
    /// A note that appears while the user is busy elsewhere.
    QuietNote,
    Menu,
}
