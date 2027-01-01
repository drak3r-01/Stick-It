//! A note: its text being edited, its settings, and its window when it is shown.
//!
//! - `display`: what the window shows.
//! - `input`: pointer, keyboard, input methods.
//! - `clipboard`: copy and paste.
//! - `print`: the note as a PDF file.
pub mod clipboard;
mod display;
mod input;
mod print;

use crate::app::app;
use crate::colors::{self, Rgb};
use crate::editor::formatting::{self, ParagraphStyle};
use crate::editor::{Document, EditKind, Position};
use crate::storage::note_content::DEFAULT_FONT_SIZE;
use crate::storage::store::NoteStore;
use crate::storage::{NoteContent, ScreenPosition, WindowLayout};
use crate::{Command, NoteWindow, platform};
use display::Display;
pub use input::KeyPress;
use input::Pointer;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, ModelRc, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Saved after this pause in the changes, or after this delay when they never pause.
const SAVE_PAUSE: Duration = Duration::from_millis(600);
const MAX_SAVE_DELAY: Duration = Duration::from_secs(5);
const CARET_BLINK: Duration = Duration::from_millis(530);
/// Then the caret stays lit: nothing wakes the processor up while the user is away.
const MAX_CARET_BLINKS: u32 = 16;

pub type SharedNote = Rc<RefCell<NoteView>>;

/// What a note asks the application, once it is no longer borrowed.
pub enum Request {
    OpenContextMenu {
        x: f32,
        y: f32,
    },
    OpenFormatMenu,
    OpenNoteMenu,
    NewNote,
    Hide,
    Trash,
    Print,
    ShowList,
    SearchNotes,
    OpenLink(String),
    /// The color, the name or another setting changed: the list must show it.
    UpdateList,
    ShowMessage(&'static str),
}

pub struct NoteView {
    /// Name of its file, without the extension.
    pub id: String,
    /// Settings of the note. The text is in `document`: here it is empty.
    content: NoteContent,
    document: Document,
    pub layout: WindowLayout,
    /// Version of the file that `document` takes into account (see `Folder`).
    pub file_version: u32,
    /// First change that is not saved yet.
    unsaved_since: Option<Instant>,

    window: Option<NoteWindow>,
    display: Display,
    /// The desktop uses a dark theme (for the "System" color).
    is_desktop_dark: bool,
    /// The note has the focus: it shows its caret, and the markers of the edited lines.
    is_active: bool,
    /// When it last became active.
    pub activated: Option<Instant>,
    shows_toolbar: bool,
    pointer: Pointer,
    /// Where a line wraps, the caret is at the end of the row rather than at the start of the next one.
    caret_at_row_end: bool,
    /// Horizontal position aimed at by the Up and Down keys.
    vertical_goal_x: Option<f32>,
    caret_blinks: u32,

    this: Weak<RefCell<NoteView>>,
    blink_timer: Timer,
    save_timer: Timer,
    scrollbar_timer: Timer,
    drag_scroll_timer: Timer,
}

/// Runs `action` on a note, unless it is closed or already borrowed (an event of the window during an action).
pub fn with_note<R>(note: &Weak<RefCell<NoteView>>, action: impl FnOnce(&mut NoteView) -> R) -> Option<R> {
    let note = note.upgrade()?;
    let mut note = note.try_borrow_mut().ok()?;
    Some(action(&mut note))
}

impl NoteView {
    pub fn new(id: String, content: NoteContent, layout: WindowLayout, file_version: u32) -> SharedNote {
        let document = Document::new(&content.text);
        let display = Display::new(content.paper(false));
        Rc::new_cyclic(|this| {
            RefCell::new(NoteView {
                id,
                content: NoteContent { text: String::new(), ..content },
                document,
                layout,
                file_version,
                unsaved_since: None,
                window: None,
                display,
                is_desktop_dark: false,
                is_active: false,
                activated: None,
                shows_toolbar: false,
                pointer: Pointer::default(),
                caret_at_row_end: false,
                vertical_goal_x: None,
                caret_blinks: 0,
                this: this.clone(),
                blink_timer: Timer::default(),
                save_timer: Timer::default(),
                scrollbar_timer: Timer::default(),
                drag_scroll_timer: Timer::default(),
            })
        })
    }

    pub fn window(&self) -> Option<NoteWindow> {
        self.window.as_ref().map(|window| window.clone_strong())
    }

    pub fn is_shown(&self) -> bool {
        self.window.is_some()
    }

    /// The whole note, with its current text.
    pub fn content(&self) -> NoteContent {
        NoteContent { text: self.document.text(), ..self.content.clone() }
    }

    pub fn settings(&self) -> &NoteContent {
        &self.content
    }

    pub fn paper(&self) -> Rgb {
        self.content.paper(self.is_desktop_dark)
    }

    pub fn can_undo(&self) -> bool {
        self.document.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.document.can_redo()
    }

    // ---------- Window ----------

    pub fn attach_window(&mut self, window: &NoteWindow) {
        window.set_lines(ModelRc::from(self.display.lines.clone()));
        window.set_hotspots(ModelRc::from(self.display.hotspots.clone()));
        window.set_plain_text(self.document.text().into());
        self.is_desktop_dark = window.get_is_desktop_dark();
        self.window = Some(window.clone_strong());
        self.show_settings();
    }

    pub fn detach_window(&mut self) -> Option<NoteWindow> {
        self.is_active = false;
        self.shows_toolbar = false;
        self.stop_dragging();
        self.blink_timer.stop();
        // The pictures of the lines are not needed any more.
        self.display = Display::new(self.paper());
        self.window.take()
    }

    pub fn set_desktop_dark(&mut self, is_dark: bool) {
        if self.is_desktop_dark != is_dark {
            self.is_desktop_dark = is_dark;
            if self.content.follows_system {
                self.update_colors();
            }
        }
    }

    fn update_colors(&mut self) {
        self.show_settings();
        self.refresh(false);
        if let Some(window) = &self.window {
            let border = colors::border_of(self.paper());
            window.window().with_winit_window(|window| platform::set_note_border(window, border));
        }
    }

    pub fn set_active(&mut self, is_active: bool) {
        if self.is_active == is_active {
            return;
        }
        self.is_active = is_active;
        if !is_active {
            self.shows_toolbar = false;
            self.stop_dragging();
            // The user goes elsewhere, maybe to shut the computer down: nothing must wait.
            if self.has_unsaved_changes() {
                self.save(&app().store());
            }
        }
        self.refresh(false);
        if is_active {
            self.activated = Some(Instant::now());
            self.restart_caret_blinking();
        }
    }

    /// The window has another size, or is on a screen with another scale.
    pub fn size_changed(&mut self) {
        self.refresh(false);
        let Some(window) = &self.window else { return };
        let size = window.window().size().to_logical(window.window().scale_factor());
        let size = [size.width, size.height];
        if std::iter::zip(size, self.layout.size).any(|(new, old)| (new - old).abs() > 0.5) {
            self.layout.size = size;
            app().schedule_layout_save();
        }
    }

    /// `position`: in physical pixels.
    pub fn moved(&mut self, position: [i32; 2]) {
        let position = Some(ScreenPosition::Physical(position));
        if self.layout.position != position {
            self.layout.position = position;
            app().schedule_layout_save();
        }
    }

    pub fn show_composition(&self, text: &str) {
        if let Some(window) = &self.window {
            window.set_composition(text.into());
        }
    }

    fn restart_caret_blinking(&mut self) {
        let Some(window) = &self.window else { return };
        window.set_caret_lit(true);
        self.caret_blinks = 0;
        let this = self.this.clone();
        self.blink_timer.start(TimerMode::Repeated, CARET_BLINK, move || {
            with_note(&this, |note| {
                note.caret_blinks += 1;
                let is_done = note.caret_blinks >= MAX_CARET_BLINKS || !note.is_active;
                if is_done {
                    note.blink_timer.stop();
                }
                if let Some(window) = &note.window {
                    window.set_caret_lit(is_done || note.caret_blinks % 2 == 0);
                }
            });
        });
    }

    // ---------- Saving ----------

    pub fn schedule_save(&mut self) {
        let waited = self.unsaved_since.get_or_insert_with(Instant::now).elapsed();
        let delay = SAVE_PAUSE.min(MAX_SAVE_DELAY.saturating_sub(waited));
        self.save_in(delay);
    }

    fn save_in(&mut self, delay: Duration) {
        let this = self.this.clone();
        self.save_timer.start(TimerMode::SingleShot, delay, move || {
            let app = app();
            with_note(&this, |note| note.save(&app.store()));
            app.update_list();
        });
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.unsaved_since.is_some()
    }

    /// Hands the note over to the background thread that writes the files.
    pub fn save(&mut self, store: &NoteStore) {
        self.save_timer.stop();
        self.unsaved_since = None;
        let content = self.content();
        if let Some(window) = &self.window {
            window.set_plain_text(content.text.as_str().into());
            window.set_save_failed(false);
        }
        store.save(&self.id, content.serialize(), self.file_version);
    }

    /// The file already contains the current text.
    pub fn changes_are_saved(&mut self) {
        self.save_timer.stop();
        self.unsaved_since = None;
    }

    /// The file could not be written: warn the user and try again.
    pub fn save_failed(&mut self) {
        if let Some(window) = &self.window {
            window.set_save_failed(true);
        }
        self.unsaved_since = Some(Instant::now());
        self.save_in(MAX_SAVE_DELAY);
    }

    /// Takes a version of the note changed elsewhere. The caret stays in place, and the change can be undone.
    pub fn apply_external_change(&mut self, content: NoteContent) {
        self.document.update_to(&content.text);
        let was_pinned = self.content.pinned;
        self.content = NoteContent { text: String::new(), ..content };
        self.update_colors();
        if let Some(window) = &self.window {
            window.set_plain_text(self.document.text().into());
        }
        if self.content.pinned != was_pinned {
            self.apply_pinned();
        }
    }

    // ---------- Settings ----------

    /// An empty name shows the first line of the text instead.
    pub fn rename(&mut self, name: &str) {
        let name = NoteContent::clean_title(name);
        if name != self.content.title {
            self.content.title = name;
            self.show_settings();
            self.schedule_save();
        }
    }

    pub fn set_color(&mut self, color: Rgb) {
        self.content.color = color;
        self.content.follows_system = false;
        self.update_colors();
        self.schedule_save();
    }

    pub fn follow_system_color(&mut self) {
        self.content.follows_system = true;
        self.update_colors();
        self.schedule_save();
    }

    fn set_font_size(&mut self, size: f32) {
        self.content.font_size = size.clamp(10.0, 36.0);
        self.refresh(true);
        self.schedule_save();
    }

    fn toggle_pinned(&mut self) {
        self.content.pinned = !self.content.pinned;
        self.show_settings();
        self.apply_pinned();
        self.schedule_save();
    }

    fn apply_pinned(&self) {
        // The window stays on top thanks to its `always-on-top` property; the others rest on the desktop.
        if let Some(window) = &self.window {
            window.window().with_winit_window(|window| platform::set_note_pinned(window, self.content.pinned));
        }
    }

    // ---------- Commands ----------

    /// Runs a command chosen with a button, a menu or a shortcut.
    pub fn run_command(&mut self, command: Command) -> Option<Request> {
        let request = match command {
            Command::SmallerText | Command::BiggerText | Command::DefaultTextSize => {
                self.set_font_size(match command {
                    Command::SmallerText => self.content.font_size - 1.0,
                    Command::BiggerText => self.content.font_size + 1.0,
                    _ => DEFAULT_FONT_SIZE,
                });
                return None;
            }
            Command::TogglePinned => {
                self.toggle_pinned();
                Request::UpdateList
            }
            Command::NewNote => Request::NewNote,
            Command::ShowList => Request::ShowList,
            Command::SearchNotes => Request::SearchNotes,
            Command::Hide => Request::Hide,
            Command::Trash => Request::Trash,
            Command::Print => Request::Print,
            Command::OpenFormatMenu => Request::OpenFormatMenu,
            Command::OpenNoteMenu => Request::OpenNoteMenu,
            // Handled by the application, which knows where to type the name.
            Command::Rename | Command::ToggleShown => return None,
            _ => return self.edit(|note| note.run_text_command(command)),
        };
        Some(request)
    }

    /// Changes the text or the selection, then updates the window and saves if needed.
    fn edit<R>(&mut self, action: impl FnOnce(&mut Self) -> R) -> R {
        let revision = self.document.revision();
        let result = action(self);
        self.vertical_goal_x = None;
        self.show_edit(revision);
        result
    }

    /// `revision`: the one of the document before the edit.
    fn show_edit(&mut self, revision: u64) {
        self.is_active = true;
        self.shows_toolbar = false;
        self.refresh(true);
        self.restart_caret_blinking();
        if self.document.revision() != revision {
            self.schedule_save();
        }
    }

    fn run_text_command(&mut self, command: Command) -> Option<Request> {
        let document = &mut self.document;
        match command {
            Command::Undo => document.undo(),
            Command::Redo => document.redo(),
            Command::SelectAll => document.select_all(),
            Command::Copy => {
                self.copy();
            }
            Command::Cut => self.cut(),
            Command::Paste => return self.paste(),
            Command::Bold => formatting::toggle_format(document, "**"),
            Command::Italic => formatting::toggle_format(document, "*"),
            Command::Underline => formatting::toggle_format(document, "++"),
            Command::Strikethrough => formatting::toggle_format(document, "~~"),
            Command::Highlight => formatting::toggle_format(document, "=="),
            Command::Code => formatting::toggle_format(document, "`"),
            Command::Link => formatting::insert_link(document),
            Command::CodeBlock => formatting::insert_code_block(document),
            Command::Body => {
                // Unlike the others, it does not toggle anything.
                let (start, _) = document.selection();
                let style = ParagraphStyle::of_line(document.line(start.line));
                if style != ParagraphStyle::Body {
                    formatting::toggle_paragraph_style(document, style);
                }
            }
            Command::Heading1 => formatting::toggle_paragraph_style(document, ParagraphStyle::Heading(1)),
            Command::Heading2 => formatting::toggle_paragraph_style(document, ParagraphStyle::Heading(2)),
            Command::Heading3 => formatting::toggle_paragraph_style(document, ParagraphStyle::Heading(3)),
            Command::Tasks => formatting::toggle_paragraph_style(document, ParagraphStyle::Tasks),
            Command::Bullets => formatting::toggle_paragraph_style(document, ParagraphStyle::Bullets),
            Command::Numbers => formatting::toggle_paragraph_style(document, ParagraphStyle::Numbers),
            Command::Quote => formatting::toggle_paragraph_style(document, ParagraphStyle::Quote),
            _ => {}
        }
        None
    }

    // ---------- Clipboard ----------

    /// Copies the selection, or the whole line when nothing is selected.
    fn copy(&mut self) -> bool {
        let text = if self.document.has_selection() {
            self.document.selected_text()
        } else {
            format!("{}\n", self.document.line(self.document.caret().line))
        };
        clipboard::copy(text)
    }

    fn cut(&mut self) {
        // Without this check, the text would be lost when the clipboard is not available.
        if !self.copy() {
            return;
        }
        if !self.document.has_selection() {
            let line = self.document.caret().line;
            self.document.select(Position::new(line, 0), self.document.after_line(line));
        }
        self.document.insert("", EditKind::Other);
    }

    fn paste(&mut self) -> Option<Request> {
        /// Half of what the notes folder accepts to read back: the rest is for what is typed later.
        const MAX_NOTE_BYTES: usize = crate::storage::folder::MAX_NOTE_BYTES as usize / 2;
        let text = clipboard::paste()?;
        if self.document.byte_count() + text.len() > MAX_NOTE_BYTES {
            return Some(Request::ShowMessage("This text is too long for a note"));
        }
        formatting::paste(&mut self.document, &text);
        None
    }
}
