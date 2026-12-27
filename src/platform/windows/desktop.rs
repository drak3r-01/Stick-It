//! Notes resting on the desktop: below every application, but in front of the desktop when it is shown (Win+D,
//! three-finger swipe, "Show desktop" button).
//!
//! Windows has no such thing as a window attached to the desktop. Notes are therefore kept at the bottom of the
//! window stack, and become topmost while no application window is visible.
use crate::diagnostics;
use slint::Timer;
use slint::winit_030::winit::window::Window;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows,
    GW_HWNDNEXT, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetTopWindow, GetWindow, GetWindowLongPtrW,
    GetWindowRect, HWND_BOTTOM, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, SET_WINDOW_POS_FLAGS,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, WINDOWPOS,
    WINEVENT_OUTOFCONTEXT, WM_ENDSESSION, WM_QUERYENDSESSION, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, w};

const KEEP_RANK_SUBCLASS_ID: usize = 1;
const SESSION_END_SUBCLASS_ID: usize = 4;
/// Duration of the animation of a window being minimized (about 250 ms on Windows 10 and 11).
const MINIMIZE_ANIMATION: Duration = Duration::from_millis(300);
const ONLY_CHANGE_RANK: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0);

#[derive(Clone, Copy)]
struct NoteHandle {
    /// Raw `HWND`.
    window: isize,
    /// Rests on the desktop; false when the note is pinned above the other windows.
    on_desktop: bool,
}

impl NoteHandle {
    fn hwnd(&self) -> HWND {
        HWND(self.window as *mut _)
    }
}

thread_local! {
    static NOTES: RefCell<Vec<NoteHandle>> = const { RefCell::new(Vec::new()) };
    /// The context menu, which must stay above the notes when they are topmost.
    static MENU: Cell<isize> = const { Cell::new(0) };
    /// The desktop is shown: notes are in front of it.
    static DESKTOP_SHOWN: Cell<bool> = const { Cell::new(false) };
    /// Notes are being reordered: `keep_rank` must accept the rank they are given.
    static REORDERING: Cell<bool> = const { Cell::new(false) };
    /// Start of the last minimization of an application window.
    static MINIMIZED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn desktop_shown() -> bool {
    DESKTOP_SHOWN.with(Cell::get)
}

/// Rank given to the notes resting on the desktop.
fn resting_place() -> HWND {
    if desktop_shown() { HWND_TOPMOST } else { HWND_BOTTOM }
}

fn set_rank(window: HWND, insert_after: HWND) {
    unsafe {
        let _ = SetWindowPos(window, Some(insert_after), 0, 0, 0, 0, ONLY_CHANGE_RANK);
    }
}

/// Runs `reorder` without `keep_rank` interfering.
fn while_reordering(reorder: impl FnOnce()) {
    REORDERING.with(|flag| flag.set(true));
    reorder();
    REORDERING.with(|flag| flag.set(false));
}

/// Invisible owner of all the notes: an owned window never has a taskbar button nor an Alt+Tab entry. It sits at the
/// bottom so that the notes, always above their owner, stay below the applications.
pub fn notes_owner() -> isize {
    thread_local! { static OWNER: Cell<isize> = const { Cell::new(0) }; }
    OWNER.with(|owner| {
        if owner.get() == 0 {
            let created = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("Stick-It"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if let Ok(window) = created {
                set_rank(window, HWND_BOTTOM);
                owner.set(window.0 as isize);
            }
        }
        owner.get()
    })
}

/// Calls `on_end` when Windows shuts down, restarts or signs out: the process is stopped right after.
pub fn watch_session_end(on_end: impl Fn() + Send + 'static) {
    thread_local! { static ON_END: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) }; }
    unsafe extern "system" fn on_message(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if message == WM_QUERYENDSESSION || (message == WM_ENDSESSION && wparam.0 != 0) {
            ON_END.with_borrow(|on_end| on_end.as_ref().map(|on_end| on_end()));
        }
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }
    ON_END.set(Some(Box::new(on_end)));
    unsafe {
        let _ = SetWindowSubclass(HWND(notes_owner() as *mut _), Some(on_message), SESSION_END_SUBCLASS_ID, 0);
    }
}

pub fn add_note(window: HWND) {
    NOTES.with(|notes| notes.borrow_mut().push(NoteHandle { window: window.0 as isize, on_desktop: true }));
    watch_desktop();
}

/// The menu goes in front of the notes, wherever they are.
pub fn set_menu(window: HWND) {
    MENU.with(|menu| menu.set(window.0 as isize));
    set_rank(window, HWND_TOPMOST);
}

/// Pinned: the note leaves the desktop, and stays above the other windows (`always-on-top` in the Slint window).
pub fn set_note_pinned(window: &Window, pinned: bool) {
    let Some(window) = super::handle_of(window) else { return };
    NOTES.with(|notes| {
        for note in notes.borrow_mut().iter_mut().filter(|note| note.window == window.0 as isize) {
            note.on_desktop = !pinned;
        }
    });
    unsafe {
        if pinned {
            let _ = RemoveWindowSubclass(window, Some(keep_rank), KEEP_RANK_SUBCLASS_ID);
        } else {
            let _ = SetWindowSubclass(window, Some(keep_rank), KEEP_RANK_SUBCLASS_ID, 0);
            set_rank(window, resting_place());
        }
    }
}

/// Windows raises a window that is clicked or activated: this keeps the note where it rests.
unsafe extern "system" fn keep_rank(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_WINDOWPOSCHANGING && !REORDERING.with(Cell::get) {
            let position = &mut *(lparam.0 as *mut WINDOWPOS);
            // The active note being dragged keeps its rank among the notes.
            let only_moves = position.flags.contains(SWP_NOZORDER) && GetActiveWindow() == window;
            if !only_moves {
                position.flags &= !SWP_NOZORDER;
                position.hwndInsertAfter = resting_place();
            }
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

/// The note that takes the focus goes in front of the other notes, all staying below the applications.
/// Windows ranks an activated window after the focus event: wait for it to be done.
pub fn raise_among_notes(window: &Window) {
    let Some(window) = super::handle_of(window) else { return };
    let window = window.0 as isize;
    Timer::single_shot(Duration::from_millis(30), move || {
        let notes = NOTES.with(|notes| notes.borrow().clone());
        if !notes.iter().any(|note| note.window == window && note.on_desktop) {
            return;
        }
        // Slide the others just below the active one, starting from the lowest: their relative order is unchanged.
        let mut others: Vec<HWND> =
            notes.iter().filter(|note| note.on_desktop && note.window != window).map(NoteHandle::hwnd).collect();
        others.sort_by_cached_key(|other| Reverse(rank_of(*other)));
        while_reordering(|| others.into_iter().for_each(|other| set_rank(other, HWND(window as *mut _))));
    });
}

/// Number of windows above this one.
fn rank_of(window: HWND) -> usize {
    let mut rank = 0;
    let mut current = window;
    while let Ok(above) = unsafe { GetWindow(current, GW_HWNDPREV) } {
        rank += 1;
        current = above;
    }
    rank
}

// --- Is the desktop shown? ---

/// Follows the foreground and minimized windows. `STICKIT_DESKTOP_WATCH=0` disables it (for comparison in the bench).
fn watch_desktop() {
    thread_local! { static WATCHING: Cell<bool> = const { Cell::new(false) }; }
    let disabled = std::env::var_os("STICKIT_DESKTOP_WATCH").is_some_and(|value| value == "0");
    if WATCHING.with(|watching| watching.replace(true)) || disabled {
        return;
    }
    // Restoring a window sends its event at the beginning of the animation, before the foreground event.
    for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND] {
        unsafe { SetWinEventHook(event, event, None, Some(on_window_appears), 0, 0, WINEVENT_OUTOFCONTEXT) };
    }
    let event = EVENT_SYSTEM_MINIMIZESTART;
    unsafe { SetWinEventHook(event, event, None, Some(on_window_minimizes), 0, 0, WINEVENT_OUTOFCONTEXT) };
    update_desktop_shown();
}

fn check_again_after(delays_ms: &[u64]) {
    for delay in delays_ms {
        Timer::single_shot(Duration::from_millis(*delay), update_desktop_shown);
    }
}

unsafe extern "system" fn on_window_appears(
    _: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // An application window that opens or is being restored still looks minimized, invisible or cloaked at this
    // point: count it right away, otherwise the notes would stay in front of it until the next check.
    if is_application(window) {
        set_desktop_shown(false);
    } else {
        update_desktop_shown();
    }
    // Windows are animated: check again when they are done.
    check_again_after(&[350, 1100]);
}

unsafe extern "system" fn on_window_minimizes(
    _: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if !is_application(window) {
        return;
    }
    MINIMIZED_AT.with(|start| start.set(Some(Instant::now())));
    // With Win+D, the desktop covers the notes shortly after the beginning of the animation.
    check_again_after(&[10, 20, 30, 45, 60, 100, 150, MINIMIZE_ANIMATION.as_millis() as u64 + 20]);
}

fn update_desktop_shown() {
    // Some windows stay visible after Win+D (video calls, tools without a minimize button). The desktop is shown all
    // the same when it is in the foreground and covers the notes. Once the notes are in front, they no longer are
    // covered: the desktop staying in the foreground is then enough, otherwise they would go back and forth.
    let shown = !any_application_visible() || (desktop_is_foreground() && (desktop_shown() || desktop_covers_notes()));

    // A window counts as minimized from the beginning of its animation. Coming to the front now, the notes would
    // cover the shrinking window: they wait for the end, unless the desktop already hides them (Win+D).
    let animating = MINIMIZED_AT.with(Cell::get).is_some_and(|start| start.elapsed() < MINIMIZE_ANIMATION);
    if shown && !desktop_shown() && animating && !desktop_covers_notes() {
        return;
    }
    set_desktop_shown(shown);
}

fn set_desktop_shown(shown: bool) {
    let was_shown = DESKTOP_SHOWN.with(|flag| flag.replace(shown));
    if was_shown != shown {
        diagnostics::trace(format_args!("desktop shown: {shown}"));
    }
    let notes = NOTES.with(|notes| {
        notes.borrow_mut().retain(|note| unsafe { IsWindow(Some(note.hwnd())).as_bool() });
        notes.borrow().clone()
    });
    if shown {
        for note in &notes {
            unsafe {
                if IsIconic(note.hwnd()).as_bool() {
                    let _ = ShowWindow(note.hwnd(), SW_SHOWNOACTIVATE);
                }
            }
        }
    }
    // Only when the state changes: making a topmost note topmost again would raise it above the active one.
    let needs_move = |window: &HWND| {
        let style = unsafe { GetWindowLongPtrW(*window, GWL_EXSTYLE) };
        let is_topmost = style & WS_EX_TOPMOST.0 as isize != 0;
        if shown { !is_topmost } else { was_shown }
    };
    let mut from_top: Vec<HWND> =
        notes.iter().filter(|note| note.on_desktop).map(NoteHandle::hwnd).filter(needs_move).collect();
    if !from_top.is_empty() {
        from_top.sort_by_cached_key(|window| rank_of(*window));
        // Each note goes to the very top or the very bottom, so the last one moved ends up first (or last).
        if shown {
            from_top.iter().rev().for_each(|window| set_rank(*window, HWND_TOPMOST));
        } else {
            from_top.iter().for_each(|window| set_rank(*window, HWND_BOTTOM));
        }
        // Windows does not always respect that order for owned windows that become topmost (seen on the bench):
        // slide each one just below the previous one.
        while_reordering(|| from_top.windows(2).for_each(|pair| set_rank(pair[1], pair[0])));
    }
    let menu = HWND(MENU.with(Cell::get) as *mut _);
    if unsafe { IsWindow(Some(menu)).as_bool() && IsWindowVisible(menu).as_bool() } {
        set_rank(menu, HWND_TOPMOST);
    }
}

fn any_application_visible() -> bool {
    unsafe extern "system" fn stop_at_application(window: HWND, found: LPARAM) -> BOOL {
        if is_visible_application(window) {
            if diagnostics::enabled() {
                eprintln!("application visible: {}", super::class_name(window));
            }
            unsafe { *(found.0 as *mut bool) = true };
            return false.into();
        }
        true.into()
    }
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(stop_at_application), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

fn is_visible_application(window: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() || !is_application(window) {
            return false;
        }
        // Suspended applications and windows of other virtual desktops are "cloaked".
        let mut cloaked = 0u32;
        let value = &mut cloaked as *mut u32 as *mut _;
        if DwmGetWindowAttribute(window, DWMWA_CLOAKED, value, 4).is_ok() && cloaked != 0 {
            return false;
        }
        let mut area = RECT::default();
        GetWindowRect(window, &mut area).is_ok() && area.right - area.left >= 60 && area.bottom - area.top >= 40
    }
}

/// A window with a taskbar button, visible or not: neither owned (our notes), nor a tool window, nor a part of the
/// Windows shell (desktop, taskbar, Start menu, Alt+Tab).
fn is_application(window: HWND) -> bool {
    unsafe {
        if window.0.is_null() || GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.0.is_null()) {
            return false;
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        if style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return false;
        }
    }
    !is_desktop(window)
        && !matches!(
            super::class_name(window).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow"
        )
}

fn is_desktop(window: HWND) -> bool {
    matches!(super::class_name(window).as_str(), "Progman" | "WorkerW")
}

fn desktop_is_foreground() -> bool {
    is_desktop(unsafe { GetForegroundWindow() })
}

/// Win+D puts the desktop in front of the notes that rest at the bottom.
fn desktop_covers_notes() -> bool {
    let notes: Vec<isize> =
        NOTES.with(|notes| notes.borrow().iter().filter(|note| note.on_desktop).map(|note| note.window).collect());
    let mut next = unsafe { GetTopWindow(None) };
    while let Ok(window) = next {
        if notes.contains(&(window.0 as isize)) {
            return false;
        }
        if unsafe { IsWindowVisible(window) }.as_bool() && is_desktop(window) {
            return true;
        }
        next = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    false
}
