//! The application: all the notes, and everything that involves more than one of them.
//!
//! - `note_windows`: opens, hides and creates the windows of the notes.
//! - `context_menu`: the menu of a note.
//! - `notes_list`: the window that lists the notes, and the trash.
//! - `placement`: positions on the screens.
//! - `sync`: changes made to the files by other computers or programs.
mod context_menu;
mod note_windows;
mod notes_list;
mod placement;
mod sync;

use crate::note::{NoteView, Request, SharedNote, clipboard, with_note};
use crate::platform::{self, WindowKind};
use crate::storage::folder::{Folder, LoadedFile};
use crate::storage::local_state::{self, LocalState};
use crate::storage::store::NoteStore;
use crate::storage::{NoteContent, WindowLayout};
use crate::text::Fonts;
use crate::{ListWindow, MessageWindow, NoteCard, NoteWindow, diagnostics, links};
use context_menu::ContextMenu;
use note_windows::Focus;
use notes_list::TrashedNote;
pub use placement::Area;
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

const WELCOME: &str = "# Welcome to Stick-It\n\n\
    Just write: **markdown** is formatted as you type.\n\n\
    - [ ] Click a box to check it\n\
    - [ ] Select some text to format it\n\
    - [ ] Right-click for more options\n\n\
    > Notes are saved automatically.";
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(600);
/// In a folder full of ordinary markdown files, opening a window for each one would cover the screen.
const MAX_FOREIGN_NOTES_SHOWN: usize = 10;

pub struct App {
    /// The most recent first.
    notes: RefCell<Vec<SharedNote>>,
    store: RefCell<NoteStore>,
    /// Incremented when another folder is chosen, to ignore what the previous one still has to say.
    folder_generation: Cell<u32>,
    pub fonts: RefCell<Fonts>,
    list: ListWindow,
    cards: Rc<VecModel<NoteCard>>,
    menu: ContextMenu,
    last_trashed: RefCell<Option<TrashedNote>>,
    /// The note that must keep the focus while others appear by themselves, and since when.
    protected_focus: Cell<Option<(slint::Weak<NoteWindow>, Instant)>>,
    /// The user was already told that some notes cannot be saved, and wants to quit anyway.
    quits_without_saving: Cell<bool>,
    /// Created the first time it is needed.
    message_window: RefCell<Option<MessageWindow>>,
    message_timer: Timer,
    layout_timer: Timer,
    /// `None` when the desktop has no notification area.
    tray_icon: Option<crate::TrayIcon>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
    /// Kind of the window being created.
    static WINDOW_KIND: Cell<WindowKind> = const { Cell::new(WindowKind::Standard) };
}

pub fn app() -> Rc<App> {
    APP.with_borrow(|app| app.clone().expect("the application is started"))
}

/// Runs `action` after the current event, when nothing is borrowed any more.
fn defer(action: impl FnOnce() + 'static) {
    Timer::single_shot(Duration::ZERO, action);
}

/// Creates a window of a given kind. The attributes of the native window are chosen when the component is created, not
/// when it is shown.
fn create_window<T>(
    kind: WindowKind,
    create: impl FnOnce() -> Result<T, slint::PlatformError>,
) -> Result<T, slint::PlatformError> {
    WINDOW_KIND.set(kind);
    let window = create();
    WINDOW_KIND.set(WindowKind::Standard);
    window
}

/// Shows the notes, and returns when the application must stop.
pub fn run() -> Result<(), slint::PlatformError> {
    platform::prepare_environment();
    let wake_up = || {
        let _ = slint::invoke_from_event_loop(|| {
            app().raise_shown_notes();
            app().show_list();
        });
    };
    // First, because it must come before any other thread.
    platform::watch_session_end(|| {
        // Windows calls this from the thread of the application, and stops the process as soon as it returns. Linux
        // calls it from another thread.
        if APP.with_borrow(Option::is_some) {
            app().save_everything();
        } else {
            let _ = slint::invoke_from_event_loop(|| {
                app().save_everything();
                let _ = slint::quit_event_loop();
            });
        }
    });
    if !platform::claim_single_instance(wake_up) {
        return Ok(());
    }
    diagnostics::report_crashes();
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| platform::window_attributes(attributes, WINDOW_KIND.get()))
        .select()?;
    crate::text::register_interface_fonts();
    platform::hide_windows_until_painted();

    let app = App::start()?;
    APP.set(Some(app.clone()));
    app.show_first_windows();
    slint::run_event_loop_until_quit()?;
    app.save_everything();
    clipboard::close();
    Ok(())
}

/// Watches a folder; the changes made by others are handled by `App::handle_folder_event`.
fn start_store(folder: Folder, generation: u32) -> NoteStore {
    NoteStore::start(folder, move |event| {
        let _ = slint::invoke_from_event_loop(move || {
            let app = app();
            if app.folder_generation.get() == generation {
                app.handle_folder_event(event);
            }
        });
    })
}

/// Creates the notes read from a folder.
fn notes_from_files(files: Vec<LoadedFile>, layouts: &HashMap<String, WindowLayout>) -> Vec<SharedNote> {
    let parsed: Vec<_> = files.into_iter().map(|file| (NoteContent::parse(&file.file), file)).collect();
    let foreign_count = parsed.iter().filter(|(note, _)| !note.has_stickit_header).count();
    let notes = parsed.into_iter().map(|(note, file)| {
        let is_listed_only = !note.has_stickit_header && foreign_count > MAX_FOREIGN_NOTES_SHOWN;
        let default_layout = WindowLayout { open: !is_listed_only, ..WindowLayout::default() };
        let layout = layouts.get(&file.id).copied().or(note.layout).unwrap_or(default_layout);
        NoteView::new(file.id, note.content, layout, file.version)
    });
    // Identifiers start with the date of creation: the most recent first.
    notes.rev().collect()
}

impl App {
    fn start() -> Result<Rc<App>, slint::PlatformError> {
        let path = local_state::notes_folder();
        let is_missing = !path.is_dir();
        let is_first_start = is_missing && local_state::is_first_start();
        let mut folder = Folder::new(path.clone(), LocalState::for_folder(&path));
        let (files, skipped) = folder.load();
        let notes = notes_from_files(files, &folder.local().load_layouts());
        if is_first_start {
            let _ = std::fs::create_dir_all(&path);
        }

        let list = ListWindow::new()?;
        let cards = Rc::new(VecModel::default());
        list.set_notes(ModelRc::from(cards.clone()));
        list.set_can_pick_folder(platform::has_folder_picker());
        list.set_is_folder_missing(is_missing && !is_first_start);
        let app = Rc::new(App {
            notes: RefCell::new(notes),
            store: RefCell::new(start_store(folder, 0)),
            folder_generation: Cell::new(0),
            fonts: RefCell::new(Fonts::load()),
            list,
            cards,
            menu: ContextMenu::new()?,
            last_trashed: RefCell::new(None),
            protected_focus: Cell::new(None),
            quits_without_saving: Cell::new(false),
            message_window: RefCell::new(None),
            message_timer: Timer::default(),
            layout_timer: Timer::default(),
            // An application without its icon is better than none.
            tray_icon: platform::has_tray_icon().then(create_tray_icon).and_then(Result::ok),
        });
        if is_first_start {
            let content = NoteContent { text: WELCOME.into(), ..NoteContent::default() };
            app.add_new_note(content, WindowLayout { size: [330.0, 350.0], ..WindowLayout::default() });
        }
        app.connect_list();
        app.show_skipped_files(skipped);
        Ok(app)
    }

    fn show_first_windows(&self) {
        let shown: Vec<SharedNote> =
            self.notes.borrow().iter().filter(|note| note.borrow().layout.open).cloned().collect();
        for note in &shown {
            self.show_note(note, Focus::Window);
        }
        let is_in_background =
            self.tray_icon.is_some() && std::env::args_os().any(|option| option == platform::BACKGROUND_OPTION);
        // `STICKIT_SHOW_LIST`: for screenshots.
        if (shown.is_empty() && !is_in_background) || std::env::var_os("STICKIT_SHOW_LIST").is_some() {
            self.show_list();
        }
        self.merge_conflict_copies();
    }

    pub fn store(&self) -> Ref<'_, NoteStore> {
        self.store.borrow()
    }

    fn find_note(&self, id: &str) -> Option<SharedNote> {
        self.notes.borrow().iter().find(|note| note.borrow().id == id).cloned()
    }

    /// The place of a window changed: it is saved once it stops moving.
    pub fn schedule_layout_save(&self) {
        self.layout_timer.start(TimerMode::SingleShot, LAYOUT_SAVE_DELAY, || app().save_layouts());
    }

    fn save_layouts(&self) {
        self.layout_timer.stop();
        let notes = self.notes.borrow();
        let layouts = notes.iter().filter_map(|note| {
            let note = note.try_borrow().ok()?;
            Some((note.id.clone(), note.layout))
        });
        self.store().save_layouts(layouts.collect());
    }

    fn save_everything(&self) {
        let store = self.store();
        // The end of the session may come while a note is in use.
        for note in self.notes.borrow().iter() {
            let Ok(mut note) = note.try_borrow_mut() else { continue };
            if note.has_unsaved_changes() {
                note.save(&store);
            }
        }
        self.save_layouts();
        store.finish_saves();
    }

    /// Last chance before the process stops because of a bug. Some notes may be in use: the others are saved.
    pub fn rescue_notes() {
        let Ok(Some(app)) = APP.try_with(|app| app.try_borrow().ok()?.clone()) else { return };
        let (Ok(store), Ok(notes)) = (app.store.try_borrow(), app.notes.try_borrow()) else { return };
        for note in notes.iter().filter_map(|note| note.try_borrow().ok()).filter(|note| note.has_unsaved_changes()) {
            store.save(&note.id, note.content().serialize(), note.file_version);
        }
        store.finish_saves();
    }

    fn quit(&self) {
        self.save_everything();
        // The background thread may have reported failures: they are handled first.
        defer(|| {
            let app = app();
            let has_failures = app.notes.borrow().iter().any(|note| note.borrow().has_unsaved_changes());
            if has_failures && !app.quits_without_saving.replace(true) {
                app.show_list();
                app.show_message("Some notes could not be saved. Quit again to lose the changes.");
            } else {
                let _ = slint::quit_event_loop();
            }
        });
    }

    /// Without an icon in the notification area, nothing could bring the application back.
    fn quit_if_nothing_is_shown(&self) {
        let has_window = self.list.window().is_visible()
            || self.is_message_window_visible()
            || self.notes.borrow().iter().any(|n| n.borrow().is_shown());
        if self.tray_icon.is_none() && !has_window {
            self.quit();
        }
    }

    fn is_same_folder(&self, other: &Path) -> bool {
        let store = self.store();
        let folder = store.folder();
        // The same folder may have several names (upper case, link, short path).
        let real_path = |path: &Path| std::fs::canonicalize(path).ok();
        folder.path() == other || real_path(other).is_some_and(|other| real_path(folder.path()) == Some(other))
    }
}

/// Runs an action on a note, then what it asks from the application, once the note is no longer borrowed.
fn run_on_note(note: &Weak<RefCell<NoteView>>, action: impl FnOnce(&mut NoteView) -> Option<Request>) {
    if let Some(Some(request)) = with_note(note, action) {
        handle_request(note, request);
    }
}

fn handle_request(note: &Weak<RefCell<NoteView>>, request: Request) {
    let Some(note) = note.upgrade() else { return };
    let app = app();
    match request {
        Request::OpenContextMenu { x, y } => app.open_context_menu(&note, x, y),
        Request::OpenFormatMenu => app.open_format_menu(&note),
        Request::OpenNoteMenu => app.open_note_menu(&note),
        Request::NewNote => app.create_note(Some(&note)),
        Request::Hide => app.hide_note(&note),
        Request::Trash => app.trash_note(&note),
        Request::Print => print_note(&note),
        Request::ShowList => app.show_list(),
        Request::SearchNotes => {
            app.show_list();
            app.list.invoke_focus_search();
        }
        Request::OpenLink(link) => {
            if let Some(address) = links::safe_address(&link) {
                platform::open(&address);
            }
        }
        Request::UpdateList => app.update_list(),
        Request::ShowMessage(message) => {
            app.show_list();
            app.show_message(message);
        }
    }
}

/// Makes a PDF of the note, and opens it in the application that shows PDF files: the user prints it from there.
fn print_note(note: &SharedNote) {
    let printout = note.borrow().printout();
    std::thread::spawn(move || {
        let result = printout.save();
        let _ = slint::invoke_from_event_loop(move || match result {
            Ok(path) => platform::open(&path.to_string_lossy()),
            Err(error) => {
                app().show_list();
                app().show_message(&format!("The note cannot be printed: {error}"));
            }
        });
    });
}

fn create_tray_icon() -> Result<crate::TrayIcon, slint::PlatformError> {
    let icon = crate::TrayIcon::new()?;
    icon.set_icon_size(platform::tray_icon_size());
    icon.set_starts_with_session(platform::starts_with_session());
    icon.on_new_note(|| app().create_note(None));
    icon.on_show_all_notes(|| app().show_all_notes());
    icon.on_show_list(|| app().show_list());
    icon.on_toggle_starts_with_session(|| {
        platform::set_starts_with_session(!platform::starts_with_session());
        if let Some(icon) = &app().tray_icon {
            icon.set_starts_with_session(platform::starts_with_session());
        }
    });
    icon.on_quit(|| app().quit());
    Ok(icon)
}
