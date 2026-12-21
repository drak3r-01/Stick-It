//! System clipboard. On Linux, the application that copied a text must stay alive to give it when it is pasted: the
//! connection is kept open.
use arboard::Clipboard;
use std::cell::RefCell;

thread_local! {
    static CLIPBOARD: RefCell<Option<Clipboard>> = const { RefCell::new(None) };
}

fn with_clipboard<R>(action: impl FnOnce(&mut Clipboard) -> Result<R, arboard::Error>) -> Option<R> {
    CLIPBOARD.with_borrow_mut(|clipboard| {
        if clipboard.is_none() {
            *clipboard = Clipboard::new().ok();
        }
        action(clipboard.as_mut()?).ok()
    })
}

/// Returns false when another application holds the clipboard.
pub fn copy(text: String) -> bool {
    with_clipboard(|clipboard| clipboard.set_text(text)).is_some()
}

pub fn paste() -> Option<String> {
    with_clipboard(|clipboard| clipboard.get_text())
}

/// Hands the copied text over to the desktop before the application stops.
pub fn close() {
    CLIPBOARD.with_borrow_mut(|clipboard| *clipboard = None);
}
