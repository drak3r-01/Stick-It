//! Layout of a line of text: where each glyph goes, where long lines wrap, where the caret can stand.
use super::canvas::{Paint, Rect};
use super::emoji::{self, Png};
use super::{Fonts, Theme};
use crate::editor::markdown::{Decoration, ParsedLine, Style};
use unicode_segmentation::UnicodeSegmentation;

/// Height of a row relative to the font size.
pub const LINE_HEIGHT: f32 = 1.5;
const HEADING_LINE_HEIGHT: f32 = 1.3;
/// Size of headings 1 to 6 relative to the text (index 0: normal text).
const HEADING_SCALES: [f32; 7] = [1.0, 1.5, 1.3, 1.15, 1.05, 1.0, 1.0];
/// Space between letters relative to the font size: big text reads better slightly tightened.
const HEADING_TRACKING: [f32; 7] = [0.0, -0.018, -0.014, -0.01, 0.0, 0.0, 0.0];
const CODE_SCALE: f32 = 0.9;
/// Width taken by an emoji, relative to the font size.
pub const EMOJI_ADVANCE: f32 = 1.2;

/// One row of a wrapped line, relative to the top left corner of the line.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub top: f32,
    pub height: f32,
    pub baseline: f32,
    pub start_x: f32,
}

/// Place where the caret can stand.
#[derive(Clone, Copy, Debug)]
pub struct CaretStop {
    /// 32 bits keep the million stops of a huge line small.
    byte: u32,
    pub x: f32,
    row: u32,
    /// End of a wrapped row: same byte as the start of the next row, at another place on the screen.
    ends_row: bool,
}

impl CaretStop {
    fn byte(&self) -> usize {
        self.byte as usize
    }
}

#[derive(Clone, Copy)]
pub struct PlacedGlyph {
    pub x: f32,
    pub row: u32,
    pub face: u8,
    pub id: u16,
    pub size: f32,
    pub paint: Paint,
}

#[derive(Clone, Copy)]
pub struct PlacedEmoji {
    pub x: f32,
    pub row: u32,
    pub font_size: f32,
    pub png: Png,
    pub opacity: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum RunKind {
    Highlight,
    Code,
    Underline,
    Strikethrough,
    Link,
}

/// Part of a row with a background or a line.
#[derive(Clone, Copy)]
pub struct Run {
    pub kind: RunKind,
    pub row: u32,
    pub start_x: f32,
    pub end_x: f32,
    pub font_size: f32,
    pub paint: Paint,
}

pub struct LineLayout {
    /// Total height, margins included.
    pub height: f32,
    pub width: f32,
    pub rows: Vec<Row>,
    /// Sorted by byte, and by row.
    caret_stops: Vec<CaretStop>,
    /// Index of the first caret stop of each row, then the number of stops: searches stay fast in a huge line.
    row_starts: Vec<u32>,
    pub glyphs: Vec<PlacedGlyph>,
    pub emojis: Vec<PlacedEmoji>,
    pub runs: Vec<Run>,
    pub decoration: Decoration,
    pub indent_level: usize,
    /// Width of an indentation step.
    pub indent_width: f32,
    /// Clickable areas and their addresses.
    pub links: Vec<(Rect, String)>,
    pub checkbox: Option<Rect>,
}

/// One element of the line before it is cut into rows.
struct Item {
    byte: usize,
    /// First character.
    c: char,
    style: Style,
    advance: f32,
    drawing: Drawing,
}

#[derive(Clone, Copy, PartialEq)]
enum Drawing {
    Glyph {
        face: u8,
        id: u16,
        size: f32,
    },
    Emoji(Png),
    Space,
    /// Hidden marker, joiner, or continuation of an emoji: the caret cannot stand there.
    Nothing,
}

impl Item {
    fn is_space(&self) -> bool {
        self.drawing == Drawing::Space
    }
    fn is_visible(&self) -> bool {
        !matches!(self.drawing, Drawing::Nothing | Drawing::Space)
    }
}

/// Horizontal limits of the text of a line.
struct Margins {
    /// Start of the first row.
    start: f32,
    /// Start of the following rows.
    wrapped_start: f32,
    end: f32,
}

/// Lays out a parsed line in `width` pixels. The first line of a note has no space above it.
pub fn layout_line(
    fonts: &mut Fonts,
    text: &str,
    parsed: &ParsedLine,
    theme: &Theme,
    width: f32,
    is_first: bool,
) -> LineLayout {
    let em = theme.font_size;
    let heading = parsed.heading as usize;
    let size = em * HEADING_SCALES[heading];
    let is_checkbox = matches!(parsed.decoration, Decoration::Checkbox { .. });
    let indent_width = (em * if is_checkbox { 1.7 } else { 1.5 }).round();
    let small_margin = (em * 0.15).round();
    let (top_margin, bottom_margin) = match parsed.decoration {
        Decoration::Code { first, last } => {
            (if first { small_margin } else { 0.0 }, if last { small_margin } else { 0.0 })
        }
        _ if heading > 0 && !is_first => ((em * 0.45).round(), 0.0),
        _ => (0.0, 0.0),
    };
    let (start, end) = match parsed.decoration {
        Decoration::Code { .. } => (em * 0.75, width - em * 0.75),
        Decoration::Quote { depth } => (depth as f32 * em * 0.95, width),
        _ => (parsed.indent_level as f32 * indent_width, width),
    };

    let items = measure(fonts, text, parsed, size, HEADING_TRACKING[heading] * size);
    // The wrapped rows of a list item are aligned with its text.
    let hanging: f32 = items.iter().take_while(|item| item.byte < parsed.hanging_indent).map(|i| i.advance).sum();
    let hangs = parsed.hanging_indent > 0 && start + hanging < end * 0.5;
    let margins = Margins { start, wrapped_start: if hangs { start + hanging } else { start }, end };
    let row_starts = wrap(&items, &margins);

    let (ascent, descent) = fonts.ascent_descent(size);
    let is_hidden_fence = matches!(parsed.decoration, Decoration::Code { .. })
        && !parsed.spans.is_empty()
        && parsed.spans.iter().all(|span| span.style.hidden);
    let row_height = if is_hidden_fence {
        (em * 0.5).round()
    } else {
        let line_height = if heading > 0 { HEADING_LINE_HEIGHT } else { LINE_HEIGHT };
        (size * line_height).round().max((ascent + descent).ceil())
    };
    let row_at = |index: usize| {
        let top = top_margin + index as f32 * row_height;
        Row {
            top,
            height: row_height,
            baseline: (top + (row_height - ascent - descent) / 2.0 + ascent).round(),
            start_x: if index == 0 { margins.start } else { margins.wrapped_start },
        }
    };
    let rows: Vec<Row> = (0..row_starts.len()).map(row_at).collect();
    let checkbox = is_checkbox.then(|| {
        let side = (em * 1.08).round();
        let x = (margins.start - indent_width * 0.56 - side / 2.0).round();
        let y = (rows[0].baseline - ascent * 0.36 - side / 2.0).round();
        Rect { x, y, width: side, height: side }
    });
    let mut layout = LineLayout {
        height: top_margin + rows.len() as f32 * row_height + bottom_margin,
        width,
        rows,
        caret_stops: Vec::with_capacity(items.len() + row_starts.len()),
        row_starts: Vec::with_capacity(row_starts.len() + 1),
        glyphs: Vec::with_capacity(items.len()),
        emojis: vec![],
        runs: vec![],
        decoration: parsed.decoration,
        indent_level: parsed.indent_level,
        indent_width,
        links: vec![],
        checkbox,
    };
    for (row, first) in row_starts.iter().enumerate() {
        let next = row_starts.get(row + 1).copied().unwrap_or(items.len());
        let end_byte = items.get(next).map_or(text.len(), |item| item.byte);
        layout.place_row(row, &items[*first..next], end_byte, next < items.len(), theme, size, margins.end);
    }
    layout.row_starts.push(layout.caret_stops.len() as u32);
    layout.place_links(parsed);
    layout
}

// ---------- Measuring ----------

/// Characters without width or drawing: joiners, variation selectors, direction marks.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{202A}'..='\u{202E}')
}

/// Splits a text into clusters of characters displayed as one. Two ASCII characters in a row never combine, which
/// avoids most searches in the Unicode tables.
fn clusters(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = &text[at..];
        let bytes = rest.as_bytes();
        let length = match bytes.first()? {
            first if first.is_ascii() && bytes.get(1).is_none_or(u8::is_ascii) => 1,
            _ => rest.graphemes(true).next()?.len(),
        };
        at += length;
        Some((at - length, &rest[..length]))
    })
}

fn measure(fonts: &mut Fonts, text: &str, parsed: &ParsedLine, size: f32, tracking: f32) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::with_capacity(text.len());
    // Last glyph, and its item, to apply the kerning.
    let mut previous: Option<(usize, u8, u16, f32)> = None;
    for span in &parsed.spans {
        let style = span.style;
        let face = Fonts::face_for(&style);
        let size = if style.code { size * CODE_SCALE } else { size };
        for (offset, cluster) in clusters(&text[span.start..span.end]) {
            let start = span.start + offset;
            let nothing = |(i, c)| Item { byte: start + i, c, style, advance: 0.0, drawing: Drawing::Nothing };
            if style.hidden {
                items.extend(cluster.char_indices().map(nothing));
                continue;
            }
            if let Some(png) = emoji::find(cluster, |c| fonts.has_glyph(c)) {
                let advance = (size * EMOJI_ADVANCE).round();
                items.push(Item { byte: start, c: '\u{1F600}', style, advance, drawing: Drawing::Emoji(png) });
                items.extend(cluster.char_indices().skip(1).map(nothing));
                previous = None;
                continue;
            }
            for (i, c) in cluster.char_indices() {
                if is_invisible(c) {
                    items.push(nothing((i, c)));
                    continue;
                }
                let glyph = fonts.glyph(face, if c == '\t' { ' ' } else { c });
                if let Some((item, previous_face, previous_id, previous_size)) = previous
                    && previous_face == glyph.face
                    && previous_size == size
                {
                    items[item].advance += fonts.kerning(glyph.face, previous_id, glyph.id) * size + tracking;
                }
                previous = Some((items.len(), glyph.face, glyph.id, size));
                let advance = glyph.advance * size * if c == '\t' { 4.0 } else { 1.0 };
                let drawing = if c.is_whitespace() {
                    Drawing::Space
                } else {
                    Drawing::Glyph { face: glyph.face, id: glyph.id, size }
                };
                items.push(Item { byte: start + i, c, style, advance, drawing });
            }
        }
    }
    items
}

// ---------- Wrapping ----------

/// No-break spaces, used in numbers ("10 000") and in French before "!" and "?".
fn is_no_break_space(c: char) -> bool {
    matches!(c, '\u{A0}' | '\u{202F}' | '\u{2007}')
}

/// Punctuation that never starts a row, even after a space.
fn is_closing(c: char) -> bool {
    matches!(c, '!' | '?' | ':' | ';' | '»' | ')' | ']' | '}' | '…' | '%' | ',' | '.')
}

/// Punctuation that never ends a row.
fn is_opening(c: char) -> bool {
    matches!(c, '«' | '(' | '[' | '{')
}

/// Index of the first item of each row. Rows are cut after a space if possible, otherwise between two characters.
fn wrap(items: &[Item], margins: &Margins) -> Vec<usize> {
    // Nearest visible character on each side. The search is short: a line may contain 100,000 spaces.
    let next = |i: usize| items[i + 1..].iter().take(8).find(|item| item.is_visible()).map(|item| item.c);
    let previous = |i: usize| items[..i].iter().rev().take(8).find(|item| item.is_visible()).map(|item| item.c);
    let mut rows = vec![0];
    let mut x = margins.start;
    let mut possible_break = None;
    for (i, item) in items.iter().enumerate() {
        if item.is_space() && !is_no_break_space(item.c) {
            x += item.advance;
            if !next(i).is_some_and(is_closing) && !previous(i).is_some_and(is_opening) {
                possible_break = Some(i + 1);
            }
            continue;
        }
        let row_start_x = if rows.len() > 1 { margins.wrapped_start } else { margins.start };
        let overflows = x + item.advance > margins.end && x > row_start_x + 0.5;
        if item.drawing != Drawing::Nothing && overflows {
            let row_start = rows[rows.len() - 1];
            let cut = possible_break.take().filter(|cut| (row_start + 1..=i).contains(cut)).unwrap_or(i);
            rows.push(cut);
            x = margins.wrapped_start + items[cut..i].iter().map(|item| item.advance).sum::<f32>();
        }
        x += item.advance;
        let can_break_after = match item.c {
            // Hyphen between two letters, long dash, and slash of an address (but not between the two of `https://`).
            '-' | '\u{2010}' => {
                previous(i).is_some_and(char::is_alphanumeric) && next(i).is_some_and(char::is_alphabetic)
            }
            '\u{2013}' | '\u{2014}' => next(i).is_some(),
            '/' => items.get(i + 1).is_some_and(|after| after.c != '/' && !after.is_space()),
            // Chinese and Japanese are written without spaces.
            '\u{2E80}'..='\u{9FFF}' => next(i).is_some_and(|c| !is_closing(c) && !matches!(c, '、' | '。' | '」')),
            _ => false,
        };
        if can_break_after && item.is_visible() {
            possible_break = Some(i + 1);
        }
    }
    rows
}

// ---------- Placing ----------

impl LineLayout {
    #[allow(clippy::too_many_arguments)]
    fn place_row(
        &mut self,
        row_index: usize,
        items: &[Item],
        end_byte: usize,
        is_wrapped: bool,
        theme: &Theme,
        size: f32,
        max_x: f32,
    ) {
        self.row_starts.push(self.caret_stops.len() as u32);
        let row = row_index as u32;
        let mut x = self.rows[row_index].start_x;
        for item in items {
            // Spaces at the end of a row do not go beyond the edge.
            self.caret_stops.push(CaretStop { byte: item.byte as u32, x: x.min(max_x), row, ends_row: false });
            let style = item.style;
            match item.drawing {
                Drawing::Glyph { face, id, size } => {
                    let paint = theme.text_paint(&style);
                    self.glyphs.push(PlacedGlyph { x, row, face, id, size, paint });
                }
                Drawing::Emoji(png) => {
                    let opacity = if style.dim { theme.dim_opacity() } else { 1.0 };
                    self.emojis.push(PlacedEmoji { x, row, font_size: size, png, opacity });
                }
                Drawing::Space | Drawing::Nothing => {}
            }
            if item.advance > 0.0 {
                let font_size = if style.code { size * CODE_SCALE } else { size };
                let line_opacity = if style.dim { theme.dim_opacity() } else { 1.0 };
                let code_opacity = if theme.is_dark { 0.14 } else { 0.08 };
                let kinds = [
                    (style.highlight, RunKind::Highlight, Paint::new(theme.highlight, 1.0)),
                    (style.code && !style.code_block, RunKind::Code, Paint::new(theme.ink, code_opacity)),
                    (style.underline, RunKind::Underline, Paint::new(theme.ink, line_opacity)),
                    (style.strikethrough, RunKind::Strikethrough, Paint::new(theme.ink, line_opacity)),
                    (style.link, RunKind::Link, Paint::new(theme.link, 0.4)),
                ];
                let end_x = (x + item.advance).min(max_x + 1.0);
                for (_, kind, paint) in kinds.into_iter().filter(|(applies, ..)| *applies) {
                    let continues = |run: &&mut Run| run.kind == kind && run.row == row && (run.end_x - x).abs() < 0.5;
                    match self.runs.iter_mut().rev().take(4).find(continues) {
                        Some(run) => run.end_x = end_x,
                        None => self.runs.push(Run { kind, row, start_x: x, end_x, font_size, paint }),
                    }
                }
            }
            x += item.advance;
        }
        self.caret_stops.push(CaretStop { byte: end_byte as u32, x: x.min(max_x), row, ends_row: is_wrapped });
    }

    fn place_links(&mut self, parsed: &ParsedLine) {
        for link in &parsed.links {
            for (index, row) in self.rows.iter().enumerate() {
                let inside = |stop: &&CaretStop| (link.start..=link.end).contains(&stop.byte());
                let mut stops = self.stops_of_row(index).iter().filter(inside).map(|stop| stop.x);
                let Some(start) = stops.next() else { continue };
                let width = stops.next_back().unwrap_or(start) - start;
                if width > 1.0 {
                    self.links.push((Rect { x: start, y: row.top, width, height: row.height }, link.url.clone()));
                }
            }
        }
    }

    // ---------- Caret ----------

    fn stops_of_row(&self, row: usize) -> &[CaretStop] {
        let row = row.min(self.rows.len() - 1);
        &self.caret_stops[self.row_starts[row] as usize..self.row_starts[row + 1] as usize]
    }

    /// Horizontal position and row of the caret at `byte`. Where the line wraps, the same byte is at the end of a row
    /// (`at_row_end`) and at the start of the next one.
    pub fn caret_position(&self, byte: usize, at_row_end: bool) -> (f32, usize) {
        let first = self.caret_stops.partition_point(|stop| stop.byte() < byte);
        let here = || self.caret_stops[first..].iter().take_while(|stop| stop.byte() == byte);
        let stop = here().find(|stop| stop.ends_row == at_row_end).or_else(|| here().next());
        // Never happens for a valid byte: the nearest stop before it.
        let stop = stop.unwrap_or(&self.caret_stops[first.saturating_sub(1)]);
        (stop.x, stop.row as usize)
    }

    /// Byte nearest to a point, and whether it is the end of a wrapped row.
    pub fn byte_at(&self, x: f32, y: f32) -> (usize, bool) {
        let row = self.rows.partition_point(|row| row.top <= y).saturating_sub(1);
        let stops = self.stops_of_row(row);
        let mut nearest = &stops[0];
        for stop in stops {
            // When a hidden marker makes several stops share a place, prefer the last one.
            if (stop.x - x).abs() <= (nearest.x - x).abs() + 0.01 {
                nearest = stop;
            }
        }
        (nearest.byte(), nearest.ends_row)
    }

    /// First and last bytes of a row.
    pub fn row_bytes(&self, row: usize) -> (usize, usize) {
        let stops = self.stops_of_row(row);
        (stops[0].byte(), stops[stops.len() - 1].byte())
    }

    /// Left and right ends of the text of a row.
    pub fn row_edges(&self, row: usize) -> (f32, f32) {
        let stops = self.stops_of_row(row);
        (stops[0].x, stops[stops.len() - 1].x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::markdown::{Reveal, parse_line};
    use crate::text::tests::theme;

    fn layout(fonts: &mut Fonts, text: &str, width: f32) -> LineLayout {
        layout_line(fonts, text, &parse_line(text, None, Reveal::default()), &theme(16.0), width, false)
    }

    /// Text of each row once laid out in `width` pixels.
    fn rows(text: &str, width: f32) -> Vec<String> {
        let layout = layout(&mut Fonts::load(), text, width);
        let bytes = (0..layout.rows.len()).map(|row| layout.row_bytes(row));
        bytes.map(|(start, end)| text[start..end].to_string()).collect()
    }

    #[test]
    fn caret_goes_around_an_emoji() {
        let layout = layout(&mut Fonts::load(), "a👍🏽b", 300.0);
        let (before, _) = layout.caret_position(1, false);
        let (after, _) = layout.caret_position(9, false);
        assert!(after - before > 10.0);
        assert_eq!(layout.byte_at(before + 2.0, 5.0).0, 1);
        assert_eq!(layout.byte_at(after - 2.0, 5.0).0, 9);
    }

    #[test]
    fn kerning_is_applied() {
        let width = |fonts: &mut Fonts| layout(fonts, "AVAV", 1000.0).row_edges(0).1;
        assert!(width(&mut Fonts::load()) < width(&mut Fonts::without_kerning()) - 1.0);
    }

    #[test]
    fn clusters_match_unicode_segmentation() {
        for text in ["", "plain", "e\u{301}a", "aé👍🏽b", "1\u{FE0F}\u{20E3}2", "x\u{200D}y", "日本 語"] {
            assert_eq!(clusters(text).collect::<Vec<_>>(), text.grapheme_indices(true).collect::<Vec<_>>());
        }
    }

    #[test]
    fn punctuation_stays_with_its_word() {
        // French writes a space before "!" and "?".
        for text in ["Bonjour tout le monde\u{A0}!", "Bonjour tout le monde ?"] {
            for width in [90.0, 110.0, 130.0, 150.0, 170.0, 190.0] {
                for row in rows(text, width) {
                    assert!(!row.starts_with(['!', '?', '\u{A0}']), "{text:?} in {width}: {row:?}");
                }
            }
        }
    }

    #[test]
    fn long_words_and_addresses_are_cut_at_good_places() {
        assert!(rows("a well-known thing", 72.0).iter().any(|row| row.ends_with("well-")));
        let address = rows("https://example.com/path/to/a/page", 120.0);
        assert!(address.len() > 1 && address[0].ends_with('/'), "{address:?}");
        assert!(address.iter().all(|row| !row.ends_with("https:/")), "{address:?}");
        let word = rows(&"x".repeat(200), 100.0);
        assert!(word.len() > 5 && word.concat().len() == 200);
    }

    #[test]
    fn searches_in_a_huge_line_match_a_simple_scan() {
        let text = "abc**bold** déf 😀 ".repeat(150) + &"x".repeat(3000);
        let layout = layout(&mut Fonts::load(), &text, 300.0);
        let stops = &layout.caret_stops;
        assert!(layout.rows.len() > 40);
        for byte in (0..text.len()).filter(|byte| text.is_char_boundary(*byte)).step_by(7) {
            for at_row_end in [false, true] {
                let exact = stops.iter().find(|stop| stop.byte() == byte && stop.ends_row == at_row_end);
                let expected = exact.or_else(|| stops.iter().find(|stop| stop.byte() == byte)).unwrap();
                assert_eq!(layout.caret_position(byte, at_row_end), (expected.x, expected.row as usize), "{byte}");
            }
        }
        for row in 0..layout.rows.len() {
            let mut in_row = stops.iter().filter(|stop| stop.row as usize == row);
            let first = in_row.next().unwrap();
            assert_eq!(layout.row_bytes(row), (first.byte(), in_row.next_back().unwrap_or(first).byte()));
            assert_eq!(layout.byte_at(-5.0, layout.rows[row].top + 2.0).0, first.byte());
        }
    }
}
