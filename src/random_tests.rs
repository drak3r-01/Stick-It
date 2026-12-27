//! Tests with random texts and random actions, always the same ones: they look for the cases nobody thought of. When
//! one fails, its message contains the seed that reproduces it.
use crate::editor::formatting::{self as formatting, ParagraphStyle};
use crate::editor::markdown::{self, Reveal};
use crate::editor::{Document, EditKind, Position};
use crate::storage::NoteContent;
use crate::storage::merge::merge_notes;
use crate::text::{Canvas, Fonts, LineSelection, Paint, Theme, draw_line, draw_miniature, draw_title, layout_line};
use crate::{colors, links};

/// Pieces that mean something for the editor, and characters that are easily cut in the wrong place.
const PIECES: [&str; 62] = [
    "a",
    "word",
    "Été",
    "ß",
    "日本語",
    "한",
    "e\u{301}",
    "👍🏽",
    "👨‍👩‍👧",
    "🇫🇷",
    "❤️",
    "1️⃣",
    "\u{200D}",
    "\u{FE0F}",
    "\u{202E}",
    "\u{A0}",
    " ",
    "  ",
    "    ",
    "\t",
    "\n",
    "\n\n",
    "\n",
    "\n",
    "- ",
    "* ",
    "+ ",
    "- [ ] ",
    "- [x] ",
    "[] ",
    "1. ",
    "9. ",
    "999999999. ",
    "2) ",
    "> ",
    ">",
    "# ",
    "### ",
    "####### ",
    "```",
    "```rust",
    "---",
    "***",
    "**",
    "*",
    "_",
    "__",
    "~~",
    "==",
    "++",
    "`",
    "``",
    "\\",
    "[",
    "](",
    ")",
    "[a](b)",
    "https://a.b/(c)",
    "http://",
    "!",
    "»",
    "«",
];

pub struct Random(u64);

impl Random {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.next() % limit
    }

    fn text(&mut self, max_pieces: usize) -> String {
        (0..self.below(max_pieces + 1)).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }

    fn line(&mut self) -> String {
        self.text(14).replace('\n', "")
    }

    fn position(&mut self, document: &Document) -> Position {
        let line = self.below(document.lines().len());
        document.clamp(Position::new(line, self.below(document.line(line).len() + 1)))
    }
}

/// Runs a test with many seeds, and tells which one failed. `STICKIT_RANDOM_TESTS=100` tries 100 times more.
pub fn for_each_seed(count: u64, test: impl Fn(&mut Random) + std::panic::RefUnwindSafe) {
    let times = std::env::var("STICKIT_RANDOM_TESTS").ok().and_then(|times| times.parse().ok()).unwrap_or(1u64);
    for seed in 1..=count * times {
        let run = || test(&mut Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        if let Err(panic) = std::panic::catch_unwind(run) {
            eprintln!("seed {seed}");
            std::panic::resume_unwind(panic);
        }
    }
}

fn edit_randomly(random: &mut Random, document: &mut Document) {
    let (a, b) = (random.position(document), random.position(document));
    match random.below(3) {
        0 => document.select(a, b),
        1 => document.set_caret(a, false),
        _ => {}
    }
    let caret = document.caret();
    let last_line = document.lines().len() - 1;
    match random.below(24) {
        0..=3 => formatting::type_text(document, PIECES[random.below(PIECES.len())]),
        4 => formatting::type_text(document, ["*", "`", "(", "\"", " "][random.below(5)]),
        5 | 6 => formatting::insert_new_line(document),
        7 => formatting::delete_backward(document),
        8 => formatting::indent_lines(document),
        9 => formatting::outdent_lines(document),
        10 => formatting::toggle_format(document, ["**", "*", "==", "~~", "++", "`"][random.below(6)]),
        11 => formatting::insert_link(document),
        12 => formatting::paste(document, &random.text(9).replace('\n', "\r\n")),
        13 => {
            use ParagraphStyle::*;
            let styles = [Body, Heading(1), Heading(3), Tasks, Bullets, Numbers, Quote];
            formatting::toggle_paragraph_style(document, styles[random.below(styles.len())]);
        }
        14 => formatting::insert_code_block(document),
        15 => formatting::toggle_selected_tasks(document),
        16 => drop(document.replace(document.previous_word(caret), caret, "", EditKind::Other)),
        17 => drop(document.replace(caret, document.next_char(caret), "", EditKind::Delete)),
        18 => {
            let (first, last) = (a.line.min(b.line), a.line.max(b.line));
            document.move_lines(first, last.min(last_line), random.below(2) == 0, random.below(2) == 0);
        }
        19 => document.update_to(&random.text(20)),
        20 => document.undo(),
        21 => document.redo(),
        22 => drop(formatting::active_style(document)),
        _ => drop(document.word_at(caret)),
    }
}

fn check_positions(document: &Document) {
    for position in [document.caret(), document.anchor()] {
        assert!(document.line(position.line).is_char_boundary(position.column), "{position:?}");
    }
    assert_eq!(document.line_ids().len(), document.lines().len());
    assert!(document.lines().iter().all(|line| !line.contains(['\n', '\r'])));
}

#[test]
fn everything_can_be_undone() {
    for_each_seed(1500, |random| {
        let original = random.text(30);
        let mut document = Document::new(&original);
        for _ in 0..40 {
            edit_randomly(random, &mut document);
            check_positions(&document);
        }
        while document.can_redo() {
            document.redo();
        }
        let last = document.text();
        while document.can_undo() {
            document.undo();
            check_positions(&document);
        }
        assert_eq!(document.text(), original);
        while document.can_redo() {
            document.redo();
        }
        assert_eq!(document.text(), last);
    });
}

#[test]
fn spans_cover_every_line() {
    for_each_seed(6000, |random| {
        let lines: Vec<String> = (0..4).map(|_| random.line()).collect();
        for (line, code) in std::iter::zip(&lines, markdown::code_blocks(&lines)) {
            for (inline, prefix) in [(false, false), (true, false), (true, true)] {
                let parsed = markdown::parse_line(line, code, Reveal { inline, prefix });
                let mut end = 0;
                for span in &parsed.spans {
                    assert!(span.start == end && span.end > end && line.is_char_boundary(span.end), "{line:?}");
                    end = span.end;
                }
                assert_eq!(end, line.len(), "{line:?}");
                assert!(parsed.links.iter().all(|link| line.get(link.start..link.end).is_some()), "{line:?}");
            }
        }
        let numbers = (0..lines.len()).map(|line| markdown::is_code(&lines, line));
        assert!(numbers.eq(markdown::code_blocks(&lines).iter().map(Option::is_some)), "{lines:?}");
    });
}

#[test]
fn every_line_can_be_drawn_and_clicked() {
    for_each_seed(700, |random| {
        let mut fonts = FONTS.with(|fonts| fonts.take()).unwrap_or_else(Fonts::load);
        let theme = Theme::on_paper(colors::PALETTE[random.below(6)], 8.0 + random.below(40) as f32);
        let width = 1 + random.below(500);
        let line = random.line();
        let code = markdown::code_blocks(&["```", &line])[1].filter(|_| random.below(4) == 0);
        let reveal = Reveal { inline: random.below(2) == 0, prefix: random.below(2) == 0 };
        let parsed = markdown::parse_line(&line, code, reveal);
        let layout = layout_line(&mut fonts, &line, &parsed, &theme, width as f32, random.below(2) == 0);
        assert!(layout.height.is_finite() && layout.height > 0.0);
        // The caret can stand everywhere, and a click there brings it back to a valid place.
        for byte in (0..=line.len()).filter(|byte| line.is_char_boundary(*byte)) {
            let (x, row) = layout.caret_position(byte, random.below(2) == 0);
            assert!(x.is_finite() && row < layout.rows.len(), "{line:?}");
            let (found, _) = layout.byte_at(x, layout.rows[row].top + 1.0);
            assert!(line.is_char_boundary(found), "{line:?}");
        }
        let height = 1 + random.below(120);
        let mut pixels = vec![0; width * height * 3];
        let mut canvas = Canvas { width, height, pixels: &mut pixels };
        canvas.fill(theme.paper);
        let (start, end) = (random.below(line.len() + 1), random.below(line.len() + 1));
        let selection = LineSelection { start: start.min(end), end: start.max(end), continues: true };
        let offset = random.below(100) as f32 - 50.0;
        draw_line(
            &mut fonts,
            &mut canvas,
            &layout,
            (offset, offset),
            &theme,
            Some((selection, Paint::new([0; 3], 0.3))),
        );
        draw_title(&mut fonts, &line, &theme, width as u32, 30);
        draw_miniature(&mut fonts, &random.text(30), &theme, width as u32, height as u32);
        FONTS.with(|cache| cache.replace(Some(fonts)));
    });
}

thread_local! {
    /// Loading the fonts for each seed would take most of the time.
    static FONTS: std::cell::RefCell<Option<Fonts>> = const { std::cell::RefCell::new(None) };
}

#[test]
fn notes_survive_their_file() {
    for_each_seed(4000, |random| {
        let note = NoteContent {
            title: NoteContent::clean_title(&random.line()),
            color: [random.next() as u8, random.next() as u8, 7],
            follows_system: random.below(3) == 0,
            pinned: random.below(2) == 0,
            font_size: 10.0 + random.below(20) as f32,
            text: random.text(25),
            ..NoteContent::default()
        };
        let read = NoteContent::parse(&note.serialize()).content;
        if note.follows_system {
            assert_eq!(read, NoteContent { color: read.color, ..note });
        } else {
            assert_eq!(read, note);
        }
        // A file written by anyone.
        let file = format!("---\n{}\n---\n{}", random.text(12), random.text(12));
        let any = NoteContent::parse(&file).content;
        drop((any.display_title(), any.preview()));
        assert_eq!(NoteContent::parse(&any.serialize()).content, any, "{file:?}");
    });
}

#[test]
fn merging_never_loses_the_only_change() {
    let note = |text: &str| NoteContent { text: text.into(), ..NoteContent::default() };
    for_each_seed(3000, |random| {
        let base = random.text(25);
        let mut changed = Document::new(&base);
        (0..4).for_each(|_| edit_randomly(random, &mut changed));
        let mut other = Document::new(&base);
        (0..4).for_each(|_| edit_randomly(random, &mut other));
        let (base, changed, other) = (note(&base), note(&changed.text()), note(&other.text()));
        assert_eq!(merge_notes(&base, &changed, &base).as_ref(), Some(&changed));
        assert_eq!(merge_notes(&base, &base, &changed).as_ref(), Some(&changed));
        assert_eq!(merge_notes(&base, &changed, &changed).as_ref(), Some(&changed));
        // Both computers must come to the same result, otherwise they would correct each other forever.
        assert_eq!(merge_notes(&base, &changed, &other), merge_notes(&base, &other, &changed));
    });
}

#[test]
fn links_only_lead_to_the_web() {
    for_each_seed(4000, |random| {
        let link = random.line();
        let is_safe = |address: &str| {
            let scheme =
                ["https://", "http://", "mailto:"].iter().any(|scheme| address.to_lowercase().starts_with(scheme));
            scheme && !address.contains(|c: char| c.is_whitespace() || c.is_control() || "\"'<>|\\`^".contains(c))
        };
        assert!(links::safe_address(&link).is_none_or(|address| is_safe(&address)), "{link:?}");
    });
}
