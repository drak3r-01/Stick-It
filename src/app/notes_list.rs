//! The window that lists the notes, the trash, and the choice of the notes folder.
use super::note_windows::Focus;
use super::{App, Area, app, create_window, defer, notes_from_files, start_store};
use crate::colors;
use crate::editor::markdown;
use crate::note::{NoteView, SharedNote};
use crate::platform::{self, WindowKind};
use crate::storage::folder::{Event, Folder};
use crate::storage::local_state::{self, LocalState};
use crate::storage::store::NoteStore;
use crate::storage::{NoteContent, WindowLayout};
use crate::text::{self, Theme};
use crate::{CardPictures, MessageWindow, NoteCard, NoteWindow};
use slint::winit_030::winit::{dpi, window::Window};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Image, Model, PhysicalPosition, PhysicalSize, TimerMode};
use std::cell::Cell;
use std::path::PathBuf;
use std::time::Duration;

const MESSAGE_DURATION: Duration = Duration::from_secs(6);
const MAX_MESSAGE_WIDTH: f32 = 360.0;

/// The last note moved to the trash, to undo it.
pub(super) struct TrashedNote {
    id_in_trash: String,
    layout: WindowLayout,
}

/// Where a note is, in physical pixels.
struct Place {
    center: [i32; 2],
    screen: Area,
    scale: f32,
}

impl Place {
    fn of(window: &NoteWindow) -> Option<Self> {
        let place = window.window().with_winit_window(|window| {
            let (position, size) = (window.outer_position().ok()?, window.outer_size());
            Some(Place {
                center: [position.x + size.width as i32 / 2, position.y + size.height as i32 / 2],
                screen: platform::work_area(&window.current_monitor()?),
                scale: window.scale_factor() as f32,
            })
        });
        place?
    }
}

/// Windows opens the list under the taskbar when the screen is small. Linux window managers place it well.
fn keep_above_taskbar(window: &Window) {
    let (Ok(position), Some(screen)) = (window.outer_position(), window.current_monitor()) else { return };
    if !cfg!(windows) {
        return;
    }
    let (area, outer, inner) = (platform::work_area(&screen), window.outer_size(), window.inner_size());
    let frame = outer.height - inner.height;
    let height = outer.height.min((area.bottom - area.top) as u32);
    if height < outer.height {
        let _ = window.request_inner_size(dpi::PhysicalSize::new(inner.width, height - frame));
    }
    let [x, y] = area.fit([position.x, position.y], [outer.width as i32, height as i32]);
    window.set_outer_position(dpi::PhysicalPosition::new(x, y));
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
        list.on_empty_trash(|| {
            let app = app();
            let result = app.store().folder().empty_trash();
            match result {
                Ok(()) => app.clear_message(),
                Err(error) => app.show_message(&format!("Some notes cannot be deleted: {error}")),
            }
            app.update_list();
        });
        list.on_find_folder(|| app().find_folder());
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
        let pictures = list.global::<CardPictures>();
        pictures.on_title(|title, paper, scale, width| {
            let theme = Theme::on_paper(colors::from_slint(paper), (14.0 * scale).round());
            let height = (20.0 * scale).round() as u32;
            Image::from_rgb8(text::draw_title(&mut app().fonts.borrow_mut(), &title, &theme, width as u32, height))
        });
        pictures.on_preview(|markdown, paper, scale, width, height| {
            let theme = Theme::on_paper(colors::from_slint(paper), (12.0 * scale).round());
            let (width, height) = (width as u32, height as u32);
            Image::from_rgb8(text::draw_miniature(&mut app().fonts.borrow_mut(), &markdown, &theme, width, height))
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
        let is_styled = Cell::new(false);
        list.window().on_winit_window_event(move |_, _| {
            if !is_styled.replace(true) {
                app().style_list();
                app().list.window().with_winit_window(keep_above_taskbar);
            }
            EventResult::Propagate
        });
    }

    fn style_list(&self) {
        let background = colors::from_slint(self.list.get_background_color());
        self.list.window().with_winit_window(|window| platform::style_list_window(window, background));
    }

    pub(super) fn show_list(&self) {
        // Before showing the window, otherwise it would show the previous list for a moment.
        self.fill_list();
        self.hide_message_window();
        let _ = self.list.show();
        self.list.window().with_winit_window(|window| {
            window.set_minimized(false);
            window.focus_window();
        });
        self.list.invoke_focus_cards();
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
        let background = colors::from_slint(list.get_background_color());
        let shows_trash = list.get_shows_trash();
        let card = |id: &str, content: &NoteContent, is_shown: bool| {
            let is_found = search.is_empty()
                || content.title.to_lowercase().contains(&search)
                || content.text.to_lowercase().contains(&search);
            if !is_found {
                return None;
            }
            let is_faded = !is_shown && !shows_trash;
            // Hidden notes are paler.
            let paper = content.paper(is_dark);
            let paper = if is_faded { colors::blend(paper, background, 0.42) } else { paper };
            let (tasks_done, task_count) = markdown::count_tasks(content.text.lines());
            Some(NoteCard {
                id: id.into(),
                title: content.display_title().into(),
                preview: content.preview().into(),
                paper: colors::to_slint(paper),
                ink: colors::to_slint(colors::ink_on(paper)),
                accent: colors::to_slint(colors::accent_on(paper)),
                is_dark_paper: colors::is_dark(paper),
                tasks_done: tasks_done as i32,
                task_count: task_count as i32,
                is_shown,
                is_pinned: content.pinned,
            })
        };
        let cards: Vec<NoteCard> = if shows_trash {
            let trashed = self.store().folder().list_trash();
            list.set_trash_count(trashed.len() as i32);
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

    /// Shows a message in a window of its own, where a note was.
    fn show_message_over(&self, message: &str, Place { center: [x, y], screen, scale }: Place) {
        let mut window = self.message_window.borrow_mut();
        if window.is_none() {
            *window = create_window(WindowKind::Message, MessageWindow::new).ok();
            if let Some(window) = &*window {
                window.on_undo(|| app().list.invoke_undo_trash());
                let is_styled = Cell::new(false);
                window.window().on_winit_window_event(move |window, _| {
                    if !is_styled.replace(true) {
                        window.with_winit_window(platform::style_message_window);
                    }
                    EventResult::Propagate
                });
            }
        }
        let Some(window) = &*window else { return };
        window.set_message(message.into());
        window.set_can_undo(true);
        let size = [window.get_bar_width().min(MAX_MESSAGE_WIDTH), 40.0].map(|v| (v * scale).round() as i32);
        let [x, y] = screen.fit([x - size[0] / 2, y - size[1] / 2], size);
        window.window().set_size(PhysicalSize::new(size[0] as u32, size[1] as u32));
        window.window().set_position(PhysicalPosition::new(x, y));
        let _ = window.show();
        window.window().set_position(PhysicalPosition::new(x, y));
    }

    fn clear_message(&self) {
        self.list.set_message("".into());
        self.hide_message_window();
        defer(|| app().quit_if_nothing_is_shown());
        self.last_trashed.take();
    }

    fn hide_message_window(&self) {
        if let Some(window) = &*self.message_window.borrow() {
            let _ = window.hide();
        }
    }

    pub(super) fn is_message_window_visible(&self) -> bool {
        self.message_window.borrow().as_ref().is_some_and(|window| window.window().is_visible())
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
        let place = note.borrow().window().and_then(|window| Place::of(&window));
        let result = self.store().folder().trash(&id);
        match result {
            Ok(id_in_trash) => {
                self.notes.borrow_mut().retain(|other| !std::rc::Rc::ptr_eq(other, note));
                *self.last_trashed.borrow_mut() = Some(TrashedNote { id_in_trash, layout });
                let message = format!("“{title}” moved to the trash");
                self.show_message(&message);
                if let Some(place) = place.filter(|_| !self.list.window().is_visible()) {
                    self.show_message_over(&message, place);
                }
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

    /// The notes folder was missing: shows its notes if it is back.
    fn find_folder(&self) {
        let path = self.store().folder().path().to_path_buf();
        if !path.is_dir() {
            return self.show_message("The notes folder is still missing");
        }
        let mut folder = Folder::new(path.clone(), LocalState::for_folder(&path));
        let (files, skipped) = folder.load();
        let notes = notes_from_files(files, &folder.local().load_layouts());
        self.replace_store(folder);
        *self.notes.borrow_mut() = notes.clone();
        self.list.set_is_folder_missing(false);
        for note in notes.iter().filter(|note| note.borrow().layout.open) {
            self.show_note(note, Focus::Window);
        }
        self.show_skipped_files(skipped);
        self.update_list();
    }

    fn replace_store(&self, folder: Folder) -> NoteStore {
        let generation = self.folder_generation.get() + 1;
        self.folder_generation.set(generation);
        self.store.replace(start_store(folder, generation))
    }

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

        let previous = self.replace_store(target);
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
