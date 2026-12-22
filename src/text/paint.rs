//! Drawing of a line already laid out.
use super::Theme;
use super::canvas::{Canvas, Paint, Rect};
use super::fonts::Fonts;
use super::layout::{EMOJI_ADVANCE, LineLayout, Run, RunKind};
use crate::editor::markdown::Decoration;

/// Size of the image of an emoji relative to the font size.
const EMOJI_SIDE: f32 = 1.12;

/// Selected part of a line.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LineSelection {
    pub start: usize,
    pub end: usize,
    /// The selection goes on to the next line.
    pub continues: bool,
}

/// Draws a line whose top left corner is at (`x`, `y`) on the canvas.
pub fn draw_line(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    line: &LineLayout,
    (x, y): (f32, f32),
    theme: &Theme,
    selection: Option<(LineSelection, Paint)>,
) {
    draw_code_background(canvas, line, (x, y), theme);
    if let Some((selection, paint)) = selection {
        draw_selection(canvas, line, (x, y), theme, selection, paint);
    }
    let is_background = |run: &&Run| matches!(run.kind, RunKind::Highlight | RunKind::Code);
    for run in line.runs.iter().filter(is_background) {
        let baseline = y + line.rows[run.row as usize].baseline;
        let margin = theme.font_size * 0.12;
        let rect = Rect {
            x: x + run.start_x - margin,
            y: baseline - run.font_size * 0.86,
            width: run.end_x - run.start_x + 2.0 * margin,
            height: run.font_size * 1.16,
        };
        canvas.rounded_rect(rect, theme.font_size * 0.22, run.paint);
    }
    draw_decoration(canvas, line, (x, y), theme);

    // Rows out of the picture, when only a part of a huge line is drawn.
    let picture_height = canvas.height as f32;
    let is_visible = |row: u16| {
        let row = line.rows[row as usize];
        y + row.top < picture_height + row.height && y + row.top + 2.0 * row.height > 0.0
    };
    for glyph in line.glyphs.iter().filter(|glyph| is_visible(glyph.row)) {
        let baseline = (y + line.rows[glyph.row as usize].baseline).round() as i32;
        let (bitmap, left) = fonts.bitmap(glyph.face, glyph.id, glyph.size, x + glyph.x);
        canvas.glyph(bitmap, left, baseline, glyph.paint);
    }
    for emoji in line.emojis.iter().filter(|emoji| is_visible(emoji.row)) {
        let side = (emoji.font_size * EMOJI_SIDE).round();
        let baseline = y + line.rows[emoji.row as usize].baseline;
        let left = x + emoji.x + (emoji.font_size * EMOJI_ADVANCE).round() / 2.0 - side / 2.0;
        let top = baseline + emoji.font_size * 0.17 - side;
        if let Some(image) = fonts.emoji_images.get(emoji.png, side as u32) {
            canvas.image(image, left.round() as i32, top.round() as i32, emoji.opacity);
        }
    }
    for run in line.runs.iter().filter(|run| !is_background(run)) {
        let baseline = y + line.rows[run.row as usize].baseline;
        let offset = if run.kind == RunKind::Strikethrough { -0.3 } else { 0.14 };
        let rect = Rect {
            x: x + run.start_x,
            y: baseline + run.font_size * offset,
            width: run.end_x - run.start_x,
            height: (run.font_size * 0.065).max(1.0),
        };
        canvas.rounded_rect(rect, 0.0, run.paint);
    }
}

/// Only the ends of a code block are rounded, not each of its lines.
fn draw_code_background(canvas: &mut Canvas, line: &LineLayout, (x, y): (f32, f32), theme: &Theme) {
    let Decoration::Code { first, last } = line.decoration else { return };
    let radius = theme.font_size * 0.45;
    let margin = (theme.font_size * 0.15).round();
    let top = if first { y + margin } else { y - radius * 2.0 };
    let bottom = if last { y + line.height - margin } else { y + line.height + radius * 2.0 };
    let rect = Rect { x, y: top, width: line.width, height: bottom - top };
    let paint = Paint::new(theme.ink, if theme.is_dark { 0.12 } else { 0.07 });
    canvas.rounded_rect_between(rect, radius, paint, (y, y + line.height));
}

fn draw_selection(
    canvas: &mut Canvas,
    line: &LineLayout,
    (x, y): (f32, f32),
    theme: &Theme,
    selection: LineSelection,
    paint: Paint,
) {
    let LineSelection { start, end, continues } = selection;
    for (index, row) in line.rows.iter().enumerate() {
        let (first_byte, last_byte) = line.row_bytes(index);
        let is_last_row = index + 1 == line.rows.len();
        let is_after = end < first_byte || (end == first_byte && index > 0);
        let is_before = start > last_byte || (start == last_byte && !is_last_row);
        if is_after || is_before {
            continue;
        }
        let (row_left, row_right) = line.row_edges(index);
        let left = if start <= first_byte { row_left } else { line.caret_position(start, false).0 };
        let mut right = if end >= last_byte { row_right } else { line.caret_position(end, false).0 };
        if is_last_row && continues && end >= last_byte {
            right += theme.font_size * 0.4; // shows that the line break is selected
        }
        canvas.rounded_rect(Rect { x: x + left, y: y + row.top, width: right - left, height: row.height }, 0.0, paint);
    }
}

fn draw_decoration(canvas: &mut Canvas, line: &LineLayout, (x, y): (f32, f32), theme: &Theme) {
    let em = theme.font_size;
    let row = line.rows[0];
    let ink = |light: f32, dark: f32| Paint::new(theme.ink, if theme.is_dark { dark } else { light });
    match line.decoration {
        Decoration::None | Decoration::Code { .. } => {}
        Decoration::Bullet => {
            let center = (x + row.start_x - line.indent_width * 0.5, y + row.baseline - em * 0.33);
            if line.indent_level % 2 == 1 {
                canvas.disc(center, em * 0.14, ink(0.85, 0.85));
            } else {
                canvas.ring(center, em * 0.12, em * 0.075, ink(0.85, 0.85));
            }
        }
        Decoration::Checkbox { done } => {
            let Some(checkbox) = line.checkbox else { return };
            let rect = Rect { x: x + checkbox.x, y: y + checkbox.y, ..checkbox };
            let side = rect.width;
            let radius = side * 0.3;
            if done {
                canvas.rounded_rect(rect, radius, Paint::new(theme.accent, 1.0));
                let mark = Paint::new(theme.on_accent(), 1.0);
                let point = |across: f32, down: f32| (rect.x + side * across, rect.y + side * down);
                let thickness = (side * 0.12).max(1.4);
                canvas.line(point(0.27, 0.53), point(0.43, 0.69), thickness, mark);
                canvas.line(point(0.43, 0.69), point(0.73, 0.34), thickness, mark);
            } else {
                canvas.rounded_outline(rect, radius, (em * 0.085).max(1.2), ink(0.34, 0.45));
            }
        }
        Decoration::Quote { depth } => {
            let width = (em * 0.2).round().max(2.0);
            for level in 0..depth {
                let bar = Rect { x: x + (level as f32 * 0.95 + 0.1) * em, y, width, height: line.height };
                canvas.rounded_rect(bar, width / 2.0, ink(0.18, 0.3));
            }
        }
        Decoration::Rule => {
            let height = (em * 0.07).max(1.0);
            let y = y + row.top + (row.height - height) / 2.0;
            canvas.rounded_rect(Rect { x, y, width: line.width, height }, 0.0, ink(0.15, 0.25));
        }
    }
}
