//! Menu of a note: a single window, reused for all the notes.
use super::note_windows::run_window_command;
use super::{App, Area, app, create_window, defer, run_on_note};
use crate::colors::{self, Rgb};
use crate::note::{NoteView, SharedNote, with_note};
use crate::platform::{self, WindowKind};
use crate::{Command, MenuWindow};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, LogicalSize, ModelRc, PhysicalPosition, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// A click on the button of an open menu takes its focus away, which closes it, just before asking to open it again.
const REOPEN_DELAY: Duration = Duration::from_millis(300);
/// Distance between the right edge of a note and the left edge of its header buttons.
const FORMAT_BUTTON_OFFSET: f32 = 120.0;
const MORE_BUTTON_OFFSET: f32 = 62.0;

/// Sections of the menu (see `menu_window.slint`).
#[derive(Clone, Copy, PartialEq)]
enum Sections {
    Text,
    Note,
    TextAndNote,
    /// Settings of the note only, from the list.
    NoteFromList,
}

/// Where the menu was asked, in physical pixels.
#[derive(Clone, Copy)]
struct Anchor {
    position: [i32; 2],
    screen: Option<Area>,
    scale: f32,
}

pub(super) struct ContextMenu {
    window: MenuWindow,
    target: RefCell<Weak<RefCell<NoteView>>>,
    opened_at: Cell<(i32, i32)>,
    anchor: Cell<Option<Anchor>>,
    closed: Cell<Option<Instant>>,
}

impl ContextMenu {
    pub fn new() -> Result<Self, slint::PlatformError> {
        let window = create_window(WindowKind::Menu, MenuWindow::new)?;
        let palette: Vec<slint::Color> = colors::PALETTE.map(colors::to_slint).into();
        window.set_palette(ModelRc::new(VecModel::from(palette)));
        window.on_dismissed(|| app().dismiss_menu());
        window.on_command(|command| app().run_menu_command(command));
        window.on_menu_height_changed(|| app().menu.fit_window());
        window.on_palette_color_picked(|index| {
            app().set_color_from_menu(colors::PALETTE[index as usize]);
            app().dismiss_menu();
        });
        window.on_system_color_picked(|| {
            app().update_target(NoteView::follow_system_color);
            app().dismiss_menu();
        });
        // The picker stays open, to try several colors.
        window.on_custom_color_picked(|color| {
            let color = colors::from_slint(color);
            app().menu.window.set_hex_code(colors::to_hex(color).into());
            app().set_color_from_menu(color);
        });
        window.on_hex_code_entered(|code| {
            if let Some(color) = colors::parse_hex(code.trim()) {
                app().menu.show_color(color);
                app().set_color_from_menu(color);
            }
        });
        Ok(ContextMenu {
            window,
            target: RefCell::default(),
            opened_at: Cell::default(),
            anchor: Cell::default(),
            closed: Cell::default(),
        })
    }

    /// Is the menu open over this note?
    pub fn is_open_on(&self, note: &Weak<RefCell<NoteView>>) -> bool {
        self.window.window().is_visible() && !self.window.get_is_from_list() && self.target.borrow().ptr_eq(note)
    }

    fn show_color(&self, color: Rgb) {
        let (hue, saturation, brightness) = colors::to_hsv(color);
        self.window.set_hue(hue);
        self.window.set_saturation(saturation);
        self.window.set_brightness(brightness);
        self.window.set_hex_code(colors::to_hex(color).into());
    }

    fn show_state(&self, note: &NoteView, sections: Sections) {
        let window = &self.window;
        let settings = note.settings();
        window.set_has_text_section(matches!(sections, Sections::Text | Sections::TextAndNote));
        window.set_has_note_section(sections != Sections::Text);
        window.set_is_from_list(sections == Sections::NoteFromList);
        window.set_can_undo(note.can_undo());
        window.set_can_redo(note.can_redo());
        window.set_formats(note.active_formats());
        let palette_index = colors::PALETTE.iter().position(|color| *color == settings.color);
        let palette_index = palette_index.filter(|_| !settings.follows_system);
        window.set_palette_index(palette_index.map_or(-1, |index| index as i32));
        window.set_follows_system(settings.follows_system);
        window.set_text_size(settings.font_size.round() as i32);
        window.set_is_pinned(settings.pinned);
        window.set_is_shown(note.is_shown());
        window.set_is_picking_color(false);
        window.set_current_item(-1);
        self.show_color(note.paper());
    }

    /// The color picker and the sections do not have the same height, which Slint only knows once they are shown: the
    /// menu is placed again each time, to stay entirely on its screen.
    fn fit_window(&self) {
        let (width, height) = (self.window.get_menu_width(), self.window.get_menu_height());
        let window = self.window.window();
        window.set_size(LogicalSize::new(width, height));
        let Some(Anchor { position, screen, scale }) = self.anchor.get() else { return };
        let size = [width, height].map(|v| (v * scale).round() as i32);
        let [x, y] = screen.map_or(position, |screen| screen.fit(position, size));
        window.set_position(PhysicalPosition::new(x, y));
    }

    fn hide(&self) {
        if self.window.window().is_visible() {
            let _ = self.window.hide();
            self.closed.set(Some(Instant::now()));
        }
    }
}

impl App {
    pub(super) fn open_context_menu(&self, note: &SharedNote, x: f32, y: f32) {
        let Some(window) = note.borrow().window() else { return };
        self.open_menu(note, window.window(), (x, y + window.get_header_height()), Sections::TextAndNote);
    }

    pub(super) fn open_format_menu(&self, note: &SharedNote) {
        self.open_menu_below_button(note, FORMAT_BUTTON_OFFSET, Sections::Text);
    }

    pub(super) fn open_note_menu(&self, note: &SharedNote) {
        self.open_menu_below_button(note, MORE_BUTTON_OFFSET, Sections::Note);
    }

    fn open_menu_below_button(&self, note: &SharedNote, button_offset: f32, sections: Sections) {
        let Some(window) = note.borrow().window() else { return };
        let width = window.window().size().to_logical(window.window().scale_factor()).width;
        self.open_menu(note, window.window(), (width - button_offset, window.get_header_height()), sections);
    }

    pub(super) fn open_list_menu(&self, note: &SharedNote, x: f32, y: f32) {
        self.open_menu(note, self.list.window(), (x, y), Sections::NoteFromList);
    }

    /// Opens the menu at (`x`, `y`), in logical pixels of the window `parent`.
    fn open_menu(&self, note: &SharedNote, parent: &slint::Window, (x, y): (f32, f32), sections: Sections) {
        let menu = &self.menu;
        // A second click on the same button closes the menu.
        let place = ((x * 4.0) as i32, (y * 4.0) as i32);
        let is_same_place = place == menu.opened_at.get() && menu.target.borrow().ptr_eq(&Rc::downgrade(note));
        let was_just_closed = menu.closed.take().is_some_and(|closed| closed.elapsed() < REOPEN_DELAY);
        if is_same_place && menu.window.window().is_visible() {
            return self.close_menu();
        }
        if is_same_place && was_just_closed {
            return;
        }
        menu.opened_at.set(place);
        *menu.target.borrow_mut() = Rc::downgrade(note);
        menu.show_state(&note.borrow(), sections);

        let window = menu.window.window();
        let scale = parent.scale_factor();
        // Without the title bar and the borders of the list.
        let origin = parent.with_winit_window(|window| window.inner_position().ok()).flatten().unwrap_or_default();
        let position = [origin.x + (x * scale) as i32, origin.y + (y * scale) as i32];
        let screen = parent.with_winit_window(|window| window.current_monitor()).flatten();
        menu.anchor.set(Some(Anchor { position, screen: screen.map(|screen| platform::work_area(&screen)), scale }));
        menu.fit_window();
        // The menu closes when the user clicks elsewhere.
        let had_focus = Cell::new(false);
        window.on_winit_window_event(move |window, event| {
            match event {
                WindowEvent::Focused(true) => {
                    had_focus.set(true);
                    window.with_winit_window(platform::style_menu_window);
                }
                WindowEvent::Focused(false) if had_focus.get() => defer(|| app().close_menu()),
                _ => {}
            }
            EventResult::Propagate
        });
        let _ = menu.window.show();
        // Some Linux window managers choose the place of a new window themselves.
        menu.fit_window();
        window.with_winit_window(|window| window.focus_window());
        menu.window.invoke_focus_menu();
    }

    /// Closes the menu. Its note, kept active until then, is not any more if the user went elsewhere.
    fn close_menu(&self) {
        if !self.menu.window.window().is_visible() {
            return;
        }
        self.menu.hide();
        let note = self.menu.target.borrow().clone();
        defer(move || {
            let window = note.upgrade().and_then(|note| note.borrow().window());
            let has_focus = window.and_then(|window| window.window().with_winit_window(|window| window.has_focus()));
            if has_focus == Some(false) {
                with_note(&note, |note| note.set_active(false));
            }
        });
    }

    /// Closes the menu and goes back to the note.
    fn dismiss_menu(&self) {
        self.menu.hide();
        if !self.menu.window.get_is_from_list() {
            self.focus_menu_target();
        }
    }

    fn focus_menu_target(&self) {
        let window = self.menu.target.borrow().upgrade().and_then(|note| note.borrow().window());
        if let Some(window) = window {
            window.window().with_winit_window(|window| window.focus_window());
        }
    }

    fn update_target(&self, change: impl FnOnce(&mut NoteView)) {
        let note = self.menu.target.borrow().clone();
        with_note(&note, change);
        self.update_list();
    }

    fn set_color_from_menu(&self, color: Rgb) {
        self.update_target(|note| note.set_color(color));
    }

    fn run_menu_command(&self, command: Command) {
        let note = self.menu.target.borrow().clone();
        // The menu stays open, to click several times.
        if matches!(command, Command::SmallerText | Command::BiggerText | Command::DefaultTextSize) {
            run_on_note(&note, |note| note.run_command(command));
            if let Some(size) = with_note(&note, |note| note.settings().font_size) {
                self.menu.window.set_text_size(size.round() as i32);
            }
            return;
        }
        let is_from_list = self.menu.window.get_is_from_list();
        self.menu.hide();
        defer(move || {
            let (app, Some(target)) = (app(), note.upgrade()) else { return };
            match command {
                Command::ToggleShown => app.toggle_note(&target),
                Command::Rename if is_from_list => app.list.set_renamed_note(target.borrow().id.as_str().into()),
                Command::Rename => {
                    app.focus_menu_target();
                    if let Some(window) = target.borrow().window() {
                        window.invoke_start_renaming();
                    }
                }
                _ if is_from_list => run_on_note(&note, |note| note.run_command(command)),
                _ => {
                    app.focus_menu_target();
                    run_window_command(&note, command);
                }
            }
        });
    }
}
