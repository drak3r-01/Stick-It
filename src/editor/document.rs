//! Text of a note: lines, caret, selection, undo history.
//!
//! Every change goes through `replace`, which records how to undo it. Movements that depend on the display (up and
//! down, wrapped rows) belong to the note view, which knows the layout.
use crate::storage::merge::matching_lines;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

/// A place in the text: line number, and byte offset in the line.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    pub fn new(line: usize, column: usize) -> Self {
        Position { line, column }
    }
}

/// Successive edits of the same kind are undone together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Typing,
    Backspace,
    Delete,
    Other,
}

/// Replacement of `removed` by `inserted` at `at`.
#[derive(Clone, Debug)]
struct Edit {
    at: Position,
    removed: String,
    inserted: String,
}

/// Anchor and caret.
type Selection = (Position, Position);

/// What one "undo" cancels.
#[derive(Clone, Debug)]
struct UndoStep {
    edits: Vec<Edit>,
    kind: EditKind,
    selection_before: Selection,
    selection_after: Selection,
    time: Instant,
}

const MAX_UNDO_STEPS: usize = 500;
const TYPING_PAUSE: Duration = Duration::from_millis(1500);

pub struct Document {
    lines: Vec<String>,
    /// Identifier of each line, renewed when the line changes: the view uses it as a cache key, without reading the
    /// text again.
    line_ids: Vec<u64>,
    next_line_id: u64,
    caret: Position,
    /// The other end of the selection; equal to the caret when nothing is selected.
    anchor: Position,
    /// Incremented by each change of the text.
    revision: u64,
    undo_steps: Vec<UndoStep>,
    redo_steps: Vec<UndoStep>,
    /// Step being recorded by `group`.
    open_group: Option<UndoStep>,
    /// The next edit starts a new undo step.
    step_closed: bool,
}

/// End of `text` once inserted at `at`.
fn end_of(at: Position, text: &str) -> Position {
    match text.rfind('\n') {
        Some(i) => Position::new(at.line + text.matches('\n').count(), text.len() - i - 1),
        None => Position::new(at.line, at.column + text.len()),
    }
}

#[derive(PartialEq, Clone, Copy)]
enum CharClass {
    Space,
    Word,
    Punctuation,
}

fn class_of(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

impl Document {
    pub fn new(text: &str) -> Self {
        let lines: Vec<String> = text.split('\n').map(String::from).collect();
        let count = lines.len() as u64;
        Document {
            lines,
            line_ids: (0..count).collect(),
            next_line_id: count,
            caret: Position::default(),
            anchor: Position::default(),
            revision: 0,
            undo_steps: vec![],
            redo_steps: vec![],
            open_group: None,
            step_closed: true,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn byte_count(&self) -> usize {
        self.lines.iter().map(|line| line.len() + 1).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line(&self, index: usize) -> &str {
        &self.lines[index]
    }

    pub fn line_ids(&self) -> &[u64] {
        &self.line_ids
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn caret(&self) -> Position {
        self.caret
    }

    pub fn anchor(&self) -> Position {
        self.anchor
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// Start and end of the selection, in the order of the text.
    pub fn selection(&self) -> (Position, Position) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn end_of_line(&self, line: usize) -> Position {
        Position::new(line, self.lines[line].len())
    }

    pub fn end(&self) -> Position {
        self.end_of_line(self.lines.len() - 1)
    }

    /// Start of the line after `line`, or end of the text.
    pub fn after_line(&self, line: usize) -> Position {
        if line + 1 < self.lines.len() { Position::new(line + 1, 0) } else { self.end_of_line(line) }
    }

    /// Nearest valid position.
    pub fn clamp(&self, position: Position) -> Position {
        let line = position.line.min(self.lines.len() - 1);
        let text = &self.lines[line];
        let mut column = position.column.min(text.len());
        while !text.is_char_boundary(column) {
            column -= 1;
        }
        Position::new(line, column)
    }

    pub fn slice(&self, start: Position, end: Position) -> String {
        if start.line == end.line {
            return self.lines[start.line][start.column..end.column].to_string();
        }
        let mut text = self.lines[start.line][start.column..].to_string();
        for line in &self.lines[start.line + 1..end.line] {
            text.push('\n');
            text.push_str(line);
        }
        text.push('\n');
        text.push_str(&self.lines[end.line][..end.column]);
        text
    }

    pub fn selected_text(&self) -> String {
        let (start, end) = self.selection();
        self.slice(start, end)
    }

    /// Moves the caret; `extend` keeps the anchor in place, to select.
    pub fn set_caret(&mut self, position: Position, extend: bool) {
        self.caret = self.clamp(position);
        if !extend {
            self.anchor = self.caret;
        }
        self.step_closed = true;
    }

    pub fn select(&mut self, anchor: Position, caret: Position) {
        self.anchor = self.clamp(anchor);
        self.caret = self.clamp(caret);
        self.step_closed = true;
    }

    pub fn select_all(&mut self) {
        self.select(Position::default(), self.end());
    }

    // ---------- Changes ----------

    /// The only function that changes the text. Returns the end of the inserted text.
    fn replace_unrecorded(&mut self, start: Position, end: Position, text: &str) -> Position {
        let tail = self.lines[end.line].split_off(end.column);
        let mut new_lines = text.split('\n');
        let first = new_lines.next().unwrap_or("");
        self.lines[start.line].truncate(start.column);
        self.lines[start.line].push_str(first);
        let mut added: Vec<String> = new_lines.map(String::from).collect();
        match added.last_mut() {
            Some(last) => last.push_str(&tail),
            // When everything happens in one line, `truncate` left its beginning, and the end goes back.
            None => self.lines[start.line].push_str(&tail),
        }

        let first_id = self.next_line_id;
        let added_ids = first_id + 1..first_id + 1 + added.len() as u64;
        self.next_line_id = added_ids.end;
        self.line_ids[start.line] = first_id;
        self.line_ids.splice(start.line + 1..=end.line, added_ids);
        self.lines.splice(start.line + 1..=end.line, added);
        self.revision += 1;
        end_of(start, text)
    }

    /// Replaces the text between two positions, and puts the caret after the new text.
    pub fn replace(&mut self, a: Position, b: Position, text: &str, kind: EditKind) -> Position {
        let (start, end) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        let removed = self.slice(start, end);
        if removed.is_empty() && text.is_empty() {
            return start;
        }
        let selection_before = (self.anchor, self.caret);
        let new_end = self.replace_unrecorded(start, end, text);
        self.caret = new_end;
        self.anchor = new_end;
        self.record(Edit { at: start, removed, inserted: text.to_string() }, kind, selection_before);
        new_end
    }

    /// Replaces the selection (typing, paste).
    pub fn insert(&mut self, text: &str, kind: EditKind) -> Position {
        let (start, end) = self.selection();
        self.replace(start, end, text, if start == end { kind } else { EditKind::Other })
    }

    /// Replaces a part of the text that is not the selection: the caret and the anchor stay on the same characters.
    pub fn replace_elsewhere(&mut self, start: Position, end: Position, text: &str) {
        let (anchor, caret) = (self.anchor, self.caret);
        let new_end = self.replace(start, end, text, EditKind::Other);
        let moved = |position: Position| {
            if position < start || (position == start && start != end) {
                position
            } else if position <= end {
                new_end
            } else if position.line == end.line {
                Position::new(new_end.line, new_end.column + position.column - end.column)
            } else {
                Position::new(new_end.line + position.line - end.line, position.column)
            }
        };
        self.select(moved(anchor), moved(caret));
    }

    /// Replaces the whole text by a version changed elsewhere, as one undoable edit per changed part. The caret and
    /// the selection stay on the same text.
    pub fn update_to(&mut self, text: &str) {
        let new_lines: Vec<&str> = text.split('\n').collect();
        let old_lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        let matches = matching_lines(&old_lines, &new_lines);
        // Parts that differ: old lines and new lines, from the end so that the line numbers stay valid.
        let mut changes = vec![];
        let (mut old_end, mut new_end) = (old_lines.len(), new_lines.len());
        for i in (0..old_lines.len()).rev().filter(|i| matches[*i].is_some()).map(Some).chain([None]) {
            let (old_start, new_start) = i.map_or((0, 0), |i| (i + 1, matches[i].unwrap() + 1));
            if old_start != old_end || new_start != new_end {
                changes.push((old_start, old_end, new_start, new_end));
            }
            if let Some(i) = i {
                (old_end, new_end) = (i, matches[i].unwrap());
            }
        }
        if changes.is_empty() {
            return;
        }
        let moved = |position: Position| {
            if let Some(line) = matches[position.line] {
                return Position::new(line, position.column);
            }
            // The line of the caret changed: stay at the same distance from the unchanged line above.
            let above = (0..position.line).rev().find_map(|i| Some((i, matches[i]?)));
            let line = above.map_or(position.line, |(old, new)| new + position.line - old);
            Position::new(line, position.column)
        };
        let (anchor, caret) = (moved(self.anchor), moved(self.caret));
        self.group(|document| {
            for (old_start, old_end, new_start, new_end) in changes {
                let added = new_lines[new_start..new_end].join("\n");
                document.replace_lines(old_start, old_end, (new_start < new_end).then_some(added.as_str()));
            }
        });
        self.select(anchor, caret);
    }

    /// Replaces the lines `start..end` by `text` (`None`: just removes them).
    fn replace_lines(&mut self, start: usize, end: usize, text: Option<&str>) {
        let last = self.lines.len();
        let (from, to, text) = match (start == end, text) {
            (_, None) if end < last => (Position::new(start, 0), Position::new(end, 0), String::new()),
            (_, None) if start > 0 => (self.end_of_line(start - 1), self.end(), String::new()),
            (_, None) => (Position::default(), self.end(), String::new()),
            (false, Some(text)) => (Position::new(start, 0), self.end_of_line(end - 1), text.to_string()),
            (true, Some(text)) if start < last => {
                (Position::new(start, 0), Position::new(start, 0), format!("{text}\n"))
            }
            (true, Some(text)) => (self.end(), self.end(), format!("\n{text}")),
        };
        self.replace(from, to, &text, EditKind::Other);
    }

    /// Runs several edits that will be undone at once.
    pub fn group<R>(&mut self, edits: impl FnOnce(&mut Self) -> R) -> R {
        if self.open_group.is_some() {
            return edits(self); // already part of a group
        }
        let selection = (self.anchor, self.caret);
        self.open_group = Some(UndoStep {
            edits: vec![],
            kind: EditKind::Other,
            selection_before: selection,
            selection_after: selection,
            time: Instant::now(),
        });
        let result = edits(self);
        let step = self.open_group.take().expect("opened above");
        if !step.edits.is_empty() {
            self.push_undo_step(UndoStep { selection_after: (self.anchor, self.caret), ..step });
        }
        self.step_closed = true;
        result
    }

    /// Moves the lines `first..=last` one line up or down, or duplicates them (Alt+Up, Alt+Shift+Up, as in VS Code).
    /// The selection follows. Returns false when there is nothing to do.
    pub fn move_lines(&mut self, first: usize, last: usize, up: bool, duplicate: bool) -> bool {
        let at_edge = if up { first == 0 } else { last + 1 >= self.lines.len() };
        if !duplicate && at_edge {
            return false;
        }
        let (anchor, caret) = (self.anchor, self.caret);
        let block = self.lines[first..=last].join("\n");
        let (start, end) = (Position::new(first, 0), self.end_of_line(last));
        match (duplicate, up) {
            (true, true) => self.replace(start, start, &format!("{block}\n"), EditKind::Other),
            (true, false) => self.replace(end, end, &format!("\n{block}"), EditKind::Other),
            (false, true) => {
                let above = format!("{block}\n{}", self.lines[first - 1]);
                self.replace(Position::new(first - 1, 0), end, &above, EditKind::Other)
            }
            (false, false) => {
                let below = format!("{}\n{block}", self.lines[last + 1]);
                self.replace(start, self.end_of_line(last + 1), &below, EditKind::Other)
            }
        };
        let moved = |position: Position| {
            let line = match (duplicate, up) {
                (true, true) => position.line,
                (true, false) => position.line + last - first + 1,
                (false, true) => position.line.saturating_sub(1),
                (false, false) => position.line + 1,
            };
            Position::new(line, position.column)
        };
        self.select(moved(anchor), moved(caret));
        true
    }

    // ---------- Undo ----------

    fn record(&mut self, edit: Edit, kind: EditKind, selection_before: Selection) {
        self.redo_steps.clear();
        let selection_after = (self.anchor, self.caret);
        if let Some(group) = &mut self.open_group {
            group.edits.push(edit);
            return;
        }
        let now = Instant::now();
        let previous = self.undo_steps.last_mut().filter(|step| {
            !self.step_closed
                && step.kind == kind
                && now.duration_since(step.time) < TYPING_PAUSE
                && step.edits.len() == 1
        });
        self.step_closed = false;
        if let Some(step) = previous
            && extend_edit(&mut step.edits[0], &edit, kind)
        {
            step.selection_after = selection_after;
            step.time = now;
            return;
        }
        self.push_undo_step(UndoStep { edits: vec![edit], kind, selection_before, selection_after, time: now });
    }

    fn push_undo_step(&mut self, step: UndoStep) {
        self.undo_steps.push(step);
        if self.undo_steps.len() > MAX_UNDO_STEPS {
            self.undo_steps.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_steps.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_steps.is_empty()
    }

    pub fn undo(&mut self) {
        let Some(step) = self.undo_steps.pop() else { return };
        for edit in step.edits.iter().rev() {
            self.replace_unrecorded(edit.at, end_of(edit.at, &edit.inserted), &edit.removed);
        }
        (self.anchor, self.caret) = step.selection_before;
        self.redo_steps.push(step);
        self.step_closed = true;
    }

    pub fn redo(&mut self) {
        let Some(step) = self.redo_steps.pop() else { return };
        for edit in &step.edits {
            self.replace_unrecorded(edit.at, end_of(edit.at, &edit.removed), &edit.inserted);
        }
        (self.anchor, self.caret) = step.selection_after;
        self.undo_steps.push(step);
        self.step_closed = true;
    }

    // ---------- Movements ----------

    /// Previous character as the user sees it: an emoji made of several code points, or a letter with a combining
    /// accent, counts as one.
    pub fn previous_char(&self, from: Position) -> Position {
        if from.column > 0 {
            let before = &self.lines[from.line][..from.column];
            Position::new(from.line, before.grapheme_indices(true).next_back().map_or(0, |(i, _)| i))
        } else if from.line > 0 {
            self.end_of_line(from.line - 1)
        } else {
            from
        }
    }

    pub fn next_char(&self, from: Position) -> Position {
        let after = &self.lines[from.line][from.column..];
        match after.graphemes(true).next() {
            Some(grapheme) => Position::new(from.line, from.column + grapheme.len()),
            None => self.after_line(from.line),
        }
    }

    /// Start of the next word (Ctrl+Right).
    pub fn next_word(&self, from: Position) -> Position {
        let after = &self.lines[from.line][from.column..];
        let Some(first) = after.chars().next() else { return self.next_char(from) };
        let class = class_of(first);
        let rest = after.trim_start_matches(|c| class != CharClass::Space && class_of(c) == class);
        let rest = rest.trim_start_matches(|c| class_of(c) == CharClass::Space);
        Position::new(from.line, from.column + after.len() - rest.len())
    }

    /// Start of the previous word (Ctrl+Left).
    pub fn previous_word(&self, from: Position) -> Position {
        if from.column == 0 {
            return self.previous_char(from);
        }
        let before = self.lines[from.line][..from.column].trim_end_matches(|c| class_of(c) == CharClass::Space);
        let Some(last) = before.chars().next_back() else { return Position::new(from.line, 0) };
        let class = class_of(last);
        Position::new(from.line, before.trim_end_matches(|c| class_of(c) == class).len())
    }

    /// The word (or run of spaces, or of punctuation) at a position, for a double click.
    pub fn word_at(&self, at: Position) -> (Position, Position) {
        let (before, after) = self.lines[at.line].split_at(at.column);
        let Some(c) = after.chars().next().or_else(|| before.chars().next_back()) else { return (at, at) };
        let class = class_of(c);
        let start = before.trim_end_matches(|c| class_of(c) == class).len();
        let end = at.column + after.len() - after.trim_start_matches(|c| class_of(c) == class).len();
        (Position::new(at.line, start), Position::new(at.line, end))
    }
}

/// Merges an edit into the previous one if it continues it. Returns false when it needs its own undo step.
fn extend_edit(previous: &mut Edit, edit: &Edit, kind: EditKind) -> bool {
    match kind {
        EditKind::Typing => {
            // One step per word: a letter after a space starts a new one.
            let new_word = previous.inserted.ends_with(' ') && !edit.inserted.starts_with(' ');
            let continues = previous.removed.is_empty()
                && edit.removed.is_empty()
                && !edit.inserted.contains('\n')
                && end_of(previous.at, &previous.inserted) == edit.at;
            if continues && !new_word {
                previous.inserted.push_str(&edit.inserted);
            }
            continues && !new_word
        }
        EditKind::Backspace => {
            let continues = previous.inserted.is_empty() && end_of(edit.at, &edit.removed) == previous.at;
            if continues {
                previous.removed.insert_str(0, &edit.removed);
                previous.at = edit.at;
            }
            continues
        }
        EditKind::Delete => {
            let continues = previous.inserted.is_empty() && edit.at == previous.at;
            if continues {
                previous.removed.push_str(&edit.removed);
            }
            continues
        }
        EditKind::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: usize, column: usize) -> Position {
        Position::new(line, column)
    }

    #[test]
    fn replace_undo_redo() {
        let mut doc = Document::new("ab\ncd");
        doc.set_caret(at(0, 1), false);
        doc.insert("X\nY", EditKind::Other);
        assert_eq!((doc.text().as_str(), doc.caret()), ("aX\nYb\ncd", at(1, 1)));
        doc.replace(at(0, 1), at(2, 1), "", EditKind::Other);
        assert_eq!(doc.text(), "ad");
        doc.undo();
        doc.undo();
        assert_eq!(doc.text(), "ab\ncd");
        doc.redo();
        assert_eq!(doc.text(), "aX\nYb\ncd");
    }

    #[test]
    fn typing_is_undone_word_by_word() {
        let mut doc = Document::new("");
        for c in ["h", "e", "y", " ", "y", "o", "u"] {
            doc.insert(c, EditKind::Typing);
        }
        assert_eq!(doc.text(), "hey you");
        doc.undo();
        assert_eq!(doc.text(), "hey ");
        doc.undo();
        assert_eq!(doc.text(), "");
    }

    #[test]
    fn repeated_backspace_is_undone_at_once() {
        let mut doc = Document::new("abcd");
        doc.set_caret(at(0, 4), false);
        for _ in 0..3 {
            doc.replace(doc.previous_char(doc.caret()), doc.caret(), "", EditKind::Backspace);
        }
        assert_eq!(doc.text(), "a");
        doc.undo();
        assert_eq!(doc.text(), "abcd");
    }

    #[test]
    fn grouped_edits_are_undone_at_once() {
        let mut doc = Document::new("a b");
        doc.group(|doc| {
            doc.replace(at(0, 3), at(0, 3), "**", EditKind::Other);
            doc.group(|doc| doc.replace(at(0, 2), at(0, 2), "**", EditKind::Other));
        });
        assert_eq!(doc.text(), "a **b**");
        doc.undo();
        assert_eq!(doc.text(), "a b");
    }

    #[test]
    fn movements_in_utf8() {
        let doc = Document::new("é😀 mot-clé\nx");
        assert_eq!(doc.next_char(at(0, 0)), at(0, 2));
        assert_eq!(doc.next_char(at(0, 2)), at(0, 6));
        assert_eq!(doc.previous_char(at(1, 0)), at(0, 15));
        assert_eq!(doc.word_at(at(0, 8)), (at(0, 7), at(0, 10)));
        assert_eq!(doc.next_word(at(0, 7)), at(0, 10));
        assert_eq!(doc.previous_word(at(0, 15)), at(0, 11));
        assert_eq!(doc.next_word(at(0, 15)), at(1, 0));
        assert_eq!(doc.previous_word(at(0, 7)), at(0, 2));
        assert_eq!(doc.clamp(at(0, 1)), at(0, 0));
    }

    #[test]
    fn emoji_sequences_count_as_one_character() {
        // Skin tone, flag, family, letter with a combining accent.
        let doc = Document::new("a👍🏽🇫🇷👨\u{200D}👩\u{200D}👧e\u{301}b");
        let mut position = at(0, 0);
        let columns: Vec<usize> = (0..6)
            .map(|_| {
                position = doc.next_char(position);
                position.column
            })
            .collect();
        assert_eq!(columns, [1, 9, 17, 35, 38, 39]);
        assert_eq!(doc.previous_char(at(0, 17)), at(0, 9));
        assert_eq!(doc.previous_char(at(0, 38)), at(0, 35));
    }

    #[test]
    fn move_and_duplicate_lines() {
        let mut doc = Document::new("a\nb\nc\nd");
        doc.select(at(1, 1), at(2, 0));
        assert!(doc.move_lines(1, 2, true, false));
        assert_eq!((doc.text().as_str(), doc.selection()), ("b\nc\na\nd", (at(0, 1), at(1, 0))));
        assert!(!doc.move_lines(0, 1, true, false) && !doc.move_lines(3, 3, false, false));
        assert!(doc.move_lines(0, 1, false, false));
        assert_eq!(doc.text(), "a\nb\nc\nd");
        doc.undo();
        assert_eq!(doc.text(), "b\nc\na\nd");
        doc.set_caret(at(3, 1), false);
        assert!(doc.move_lines(3, 3, true, true));
        assert_eq!((doc.text().as_str(), doc.caret()), ("b\nc\na\nd\nd", at(3, 1)));
    }

    #[test]
    fn line_ids_change_with_their_line_only() {
        let mut doc = Document::new("a\nb\nc");
        let before = doc.line_ids().to_vec();
        doc.set_caret(at(1, 1), false);
        doc.insert("x\ny", EditKind::Other);
        let after = doc.line_ids().to_vec();
        assert_eq!((after.len(), after[0], after[3]), (4, before[0], before[2]));
        assert!(!before.contains(&after[1]) && !before.contains(&after[2]) && after[1] != after[2]);
        doc.undo();
        assert_eq!((doc.text().as_str(), doc.line_ids().len()), ("a\nb\nc", 3));
    }

    #[test]
    fn update_from_elsewhere_keeps_the_caret_in_place() {
        for (old, new) in [
            ("a\nb\nc", "x\na\nb\nc"),
            ("a\nb\nc", "a\nc"),
            ("a\nb\nc", "a\nb"),
            ("a\nb\nc", "A\nb\nC\nd"),
            ("a", ""),
            ("", "a\nb"),
            ("a\nb", "c\nd\ne"),
            ("a\n\nb\n", "a\nb\n\n"),
        ] {
            let mut doc = Document::new(old);
            doc.update_to(new);
            assert_eq!(doc.text(), new, "{old:?} -> {new:?}");
            doc.undo();
            assert_eq!(doc.text(), old);
        }
        let mut doc = Document::new("a\nhello\nc");
        doc.set_caret(at(1, 3), false);
        doc.update_to("x\na\nhello\nC");
        assert_eq!(doc.caret(), at(2, 3));
    }
}
