//! Windows of the notes: creation, native events, notes that appear and disappear.
use super::placement::{self, CASCADE_STEP};
use super::{App, app, create_window, defer, handle_request, run_on_note};
use crate::colors;
use crate::diagnostics::trace;
use crate::note::{NoteView, Request, SharedNote, with_note};
use crate::platform::{self, WindowKind};
use crate::storage::{NoteContent, ScreenPosition, WindowLayout};
use crate::{Command, NoteWindow};
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::event::{ElementState, Ime, MouseButton, WindowEvent};
use slint::winit_030::winit::window::{ResizeDirection, Window};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, WindowPosition};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// A window that takes the focus so soon after a note appeared by itself was not chosen by the user.
const FOCUS_PROTECTION: Duration = Duration::from_millis(500);

/// Where the keyboard goes when a note is shown.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Focus {
    /// To its text: the user is about to write in it.
    Text,
    /// To its window.
    Window,
    /// It stays where it is: the note appears by itself.
    Unchanged,
}

impl App {
    /// Shows a note, or brings it to the front if it is shown already.
    pub(super) fn show_note(&self, note: &SharedNote, focus: Focus) {
        let shown = note.borrow().window();
        if let Some(window) = shown {
            window.window().with_winit_window(|window| {
                window.set_minimized(false);
                window.focus_window();
            });
            window.invoke_focus_text();
            return;
        }
        let kind = if focus == Focus::Unchanged { WindowKind::QuietNote } else { WindowKind::Note };
        let Ok(window) = create_window(kind, NoteWindow::new) else { return };
        // For a note that was never shown on this computer.
        let new_position = self.free_position([140, 120], CASCADE_STEP as i32);
        {
            let mut note = note.borrow_mut();
            note.layout.open = true;
            let position = *note.layout.position.get_or_insert(new_position);
            let [width, height] = note.layout.size;
            window.window().set_size(LogicalSize::new(width, height));
            window.window().set_position(match position {
                ScreenPosition::Physical([x, y]) => WindowPosition::Physical(slint::PhysicalPosition::new(x, y)),
                ScreenPosition::Logical([x, y]) => WindowPosition::Logical(LogicalPosition::new(x, y)),
            });
            note.attach_window(&window);
        }
        connect_window(&window, &Rc::downgrade(note));
        if focus == Focus::Unchanged {
            self.protect_focus();
        }
        trace(format_args!("show note"));
        let _ = window.show();
        if let Ok(mut note) = note.try_borrow_mut() {
            note.set_active(focus == Focus::Text);
            note.refresh(focus == Focus::Text);
        }
        window.invoke_focus_text();
        self.schedule_layout_save();
    }

    /// Remembers the note where the user is typing, before another one appears by itself.
    fn protect_focus(&self) {
        let windows: Vec<NoteWindow> =
            self.notes.borrow().iter().filter_map(|note| note.try_borrow().ok()?.window()).collect();
        let has_focus = |window: &&NoteWindow| window.window().with_winit_window(|window| window.has_focus());
        if let Some(focused) = windows.iter().find(|window| has_focus(window) == Some(true)) {
            self.protected_focus.set(Some((focused.as_weak(), Instant::now())));
        }
    }

    /// Linux window managers give the focus to every new window: gives it back to the note that had it.
    fn restore_focus(&self, window: &slint::Window) {
        let Some((focused, since)) = self.protected_focus.take() else { return };
        if since.elapsed() > FOCUS_PROTECTION {
            return;
        }
        if let Some(focused) = focused.upgrade() {
            focused.window().with_winit_window(|focused| {
                if window.with_winit_window(|window| window.id()) != Some(focused.id()) {
                    focused.focus_window();
                }
            });
        }
        self.protected_focus.set(Some((focused, since)));
    }

    /// `start`, or a place next to it if another note is exactly there (physical pixels).
    fn free_position(&self, start: [i32; 2], step: i32) -> ScreenPosition {
        let notes = self.notes.borrow();
        let taken = notes.iter().filter_map(|note| note.try_borrow().ok()?.layout.position);
        let taken: Vec<[i32; 2]> = taken
            .map(|position| match position {
                ScreenPosition::Physical(position) => position,
                ScreenPosition::Logical(position) => position.map(|v| v as i32),
            })
            .collect();
        ScreenPosition::Physical(placement::avoid(&taken, start, step))
    }

    /// Next to a note, and entirely on the same screen.
    fn position_next_to(&self, near: &NoteWindow, size: [f32; 2]) -> Option<ScreenPosition> {
        let scale = near.window().scale_factor();
        let step = (CASCADE_STEP * scale) as i32;
        let start = near.window().with_winit_window(|window| {
            let position = window.outer_position().ok()?;
            let next = [position.x + step, position.y + step];
            let screen = window.current_monitor()?;
            Some(platform::work_area(&screen).fit(next, size.map(|v| (v * scale) as i32)))
        });
        Some(self.free_position(start??, step))
    }

    /// The hidden notes stay hidden: the list shows them.
    pub(super) fn raise_shown_notes(&self) {
        let mut shown: Vec<SharedNote> =
            self.notes.borrow().iter().filter(|note| note.borrow().is_shown()).cloned().collect();
        // The last one raised ends up in front: they keep their order.
        shown.sort_by_key(|note| note.borrow().activated);
        for note in &shown {
            self.show_note(note, Focus::Window);
        }
    }

    pub(super) fn show_all_notes(&self) {
        let notes = self.notes.borrow().clone();
        for note in &notes {
            self.show_note(note, Focus::Window);
        }
        self.update_list();
    }

    pub(super) fn hide_note(&self, note: &SharedNote) {
        let window = {
            let mut note = note.borrow_mut();
            note.layout.open = false;
            if note.has_unsaved_changes() {
                note.save(&self.store());
            }
            note.detach_window()
        };
        if let Some(window) = window {
            let _ = window.hide();
        }
        self.schedule_layout_save();
        self.update_list();
        self.quit_if_nothing_is_shown();
    }

    pub(super) fn toggle_note(&self, note: &SharedNote) {
        if note.borrow().is_shown() {
            self.hide_note(note);
        } else {
            self.show_note(note, Focus::Window);
            self.update_list();
        }
    }

    /// Creates an empty note, next to `near` and with the same color.
    pub(super) fn create_note(&self, near: Option<&SharedNote>) {
        if self.list.get_is_folder_missing() {
            self.show_list();
            return self.show_message("The notes folder cannot be found");
        }
        let mut content = NoteContent::default();
        let mut layout = WindowLayout::default();
        if let Some(near) = near {
            let window = near.borrow().window();
            layout.position = window.and_then(|window| self.position_next_to(&window, layout.size));
            let near = near.borrow();
            content.color = near.settings().color;
            content.follows_system = near.settings().follows_system;
        }
        let note = self.add_new_note(content, layout);
        self.show_note(&note, Focus::Text);
        self.update_list();
    }

    pub(super) fn add_new_note(&self, content: NoteContent, layout: WindowLayout) -> SharedNote {
        let id = self.store().folder().new_id();
        self.add_note(id, content, layout)
    }

    /// Adds a note that is not in the folder yet, and saves it.
    pub(super) fn add_note(&self, id: String, content: NoteContent, layout: WindowLayout) -> SharedNote {
        self.store().save(&id, content.serialize(), 0);
        let note = NoteView::new(id, content, layout, 0);
        self.notes.borrow_mut().insert(0, note.clone());
        note
    }
}

/// Connects the events of a window to its note.
fn connect_window(window: &NoteWindow, note: &Weak<RefCell<NoteView>>) {
    let target = note.clone();
    window.on_text_pointer(move |kind, x, y, shift, is_right_button| {
        run_on_note(&target, |note| match kind {
            0 => note.pointer_pressed(x, y, shift, is_right_button),
            1 => {
                note.pointer_moved(x, y);
                None
            }
            _ => {
                note.pointer_released();
                None
            }
        })
    });
    let target = note.clone();
    window.on_key_pressed(move |text, ctrl, shift, alt| {
        let key = crate::note::KeyPress { text: &text, ctrl, shift, alt };
        let (is_used, request) = with_note(&target, |note| note.key_pressed(key)).unwrap_or((false, None));
        if let Some(request) = request {
            handle_request(&target, request);
        }
        is_used
    });
    let target = note.clone();
    window.on_scrolled(move |distance| {
        with_note(&target, |note| note.scroll_by(distance));
    });
    let target = note.clone();
    window.on_scroll_to(move |position| {
        with_note(&target, |note| note.scroll_to(position));
    });
    let target = note.clone();
    window.on_hotspot_clicked(move |index| run_on_note(&target, |note| note.hotspot_clicked(index as usize)));
    let target = note.clone();
    window.on_command(move |command| run_window_command(&target, command));
    let target = note.clone();
    window.on_size_changed(move || {
        with_note(&target, |note| note.size_changed());
    });
    let target = note.clone();
    let this = window.as_weak();
    window.on_desktop_theme_changed(move || {
        let (target, this) = (target.clone(), this.clone());
        defer(move || {
            if let Some(window) = this.upgrade() {
                with_note(&target, |note| note.set_desktop_dark(window.get_is_desktop_dark()));
            }
        });
    });
    let target = note.clone();
    let this = window.as_weak();
    window.on_rename_finished(move |is_accepted, name| {
        let (target, this) = (target.clone(), this.clone());
        defer(move || {
            if is_accepted {
                with_note(&target, |note| note.rename(&name));
                app().update_list();
            }
            if let Some(window) = this.upgrade() {
                window.invoke_focus_text();
                // Slint turned the input method off when the name lost the focus: the text needs it.
                window.window().with_winit_window(|window| window.set_ime_allowed(true));
            }
        });
    });
    // Alt+F4 hides the note. A window cannot be destroyed while it handles its own event.
    let target = note.clone();
    window.window().on_close_requested(move || {
        let target = target.clone();
        defer(move || handle_request(&target, Request::Hide));
        slint::CloseRequestResponse::KeepWindowShown
    });
    connect_native_events(window, note);
}

/// Command chosen in a window: the keyboard goes back to the text.
pub(super) fn run_window_command(note: &Weak<RefCell<NoteView>>, command: Command) {
    if let Some(window) = note.upgrade().and_then(|note| note.borrow().window()) {
        window.invoke_focus_text();
    }
    run_on_note(note, |note| note.run_command(command));
}

fn connect_native_events(window: &NoteWindow, note: &Weak<RefCell<NoteView>>) {
    let target = note.clone();
    let this = window.as_weak();
    let is_prepared = Cell::new(false);
    window.window().on_winit_window_event(move |window, event| {
        // Slint creates the native window after `show`: its first event is the first time it can be changed.
        if !is_prepared.get() {
            is_prepared.set(true);
            with_note(&target, |note| {
                let border = colors::border_of(note.paper());
                window.with_winit_window(|window| prepare_native_window(window, border, note));
            });
        }
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                trace(format_args!("note {event:?}"));
                // The window may open on a screen with another scale than expected.
                let target = target.clone();
                defer(move || {
                    with_note(&target, |note| note.size_changed());
                });
            }
            // Pulling the folded corner resizes the note.
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. }
                if this.upgrade().is_some_and(|window| window.get_is_over_corner()) =>
            {
                window.with_winit_window(|window| window.drag_resize_window(ResizeDirection::SouthEast));
                return EventResult::PreventDefault;
            }
            WindowEvent::RedrawRequested => trace(format_args!("note {event:?}")),
            WindowEvent::Focused(is_focused) => {
                let is_focused = *is_focused;
                if is_focused {
                    app().restore_focus(window);
                    window.with_winit_window(|window| {
                        window.set_ime_allowed(true);
                        platform::raise_among_notes(window);
                    });
                    // Changes made on another computer are looked for before the user starts typing.
                    app().store().scan();
                }
                let target = target.clone();
                defer(move || {
                    // A note stays active while its menu is open.
                    if is_focused || !app().menu.is_open_on(&target) {
                        with_note(&target, |note| note.set_active(is_focused));
                    }
                });
            }
            WindowEvent::Moved(position) => {
                // Windows puts minimized windows very far away.
                let is_minimized = window.with_winit_window(|window| window.is_minimized()).flatten() == Some(true);
                if !is_minimized {
                    with_note(&target, |note| note.moved([position.x, position.y]));
                }
            }
            WindowEvent::Ime(ime) => {
                // While the note is being renamed, what is typed goes to its name.
                if this.upgrade().is_some_and(|window| window.get_is_renaming()) {
                    return EventResult::Propagate;
                }
                match ime {
                    Ime::Preedit(text, _) => with_note(&target, |note| note.show_composition(text)),
                    Ime::Commit(text) => with_note(&target, |note| note.commit_composition(text)),
                    _ => None,
                };
                return EventResult::PreventDefault;
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn prepare_native_window(window: &Window, border: colors::Rgb, note: &NoteView) {
    window.set_ime_allowed(true);
    platform::style_note_window(window, border, note.settings().pinned);
    // Not `outer_position`: X11 gives a wrong one while the window manager is still placing the window.
    let position = match note.layout.position {
        Some(ScreenPosition::Physical(position)) => position,
        Some(ScreenPosition::Logical(position)) => position.map(|v| (v as f64 * window.scale_factor()) as i32),
        None => return,
    };
    let size = window.outer_size();
    let place = placement::bring_back(position, [size.width as i32, size.height as i32], &placement::screens(window));
    if place != position {
        window.set_outer_position(PhysicalPosition::new(place[0], place[1]));
    }
}
