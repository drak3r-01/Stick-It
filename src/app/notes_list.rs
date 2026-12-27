//! The window that lists the notes, the trash, and the choice of the notes folder.
use super::note_windows::Focus;
use super::{App, app, defer, notes_from_files, start_store};
use crate::NoteCard;
use crate::colors;
use crate::note::{NoteView, SharedNote};
use crate::platform;
use crate::storage::folder::{Event, Folder};
use crate::storage::local_state::{self, LocalState};
use crate::storage::{NoteContent, WindowLayout};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Model, TimerMode};
use std::path::PathBuf;
use std::time::Duration;

const MESSAGE_DURATION: Duration = Duration::from_secs(6);

/// The last note moved to the trash, to undo it.
pub(super) struct TrashedNote {
    id_in_trash: String,
    layout: WindowLayout,
}

impl App {
    pub(super) fn connect_list(&self) {
        /// Calls a method of the application with the note of a card.
        fn on_note(action: impl Fn(&App, &SharedNote) + 'static) -> impl Fn(slint::SharedString) + 'static {
            move |id| {
                let app = app();
                if let Some(note) = app.find_note(&id) {
                    action(&app, &note);
                }
            }
        }
        let list = &self.list;
        list.on_new_note(|| app().create_note(None));
        list.on_open_note(on_note(|app, note| {
            app.show_note(note, Focus::Text);
            app.update_list();
        }));
        list.on_toggle_note(on_note(App::toggle_note));
        list.on_trash_note(on_note(App::trash_note));
        list.on_open_note_menu(|id, x, y| {
            let app = app();
            if let Some(note) = app.find_note(&id) {
                app.open_list_menu(&note, x, y);
            }
        });
        list.on_rename_note(|id, name| {
            let app = app();
            // Enter, then the loss of the focus, both end the renaming.
            if app.list.get_renamed_note() != id {
                return;
            }
            app.list.set_renamed_note("".into());
            if let Some(note) = app.find_note(&id) {
                note.borrow_mut().rename(&name);
            }
            defer(|| self::app().update_list());
        });
        list.on_restore_note(|id| app().restore_note(&id, None));
        list.on_undo_trash(|| {
            let app = app();
            let trashed = app.last_trashed.take();
            if let Some(trashed) = trashed {
                app.restore_note(&trashed.id_in_trash, Some(trashed.layout));
            }
        });
        list.on_filter_changed(|| app().update_list());
        list.on_open_folder(|| {
            let path = app().store().folder().path().display().to_string();
            platform::open(&path);
        });
        list.on_pick_folder(|| {
            let current = app().store().folder().path().to_path_buf();
            platform::pick_folder(&current, |folder| {
                let _ = slint::invoke_from_event_loop(|| app().move_to_folder(folder));
            });
        });
        list.on_desktop_theme_changed(|| {
            defer(|| {
                app().style_list();
                app().update_list();
            })
        });
        list.window().on_close_requested(|| {
            defer(|| app().quit_if_nothing_is_shown());
            slint::CloseRequestResponse::HideWindow
        });
        let is_styled = std::cell::Cell::new(false);
        list.window().on_winit_window_event(move |_, _| {
            if !is_styled.replace(true) {
                app().style_list();
            }
            EventResult::Propagate
        });
    }

    fn style_list(&self) {
        let background = self.list.get_background_color();
        let background = [background.red(), background.green(), background.blue()];
        self.list.window().with_winit_window(|window| platform::style_list_window(window, background));
    }

    pub(super) fn show_list(&self) {
        // Before showing the window, otherwise it would show the previous list for a moment.
        self.fill_list();
        let _ = self.list.show();
        self.list.window().with_winit_window(|window| {
            window.set_minimized(false);
            window.focus_window();
        });
    }

    /// Shows the current notes, if the list is visible.
    pub fn update_list(&self) {
        // While a note is being renamed, new cards would lose what is typed.
        if self.list.window().is_visible() && self.list.get_renamed_note().is_empty() {
            self.fill_list();
        }
    }

    fn fill_list(&self) {
        let list = &self.list;
        let search = list.get_search_text().to_lowercase();
        let is_dark = list.get_is_desktop_dark();
        let card = |id: &str, content: &NoteContent, is_shown: bool| {
            let is_found = search.is_empty()
                || content.title.to_lowercase().contains(&search)
                || content.text.to_lowercase().contains(&search);
            let paper = content.paper(is_dark);
            is_found.then(|| NoteCard {
                id: id.into(),
                title: content.display_title().into(),
                preview: content.preview().into(),
                paper: colors::to_slint(paper),
                ink: colors::to_slint(colors::ink_on(paper)),
                is_shown,
                is_pinned: content.pinned,
            })
        };
        let cards: Vec<NoteCard> = if list.get_shows_trash() {
            let trashed = self.store().folder().list_trash();
            trashed.iter().filter_map(|file| card(&file.id, &NoteContent::parse(&file.file).content, false)).collect()
        } else {
            let notes = self.notes.borrow();
            let notes = notes.iter().filter_map(|note| note.try_borrow().ok());
            notes.filter_map(|note| card(&note.id, &note.content(), note.is_shown())).collect()
        };
        list.set_note_count(self.notes.borrow().len() as i32);
        list.set_folder(self.store().folder().path().display().to_string().into());
        if !self.cards.iter().eq(cards.iter().cloned()) {
            self.cards.set_vec(cards);
        }
    }

    /// Shows a message for a few seconds at the bottom of the list.
    pub(super) fn show_message(&self, message: &str) {
        self.list.set_can_undo_trash(self.last_trashed.borrow().is_some());
        self.list.set_message(message.into());
        self.message_timer.start(TimerMode::SingleShot, MESSAGE_DURATION, || app().clear_message());
    }

    fn clear_message(&self) {
        self.list.set_message("".into());
        self.last_trashed.take();
    }

    pub(super) fn show_skipped_files(&self, count: usize) {
        if count > 0 {
            self.show_message(&format!("{count} file(s) skipped: too big, or not text"));
        }
    }

    // ---------- Trash ----------

    pub(super) fn trash_note(&self, note: &SharedNote) {
        let (id, title, layout) = {
            let mut note = note.borrow_mut();
            if note.has_unsaved_changes() {
                note.save(&self.store());
            }
            (note.id.clone(), note.content().display_title(), note.layout)
        };
        let result = self.store().folder().trash(&id);
        match result {
            Ok(id_in_trash) => {
                self.notes.borrow_mut().retain(|other| !std::rc::Rc::ptr_eq(other, note));
                *self.last_trashed.borrow_mut() = Some(TrashedNote { id_in_trash, layout });
                self.show_message(&format!("“{title}” moved to the trash"));
                self.hide_note(note);
            }
            Err(error) => {
                self.show_list();
                self.show_message(&format!("The note cannot be deleted: {error}"));
            }
        }
    }

    fn restore_note(&self, id_in_trash: &str, layout: Option<WindowLayout>) {
        let restored = self.store().folder().restore(id_in_trash);
        match restored {
            Ok(file) => {
                let content = NoteContent::parse(&file.file).content;
                let note = NoteView::new(file.id, content, layout.unwrap_or_default(), file.version);
                self.notes.borrow_mut().insert(0, note.clone());
                self.clear_message();
                self.show_note(&note, Focus::Text);
            }
            Err(error) => self.show_message(&format!("The note cannot be restored: {error}")),
        }
        self.update_list();
    }

    // ---------- Notes folder ----------

    /// Moves the notes to another folder, and shows the ones it already contains.
    fn move_to_folder(&self, path: PathBuf) {
        if self.is_same_folder(&path) {
            return;
        }
        self.save_everything();
        let mut target = Folder::new(path.clone(), LocalState::for_folder(&path));
        let (existing, skipped) = target.load();
        let notes = self.notes.borrow().clone();
        // First copy everything, without touching the originals.
        let (mut new_ids, mut written) = (vec![], Vec::<String>::new());
        for note in &notes {
            let note = note.borrow();
            let file = note.content().serialize();
            let is_already_there = existing.iter().any(|other| other.id == note.id && other.file == file);
            let id = if is_already_there { note.id.clone() } else { target.free_id(&note.id) };
            if let Some(Event::SaveFailed { error, .. }) = target.save(&id, &file, 0) {
                written.iter().for_each(|id| target.take_back(id));
                return self.show_message(&format!("This folder cannot be used: {error}"));
            }
            if !is_already_there {
                written.push(id.clone());
            }
            new_ids.push(id);
        }
        if let Err(error) = local_state::choose_folder(&path) {
            written.iter().for_each(|id| target.take_back(id));
            return self.show_message(&format!("The new folder cannot be remembered: {error}"));
        }
        let others = existing.into_iter().filter(|file| !new_ids.contains(&file.id)).collect();
        let others = notes_from_files(others, &target.local().load_layouts());

        let generation = self.folder_generation.get() + 1;
        self.folder_generation.set(generation);
        let previous = self.store.replace(start_store(target, generation));
        for (note, new_id) in std::iter::zip(&notes, new_ids) {
            let mut note = note.borrow_mut();
            // The originals go to the trash of the previous folder.
            let _ = previous.folder().trash(&note.id);
            note.id = new_id;
            note.file_version = 0;
        }
        drop(previous);
        self.notes.borrow_mut().extend(others.iter().cloned());
        for note in others.iter().filter(|note| note.borrow().layout.open) {
            self.show_note(note, Focus::Window);
        }
        self.list.set_is_folder_missing(false);
        self.save_layouts();
        self.show_message("Your notes are now in this folder");
        self.show_skipped_files(skipped);
        self.update_list();
    }
}
