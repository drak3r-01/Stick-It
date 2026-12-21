//! Intégration Windows : style des fenêtres de notes, notes « posées sur le bureau »,
//! instance unique, sélecteur de dossier et ouverture de liens.
use slint::winit_030::winit;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DWMWA_CLOAKED, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_TRANSITIONS_FORCEDISABLED, DwmGetWindowAttribute, DwmSetWindowAttribute};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentThreadId, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::Win32::UI::Shell::{
    DefSubclassProc, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, RemoveWindowSubclass, SIGDN_FILESYSPATH,
    SetWindowSubclass, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, HCBT_CREATEWND, KillTimer, SetTimer, SetWindowsHookExW, WH_CBT, WM_PAINT,
    WM_NCDESTROY, WM_SHOWWINDOW, WM_TIMER, EnumWindows, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetTopWindow, GetWindow, GW_HWNDNEXT, GetWindowLongPtrW, GetWindowRect, HWND_BOTTOM, HWND_TOPMOST,
    IsIconic, IsWindow, IsWindowVisible, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    STYLESTRUCT, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOWPOS, WINEVENT_OUTOFCONTEXT, WM_STYLECHANGING, WM_WINDOWPOSCHANGING,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, REG_SZ};
use windows::core::{HSTRING, PCWSTR, w};

fn hwnd(win: &winit::window::Window) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match win.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

thread_local! {
    /// Fenêtres de notes : (poignée, posée sur le bureau ?).
    static NOTES: RefCell<Vec<(isize, bool)>> = const { RefCell::new(Vec::new()) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// Fenêtre du menu du clic droit : doit rester au-dessus des notes quand elles passent devant le bureau.
    /// Réordonnancement des notes en cours : `keep_bottom` laisse alors le rang demandé tel quel.
    static RAISING: Cell<bool> = const { Cell::new(false) };
    static MENU: Cell<isize> = const { Cell::new(0) };
    /// Début de la dernière réduction d'une fenêtre d'application (voir `refresh_desktop`).
    static MINIMIZED_AT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}
/// Propriétaire invisible de toutes les notes : une fenêtre possédée n'a jamais de bouton dans la barre des tâches
/// ni d'entrée dans Alt+Tab, quoi que fasse le shell. Posé au fond pour que les notes (au-dessus de lui) restent sous les applications.
pub fn owner() -> isize {
    thread_local! { static OWNER: Cell<isize> = const { Cell::new(0) }; }
    OWNER.with(|o| {
        if o.get() == 0 {
            if let Ok(h) = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!("Stick-It"), WS_POPUP, 0, 0, 0, 0, None, None, None, None) } {
                let _ = unsafe { SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
                o.set(h.0 as isize);
            }
        }
        o.get()
    })
}

/// Classe winit des notes et du menu (voir `main`) : sans animation d'apparition.
pub const POPUP_CLASS: &str = "StickIt.Popup";

/// Aucune fenêtre de Stick-It ne s'affiche avant d'être dessinée : sans cela, Windows montre un instant un cadre vide
/// (ou l'image d'avant) entre l'affichage et le premier dessin. Le crochet voit naître chaque fenêtre winit du fil
/// d'interface ; elle est alors masquée par le compositeur (« cloak ») à chaque affichage, jusqu'à son premier dessin.
pub fn hide_until_painted() {
    unsafe extern "system" fn cbt(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if code == HCBT_CREATEWND as i32 {
                let h = HWND(wp.0 as *mut _);
                let mut name = [0u16; 32];
                let n = GetClassNameW(h, &mut name).max(0) as usize;
                let class = String::from_utf16_lossy(&name[..n]);
                let popup = class == POPUP_CLASS;
                if popup || class == "Window Class" {
                    let ok = SetWindowSubclass(h, Some(cloak_until_paint), 3, popup as usize).as_bool();
                    crate::note::trace(format_args!("création {class} {:?} (sous-classe : {ok})", h.0));
                }
            }
            CallNextHookEx(None, code, wp, lp)
        }
    }
    unsafe { let _ = SetWindowsHookExW(WH_CBT, Some(cbt), None, GetCurrentThreadId()); }
}

/// Minuterie de secours : la fenêtre réapparaît même si le dessin n'arrive pas.
const UNCLOAK_TIMER: usize = 0x5354;
/// Le compositeur peut encore montrer un cadre vide juste après le premier dessin (vu sur le banc : ~50 ms au premier
/// affichage d'une fenêtre, ~17 ms à un réaffichage) : on attend un peu avant de démasquer.
const SETTLE_TIMER: usize = 0x5355;
const SETTLE_FIRST_MS: u32 = 90;
const SETTLE_MS: u32 = 35;

thread_local! {
    /// Fenêtres déjà affichées une fois.
    static SHOWN: RefCell<std::collections::HashSet<isize>> = RefCell::new(std::collections::HashSet::new());
}

unsafe fn cloak(h: HWND, on: bool) {
    let v = on as i32;
    unsafe { let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &v as *const i32 as *const _, 4); }
}

unsafe extern "system" fn cloak_until_paint(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, popup: usize) -> LRESULT {
    unsafe {
        match msg {
            // Affichage par ShowWindow (lp = 0 ; pas le retour d'une fenêtre propriétaire restaurée).
            WM_SHOWWINDOW if wp.0 != 0 && lp.0 == 0 => {
                if popup != 0 {
                    let off = 1i32;
                    let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const i32 as *const _, 4);
                }
                cloak(h, true);
                let _ = KillTimer(Some(h), SETTLE_TIMER);
                SetTimer(Some(h), UNCLOAK_TIMER, 250, None);
                crate::note::trace(format_args!("masquée {:?}", h.0));
            }
            // Slint dessine pendant WM_PAINT : l'image est prête quand il se termine.
            WM_PAINT => {
                let r = DefSubclassProc(h, msg, wp, lp);
                // (winit dessine pendant WM_PAINT, sauf s'il le reçoit au milieu d'un autre traitement : cas rare où la
                // fenêtre réapparaît comme avant, sans attendre.)
                if KillTimer(Some(h), UNCLOAK_TIMER).is_ok() {
                    let first = SHOWN.with(|s| s.borrow_mut().insert(h.0 as isize));
                    SetTimer(Some(h), SETTLE_TIMER, if first { SETTLE_FIRST_MS } else { SETTLE_MS }, None);
                }
                return r;
            }
            WM_TIMER if wp.0 == UNCLOAK_TIMER || wp.0 == SETTLE_TIMER => {
                let _ = KillTimer(Some(h), wp.0);
                SHOWN.with(|s| s.borrow_mut().insert(h.0 as isize));
                cloak(h, false);
                crate::note::trace(format_args!("démasquée par la minuterie {} {:?}", wp.0 == SETTLE_TIMER, h.0));
                return LRESULT(0);
            }
            WM_NCDESTROY => { SHOWN.with(|s| s.borrow_mut().remove(&(h.0 as isize))); }
            _ => {}
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

/// Le bureau est affiché (Win+D, geste à trois doigts, bouton « Afficher le bureau ») : les notes passent devant.
static SHOWING: AtomicBool = AtomicBool::new(false);

/// Fenêtre de note : coins arrondis et ombre de Windows 11, absente de la barre des tâches et d'Alt+Tab,
/// et qui reste visible quand on affiche le bureau ou qu'on le survole (Aero Peek).
pub fn style_note(win: &winit::window::Window, border: [u8; 3], pinned: bool) {
    use winit::platform::windows::{Color, CornerPreference, WindowExtWindows};
    win.set_undecorated_shadow(true);
    win.set_corner_preference(CornerPreference::Round);
    win.set_border_color(Some(Color::from_rgb(border[0], border[1], border[2])));
    let Some(h) = hwnd(win) else { return };
    unsafe {
        // Ne pas s'estomper en « verre » quand on survole « Afficher le bureau ».
        let excluded = 1i32;
        let _ = DwmSetWindowAttribute(h, DWMWA_EXCLUDED_FROM_PEEK, &excluded as *const i32 as *const _, 4);
        NOTES.with(|n| n.borrow_mut().push((h.0 as isize, !pinned)));
        watch_desktop();
        tool_window(h);
    }
    set_desktop(win, !pinned);
}

/// Fenêtre d'outil : ni bouton dans la barre des tâches, ni entrée dans Alt+Tab.
unsafe fn tool_window(h: HWND) {
    unsafe {
        let _ = SetWindowSubclass(h, Some(tool_style), 2, 0);
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize));
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

/// Menu du clic droit : coins arrondis et ombre de Windows 11, absent de la barre des tâches.
pub fn style_popup(win: &winit::window::Window) {
    use winit::platform::windows::{CornerPreference, WindowExtWindows};
    win.set_undecorated_shadow(true);
    win.set_corner_preference(CornerPreference::Round);
    if let Some(h) = hwnd(win) {
        MENU.with(|m| m.set(h.0 as isize));
        // Le menu passe devant les notes, qu'elles soient posées au fond ou TOPMOST (bureau affiché).
        unsafe { tool_window(h); let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
}

pub fn set_border(win: &winit::window::Window, border: [u8; 3]) {
    use winit::platform::windows::{Color, WindowExtWindows};
    win.set_border_color(Some(Color::from_rgb(border[0], border[1], border[2])));
}

/// Note « posée sur le bureau » : elle reste sous les autres fenêtres, même quand on clique dessus.
pub fn set_desktop(win: &winit::window::Window, on: bool) {
    let Some(h) = hwnd(win) else { return };
    NOTES.with(|n| for e in n.borrow_mut().iter_mut().filter(|e| e.0 == h.0 as isize) { e.1 = on; });
    unsafe {
        if on {
            let _ = SetWindowSubclass(h, Some(keep_bottom), 1, 0);
            let above = if SHOWING.load(Ordering::Relaxed) { HWND_TOPMOST } else { HWND_BOTTOM };
            let _ = SetWindowPos(h, Some(above), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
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
        if msg == WM_WINDOWPOSCHANGING && !RAISING.with(|r| r.get()) {
            let p = &mut *(lp.0 as *mut WINDOWPOS);
            // Un simple déplacement de la note active (glisser) ne change pas son rang parmi les notes.
            if p.flags.contains(SWP_NOZORDER) && GetActiveWindow() == h { return DefSubclassProc(h, msg, wp, lp); }
            p.flags &= !SWP_NOZORDER;
            p.hwndInsertAfter = if SHOWING.load(Ordering::Relaxed) { HWND_TOPMOST } else { HWND_BOTTOM };
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

/// La note `win` vient de prendre le focus : elle passe devant les autres notes (toutes restent sous les fenêtres
/// d'application). Windows range la fenêtre activée après le message de focus : on attend la fin de l'activation,
/// puis on renvoie les autres notes tout au fond, la note active reste juste au-dessus d'elles.
pub fn raise_among_notes(win: &winit::window::Window) {
    let Some(h) = hwnd(win) else { return };
    let raw = h.0 as isize;
    slint::Timer::single_shot(std::time::Duration::from_millis(30), move || raise_note(raw));
}

fn raise_note(active: isize) {
    let top = HWND(active as *mut _);
    let mut others: Vec<(usize, isize)> = NOTES.with(|n| {
        let n = n.borrow();
        if !n.iter().any(|&(raw, desktop)| raw == active && desktop) { return Vec::new(); }
        // Rang dans l'ordre Z (nombre de fenêtres au-dessus) : on conserve l'ordre relatif des autres notes.
        n.iter().filter(|&&(raw, desktop)| desktop && raw != active).map(|&(raw, _)| (z_rank(raw), raw)).collect()
    });
    // Du plus bas au plus haut : chacune est glissée juste sous la note active, la plus haute y reste en dernier.
    others.sort_by_key(|&(rank, _)| std::cmp::Reverse(rank));
    RAISING.with(|r| r.set(true));
    for (_, raw) in others {
        unsafe { let _ = SetWindowPos(HWND(raw as *mut _), Some(top), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
    RAISING.with(|r| r.set(false));
}

/// Nombre de fenêtres au-dessus de `raw` dans l'ordre Z.
fn z_rank(raw: isize) -> usize {
    let (mut rank, mut w) = (0, HWND(raw as *mut _));
    while let Ok(prev) = unsafe { GetWindow(w, GW_HWNDPREV) } { rank += 1; w = prev; }
    rank
}

/// Surveille le premier plan : quand toutes les fenêtres sont réduites (Win+D, geste à trois doigts), les notes
/// passent devant le bureau au lieu de rester cachées derrière ; dès qu'une fenêtre revient, elles redescendent.
fn watch_desktop() {
    // STICKIT_DESKTOP_WATCH=0 désactive la surveillance (comparaison dans le banc d'essai).
    if WATCHING.replace(true) || std::env::var_os("STICKIT_DESKTOP_WATCH").is_some_and(|v| v == "0") { return; }
    unsafe {
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        // Fenêtre restaurée (sortie de l'état réduit) : prévenu dès le début de l'animation.
        SetWinEventHook(EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, None, Some(on_minimize), 0, 0, WINEVENT_OUTOFCONTEXT);
    }
    refresh_desktop();
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    // Une fenêtre d'application qui s'ouvre ou sort de l'état réduit est encore réduite, invisible ou masquée par
    // son animation à cet instant : le test général ne la verrait qu'au contrôle suivant (350 ms), et les notes
    // resteraient devant elle jusque-là. Elle compte donc tout de suite.
    if unsafe { app_like(h) } { set_desktop_shown(false) } else { refresh_desktop() }
    // Les fenêtres se réduisent avec une animation : on revérifie une fois qu'elle est terminée.
    for ms in [350, 1100] { slint::Timer::single_shot(std::time::Duration::from_millis(ms), refresh_desktop); }
}

unsafe extern "system" fn on_minimize(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    if !unsafe { app_like(h) } { return; }
    MINIMIZED_AT.with(|m| m.set(Some(std::time::Instant::now())));
    // Contrôles rapprochés : le bureau peut passer devant les notes peu après le début (Win+D).
    for ms in [10, 20, 30, 45, 60, 100, 150, MINIMIZE_ANIMATION.as_millis() as u64 + 20] { slint::Timer::single_shot(std::time::Duration::from_millis(ms), refresh_desktop); }
}

/// Durée de l'animation de réduction d'une fenêtre (environ 250 ms sous Windows 10/11).
const MINIMIZE_ANIMATION: std::time::Duration = std::time::Duration::from_millis(300);

fn refresh_desktop() {
    // Une fenêtre qui reste affichée au Win+D (fenêtre « toujours au-dessus », outil du fabricant…) ferait croire
    // qu'une application est ouverte : le bureau mis au premier plan et passé devant les notes suffit alors.
    let showing = !any_app_window() || (foreground_is_desktop() && desktop_above_notes());
    // Une fenêtre qui se réduit compte comme réduite dès le début de son animation : passées devant à cet instant,
    // les notes recouvriraient la fenêtre qui rétrécit. Restées au fond, elles se découvrent derrière elle comme
    // derrière toute fenêtre ; elles passent devant à la fin de l'animation (contrôle programmé par `on_minimize`).
    // Pas d'attente quand le bureau est déjà passé devant elles (Win+D) : elles seraient cachées pendant ce temps.
    if showing && !SHOWING.load(Ordering::Relaxed) && MINIMIZED_AT.with(|m| m.get()).is_some_and(|t| t.elapsed() < MINIMIZE_ANIMATION) {
        let covered = desktop_above_notes();
        if crate::note::profiling() { eprintln!("réduction en cours, bureau devant les notes : {covered}"); }
        if !covered { return; }
    }
    set_desktop_shown(showing);
}

fn set_desktop_shown(showing: bool) {
    let before = SHOWING.swap(showing, Ordering::Relaxed);
    if crate::note::profiling() && before != showing { eprintln!("bureau affiché : {showing}"); }
    NOTES.with(|n| {
        n.borrow_mut().retain(|e| unsafe { IsWindow(Some(HWND(e.0 as *mut _))).as_bool() });
        let n = n.borrow();
        if showing {
            for &(raw, _) in n.iter() {
                let h = HWND(raw as *mut _);
                unsafe { if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_SHOWNOACTIVATE); } }
            }
        }
        // On ne touche au rang que si l'état change : re-poser TOPMOST sur une note déjà TOPMOST la remonte et
        // ferait perdre à la note active sa place devant les autres.
        let mut moved: Vec<(usize, HWND)> = n.iter().filter(|&&(_, desktop)| desktop).map(|&(raw, _)| HWND(raw as *mut _)).filter(|&h| {
            let topmost = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } & WS_EX_TOPMOST.0 as isize != 0;
            if showing { !topmost } else { before }
        }).map(|h| (z_rank(h.0 as isize), h)).collect();
        // Chaque note passe tout en haut (TOPMOST) ou tout au fond (BOTTOM) : on les prend de la plus basse à la plus
        // haute pour TOPMOST, de la plus haute à la plus basse pour BOTTOM, et leur ordre entre elles ne change pas.
        moved.sort_by_key(|&(rank, _)| rank);
        if moved.is_empty() { return; }
        let order: Vec<HWND> = moved.iter().map(|&(_, h)| h).collect();
        if showing { moved.reverse(); }
        let after = if showing { HWND_TOPMOST } else { HWND_BOTTOM };
        for (_, h) in moved {
            unsafe { let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
        // Windows ne range pas toujours dans l'ordre demandé des fenêtres possédées qui deviennent TOPMOST (mesuré sur
        // le banc) : on rétablit l'ordre d'avant en glissant chaque note juste sous la précédente, comme `raise_note`.
        RAISING.with(|r| r.set(true));
        for w in order.windows(2) {
            unsafe { let _ = SetWindowPos(w[1], Some(w[0]), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
        RAISING.with(|r| r.set(false));
    });
    let menu = HWND(MENU.with(|m| m.get()) as *mut _);
    unsafe { if IsWindow(Some(menu)).as_bool() && IsWindowVisible(menu).as_bool() { let _ = SetWindowPos(menu, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
}

/// Reste-t-il une fenêtre d'application visible (de celles qui ont un bouton dans la barre des tâches) ?
fn any_app_window() -> bool {
    unsafe extern "system" fn each(h: HWND, found: LPARAM) -> windows::core::BOOL {
        unsafe {
            if is_app_window(h) {
                if crate::note::profiling() { eprintln!("fenêtre d'application visible : {}", class_name(h)); }
                *(found.0 as *mut bool) = true;
                return false.into();
            }
        }
        true.into()
    }
    let mut found = false;
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut bool as isize)); }
    found
}

unsafe fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || !app_like(h) { return false; }
        // Fenêtres « cachées » du système (applications suspendues, bureaux virtuels).
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 { return false; }
        let mut r = RECT::default();
        !(GetWindowRect(h, &mut r).is_err() || r.right - r.left < 60 || r.bottom - r.top < 40)
    }
}

/// Fenêtre d'application (bouton dans la barre des tâches), quel que soit son état d'affichage : ni fenêtre possédée
/// (nos notes), ni fenêtre d'outil, ni bureau, barre des tâches, menu Démarrer ou Alt+Tab.
unsafe fn app_like(h: HWND) -> bool {
    unsafe {
        if h.0.is_null() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null()) { return false; }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 { return false; }
        !matches!(class_name(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow")
    }
}

fn class_name(h: HWND) -> String {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..n])
}

fn foreground_is_desktop() -> bool {
    matches!(class_name(unsafe { GetForegroundWindow() }).as_str(), "Progman" | "WorkerW")
}

/// Le bureau est-il passé devant les notes (Win+D le met au premier plan) ? Les notes restées au fond n'y sont plus visibles.
fn desktop_above_notes() -> bool {
    let notes: Vec<isize> = NOTES.with(|n| n.borrow().iter().filter(|e| e.1).map(|e| e.0).collect());
    let mut w = unsafe { GetTopWindow(None) };
    while let Ok(h) = w {
        if notes.contains(&(h.0 as isize)) { return false; }
        if unsafe { IsWindowVisible(h) }.as_bool() && matches!(class_name(h).as_str(), "Progman" | "WorkerW") { return true; }
        w = unsafe { GetWindow(h, GW_HWNDNEXT) };
    }
    false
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

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

/// Stick-It se lance-t-il à l'ouverture de session Windows ? (clé `Run` de l'utilisateur, sans droits d'administrateur)
pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Stick-It"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

/// Active ou désactive le démarrage avec Windows.
pub fn set_autostart(on: bool) {
    unsafe {
        if !on { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Stick-It")); return; }
        let Ok(exe) = std::env::current_exe() else { return };
        // Guillemets : le chemin peut contenir des espaces.
        let cmd: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Stick-It"), REG_SZ.0, Some(cmd.as_ptr().cast()), (cmd.len() * 2) as u32);
    }
}
