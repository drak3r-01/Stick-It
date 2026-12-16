//! Interface Win32 native : une fenêtre par note (RichEdit), fenêtre de gestion, icône de notification.
//! Aucun GPU, aucune minuterie permanente : le processus dort tant qu'aucun message n'arrive.
use crate::{md, store::{self, Note, PALETTE}};
use std::{ffi::c_void, mem::size_of, path::PathBuf, ptr::null_mut};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::*, Memory::*, Threading::*},
        UI::{
            Controls::{Dialogs::*, RichEdit::*, *},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_MGR: u32 = WM_APP + 2;
const TIMER_SAVE: usize = 1;
const SAVE_MS: u32 = 500;
const EDIT_ID: isize = 1;

// ---------- état global (un seul thread d'interface) ----------

struct NoteWin {
    hwnd: HWND,
    edit: HWND,
    id: String,
    ready: bool,
    restyling: bool,
    focused: bool,
    scroll_x: i32,
    hover: i32,
    tracking: bool,
    cursor_para: Option<usize>,
    text: Vec<u16>,
    overlays: Vec<md::Overlay>,
}

struct App {
    hinst: HINSTANCE,
    main: HWND,
    mgr: HWND,
    mgr_list: HWND,
    mgr_dir: HWND,
    mgr_msg: HWND,
    pop: HWND,
    pop_busy: bool,
    dir: PathBuf,
    notes: Vec<Note>,
    wins: Vec<Box<NoteWin>>,
    dpi: i32,
    font: HFONT,
    font_b: HFONT,
    font_i: HFONT,
    font_u: HFONT,
    font_s: HFONT,
    font_m: HFONT,
}

static mut APP: *mut App = null_mut();

#[allow(static_mut_refs)]
fn app() -> &'static mut App { unsafe { &mut *APP } }

fn s(x: i32) -> i32 { x * app().dpi / 96 }
fn wide(t: &str) -> Vec<u16> { t.encode_utf16().chain([0]).collect() }
fn rgb(c: [u8; 3]) -> COLORREF { COLORREF(c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16) }
fn send(h: HWND, m: u32, w: usize, l: isize) -> isize { unsafe { SendMessageW(h, m, Some(WPARAM(w)), Some(LPARAM(l))).0 } }
fn lo(v: usize) -> u32 { (v & 0xFFFF) as u32 }
fn hi(v: usize) -> u32 { ((v >> 16) & 0xFFFF) as u32 }
fn is_dark(c: [u8; 3]) -> bool { 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * (c[2] as f32) < 120.0 }
fn ink(c: [u8; 3]) -> [u8; 3] { if is_dark(c) { [236; 3] } else { [38; 3] } }
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] { std::array::from_fn(|i| (b[i] as f32 + (a[i] as f32 - b[i] as f32) * t) as u8) }

fn note_idx(id: &str) -> Option<usize> { app().notes.iter().position(|n| n.id == id) }
fn win_of(id: &str) -> Option<&'static mut NoteWin> { app().wins.iter_mut().find(|w| w.id == id).map(|w| &mut **w) }
fn nw(hwnd: HWND) -> Option<&'static mut NoteWin> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut NoteWin;
    unsafe { p.as_mut() }
}

fn mark_dirty() { unsafe { SetTimer(Some(app().main), TIMER_SAVE, SAVE_MS, None); } }

fn save_all(force: bool) {
    let a = app();
    for n in &mut a.notes {
        if force || n.dirty.is_some() {
            if let Err(e) = n.save(&a.dir) { set_msg(&format!("Sauvegarde impossible : {e}")); }
        }
    }
}

fn set_msg(t: &str) { unsafe { let _ = SetWindowTextW(app().mgr_msg, PCWSTR(wide(t).as_ptr())); } }

/// Rend la mémoire inutilisée à Windows (la fenêtre de travail d'un processus au repos devient minuscule).
fn trim_memory() { unsafe { let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX); } }

fn make_font(face: &str, pt: i32, weight: i32, italic: bool, underline: bool, strike: bool) -> HFONT {
    let mut f = wide(face);
    f.resize(32, 0);
    let mut lf = LOGFONTW { lfHeight: -(pt * app().dpi / 72), lfWeight: weight, lfItalic: italic as u8, lfUnderline: underline as u8,
        lfStrikeOut: strike as u8, lfCharSet: DEFAULT_CHARSET, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
    lf.lfFaceName.copy_from_slice(&f);
    unsafe { CreateFontIndirectW(&lf) }
}

// ---------- démarrage ----------

pub fn run() {
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\StickIt-single"));
        if mutex.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(w!("StickMain"), None) { let _ = PostMessageW(Some(h), WM_SHOW_MGR, WPARAM(0), LPARAM(0)); }
            return;
        }
        let _ = LoadLibraryW(w!("Msftedit.dll"));
        crate::gfx::start();
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let dpi = GetDpiForSystem() as i32;
        let dir = store::notes_dir();
        let mut notes = store::load_dir(&dir);
        if notes.is_empty() {
            let mut n = Note::new(WELCOME, PALETTE[0], None);
            let _ = n.save(&dir);
            notes.push(n);
        }
        let a = Box::new(App { hinst, main: HWND::default(), mgr: HWND::default(), mgr_list: HWND::default(), mgr_dir: HWND::default(),
            mgr_msg: HWND::default(), pop: HWND::default(), pop_busy: false, dir, notes, wins: vec![], dpi,
            font: HFONT::default(), font_b: HFONT::default(), font_i: HFONT::default(), font_u: HFONT::default(), font_s: HFONT::default(), font_m: HFONT::default() });
        APP = Box::into_raw(a);
        let a = app();
        a.font = make_font("Segoe UI", 9, 400, false, false, false);
        a.font_b = make_font("Segoe UI", 9, 700, false, false, false);
        a.font_i = make_font("Segoe UI", 9, 400, true, false, false);
        a.font_u = make_font("Segoe UI", 9, 400, false, true, false);
        a.font_s = make_font("Segoe UI", 9, 400, false, false, true);
        a.font_m = make_font("Consolas", 9, 400, false, false, false);

        let icon = LoadIconW(Some(hinst), PCWSTR(1 as *const u16)).unwrap_or_default();
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        for (name, proc_, brush) in [
            (w!("StickMain"), main_proc as WndprocFn, HBRUSH::default()),
            (w!("StickNote"), note_proc, HBRUSH::default()),
            (w!("StickPop"), pop_proc, HBRUSH::default()),
            (w!("StickMgr"), mgr_proc, HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void)),
        ] {
            let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc_), hInstance: hinst, hCursor: arrow,
                hIcon: icon, hIconSm: icon, hbrBackground: brush, lpszClassName: name, ..Default::default() };
            RegisterClassExW(&wc);
        }
        a.main = CreateWindowExW(WINDOW_EX_STYLE(0), w!("StickMain"), w!("Stick-It"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst), None).unwrap();
        a.mgr = create_manager();
        add_tray(true);

        let ids: Vec<String> = a.notes.iter().filter(|n| n.open).map(|n| n.id.clone()).collect();
        for id in &ids { open_note_window(id, false); }
        refresh_list();
        if ids.is_empty() { show_manager(); }
        trim_memory();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

type WndprocFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

// ---------- icône de notification ----------

fn tray_data() -> NOTIFYICONDATAW {
    let a = app();
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: a.main, uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_TRAY, ..Default::default() };
    d.hIcon = unsafe {
        LoadImageW(Some(a.hinst), PCWSTR(1 as *const u16), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0)).unwrap_or_default()
    };
    let tip = wide("Stick-It");
    d.szTip[..tip.len()].copy_from_slice(&tip);
    d
}

fn add_tray(add: bool) { unsafe { let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &tray_data()); } }

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static mut TASKBAR_CREATED: u32 = 0;
    unsafe {
        if msg == WM_CREATE { TASKBAR_CREATED = RegisterWindowMessageW(w!("TaskbarCreated")); }
        if msg == TASKBAR_CREATED && msg != 0 { add_tray(true); return LRESULT(0); }
        match msg {
            WM_TRAY => match lp.0 as u32 {
                WM_LBUTTONUP => show_manager(),
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            },
            WM_SHOW_MGR => show_manager(),
            WM_ENDSESSION if wp.0 != 0 => save_all(true),
            WM_COMMAND => match lo(wp.0) {
                1 => show_manager(),
                2 => new_note(),
                3 => { save_all(true); add_tray(false); PostQuitMessage(0); }
                _ => {}
            },
            WM_TIMER if wp.0 == TIMER_SAVE => { let _ = KillTimer(Some(hwnd), TIMER_SAVE); save_all(false); trim_memory(); }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let m = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(m, MF_STRING, 1, w!("Afficher les notes"));
        let _ = AppendMenuW(m, MF_STRING, 2, w!("Nouvelle note"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, 3, w!("Quitter"));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
    }
}

// ---------- fenêtre de gestion ----------

const ID_LIST: isize = 101;
const ID_NEW: isize = 102;
const ID_TOGGLE: isize = 103;
const ID_DEL: isize = 104;
const ID_DIR: isize = 105;
const ID_APPLY: isize = 106;

fn create_manager() -> HWND {
    unsafe {
        let a = app();
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("StickMgr"), w!("Stick-It"), WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX,
            CW_USEDEFAULT, CW_USEDEFAULT, s(300), s(440), None, None, Some(a.hinst), None).unwrap();
        let child = |class: PCWSTR, text: PCWSTR, style: u32, id: isize| {
            let edge = id == ID_LIST || id == ID_DIR;
            let c = CreateWindowExW(if edge { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) }, class, text,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style), 0, 0, 10, 10, Some(h), Some(HMENU(id as *mut c_void)), Some(a.hinst), None).unwrap();
            send(c, WM_SETFONT, a.font.0 as usize, 1);
            c
        };
        a.mgr_list = child(w!("LISTBOX"), w!(""), WS_VSCROLL.0 | 0x0001 /* LBS_NOTIFY */ | 0x0100 /* LBS_NOINTEGRALHEIGHT */, ID_LIST);
        child(w!("BUTTON"), w!("+ Nouvelle note"), 0, ID_NEW);
        child(w!("BUTTON"), w!("Afficher / masquer"), 0, ID_TOGGLE);
        child(w!("BUTTON"), w!("Supprimer"), 0, ID_DEL);
        child(w!("STATIC"), w!("Dossier des notes :"), 0, 200);
        a.mgr_dir = child(w!("EDIT"), PCWSTR(wide(&a.dir.to_string_lossy()).as_ptr()), 0x0080 /* ES_AUTOHSCROLL */, ID_DIR);
        child(w!("BUTTON"), w!("Appliquer"), 0, ID_APPLY);
        a.mgr_msg = child(w!("STATIC"), w!(""), 0, 201);
        h
    }
}

fn layout_manager(h: HWND) {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        let (w_, h_, m, bh, lh) = (r.right, r.bottom, s(10), s(26), s(18));
        let put = |id: isize, x: i32, y: i32, cx: i32, cy: i32| { if let Ok(c) = GetDlgItem(Some(h), id as i32) { let _ = MoveWindow(c, x, y, cx, cy, true); } };
        let y_msg = h_ - m - 2 * lh;
        let y_apply = y_msg - m / 2 - bh;
        let y_edit = y_apply - m / 2 - bh;
        let y_label = y_edit - lh;
        let y_btns = y_label - m - bh;
        let half = (w_ - 3 * m) / 2;
        put(ID_NEW, m, m, w_ - 2 * m, bh);
        put(ID_LIST, m, 2 * m + bh, w_ - 2 * m, (y_btns - m - (2 * m + bh)).max(s(40)));
        put(ID_TOGGLE, m, y_btns, half, bh);
        put(ID_DEL, 2 * m + half, y_btns, half, bh);
        put(200, m, y_label, w_ - 2 * m, lh);
        put(ID_DIR, m, y_edit, w_ - 2 * m, bh);
        put(ID_APPLY, m, y_apply, half, bh);
        put(201, m, y_msg, w_ - 2 * m, 2 * lh);
    }
}

fn show_manager() {
    unsafe {
        let a = app();
        refresh_list();
        let _ = ShowWindow(a.mgr, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(a.mgr);
    }
}

fn refresh_list() {
    let a = app();
    send(a.mgr_list, LB_RESETCONTENT, 0, 0);
    for n in &a.notes {
        let t = wide(&format!("{} {}", if n.open { "●" } else { "○" }, n.title()));
        send(a.mgr_list, LB_ADDSTRING, 0, t.as_ptr() as isize);
    }
}

fn selected_note() -> Option<String> {
    let a = app();
    let i = send(a.mgr_list, LB_GETCURSEL, 0, 0);
    (i >= 0).then(|| a.notes.get(i as usize).map(|n| n.id.clone())).flatten()
}

fn toggle_note(id: &str) {
    let Some(i) = note_idx(id) else { return };
    if win_of(id).is_some() { close_note_window(id); } else { app().notes[i].open = true; app().notes[i].dirty = Some(std::time::Instant::now()); open_note_window(id, true); mark_dirty(); }
    refresh_list();
}

fn change_dir() {
    unsafe {
        let a = app();
        let mut buf = [0u16; 520];
        let n = GetWindowTextW(a.mgr_dir, &mut buf) as usize;
        let new = PathBuf::from(String::from_utf16_lossy(&buf[..n]).trim());
        if new == a.dir || new.as_os_str().is_empty() { return; }
        for n in &mut a.notes {
            if let Err(e) = n.save(&new) { set_msg(&format!("Dossier invalide : {e}")); return; }
            let _ = std::fs::remove_file(a.dir.join(format!("{}.md", n.id)));
        }
        if let Err(e) = store::set_notes_dir(&new) { set_msg(&format!("Réglage non enregistré : {e}")); return; }
        a.dir = new;
        set_msg("Dossier mis à jour, notes déplacées.");
    }
}

unsafe extern "system" fn mgr_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => layout_manager(hwnd),
            WM_GETMINMAXINFO => { let m = &mut *(lp.0 as *mut MINMAXINFO); m.ptMinTrackSize = POINT { x: s(260), y: s(360) }; }
            WM_CLOSE => { let _ = ShowWindow(hwnd, SW_HIDE); }
            WM_COMMAND => match (lo(wp.0) as isize, hi(wp.0)) {
                (ID_NEW, _) => new_note(),
                (ID_TOGGLE, _) | (ID_LIST, 2 /* LBN_DBLCLK */) => if let Some(id) = selected_note() { toggle_note(&id); },
                (ID_DEL, _) => if let Some(id) = selected_note() { delete_note(&id); },
                (ID_APPLY, _) => change_dir(),
                _ => {}
            },
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- cycle de vie des notes ----------

fn new_note() {
    let a = app();
    let off = 28.0 * (a.notes.len() % 8) as f32;
    let n = Note::new("", PALETTE[a.notes.len() % 7], Some([s(160) as f32 + off, s(120) as f32 + off]));
    let id = n.id.clone();
    a.notes.push(n);
    mark_dirty();
    open_note_window(&id, true);
    refresh_list();
}

fn delete_note(id: &str) {
    close_note_window(id);
    let a = app();
    if let Some(i) = note_idx(id) { a.notes.remove(i).trash(&a.dir); }
    refresh_list();
}

fn close_note_window(id: &str) {
    if let Some(w) = win_of(id) {
        let h = w.hwnd;
        if let Some(i) = note_idx(id) { app().notes[i].open = false; app().notes[i].dirty = Some(std::time::Instant::now()); mark_dirty(); }
        unsafe { let _ = DestroyWindow(h); }
    }
}

// ---------- fenêtre de note ----------

fn title_h() -> i32 { s(28) }
fn tool_h() -> i32 { s(26) }
fn margin() -> i32 { s(8) }

struct Tool { label: &'static str, fmt: md::Fmt, style: u8, w: i32 }
const TOOLS: [Tool; 11] = [
    Tool { label: "G", fmt: md::Fmt::Wrap("**"), style: 1, w: 28 },
    Tool { label: "I", fmt: md::Fmt::Wrap("*"), style: 2, w: 28 },
    Tool { label: "S", fmt: md::Fmt::Wrap("++"), style: 3, w: 28 },
    Tool { label: "B", fmt: md::Fmt::Wrap("~~"), style: 4, w: 28 },
    Tool { label: "Surl", fmt: md::Fmt::Wrap("=="), style: 5, w: 44 },
    Tool { label: "<>", fmt: md::Fmt::Wrap("`"), style: 6, w: 32 },
    Tool { label: "T", fmt: md::Fmt::Prefix("# "), style: 1, w: 28 },
    Tool { label: "•", fmt: md::Fmt::Prefix("- "), style: 0, w: 28 },
    Tool { label: "[ ]", fmt: md::Fmt::Prefix("- [ ] "), style: 0, w: 34 },
    Tool { label: ">", fmt: md::Fmt::Prefix("> "), style: 0, w: 28 },
    Tool { label: "```", fmt: md::Fmt::Block, style: 6, w: 38 },
];

fn client(h: HWND) -> RECT { let mut r = RECT::default(); unsafe { let _ = GetClientRect(h, &mut r); } r }
fn tools_width() -> i32 { TOOLS.iter().map(|t| s(t.w)).sum() }

enum Hit { Close, Menu, Plus, Tool(usize), None }
fn hit_code(h: &Hit) -> i32 { match h { Hit::Close => 0, Hit::Menu => 1, Hit::Plus => 2, Hit::Tool(i) => 10 + *i as i32, Hit::None => -1 } }

/// Ombre portée, coins arrondis (Windows 11) et liseré de couleur, via DWM.
fn dwm_look(h: HWND, border: [u8; 3]) {
    use windows::Win32::Graphics::Dwm::*;
    unsafe {
        let m = windows::Win32::UI::Controls::MARGINS { cxLeftWidth: 1, cxRightWidth: 1, cyTopHeight: 1, cyBottomHeight: 1 };
        let _ = DwmExtendFrameIntoClientArea(h, &m);
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &round as *const i32 as *const c_void, 4);
        let bc = rgb(border).0;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &bc as *const u32 as *const c_void, 4);
    }
}

fn hit(w: &NoteWin, x: i32, y: i32) -> Hit {
    let cw = client(w.hwnd).right;
    if y < title_h() {
        return if x >= cw - s(30) { Hit::Close } else if x >= cw - s(60) { Hit::Menu } else if x >= cw - s(90) { Hit::Plus } else { Hit::None };
    }
    if y < title_h() + tool_h() && x >= margin() && x < cw - margin() {
        let mut vx = x - margin() + w.scroll_x;
        for (i, t) in TOOLS.iter().enumerate() {
            if vx < s(t.w) { return Hit::Tool(i); }
            vx -= s(t.w);
        }
    }
    Hit::None
}

fn fill(hdc: HDC, r: &RECT, c: [u8; 3]) {
    unsafe { let b = CreateSolidBrush(rgb(c)); FillRect(hdc, r, b); let _ = DeleteObject(b.into()); }
}

fn text_out(hdc: HDC, t: &str, mut r: RECT, flags: DRAW_TEXT_FORMAT) {
    let mut v: Vec<u16> = t.encode_utf16().collect();
    unsafe { DrawTextW(hdc, &mut v, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX); }
}

fn open_note_window(id: &str, focus: bool) {
    let a = app();
    let Some(i) = note_idx(id) else { return };
    let n = &a.notes[i];
    let (x, y) = n.pos.map_or((CW_USEDEFAULT, CW_USEDEFAULT), |p| (p[0] as i32, p[1] as i32));
    let mut w = Box::new(NoteWin { hwnd: HWND::default(), edit: HWND::default(), id: id.to_string(), ready: false, restyling: false, focused: false,
        scroll_x: 0, hover: -1, tracking: false, cursor_para: None, text: vec![], overlays: vec![] });
    let ptr: *mut NoteWin = &mut *w;
    a.wins.push(w);
    unsafe {
        let ex = WS_EX_TOOLWINDOW | if n.pinned { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
        let Ok(h) = CreateWindowExW(ex, w!("StickNote"), w!("Stick-It"), WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
            x, y, n.size[0] as i32, n.size[1] as i32, None, None, Some(a.hinst), Some(ptr as *const c_void)) else { return };
        let _ = ShowWindow(h, if focus { SW_SHOW } else { SW_SHOWNOACTIVATE });
        (*ptr).ready = true;
        if focus { let _ = SetForegroundWindow(h); let _ = SetFocus(Some((*ptr).edit)); }
    }
}

fn save_geometry(w: &NoteWin) {
    unsafe {
        if !w.ready || IsIconic(w.hwnd).as_bool() { return; }
        let mut r = RECT::default();
        let _ = GetWindowRect(w.hwnd, &mut r);
        if let Some(i) = note_idx(&w.id) {
            let n = &mut app().notes[i];
            let (p, sz) = ([r.left as f32, r.top as f32], [(r.right - r.left) as f32, (r.bottom - r.top) as f32]);
            if n.pos != Some(p) || n.size != sz { n.pos = Some(p); n.size = sz; n.dirty = Some(std::time::Instant::now()); mark_dirty(); }
        }
    }
}

fn layout_note(w: &NoteWin) {
    let r = client(w.hwnd);
    let (m, top) = (margin(), title_h() + tool_h() + s(4));
    unsafe { let _ = MoveWindow(w.edit, m, top, (r.right - 2 * m).max(10), (r.bottom - top - m - s(6)).max(10), true); }
}

fn paint_note(w: &NoteWin) {
    unsafe {
        let hwnd = w.hwnd;
        let Some(i) = note_idx(&w.id) else { return };
        let (bg, a) = (app().notes[i].color, app());
        let fg = ink(bg);
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let r = client(hwnd);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, r.right, r.bottom);
        let old = SelectObject(mem, bmp.into());
        fill(mem, &r, bg);
        let (tl, tr) = (margin(), r.right - margin());
        let f = |v: i32| v as f32;
        // Formes (GDI+, anti-crénelées) : bandeau, boutons, cellules d'outils, coin corné, liseré.
        {
            let g = crate::gfx::G::new(mem);
            g.vgrad(0.0, 0.0, f(r.right), f(title_h()), fg, 30, fg, 12);
            g.line(0.0, f(title_h()) - 0.5, f(r.right), f(title_h()) - 0.5, 1.0, fg, 26);
            let lw = s(2) as f32 * 0.8;
            for k in 0..3 {
                let (cx, cy) = (f(r.right - s(30) * (k + 1) + s(15)), f(title_h()) / 2.0);
                let hot = w.hover == k;
                if hot { g.circle(cx, cy, f(s(11)), fg, if k == 0 { 60 } else { 40 }); }
                let (c, d) = (fg, f(s(5)));
                let alpha = if hot { 255 } else { 170 };
                match k {
                    0 => { g.line(cx - d, cy - d, cx + d, cy + d, lw, c, alpha); g.line(cx - d, cy + d, cx + d, cy - d, lw, c, alpha); }
                    1 => for dx in [-1.0, 0.0, 1.0] { g.circle(cx + dx * f(s(5)), cy, f(s(1)) + 0.7, c, alpha); },
                    _ => { g.line(cx - d, cy, cx + d, cy, lw, c, alpha); g.line(cx, cy - d, cx, cy + d, lw, c, alpha); }
                }
            }
            // cellules d'outils (défilement horizontal, sans barre visible)
            let mut x = tl - w.scroll_x;
            for (i, t) in TOOLS.iter().enumerate() {
                let (cx0, cw) = (f(x), f(s(t.w) - s(2)));
                if cx0 + cw > f(tl) && cx0 < f(tr) {
                    let (cy0, ch) = (f(title_h() + s(3)), f(tool_h() - s(5)));
                    let hot = w.hover == 10 + i as i32;
                    g.rrect(cx0, cy0, cw, ch, f(s(7)), fg, if hot { 46 } else { 16 });
                    if t.style == 5 { g.rrect(cx0 + f(s(6)), cy0 + f(s(4)), cw - f(s(12)), ch - f(s(8)), f(s(3)), [255, 224, 70], 255); }
                }
                x += s(t.w);
            }
            // coin corné
            let (c, e) = (f(r.right), f(r.bottom));
            let z = f(s(16));
            g.tri([(c, e - z), (c, e), (c - z, e)], fg, 34);
            g.rrect_line(0.5, 0.5, f(r.right) - 1.0, f(r.bottom) - 1.0, f(s(8)), 1.0, fg, 38);
        }
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, rgb(fg));
        SelectObject(mem, a.font.into());
        SaveDC(mem);
        IntersectClipRect(mem, tl, title_h(), tr, title_h() + tool_h());
        let mut x = tl - w.scroll_x;
        for t in &TOOLS {
            let cell = RECT { left: x, top: title_h() + s(3), right: x + s(t.w) - s(2), bottom: title_h() + tool_h() - s(2) };
            SelectObject(mem, [a.font, a.font_b, a.font_i, a.font_u, a.font_s, a.font, a.font_m][t.style as usize].into());
            SetTextColor(mem, rgb(if t.style == 5 { [30; 3] } else { fg }));
            text_out(mem, t.label, cell, DT_CENTER);
            x += s(t.w);
        }
        let _ = RestoreDC(mem, -1);
        let _ = BitBlt(hdc, 0, 0, r.right, r.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn apply_look(id: &str) {
    let (Some(w), Some(i)) = (win_of(id), note_idx(id)) else { return };
    send(w.edit, EM_SETBKGNDCOLOR, 0, rgb(app().notes[i].color).0 as isize);
    { let c = app().notes[i].color; dwm_look(w.hwnd, mix(ink(c), c, 0.3)); }
    restyle(w);
    unsafe { let _ = InvalidateRect(Some(w.hwnd), None, false); }
    let n = &mut app().notes[i];
    n.dirty = Some(std::time::Instant::now());
    mark_dirty();
}

fn set_pinned(id: &str, pinned: bool) {
    let Some(i) = note_idx(id) else { return };
    app().notes[i].pinned = pinned;
    if let Some(w) = win_of(id) {
        unsafe { let _ = SetWindowPos(w.hwnd, Some(if pinned { HWND_TOPMOST } else { HWND_BOTTOM }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
    apply_look(id);
}

unsafe extern "system" fn note_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            if let Some(w) = nw(hwnd) { w.hwnd = hwnd; }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let Some(w) = nw(hwnd) else { return DefWindowProcW(hwnd, msg, wp, lp) };
        match msg {
            WM_CREATE => { create_edit(w); if let Some(i) = note_idx(&w.id) { let c = app().notes[i].color; dwm_look(hwnd, mix(ink(c), c, 0.3)); } }
            WM_NCCALCSIZE => return LRESULT(0),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => paint_note(w),
            WM_SIZE => { layout_note(w); save_geometry(w); let _ = InvalidateRect(Some(hwnd), None, false); }
            WM_MOVE => save_geometry(w),
            WM_SETFOCUS => { let _ = SetFocus(Some(w.edit)); }
            WM_NCLBUTTONDBLCLK => return LRESULT(0),
            WM_NCHITTEST => {
                let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut p);
                let r = client(hwnd);
                let b = s(6);
                let (l, rt, t, bt) = (p.x < b, p.x >= r.right - b, p.y < b, p.y >= r.bottom - b);
                let grip = p.x >= r.right - s(16) && p.y >= r.bottom - s(16);
                return LRESULT(match (t, bt, l, rt) {
                    (true, _, true, _) => HTTOPLEFT, (true, _, _, true) => HTTOPRIGHT, (_, true, true, _) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT, _ if grip => HTBOTTOMRIGHT, (true, ..) => HTTOP, (_, true, ..) => HTBOTTOM,
                    (_, _, true, _) => HTLEFT, (_, _, _, true) => HTRIGHT,
                    _ if p.y < title_h() && matches!(hit(w, p.x, p.y), Hit::None) => HTCAPTION,
                    _ => HTCLIENT,
                } as isize);
            }
            WM_WINDOWPOSCHANGING => {
                // Notes « collées au bureau » : toujours sous les autres fenêtres, sauf si elles sont épinglées.
                let pinned = note_idx(&w.id).is_some_and(|i| app().notes[i].pinned);
                if !pinned { let p = &mut *(lp.0 as *mut WINDOWPOS); p.flags &= !SWP_NOZORDER; p.hwndInsertAfter = HWND_BOTTOM; }
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                let hv = hit_code(&hit(w, x, y));
                if !w.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                    w.tracking = true;
                }
                if hv != w.hover { w.hover = hv; let _ = InvalidateRect(Some(hwnd), None, false); }
            }
            WM_MOUSELEAVE => { w.tracking = false; if w.hover != -1 { w.hover = -1; let _ = InvalidateRect(Some(hwnd), None, false); } }
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                match hit(w, x, y) {
                    Hit::Close => close_note_window(&w.id.clone()),
                    Hit::Plus => new_note(),
                    Hit::Menu => open_popup(w),
                    Hit::Tool(i) => apply_fmt(w, TOOLS[i].fmt),
                    Hit::None => {}
                }
            }
            WM_MOUSEWHEEL | 0x020E => {
                let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                let _ = ScreenToClient(hwnd, &mut p);
                if p.y >= title_h() && p.y < title_h() + tool_h() {
                    let d = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                    let max = (tools_width() - (client(hwnd).right - 2 * margin())).max(0);
                    w.scroll_x = (w.scroll_x - if msg == WM_MOUSEWHEEL { d } else { -d } / 2).clamp(0, max);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            WM_COMMAND if lp.0 == w.edit.0 as isize => match hi(wp.0) {
                0x0300 /* EN_CHANGE */ => on_change(w),
                0x0100 /* EN_SETFOCUS */ => { w.focused = true; restyle(w); }
                0x0200 /* EN_KILLFOCUS */ => { w.focused = false; restyle(w); }
                _ => {}
            },
            WM_NOTIFY => {
                let h = &*(lp.0 as *const NMHDR);
                if h.hwndFrom == w.edit && h.code == EN_SELCHANGE { on_selchange(w); }
            }
            WM_CLOSE => close_note_window(&w.id.clone()),
            WM_DESTROY => w.restyling = true, // plus aucun restyle pendant la destruction
            WM_NCDESTROY => {
                let id = w.id.clone();
                app().wins.retain(|x| x.id != id);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- contrôle RichEdit : texte, style, décorations ----------

fn create_edit(w: &mut NoteWin) {
    unsafe {
        let a = app();
        let Some(i) = note_idx(&w.id) else { return };
        let style = WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN) as u32);
        let Ok(edit) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("RICHEDIT50W"), PCWSTR::null(), style, 0, 0, 10, 10, Some(w.hwnd),
            Some(HMENU(EDIT_ID as *mut c_void)), Some(a.hinst), None) else { return };
        w.edit = edit;
        send(edit, EM_SETBKGNDCOLOR, 0, rgb(a.notes[i].color).0 as isize);
        send(edit, EM_SETLANGOPTIONS, 0, 0); // pas de substitution automatique de police
        send(edit, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, (s(4) | s(4) << 16) as isize);
        let st = SETTEXTEX { flags: ST_DEFAULT, codepage: 1200 };
        let t: Vec<u16> = a.notes[i].text.replace("\r\n", "\n").replace('\n', "\r").encode_utf16().chain([0]).collect();
        send(edit, EM_SETTEXTEX, &st as *const _ as usize, t.as_ptr() as isize);
        let _ = SetWindowSubclass(edit, Some(edit_proc), 1, w as *mut NoteWin as usize);
        layout_note(w);
        restyle(w);
        send(edit, EM_SETEVENTMASK, 0, (ENM_CHANGE | ENM_SELCHANGE) as isize);
    }
}

/// Texte du contrôle, retours à la ligne en `\n` (un paragraphe RichEdit = un `\r`).
fn get_text(edit: HWND) -> Vec<u16> {
    let gl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS, codepage: 1200 };
    let len = send(edit, EM_GETTEXTLENGTHEX, &gl as *const _ as usize, 0).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let gt = GETTEXTEX { cb: ((len + 1) * 2) as u32, flags: GT_DEFAULT, codepage: 1200, lpDefaultChar: windows::core::PCSTR::null(), lpUsedDefChar: null_mut() };
    let n = send(edit, EM_GETTEXTEX, &gt as *const _ as usize, buf.as_mut_ptr() as isize).max(0) as usize;
    buf.truncate(n.min(len));
    for c in &mut buf { if *c == 13 { *c = 10; } }
    buf
}

fn get_sel(edit: HWND) -> (usize, usize) {
    let mut r = CHARRANGE::default();
    send(edit, EM_EXGETSEL, 0, &mut r as *mut _ as isize);
    (r.cpMin.max(0) as usize, r.cpMax.max(0) as usize)
}
fn set_sel(edit: HWND, a: usize, b: usize) {
    let r = CHARRANGE { cpMin: a as i32, cpMax: b as i32 };
    send(edit, EM_EXSETSEL, 0, &r as *const _ as isize);
}
fn replace_sel(edit: HWND, t: &str) {
    let v: Vec<u16> = t.replace('\n', "\r").encode_utf16().chain([0]).collect();
    send(edit, EM_REPLACESEL, 1, v.as_ptr() as isize);
}

fn cf_for(st: &md::St, bg: [u8; 3], fg: [u8; 3], pt: f32) -> CHARFORMAT2W {
    let mut cf = CHARFORMAT2W::default();
    cf.Base.cbSize = size_of::<CHARFORMAT2W>() as u32;
    cf.Base.dwMask = CFM_BOLD | CFM_ITALIC | CFM_UNDERLINE | CFM_STRIKEOUT | CFM_COLOR | CFM_BACKCOLOR | CFM_SIZE | CFM_FACE;
    let link = if is_dark(bg) { [140, 185, 255] } else { [25, 85, 200] };
    let (color, back) = if st.hide || st.ghost { (bg, bg) }
        else if st.hl { ([40, 34, 10], [255, 224, 70]) }
        else {
            let c = if st.link { link } else if st.dim { mix(fg, bg, 0.38) } else { fg };
            (c, if st.code && !st.blk { mix(fg, bg, 0.10) } else { bg })
        };
    cf.Base.dwEffects = CFE_EFFECTS(0);
    if st.bold { cf.Base.dwEffects |= CFE_BOLD; }
    if st.italic { cf.Base.dwEffects |= CFE_ITALIC; }
    if st.under || st.link { cf.Base.dwEffects |= CFE_UNDERLINE; }
    if st.strike { cf.Base.dwEffects |= CFE_STRIKEOUT; }
    cf.Base.yHeight = if st.hide { 20 } else { (pt * st.scale * 20.0) as i32 };
    cf.Base.crTextColor = rgb(color);
    cf.crBackColor = rgb(back);
    let face = wide(if st.code { "Consolas" } else { "Segoe UI" });
    cf.Base.szFaceName[..face.len()].copy_from_slice(&face);
    cf
}

fn undo_suspend(edit: HWND, suspend: bool) {
    use windows::core::{IUnknown, Interface};
    unsafe {
        let mut p: *mut c_void = null_mut();
        send(edit, EM_GETOLEINTERFACE, 0, &mut p as *mut _ as isize);
        if p.is_null() { return; }
        let ole = IUnknown::from_raw(p);
        if let Ok(doc) = ole.cast::<ITextDocument>() { let _ = doc.Undo(if suspend { tomSuspend.0 } else { tomResume.0 }); }
    }
}

/// Réapplique tout le style markdown (plages UTF-16) ; la sélection, l'annulation et le texte ne changent pas.
fn restyle(w: &mut NoteWin) {
    if w.restyling || w.edit.0.is_null() { return; }
    let Some(i) = note_idx(&w.id) else { return };
    w.restyling = true;
    let (bg, font) = (app().notes[i].color, app().notes[i].font);
    let fg = ink(bg);
    let text16 = get_text(w.edit);
    let text = String::from_utf16_lossy(&text16);
    let sel = get_sel(w.edit);
    w.cursor_para = w.focused.then(|| text16[..sel.1.min(text16.len())].iter().filter(|&&c| c == 10).count());
    let lay = md::layout(&text, w.cursor_para);
    send(w.edit, WM_SETREDRAW, 0, 0);
    // Format par défaut (document vide, marque de fin de paragraphe).
    let base = cf_for(&md::PLAIN, bg, fg, font);
    send(w.edit, EM_SETCHARFORMAT, 0, &base as *const _ as isize);
    let mask = send(w.edit, EM_SETEVENTMASK, 0, 0);
    undo_suspend(w.edit, true);
    for sp in lay.spans.iter().filter(|sp| sp.end > sp.start) {
        set_sel(w.edit, sp.start, sp.end);
        let cf = cf_for(&sp.st, bg, fg, font);
        send(w.edit, EM_SETCHARFORMAT, SCF_SELECTION as usize, &cf as *const _ as isize);
    }
    // Retraits : gouttière à gauche des lignes décorées (puces, cases, citations).
    let twips = |lvl: usize| (lvl as i32 * s(22)) * 1440 / app().dpi;
    let mut pf = PARAFORMAT2::default();
    pf.Base.cbSize = size_of::<PARAFORMAT2>() as u32;
    pf.Base.dwMask = PFM_STARTINDENT | PFM_OFFSET;
    set_sel(w.edit, 0, text16.len());
    send(w.edit, EM_SETPARAFORMAT, 0, &pf as *const _ as isize);
    for ind in &lay.indents {
        set_sel(w.edit, ind.start, ind.end);
        pf.Base.dxStartIndent = twips(ind.level);
        send(w.edit, EM_SETPARAFORMAT, 0, &pf as *const _ as isize);
    }
    set_sel(w.edit, sel.0, sel.1);
    undo_suspend(w.edit, false);
    send(w.edit, EM_SETEVENTMASK, 0, mask);
    send(w.edit, WM_SETREDRAW, 1, 0);
    unsafe { let _ = InvalidateRect(Some(w.edit), None, true); }
    w.text = text16;
    w.overlays = lay.overlays;
    w.restyling = false;
}

fn on_change(w: &mut NoteWin) {
    if w.restyling { return; }
    let Some(i) = note_idx(&w.id) else { return };
    let n = &mut app().notes[i];
    n.text = String::from_utf16_lossy(&get_text(w.edit));
    n.dirty = Some(std::time::Instant::now());
    mark_dirty();
    restyle(w);
}

fn on_selchange(w: &mut NoteWin) {
    if w.restyling || !w.focused { return; }
    let sel = get_sel(w.edit);
    let para = w.text[..sel.1.min(w.text.len())].iter().filter(|&&c| c == 10).count();
    if w.cursor_para != Some(para) { restyle(w); }
}

fn apply_fmt(w: &mut NoteWin, f: md::Fmt) {
    let text = String::from_utf16_lossy(&get_text(w.edit));
    let (a, b) = get_sel(w.edit);
    let (edits, (na, nb)) = md::apply_fmt(&text, a, b, f);
    for e in edits {
        set_sel(w.edit, e.start, e.end);
        replace_sel(w.edit, &e.insert);
    }
    set_sel(w.edit, na, nb);
    unsafe { let _ = SetFocus(Some(w.edit)); }
}

fn char_pos(edit: HWND, idx: usize) -> POINT {
    let mut p = POINT::default();
    send(edit, EM_POSFROMCHAR, &mut p as *mut _ as usize, idx as isize);
    p
}

/// Hauteur de la ligne visuelle contenant `idx`.
fn row_h(edit: HWND, idx: usize) -> i32 {
    let line = send(edit, EM_LINEFROMCHAR, idx, 0);
    let next = send(edit, EM_LINEINDEX, (line + 1) as usize, 0);
    let fallback = s(24);
    if next < 0 { fallback } else { (char_pos(edit, next as usize).y - char_pos(edit, idx).y).max(s(8)) }
}

/// Bas de la ligne visuelle contenant `idx`.
fn row_bottom(edit: HWND, idx: usize) -> i32 { char_pos(edit, idx).y + row_h(edit, idx) }

fn check_rect(w: &NoteWin, o: &md::Overlay) -> RECT {
    let p = char_pos(w.edit, o.start);
    let rh = row_h(w.edit, o.start);
    let sz = (rh as f32 * 0.62) as i32;
    let left = p.x - s(22) + s(3);
    RECT { left, top: p.y + (rh - sz) / 2, right: left + sz, bottom: p.y + (rh - sz) / 2 + sz }
}

fn draw_overlays(w: &NoteWin, clip: &RECT) {
    unsafe {
        let Some(i) = note_idx(&w.id) else { return };
        let (bg, fg) = (app().notes[i].color, ink(app().notes[i].color));
        let hdc = GetDC(Some(w.edit));
        IntersectClipRect(hdc, clip.left, clip.top, clip.right, clip.bottom);
        let cw = client(w.edit).right;
        let line = |x1: i32, y1: i32, x2: i32, y2: i32, wd: i32, c: [u8; 3]| {
            let pen = CreatePen(PS_SOLID, wd, rgb(c));
            let old = SelectObject(hdc, pen.into());
            let _ = MoveToEx(hdc, x1, y1, None);
            let _ = LineTo(hdc, x2, y2);
            SelectObject(hdc, old);
            let _ = DeleteObject(pen.into());
        };
        for o in &w.overlays {
            let p = char_pos(w.edit, o.start);
            let (rh, bottom) = (row_h(w.edit, o.start), row_bottom(w.edit, o.line_end));
            if bottom < clip.top || p.y > clip.bottom { continue; }
            match o.kind {
                md::Kind::CodeLine => {
                    let tint = CreateCompatibleDC(Some(hdc));
                    let bmp = CreateCompatibleBitmap(hdc, 1, 1);
                    let old = SelectObject(tint, bmp.into());
                    fill(tint, &RECT { left: 0, top: 0, right: 1, bottom: 1 }, fg);
                    let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 26, AlphaFormat: 0 };
                    let _ = AlphaBlend(hdc, 0, p.y, cw, (bottom - p.y).max(1), tint, 0, 0, 1, 1, bf);
                    SelectObject(tint, old);
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteDC(tint);
                }
                md::Kind::Rule => line(s(4), p.y + rh / 2, cw - s(4), p.y + rh / 2, s(2).max(1), mix(fg, bg, 0.4)),
                md::Kind::Quote(d) => for k in 0..d {
                    let x = p.x - s(22) * (d - k) as i32 + s(9);
                    line(x, p.y, x, bottom, s(3), mix(fg, bg, 0.4));
                },
                md::Kind::Bullet => {
                    let (cx, cy, r) = (p.x - s(11), p.y + rh / 2, (rh / 10).max(s(2)));
                    let b = CreateSolidBrush(rgb(fg));
                    let (ob, op) = (SelectObject(hdc, b.into()), SelectObject(hdc, GetStockObject(NULL_PEN)));
                    let _ = Ellipse(hdc, cx - r, cy - r, cx + r + 1, cy + r + 1);
                    SelectObject(hdc, ob);
                    SelectObject(hdc, op);
                    let _ = DeleteObject(b.into());
                }
                md::Kind::Check(done) => {
                    let r = check_rect(w, o);
                    let sz = r.right - r.left;
                    let pen = CreatePen(PS_SOLID, s(2).max(1), rgb(mix(fg, bg, 0.75)));
                    let b = CreateSolidBrush(rgb(if done { mix(fg, bg, 0.75) } else { bg }));
                    let (op, ob) = (SelectObject(hdc, pen.into()), SelectObject(hdc, b.into()));
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, s(4), s(4));
                    SelectObject(hdc, op);
                    SelectObject(hdc, ob);
                    let _ = DeleteObject(pen.into());
                    let _ = DeleteObject(b.into());
                    if done {
                        line(r.left + sz * 22 / 100, r.top + sz * 52 / 100, r.left + sz * 42 / 100, r.top + sz * 74 / 100, s(2).max(1), bg);
                        line(r.left + sz * 42 / 100, r.top + sz * 74 / 100, r.left + sz * 80 / 100, r.top + sz * 28 / 100, s(2).max(1), bg);
                    }
                }
            }
        }
        ReleaseDC(Some(w.edit), hdc);
    }
}

/// Clic sur une case à cocher : bascule `[ ]` / `[x]` dans le texte.
fn click_check(w: &mut NoteWin, lp: LPARAM) -> bool {
    let pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
    let hit = w.overlays.iter().find(|o| matches!(o.kind, md::Kind::Check(_)) && {
        let mut r = check_rect(w, o);
        r.left -= s(3); r.right += s(3);
        unsafe { PtInRect(&r, pt).as_bool() }
    });
    let Some(o) = hit else { return false };
    let i = o.end - 3;
    let new = if w.text.get(i) == Some(&(b' ' as u16)) { "x" } else { " " };
    let sel = get_sel(w.edit);
    set_sel(w.edit, i, i + 1);
    replace_sel(w.edit, new);
    set_sel(w.edit, sel.0, sel.1);
    true
}

fn clipboard_text(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let r = (|| {
            let h = GetClipboardData(13 /* CF_UNICODETEXT */).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() { return None; }
            let mut n = 0;
            while *p.add(n) != 0 { n += 1; }
            let t = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(t)
        })();
        let _ = CloseClipboard();
        r
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, rd: usize) -> LRESULT {
    unsafe {
        let w = &mut *(rd as *mut NoteWin);
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        match msg {
            WM_PAINT => {
                let mut upd = RECT::default();
                let has = GetUpdateRect(hwnd, Some(&mut upd), false).as_bool();
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                if has && !w.restyling { draw_overlays(w, &upd); }
                return r;
            }
            WM_LBUTTONDOWN if click_check(w, lp) => return LRESULT(0),
            WM_KEYDOWN => {
                let k = wp.0 as u32;
                let fmt = match k { 0x42 => Some("**"), 0x49 => Some("*"), 0x55 => Some("++"), 0x48 => Some("=="), _ => None };
                if ctrl {
                    if let Some(m) = fmt { apply_fmt(w, md::Fmt::Wrap(m)); return LRESULT(0); }
                    // Raccourcis RichEdit de mise en page (centrer, interligne...) : ignorés.
                    if matches!(k, 0x45 | 0x52 | 0x4C | 0x4A | 0x31 | 0x32 | 0x35) { return LRESULT(0); }
                } else if k == VK_RETURN.0 as u32 && GetKeyState(VK_SHIFT.0 as i32) >= 0 {
                    let (a, b) = get_sel(hwnd);
                    let text = String::from_utf16_lossy(&get_text(hwnd));
                    if a == b {
                        if let Some(e) = md::continue_list(&text, a) {
                            set_sel(hwnd, e.start, e.end);
                            replace_sel(hwnd, &e.insert);
                            let c = e.start + e.insert.encode_utf16().count();
                            set_sel(hwnd, c, c);
                            return LRESULT(0);
                        }
                    }
                }
            }
            WM_CHAR if ctrl && matches!(wp.0, 2 | 9 | 8 | 0x15 | 5 | 0x12 | 0xC | 0xA) => return LRESULT(0),
            WM_PASTE => if let Some(t) = clipboard_text(hwnd) { replace_sel(hwnd, &t.replace("\r\n", "\n")); return LRESULT(0); },
            WM_NCDESTROY => { let _ = RemoveWindowSubclass(hwnd, Some(edit_proc), 1); }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

// ---------- fenêtre de réglages d'une note (reste ouverte tant qu'elle garde le focus) ----------

enum Pop { Swatch(usize), Custom, Minus, Plus, Pin, Manage, Delete }

fn pop_size() -> (i32, i32) { (s(236), s(196)) }

fn pop_items() -> Vec<(RECT, Pop)> {
    let r = |x: i32, y: i32, w: i32, h: i32| RECT { left: s(x), top: s(y), right: s(x + w), bottom: s(y + h) };
    let mut v: Vec<(RECT, Pop)> = (0..PALETTE.len()).map(|i| (r(12 + 24 * i as i32, 34, 20, 20), Pop::Swatch(i))).collect();
    v.push((r(12 + 24 * PALETTE.len() as i32, 34, 20, 20), Pop::Custom));
    v.push((r(84, 66, 28, 24), Pop::Minus));
    v.push((r(166, 66, 28, 24), Pop::Plus));
    v.push((r(12, 100, 212, 24), Pop::Pin));
    v.push((r(12, 130, 212, 24), Pop::Manage));
    v.push((r(12, 158, 212, 24), Pop::Delete));
    v
}

fn open_popup(w: &NoteWin) {
    unsafe {
        let a = app();
        if !a.pop.0.is_null() { let _ = DestroyWindow(a.pop); return; }
        let mut r = RECT::default();
        let _ = GetWindowRect(w.hwnd, &mut r);
        let (pw, ph) = pop_size();
        let id = Box::into_raw(Box::new(w.id.clone()));
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("StickPop"), PCWSTR::null(), WS_POPUP,
            (r.right - pw).max(0), r.top + title_h(), pw, ph, Some(w.hwnd), None, Some(a.hinst), Some(id as *const c_void)) else { return };
        a.pop = h;
        if let Some(i) = note_idx(&w.id) { let c = app().notes[i].color; dwm_look(h, mix(ink(c), c, 0.3)); }
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
    }
}

fn pop_note(h: HWND) -> Option<String> {
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *const String;
    unsafe { p.as_ref().cloned() }
}

fn paint_pop(h: HWND) {
    unsafe {
        let Some(id) = pop_note(h) else { return };
        let Some(i) = note_idx(&id) else { return };
        let (n, a) = (&app().notes[i], app());
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(h, &mut ps);
        let r = client(h);
        let paper = mix(n.color, [255; 3], if is_dark(n.color) { 0.0 } else { 0.55 });
        let card = if is_dark(n.color) { mix(n.color, [255; 3], 0.08) } else { paper };
        let fg = ink(n.color);
        fill(hdc, &r, card);
        let f = |v: i32| v as f32;
        {
            let g = crate::gfx::G::new(hdc);
            g.rrect_line(0.5, 0.5, f(r.right) - 1.0, f(r.bottom) - 1.0, f(s(10)), 1.0, fg, 44);
            g.rrect(f(s(84)), f(s(66)), f(s(110)), f(s(24)), f(s(12)), fg, 22);
            for (rc, it) in pop_items() {
                let (cx, cy) = (f(rc.left + rc.right) / 2.0, f(rc.top + rc.bottom) / 2.0);
                match it {
                    Pop::Swatch(k) => {
                        g.circle(cx, cy, f(s(9)), PALETTE[k], 255);
                        g.rrect_line(cx - f(s(9)), cy - f(s(9)), f(s(18)), f(s(18)), f(s(9)), 1.0, fg, 60);
                        if PALETTE[k] == n.color { g.rrect_line(cx - f(s(11)), cy - f(s(11)), f(s(22)), f(s(22)), f(s(11)), 2.0, fg, 230); }
                    }
                    Pop::Custom => {
                        g.rrect_line(cx - f(s(9)), cy - f(s(9)), f(s(18)), f(s(18)), f(s(9)), 1.2, fg, 120);
                        g.line(cx - f(s(4)), cy, cx + f(s(4)), cy, 1.4, fg, 200); g.line(cx, cy - f(s(4)), cx, cy + f(s(4)), 1.4, fg, 200);
                    }
                    Pop::Minus => g.line(cx - f(s(5)), cy, cx + f(s(5)), cy, 1.6, fg, 230),
                    Pop::Plus => { g.line(cx - f(s(5)), cy, cx + f(s(5)), cy, 1.6, fg, 230); g.line(cx, cy - f(s(5)), cx, cy + f(s(5)), 1.6, fg, 230); }
                    Pop::Pin => {
                        let (x0, y0, w_, h_) = (f(rc.right - s(38)), f(rc.top + s(3)), f(s(36)), f(s(18)));
                        g.rrect(x0, y0, w_, h_, h_ / 2.0, fg, if n.pinned { 200 } else { 50 });
                        g.circle(if n.pinned { x0 + w_ - h_ / 2.0 } else { x0 + h_ / 2.0 }, y0 + h_ / 2.0, h_ / 2.0 - 2.5, card, 255);
                    }
                    _ => {}
                }
            }
        }
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(fg));
        SelectObject(hdc, a.font.into());
        let lbl = |t: &str, x: i32, y: i32, w_: i32| text_out(hdc, t, RECT { left: s(x), top: s(y), right: s(x + w_), bottom: s(y + 22) }, DT_LEFT);
        lbl("Couleur", 12, 8, 100);
        lbl("Taille", 12, 66, 60);
        let size = format!("{} pt", n.font);
        text_out(hdc, &size, RECT { left: s(112), top: s(66), right: s(166), bottom: s(90) }, DT_CENTER);
        for (rc, it) in pop_items() {
            match it {
                Pop::Pin => text_out(hdc, "Au premier plan", rc, DT_LEFT),
                Pop::Manage => text_out(hdc, "Gérer les notes…", rc, DT_LEFT),
                Pop::Delete => { SetTextColor(hdc, rgb([200, 60, 60])); text_out(hdc, "Supprimer la note", rc, DT_LEFT); SetTextColor(hdc, rgb(fg)); }
                _ => {}
            }
        }
        let _ = EndPaint(h, &ps);
    }
}

fn pop_click(h: HWND, x: i32, y: i32) {
    unsafe {
        let Some(id) = pop_note(h) else { return };
        let Some(i) = note_idx(&id) else { return };
        let pt = POINT { x, y };
        let Some((_, it)) = pop_items().into_iter().find(|(r, _)| PtInRect(r, pt).as_bool()) else { return };
        match it {
            Pop::Swatch(k) => { app().notes[i].color = PALETTE[k]; apply_look(&id); }
            Pop::Minus | Pop::Plus => {
                let f = &mut app().notes[i].font;
                *f = (*f + if matches!(it, Pop::Plus) { 1.0 } else { -1.0 }).clamp(8.0, 48.0);
                apply_look(&id);
            }
            Pop::Pin => { let p = !app().notes[i].pinned; set_pinned(&id, p); }
            Pop::Custom => {
                static mut CUSTOM: [COLORREF; 16] = [COLORREF(0xFFFFFF); 16];
                let c = app().notes[i].color;
                #[allow(static_mut_refs)]
                let mut cc = CHOOSECOLORW { lStructSize: size_of::<CHOOSECOLORW>() as u32, hwndOwner: h, rgbResult: rgb(c),
                    lpCustColors: CUSTOM.as_mut_ptr(), Flags: CC_FULLOPEN | CC_RGBINIT, ..Default::default() };
                app().pop_busy = true;
                if ChooseColorW(&mut cc).as_bool() {
                    let v = cc.rgbResult.0;
                    app().notes[i].color = [v as u8, (v >> 8) as u8, (v >> 16) as u8];
                    apply_look(&id);
                }
                app().pop_busy = false;
                let _ = SetForegroundWindow(h);
            }
            Pop::Manage => { let _ = DestroyWindow(h); show_manager(); return; }
            Pop::Delete => { let _ = DestroyWindow(h); delete_note(&id); return; }
        }
        let _ = InvalidateRect(Some(h), None, false);
    }
}

unsafe extern "system" fn pop_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => { let cs = &*(lp.0 as *const CREATESTRUCTW); SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize); return DefWindowProcW(hwnd, msg, wp, lp); }
            WM_PAINT => paint_pop(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONDOWN => pop_click(hwnd, (lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32),
            WM_ACTIVATE if lo(wp.0) == 0 && !app().pop_busy => { let _ = DestroyWindow(hwnd); }
            WM_NCDESTROY => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut String;
                if !p.is_null() { drop(Box::from_raw(p)); }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if app().pop == hwnd { app().pop = HWND::default(); }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

const WELCOME: &str = "# Bienvenue dans Stick-It\n\nDu **gras**, de l'*italique*, du ++souligné++, du ~~barré~~ et du ==surligné==.\n\n- une liste\n- [ ] une case à cocher (clique dessus)\n\n> une citation\n\nUtilise la barre d'outils ou Ctrl+B / I / U / H.\nLe menu ≡ change la couleur et la taille ; le dossier des notes se règle dans la fenêtre « Gérer les notes ».\n";
