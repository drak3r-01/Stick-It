#![cfg_attr(windows, windows_subsystem = "windows")]
//! POC Slint : même moteur markdown et même stockage que la version Win32.
#[path = "../../src/md.rs"] mod md;
#[path = "../../src/store.rs"] mod store;
mod render;

use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use slint::winit_030::{winit, WinitWindowAccessor};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

slint::include_modules!();

struct Win {
    ui: slint::Weak<NoteWindow>,
    note: store::Note,
    lines: Vec<String>,
    active: Option<usize>,
    out: Option<render::Out>,
    sf: f32,
    save: slint::Timer,
}
type Shared = Rc<RefCell<Win>>;
struct App { fonts: render::Fonts, dir: PathBuf, open: std::cell::Cell<usize> }

fn u16_of(s: &str, byte: i32) -> usize { s[..(byte.max(0) as usize).min(s.len())].encode_utf16().count() }
fn byte_of(s: &str, u16: usize) -> i32 {
    let mut n = 0;
    for (i, c) in s.char_indices() { if n >= u16 { return i as i32; } n += c.len_utf16(); }
    s.len() as i32
}
fn rgb(c: [u8; 3]) -> slint::Color { slint::Color::from_rgb_u8(c[0], c[1], c[2]) }
fn mixc(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] { std::array::from_fn(|i| (a[i] as f32 * (1.0 - t) + b[i] as f32 * t) as u8) }
fn dark(c: [u8; 3]) -> bool { (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) < 110.0 }

fn colors(w: &Win, ui: &NoteWindow) {
    let p = w.note.color;
    let ink = if dark(p) { [0xF2, 0xF0, 0xE8] } else { [0x26, 0x26, 0x1F] };
    ui.set_paper(rgb(p));
    ui.set_paper_hi(rgb(mixc(p, if dark(p) { [255, 255, 255] } else { [255, 255, 255] }, if dark(p) { 0.10 } else { 0.55 })));
    ui.set_ink(rgb(ink));
    ui.set_selected(store::PALETTE.iter().position(|c| *c == p).map_or(-1, |i| i as i32));
}

fn refresh(app: &App, sh: &Shared) {
    let mut w = sh.borrow_mut();
    let Some(ui) = w.ui.upgrade() else { return };
    w.sf = ui.window().scale_factor();
    let sf = w.sf;
    let px = w.note.font * sf * 0.95;
    let pad = ui.get_pad();
    let width = ((ui.window().size().width as f32 / sf - 2.0 * pad) * sf).max(40.0) as u32;
    let p = w.note.color;
    let ink = if dark(p) { [0xF2, 0xF0, 0xE8] } else { [0x26, 0x26, 0x1F] };
    let out = render::render(&app.fonts, &w.lines, w.active, &render::Params { width, px, ink, paper: p });
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(out.pixmap.width(), out.pixmap.height());
    buf.make_mut_bytes().copy_from_slice(out.pixmap.data());
    ui.set_page(Image::from_rgba8_premultiplied(buf));
    ui.set_page_h(out.height / sf);
    ui.set_text_px(px / sf);
    ui.set_font_pt(w.note.font.round() as i32);
    ui.set_pinned(w.note.pinned);
    if let Some(a) = w.active {
        let b = out.lines[a];
        ui.set_active_y(b.y / sf);
        ui.set_active_h(b.h / sf);
    }
    ui.set_editing(w.active.is_some());
    w.out = Some(out);
}

fn touch(app: &Rc<App>, sh: &Shared) {
    let s2 = sh.clone();
    let a2 = app.clone();
    let mut w = sh.borrow_mut();
    w.note.text = w.lines.join("\n");
    w.note.dirty = Some(std::time::Instant::now());
    w.save.start(slint::TimerMode::SingleShot, Duration::from_millis(500), move || save(&a2, &s2));
}

fn save(app: &App, sh: &Shared) {
    let mut w = sh.borrow_mut();
    if let Some(ui) = w.ui.upgrade() {
        let s = ui.window().size();
        let sf = ui.window().scale_factor();
        w.note.size = [s.width as f32 / sf, s.height as f32 / sf];
        let p = ui.window().position();
        w.note.pos = Some([p.x as f32 / sf, p.y as f32 / sf]);
    }
    w.note.text = w.lines.join("\n");
    let _ = w.note.save(&app.dir);
}

/// Active la ligne `i`, avec le curseur à `caret` caractères.
fn activate(app: &Rc<App>, sh: &Shared, i: usize, caret: usize) {
    let ui = {
        let mut w = sh.borrow_mut();
        w.active = Some(i);
        let t = w.lines[i].clone();
        let ui = w.ui.upgrade().unwrap();
        ui.set_active_text(t.into());
        ui
    };
    refresh(app, sh);
    ui.invoke_focus_active();
    let w = sh.borrow();
    let l = &w.lines[i];
    let b = l.char_indices().nth(caret).map_or(l.len(), |(b, _)| b) as i32;
    ui.invoke_set_caret(b, b);
}

/// Remplace la ligne active par `new` (peut contenir des \n) ; le curseur arrive en UTF-16 `caret16` dans `new`.
fn replace_active(app: &Rc<App>, sh: &Shared, new: &str, caret16: usize) {
    let (i, col, n_before) = {
        let mut w = sh.borrow_mut();
        let a = w.active.unwrap();
        let parts: Vec<String> = new.split('\n').map(String::from).collect();
        let (mut acc, mut li, mut col) = (0, 0, 0);
        for (k, p) in parts.iter().enumerate() {
            let n = p.encode_utf16().count();
            if caret16 <= acc + n { li = k; col = caret16 - acc; break; }
            acc += n + 1; li = k; col = n;
        }
        let n = parts.len();
        w.lines.splice(a..=a, parts);
        (a + li, col, n)
    };
    let _ = n_before;
    touch(app, sh);
    let t = sh.borrow().lines[i].clone();
    let chars = t.chars().scan(0, |a, c| { let r = *a; *a += c.len_utf16(); Some(r) }).take_while(|&u| u < col).count();
    activate(app, sh, i, chars);
}

fn spawn(app: &Rc<App>, note: store::Note) {
    let ui = NoteWindow::new().unwrap();
    let lines: Vec<String> = if note.text.is_empty() { vec![String::new()] } else { note.text.split('\n').map(String::from).collect() };
    let sh: Shared = Rc::new(RefCell::new(Win { ui: ui.as_weak(), note, lines, active: None, out: None, sf: 1.0, save: slint::Timer::default() }));
    ui.set_palette(ModelRc::new(VecModel::from(store::PALETTE.iter().map(|c| rgb(*c)).collect::<Vec<_>>())));
    {
        let w = sh.borrow();
        colors(&w, &ui);
        ui.window().set_size(slint::LogicalSize::new(w.note.size[0], w.note.size[1]));
        if let Some(p) = w.note.pos { ui.window().set_position(slint::LogicalPosition::new(p[0], p[1])); }
    }
    app.open.set(app.open.get() + 1);

    macro_rules! on { ($ui:ident, $setter:ident, $app:ident, $sh:ident, |$($a:ident),*| $body:block) => {{
        let (a0, s0) = ($app.clone(), $sh.clone());
        $ui.$setter(move |$($a),*| { let $app = &a0; let $sh = &s0; let _ = ($app, $sh); $body });
    }}; }
    on!(ui, on_escape, app, sh, | | { sh.borrow_mut().active = None; refresh(app, sh); });
    on!(ui, on_page_pressed, app, sh, |x, y| {
        let (hit, sf) = { let w = sh.borrow(); (w.out.is_some(), w.sf) };
        if !hit { return; }
        let (px, py) = (x * sf, y * sf);
        let target = {
            let w = sh.borrow();
            let out = w.out.as_ref().unwrap();
            if let Some(c) = out.checks.iter().find(|c| px >= c.x - 4.0 && px <= c.x + c.s + 4.0 && py >= c.y - 4.0 && py <= c.y + c.s + 4.0) { Err((c.line, c.idx16)) }
            else {
                let i = out.lines.iter().position(|b| py >= b.y && py < b.y + b.h + 4.0).unwrap_or(w.lines.len() - 1);
                Ok(i)
            }
        };
        match target {
            Err((line, idx)) => {
                {
                    let mut w = sh.borrow_mut();
                    let mut u: Vec<u16> = w.lines[line].encode_utf16().collect();
                    if idx < u.len() { u[idx] = if u[idx] == b' ' as u16 { b'x' as u16 } else { b' ' as u16 }; }
                    w.lines[line] = String::from_utf16_lossy(&u);
                    if w.active == Some(line) { let t = w.lines[line].clone(); w.ui.upgrade().unwrap().set_active_text(t.into()); }
                }
                touch(app, sh); refresh(app, sh);
            }
            Ok(i) => {
                let c = { let w = sh.borrow(); let pxf = w.note.font * sf * 0.95; render::hit_char(&app.fonts, pxf, px - ui_pad(&w) * sf, &w.lines[i]) };
                activate(app, sh, i, c);
            }
        }
    });
    on!(ui, on_text_edited, app, sh, |t| {
        { let mut w = sh.borrow_mut(); if let Some(a) = w.active { w.lines[a] = t.to_string(); } }
        touch(app, sh); refresh(app, sh);
    });
    on!(ui, on_enter, app, sh, |caret| {
        let (line, c16) = { let w = sh.borrow(); let l = w.lines[w.active.unwrap()].clone(); let c = u16_of(&l, caret); (l, c) }; 
        let edit = md::continue_list(&line, c16).unwrap_or(md::Edit { start: c16, end: c16, insert: "\n".into() });
        let mut u: Vec<u16> = line.encode_utf16().collect();
        u.splice(edit.start..edit.end, edit.insert.encode_utf16());
        replace_active(app, sh, &String::from_utf16_lossy(&u), edit.start + edit.insert.encode_utf16().count());
    });
    on!(ui, on_nav, app, sh, |dir, caret| {
        let (a, n, col) = { let w = sh.borrow(); let a = w.active.unwrap(); (a, w.lines.len(), w.lines[a][..(caret.max(0) as usize).min(w.lines[a].len())].chars().count()) };
        let t = a as i32 + dir;
        if t >= 0 && (t as usize) < n { activate(app, sh, t as usize, col); }
    });
    on!(ui, on_backspace_start, app, sh, | | {
        let a = sh.borrow().active.unwrap();
        if a == 0 { return; }
        let col = { let mut w = sh.borrow_mut(); let cur = w.lines.remove(a); let col = w.lines[a - 1].chars().count(); w.lines[a - 1].push_str(&cur); col };
        touch(app, sh); activate(app, sh, a - 1, col);
    });
    on!(ui, on_delete_end, app, sh, |caret| {
        let a = sh.borrow().active.unwrap();
        { let w = sh.borrow(); if caret as usize != w.lines[a].len() || a + 1 >= w.lines.len() { return; } }
        let col = { let mut w = sh.borrow_mut(); let nx = w.lines.remove(a + 1); let col = w.lines[a].chars().count(); w.lines[a].push_str(&nx); col };
        touch(app, sh); activate(app, sh, a, col);
    });
    on!(ui, on_format, app, sh, |m, an, cu| {
        let line = { let w = sh.borrow(); w.lines[w.active.unwrap()].clone() };
        let (a, b) = (u16_of(&line, an), u16_of(&line, cu));
        let (a, b) = (a.min(b), a.max(b));
        let f = match m.as_str() { "- " => md::Fmt::Prefix("- "), "- [ ] " => md::Fmt::Prefix("- [ ] "), "> " => md::Fmt::Prefix("> "),
            "**" => md::Fmt::Wrap("**"), "*" => md::Fmt::Wrap("*"), "++" => md::Fmt::Wrap("++"), "~~" => md::Fmt::Wrap("~~"), "==" => md::Fmt::Wrap("=="), _ => md::Fmt::Wrap("`") };
        let (edits, (na, nb)) = md::apply_fmt(&line, a, b, f);
        let mut u: Vec<u16> = line.encode_utf16().collect();
        for e in &edits { u.splice(e.start..e.end, e.insert.encode_utf16()); }
        let new = String::from_utf16_lossy(&u);
        let (ba, bb) = (byte_of(&new, na), byte_of(&new, nb));
        { let mut w = sh.borrow_mut(); let i = w.active.unwrap(); w.lines[i] = new.clone(); w.ui.upgrade().unwrap().set_active_text(new.into()); }
        touch(app, sh); refresh(app, sh);
        sh.borrow().ui.upgrade().unwrap().invoke_set_caret(ba, bb);
    });
    on!(ui, on_pick_color, app, sh, |i| {
        { let mut w = sh.borrow_mut(); w.note.color = store::PALETTE[i as usize]; let ui = w.ui.upgrade().unwrap(); colors(&w, &ui); }
        touch(app, sh); refresh(app, sh);
    });
    on!(ui, on_font_delta, app, sh, |d| {
        { let mut w = sh.borrow_mut(); w.note.font = (w.note.font + d as f32).clamp(10.0, 32.0); }
        touch(app, sh); refresh(app, sh);
    });
    on!(ui, on_toggle_pin, app, sh, | | {
        let ui = { let mut w = sh.borrow_mut(); w.note.pinned = !w.note.pinned; w.ui.upgrade().unwrap() };
        let pin = sh.borrow().note.pinned;
        ui.window().with_winit_window(|w| w.set_window_level(if pin { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal }));
        touch(app, sh); refresh(app, sh);
    });
    on!(ui, on_new_note, app, sh, | | {
        let c = sh.borrow().note.color;
        let p = sh.borrow().note.pos.map(|p| [p[0] + 40.0, p[1] + 40.0]);
        let mut n = store::Note::new("", c, p);
        let _ = n.save(&app.dir);
        spawn(app, n);
    });
    on!(ui, on_close_note, app, sh, | | {
        sh.borrow_mut().note.open = false;
        save(app, sh);
        if let Some(ui) = sh.borrow().ui.upgrade() { let _ = ui.hide(); }
        app.open.set(app.open.get() - 1);
        if app.open.get() == 0 { let _ = slint::quit_event_loop(); }
    });
    on!(ui, on_drag, app, sh, | | {
        if let Some(ui) = sh.borrow().ui.upgrade() { ui.window().with_winit_window(|w| { let _ = w.drag_window(); }); }
    });
    on!(ui, on_resize, app, sh, |d| {
        use winit::window::ResizeDirection as R;
        let dir = [R::West, R::East, R::South, R::SouthEast][d as usize];
        if let Some(ui) = sh.borrow().ui.upgrade() { ui.window().with_winit_window(|w| { let _ = w.drag_resize_window(dir); }); }
    });
    on!(ui, on_resized, app, sh, |wd| {
        let _ = wd;
        refresh(app, sh);
    });

    ui.show().unwrap();
    #[cfg(windows)]
    ui.window().with_winit_window(|w| { use winit::platform::windows::{WindowExtWindows, CornerPreference}; w.set_undecorated_shadow(true); w.set_corner_preference(CornerPreference::Round); });
    refresh(app, &sh);
    // La fenêtre vit tant que son état est référencé par ses callbacks : on garde un lien fort dans une liste globale.
    KEEP.with(|k| k.borrow_mut().push(sh));
}

fn ui_pad(w: &Win) -> f32 { w.ui.upgrade().map_or(14.0, |u| u.get_pad()) }
thread_local! { static KEEP: RefCell<Vec<Shared>> = RefCell::new(vec![]); }

fn main() {
    let dir = store::notes_dir();
    let app = Rc::new(App { fonts: render::Fonts::load(), dir: dir.clone(), open: Default::default() });
    let mut notes: Vec<store::Note> = store::load_dir(&dir).into_iter().filter(|n| n.open).collect();
    if notes.is_empty() { let mut n = store::Note::new("# Bienvenue\n\nÉcris **ici**.", store::PALETTE[0], None); let _ = n.save(&dir); notes.push(n); }
    for n in notes { spawn(&app, n); }
    slint::run_event_loop_until_quit().unwrap();
}
