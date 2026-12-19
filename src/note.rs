//! Vue d'une note : relie le tampon (`editor`), la mise en page (`text`) et la fenêtre Slint.
use crate::editor::{Doc, Kind, Pos};
use crate::md::{self, PrefixKind};
use crate::text::{self, Canvas, LineLayout, LineSel, Rect, Rgb, Theme};
use crate::{Hot, NoteWindow, Tile, app, store};
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Hauteur du bandeau (pixels logiques) ; en pixels physiques elle est arrondie, voir `refresh_inner`.
const HEADER: f32 = 34.0;
/// Marges du texte (pixels logiques).
const PAD_X: f32 = 16.0;
const PAD_TOP: f32 = 8.0;
const PAD_BOTTOM: f32 = 18.0;

/// Ce que la vue demande à l'application, une fois ses emprunts relâchés.
pub enum Act { Context(f32, f32), FormatMenu, MoreMenu, New, Close, Trash, Manager, Open(String), Recolor }

#[derive(Clone, Copy)]
enum Drag { Char, Word(Pos, Pos), Line(usize) }

enum HotKind { Check(usize), Link(String) }

pub struct NoteView {
    pub note: store::Note,
    /// Le thème de Windows est sombre (pour la couleur « Système »).
    pub os_dark: bool,
    pub ui: Option<NoteWindow>,
    pub doc: Doc,
    me: Weak<RefCell<NoteView>>,
    cache: HashMap<u64, Rc<LineLayout>>,
    cache_key: u64,
    lines: Vec<Rc<LineLayout>>,
    tops: Vec<f32>,
    total: f32,
    theme: Theme,
    sf: f32,
    w: u32,
    h: u32,
    scroll: f32,
    pub focused: bool,
    goal_x: Option<f32>,
    upstream: bool,
    drag: Option<Drag>,
    drag_at: (f32, f32),
    clicks: (Instant, f32, f32, u32),
    /// Images des lignes visibles, par contenu : une frappe ne redessine que sa ligne, un défilement aucune.
    tiles: HashMap<u64, slint::Image>,
    /// Clé et position de chaque rangée du modèle `tiles_model`, pour ne toucher que celles qui changent.
    tile_rows: Vec<(u64, f32, f32)>,
    tiles_model: Rc<VecModel<Tile>>,
    hots: Vec<HotKind>,
    hots_model: Rc<VecModel<Hot>>,
    sel_bar: bool,
    /// Dernière zone de saisie communiquée à la méthode de saisie (IME) : on ne la renvoie que si elle change.
    #[cfg_attr(not(windows), allow(dead_code))]
    ime_area: (i32, i32, u32),
    blink: Timer,
    blinks: u32,
    save_timer: Timer,
    scroll_timer: Timer,
    autoscroll: Timer,
    saved_rev: u64,
}

pub fn accent_of(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    if dark(c) || mx - mn < 0.08 { return if dark(c) { [0x0a, 0x84, 0xff] } else { [0x00, 0x7a, 0xff] }; }
    let d = mx - mn;
    let h = if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 } * 60.0;
    let _ = l;
    hsl(h, 0.92, if (40.0..75.0).contains(&h) { 0.36 } else { 0.44 })
}

fn hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

pub fn dark(c: Rgb) -> bool { (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) < 128.0 }
pub fn ink_of(c: Rgb) -> Rgb { if dark(c) { [0xf5, 0xf5, 0xf7] } else { [0x1d, 0x1d, 0x1f] } }
/// Teinte (degrés), saturation et luminosité (0 à 1) d'une couleur.
pub fn rgb_to_hsv(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|x| x as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 { 0.0 } else if max == r { 60.0 * (((g - b) / d) % 6.0) } else if max == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    (if h < 0.0 { h + 360.0 } else { h }, if max == 0.0 { 0.0 } else { d / max }, max)
}
pub fn color(c: Rgb) -> slint::Color { slint::Color::from_rgb_u8(c[0], c[1], c[2]) }
#[cfg_attr(not(windows), allow(dead_code))]
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb { std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8) }
/// Liseré de la fenêtre (Windows 11) : papier légèrement assombri.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn border_of(c: Rgb) -> Rgb { if dark(c) { mix(c, [255; 3], 0.12) } else { mix(c, [0; 3], 0.16) } }

fn theme_of(note: &store::Note, os_dark: bool, sf: f32) -> Theme {
    let c = note.paper(os_dark);
    let d = dark(c);
    let hue_yellow = !d && c[0] > 200 && c[1] > 190 && c[2] < 200 && c[0] >= c[2];
    Theme {
        px: (note.font * 0.94 * sf).round(),
        ink: ink_of(c),
        paper: c,
        accent: accent_of(c),
        link: if d { [0x64, 0xb5, 0xff] } else { [0x0a, 0x5c, 0xd0] },
        mark: if d { [0xff, 0xd6, 0x0a] } else if hue_yellow { [0xff, 0xb3, 0x40] } else { [0xff, 0xe0, 0x5c] },
        dark: d,
    }
}

fn hash<T: Hash>(t: &T) -> u64 { let mut h = DefaultHasher::new(); t.hash(&mut h); h.finish() }

/// Exécute `f` sur la vue si elle existe encore et n'est pas déjà empruntée.
pub fn with<R>(w: &Weak<RefCell<NoteView>>, f: impl FnOnce(&mut NoteView) -> R) -> Option<R> {
    let rc = w.upgrade()?;
    let mut v = rc.try_borrow_mut().ok()?;
    Some(f(&mut v))
}

impl NoteView {
    pub fn new(note: store::Note) -> Rc<RefCell<Self>> {
        let doc = Doc::new(&note.text);
        let theme = theme_of(&note, false, 1.0);
        Rc::new_cyclic(|me| RefCell::new(NoteView {
            note, os_dark: false, ui: None, doc, me: me.clone(), cache: HashMap::new(), cache_key: 0, lines: vec![], tops: vec![], total: 0.0, theme,
            sf: 1.0, w: 0, h: 0, scroll: 0.0, focused: false, goal_x: None, upstream: false, drag: None, drag_at: (0.0, 0.0),
            clicks: (Instant::now() - Duration::from_secs(5), 0.0, 0.0, 0), tiles: HashMap::new(), tile_rows: vec![], tiles_model: Rc::new(VecModel::default()), hots: vec![],
            hots_model: Rc::new(VecModel::default()), sel_bar: false, ime_area: (0, 0, 0), blink: Timer::default(), blinks: 0,
            save_timer: Timer::default(), scroll_timer: Timer::default(), autoscroll: Timer::default(), saved_rev: 0,
        }))
    }

    pub fn me(&self) -> Weak<RefCell<NoteView>> { self.me.clone() }
    pub fn ui(&self) -> Option<NoteWindow> { self.ui.as_ref().map(|u| u.clone_strong()) }
    pub fn hots_model(&self) -> ModelRc<Hot> { ModelRc::from(self.hots_model.clone()) }
    pub fn tiles_model(&self) -> ModelRc<Tile> { ModelRc::from(self.tiles_model.clone()) }

    /// Couleur du papier (la couleur « Système » suit le thème de Windows).
    pub fn paper(&self) -> Rgb { self.note.paper(self.os_dark) }

    /// Pastille du menu : 0 à 5 palette, 6 « Système », 7 couleur personnalisée.
    pub fn palette_index(&self) -> i32 {
        if self.note.system { return 6; }
        store::PALETTE.iter().position(|p| *p == self.note.color).map_or(7, |i| i as i32)
    }

    /// Le thème de Windows a changé (ou vient d'être lu) : la couleur « Système » doit suivre.
    pub fn set_os_dark(&mut self, dark: bool) {
        if self.os_dark == dark { return; }
        self.os_dark = dark;
        if self.note.system { self.recolor(); }
    }

    /// Applique la couleur de la note : fenêtre, rendu du texte et liseré.
    fn recolor(&mut self) {
        self.apply_colors();
        self.tiles.clear();
        self.refresh(false);
        #[cfg(windows)]
        if let Some(ui) = &self.ui {
            use slint::winit_030::WinitWindowAccessor;
            ui.window().with_winit_window(|w| crate::win::set_border(w, border_of(self.paper())));
        }
    }

    /// Couleurs de la fenêtre selon la couleur de la note.
    pub fn apply_colors(&self) {
        let Some(ui) = &self.ui else { return };
        let c = self.paper();
        ui.set_paper(color(c));
        ui.set_ink(color(ink_of(c)));
        ui.set_accent(color(accent_of(c)));
        ui.set_dark_paper(dark(c));
        ui.set_pinned(self.note.pinned);
        ui.set_title_text(self.note.title.as_str().into());
        ui.set_palette_index(self.palette_index());
    }

    // ---------- Mise en page et rendu ----------

    /// Recalcule la mise en page, ajuste le défilement et redessine si nécessaire.
    pub fn refresh(&mut self, follow_caret: bool) {
        let t0 = Instant::now();
        self.refresh_inner(follow_caret);
        if profiling() { eprintln!("refresh {:?}", t0.elapsed()); }
    }

    fn refresh_inner(&mut self, follow_caret: bool) {
        let Some(ui) = self.ui() else { return };
        let win = ui.window();
        self.sf = win.scale_factor();
        let sf = self.sf;
        let size = win.size();
        // Le bandeau fait un nombre entier de pixels physiques : sans cela, à 125 % ou 175 % d'échelle, l'image du texte
        // tombe sur une demi-pixel, Slint l'étire d'un pixel et les lettres paraissent crénelées.
        let header = (HEADER * sf).round();
        ui.set_header_h(header / sf);
        self.w = size.width.max(1);
        self.h = (size.height as f32 - header).max(1.0) as u32;
        let (pad_x, pad_top, pad_bot) = ((PAD_X * sf).round(), (PAD_TOP * sf).round(), (PAD_BOTTOM * sf).round());
        let width = (self.w as f32 - 2.0 * pad_x).max(20.0);
        self.theme = theme_of(&self.note, self.os_dark, sf);
        let gkey = hash(&(self.w, (self.theme.px * 8.0) as u32, self.theme.paper));
        if gkey != self.cache_key { self.cache.clear(); self.cache_key = gkey; }

        // Lignes révélées (marqueurs visibles) : celles de la sélection, quand la note a le focus.
        let (sa, sb) = self.doc.sel();
        let fences = md::fences(&self.doc.lines);
        let fonts = app().fonts.clone();
        let mut fonts = fonts.borrow_mut();
        let mut new_cache = HashMap::with_capacity(self.doc.lines.len());
        let mut lines = Vec::with_capacity(self.doc.lines.len());
        let mut tops = Vec::with_capacity(self.doc.lines.len());
        let mut y = pad_top;
        let cursor_block = fences.get(self.doc.caret.line).copied().flatten().filter(|_| self.focused).map(|c| c.block);
        for (i, l) in self.doc.lines.iter().enumerate() {
            let code = fences[i];
            let reveal = self.focused && i >= sa.line && i <= sb.line || code.is_some_and(|c| Some(c.block) == cursor_block);
            let pe = md::prefix(l);
            let in_prefix = |p: Pos| p.line == i && p.col < pe.end && matches!(pe.kind, PrefixKind::Bullet | PrefixKind::Task(_) | PrefixKind::Quote(_));
            let reveal_prefix = self.focused && (in_prefix(self.doc.caret) || in_prefix(self.doc.anchor));
            // L'identifiant de ligne change à chaque modification de son texte : inutile de hacher le texte lui-même.
            let key = hash(&(self.doc.ids[i], code.map(|c| (c.fence, c.first, c.last)), reveal, reveal_prefix, i == 0));
            let lay = new_cache.get(&key).cloned().or_else(|| self.cache.remove(&key)).unwrap_or_else(|| {
                let m = md::parse(l, code, reveal, reveal_prefix);
                Rc::new(text::layout(&mut fonts, l, &m, &self.theme, width, i == 0))
            });
            new_cache.insert(key, lay.clone());
            tops.push(y);
            y += lay.h;
            lines.push(lay);
        }
        self.cache = new_cache;
        self.lines = lines;
        self.tops = tops;
        self.total = y + pad_bot;

        // Défilement : garder le curseur visible.
        let (cx, cy, ch) = self.caret_px();
        let view = self.h as f32;
        if follow_caret {
            let m = (8.0 * sf).min(view / 4.0);
            if cy - m < self.scroll { self.scroll = cy - m; }
            if cy + ch + m > self.scroll + view { self.scroll = cy + ch + m - view; }
        }
        self.scroll = self.scroll.clamp(0.0, (self.total - view).max(0.0)).round();

        // Rendu (seulement si quelque chose de visible a changé).
        let first = self.tops.partition_point(|t| *t < self.scroll).saturating_sub(1);
        let last = self.tops.partition_point(|t| *t < self.scroll + view);
        let sel_col = if self.focused { (self.theme.accent, if self.theme.dark { 0.45 } else { 0.26 }) } else { (self.theme.ink, 0.10) };
        let mut hots = vec![];
        let mut hk = vec![];
        let mut rows = Vec::with_capacity(last - first);
        let mut kept = HashMap::with_capacity(last - first);
        for i in first..last {
            let l = &self.lines[i];
            let sel = (self.doc.has_sel() && i >= sa.line && i <= sb.line).then(|| {
                let a = if i == sa.line { sa.col } else { 0 };
                let b = if i == sb.line { sb.col } else { self.doc.lines[i].len() };
                (LineSel { a, b, nl: i < sb.line }, sel_col.0, sel_col.1)
            });
            // Bande de pixels entiers de la ligne ; une ligne plus haute que deux vues n'est dessinée que sur sa partie visible.
            let (top, bot) = (self.tops[i].round(), (self.tops[i] + l.h).round());
            let (y0, y1) = if bot - top > 2.0 * view { (top.max(self.scroll), bot.min(self.scroll + view)) } else { (top, bot) };
            let th_px = (y1 - y0).max(1.0) as u32;
            let oy = self.tops[i] - y0;
            let key = hash(&(Rc::as_ptr(l) as usize, sel.map(|(s, ..)| (s.a, s.b, s.nl)), self.focused, oy.to_bits(), th_px, self.w, self.cache_key));
            let img = kept.get(&key).cloned().or_else(|| self.tiles.remove(&key)).unwrap_or_else(|| {
                let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(self.w, th_px);
                let mut cv = Canvas { w: self.w as usize, h: th_px as usize, data: buf.make_mut_bytes() };
                cv.clear(self.theme.paper);
                text::draw(&mut fonts, &mut cv, l, pad_x, oy, &self.theme, sel, (0, th_px as i32));
                slint::Image::from_rgb8(buf)
            });
            kept.insert(key, img.clone());
            rows.push((key, y0 - self.scroll, th_px as f32, img));

            let oy = self.tops[i] - self.scroll;
            let to_hot = |r: Rect, kind: i32, id: i32, grow: f32| Hot {
                x: (pad_x + r.x - grow) / sf, y: (oy + r.y - grow) / sf, w: (r.w + 2.0 * grow) / sf, h: (r.h + 2.0 * grow) / sf, kind, id,
            };
            if let Some(c) = l.check {
                hots.push(to_hot(c, 0, hk.len() as i32, 4.0 * sf));
                hk.push(HotKind::Check(i));
            }
            let revealed = self.focused && i >= sa.line && i <= sb.line;
            if !revealed {
                for (r, url) in &l.links {
                    hots.push(to_hot(*r, 1, hk.len() as i32, 0.0));
                    hk.push(HotKind::Link(url.clone()));
                }
            }
        }
        drop(fonts);
        self.tiles = kept;
        // Seules les rangées dont l'image ou la place a changé sont transmises : Slint ne repeint que celles-là.
        for (n, (key, y, h, img)) in rows.into_iter().enumerate() {
            let tile = || Tile { y: y / sf, h: h / sf, img: img.clone() };
            if n >= self.tile_rows.len() {
                self.tiles_model.push(tile());
                self.tile_rows.push((key, y, h));
            } else if self.tile_rows[n] != (key, y, h) {
                self.tiles_model.set_row_data(n, tile());
                self.tile_rows[n] = (key, y, h);
            }
        }
        let n = last - first;
        while self.tile_rows.len() > n {
            self.tile_rows.pop();
            self.tiles_model.remove(self.tile_rows.len());
        }
        self.hots = hk;
        let same = self.hots_model.row_count() == hots.len() && self.hots_model.iter().zip(&hots).all(|(a, b)| a == *b);
        if !same { self.hots_model.set_vec(hots); }

        // Propriétés légères (curseur, défilement, barre de format).
        ui.set_caret_x((cx + pad_x).round() / sf);
        ui.set_caret_y((cy - self.scroll).round() / sf);
        ui.set_caret_h(ch.round() / sf);
        ui.set_caret_shown(self.focused && !self.doc.has_sel());
        ui.set_active(self.focused);
        ui.set_has_selection(self.doc.has_sel());
        ui.set_can_undo(self.doc.can_undo());
        ui.set_can_redo(self.doc.can_redo());
        let max = (self.total - view).max(0.0);
        ui.set_scroll_size(if self.total > 0.0 { (view / self.total).min(1.0) } else { 1.0 });
        ui.set_scroll_pos(if max > 0.0 { self.scroll / max } else { 0.0 });
        ui.set_at_top(self.scroll < 0.5);
        ui.set_empty(self.doc.lines.len() == 1 && self.doc.lines[0].is_empty());
        ui.set_text_px(self.theme.px / sf);
        if self.sel_bar {
            // Au-dessus de la sélection, ou du curseur quand rien n'est sélectionné.
            let (s, e) = self.doc.sel();
            let (x, y, _) = if self.doc.has_sel() { self.pos_px(s, false) } else { self.caret_px() };
            let mid = if self.doc.has_sel() && s.line == e.line { (x + self.pos_px(e, true).0) / 2.0 } else { x };
            ui.set_sel_bar_x((mid + pad_x) / sf);
            ui.set_sel_bar_y((y - self.scroll) / sf + ui.get_header_h());
        }
        ui.set_sel_bar(self.sel_bar);
        #[cfg(windows)]
        {
            // Chaque envoi coûte un aller-retour avec le service de saisie de Windows : seulement si la zone a bougé.
            use slint::winit_030::WinitWindowAccessor;
            let area = ((cx + pad_x) as i32, (cy - self.scroll + header) as i32, ch as u32);
            if self.focused && area != self.ime_area {
                self.ime_area = area;
                win.with_winit_window(|w| w.set_ime_cursor_area(slint::winit_030::winit::dpi::PhysicalPosition::new(area.0, area.1), slint::winit_030::winit::dpi::PhysicalSize::new(2, area.2)));
            }
        }
    }

    /// Position (x, y du haut de ligne affichée, hauteur) d'une position du texte, en pixels physiques du document.
    fn pos_px(&self, p: Pos, upstream: bool) -> (f32, f32, f32) {
        let Some(l) = self.lines.get(p.line) else { return (0.0, 0.0, 20.0) };
        let (x, row) = l.caret(p.col, upstream);
        let r = l.rows[row.min(l.rows.len() - 1)];
        (x, self.tops[p.line] + r.y, r.h)
    }
    fn caret_px(&self) -> (f32, f32, f32) { self.pos_px(self.doc.caret, self.upstream) }

    /// Position du texte sous le point (x, y) logique relatif à la zone de texte.
    fn hit(&self, x: f32, y: f32) -> (Pos, bool) {
        let sf = self.sf;
        let (px, py) = (x * sf - (PAD_X * sf).round(), y * sf + self.scroll);
        if self.lines.is_empty() { return (Pos::default(), false); }
        if py < self.tops[0] { return (Pos::default(), false); }
        let i = self.tops.partition_point(|t| *t <= py).saturating_sub(1);
        let l = &self.lines[i];
        if i + 1 == self.lines.len() && py > self.tops[i] + l.h { return (Pos::new(i, self.doc.lines[i].len()), false); }
        let (b, eol) = l.hit(px, py - self.tops[i]);
        (Pos::new(i, b), eol)
    }

    // ---------- Minuteries ----------

    fn restart_blink(&mut self) {
        let Some(ui) = &self.ui else { return };
        ui.set_caret_on(true);
        self.blinks = 0;
        let w = self.me();
        self.blink.start(TimerMode::Repeated, Duration::from_millis(530), move || {
            with(&w, |v| {
                v.blinks += 1;
                let Some(ui) = &v.ui else { return };
                // Après quelques secondes sans action, le curseur reste fixe : plus aucun réveil.
                if v.blinks >= 16 || !v.focused { ui.set_caret_on(true); v.blink.stop(); } else { ui.set_caret_on(v.blinks % 2 == 0); }
            });
        });
    }

    /// Sauvegarde différée (le disque n'est touché qu'après une courte pause).
    pub fn schedule_save(&mut self) {
        let w = self.me();
        self.save_timer.start(TimerMode::SingleShot, Duration::from_millis(600), move || {
            with(&w, |v| v.save_later());
            app().refresh_manager();
        });
    }

    pub fn save(&mut self) {
        self.note.text = self.doc.text();
        if let Some(ui) = &self.ui { ui.set_text_value(self.note.text.as_str().into()); }
        self.saved_rev = self.doc.rev;
        let _ = self.note.save(&app().dir.borrow());
    }

    /// Enregistrement après une pause de frappe : le fichier est écrit par un fil d'arrière-plan.
    fn save_later(&mut self) {
        if self.doc.rev != self.saved_rev {
            self.note.text = self.doc.text();
            self.saved_rev = self.doc.rev;
            if let Some(ui) = &self.ui { ui.set_text_value(self.note.text.as_str().into()); }
        }
        self.note.save_later(&app().dir.borrow());
    }

    fn after_edit(&mut self, rev: u64) {
        if self.doc.rev != rev { self.schedule_save(); }
    }

    // ---------- Événements ----------

    pub fn set_focused(&mut self, f: bool) {
        if profiling() { eprintln!("focused {f}"); }
        if self.focused == f { return; }
        self.focused = f;
        if !f { self.sel_bar = false; self.drag = None; self.autoscroll.stop(); }
        self.refresh(false);
        if f { self.restart_blink(); }
    }

    pub fn geometry_changed(&mut self) {
        self.refresh(false);
        if let Some(ui) = &self.ui {
            let s = ui.window().size().to_logical(ui.window().scale_factor());
            if (s.width - self.note.size[0]).abs() > 0.5 || (s.height - self.note.size[1]).abs() > 0.5 {
                self.note.size = [s.width, s.height];
                self.schedule_save();
            }
        }
    }

    pub fn moved(&mut self, x: f32, y: f32) {
        let p = Some([x.round(), y.round()]);
        if self.note.pos != p { self.note.pos = p; self.schedule_save(); }
    }

    pub fn scrolled(&mut self, dy: f32) {
        let before = self.scroll;
        self.scroll -= dy * self.sf;
        self.refresh(false);
        if self.scroll != before { self.flash_scrollbar(); }
        if self.drag.is_some() { let (x, y) = self.drag_at; self.pointer_move(x, y); }
    }

    pub fn scroll_to(&mut self, f: f32) {
        self.scroll = f.clamp(0.0, 1.0) * (self.total - self.h as f32).max(0.0);
        self.refresh(false);
        self.flash_scrollbar();
    }

    fn flash_scrollbar(&mut self) {
        let Some(ui) = &self.ui else { return };
        ui.set_scroll_active(true);
        let w = self.me();
        self.scroll_timer.start(TimerMode::SingleShot, Duration::from_millis(900), move || {
            with(&w, |v| if let Some(ui) = &v.ui { ui.set_scroll_active(false) });
        });
    }

    pub fn pointer(&mut self, kind: i32, x: f32, y: f32, shift: bool, _ctrl: bool, right: bool) -> Option<Act> {
        if profiling() && kind != 2 { eprintln!("pointer {kind} {x:.0},{y:.0} right={right}"); }
        match kind {
            0 => {
                self.focused = true;
                let (p, eol) = self.hit(x, y);
                if right {
                    let (a, b) = self.doc.sel();
                    if !(self.doc.has_sel() && p >= a && p <= b) { self.doc.set_caret(p, false); self.upstream = eol; }
                    self.sel_bar = false;
                    self.refresh(false);
                    return Some(Act::Context(x, y));
                }
                let now = Instant::now();
                let (t, lx, ly, n) = self.clicks;
                let n = if now.duration_since(t) < Duration::from_millis(450) && (x - lx).abs() < 5.0 && (y - ly).abs() < 5.0 { n % 3 + 1 } else { 1 };
                self.clicks = (now, x, y, n);
                self.goal_x = None;
                self.sel_bar = false;
                self.upstream = eol;
                if shift && n == 1 {
                    self.doc.set_caret(p, true);
                    self.drag = Some(Drag::Char);
                } else {
                    match n {
                        2 => { let (a, b) = self.doc.word_at(p); self.doc.select(a, b); self.drag = Some(Drag::Word(a, b)); self.upstream = false; }
                        3 => { self.select_line(p.line, p.line); self.drag = Some(Drag::Line(p.line)); }
                        _ => { self.doc.set_caret(p, false); self.drag = Some(Drag::Char); }
                    }
                }
                self.drag_at = (x, y);
                self.refresh(false);
                self.restart_blink();
                None
            }
            1 => { self.pointer_move(x, y); None }
            _ => {
                self.drag = None;
                self.autoscroll.stop();
                if self.doc.has_sel() { self.sel_bar = true; self.refresh(false); }
                None
            }
        }
    }

    fn select_line(&mut self, a: usize, b: usize) {
        let (a, b) = (a.min(b), a.max(b));
        let end = if b + 1 < self.doc.lines.len() { Pos::new(b + 1, 0) } else { Pos::new(b, self.doc.lines[b].len()) };
        self.doc.select(Pos::new(a, 0), end);
    }

    fn pointer_move(&mut self, x: f32, y: f32) {
        let Some(d) = self.drag else { return };
        self.drag_at = (x, y);
        let (p, eol) = self.hit(x, y);
        match d {
            Drag::Char => { self.doc.set_caret(p, true); self.upstream = eol; }
            Drag::Word(a, b) => {
                let (wa, wb) = self.doc.word_at(p);
                if p < a { self.doc.select(b, wa) } else { self.doc.select(a, wb.max(b)) }
            }
            Drag::Line(l) => {
                if p.line < l { let e = self.doc.line_end_pos(l); self.doc.select(e, Pos::new(p.line, 0)); } else { self.select_line(l, p.line); }
            }
        }
        // Défilement automatique quand on sélectionne au-delà des bords.
        let view = self.h as f32 / self.sf;
        let out = if y < 0.0 { y } else if y > view { y - view } else { 0.0 };
        if out != 0.0 {
            self.scroll += out.clamp(-40.0, 40.0) * self.sf * 0.5;
            let w = self.me();
            if !self.autoscroll.running() {
                self.autoscroll.start(TimerMode::Repeated, Duration::from_millis(30), move || {
                    with(&w, |v| { let (x, y) = v.drag_at; v.pointer_move(x, y); });
                });
            }
        } else {
            self.autoscroll.stop();
        }
        self.refresh(out == 0.0);
    }

    pub fn hot_clicked(&mut self, i: usize) -> Option<Act> {
        match self.hots.get(i)? {
            HotKind::Check(line) => {
                let line = *line;
                let rev = self.doc.rev;
                self.toggle_task(line);
                self.focused = true;
                self.refresh(false);
                self.after_edit(rev);
                None
            }
            HotKind::Link(url) => Some(Act::Open(url.clone())),
        }
    }

    fn toggle_task(&mut self, line: usize) {
        let l = &self.doc.lines[line];
        let p = md::prefix(l);
        if let PrefixKind::Task(done) = p.kind {
            let at = Pos::new(line, p.indent + 3);
            let (c, a) = (self.doc.caret, self.doc.anchor);
            self.doc.replace(at, Pos::new(line, at.col + 1), if done { " " } else { "x" }, Kind::Other);
            (self.doc.caret, self.doc.anchor) = (c, a);
        }
    }

    pub fn ime_commit(&mut self, t: &str) {
        let rev = self.doc.rev;
        self.doc.insert(t, Kind::Typing);
        self.after_key(rev);
    }

    fn after_key(&mut self, rev: u64) {
        self.sel_bar = false;
        self.refresh(true);
        self.restart_blink();
        self.after_edit(rev);
    }

    // ---------- Clavier ----------

    pub fn key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> (bool, Option<Act>) {
        if profiling() { eprintln!("key {text:?} ctrl={ctrl} shift={shift} alt={alt}"); }
        let Some(c) = text.chars().next() else { return (false, None) };
        let rev = self.doc.rev;
        let k = |key: Key| c == char::from(key);
        let mut act = None;
        let mut keep_goal = false;
        let shortcut = ctrl && !alt;
        let low = text.to_lowercase();

        if alt && !ctrl && (k(Key::UpArrow) || k(Key::DownArrow)) {
            // Comme VS Code : Alt+↑/↓ déplace les lignes, Alt+Maj+↑/↓ les duplique.
            let (a, b) = self.doc.sel();
            let last = if b.line > a.line && b.col == 0 { b.line - 1 } else { b.line };
            if !self.doc.move_lines(a.line, last, if k(Key::UpArrow) { -1 } else { 1 }, shift) { return (true, None); }
        } else if k(Key::LeftArrow) || k(Key::RightArrow) {
            let left = k(Key::LeftArrow);
            if self.doc.has_sel() && !shift {
                let (a, b) = self.doc.sel();
                self.doc.set_caret(if left { a } else { b }, false);
            } else {
                let p = self.doc.caret;
                let t = match (left, ctrl) { (true, false) => self.doc.prev_char(p), (true, true) => self.doc.prev_word(p), (false, false) => self.doc.next_char(p), (false, true) => self.doc.next_word(p) };
                self.doc.set_caret(t, shift);
            }
            self.upstream = false;
        } else if k(Key::UpArrow) || k(Key::DownArrow) {
            self.vertical(if k(Key::UpArrow) { -1 } else { 1 }, shift);
            keep_goal = true;
        } else if k(Key::PageUp) || k(Key::PageDown) {
            let rows = ((self.h as f32 / (self.theme.px * text::LH)).floor() as i32 - 1).max(1);
            let dir = if k(Key::PageUp) { -1 } else { 1 };
            let before = self.caret_px().1;
            for _ in 0..rows { self.vertical(dir, shift); }
            self.refresh(false);
            self.scroll += self.caret_px().1 - before;
            keep_goal = true;
        } else if k(Key::Home) || k(Key::End) {
            let home = k(Key::Home);
            if ctrl {
                self.doc.set_caret(if home { Pos::default() } else { self.doc.last() }, shift);
                self.upstream = false;
            } else {
                let p = self.doc.caret;
                let l = &self.lines[p.line];
                let row = l.caret(p.col, self.upstream).1;
                let (rb, re) = l.row_bounds(row);
                if home {
                    // Début intelligent : d'abord après la puce ou la case, puis tout au début.
                    let pe = md::prefix(&self.doc.lines[p.line]).end;
                    let t = if row == 0 && pe > 0 { if p.col == pe { 0 } else { pe } } else { rb };
                    self.doc.set_caret(Pos::new(p.line, t), shift);
                    self.upstream = false;
                } else {
                    self.doc.set_caret(Pos::new(p.line, re), shift);
                    self.upstream = row + 1 < l.rows.len();
                }
            }
        } else if k(Key::Backspace) {
            if self.doc.has_sel() { self.doc.insert("", Kind::Other); }
            else if ctrl { let p = self.doc.prev_word(self.doc.caret); self.doc.replace(p, self.doc.caret, "", Kind::Other); }
            else {
                let p = self.doc.caret;
                let pre = md::prefix(&self.doc.lines[p.line]);
                if pre.end > 0 && p.col == pre.end && matches!(pre.kind, PrefixKind::Bullet | PrefixKind::Task(_) | PrefixKind::Quote(_) | PrefixKind::Ordered) {
                    // Retour arrière au début d'un élément : désindenter, puis retirer la puce.
                    let n = md::outdent_len(&self.doc.lines[p.line]);
                    if pre.indent > 0 && n > 0 { self.doc.replace(Pos::new(p.line, 0), Pos::new(p.line, n), "", Kind::Other); }
                    else { self.doc.replace(Pos::new(p.line, pre.indent), p, "", Kind::Other); }
                } else {
                    let a = self.doc.prev_char(p);
                    self.doc.replace(a, p, "", Kind::Backspace);
                }
            }
        } else if k(Key::Delete) && !shift {
            if self.doc.has_sel() { self.doc.insert("", Kind::Other); }
            else {
                let p = self.doc.caret;
                let b = if ctrl { self.doc.next_word(p) } else { self.doc.next_char(p) };
                self.doc.replace(p, b, "", Kind::Delete);
            }
        } else if k(Key::Return) {
            if ctrl { self.cmd_lines("task-toggle"); }
            else if shift { self.doc.insert("\n", Kind::Other); }
            else { self.enter(); }
        } else if k(Key::Tab) || k(Key::Backtab) {
            let (a, b) = self.doc.sel();
            let back = shift || k(Key::Backtab);
            if a.line != b.line || md::is_list(&self.doc.lines[a.line]) || back { self.indent(back); }
            else { self.doc.insert("\t", Kind::Typing); }
        } else if k(Key::Escape) {
            if !self.doc.has_sel() && !self.sel_bar { return (false, None); }
            let c = self.doc.caret;
            self.doc.set_caret(c, false);
        } else if k(Key::Insert) && (ctrl || shift) {
            if ctrl { self.copy(); } else { self.paste(); }
        } else if k(Key::Delete) && shift {
            self.cut();
        } else if shortcut {
            match low.as_str() {
                "a" => self.doc.select_all(),
                "c" => self.copy(),
                "x" if !shift => self.cut(),
                "v" => self.paste(),
                "z" if shift => { self.doc.redo(); }
                "z" => { self.doc.undo(); }
                "y" => { self.doc.redo(); }
                "b" => self.wrap("**"),
                "i" => self.wrap("*"),
                "u" => self.wrap("++"),
                "e" => self.wrap("`"),
                "x" => self.wrap("~~"),
                "h" => self.wrap("=="),
                "k" => self.link(),
                "l" if shift => self.cmd_lines("task"),
                "1" | "&" if !shift => self.cmd_lines("h1"),
                "2" | "é" if !shift => self.cmd_lines("h2"),
                "3" | "\"" if !shift => self.cmd_lines("h3"),
                "0" | "à" if !shift => self.cmd_lines("body"),
                "8" | "*" if shift => self.cmd_lines("bullet"),
                "7" | "&" if shift => self.cmd_lines("numbered"),
                "." | ">" if shift => self.cmd_lines("quote"),
                "n" => act = Some(Act::New),
                "w" => act = Some(Act::Close),
                "=" | "+" => { self.zoom(1.0); return (true, None); }
                "-" | "_" => { self.zoom(-1.0); return (true, None); }
                _ => return (false, None),
            }
        } else if !(alt && !ctrl) && !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c) {
            // Saisie de texte (Ctrl+Alt = AltGr sous Windows).
            self.type_text(text);
        } else {
            return (false, None);
        }
        if !keep_goal { self.goal_x = None; }
        self.after_key(rev);
        (true, act)
    }

    fn type_text(&mut self, t: &str) {
        self.doc.insert(t, Kind::Typing);
        // « [] » ou « [ ] » suivi d'une espace en début de ligne : case à cocher.
        if t == " " {
            let p = self.doc.caret;
            let l = &self.doc.lines[p.line];
            let head = l[..p.col].trim_start();
            if head == "[] " || head == "[ ] " {
                let ind = p.col - head.len();
                self.doc.replace(Pos::new(p.line, ind), p, "- [ ] ", Kind::Other);
            }
        }
    }

    fn enter(&mut self) {
        if self.doc.has_sel() { self.doc.insert("", Kind::Other); }
        let p = self.doc.caret;
        match md::enter(&self.doc.lines[p.line], p.col) {
            Some(md::Enter::Continue(pre)) => { self.doc.insert(&format!("\n{pre}"), Kind::Other); }
            Some(md::Enter::Replace(s)) => { let e = self.doc.lines[p.line].len(); self.doc.replace(Pos::new(p.line, 0), Pos::new(p.line, e), &s, Kind::Other); }
            None => { self.doc.insert("\n", Kind::Other); }
        }
    }

    /// Déplacement d'une ligne affichée vers le haut ou le bas, en gardant l'abscisse visée.
    fn vertical(&mut self, dir: i32, extend: bool) {
        if !extend && self.doc.has_sel() {
            let (a, b) = self.doc.sel();
            self.doc.set_caret(if dir < 0 { a } else { b }, false);
        }
        let p = self.doc.caret;
        let l = &self.lines[p.line];
        let (x, row) = l.caret(p.col, self.upstream);
        let gx = *self.goal_x.get_or_insert(x);
        let (tl, tr) = if dir < 0 {
            if row > 0 { (p.line, row - 1) } else if p.line > 0 { (p.line - 1, self.lines[p.line - 1].rows.len() - 1) }
            else { self.doc.set_caret(Pos::default(), extend); return; }
        } else if row + 1 < l.rows.len() { (p.line, row + 1) }
        else if p.line + 1 < self.lines.len() { (p.line + 1, 0) }
        else { let e = self.doc.last(); self.doc.set_caret(e, extend); return; };
        let t = &self.lines[tl];
        let (b, eol) = t.hit(gx, t.rows[tr].y + 1.0);
        self.doc.set_caret(Pos::new(tl, b), extend);
        self.upstream = eol;
    }

    fn indent(&mut self, back: bool) {
        let (a, b) = self.doc.sel();
        let (c, an) = (self.doc.caret, self.doc.anchor);
        let mut shift = vec![0i64; b.line - a.line + 1];
        self.doc.group(|d| {
            for i in a.line..=b.line {
                if back {
                    let n = md::outdent_len(&d.lines[i]);
                    if n > 0 { d.replace(Pos::new(i, 0), Pos::new(i, n), "", Kind::Other); shift[i - a.line] = -(n as i64); }
                } else if !d.lines[i].is_empty() || a.line == b.line {
                    d.replace(Pos::new(i, 0), Pos::new(i, 0), "  ", Kind::Other);
                    shift[i - a.line] = 2;
                }
            }
        });
        let adj = |p: Pos| Pos::new(p.line, (p.col as i64 + shift[p.line - a.line]).max(0) as usize);
        self.doc.select(adj(an), adj(c));
    }

    // ---------- Mise en forme ----------

    fn wrap(&mut self, m: &str) {
        let (a, b) = self.doc.sel();
        let n = m.len();
        if a == b {
            let (wa, wb) = self.doc.word_at(a);
            let word = self.doc.slice(wa, wb);
            if wa < wb && word.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '\'') {
                self.doc.select(wa, wb);
                return self.wrap(m);
            }
            let l = &self.doc.lines[a.line];
            if md::wrapped(l, a.col, a.col, m) {
                self.doc.replace(Pos::new(a.line, a.col - n), Pos::new(a.line, a.col + n), "", Kind::Other);
            } else {
                self.doc.insert(&format!("{m}{m}"), Kind::Other);
                self.doc.set_caret(Pos::new(a.line, a.col + n), false);
            }
            return;
        }
        if a.line != b.line {
            // Plusieurs lignes : chaque ligne est mise en forme séparément.
            let (c0, a0) = (self.doc.caret, self.doc.anchor);
            self.doc.group(|d| {
                for i in a.line..=b.line {
                    let l = d.lines[i].clone();
                    let s = if i == a.line { a.col } else { md::prefix(&l).end };
                    let e = if i == b.line { b.col } else { l.len() };
                    let seg = &l[s.min(e)..e];
                    let (s, e) = (s + (seg.len() - seg.trim_start().len()), e - (seg.len() - seg.trim_end().len()));
                    if s >= e { continue; }
                    if md::wrapped(&l, s, e, m) { d.replace(Pos::new(i, e), Pos::new(i, e + n), "", Kind::Other); d.replace(Pos::new(i, s - n), Pos::new(i, s), "", Kind::Other); }
                    else { d.replace(Pos::new(i, s), Pos::new(i, e), &enclose(&l[s..e], m), Kind::Other); }
                }
            });
            let _ = (c0, a0);
            self.doc.select(a, Pos::new(b.line, self.doc.lines[b.line].len()));
            return;
        }
        // Une ligne : on ignore les espaces aux bords de la sélection.
        let l = self.doc.lines[a.line].clone();
        let seg = &l[a.col..b.col];
        let (s, e) = (a.col + (seg.len() - seg.trim_start().len()), b.col - (seg.len() - seg.trim_end().len()));
        if s >= e { return; }
        let i = a.line;
        let inner = &l[s..e];
        self.doc.group(|d| {
            if md::wrapped(&l, s, e, m) {
                d.replace(Pos::new(i, e), Pos::new(i, e + n), "", Kind::Other);
                d.replace(Pos::new(i, s - n), Pos::new(i, s), "", Kind::Other);
                d.select(Pos::new(i, s - n), Pos::new(i, e - n));
            } else if inner.len() >= 2 * n && inner.starts_with(m) && inner.ends_with(m) && (m != "*" || !inner.starts_with("**")) {
                d.replace(Pos::new(i, e - n), Pos::new(i, e), "", Kind::Other);
                d.replace(Pos::new(i, s), Pos::new(i, s + n), "", Kind::Other);
                d.select(Pos::new(i, s), Pos::new(i, e - 2 * n));
            } else {
                let t = enclose(inner, m);
                d.replace(Pos::new(i, s), Pos::new(i, e), &t, Kind::Other);
                d.select(Pos::new(i, s + n), Pos::new(i, s + t.len() - n));
            }
        });
    }

    fn link(&mut self) {
        let (a, b) = self.doc.sel();
        if a.line != b.line { return; }
        let t = self.doc.slice(a, b);
        if t.starts_with("http://") || t.starts_with("https://") {
            self.doc.replace(a, b, &format!("[]({t})"), Kind::Other);
            self.doc.set_caret(Pos::new(a.line, a.col + 1), false);
        } else {
            self.doc.replace(a, b, &format!("[{t}]()"), Kind::Other);
            self.doc.set_caret(Pos::new(a.line, a.col + t.len() + 3), false);
        }
    }

    /// Commandes de paragraphe sur les lignes de la sélection (titres, listes, citation).
    fn cmd_lines(&mut self, cmd: &str) {
        let (a, b) = self.doc.sel();
        if cmd == "codeblock" {
            let end = self.doc.lines[b.line].len();
            self.doc.group(|d| {
                d.replace(Pos::new(b.line, end), Pos::new(b.line, end), "\n```", Kind::Other);
                d.replace(Pos::new(a.line, 0), Pos::new(a.line, 0), "```\n", Kind::Other);
            });
            self.doc.set_caret(Pos::new(a.line + 1, 0), false);
            return;
        }
        let (c, an) = (self.doc.caret, self.doc.anchor);
        let first = md::prefix(&self.doc.lines[a.line]);
        // Bascule : si la première ligne a déjà ce format, on le retire partout.
        let off = match (cmd, first.kind) {
            ("task", PrefixKind::Task(_)) | ("bullet", PrefixKind::Bullet) | ("numbered", PrefixKind::Ordered) | ("quote", PrefixKind::Quote(_)) => true,
            ("h1", PrefixKind::Heading(1)) | ("h2", PrefixKind::Heading(2)) | ("h3", PrefixKind::Heading(3)) => true,
            _ => false,
        };
        let mut changes = vec![];
        self.doc.group(|d| {
            for (k, i) in (a.line..=b.line).enumerate() {
                let p = md::prefix(&d.lines[i]);
                if cmd == "task-toggle" {
                    if let PrefixKind::Task(done) = p.kind {
                        d.replace(Pos::new(i, p.indent + 3), Pos::new(i, p.indent + 4), if done { " " } else { "x" }, Kind::Other);
                    }
                    continue;
                }
                if d.lines[i].trim().is_empty() && a.line != b.line { continue; }
                let new = if off { String::new() } else {
                    match cmd {
                        "task" => "- [ ] ".into(),
                        "bullet" => "- ".into(),
                        "numbered" => format!("{}. ", k + 1),
                        "quote" => "> ".into(),
                        "h1" => "# ".into(),
                        "h2" => "## ".into(),
                        "h3" => "### ".into(),
                        _ => String::new(),
                    }
                };
                // Un titre remplace le préfixe de liste ; une liste remplace le titre.
                let (s, e) = if p.end > 0 { (p.indent, p.end) } else { (p.indent, p.indent) };
                d.replace(Pos::new(i, s), Pos::new(i, e), &new, Kind::Other);
                changes.push((i, e, new.len() as i64 - (e - s) as i64, s + new.len()));
            }
        });
        let adj = |p: Pos| match changes.iter().find(|c| c.0 == p.line) {
            Some(&(_, e, delta, content)) => Pos::new(p.line, if p.col >= e { (p.col as i64 + delta) as usize } else { content }),
            None => p,
        };
        if cmd != "task-toggle" { self.doc.select(adj(an), adj(c)); } else { self.doc.select(an, c); }
    }

    fn zoom(&mut self, d: f32) {
        self.note.font = if d == 0.0 { 16.0 } else { (self.note.font + d).clamp(10.0, 36.0) };
        self.refresh(true);
        self.schedule_save();
    }

    // ---------- Presse-papiers ----------

    fn copy(&mut self) {
        if !self.doc.has_sel() { return; }
        if let Ok(mut c) = arboard::Clipboard::new() { let _ = c.set_text(self.doc.selected()); }
    }

    fn cut(&mut self) {
        if !self.doc.has_sel() { return; }
        self.copy();
        self.doc.insert("", Kind::Other);
    }

    fn paste(&mut self) {
        let Some(t) = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()) else { return };
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        let (a, b) = self.doc.sel();
        let url = t.trim();
        // Coller une adresse sur une sélection : en faire un lien.
        if a != b && a.line == b.line && (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(char::is_whitespace) {
            let s = self.doc.slice(a, b);
            self.doc.replace(a, b, &format!("[{s}]({url})"), Kind::Other);
        } else {
            self.doc.insert(&t, Kind::Other);
        }
    }

    // ---------- Commandes (menus, boutons) ----------

    pub fn command(&mut self, cmd: &str) -> Option<Act> {
        let rev = self.doc.rev;
        match cmd {
            "undo" => { self.doc.undo(); }
            "redo" => { self.doc.redo(); }
            "cut" => self.cut(),
            "copy" => self.copy(),
            "paste" => self.paste(),
            "select-all" => self.doc.select_all(),
            "bold" => self.wrap("**"),
            "italic" => self.wrap("*"),
            "underline" => self.wrap("++"),
            "strike" => self.wrap("~~"),
            "highlight" => self.wrap("=="),
            "code" => self.wrap("`"),
            "link" => self.link(),
            "h1" | "h2" | "h3" | "body" | "task" | "bullet" | "numbered" | "quote" | "codeblock" => self.cmd_lines(cmd),
            "bigger" => self.zoom(1.0),
            "smaller" => self.zoom(-1.0),
            "default-size" => self.zoom(0.0),
            "toggle-pin" => { self.set_pinned(!self.note.pinned); return None; }
            "format-menu" => return Some(Act::FormatMenu),
            "more-menu" => return Some(Act::MoreMenu),
            "new" => return Some(Act::New),
            "close" => return Some(Act::Close),
            "delete" => return Some(Act::Trash),
            "manager" => return Some(Act::Manager),
            "color:system" => { self.note.system = true; return self.color_changed(); }
            c if c.starts_with("color:") => {
                let i: usize = c[6..].parse().ok()?;
                self.note.color = *store::PALETTE.get(i)?;
                self.note.system = false;
                return self.color_changed();
            }
            // Couleur personnalisée : `color-rgb:RRGGBB`.
            c if c.starts_with("color-rgb:") => {
                let rgb = store::parse_hex(&c[10..])?;
                self.note.color = rgb;
                self.note.system = false;
                return self.color_changed();
            }
            _ => return None,
        }
        self.focused = true;
        if let Some(ui) = &self.ui { ui.invoke_focus_text(); }
        self.goal_x = None;
        self.after_key(rev);
        None
    }

    fn color_changed(&mut self) -> Option<Act> {
        self.recolor();
        self.schedule_save();
        Some(Act::Recolor)
    }

    /// Nouveau nom de la note (vide : on revient à la première ligne comme titre).
    pub fn set_title(&mut self, name: &str) {
        let name = store::Note::clean_title(name);
        if name != self.note.title {
            self.note.title = name;
            self.apply_colors();
            self.schedule_save();
        }
    }

    /// Renommage depuis l'en-tête de la note : le focus revient au texte.
    pub fn rename(&mut self, name: &str) {
        self.set_title(name);
        if let Some(ui) = &self.ui { ui.invoke_focus_text(); }
    }

    /// La taille en pixels ou l'échelle de l'écran a changé sans que la taille logique change (note ouverte sur un écran
    /// à 150 %, déplacée d'un écran à l'autre) : le texte doit être redessiné à la bonne échelle, sans quoi l'image
    /// est étirée et paraît crénelée.
    pub fn sync_scale(&mut self) {
        let Some(ui) = &self.ui else { return };
        let (sf, size) = (ui.window().scale_factor(), ui.window().size());
        if sf != self.sf || size.width != self.w { self.refresh(false); }
    }

    pub fn set_pinned(&mut self, on: bool) {
        self.note.pinned = on;
        self.apply_colors();
        self.schedule_save();
        // Le premier plan passe par la propriété `always-on-top` de la fenêtre Slint (apply_colors).
        #[cfg(windows)]
        if let Some(ui) = &self.ui {
            use slint::winit_030::WinitWindowAccessor;
            ui.window().with_winit_window(|w| crate::win::set_desktop(w, !on));
        }
    }
}

impl Doc {
    /// Fin de la ligne `l` (ou début de la suivante) : pour la sélection par lignes vers le haut.
    pub fn line_end_pos(&self, l: usize) -> Pos {
        if l + 1 < self.lines.len() { Pos::new(l + 1, 0) } else { Pos::new(l, self.lines[l].len()) }
    }
}

/// Entoure `inner` du marqueur `m`, en retirant les marqueurs identiques qu'il contient
/// (« a **b** c » mis en gras donne « **a b c** », pas des gras imbriqués).
fn enclose(inner: &str, m: &str) -> String {
    let inner = if m.len() >= 2 { inner.replace(m, "") } else { inner.to_string() };
    format!("{m}{inner}{m}")
}

/// Traces de diagnostic sur la sortie d'erreur quand STICKIT_PROFILE est défini.
pub fn profiling() -> bool {
    static P: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *P.get_or_init(|| std::env::var_os("STICKIT_PROFILE").is_some())
}

/// Trace horodatée (STICKIT_PROFILE) : ordre des affichages et des dessins, pour le banc d'essai.
pub fn trace(msg: std::fmt::Arguments) {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    if profiling() { eprintln!("{:>7.1} ms {msg}", T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0); }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enclose_strips_nested_markers() {
        assert_eq!(super::enclose("Penser à **tout** vérifier", "**"), "**Penser à tout vérifier**");
        assert_eq!(super::enclose("a *b*", "*"), "*a *b**");
    }

    #[test]
    fn hsv_roundtrip() {
        // Rouge, vert, bleu, gris : teinte, saturation et luminosité attendues.
        for (c, hsv) in [([255, 0, 0], (0.0, 1.0, 1.0)), ([0, 255, 0], (120.0, 1.0, 1.0)), ([0, 0, 255], (240.0, 1.0, 1.0)), ([128, 128, 128], (0.0, 0.0, 128.0 / 255.0))] {
            let (h, s, v) = super::rgb_to_hsv(c);
            assert!((h - hsv.0).abs() < 0.5 && (s - hsv.1).abs() < 0.01 && (v - hsv.2).abs() < 0.01, "{c:?} -> {h} {s} {v}");
        }
    }
}
