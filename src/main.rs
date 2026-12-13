mod icon;
mod md;
mod store;
mod tray;

use eframe::egui::{self, vec2, Align, Color32, FontData, FontDefinitions, FontFamily, Id, Key, KeyboardShortcut,
                   Layout, Modifiers, Rect, Sense, TextEdit, UiBuilder, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::PopupCloseBehavior;
use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};
use store::{Note, PALETTE};

const SAVE_DELAY: Duration = Duration::from_millis(500);

enum Act { New, Close, Delete, Manager }

struct App {
    dir: PathBuf,
    notes: Vec<Note>,
    dir_edit: String,
    msg: String,
    show_manager: bool,
    tray: Option<tray::Tray>,
    icon: Arc<egui::IconData>,
}

fn main() -> eframe::Result {
    eframe::run_native(
        "Stick-It",
        eframe::NativeOptions {
            // Fenêtre « hôte » invisible (1 px, transparente, hors écran) : elle garde l'application en vie
            // et fait tourner les notes, même quand la fenêtre principale est fermée.
            viewport: ViewportBuilder::default().with_inner_size([1.0, 1.0]).with_position([-10000.0, -10000.0])
                .with_decorations(false).with_transparent(true).with_taskbar(false).with_mouse_passthrough(true).with_app_id("stick-it").with_icon(icon::window_icon()),
            ..Default::default()
        },
        Box::new(|cc| {
            setup_fonts(&cc.egui_ctx);
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    )
}

fn setup_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    f.font_data.insert("reg".into(), Arc::new(FontData::from_static(include_bytes!("../assets/LiberationSans-Regular.ttf"))));
    f.font_data.insert("bold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/LiberationSans-Bold.ttf"))));
    let base = f.families[&FontFamily::Proportional].clone();
    f.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "reg".into());
    let mut bold = base;
    bold.insert(0, "bold".into());
    f.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(f);
}

fn level(pinned: bool) -> WindowLevel { if pinned { WindowLevel::AlwaysOnTop } else { WindowLevel::AlwaysOnBottom } }

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let dir = store::notes_dir();
        let mut notes = store::load_dir(&dir);
        if notes.is_empty() {
            let mut n = Note::new(WELCOME, PALETTE[0], None);
            let _ = n.save(&dir);
            notes.push(n);
        }
        let tray = tray::Tray::new(ctx);
        // Sans icône de notification, la fenêtre principale reste le seul moyen de gérer les notes.
        let show_manager = tray.is_none();
        App { dir_edit: dir.to_string_lossy().into(), dir, notes, msg: String::new(), show_manager, tray, icon: icon::window_icon() }
    }

    fn add_note(&mut self) {
        let off = 28.0 * (self.notes.len() % 8) as f32;
        let color = PALETTE[self.notes.len() % 7];
        self.notes.push(Note::new("", color, Some([160.0 + off, 120.0 + off])));
    }

    fn save_dirty(&mut self, force: bool) {
        for n in &mut self.notes {
            if n.dirty.is_some_and(|t| force || t.elapsed() >= SAVE_DELAY) {
                if let Err(e) = n.save(&self.dir) { self.msg = format!("Sauvegarde impossible : {e}"); }
            }
        }
    }

    fn change_dir(&mut self) {
        let new = PathBuf::from(self.dir_edit.trim());
        if new == self.dir || new.as_os_str().is_empty() { return; }
        for n in &mut self.notes {
            if let Err(e) = n.save(&new) { self.msg = format!("Dossier invalide : {e}"); return; }
            let _ = std::fs::remove_file(self.dir.join(format!("{}.md", n.id)));
        }
        if let Err(e) = store::set_notes_dir(&new) { self.msg = format!("Réglage non enregistré : {e}"); }
        self.dir = new;
        self.msg = "Dossier mis à jour, notes déplacées.".into();
    }

    fn manager_ui(&mut self, ui: &mut egui::Ui) {
        ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
        egui::Frame::new().inner_margin(12.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Stick-It");
                if ui.button("+ Nouvelle note").clicked() { self.add_note(); }
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(ui.available_height() - 110.0).show(ui, |ui| {
                for n in &mut self.notes {
                    ui.horizontal(|ui| {
                        let [r, g, b] = n.color;
                        let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(r, g, b));
                        ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(1.0, Color32::from_gray(150)), egui::StrokeKind::Inside);
                        if ui.selectable_label(n.open, n.title()).on_hover_text("Afficher / masquer").clicked() {
                            n.open = !n.open;
                            n.dirty = Some(Instant::now());
                        }
                    });
                }
            });
            ui.separator();
            ui.label("Dossier des notes :");
            ui.add(TextEdit::singleline(&mut self.dir_edit).desired_width(f32::INFINITY));
            if ui.button("Appliquer").clicked() { self.change_dir(); }
            if !self.msg.is_empty() { ui.small(&self.msg); }
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { [0.0; 4] }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let manager = ViewportId::from_hash_of("manager");
        let mut new_note = false;
        let cmds: Vec<_> = self.tray.iter().flat_map(|t| t.poll()).collect();
        for c in cmds {
            match c {
                tray::Cmd::Show => { self.show_manager = true; ctx.send_viewport_cmd_to(manager, ViewportCommand::Focus); }
                tray::Cmd::New => new_note = true,
                tray::Cmd::Quit => { self.save_dirty(true); ctx.send_viewport_cmd(ViewportCommand::Close); }
            }
        }

        let mut acts: Vec<(usize, Act)> = vec![];
        for (i, n) in self.notes.iter_mut().enumerate().filter(|(_, n)| n.open) {
            let mut b = ViewportBuilder::default().with_decorations(false).with_title(n.title()).with_window_level(level(n.pinned))
                .with_inner_size(n.size).with_min_inner_size([200.0, 140.0]).with_taskbar(false).with_app_id("stick-it").with_icon(self.icon.clone());
            if let Some(p) = n.pos { b = b.with_position(p); }
            let pinned = n.pinned;
            ctx.show_viewport_immediate(ViewportId::from_hash_of(&n.id), b, |ui, _| {
                if let Some(a) = note_ui(ui, n) { acts.push((i, a)); }
                if pinned != n.pinned { ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(level(n.pinned))); }
            });
        }
        for (i, a) in acts.into_iter().rev() {
            match a {
                Act::New => new_note = true,
                Act::Manager => self.show_manager = true,
                Act::Close => { self.notes[i].open = false; self.notes[i].dirty = Some(Instant::now()); }
                Act::Delete => self.notes.remove(i).trash(&self.dir),
            }
        }
        if new_note { self.add_note(); }

        if !cfg!(windows) && self.tray.is_none() && !self.notes.iter().any(|n| n.open) { self.show_manager = true; }
        if self.show_manager {
            let mut close = false;
            let b = ViewportBuilder::default().with_title("Stick-It").with_inner_size([260.0, 380.0]).with_min_inner_size([220.0, 200.0]).with_app_id("stick-it").with_icon(self.icon.clone());
            ctx.show_viewport_immediate(manager, b, |ui, _| {
                close = ui.ctx().input(|i| i.viewport().close_requested());
                self.manager_ui(ui);
            });
            if close {
                self.show_manager = false;
                // Sans icône de notification et sans note ouverte, plus rien ne resterait à l'écran.
                if self.tray.is_none() && !self.notes.iter().any(|n| n.open) { ctx.send_viewport_cmd(ViewportCommand::Close); }
            }
        }

        self.save_dirty(false);
        if let Some(wait) = self.notes.iter().filter_map(|n| n.dirty).map(|t| SAVE_DELAY.saturating_sub(t.elapsed())).min() {
            ctx.request_repaint_after(wait + Duration::from_millis(10));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) { self.save_dirty(true); }
}

#[derive(Clone, Copy)]
enum Fmt { Wrap(&'static str), Prefix(&'static str), Block }

fn note_ui(ui: &mut egui::Ui, n: &mut Note) -> Option<Act> {
    let ctx = ui.ctx().clone();
    let mut act = None;
    let [r, g, b] = n.color;
    let bg = Color32::from_rgb(r, g, b);
    let lum = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    let text_color = if lum < 120.0 { Color32::from_gray(236) } else { Color32::from_gray(38) };
    let th = md::Theme { text: text_color, size: n.font };
    let full = ui.max_rect();
    ui.visuals_mut().override_text_color = Some(text_color);
    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    ui.painter().rect_filled(full, 0.0, bg);
    ui.painter().rect_stroke(full, 0.0, egui::Stroke::new(1.0, text_color.gamma_multiply(0.25)), egui::StrokeKind::Inside);

    // Barre de titre : glisser pour déplacer.
    let bar = Rect::from_min_size(full.min, vec2(full.width(), 28.0));
    ui.painter().rect_filled(bar, 0.0, text_color.gamma_multiply(0.08));
    if ui.interact(bar, ui.auto_id_with("drag"), Sense::click_and_drag()).drag_started() {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(6.0, 2.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
        if ui.button("×").on_hover_text("Fermer (la note reste enregistrée)").clicked() { act = Some(Act::Close); }
        let cfg = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::new("≡").config(cfg).ui(ui, |ui| {
            ui.label("Couleur");
            ui.horizontal_wrapped(|ui| {
                for c in PALETTE {
                    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                    ui.painter().rect_filled(rect, 4.0, Color32::from_rgb(c[0], c[1], c[2]));
                    if c == n.color { ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(2.0, Color32::from_gray(90)), egui::StrokeKind::Outside); }
                    if resp.clicked() { n.color = c; n.dirty = Some(Instant::now()); }
                }
                if ui.color_edit_button_srgb(&mut n.color).changed() { n.dirty = Some(Instant::now()); }
            });
            ui.separator();
            if ui.add(egui::Slider::new(&mut n.font, 10.0..=36.0).text("Taille")).changed() { n.dirty = Some(Instant::now()); }
            if ui.checkbox(&mut n.pinned, "Toujours au premier plan").changed() { n.dirty = Some(Instant::now()); }
            ui.separator();
            if ui.button("Gérer les notes…").clicked() { act = Some(Act::Manager); ui.close(); }
            if ui.button("Supprimer la note").clicked() { act = Some(Act::Delete); ui.close(); }
        });
        if ui.button("+").on_hover_text("Nouvelle note").clicked() { act = Some(Act::New); }
    });

    // Barre de mise en forme.
    let mut fmt: Option<Fmt> = None;
    let tools = Rect::from_min_size(bar.left_bottom() + vec2(6.0, 2.0), vec2(full.width() - 12.0, 24.0));
    ui.scope_builder(UiBuilder::new().max_rect(tools).layout(Layout::left_to_right(Align::Center)), |ui| {
        // Défilement horizontal (molette, glisser) sans barre visible.
        egui::ScrollArea::horizontal().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        ui.horizontal(|ui| {
        if ui.rect_contains_pointer(tools) {
            let dy = ctx.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 { ui.scroll_with_delta(vec2(dy, 0.0)); }
        }
        let mut btn = |ui: &mut egui::Ui, label: egui::RichText, tip: &str, f: Fmt| {
            if ui.add(egui::Button::new(label).min_size(vec2(24.0, 20.0))).on_hover_text(tip).clicked() { fmt = Some(f); }
        };
        btn(ui, egui::RichText::new("G").family(FontFamily::Name("bold".into())), "Gras (Ctrl+B)  **texte**", Fmt::Wrap("**"));
        btn(ui, egui::RichText::new("I").italics(), "Italique (Ctrl+I)  *texte*", Fmt::Wrap("*"));
        btn(ui, egui::RichText::new("S").underline(), "Souligné (Ctrl+U)  ++texte++", Fmt::Wrap("++"));
        btn(ui, egui::RichText::new("B").strikethrough(), "Barré  ~~texte~~", Fmt::Wrap("~~"));
        btn(ui, egui::RichText::new("Surl").background_color(Color32::from_rgb(255, 224, 70)).color(Color32::BLACK), "Surligné (Ctrl+H)  ==texte==", Fmt::Wrap("=="));
        btn(ui, egui::RichText::new("<>").monospace(), "Code  `texte`", Fmt::Wrap("`"));
        btn(ui, egui::RichText::new("T"), "Titre  # ", Fmt::Prefix("# "));
        btn(ui, egui::RichText::new("•"), "Liste  - ", Fmt::Prefix("- "));
        btn(ui, egui::RichText::new("[ ]"), "Case à cocher  - [ ] ", Fmt::Prefix("- [ ] "));
        btn(ui, egui::RichText::new(">"), "Citation  > ", Fmt::Prefix("> "));
        btn(ui, egui::RichText::new("```").monospace(), "Bloc de code", Fmt::Block);
        });
        });
    });

    // Zone de texte.
    let id = ui.scope_id().with("text");
    for (key, f) in [(Key::B, Fmt::Wrap("**")), (Key::I, Fmt::Wrap("*")), (Key::U, Fmt::Wrap("++")), (Key::H, Fmt::Wrap("=="))] {
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, key))) { fmt = Some(f); }
    }
    if let Some(f) = fmt {
        apply_fmt(&ctx, id, &mut n.text, f);
        ctx.memory_mut(|m| m.request_focus(id));
        n.dirty = Some(Instant::now());
    }
    // État du curseur : ligne en édition (marqueurs visibles) et Entrée qui prolonge les listes.
    let focused = ctx.memory(|m| m.has_focus(id));
    let caret = if focused { TextEdit::load_state(&ctx, id).and_then(|st| st.cursor.char_range()) } else { None };
    let mut cursor_line = None;
    if let Some(r) = caret {
        let (p, q) = (usize::from(r.primary.index), usize::from(r.secondary.index));
        cursor_line = Some(n.text.chars().take(p).filter(|c| *c == '\n').count());
        if p == q && ctx.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none()) {
            let mut t = n.text.clone();
            if let Some(c) = md::continue_list(&mut t, p) {
                ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                n.text = t;
                n.dirty = Some(Instant::now());
                let mut st = TextEdit::load_state(&ctx, id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(c))));
                st.store(&ctx, id);
            }
        }
    }

    let body = Rect::from_min_max(tools.left_bottom() + vec2(4.0, 6.0), full.max - vec2(8.0, 14.0));
    let mut toggle = None;
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        let overlays = std::cell::RefCell::new(vec![]);
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let (job, ov) = md::layout(buf.as_str(), &th, wrap, cursor_line);
            *overlays.borrow_mut() = ov;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let out = TextEdit::multiline(&mut n.text).id(id).frame(egui::Frame::NONE).desired_width(f32::INFINITY)
                .min_size(ui.available_size()).hint_text("Écris ici… (markdown : # titre, **gras**, ==surligné==)").layouter(&mut layouter).show(ui);
            if out.response.changed() { n.dirty = Some(Instant::now()); }
            toggle = draw_overlays(ui, &out, &overlays.borrow(), &th);
        });
    });
    if let Some(i) = toggle {
        // `i` : position (en caractères) du espace ou du x dans « [ ] ».
        let at = n.text.char_indices().nth(i).map(|(b, c)| (b, c.len_utf8()));
        if let Some((b, len)) = at {
            n.text.replace_range(b..b + len, if &n.text[b..b + len] == " " { "x" } else { " " });
            n.dirty = Some(Instant::now());
        }
    }

    // Poignée de redimensionnement (coin bas-droit).
    let grip = Rect::from_min_size(full.max - vec2(14.0, 14.0), vec2(14.0, 14.0));
    let gr = ui.interact(grip, ui.auto_id_with("grip"), Sense::drag());
    for k in [4.0, 8.0, 12.0] {
        ui.painter().line_segment([full.max - vec2(k, 2.0), full.max - vec2(2.0, k)], egui::Stroke::new(1.0, text_color.gamma_multiply(0.4)));
    }
    if gr.hovered() { ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe); }
    if gr.drag_started() { ctx.send_viewport_cmd(ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast)); }

    // Mémorise position et taille.
    ctx.input(|i| {
        let v = i.viewport();
        if let (Some(o), Some(s)) = (v.outer_rect, v.inner_rect) {
            let (p, sz) = ([o.min.x, o.min.y], [s.width(), s.height()]);
            let moved = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() > 1.0 || (a[1] - b[1]).abs() > 1.0;
            if n.pos.is_none_or(|q| moved(p, q)) || moved(sz, n.size) {
                n.pos = Some(p);
                n.size = sz;
                n.dirty = Some(Instant::now());
            }
        }
    });
    act
}

fn apply_fmt(ctx: &egui::Context, id: Id, text: &mut String, f: Fmt) {
    use egui::text::{CCursor, CCursorRange};
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    let len = text.chars().count();
    let (a, b) = st.cursor.char_range().map_or((len, len), |r| {
        let (x, y) = (usize::from(r.primary.index).min(len), usize::from(r.secondary.index).min(len));
        (x.min(y), x.max(y))
    });
    let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
    let (new_a, new_b) = match f {
        Fmt::Wrap(m) => {
            let (ba, bb) = (byte(a), byte(b));
            let n = m.chars().count();
            if text[..ba].ends_with(m) && text[bb..].starts_with(m) {
                text.replace_range(bb..bb + m.len(), "");
                text.replace_range(ba - m.len()..ba, "");
                (a - n, b - n)
            } else {
                text.insert_str(bb, m);
                text.insert_str(ba, m);
                (a + n, b + n)
            }
        }
        Fmt::Block => {
            let (ba, bb) = (byte(a), byte(b));
            let sel = text[ba..bb].to_string();
            text.replace_range(ba..bb, &format!("```\n{sel}\n```"));
            (a + 4, a + 4 + sel.chars().count())
        }
        Fmt::Prefix(p) => {
            let ls = text[..byte(a)].rfind('\n').map_or(0, |i| i + 1);
            let shift = p.chars().count();
            if text[ls..].starts_with(p) {
                text.replace_range(ls..ls + p.len(), "");
                (a.saturating_sub(shift), b.saturating_sub(shift))
            } else {
                text.insert_str(ls, p);
                (a + shift, b + shift)
            }
        }
    };
    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(new_a), CCursor::new(new_b))));
    st.store(ctx, id);
}

const WELCOME: &str = "# Bienvenue dans Stick-It\n\nDu **gras**, de l'*italique*, du ++souligné++, du ~~barré~~ et du ==surligné==.\n\n- une liste\n- [ ] une case à cocher\n\n> une citation\n\nUtilise la barre d'outils ou Ctrl+B / I / U / H.\nLe menu ≡ change la couleur, la taille et le dossier des notes se règle dans la fenêtre principale.\n";

/// Dessine puces, cases, barres de citation, filets et fonds de code ; renvoie la case cochée/décochée par un clic.
fn draw_overlays(ui: &mut egui::Ui, out: &egui::text_edit::TextEditOutput, ov: &[md::Overlay], th: &md::Theme) -> Option<usize> {
    use egui::text::CCursor;
    use md::Kind::*;
    let (gp, g) = (out.galley_pos, &out.galley);
    let (left, right) = (ui.max_rect().left(), ui.max_rect().right());
    let ink = th.text;
    let mut toggled = None;
    for o in ov {
        let (a, e, l) = (g.pos_from_cursor(CCursor::new(o.start)), g.pos_from_cursor(CCursor::new(o.end)), g.pos_from_cursor(CCursor::new(o.line_end)));
        let (top, bot, x0, x1) = (gp.y + a.min.y, gp.y + l.max.y, gp.x + a.min.x, gp.x + e.min.x);
        let mid = gp.y + (a.min.y + a.max.y) / 2.0;
        let p = ui.painter();
        match o.kind {
            CodeLine => { p.rect_filled(Rect::from_min_max(egui::pos2(left - 4.0, top), egui::pos2(right, bot)), 0.0, ink.gamma_multiply(0.08)); }
            Rule => { p.line_segment([egui::pos2(left, mid), egui::pos2(right, mid)], egui::Stroke::new(1.5, ink.gamma_multiply(0.4))); }
            Bullet => { p.circle_filled(egui::pos2((x0 + x1) / 2.0 - 1.0, mid), th.size * 0.13, ink); }
            Quote(d) => {
                for k in 0..d {
                    let x = x0 + 2.0 + 7.0 * k as f32;
                    p.rect_filled(Rect::from_min_max(egui::pos2(x, top), egui::pos2(x + 3.0, bot)), 1.5, ink.gamma_multiply(0.4));
                }
            }
            Check(done) => {
                let s = th.size * 0.85;
                let r = Rect::from_min_size(egui::pos2(x0 + 2.0, mid - s / 2.0), vec2(s, s));
                let resp = ui.interact(r.expand(3.0), ui.scope_id().with(("chk", o.start)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let p = ui.painter();
                if done {
                    p.rect_filled(r, 3.0, ink.gamma_multiply(0.75));
                    let bg = if ink.r() > 128 { Color32::from_gray(40) } else { Color32::WHITE };
                    let st = egui::Stroke::new(1.8, bg);
                    p.line_segment([r.left_top() + vec2(s * 0.22, s * 0.52), r.left_top() + vec2(s * 0.42, s * 0.72)], st);
                    p.line_segment([r.left_top() + vec2(s * 0.42, s * 0.72), r.left_top() + vec2(s * 0.78, s * 0.28)], st);
                } else {
                    p.rect_stroke(r, 3.0, egui::Stroke::new(1.5, ink.gamma_multiply(0.75)), egui::StrokeKind::Inside);
                }
                if resp.clicked() { toggled = Some(o.end - 3); }
            }
        }
    }
    toggled
}
