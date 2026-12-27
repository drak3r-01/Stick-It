//! Editing commands that know about markdown: bold, headings, lists, links, Enter in a list…
use super::document::{Document, EditKind, Position};
use super::markdown::{self, EnterAction, PrefixKind, Style};

/// Structure of a paragraph, chosen in the menu or with a shortcut.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ParagraphStyle {
    Body,
    Heading(u8),
    Tasks,
    Bullets,
    Numbers,
    Quote,
}

impl ParagraphStyle {
    /// Marker of the `index`-th paragraph.
    fn marker(self, index: usize) -> String {
        match self {
            ParagraphStyle::Body => String::new(),
            ParagraphStyle::Heading(level) => format!("{} ", "#".repeat(level as usize)),
            ParagraphStyle::Tasks => "- [ ] ".into(),
            ParagraphStyle::Bullets => "- ".into(),
            ParagraphStyle::Numbers => format!("{}. ", index + 1),
            ParagraphStyle::Quote => "> ".into(),
        }
    }

    pub fn of_line(line: &str) -> Self {
        match markdown::prefix(line).kind {
            PrefixKind::None => ParagraphStyle::Body,
            PrefixKind::Heading(level) => ParagraphStyle::Heading(level),
            PrefixKind::Task { .. } => ParagraphStyle::Tasks,
            PrefixKind::Bullet => ParagraphStyle::Bullets,
            PrefixKind::Ordered => ParagraphStyle::Numbers,
            PrefixKind::Quote { .. } => ParagraphStyle::Quote,
        }
    }
}

/// Formats at the caret, or at the start of the selection.
pub fn active_style(document: &Document) -> Style {
    let (start, _) = document.selection();
    markdown::style_at(document.line(start.line), start.column)
}

// ---------- Typing ----------

/// Characters that surround the selection instead of replacing it.
fn surrounding_pair(typed: &str) -> Option<(&str, &str)> {
    Some(match typed {
        "*" | "_" | "~" | "`" | "\"" => (typed, typed),
        "(" => ("(", ")"),
        "[" => ("[", "]"),
        "{" => ("{", "}"),
        "«" => ("«\u{A0}", "\u{A0}»"),
        _ => return None,
    })
}

pub fn type_text(document: &mut Document, typed: &str) {
    let (start, end) = document.selection();
    if let Some((opening, closing)) = surrounding_pair(typed).filter(|_| start != end && start.line == end.line) {
        let inner = document.slice(start, end);
        document.group(|document| {
            document.replace(start, end, &format!("{opening}{inner}{closing}"), EditKind::Other);
            let inner_start = Position::new(start.line, start.column + opening.len());
            document.select(inner_start, Position::new(start.line, inner_start.column + inner.len()));
        });
        return;
    }
    document.insert(typed, EditKind::Typing);
    // "[] " or "[ ] " at the beginning of a line becomes a checkbox.
    if typed == " " {
        let caret = document.caret();
        let before = &document.line(caret.line)[..caret.column];
        let typed_box = before.trim_start();
        if matches!(typed_box, "[] " | "[ ] ") && !markdown::is_code(document.lines(), caret.line) {
            let box_start = Position::new(caret.line, caret.column - typed_box.len());
            document.replace(box_start, caret, "- [ ] ", EditKind::Other);
        }
    }
}

/// Enter: continues the list or the quote of the current line, or leaves it when the item is empty.
pub fn insert_new_line(document: &mut Document) {
    document.group(|document| {
        document.insert("", EditKind::Other);
        let caret = document.caret();
        if markdown::is_code(document.lines(), caret.line) {
            let before = &document.line(caret.line)[..caret.column];
            let indentation = &before[..before.len() - before.trim_start_matches([' ', '\t']).len()];
            document.insert(&format!("\n{indentation}"), EditKind::Other);
            return;
        }
        match markdown::on_enter(document.line(caret.line), caret.column) {
            Some(EnterAction::Continue(marker)) => {
                document.insert(&format!("\n{marker}"), EditKind::Other);
                renumber_after(document, caret.line + 1);
            }
            Some(EnterAction::ReplaceLine(line)) => {
                let end = document.end_of_line(caret.line);
                document.replace(Position::new(caret.line, 0), end, &line, EditKind::Other);
            }
            None => {
                document.insert("\n", EditKind::Other);
            }
        }
    });
}

/// Makes the numbers that follow `line` continue from it.
fn renumber_after(document: &mut Document, line: usize) {
    for (line, start, end, number) in markdown::renumbered_items(document.lines(), line) {
        document.replace_elsewhere(Position::new(line, start), Position::new(line, end), &number.to_string());
    }
}

/// Backspace without selection. At the beginning of a list item, it removes the indentation, then the marker.
pub fn delete_backward(document: &mut Document) {
    let caret = document.caret();
    let line = document.line(caret.line);
    let prefix = markdown::prefix(line);
    let is_removable = !matches!(prefix.kind, PrefixKind::None | PrefixKind::Heading(_));
    if is_removable && caret.column == prefix.end && !markdown::is_code(document.lines(), caret.line) {
        let outdent = markdown::outdent_width(line);
        if outdent > 0 {
            document.replace_elsewhere(Position::new(caret.line, 0), Position::new(caret.line, outdent), "");
        } else {
            document.replace(Position::new(caret.line, prefix.indent), caret, "", EditKind::Other);
        }
    } else {
        document.replace(document.previous_char(caret), caret, "", EditKind::Backspace);
    }
}

pub fn indent_lines(document: &mut Document) {
    let (start, end) = document.selection();
    document.group(|document| {
        for line in start.line..=end.line {
            if !document.line(line).is_empty() || start.line == end.line {
                document.replace_elsewhere(Position::new(line, 0), Position::new(line, 0), "  ");
            }
        }
    });
}

pub fn outdent_lines(document: &mut Document) {
    let (start, end) = document.selection();
    document.group(|document| {
        for line in start.line..=end.line {
            let width = markdown::outdent_width(document.line(line));
            document.replace_elsewhere(Position::new(line, 0), Position::new(line, width), "");
        }
    });
}

// ---------- Formats inside the text ----------

/// Adds `marker` (`**`, `*`, `==`…) around the selection or the word at the caret, or removes it if it is there.
pub fn toggle_format(document: &mut Document, marker: &str) {
    let (start, end) = document.selection();
    if start != end {
        document.group(|document| {
            if start.line == end.line {
                toggle_in_line(document, start.line, start.column, end.column, marker);
                return;
            }
            for line in start.line..=end.line {
                let text = document.line(line);
                let from = if line == start.line { start.column } else { markdown::prefix(text).end };
                let to = if line == end.line { end.column } else { text.len() };
                toggle_in_line(document, line, from.min(to), to, marker);
            }
            document.select(start, document.end_of_line(end.line));
        });
        return;
    }
    let (word_start, word_end) = document.word_at(start);
    let word = document.slice(word_start, word_end);
    let is_word = !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '\''));
    let length = marker.len();
    if is_word {
        document.group(|document| toggle_in_line(document, start.line, word_start.column, word_end.column, marker));
    } else if markdown::is_wrapped(document.line(start.line), start.column, start.column, marker) {
        // Nothing between the markers yet: take them back.
        let around = |column| Position::new(start.line, column);
        document.replace(around(start.column - length), around(start.column + length), "", EditKind::Other);
    } else {
        document.insert(&format!("{marker}{marker}"), EditKind::Other);
        document.set_caret(Position::new(start.line, start.column + length), false);
    }
}

/// Toggles a format between two columns of a line, and selects the text without its markers.
fn toggle_in_line(document: &mut Document, line: usize, from: usize, to: usize, marker: &str) {
    let text = document.line(line).to_string();
    // The markers do not work next to a space.
    let selected = &text[from..to];
    let start = from + selected.len() - selected.trim_start().len();
    let end = to - (selected.len() - selected.trim_end().len());
    if start >= end {
        return;
    }
    let at = |column| Position::new(line, column);
    let length = marker.len();
    let inner = &text[start..end];
    let includes_markers = inner.len() >= 2 * length
        && inner.starts_with(marker)
        && inner.ends_with(marker)
        && (marker != "*" || !inner.starts_with("**"));
    if markdown::is_wrapped(&text, start, end, marker) {
        document.replace(at(start - length), at(end + length), inner, EditKind::Other);
        document.select(at(start - length), at(end - length));
    } else if includes_markers {
        document.replace(at(start), at(end), &inner[length..inner.len() - length], EditKind::Other);
        document.select(at(start), at(end - 2 * length));
    } else {
        // "a **b** c" made bold gives "**a b c**".
        let inner = if length >= 2 { inner.replace(marker, "") } else { inner.to_string() };
        document.replace(at(start), at(end), &format!("{marker}{inner}{marker}"), EditKind::Other);
        document.select(at(start + length), at(start + length + inner.len()));
    }
}

pub fn is_web_address(text: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| text.starts_with(scheme)) && !text.contains(char::is_whitespace)
}

/// Turns the selection into a link, and puts the caret where the other half must be typed.
pub fn insert_link(document: &mut Document) {
    let (start, end) = document.selection();
    if start.line != end.line {
        return;
    }
    let selected = document.slice(start, end);
    let (link, caret) = if is_web_address(&selected) {
        (format!("[]({selected})"), 1)
    } else {
        (format!("[{selected}]()"), selected.len() + 3)
    };
    document.replace(start, end, &link, EditKind::Other);
    document.set_caret(Position::new(start.line, start.column + caret), false);
}

/// Pastes a text; an address pasted on a selection makes it a link.
pub fn paste(document: &mut Document, text: &str) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (start, end) = document.selection();
    let address = text.trim();
    if start != end && start.line == end.line && is_web_address(address) {
        let link = format!("[{}]({address})", document.slice(start, end));
        document.replace(start, end, &link, EditKind::Other);
    } else {
        document.insert(&text, EditKind::Other);
    }
}

// ---------- Paragraphs ----------

/// Gives a style to the selected paragraphs, or removes it if the first one has it already.
pub fn toggle_paragraph_style(document: &mut Document, style: ParagraphStyle) {
    let (start, end) = document.selection();
    let already = ParagraphStyle::of_line(document.line(start.line)) == style;
    let style = if already { ParagraphStyle::Body } else { style };
    document.group(|document| {
        let mut index = 0;
        for line in start.line..=end.line {
            let text = document.line(line);
            if text.trim().is_empty() && start.line != end.line {
                continue;
            }
            let prefix = markdown::prefix(text);
            let marker_end = prefix.end.max(prefix.indent);
            let marker = style.marker(index);
            document.replace_elsewhere(Position::new(line, prefix.indent), Position::new(line, marker_end), &marker);
            index += 1;
        }
    });
}

pub fn insert_code_block(document: &mut Document) {
    let (start, end) = document.selection();
    document.group(|document| {
        let end = document.end_of_line(end.line);
        document.replace(end, end, "\n```", EditKind::Other);
        let start = Position::new(start.line, 0);
        document.replace(start, start, "```\n", EditKind::Other);
        document.set_caret(Position::new(start.line + 1, 0), false);
    });
}

/// Checks or unchecks a task.
pub fn toggle_task(document: &mut Document, line: usize) {
    let prefix = markdown::prefix(document.line(line));
    if let PrefixKind::Task { done } = prefix.kind {
        let column = prefix.indent + markdown::TASK_MARK_OFFSET;
        let mark = if done { " " } else { "x" };
        document.replace_elsewhere(Position::new(line, column), Position::new(line, column + 1), mark);
    }
}

pub fn toggle_selected_tasks(document: &mut Document) {
    let (start, end) = document.selection();
    document.group(|document| (start.line..=end.line).for_each(|line| toggle_task(document, line)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Document from a text where `|` is the caret, and `^` the other end of the selection.
    fn document(marked: &str) -> Document {
        let position = |mark: char| {
            let text: String = marked.chars().filter(|c| !matches!(c, '|' | '^') || *c == mark).collect();
            let before = &text[..text.find(mark)?];
            Some(Position::new(before.matches('\n').count(), before.len() - before.rfind('\n').map_or(0, |i| i + 1)))
        };
        let mut document = Document::new(&marked.replace(['|', '^'], ""));
        let caret = position('|').unwrap();
        document.select(position('^').unwrap_or(caret), caret);
        document
    }

    fn marked(document: &Document) -> String {
        let mut lines = document.lines().to_vec();
        let mut marks = vec![(document.caret(), '|')];
        if document.has_selection() {
            marks.push((document.anchor(), '^'));
        }
        marks.sort();
        for (position, mark) in marks.into_iter().rev() {
            lines[position.line].insert(position.column, mark);
        }
        lines.join("\n")
    }

    fn check(before: &str, edit: impl Fn(&mut Document), after: &str) {
        let mut document = document(before);
        let text = document.text();
        edit(&mut document);
        assert_eq!(marked(&document), after, "from {before:?}");
        if document.text() != text {
            document.undo();
            assert_eq!(document.text(), text, "a single undo cancels the command");
        }
    }

    #[test]
    fn formats() {
        let bold = |document: &mut Document| toggle_format(document, "**");
        check("a ^word| b", bold, "a **^word|** b");
        check("a **^word|** b", bold, "a ^word| b");
        check("a ^**word**| b", bold, "a ^word| b");
        check("^check **every** thing|", bold, "**^check every thing|**");
        check("^word |b", bold, "**^word|** b");
        check("a wo|rd", bold, "a **^word|**");
        check("a |", bold, "a **|**");
        check("a **|**", bold, "a |");
        check("- ^one\n- two|", bold, "- ^**one**\n- **two**|");
        check("a **^word|**", |document| toggle_format(document, "*"), "a ***^word|***");
    }

    #[test]
    fn typing() {
        let mut checkbox = document("[]|");
        type_text(&mut checkbox, " ");
        assert_eq!(marked(&checkbox), "- [ ] |");
        checkbox.undo();
        assert_eq!(checkbox.text(), "[] ", "the first undo only cancels the replacement");
        check("a ^b| c", |document| type_text(document, "*"), "a *^b|* c");
        check("a ^b| c", |document| type_text(document, "("), "a (^b|) c");
        check("a ^b| c", |document| type_text(document, "x"), "a x| c");
        check("- a|b", insert_new_line, "- a\n- |b");
        check("- a\n- |", insert_new_line, "- a\n|");
        check("1. a|\n2. b\n3. c", insert_new_line, "1. a\n2. |\n3. b\n4. c");
        check("^some| text", insert_new_line, "\n| text");
        // There are no lists in a code block.
        check("```\n  - a|", insert_new_line, "```\n  - a\n  |");
        check("```\n- |", insert_new_line, "```\n- \n|");
        check("```\n- |a", delete_backward, "```\n-|a");
        check("```\n```\n- a|", insert_new_line, "```\n```\n- a\n- |");
    }

    #[test]
    fn backspace_at_the_start_of_an_item() {
        check("  - |a", delete_backward, "- |a");
        check("- |a", delete_backward, "|a");
        check("a👍🏽|", delete_backward, "a|");
        check("# |a", delete_backward, "#|a");
    }

    #[test]
    fn indentation_keeps_the_selection() {
        check("- a^b\n- c|d", indent_lines, "  - a^b\n  - c|d");
        check("  - a^b\n- c|d", outdent_lines, "- a^b\n- c|d");
        check("|a", indent_lines, "  |a");
    }

    #[test]
    fn paragraph_styles() {
        let set = |style| move |document: &mut Document| toggle_paragraph_style(document, style);
        check("a|b", set(ParagraphStyle::Heading(2)), "## a|b");
        check("## a|b", set(ParagraphStyle::Heading(2)), "a|b");
        check("- a|b", set(ParagraphStyle::Heading(1)), "# a|b");
        check("^a\n\nb|", set(ParagraphStyle::Numbers), "1. ^a\n\n2. b|");
        check("- [x] a|", set(ParagraphStyle::Bullets), "- a|");
        check("|", set(ParagraphStyle::Tasks), "- [ ] |");
        check("^a\nb|", insert_code_block, "```\n|a\nb\n```");
    }

    #[test]
    fn tasks() {
        check("- [ ] a|b", |document| toggle_task(document, 0), "- [x] a|b");
        check("- [x] ^a\n- [ ] b|", toggle_selected_tasks, "- [ ] ^a\n- [x] b|");
        check("plain|", toggle_selected_tasks, "plain|");
    }

    #[test]
    fn links() {
        check("see ^this| page", insert_link, "see [this](|) page");
        check("^https://a.com|", insert_link, "[|](https://a.com)");
        check("see ^this| page", |document| paste(document, "https://a.com\r\n"), "see [this](https://a.com)| page");
        check("a|", |document| paste(document, "b\r\nc\rd"), "ab\nc\nd|");
    }
}
