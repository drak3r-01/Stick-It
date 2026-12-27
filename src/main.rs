//! Stick-It: sticky notes on the desktop, with live markdown.
//!
//! - `app`: the application, its notes and its windows.
//! - `note`: one note, from the keyboard to the screen.
//! - `editor`: the text being edited and the markdown syntax.
//! - `text`: text engine, which lays out and draws the lines.
//! - `storage`: files, synchronization between computers, settings.
//! - `platform`: what depends on Windows or Linux.
//!
//! The interface itself is described in the `ui` folder.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod colors;
mod diagnostics;
mod editor;
mod links;
mod note;
mod platform;
#[cfg(test)]
mod random_tests;
mod storage;
mod text;

slint::include_modules!();

fn main() {
    if let Err(error) = app::run() {
        eprintln!("Stick-It: {error}");
        std::process::exit(1);
    }
}
