//! Text engine: layout and drawing of the lines of a note, on the processor.
//!
//! - `fonts`: glyphs, widths, kerning and bitmaps.
//! - `emoji`: color emojis.
//! - `layout`: positions of the glyphs of a line, wrapping, caret.
//! - `canvas`: drawing of shapes and glyphs on a picture.
//! - `paint`: drawing of a line already laid out.
//! - `miniature`: pictures of the notes in the list.
//!
//! Each line is laid out once, then drawn into its own picture: the note view keeps both until the line changes.
mod canvas;
mod emoji;
mod fonts;
mod layout;
mod miniature;
mod paint;

pub use canvas::{Canvas, Paint, Rect, coverage_at, rounded_rect_distance};
pub use fonts::{Fonts, register_interface_fonts};
pub use layout::{LINE_HEIGHT, LineLayout, layout_line};
pub use miniature::{draw_miniature, draw_title, layout_title};
pub use paint::{LineSelection, draw_line};

use crate::colors::{self, Rgb};
use crate::editor::markdown::Style;

/// Size and colors of the text of a note.
#[derive(Clone, PartialEq)]
pub struct Theme {
    /// In physical pixels.
    pub font_size: f32,
    pub paper: Rgb,
    pub ink: Rgb,
    pub accent: Rgb,
    pub link: Rgb,
    pub highlight: Rgb,
    pub is_dark: bool,
}

impl Theme {
    pub fn on_paper(paper: Rgb, font_size: f32) -> Self {
        let is_dark = colors::is_dark(paper);
        let is_yellow = !is_dark && paper[0] > 200 && paper[1] > 190 && paper[2] < 200;
        Theme {
            font_size,
            paper,
            ink: colors::ink_on(paper),
            accent: colors::accent_on(paper),
            link: if is_dark { [0x64, 0xb5, 0xff] } else { [0x0a, 0x5c, 0xd0] },
            // A yellow highlight would not show on yellow paper.
            highlight: match (is_dark, is_yellow) {
                (true, _) => [0xff, 0xd6, 0x0a],
                (false, true) => [0xff, 0xb3, 0x40],
                (false, false) => [0xff, 0xe0, 0x5c],
            },
            is_dark,
        }
    }

    fn dim_opacity(&self) -> f32 {
        if self.is_dark { 0.55 } else { 0.5 }
    }

    pub fn on_accent(&self) -> Rgb {
        if self.is_dark { colors::DARK_INK } else { [255; 3] }
    }

    fn text_paint(&self, style: &Style) -> Paint {
        if style.highlight {
            Paint::new(colors::DARK_INK, 1.0) // the highlight is light on any paper
        } else if style.link {
            Paint::new(self.link, 1.0)
        } else {
            Paint::new(self.ink, if style.dim { self.dim_opacity() } else { 1.0 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::markdown::{Reveal, code_blocks, parse_line};
    use std::time::Instant;

    pub fn theme(font_size: f32) -> Theme {
        Theme::on_paper(colors::PALETTE[0], font_size)
    }

    fn draw(fonts: &mut Fonts, lines: &[LineLayout], theme: &Theme, width: usize, height: usize, pixels: &mut [u8]) {
        let mut canvas = Canvas { width, height, pixels };
        canvas.fill(theme.paper);
        let mut y = 8.0;
        for line in lines {
            draw_line(fonts, &mut canvas, line, (16.0, y), theme, None);
            y += line.height;
        }
    }

    /// Measures: `STICKIT_BENCH=1 cargo test --release measure_speed -- --nocapture`.
    #[test]
    fn measure_speed() {
        if std::env::var_os("STICKIT_BENCH").is_none() {
            return;
        }
        let line = "A **bold** sticky note with ==highlights== and a [link](https://example.com), and enough words, \
                    déjà vu, to make a rather long line 😀 end.";
        let theme = theme(24.0);
        let mut fonts = Fonts::load();
        let start = Instant::now();
        let mut lay_out =
            || layout_line(&mut fonts, line, &parse_line(line, None, Reveal::default()), &theme, 600.0, false);
        let lines: Vec<LineLayout> = (0..1000).map(|_| lay_out()).collect();
        println!("layout of 1000 lines: {:?}", start.elapsed());
        let (width, height) = (640, 720);
        let mut pixels = vec![0u8; width * height * 3];
        for round in 0..3 {
            let start = Instant::now();
            draw(&mut fonts, &lines[..12], &theme, width, height, &mut pixels);
            println!("drawing of a page, round {round}: {:?}", start.elapsed());
        }
    }

    /// Picture to check by eye: `STICKIT_PREVIEW=preview.ppm cargo test draw_preview`.
    #[test]
    fn draw_preview() {
        let Some(output) = std::env::var_os("STICKIT_PREVIEW") else { return };
        let text = "# Title 😀 with an emoji\n\nHello 👋 world 🌍 — how are you? 👍🏽 🇫🇷 ❤️ ✔️ 1️⃣\n\
                    Family 👨‍👩‍👧 and **bold 🔥** and ==highlighted 🎉==, `inline code`, [link](https://a.com)\n\
                    - [ ] Task 📌 to do\n- [x] Done ✅\n- Bullet\n  - Nested\n1. First\n> Quote\n---\n\
                    Symbols: → ← ↑ © ™ ½ ≠ ★ ☀ ♥ 日本語 한국어\n```\nlet code = \"block\";\n```\n## AVATAR Te. y,\n\
                    A very long text with emojis 😀😃😄😁😆😅🤣😂🙂🙃 that wraps, to check what happens there";
        let lines: Vec<&str> = text.lines().collect();
        let theme = theme(22.0);
        let mut fonts = Fonts::load();
        let width = 640;
        let blocks = code_blocks(&lines);
        let layouts: Vec<LineLayout> = std::iter::zip(&lines, blocks)
            .map(|(line, code)| {
                let parsed = parse_line(line, code, Reveal::default());
                layout_line(&mut fonts, line, &parsed, &theme, width as f32 - 32.0, false)
            })
            .collect();
        let height = layouts.iter().map(|line| line.height).sum::<f32>() as usize + 24;
        let mut pixels = vec![0u8; width * height * 3];
        draw(&mut fonts, &layouts, &theme, width, height, &mut pixels);
        let mut picture = format!("P6\n{width} {height}\n255\n").into_bytes();
        picture.extend(pixels);
        std::fs::write(output, picture).unwrap();
    }
}
