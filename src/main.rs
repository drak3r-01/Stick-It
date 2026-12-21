#![cfg_attr(windows, windows_subsystem = "windows")]
//! Stick-It : post-it de bureau avec markdown en direct. Interface Slint en rendu logiciel (sans GPU),
//! éditeur de texte maison (`editor`, `text`, `note`).
mod editor;
mod md;
mod note;
mod store;
mod text;
#[cfg(windows)]
mod win;

use note::{Act, NoteView, with};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

slint::include_modules!();

const WELCOME: &str = "# Bienvenue dans Stick-It\n\nÉcrivez directement : le **markdown** se met en forme tout seul.\n\n- [ ] Cochez une case d'un clic\n- [ ] Sélectionnez du texte pour le mettre en forme\n- [ ] Clic droit pour plus d'options\n\n> Les notes sont enregistrées automatiquement.";

pub struct App {
    pub dir: RefCell<PathBuf>,
    pub notes: RefCell<Vec<Rc<RefCell<NoteView>>>>,
    pub fonts: Rc<RefCell<text::Fonts>>,
    manager: Manager,
    manager_model: Rc<VecModel<NoteItem>>,
    /// Menu du clic droit (une seule fenêtre, réutilisée) et la note qu'il vise.
    menu: MenuWindow,
    menu_target: RefCell<std::rc::Weak<RefCell<NoteView>>>,
    /// Dernière fermeture du menu : (quand, note visée, position demandée), pour qu'un second clic sur le bouton le ferme.
    menu_closed: Cell<Option<(std::time::Instant, *const RefCell<NoteView>, (i32, i32))>>,
    menu_at: Cell<(i32, i32)>,
    trashed: RefCell<Option<store::Note>>,
    toast_timer: Timer,
    cascade: Cell<u32>,
    #[cfg(windows)]
    _tray: Tray,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
    /// La prochaine fenêtre créée est-elle une note ou un menu (sans bouton dans la barre des tâches) ?
    /// 0 : fenêtre ordinaire ; 1 : note (fenêtre propriétaire cachée) ; 2 : menu (reste TOPMOST possible, donc sans propriétaire).
    static NOTE_WINDOW: Cell<u8> = const { Cell::new(0) };
}

/// Place le sélecteur de couleur du menu sur `rgb` (teinte, saturation, luminosité et code hexadécimal).
fn set_picker(m: &MenuWindow, rgb: [u8; 3]) {
    let (h, s, v) = note::rgb_to_hsv(rgb);
    m.set_hue(h);
    m.set_sat(s);
    m.set_val(v);
    m.set_hex(format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]).into());
}

/// Crée une fenêtre de note ou de menu. Slint calcule les attributs winit dès la création du composant (pas à `show()`) :
/// c'est donc là qu'il faut dire que la fenêtre n'a pas de bouton dans la barre des tâches.
fn popup_window<T>(kind: u8, new: impl FnOnce() -> Result<T, slint::PlatformError>) -> Result<T, slint::PlatformError> {
    NOTE_WINDOW.with(|f| f.set(kind));
    let w = new();
    NOTE_WINDOW.with(|f| f.set(0));
    w
}

/// Lien cliqué dans une note : seulement le web et le courriel. Un lien vers `cmd.exe`, `file:` ou un autre protocole
/// lancerait un programme d'un simple clic (une note peut venir d'ailleurs).
fn web_link(u: &str) -> Option<String> {
    let u = u.trim();
    let lower = u.to_ascii_lowercase();
    if ["https://", "http://", "mailto:"].iter().any(|s| lower.starts_with(s)) { return Some(u.to_string()); }
    // `[site](exemple.fr)` : adresse sans protocole.
    let host = lower.split(['/', '?', '#']).next().unwrap_or("");
    (host.contains('.') && !host.contains(['\\', ':', ' ']) && host.chars().all(|c| c.is_alphanumeric() || "-._".contains(c))).then(|| format!("https://{u}"))
}

pub fn app() -> Rc<App> { APP.with(|a| a.borrow().clone().expect("application initialisée")) }

fn open_url(u: &str) {
    #[cfg(windows)]
    win::open(u);
    #[cfg(not(windows))]
    { let _ = std::process::Command::new("xdg-open").arg(u).spawn(); }
}

impl App {
    fn find(&self, id: &str) -> Option<Rc<RefCell<NoteView>>> { self.notes.borrow().iter().find(|n| n.borrow().note.id == id).cloned() }

    /// Crée la fenêtre d'une note et la relie à sa vue.
    fn open_window(&self, nv: &Rc<RefCell<NoteView>>, focus: bool) {
        if nv.borrow().ui.is_some() {
            if let Some(ui) = nv.borrow().ui() {
                ui.window().with_winit_window(|w| { w.set_minimized(false); w.focus_window(); });
                if focus { ui.invoke_focus_text(); }
            }
            return;
        }
        let Ok(ui) = popup_window(1, NoteWindow::new) else { return };
        let w = Rc::downgrade(nv);
        {
            let mut v = nv.borrow_mut();
            v.note.open = true;
            v.ui = Some(ui.clone_strong());
            v.os_dark = ui.get_system_dark();
            v.apply_colors();
            ui.set_text_value(v.note.text.as_str().into());
            ui.set_hots(v.hots_model());
            ui.set_tiles(v.tiles_model());
            ui.window().set_size(slint::LogicalSize::new(v.note.size[0], v.note.size[1]));
            if let Some(p) = v.note.pos { ui.window().set_position(slint::LogicalPosition::new(p[0], p[1])); }
        }

        macro_rules! cb { ($w:ident, $on:ident, |$($a:ident),*| $body:expr) => {{ let $w = $w.clone(); ui.$on(move |$($a),*| { let $w = &$w; $body }); }}; }
        cb!(w, on_text_pointer, |k, x, y, s, c, r| run(w, |v| v.pointer(k, x, y, s, c, r)));
        cb!(w, on_key, |t, c, s, a| {
            let (ok, act) = with(w, |v| v.key(&t, c, s, a)).unwrap_or((false, None));
            if let Some(act) = act { act_on(w, act); }
            ok
        });
        cb!(w, on_scrolled, |d| { with(w, |v| v.scrolled(d)); });
        cb!(w, on_scroll_to, |f| { with(w, |v| v.scroll_to(f)); });
        cb!(w, on_hot_clicked, |i| run(w, |v| v.hot_clicked(i as usize)));
        cb!(w, on_command, |c| run(w, |v| v.command(&c)));
        {
            let (w, ui) = (w.clone(), ui.as_weak());
            ui.upgrade().unwrap().on_system_dark_changed(move || {
                let (w, ui) = (w.clone(), ui.clone());
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(ui) = ui.upgrade() { with(&w, |v| v.set_os_dark(ui.get_system_dark())); }
                    app().refresh_manager();
                });
            });
        }
        cb!(w, on_geometry_changed, | | { with(w, |v| v.geometry_changed()); });
        {
            let w = w.clone();
            ui.on_rename_finished(move |commit, name| {
                // Slint désactive la méthode de saisie quand le champ de nom perd le focus : on la rétablit pour le texte.
                let w = w.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    with(&w, |v| {
                        if commit { v.rename(&name); } else if let Some(ui) = &v.ui { ui.invoke_focus_text(); }
                        if let Some(ui) = &v.ui { ui.window().with_winit_window(|ww| ww.set_ime_allowed(true)); }
                    });
                    app().refresh_manager();
                });
            });
        }

        // Alt+F4 : comme le bouton « Fermer » (différé, la fenêtre ne peut pas être détruite pendant son propre rappel).
        {
            let w = w.clone();
            ui.window().on_close_requested(move || {
                let w = w.clone();
                Timer::single_shot(Duration::ZERO, move || act_on(&w, Act::Close));
                slint::CloseRequestResponse::KeepWindowShown
            });
        }
        // Événements winit : activation, déplacement, méthode de saisie (IME).
        {
            let w = w.clone();
            let styled = std::cell::Cell::new(false);
            ui.window().on_winit_window_event(move |win, ev| {
                use winit::event::{Ime, WindowEvent as E};
                if !styled.get() {
                    if let Some((color, pinned)) = w.upgrade().and_then(|v| v.try_borrow().ok().map(|v| (v.paper(), v.note.pinned))) {
                        styled.set(true);
                        win.with_winit_window(|ww| setup_note_window(ww, color, pinned));
                    }
                }
                let renaming = w.upgrade().and_then(|v| v.try_borrow().ok().and_then(|v| v.ui.as_ref().map(|u| u.get_renaming()))).unwrap_or(false);
                if matches!(ev, E::RedrawRequested | E::Resized(_) | E::ScaleFactorChanged { .. }) { note::trace(format_args!("note {ev:?}")); }
                match ev {
                    // La fenêtre est créée par Slint après `show()`, parfois sur un écran d'échelle différente : on redessine
                    // le texte à la bonne échelle dès que la taille réelle est connue.
                    E::Resized(_) | E::ScaleFactorChanged { .. } => {
                        let w = w.clone();
                        Timer::single_shot(Duration::ZERO, move || { with(&w, |v| v.sync_scale()); });
                    }
                    // Pendant la modification du nom, la méthode de saisie sert au champ de nom (Slint) et non à l'éditeur.
                    E::Ime(_) if renaming => {}
                    E::Focused(f) => {
                        let f = *f;
                        if f {
                            win.with_winit_window(|ww| { ww.set_ime_allowed(true); #[cfg(windows)] win::raise_among_notes(ww); });
                        }
                        let w = w.clone();
                        // Différé : l'événement peut arriver pendant qu'un rappel de la vue est en cours.
                        Timer::single_shot(Duration::ZERO, move || {
                            // Son menu est ouvert : la note reste active (sélection, marqueurs, boutons) jusqu'à sa fermeture.
                            if !f && app().menu_holds(&w) { return; }
                            with(&w, |v| v.set_focused(f));
                        });
                    }
                    E::Moved(p) => {
                        let l = p.to_logical::<f32>(win.scale_factor() as f64);
                        with(&w, |v| v.moved(l.x, l.y));
                    }
                    E::Ime(Ime::Preedit(s, _)) => {
                        with(&w, |v| if let Some(ui) = &v.ui { ui.set_preedit(s.as_str().into()) });
                        return EventResult::PreventDefault;
                    }
                    E::Ime(Ime::Commit(s)) => {
                        with(&w, |v| { if let Some(ui) = &v.ui { ui.set_preedit("".into()); } v.ime_commit(s); });
                        return EventResult::PreventDefault;
                    }
                    E::Ime(_) => return EventResult::PreventDefault,
                    _ => {}
                }
                EventResult::Propagate
            });
        }

        note::trace(format_args!("show note"));
        let _ = ui.show();
        if let Ok(mut v) = nv.try_borrow_mut() {
            v.focused = focus;
            v.refresh(focus);
        }
        if focus { ui.invoke_focus_text(); }
    }

    /// Ouvre le menu d'une note à (x, y), en pixels logiques de la fenêtre `anchor` (la note, ou le gestionnaire quand
    /// `compact` : seulement ce qui concerne la note, sans l'édition du texte).
    fn open_menu(&self, nv: &Rc<RefCell<NoteView>>, anchor: &slint::Window, x: f32, y: f32, compact: bool) {
        let m = &self.menu;
        // Second clic au même endroit (bouton ⋯ ou Aa) : le menu se ferme au lieu de se rouvrir. Le clic lui a déjà
        // retiré le focus, il est donc fermé ou sur le point de l'être.
        let at = ((x * 4.0) as i32, (y * 4.0) as i32);
        let same = |p: *const RefCell<NoteView>, a: (i32, i32)| std::ptr::eq(p, Rc::as_ptr(nv)) && a == at;
        if m.window().is_visible() && same(self.menu_target.borrow().as_ptr(), self.menu_at.get()) {
            self.close_menu();
            return;
        }
        if let Some((t, p, a)) = self.menu_closed.take() {
            if t.elapsed() < Duration::from_millis(300) && same(p, a) { return; }
        }
        self.menu_at.set(at);
        *self.menu_target.borrow_mut() = Rc::downgrade(nv);
        {
            let v = nv.borrow();
            m.set_compact(compact);
            m.set_note_open(v.ui.is_some());
            m.set_palette_index(v.palette_index());
            m.set_pinned(v.note.pinned);
            m.set_text_size(v.note.font.round() as i32);
            if let Some(ui) = &v.ui { m.set_can_undo(ui.get_can_undo()); m.set_can_redo(ui.get_can_redo()); }
            m.set_picking(false);
            set_picker(m, v.paper());
        }
        let (w, h) = (m.get_menu_w(), m.get_content_h());
        m.window().set_size(slint::LogicalSize::new(w, h));
        // Position à l'écran, ramenée dans l'écran de la fenêtre d'origine.
        let sf = anchor.scale_factor();
        let p = anchor.position();
        let (mw, mh) = ((w * sf).round() as i32, (h * sf).round() as i32);
        let (mut ox, mut oy) = (p.x + (x * sf) as i32, p.y + (y * sf) as i32);
        if let Some((sx, sy, sw, sh)) = anchor.with_winit_window(|ww| ww.current_monitor().map(|mon| (mon.position().x, mon.position().y, mon.size().width as i32, mon.size().height as i32))).flatten() {
            ox = ox.min(sx + sw - mw).max(sx);
            oy = oy.min(sy + sh - mh).max(sy);
        }
        m.window().set_position(slint::PhysicalPosition::new(ox, oy));
        // Le menu se ferme dès qu'il perd le focus (clic ailleurs, Alt+Tab).
        let seen = Cell::new(false);
        m.window().on_winit_window_event(move |win, ev| {
            use winit::event::WindowEvent as E;
            match ev {
                E::Focused(true) => {
                    seen.set(true);
                    #[cfg(windows)]
                    win.with_winit_window(win::style_popup);
                }
                E::Focused(false) if seen.get() => { Timer::single_shot(Duration::ZERO, || { let a = app(); if a.menu.window().is_visible() { a.close_menu(); } }); }
                _ => {}
            }
            let _ = win;
            EventResult::Propagate
        });
        let _ = m.show();
        m.window().with_winit_window(|ww| ww.focus_window());
        m.invoke_focus_menu();
    }

    /// Ferme le menu ; la note qu'il gardait active redevient inactive si elle n'a pas repris le focus.
    fn close_menu(&self) {
        self.hide_menu();
        let w = self.menu_target.borrow().clone();
        Timer::single_shot(Duration::ZERO, move || {
            let focus = w.upgrade().and_then(|nv| nv.borrow().ui()).and_then(|ui| ui.window().with_winit_window(|ww| ww.has_focus()));
            if focus == Some(false) { with(&w, |v| v.set_focused(false)); }
        });
    }

    fn hide_menu(&self) {
        if !self.menu.window().is_visible() { return; }
        let _ = self.menu.hide();
        self.menu_closed.set(Some((std::time::Instant::now(), self.menu_target.borrow().as_ptr(), self.menu_at.get())));
    }

    /// Le menu ouvert sur la note `w` (pas depuis le gestionnaire).
    fn menu_holds(&self, w: &std::rc::Weak<RefCell<NoteView>>) -> bool {
        self.menu.window().is_visible() && !self.menu.get_compact() && self.menu_target.borrow().ptr_eq(w)
    }

    /// Échap ou « Terminé » : le menu se ferme et la note reprend le focus.
    fn dismiss_menu(&self) {
        self.hide_menu();
        if self.menu.get_compact() { return; }
        if let Some(ui) = self.menu_target.borrow().upgrade().and_then(|nv| nv.borrow().ui()) {
            ui.window().with_winit_window(|ww| ww.focus_window());
        }
    }

    /// Couleur personnalisée choisie dans le sélecteur : appliquée tout de suite à la note, sans fermer le menu.
    fn menu_pick(&self, c: [u8; 3]) {
        self.menu.set_hex(format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]).into());
        let w = self.menu_target.borrow().clone();
        run(&w, |v| v.command(&format!("color-rgb:{:02X}{:02X}{:02X}", c[0], c[1], c[2])));
        self.menu.set_palette_index(7);
    }

    /// Affiche ou masque la fenêtre d'une note.
    fn toggle_open(&self, nv: &Rc<RefCell<NoteView>>) {
        if nv.borrow().ui.is_some() { self.close_note(nv) } else { self.open_window(nv, false); self.refresh_manager(); }
    }

    /// Commande choisie dans le menu : on le ferme, on rend le focus à la note, puis on l'exécute.
    fn menu_command(&self, c: slint::SharedString) {
        // Taille du texte : le menu reste ouvert pour enchaîner les clics.
        if matches!(c.as_str(), "smaller" | "bigger" | "default-size") {
            let w = self.menu_target.borrow().clone();
            run(&w, |v| v.command(&c));
            if let Some(nv) = w.upgrade() { self.menu.set_text_size(nv.borrow().note.font.round() as i32); }
            return;
        }
        // La note reprend le focus juste après (ou la commande la ferme) : pas de passage par « inactive ».
        self.hide_menu();
        let w = self.menu_target.borrow().clone();
        let compact = self.menu.get_compact();
        Timer::single_shot(Duration::ZERO, move || {
            let Some(nv) = w.upgrade() else { return };
            if c == "rename" && compact { app().manager.set_renaming_id(nv.borrow().note.id.as_str().into()); return; }
            if c == "toggle-open" { app().toggle_open(&nv); return; }
            if let Some(ui) = nv.borrow().ui() {
                ui.window().with_winit_window(|ww| ww.focus_window());
                if c == "rename" { ui.invoke_start_rename(); return; }
            }
            run(&w, |v| v.command(&c));
        });
    }

    pub fn new_note(&self, near: Option<&Rc<RefCell<NoteView>>>) {
        let (pos, color, system) = match near {
            Some(n) => { let n = n.borrow(); (n.note.pos.map(|p| [p[0] + 28.0, p[1] + 28.0]), n.note.color, n.note.system) }
            None => {
                let k = self.cascade.get();
                self.cascade.set((k + 1) % 8);
                (Some([140.0 + 28.0 * k as f32, 120.0 + 28.0 * k as f32]), store::PALETTE[0], false)
            }
        };
        let mut n = store::Note::new("", color, pos);
        n.system = system;
        let _ = n.save(&self.dir.borrow());
        let nv = NoteView::new(n);
        self.notes.borrow_mut().insert(0, nv.clone());
        self.open_window(&nv, true);
        self.refresh_manager();
    }

    pub fn close_note(&self, nv: &Rc<RefCell<NoteView>>) {
        let ui = {
            let mut v = nv.borrow_mut();
            v.note.open = false;
            v.save();
            v.focused = false;
            v.ui.take()
        };
        if let Some(ui) = ui { let _ = ui.hide(); }
        self.refresh_manager();
    }

    fn trash(&self, nv: &Rc<RefCell<NoteView>>) {
        self.close_note(nv);
        let id = nv.borrow().note.id.clone();
        let dir = self.dir.borrow().clone();
        let res = nv.borrow().note.trash(&dir);
        match res {
            Ok(()) => {
                self.notes.borrow_mut().retain(|n| !Rc::ptr_eq(n, nv));
                let mut note = store::Note::new("", [0; 3], None);
                std::mem::swap(&mut note, &mut nv.borrow_mut().note);
                note.id = id;
                note.open = true;
                let title = note.title();
                *self.trashed.borrow_mut() = Some(note);
                self.toast(&format!("« {title} » placée dans la corbeille"), true);
            }
            Err(e) => self.toast(&format!("Impossible de supprimer : {e}"), false),
        }
        self.refresh_manager();
    }

    fn undo_trash(&self) {
        let Some(note) = self.trashed.borrow_mut().take() else { return };
        let dir = self.dir.borrow().clone();
        if note.untrash(&dir).is_err() { let mut n = note; let _ = n.save(&dir); return self.restore(n); }
        self.restore(note);
    }

    fn restore(&self, note: store::Note) {
        let nv = NoteView::new(note);
        self.notes.borrow_mut().insert(0, nv.clone());
        self.open_window(&nv, true);
        self.toast("", false);
        self.refresh_manager();
    }

    fn toast(&self, msg: &str, undo: bool) {
        self.manager.set_toast(msg.into());
        self.manager.set_toast_undo(undo);
        if !msg.is_empty() {
            self.toast_timer.start(TimerMode::SingleShot, Duration::from_secs(6), || {
                let a = app();
                a.manager.set_toast("".into());
                a.trashed.borrow_mut().take();
            });
        }
    }

    fn show_manager(&self) {
        // Liste à jour avant l'affichage : pas d'image de l'ancienne liste.
        self.fill_manager();
        let _ = self.manager.show();
        self.manager.window().with_winit_window(|w| { w.set_minimized(false); w.focus_window(); });
    }

    fn show_all(&self) {
        let all: Vec<_> = self.notes.borrow().clone();
        for nv in &all { self.open_window(nv, false); }
        self.refresh_manager();
    }

    /// Met à jour la liste du gestionnaire (si elle est visible).
    pub fn refresh_manager(&self) {
        if self.manager.window().is_visible() { self.fill_manager(); }
    }

    fn fill_manager(&self) {
        let q = self.manager.get_query().to_lowercase();
        let items: Vec<NoteItem> = self.notes.borrow().iter().filter_map(|n| {
            let n = n.try_borrow().ok()?;
            let text = if n.ui.is_some() { n.doc.text() } else { n.note.text.clone() };
            let probe = store::Note { text, title: n.note.title.clone(), ..store::Note::new("", n.note.color, None) };
            let dark = self.manager.get_system_dark();
            (q.is_empty() || probe.text.to_lowercase().contains(&q) || probe.title.to_lowercase().contains(&q)).then(|| NoteItem {
                id: n.note.id.as_str().into(),
                title: probe.title().into(),
                preview: probe.preview().into(),
                color: note::color(n.note.paper(dark)),
                open: n.ui.is_some(),
            })
        }).collect();
        self.manager.set_total(self.notes.borrow().len() as i32);
        self.manager.set_folder(self.dir.borrow().display().to_string().into());
        self.manager_model.set_vec(items);
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn change_dir(&self, new: PathBuf) {
        // Même dossier sous un autre nom (casse, lien, chemin court) : sans ce test, les notes seraient enregistrées
        // puis effacées au même endroit.
        let same = |a: &std::path::Path, b: &std::path::Path| a == b || std::fs::canonicalize(a).ok().is_some_and(|a| std::fs::canonicalize(b).ok() == Some(a));
        if same(&new, &self.dir.borrow()) { return; }
        for nv in self.notes.borrow().iter() {
            let mut v = nv.borrow_mut();
            v.note.text = v.doc.text();
            if let Err(e) = v.note.save(&new) { drop(v); return self.toast(&format!("Dossier inutilisable : {e}"), false); }
        }
        let old = self.dir.replace(new.clone());
        for nv in self.notes.borrow().iter() {
            let name = format!("{}.md", nv.borrow().note.id);
            // N'efface l'ancien fichier que si la copie est bien là.
            if new.join(&name).is_file() { let _ = std::fs::remove_file(old.join(&name)); }
        }
        match store::set_notes_dir(&new) {
            Ok(()) => self.toast("Notes déplacées dans le nouveau dossier", false),
            Err(e) => self.toast(&format!("Réglage non enregistré : {e}"), false),
        }
        self.refresh_manager();
    }

    fn save_all(&self) {
        for nv in self.notes.borrow().iter() { if let Ok(mut v) = nv.try_borrow_mut() { v.save(); } }
    }

    fn quit(&self) {
        self.save_all();
        let _ = slint::quit_event_loop();
    }
}

/// Appelle la vue puis exécute l'action demandée, une fois l'emprunt relâché.
fn run(w: &std::rc::Weak<RefCell<NoteView>>, f: impl FnOnce(&mut NoteView) -> Option<Act>) {
    if let Some(Some(act)) = with(w, f) { act_on(w, act); }
}

fn act_on(w: &std::rc::Weak<RefCell<NoteView>>, act: Act) {
    let Some(nv) = w.upgrade() else { return };
    let a = app();
    let ui = nv.borrow().ui();
    match act {
        Act::Context(x, y) => if let Some(ui) = ui { a.open_menu(&nv, ui.window(), x, y + ui.get_header_h(), false) },
        Act::FormatMenu | Act::MoreMenu => if let Some(ui) = ui {
            let w = ui.window().size().to_logical(ui.window().scale_factor()).width;
            a.open_menu(&nv, ui.window(), w - if matches!(act, Act::FormatMenu) { 150.0 } else { 90.0 }, ui.get_header_h() - 2.0, false)
        },
        Act::New => a.new_note(Some(&nv)),
        Act::Close => a.close_note(&nv),
        Act::Trash => a.trash(&nv),
        Act::Manager => a.show_manager(),
        Act::Open(u) => if let Some(u) = web_link(&u) { open_url(&u) },
        Act::Recolor => a.refresh_manager(),
    }
}

fn main() {
    #[cfg(windows)]
    if !win::single_instance(|| { let _ = slint::invoke_from_event_loop(|| { let a = app(); a.show_all(); a.show_manager(); }); }) {
        return;
    }
    let selected = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attrs| {
            let kind = NOTE_WINDOW.with(|f| f.get());
            if kind == 0 { return attrs; }
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                let attrs = attrs.with_skip_taskbar(true).with_class_name(win::POPUP_CLASS);
                if kind == 1 { attrs.with_owner_window(win::owner()) } else { attrs }
            }
            #[cfg(not(windows))]
            attrs
        })
        .select();
    if let Err(e) = selected { eprintln!("Stick-It : {e}"); return; }
    #[cfg(windows)]
    win::hide_until_painted();

    let dir = store::notes_dir();
    let mut loaded = store::load_dir(&dir);
    if loaded.is_empty() {
        let mut n = store::Note::new(WELCOME, store::PALETTE[0], Some([140.0, 120.0]));
        n.size = [320.0, 340.0];
        let _ = n.save(&dir);
        loaded.push(n);
    }
    loaded.reverse(); // les plus récentes d'abord dans la liste
    let manager = Manager::new().expect("fenêtre principale");
    let manager_model = Rc::new(VecModel::default());
    let menu = popup_window(2, MenuWindow::new).expect("fenêtre du menu");
    menu.set_swatches(ModelRc::new(VecModel::from(store::PALETTE.iter().map(|c| note::color(*c)).collect::<Vec<_>>())));
    manager.set_notes(ModelRc::from(manager_model.clone()));
    manager.set_can_pick_folder(cfg!(windows));
    let application = Rc::new(App {
        dir: RefCell::new(dir),
        notes: RefCell::new(loaded.into_iter().map(NoteView::new).collect()),
        fonts: Rc::new(RefCell::new(text::Fonts::load())),
        manager,
        manager_model,
        menu,
        menu_target: RefCell::new(std::rc::Weak::new()),
        menu_closed: Cell::new(None),
        menu_at: Cell::new((0, 0)),
        trashed: RefCell::new(None),
        toast_timer: Timer::default(),
        cascade: Cell::new(0),
        #[cfg(windows)]
        _tray: {
            let t = Tray::new().expect("icône de notification");
            t.set_autostart(win::autostart());
            t.on_command(|c| tray_command(&c));
            t
        },
    });
    APP.with(|a| *a.borrow_mut() = Some(application.clone()));

    application.menu.on_dismiss(|| app().dismiss_menu());
    application.menu.on_command(|c| app().menu_command(c));
    application.menu.on_picking_changed(|| {
        // Le sélecteur de couleur est plus haut que le menu compact : la fenêtre s'agrandit le temps du choix.
        let m = &app().menu;
        let h = if m.get_picking() { m.get_content_h().max(m.get_picker_h()) } else { m.get_content_h() };
        m.window().set_size(slint::LogicalSize::new(m.get_menu_w(), h));
    });
    application.menu.on_pick(|c| app().menu_pick([c.red(), c.green(), c.blue()]));
    application.menu.on_hex_entered(|t| {
        if let Some(rgb) = store::parse_hex(t.trim()) { let a = app(); set_picker(&a.menu, rgb); a.menu_pick(rgb); }
    });
    let m = &application.manager;
    m.on_new_note(|| app().new_note(None));
    m.on_open_note(|id| { let a = app(); if let Some(nv) = a.find(&id) { a.open_window(&nv, true); a.refresh_manager(); } });
    m.on_toggle_note(|id| { let a = app(); if let Some(nv) = a.find(&id) { a.toggle_open(&nv); } });
    m.on_context_note(|id, x, y| { let a = app(); if let Some(nv) = a.find(&id) { a.open_menu(&nv, a.manager.window(), x, y, true); } });
    m.on_rename_note(|id, name| {
        let a = app();
        // Validé puis perdu le focus : le second appel ne fait rien.
        if a.manager.get_renaming_id() != id { return; }
        a.manager.set_renaming_id("".into());
        if let Some(nv) = a.find(&id) { nv.borrow_mut().set_title(&name); }
        a.refresh_manager();
    });
    m.on_cancel_rename(|| app().manager.set_renaming_id("".into()));
    m.on_trash_note(|id| { let a = app(); if let Some(nv) = a.find(&id) { a.trash(&nv); } });
    m.on_undo_trash(|| app().undo_trash());
    m.on_search(|_| app().refresh_manager());
    m.on_show_all(|| app().show_all());
    m.on_open_folder(|| open_url(&app().dir.borrow().display().to_string()));
    m.on_pick_folder(|| {
        #[cfg(windows)]
        {
            let a = app();
            let cur = a.dir.borrow().clone();
            if let Some(p) = win::pick_folder(&cur) { a.change_dir(p); }
        }
    });
    m.window().on_close_requested(|| {
        // Fermer le gestionnaire ne ferme pas les notes. Sans icône de notification (hors Windows), on quitte
        // si plus aucune note n'est ouverte.
        let a = app();
        if !cfg!(windows) && a.notes.borrow().iter().all(|n| n.borrow().ui.is_none()) { a.quit(); }
        slint::CloseRequestResponse::HideWindow
    });

    let open: Vec<_> = application.notes.borrow().iter().filter(|n| n.borrow().note.open).cloned().collect();
    for nv in &open { application.open_window(nv, false); }
    if open.is_empty() { application.show_manager(); }
    #[cfg(not(windows))]
    if std::env::var_os("STICKIT_MANAGER").is_some() { application.show_manager(); }

    let _ = slint::run_event_loop_until_quit();
    application.save_all();
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_links_open() {
        for (u, ok) in [("https://a.fr/x", Some("https://a.fr/x")), ("HTTP://A.FR", Some("HTTP://A.FR")), ("mailto:a@b.fr", Some("mailto:a@b.fr")),
            ("exemple.fr/page", Some("https://exemple.fr/page")), ("cmd.exe", Some("https://cmd.exe")), ("C:\\Windows\\cmd.exe", None),
            ("file:///C:/x.exe", None), ("javascript:alert(1)", None), ("ms-settings:", None), ("\\\\serveur\\x.exe", None), ("..\\x.bat", None), ("x", None)] {
            assert_eq!(super::web_link(u).as_deref(), ok, "{u}");
        }
    }
}

#[cfg(windows)]
fn tray_command(c: &str) {
    let a = app();
    match c {
        "new" => a.new_note(None),
        "show-all" => a.show_all(),
        "manager" => a.show_manager(),
        "autostart" => { win::set_autostart(!win::autostart()); a._tray.set_autostart(win::autostart()); }
        "quit" => a.quit(),
        _ => {}
    }
}

/// Réglages de la fenêtre native d'une note. Slint ne crée la fenêtre winit qu'une fois la boucle
/// d'événements lancée : on les applique donc au premier événement winit reçu.
fn setup_note_window(ww: &winit::window::Window, color: [u8; 3], pinned: bool) {
    ww.set_ime_allowed(true);
    #[cfg(windows)]
    win::style_note(ww, note::border_of(color), pinned);
    #[cfg(not(windows))]
    let _ = (color, pinned);
    // Note hors de tout écran (écran débranché) : on la ramène sur l'écran principal.
    if let (Ok(p), Some(m)) = (ww.outer_position(), ww.primary_monitor()) {
        let on_screen = ww.available_monitors().any(|m| {
            let (mp, ms) = (m.position(), m.size());
            p.x + 40 >= mp.x && p.y >= mp.y - 10 && p.x + 40 < mp.x + ms.width as i32 && p.y + 20 < mp.y + ms.height as i32
        });
        if !on_screen { ww.set_outer_position(winit::dpi::PhysicalPosition::new(m.position().x + 120, m.position().y + 120)); }
    }
}
