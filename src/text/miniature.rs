//! Small pictures of the notes, for the cards of the list. They are drawn like the notes themselves, with their emojis
//! and their checkboxes, which the text of Slint cannot show.
use super::{Canvas, Fonts, LineLayout, Theme, draw_line, layout_line};
use crate::editor::markdown::{self, Decoration, ParsedLine, Reveal, Span, Style};
use slint::{Rgb8Pixel, SharedPixelBuffer};

/// A width that no title reaches.
const NO_WRAPPING: f32 = 1e6;

pub type Picture = SharedPixelBuffer<Rgb8Pixel>;

fn blank(theme: &Theme, width: u32, height: u32) -> Picture {
    let mut picture = Picture::new(width.max(1), height.max(1));
    canvas_of(&mut picture).fill(theme.paper);
    picture
}

fn canvas_of(picture: &mut Picture) -> Canvas<'_> {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    Canvas { width, height, pixels: picture.make_mut_bytes() }
}

/// Draws the beginning of a text, which fades out at the bottom when it is cut there.
pub fn draw_miniature(fonts: &mut Fonts, text: &str, theme: &Theme, width: u32, height: u32) -> Picture {
    let mut picture = blank(theme, width, height);
    let mut canvas = canvas_of(&mut picture);
    let lines: Vec<&str> = text.lines().collect();
    let mut top = 0.0;
    for (index, (line, code)) in std::iter::zip(&lines, markdown::code_blocks(&lines)).enumerate() {
        if top >= height as f32 {
            break;
        }
        let mut parsed = markdown::parse_line(line, code, Reveal::default());
        if parsed.heading > 0 {
            parsed.heading = parsed.heading.max(3); // no bigger than the title of the card
        }
        let layout = layout_line(fonts, line, &parsed, theme, width as f32, index == 0);
        draw_line(fonts, &mut canvas, &layout, (0.0, top), theme, None);
        top += layout.height;
    }
    if top > height as f32 {
        canvas.fade_bottom(theme.paper, (theme.font_size * 1.6) as usize);
    }
    picture
}

/// Lays out a title on a single line, cut with "…" when it is too long.
pub fn layout_title(fonts: &mut Fonts, title: &str, theme: &Theme, width: f32) -> LineLayout {
    let mut lay_out = |title: &str| {
        let parsed = ParsedLine {
            spans: vec![Span { start: 0, end: title.len(), style: Style { bold: true, ..Style::default() } }],
            links: vec![],
            decoration: Decoration::None,
            indent_level: 0,
            heading: 0,
            hanging_indent: 0,
        };
        layout_line(fonts, title, &parsed, theme, NO_WRAPPING, true)
    };
    let layout = lay_out(title);
    if layout.row_edges(0).1 <= width {
        return layout;
    }
    let (end, _) = layout.byte_at(width - theme.font_size * 1.2, 0.0);
    lay_out(&format!("{}…", title[..end].trim_end()))
}

pub fn draw_title(fonts: &mut Fonts, title: &str, theme: &Theme, width: u32, height: u32) -> Picture {
    let mut picture = blank(theme, width, height);
    let layout = layout_title(fonts, title, theme, width as f32);
    let top = ((height as f32 - layout.height) / 2.0).round();
    draw_line(fonts, &mut canvas_of(&mut picture), &layout, (0.0, top), theme, None);
    picture
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::PALETTE;

    #[test]
    fn miniatures_never_fail() {
        let mut fonts = Fonts::load();
        let theme = Theme::on_paper(PALETTE[0], 12.0);
        let long = "word ".repeat(200) + &"x".repeat(900);
        for text in
            ["", "…", "……", "short", "👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧👨‍👩‍👧", "# T\n- [x] a\n```\ncode", "e\u{301}e\u{301}e\u{301}e\u{301}", &long]
        {
            for (width, height) in [(0, 0), (1, 1), (9, 80), (200, 20), (200, 80)] {
                let title = draw_title(&mut fonts, text, &theme, width, height);
                let miniature = draw_miniature(&mut fonts, text, &theme, width, height);
                for picture in [title, miniature] {
                    assert_eq!((picture.width(), picture.height()), (width.max(1), height.max(1)));
                }
            }
        }
    }

    #[test]
    fn long_text_fades_out() {
        let mut fonts = Fonts::load();
        let theme = Theme::on_paper(PALETTE[0], 12.0);
        let last_row_is_paper = |text: &str| {
            let picture = draw_miniature(&mut fonts, text, &theme, 100, 60);
            picture.as_slice()[59 * 100..]
                .iter()
                .all(|p| [p.r, p.g, p.b].iter().zip(PALETTE[0]).all(|(a, b)| a.abs_diff(b) < 20))
        };
        assert!([&"word\n".repeat(9), "one"].map(String::from).iter().map(String::as_str).all(last_row_is_paper));
    }
}
