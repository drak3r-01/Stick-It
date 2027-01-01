//! Pointer, keyboard and input methods.
use super::display::HotspotTarget;
use super::{NoteView, Request, with_note};
use crate::Command;
use crate::editor::formatting;
use crate::editor::{EditKind, Position, markdown};
use crate::text::LINE_HEIGHT;
use slint::TimerMode;
use slint::platform::Key;
use std::time::{Duration, Instant};

const MULTIPLE_CLICK_DELAY: Duration = Duration::from_millis(450);
const MULTIPLE_CLICK_DISTANCE: f32 = 5.0;
const DRAG_SCROLL_INTERVAL: Duration = Duration::from_millis(30);
const SCROLLBAR_DURATION: Duration = Duration::from_millis(900);

/// What a drag extends the selection by.
#[derive(Clone, Copy)]
enum Drag {
    Characters,
    /// The word double-clicked first.
    Words(Position, Position),
    /// The line triple-clicked first.
    Lines(usize),
}

struct Click {
    time: Instant,
    x: f32,
    y: f32,
    /// 1 to 3 for a simple, double or triple click.
    count: u32,
}

#[derive(Default)]
pub struct Pointer {
    drag: Option<Drag>,
    drag_position: (f32, f32),
    last_click: Option<Click>,
}

/// Key pressed with its modifiers.
#[derive(Clone, Copy)]
pub struct KeyPress<'a> {
    pub text: &'a str,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Shortcuts made of Ctrl and a character. On a French keyboard, the digits are typed with Shift: `&`, `é`, `"`…
fn shortcut(key: KeyPress) -> Option<Command> {
    let character = key.text.to_lowercase();
    Some(match (character.as_str(), key.shift) {
        ("a", _) => Command::SelectAll,
        ("c", _) => Command::Copy,
        ("x", false) => Command::Cut,
        ("v", _) => Command::Paste,
        ("z", false) => Command::Undo,
        ("z", true) | ("y", _) => Command::Redo,
        ("b", _) => Command::Bold,
        ("i", _) => Command::Italic,
        ("u", _) => Command::Underline,
        ("e", _) => Command::Code,
        ("x", true) => Command::Strikethrough,
        ("h", _) => Command::Highlight,
        ("k", _) => Command::Link,
        ("l", true) => Command::Tasks,
        ("1" | "&", false) => Command::Heading1,
        ("2" | "é", false) => Command::Heading2,
        ("3" | "\"", false) => Command::Heading3,
        ("0" | "à", false) => Command::Body,
        ("8" | "*", true) => Command::Bullets,
        ("7" | "&", true) => Command::Numbers,
        ("." | ">", true) => Command::Quote,
        ("n", _) => Command::NewNote,
        ("f", _) => Command::SearchNotes,
        ("p", _) => Command::Print,
        ("w", _) => Command::Hide,
        ("=" | "+", _) => Command::BiggerText,
        ("-" | "_", _) => Command::SmallerText,
        _ => return None,
    })
}

impl NoteView {
    // ---------- Pointer (positions are in logical pixels, relative to the text area) ----------

    pub fn pointer_pressed(&mut self, x: f32, y: f32, shift: bool, is_right_button: bool) -> Option<Request> {
        self.is_active = true;
        self.shows_toolbar = false;
        self.vertical_goal_x = None;
        let (position, at_row_end) = self.display.position_at(&self.document, x, y);
        if is_right_button {
            let (start, end) = self.document.selection();
            let is_on_selection = self.document.has_selection() && (start..=end).contains(&position);
            if !is_on_selection {
                self.document.set_caret(position, false);
                self.caret_at_row_end = at_row_end;
            }
            self.refresh(false);
            return Some(Request::OpenContextMenu { x, y });
        }
        let count = self.count_click(x, y);
        self.caret_at_row_end = at_row_end;
        let drag = match count {
            _ if shift && count == 1 => {
                self.document.set_caret(position, true);
                Drag::Characters
            }
            2 => {
                let (start, end) = self.document.word_at(position);
                self.document.select(start, end);
                self.caret_at_row_end = false;
                Drag::Words(start, end)
            }
            3 => {
                self.select_lines(position.line, position.line);
                Drag::Lines(position.line)
            }
            _ => {
                self.document.set_caret(position, false);
                Drag::Characters
            }
        };
        self.pointer.drag = Some(drag);
        self.pointer.drag_position = (x, y);
        self.refresh(false);
        self.restart_caret_blinking();
        None
    }

    fn count_click(&mut self, x: f32, y: f32) -> u32 {
        let now = Instant::now();
        let continues = |last: &&Click| {
            now.duration_since(last.time) < MULTIPLE_CLICK_DELAY
                && (x - last.x).abs() < MULTIPLE_CLICK_DISTANCE
                && (y - last.y).abs() < MULTIPLE_CLICK_DISTANCE
        };
        let count = self.pointer.last_click.as_ref().filter(continues).map_or(1, |last| last.count % 3 + 1);
        self.pointer.last_click = Some(Click { time: now, x, y, count });
        count
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        let Some(drag) = self.pointer.drag else { return };
        self.pointer.drag_position = (x, y);
        let (position, at_row_end) = self.display.position_at(&self.document, x, y);
        match drag {
            Drag::Characters => {
                self.document.set_caret(position, true);
                self.caret_at_row_end = at_row_end;
            }
            Drag::Words(first_start, first_end) => {
                let (start, end) = self.document.word_at(position);
                if position < first_start {
                    self.document.select(first_end, start);
                } else {
                    self.document.select(first_start, end.max(first_end));
                }
            }
            Drag::Lines(first) => self.select_lines(first, position.line),
        }
        // Scroll while the pointer is above or below the text.
        let view_height = self.display.height / self.display.scale;
        let distance = if y > view_height { y - view_height } else { y.min(0.0) };
        if distance == 0.0 {
            self.drag_scroll_timer.stop();
        } else {
            self.display.scroll += distance.clamp(-40.0, 40.0) * self.display.scale * 0.5;
            if !self.drag_scroll_timer.running() {
                let this = self.this.clone();
                self.drag_scroll_timer.start(TimerMode::Repeated, DRAG_SCROLL_INTERVAL, move || {
                    with_note(&this, |note| {
                        let (x, y) = note.pointer.drag_position;
                        note.pointer_moved(x, y);
                    });
                });
            }
        }
        self.refresh(distance == 0.0);
    }

    pub fn pointer_released(&mut self) {
        let was_dragging = self.pointer.drag.is_some();
        self.stop_dragging();
        if was_dragging && self.document.has_selection() {
            self.shows_toolbar = true;
            self.refresh(false);
        }
    }

    pub fn stop_dragging(&mut self) {
        self.pointer.drag = None;
        self.drag_scroll_timer.stop();
    }

    /// Selects whole lines; the caret goes to the side of `last`.
    fn select_lines(&mut self, first: usize, last: usize) {
        if last < first {
            self.document.select(self.document.after_line(first), Position::new(last, 0));
        } else {
            self.document.select(Position::new(first, 0), self.document.after_line(last));
        }
    }

    pub fn hotspot_clicked(&mut self, index: usize) -> Option<Request> {
        match self.display.hotspot_targets.get(index)? {
            HotspotTarget::Link(address) => Some(Request::OpenLink(address.clone())),
            HotspotTarget::Checkbox { line } => {
                let line = *line;
                self.is_active = true;
                formatting::toggle_task(&mut self.document, line);
                self.refresh(false);
                self.schedule_save();
                None
            }
        }
    }

    // ---------- Scrolling ----------

    pub fn scroll_by(&mut self, distance: f32) {
        self.scroll_to_offset(self.display.scroll - distance * self.display.scale);
        // While selecting, the selection follows.
        if self.pointer.drag.is_some() {
            let (x, y) = self.pointer.drag_position;
            self.pointer_moved(x, y);
        }
    }

    /// `position`: from 0 (top) to 1 (bottom).
    pub fn scroll_to(&mut self, position: f32) {
        self.scroll_to_offset(position.clamp(0.0, 1.0) * self.display.max_scroll());
    }

    fn scroll_to_offset(&mut self, offset: f32) {
        let Some(window) = self.window() else { return };
        let before = self.display.scroll;
        self.display.scroll = offset;
        self.show(&window);
        if self.display.scroll == before {
            return;
        }
        window.set_is_scrolling(true);
        let window = slint::ComponentHandle::as_weak(&window);
        self.scrollbar_timer.start(TimerMode::SingleShot, SCROLLBAR_DURATION, move || {
            if let Some(window) = window.upgrade() {
                window.set_is_scrolling(false);
            }
        });
    }

    // ---------- Keyboard ----------

    pub fn commit_composition(&mut self, text: &str) {
        self.show_composition("");
        self.edit(|note| note.document.insert(text, EditKind::Typing));
    }

    /// Returns whether the key was used, and what the application must do.
    pub fn key_pressed(&mut self, key: KeyPress) -> (bool, Option<Request>) {
        let KeyPress { text, ctrl, shift, alt } = key;
        let Some(character) = text.chars().next() else { return (false, None) };
        let is = |key: Key| character == char::from(key);
        // On Windows, AltGr is Ctrl and Alt together: it types characters.
        let is_shortcut = ctrl && !alt;
        let is_alt = alt && !ctrl;

        // Up and Down keep aiming at the same horizontal position.
        if !is_alt && (is(Key::UpArrow) || is(Key::DownArrow) || is(Key::PageUp) || is(Key::PageDown)) {
            let up = is(Key::UpArrow) || is(Key::PageUp);
            if is(Key::PageUp) || is(Key::PageDown) {
                self.move_by_page(up, shift);
            } else {
                self.move_by_row(up, shift);
            }
            self.show_edit(self.document.revision());
            return (true, None);
        }
        if is_shortcut && let Some(command) = shortcut(key) {
            return (true, self.run_command(command));
        }
        let clipboard_command = match () {
            _ if is(Key::Insert) && ctrl => Some(Command::Copy),
            _ if is(Key::Insert) && shift => Some(Command::Paste),
            _ if is(Key::Delete) && shift => Some(Command::Cut),
            _ => None,
        };
        if let Some(command) = clipboard_command {
            return (true, self.run_command(command));
        }
        if is(Key::Escape) && !self.document.has_selection() {
            return (false, None);
        }
        // Keys of the private use area have no character: function keys, volume…
        let is_function_key = ('\u{F700}'..='\u{F8FF}').contains(&character);
        let types_text = !is_shortcut && !is_alt && !character.is_control() && !is_function_key;
        let is_editing_key = [
            Key::LeftArrow,
            Key::RightArrow,
            Key::Home,
            Key::End,
            Key::Backspace,
            Key::Delete,
            Key::Return,
            Key::Tab,
            Key::Backtab,
            Key::Escape,
        ];
        let moves_lines = is_alt && (is(Key::UpArrow) || is(Key::DownArrow));
        if !types_text && !moves_lines && !is_editing_key.into_iter().any(is) {
            return (false, None);
        }
        self.edit(|note| {
            if moves_lines {
                note.move_selected_lines(is(Key::UpArrow), shift);
            } else if is(Key::LeftArrow) || is(Key::RightArrow) {
                note.move_horizontally(is(Key::LeftArrow), ctrl, shift);
            } else if is(Key::Home) || is(Key::End) {
                note.move_to_edge(is(Key::Home), ctrl, shift);
            } else if is(Key::Backspace) || is(Key::Delete) {
                note.delete(is(Key::Backspace), ctrl);
            } else if is(Key::Return) {
                note.press_enter(ctrl, shift);
            } else if is(Key::Tab) || is(Key::Backtab) {
                note.press_tab(shift || is(Key::Backtab));
            } else if is(Key::Escape) {
                note.document.set_caret(note.document.caret(), false);
            } else {
                formatting::type_text(&mut note.document, text);
            }
        });
        (true, None)
    }

    fn press_enter(&mut self, ctrl: bool, shift: bool) {
        if ctrl {
            formatting::toggle_selected_tasks(&mut self.document);
        } else if shift {
            self.document.insert("\n", EditKind::Other); // without continuing the list
        } else {
            formatting::insert_new_line(&mut self.document);
        }
    }

    fn press_tab(&mut self, is_back: bool) {
        let (start, end) = self.document.selection();
        if is_back {
            formatting::outdent_lines(&mut self.document);
        } else if start.line != end.line
            || (markdown::is_list_item(self.document.line(start.line))
                && !markdown::is_code(self.document.lines(), start.line))
        {
            formatting::indent_lines(&mut self.document);
        } else {
            self.document.insert("\t", EditKind::Typing);
        }
    }

    fn delete(&mut self, is_backward: bool, by_word: bool) {
        let document = &mut self.document;
        let caret = document.caret();
        if document.has_selection() {
            document.insert("", EditKind::Other);
        } else if is_backward && by_word {
            document.replace(document.previous_word(caret), caret, "", EditKind::Other);
        } else if is_backward {
            formatting::delete_backward(document);
        } else if by_word {
            document.replace(caret, document.next_word(caret), "", EditKind::Other);
        } else {
            document.replace(caret, document.next_char(caret), "", EditKind::Delete);
        }
        self.caret_at_row_end = false;
    }

    /// Alt+Up and Alt+Down move the lines; with Shift, they duplicate them.
    fn move_selected_lines(&mut self, up: bool, duplicate: bool) {
        let (start, end) = self.document.selection();
        // A selection that ends at the beginning of a line does not include it.
        let last = if end.line > start.line && end.column == 0 { end.line - 1 } else { end.line };
        self.document.move_lines(start.line, last, up, duplicate);
    }

    // ---------- Caret movements ----------

    fn move_horizontally(&mut self, left: bool, by_word: bool, extend: bool) {
        let document = &mut self.document;
        let caret = document.caret();
        let target = if document.has_selection() && !extend {
            let (start, end) = document.selection();
            if left { start } else { end }
        } else {
            match (left, by_word) {
                (true, false) => document.previous_char(caret),
                (true, true) => document.previous_word(caret),
                (false, false) => document.next_char(caret),
                (false, true) => document.next_word(caret),
            }
        };
        document.set_caret(target, extend);
        self.caret_at_row_end = false;
    }

    /// Home and End: edge of the displayed row, or of the text with Ctrl.
    fn move_to_edge(&mut self, start: bool, whole_text: bool, extend: bool) {
        let caret = self.document.caret();
        if whole_text {
            let target = if start { Position::default() } else { self.document.end() };
            self.document.set_caret(target, extend);
            self.caret_at_row_end = false;
            return;
        }
        let layout = self.display.line_layout(caret.line);
        let (_, row) = layout.caret_position(caret.column, self.caret_at_row_end);
        let (row_start, row_end) = layout.row_bytes(row);
        let is_wrapped = row + 1 < layout.rows.len();
        let column = if start {
            // First after the bullet or the checkbox, then at the very beginning.
            let prefix_end = markdown::prefix(self.document.line(caret.line)).end;
            if row > 0 {
                row_start
            } else if caret.column == prefix_end {
                0
            } else {
                prefix_end
            }
        } else {
            row_end
        };
        self.document.set_caret(Position::new(caret.line, column), extend);
        self.caret_at_row_end = !start && is_wrapped;
    }

    fn move_by_row(&mut self, up: bool, extend: bool) {
        if !extend && self.document.has_selection() {
            let (start, end) = self.document.selection();
            self.document.set_caret(if up { start } else { end }, false);
        }
        let caret = self.document.caret();
        let layout = self.display.line_layout(caret.line);
        let (x, row) = layout.caret_position(caret.column, self.caret_at_row_end);
        let goal_x = *self.vertical_goal_x.get_or_insert(x);
        let target = if up {
            if row > 0 {
                Some((caret.line, row - 1))
            } else {
                caret.line.checked_sub(1).map(|line| (line, self.display.line_layout(line).rows.len() - 1))
            }
        } else if row + 1 < layout.rows.len() {
            Some((caret.line, row + 1))
        } else {
            (caret.line + 1 < self.document.lines().len()).then_some((caret.line + 1, 0))
        };
        let Some((line, row)) = target else {
            let edge = if up { Position::default() } else { self.document.end() };
            self.document.set_caret(edge, extend);
            return;
        };
        let layout = self.display.line_layout(line);
        let (column, at_row_end) = layout.byte_at(goal_x, layout.rows[row].top + 1.0);
        self.document.set_caret(Position::new(line, column), extend);
        self.caret_at_row_end = at_row_end;
    }

    fn move_by_page(&mut self, up: bool, extend: bool) {
        let row_height = self.display.theme.font_size * LINE_HEIGHT;
        let rows = ((self.display.height / row_height).floor() as i32 - 1).max(1);
        let (_, top_before, _) = self.caret_rect();
        for _ in 0..rows {
            self.move_by_row(up, extend);
        }
        let (_, top_after, _) = self.caret_rect();
        self.display.scroll += top_after - top_before;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        let press = |text, shift| shortcut(KeyPress { text, ctrl: true, shift, alt: false });
        assert_eq!(press("B", false), Some(Command::Bold), "Caps Lock changes nothing");
        assert_eq!(press("z", true), Some(Command::Redo));
        assert_eq!(press("é", false), Some(Command::Heading2));
        assert_eq!(press("&", true), Some(Command::Numbers));
        assert_eq!(press("q", false), None);
    }
}
