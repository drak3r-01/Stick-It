//! Printing: the note as a PDF file that looks like the note on the screen, in its real size, on A4 pages. It is drawn
//! by the text engine, like the note itself: same lines, same emojis, same colors. A long note takes several pages.
use super::NoteView;
use super::display::{HEADER_HEIGHT, MARGIN_BOTTOM, MARGIN_TOP, MARGIN_X, note_theme};
use crate::colors::{self, Rgb, blend};
use crate::editor::markdown::{self, Reveal};
use crate::storage::local_state;
use crate::text::{
    Canvas, Fonts, LineLayout, Paint, Rect, Theme, coverage_at, draw_line, layout_line, layout_title,
    rounded_rect_distance,
};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

/// A4, in points (1/72 inch).
const PAGE: [f32; 2] = [595.28, 841.89];
const PAGE_MARGIN: f32 = 36.0;
/// A logical pixel is 1/96 inch.
const POINTS_PER_PIXEL: f32 = 0.75;
/// Printed pixels per logical pixel, at least: 384 dots per inch.
const MIN_SCALE: f32 = 4.0;
/// Looks of the window, in logical pixels: the corners and the shadow are the ones of Windows 11.
const CORNER_RADIUS: f32 = 8.0;
const SHADOW: f32 = 16.0;
const FOLD: f32 = 17.0;
const WHITE: Rgb = [255; 3];

/// Everything needed to print a note, on another thread.
pub struct Printout {
    /// Name of the file.
    name: String,
    title: String,
    text: String,
    /// At the size of the print.
    theme: Theme,
    /// Printed pixels per pixel of the screen. A whole number: the lines wrap at the same places.
    zoom: f32,
    /// Size of the window, in pixels of the screen, and how many of them make a logical pixel.
    size: [f32; 2],
    scale: f32,
}

impl NoteView {
    pub fn printout(&self) -> Printout {
        let content = self.content();
        let scale = self.display.scale;
        let zoom = (MIN_SCALE / scale).ceil();
        let mut theme = note_theme(self.paper(), content.font_size, scale);
        theme.font_size *= zoom;
        Printout {
            name: content.display_title(),
            title: content.title,
            text: content.text,
            theme,
            zoom,
            size: self.layout.size.map(|v| (v * scale).round()),
            scale,
        }
    }
}

/// Part of the text printed on a page, in printed pixels from the top of the text.
type Slice = (f32, f32);

impl Printout {
    /// Writes the PDF in the local data of the application, and returns its path.
    pub fn save(&self) -> io::Result<PathBuf> {
        let folder = local_state::prepare_print_folder()?;
        let name: String =
            self.name.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c)).take(50).collect();
        // A PDF reader may still have the previous print of this note open.
        let create = |number: u32| {
            let suffix = if number == 1 { String::new() } else { format!(" ({number})") };
            let path = folder.join(format!("Stick-It - {}{suffix}.pdf", name.trim()));
            File::create(&path).map(|file| (file, path))
        };
        let (file, path) = (1..10).map(create).find(Result::is_ok).unwrap_or_else(|| create(10))?;
        self.write_pdf(BufWriter::new(file))?;
        Ok(path)
    }

    /// `v` logical pixels, in printed pixels.
    fn px(&self, v: f32) -> f32 {
        (v * self.scale).round() * self.zoom
    }

    fn write_pdf(&self, out: impl Write) -> io::Result<()> {
        let mut fonts = Fonts::load();
        let lines = self.lay_out(&mut fonts);
        let width = self.size[0] * self.zoom;
        // Real size, unless the note is wider than the page.
        let real_size = POINTS_PER_PIXEL / (self.scale * self.zoom);
        let points = real_size.min((PAGE[0] - 2.0 * PAGE_MARGIN) / width);
        let max_height = (PAGE[1] - 2.0 * PAGE_MARGIN) / points;
        let margins = self.px(HEADER_HEIGHT) + self.px(MARGIN_TOP) + self.px(MARGIN_BOTTOM);
        let slices = cut(&lines, max_height - margins);

        let mut pdf = Pdf { out, written: 0, objects: vec![] };
        pdf.begin(slices.len(), &self.name)?;
        for (index, slice) in slices.iter().enumerate() {
            let is_last = index + 1 == slices.len();
            let needed = (slice.1 - slice.0 + margins).max(self.size[1] * self.zoom);
            let height = if is_last { needed.min(max_height) } else { max_height };
            let picture = self.draw_sheet(&mut fonts, &lines, *slice, width as usize, height as usize);
            pdf.page(&picture, points)?;
        }
        pdf.end()
    }

    fn lay_out(&self, fonts: &mut Fonts) -> Vec<LineLayout> {
        let width = (self.size[0] * self.zoom - 2.0 * self.px(MARGIN_X)).max(20.0);
        // Like in a note, a text that ends with a line break has an empty line after it.
        let lines: Vec<&str> = self.text.split('\n').collect();
        std::iter::zip(&lines, markdown::code_blocks(&lines))
            .enumerate()
            .map(|(index, (line, code))| {
                let parsed = markdown::parse_line(line, code, Reveal::default());
                layout_line(fonts, line, &parsed, &self.theme, width, index == 0)
            })
            .collect()
    }

    /// Draws a sheet with its shadow, on white.
    fn draw_sheet(
        &self,
        fonts: &mut Fonts,
        lines: &[LineLayout],
        slice: Slice,
        width: usize,
        height: usize,
    ) -> Picture {
        let shadow = self.px(SHADOW) as usize;
        let mut picture = Picture::new(width + 2 * shadow, height + 2 * shadow);
        let mut canvas = picture.canvas();
        canvas.fill(WHITE);
        let sheet = Rect { x: shadow as f32, y: shadow as f32, width: width as f32, height: height as f32 };
        self.draw_paper(&mut canvas, sheet);
        self.draw_header(fonts, &mut canvas, sheet);

        // On a picture of its own: the lines are cut at its edges.
        let border = self.zoom as usize;
        let mut text = Picture::new(width - 2 * border, (slice.1 - slice.0) as usize);
        let mut text_canvas = text.canvas();
        text_canvas.fill(self.theme.paper);
        let mut top = -slice.0;
        for line in lines {
            if top < slice.1 - slice.0 && top + line.height > 0.0 {
                let position = (self.px(MARGIN_X) - border as f32, top);
                draw_line(fonts, &mut text_canvas, line, position, &self.theme, None);
            }
            top += line.height;
        }
        let text_top = sheet.y + self.px(HEADER_HEIGHT) + self.px(MARGIN_TOP);
        picture.paste(&text, shadow + border, text_top as usize);
        // Over the text, like on the screen.
        self.draw_fold(&mut picture.canvas(), sheet);
        picture
    }

    fn draw_paper(&self, canvas: &mut Canvas, sheet: Rect) {
        let radius = self.px(CORNER_RADIUS);
        let (blur, offset) = (self.px(SHADOW) * 0.8, self.px(SHADOW) * 0.2);
        let shadow = Rect { y: sheet.y + offset, ..sheet };
        let everywhere = Rect { x: 0.0, y: 0.0, width: canvas.width as f32, height: canvas.height as f32 };
        canvas.shade_rect(everywhere, |x, y| {
            let distance = rounded_rect_distance(shadow, radius, x, y);
            Paint::new([0; 3], 0.16 * (1.0 - distance.max(0.0) / blur).max(0.0).powi(2))
        });
        canvas.rounded_rect(sheet, radius, Paint::new(colors::border_of(self.theme.paper), 1.0));
        let inside = inset(sheet, self.zoom);
        canvas.rounded_rect(inside, radius - self.zoom, Paint::new(self.theme.paper, 1.0));
        // The strip of glue behind the sheet makes it slightly darker.
        let header = self.px(HEADER_HEIGHT);
        let paper = self.theme.paper;
        let glue = if self.theme.is_dark { brighter(paper, 0.28) } else { darker(paper, 0.055) };
        canvas.shade_rect(Rect { height: header - self.zoom, ..inside }, |x, y| {
            let color = blend(glue, paper, ((y - sheet.y) / header).clamp(0.0, 1.0));
            Paint::new(color, coverage_at(rounded_rect_distance(inside, radius - self.zoom, x, y)))
        });
    }

    /// Name of the note, and how many tasks are done.
    fn draw_header(&self, fonts: &mut Fonts, canvas: &mut Canvas, sheet: Rect) {
        let Theme { paper, ink, accent, .. } = self.theme;
        let (left, mut right) = (sheet.x + self.px(14.0), sheet.x + sheet.width - self.px(14.0));
        let middle = sheet.y + self.px(HEADER_HEIGHT) / 2.0;
        let mut draw = |canvas: &mut Canvas, text: &str, size: f32, opacity: f32, width: f32, from_right: bool| {
            let faded = Theme { font_size: size, ink: blend(paper, ink, opacity), ..self.theme.clone() };
            let layout = layout_title(fonts, text, &faded, width);
            let text_width = layout.row_edges(0).1;
            let x = if from_right { left + width - text_width } else { left };
            draw_line(fonts, canvas, &layout, (x, (middle - layout.height / 2.0).round()), &faded, None);
            text_width
        };
        let unit = self.scale * self.zoom;
        let (done, count) = markdown::count_tasks(self.text.lines());
        if count > 0 {
            right -= draw(canvas, &format!("{done}/{count}"), 11.5 * unit, 0.6, right - left, true) + 5.0 * unit;
            let center = (right - 7.0 * unit, middle);
            if done < count {
                canvas.ring(center, 6.0 * unit, 2.0 * unit, Paint::new(ink, 0.18));
                if done > 0 {
                    let fraction = done as f32 / count as f32;
                    canvas.arc(center, 6.0 * unit, 2.0 * unit, fraction, Paint::new(accent, 1.0));
                }
            } else {
                canvas.disc(center, 7.0 * unit, Paint::new(accent, 1.0));
                let point = |x: f32, y: f32| (center.0 + x * unit, center.1 + y * unit);
                let mark = Paint::new(self.theme.on_accent(), 1.0);
                canvas.line(point(-2.9, 0.25), point(-0.9, 2.1), 1.7 * unit, mark);
                canvas.line(point(-0.9, 2.1), point(2.9, -2.1), 1.7 * unit, mark);
            }
            right -= 20.0 * unit;
        }
        if !self.title.is_empty() {
            draw(canvas, &self.title, 12.5 * unit, 0.66, (right - left).max(0.0), false);
        }
    }

    /// The folded corner (`Fold` in `controls.slint`).
    fn draw_fold(&self, canvas: &mut Canvas, sheet: Rect) {
        let (paper, is_dark) = (self.theme.paper, self.theme.is_dark);
        let side = self.px(FOLD);
        let corner =
            Rect { x: sheet.x + sheet.width - side, y: sheet.y + sheet.height - side, width: side, height: side };
        let radius = self.px(CORNER_RADIUS);
        let inside = inset(sheet, self.zoom);
        let next_sheet = if is_dark { [0.7, 0.35] } else { [0.34, 0.1] }.map(|amount| darker(paper, amount));
        let back = if is_dark {
            [blend(paper, WHITE, 0.14), blend(paper, WHITE, 0.28)]
        } else {
            [blend(paper, [0; 3], 0.07), blend(paper, WHITE, 0.6)]
        };
        // Goes on beyond the corner: only its top left end is round.
        let back_of_sheet = Rect { width: 2.0 * side, height: 2.0 * side, ..corner };
        let line = self.px(1.0);
        canvas.shade_rect(inset(corner, -line), |x, y| {
            let visible = coverage_at(rounded_rect_distance(inside, radius - self.zoom, x, y));
            // From 0 at the top left of the corner to 1 at its bottom right; the fold is at the middle.
            let along = ((x - corner.x) + (y - corner.y)) / (2.0 * side);
            if along > 0.5 {
                return Paint::new(blend(next_sheet[0], next_sheet[1], 2.0 * along - 1.0), visible);
            }
            let distance = rounded_rect_distance(back_of_sheet, side * 0.32, x, y);
            if distance < 0.0 {
                Paint::new(blend(back[0], back[1], (2.0 * along).max(0.0)), visible)
            } else {
                Paint::new([0; 3], if is_dark { 0.4 } else { 0.13 } * coverage_at(distance - line) * visible)
            }
        });
    }
}

fn inset(rect: Rect, by: f32) -> Rect {
    Rect { x: rect.x + by, y: rect.y + by, width: rect.width - 2.0 * by, height: rect.height - 2.0 * by }
}

/// The functions of Slint used in `ui`.
fn darker(color: Rgb, amount: f32) -> Rgb {
    colors::from_slint(colors::to_slint(color).darker(amount))
}

fn brighter(color: Rgb, amount: f32) -> Rgb {
    colors::from_slint(colors::to_slint(color).brighter(amount))
}

/// Cuts the text between two rows, each time it is taller than `max_height`.
fn cut(lines: &[LineLayout], max_height: f32) -> Vec<Slice> {
    let mut slices = vec![];
    let (mut start, mut line_top, mut previous_end) = (0.0, 0.0, 0.0);
    for line in lines {
        for (index, row) in line.rows.iter().enumerate() {
            let is_last = index + 1 == line.rows.len();
            let end = line_top + if is_last { line.height } else { row.top + row.height };
            if end - start > max_height && previous_end > start {
                slices.push((start, previous_end));
                start = previous_end;
            }
            previous_end = end;
        }
        line_top += line.height;
    }
    slices.push((start, previous_end));
    slices
}

struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn new(width: usize, height: usize) -> Self {
        Picture { width, height, pixels: vec![0; width * height * 3] }
    }

    fn canvas(&mut self) -> Canvas<'_> {
        Canvas { width: self.width, height: self.height, pixels: &mut self.pixels }
    }

    /// Copies a smaller picture at (`left`, `top`).
    fn paste(&mut self, other: &Picture, left: usize, top: usize) {
        for (row, source) in other.pixels.chunks_exact(other.width * 3).enumerate() {
            let at = ((top + row) * self.width + left) * 3;
            self.pixels[at..at + source.len()].copy_from_slice(source);
        }
    }

    /// Compressed rows. PDF and PNG share the same compression: these are the `IDAT` chunks of a PNG.
    fn compress(&self) -> io::Result<Vec<u8>> {
        let mut png = vec![];
        let mut encoder = png::Encoder::new(&mut png, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        let mut compressed = vec![];
        let mut rest = &png[8..]; // after the signature
        while let Some((length, after)) = rest.split_first_chunk::<4>() {
            let length = u32::from_be_bytes(*length) as usize;
            if after.starts_with(b"IDAT") {
                compressed.extend_from_slice(&after[4..4 + length]);
            }
            rest = &after[4 + length + 4..]; // after the checksum
        }
        Ok(compressed)
    }
}

/// Writes a PDF file where each page is a picture.
struct Pdf<W> {
    out: W,
    written: usize,
    /// Place of each object in the file; they are numbered from 1.
    objects: Vec<usize>,
}

impl<W: Write> Pdf<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.written += bytes.len();
        self.out.write_all(bytes)
    }

    fn object(&mut self, content: &str, stream: Option<&[u8]>) -> io::Result<()> {
        self.objects.push(self.written);
        self.write(format!("{} 0 obj\n{content}\n", self.objects.len()).as_bytes())?;
        if let Some(stream) = stream {
            self.write(b"stream\n")?;
            self.write(stream)?;
            self.write(b"\nendstream\n")?;
        }
        self.write(b"endobj\n")
    }

    fn begin(&mut self, page_count: usize, title: &str) -> io::Result<()> {
        // The second line tells that the file is not text.
        self.write(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        self.object("<< /Type /Catalog /Pages 2 0 R /ViewerPreferences << /PrintScaling /None >> >>", None)?;
        // Each page is made of three objects, after the first three.
        let pages: String = (0..page_count).map(|page| format!("{} 0 R ", 4 + 3 * page)).collect();
        self.object(&format!("<< /Type /Pages /Count {page_count} /Kids [ {pages}] >>"), None)?;
        let title: String = title.encode_utf16().map(|unit| format!("{unit:04X}")).collect();
        self.object(&format!("<< /Title <FEFF{title}> /Creator (Stick-It) >>"), None)
    }

    /// Adds a page with a picture at its center; its pixels measure `points`.
    fn page(&mut self, picture: &Picture, points: f32) -> io::Result<()> {
        let (width, height) = (picture.width as f32 * points, picture.height as f32 * points);
        let (x, y) = ((PAGE[0] - width) / 2.0, (PAGE[1] - height) / 2.0);
        let number = self.objects.len() + 1;
        self.object(
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R \
                 /Resources << /XObject << /Note {} 0 R >> >> >>",
                PAGE[0],
                PAGE[1],
                number + 1,
                number + 2
            ),
            None,
        )?;
        let drawing = format!("q {width:.3} 0 0 {height:.3} {x:.3} {y:.3} cm /Note Do Q");
        self.object(&format!("<< /Length {} >>", drawing.len()), Some(drawing.as_bytes()))?;
        let pixels = picture.compress()?;
        let description = format!(
            "<< /Type /XObject /Subtype /Image /Width {0} /Height {1} /ColorSpace /DeviceRGB /BitsPerComponent 8 \
             /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {0} >> \
             /Length {2} >>",
            picture.width,
            picture.height,
            pixels.len()
        );
        self.object(&description, Some(&pixels))
    }

    fn end(mut self) -> io::Result<()> {
        let (table, count) = (self.written, self.objects.len() + 1);
        let places: String = self.objects.iter().map(|place| format!("{place:010} 00000 n \n")).collect();
        self.write(format!("xref\n0 {count}\n0000000000 65535 f \n{places}").as_bytes())?;
        let trailer = format!("trailer\n<< /Size {count} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{table}\n%%EOF\n");
        self.write(trailer.as_bytes())?;
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{NoteContent, WindowLayout};

    fn printout(text: &str, size: [f32; 2]) -> Printout {
        let content = NoteContent { text: text.into(), title: "Ça (été) 😀".into(), ..NoteContent::default() };
        let layout = WindowLayout { size, ..WindowLayout::default() };
        let note = NoteView::new("a".into(), content, layout, 0);
        let note = note.borrow();
        note.printout()
    }

    fn pdf(printout: &Printout) -> Vec<u8> {
        let mut file = vec![];
        printout.write_pdf(&mut file).unwrap();
        file
    }

    fn count(file: &[u8], word: &str) -> usize {
        file.windows(word.len()).filter(|window| *window == word.as_bytes()).count()
    }

    #[test]
    fn the_table_of_a_pdf_leads_to_its_objects() {
        let file = pdf(&printout("# Hello\n- [x] done\n- [ ] not done", [300.0, 320.0]));
        let text = String::from_utf8_lossy(&file[file.len() - 1000..]).into_owned();
        let table: usize = text.lines().rev().nth(1).unwrap().parse().unwrap();
        assert!(file[table..].starts_with(b"xref\n0 7\n"));
        let places = std::str::from_utf8(&file[table..]).unwrap().lines().skip(3).take(6);
        for (index, place) in places.enumerate() {
            let place: usize = place[..10].parse().unwrap();
            assert!(file[place..].starts_with(format!("{} 0 obj\n", index + 1).as_bytes()));
        }
        assert_eq!(count(&file, "/Type /Page "), 1);
    }

    #[test]
    fn a_long_note_is_cut_between_its_rows() {
        let text = "Some words that wrap on several rows in a narrow note. ".repeat(4) + "\n# Title\n";
        let printout = printout(&text.repeat(30), [300.0, 320.0]);
        let lines = printout.lay_out(&mut Fonts::load());
        let slices = cut(&lines, 3000.0);
        let total: f32 = lines.iter().map(|line| line.height).sum();
        assert!(slices.len() > 3 && slices[0].0 == 0.0 && slices[slices.len() - 1].1 == total);
        assert!(slices.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(slices.iter().all(|(start, end)| end - start <= 3000.0 && end > start));
        assert!(count(&pdf(&printout), "/Type /Page ") > 1);
    }

    #[test]
    fn notes_of_any_size_are_printed() {
        for (text, size) in [("", [140.0, 140.0]), ("a", [8000.0, 8000.0]), (&"x".repeat(900), [140.0, 300.0])] {
            assert!(pdf(&printout(text, size)).ends_with(b"%%EOF\n"));
        }
    }

    /// File to check by eye: `STICKIT_PREVIEW=preview.pdf cargo test print_preview`.
    #[test]
    fn print_preview() {
        let Some(output) = std::env::var_os("STICKIT_PREVIEW") else { return };
        let text = include_str!("../../bench/demo/a.md").split("---\n").nth(2).unwrap();
        std::fs::write(output, pdf(&printout(text, [330.0, 400.0]))).unwrap();
    }
}
