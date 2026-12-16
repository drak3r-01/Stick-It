#![cfg_attr(windows, windows_subsystem = "windows")]
mod md;
mod store;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() { win::run() }

#[cfg(not(windows))]
fn main() { eprintln!("Stick-It est une application Windows."); }
