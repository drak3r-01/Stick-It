//! What a note window shows: layout of the lines, scrolling, pictures of the visible lines, clickable areas.
use super::NoteView;
use crate::app::app;
use crate::colors::{self, Rgb};
use crate::diagnostics::trace;
use crate::editor::formatting::{self, ParagraphStyle};
use crate::editor::markdown::{self, PrefixKind, Reveal};
use crate::editor::{Document, Position};
use crate::text::{Canvas, Fonts, LineLayout, LineSelection, Paint, Rect, Theme, draw_line, layout_line};
use crate::{ActiveFormats, Command, Hotspot, LinePicture, NoteWindow};
use slint::{ComponentHandle, Image, Model, Rgb8Pixel, SharedPixelBuffer, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// Height of the header, and margins of the text, in logical pixels.
pub const HEADER_HEIGHT: f32 = 36.0;
pub const MARGIN_X: f32 = 16.0;
pub const MARGIN_TOP: f32 = 8.0;
pub const MARGIN_BOTTOM: f32 = 18.0;
/// The font of the notes looks bigger than others at the same size.
const FONT_SCALE: f32 = 0.94;

pub fn note_theme(paper: Rgb, font_size: f32, scale: f32) -> Theme {
    Theme::on_paper(paper, (font_size * FONT_SCALE * scale).round())
}

/// Everything the layout of a line depends on, apart from the width and the theme. The text itself is not needed: the
/// identifier of a line changes with it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct LineKey {
    line_id: u64,
    /// `is_fence`, `first` and `last` for a line of a code block.
    code: Option<(bool, bool, bool)>,
    reveal: Reveal,
    is_first: bool,
}

struct DisplayedLine {
    key: LineKey,
    layout: Rc<LineLayout>,
    top: f32,
}

/// Everything the picture of a line depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PictureKey {
    line: LineKey,
    selection: Option<LineSelection>,
    is_active: bool,
    /// Position of the line in the picture: a very long line is only drawn where it is visible.
    offset: u32,
    height: u32,
}

/// What a click on a hotspot does.
pub enum HotspotTarget {
    Checkbox { line: usize },
    Link(String),
}

/// Positions are in physical pixels, from the top of the text.
pub struct Display {
    pub lines: Rc<VecModel<LinePicture>>,
    pub hotspots: Rc<VecModel<Hotspot>>,
    pub hotspot_targets: Vec<HotspotTarget>,
    laid_out: Vec<DisplayedLine>,
    code_blocks: Vec<Option<markdown::CodeLine>>,
    /// How many tasks are done, and how many there are.
    tasks: (usize, usize),
    /// Revision of the text for which `code_blocks` and `tasks` were computed.
    code_blocks_revision: Option<u64>,
    /// A key stroke only draws its line again, and scrolling none.
    pictures: HashMap<PictureKey, Image>,
    /// Key, top and height of each row of the `lines` model, to only touch the ones that change.
    shown: Vec<(PictureKey, f32, f32)>,
    pub theme: Theme,
    pub scale: f32,
    /// Size of the text area.
    width: u32,
    pub height: f32,
    total_height: f32,
    pub scroll: f32,
    /// Last place given to the input method: telling it again would cost a round trip with a Windows service.
    input_method_area: (i32, i32, u32),
}

impl Display {
    pub fn new(paper: Rgb) -> Self {
        Display {
            lines: Rc::default(),
            hotspots: Rc::default(),
            hotspot_targets: vec![],
            laid_out: vec![],
            code_blocks: vec![],
            tasks: (0, 0),
            code_blocks_revision: None,
            pictures: HashMap::new(),
            shown: vec![],
            theme: Theme::on_paper(paper, 16.0),
            scale: 1.0,
            width: 0,
            height: 0.0,
            total_height: 0.0,
            scroll: 0.0,
            input_method_area: (0, 0, 0),
        }
    }

    pub fn max_scroll(&self) -> f32 {
        (self.total_height - self.height).max(0.0)
    }

    pub fn margin_x(&self) -> f32 {
        (MARGIN_X * self.scale).round()
    }

    pub fn line_layout(&self, line: usize) -> &LineLayout {
        &self.laid_out[line].layout
    }

    /// Position in the text of a point of the text area (logical pixels), and whether it is the end of a wrapped row.
    pub fn position_at(&self, document: &Document, x: f32, y: f32) -> (Position, bool) {
        let (x, y) = (x * self.scale - self.margin_x(), y * self.scale + self.scroll);
        let index = self.laid_out.partition_point(|line| line.top <= y);
        let Some(index) = index.checked_sub(1) else { return (Position::default(), false) };
        let line = &self.laid_out[index];
        if index + 1 == self.laid_out.len() && y > line.top + line.layout.height {
            return (document.end(), false);
        }
        let (column, at_row_end) = line.layout.byte_at(x, y - line.top);
        (Position::new(index, column), at_row_end)
    }

    /// Left, top and height of the caret at a position.
    pub fn caret_rect(&self, position: Position, at_row_end: bool) -> (f32, f32, f32) {
        let Some(line) = self.laid_out.get(position.line) else { return (0.0, 0.0, 20.0) };
        let (x, row) = line.layout.caret_position(position.column, at_row_end);
        let row = line.layout.rows[row];
        (x, line.top + row.top, row.height)
    }

    fn update_code_blocks(&mut self, document: &Document) {
        if self.code_blocks_revision != Some(document.revision()) {
            self.code_blocks = markdown::code_blocks(document.lines());
            self.tasks = markdown::count_tasks(document.lines().iter().map(String::as_str));
            self.code_blocks_revision = Some(document.revision());
        }
    }

    /// Lays out the lines whose key changed.
    fn lay_out(&mut self, document: &Document, keys: &[LineKey], fonts: &mut Fonts) {
        let old = &self.laid_out;
        let same_start = std::iter::zip(old, keys).take_while(|(line, key)| line.key == **key).count();
        if same_start == keys.len() && same_start == old.len() {
            return;
        }
        let rest = old.len().min(keys.len()) - same_start;
        let same_end = std::iter::zip(old.iter().rev(), keys.iter().rev())
            .take(rest)
            .take_while(|(line, key)| line.key == **key)
            .count();
        let old_middle = same_start..old.len() - same_end;
        let new_middle = same_start..keys.len() - same_end;
        // Lines that moved.
        let reusable: HashMap<LineKey, Rc<LineLayout>> =
            old[old_middle.clone()].iter().map(|line| (line.key, line.layout.clone())).collect();
        let width = (self.width as f32 - 2.0 * self.margin_x()).max(20.0);
        let lay_out_line = |index: usize| {
            let key = keys[index];
            let layout = reusable.get(&key).cloned().unwrap_or_else(|| {
                let text = document.line(index);
                let parsed = markdown::parse_line(text, self.code_blocks[index], key.reveal);
                Rc::new(layout_line(fonts, text, &parsed, &self.theme, width, key.is_first))
            });
            DisplayedLine { key, layout, top: 0.0 }
        };
        let changed: Vec<DisplayedLine> = new_middle.map(lay_out_line).collect();
        self.laid_out.splice(old_middle, changed);

        let mut top = match same_start.checked_sub(1) {
            Some(above) => self.laid_out[above].top + self.laid_out[above].layout.height,
            None => (MARGIN_TOP * self.scale).round(),
        };
        for line in &mut self.laid_out[same_start..] {
            line.top = top;
            top += line.layout.height;
        }
        self.total_height = top + (MARGIN_BOTTOM * self.scale).round();
    }

    /// Updates the pictures and the hotspots of the visible lines.
    fn show(&mut self, document: &Document, is_active: bool, fonts: &mut Fonts) {
        let (view_top, view_bottom) = (self.scroll, self.scroll + self.height);
        let first = self.laid_out.partition_point(|line| line.top < view_top).saturating_sub(1);
        let last = self.laid_out.partition_point(|line| line.top < view_bottom);
        let (selection_start, selection_end) = document.selection();
        let selection_of = |line: usize| {
            let is_selected = document.has_selection() && (selection_start.line..=selection_end.line).contains(&line);
            is_selected.then(|| LineSelection {
                start: if line == selection_start.line { selection_start.column } else { 0 },
                end: if line == selection_end.line { selection_end.column } else { document.line(line).len() },
                continues: line < selection_end.line,
            })
        };
        let selection_paint = match (is_active, self.theme.is_dark) {
            (true, true) => Paint::new(self.theme.accent, 0.45),
            (true, false) => Paint::new(self.theme.accent, 0.26),
            (false, _) => Paint::new(self.theme.ink, 0.10),
        };
        let margin_x = self.margin_x();
        let mut old_pictures = std::mem::take(&mut self.pictures);
        let mut hotspots = vec![];
        self.hotspot_targets.clear();
        let mut row_count = 0;
        for (index, line) in self.laid_out.iter().enumerate().take(last).skip(first) {
            // Whole pixels, so that neighboring lines neither overlap nor leave a gap.
            let (line_top, line_bottom) = (line.top.round(), (line.top + line.layout.height).round());
            let (top, bottom) = if line_bottom - line_top > 2.0 * self.height {
                (line_top.max(view_top), line_bottom.min(view_bottom))
            } else {
                (line_top, line_bottom)
            };
            let offset = line.top - top;
            let height = (bottom - top).max(1.0) as u32;
            let selection = selection_of(index);
            let key = PictureKey { line: line.key, selection, is_active, offset: offset.to_bits(), height };
            let picture = old_pictures.remove(&key).unwrap_or_else(|| {
                let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(self.width, height);
                let (width, height) = (self.width as usize, height as usize);
                let mut canvas = Canvas { width, height, pixels: buffer.make_mut_bytes() };
                canvas.fill(self.theme.paper);
                let selection = selection.map(|selection| (selection, selection_paint));
                draw_line(fonts, &mut canvas, &line.layout, (margin_x, offset), &self.theme, selection);
                Image::from_rgb8(buffer)
            });
            let row = (key, top - self.scroll, height as f32);
            if self.shown.get(row_count) != Some(&row) {
                let (y, height) = (row.1 / self.scale, row.2 / self.scale);
                let line = LinePicture { y, height, picture: picture.clone() };
                if row_count < self.shown.len() {
                    self.shown[row_count] = row;
                    self.lines.set_row_data(row_count, line);
                } else {
                    self.shown.push(row);
                    self.lines.push(line);
                }
            }
            row_count += 1;
            self.pictures.insert(key, picture);

            let hotspot = |rect: Rect, margin: f32, address: &str| Hotspot {
                x: (margin_x + rect.x) / self.scale - margin,
                y: (line.top - self.scroll + rect.y) / self.scale - margin,
                width: rect.width / self.scale + 2.0 * margin,
                height: rect.height / self.scale + 2.0 * margin,
                address: address.into(),
            };
            if let Some(checkbox) = line.layout.checkbox {
                hotspots.push(hotspot(checkbox, 4.0, ""));
                self.hotspot_targets.push(HotspotTarget::Checkbox { line: index });
            }
            // Where the user is editing, a click on a link moves the caret instead of opening it.
            if !line.key.reveal.inline {
                for (rect, address) in &line.layout.links {
                    hotspots.push(hotspot(*rect, 0.0, address));
                    self.hotspot_targets.push(HotspotTarget::Link(address.clone()));
                }
            }
        }
        while self.shown.len() > row_count {
            self.shown.pop();
            self.lines.remove(self.shown.len());
        }
        if !self.hotspots.iter().eq(hotspots.iter().cloned()) {
            self.hotspots.set_vec(hotspots);
        }
    }
}

impl NoteView {
    /// Shows the current state of the text. `follow_caret`: scroll to keep the caret visible.
    pub fn refresh(&mut self, follow_caret: bool) {
        let Some(window) = self.window() else { return };
        let start = Instant::now();
        self.update_geometry(&window);
        self.lay_out();
        if follow_caret {
            self.scroll_to_caret();
        }
        self.show(&window);
        trace(format_args!("refresh: {:?}", start.elapsed()));
    }

    /// The size, the scale or the colors may have changed.
    fn update_geometry(&mut self, window: &NoteWindow) {
        let (scale, size) = (window.window().scale_factor(), window.window().size());
        // The header takes a whole number of physical pixels. Otherwise, at 125% or 175%, the pictures of the text would
        // fall between two pixels and look blurry.
        let header_height = (HEADER_HEIGHT * scale).round();
        window.set_header_height(header_height / scale);
        let theme = note_theme(self.paper(), self.content.font_size, scale);
        let width = size.width.max(1);
        let display = &mut self.display;
        display.height = (size.height as f32 - header_height).max(1.0);
        if (scale, width) != (display.scale, display.width) || theme != display.theme {
            (display.scale, display.width, display.theme) = (scale, width, theme);
            display.laid_out.clear();
            display.pictures.clear();
            display.shown.clear();
            display.lines.clear();
        }
    }

    fn lay_out(&mut self) {
        let document = &self.document;
        self.display.update_code_blocks(document);
        let blocks = &self.display.code_blocks;
        let (caret, anchor) = (document.caret(), document.anchor());
        let (selection_start, selection_end) = document.selection();
        // Markers are shown on the lines being edited: the ones of the selection, or the whole code block.
        let edited_block = blocks[caret.line].filter(|_| self.is_active).map(|code| code.block);
        let is_in_prefix = |position: Position| {
            let prefix = markdown::prefix(document.line(position.line));
            let is_replaced =
                matches!(prefix.kind, PrefixKind::Bullet | PrefixKind::Task { .. } | PrefixKind::Quote { .. });
            is_replaced && position.column < prefix.end
        };
        let revealed_prefixes =
            [caret, anchor].map(|position| (self.is_active && is_in_prefix(position)).then_some(position.line));
        let key_of = |(line, line_id): (usize, &u64)| {
            let is_edited = self.is_active && (selection_start.line..=selection_end.line).contains(&line);
            let is_in_edited_block = blocks[line].is_some_and(|code| Some(code.block) == edited_block);
            LineKey {
                line_id: *line_id,
                code: blocks[line].map(|code| (code.is_fence, code.first, code.last)),
                reveal: Reveal {
                    inline: is_edited || is_in_edited_block,
                    prefix: revealed_prefixes.contains(&Some(line)),
                },
                is_first: line == 0,
            }
        };
        let keys: Vec<LineKey> = document.line_ids().iter().enumerate().map(key_of).collect();
        self.display.lay_out(document, &keys, &mut app().fonts.borrow_mut());
    }

    fn scroll_to_caret(&mut self) {
        let (_, top, height) = self.caret_rect();
        let display = &mut self.display;
        let margin = (8.0 * display.scale).min(display.height / 4.0);
        let highest = top + height + margin - display.height;
        display.scroll = display.scroll.max(highest).min(top - margin);
    }

    /// Updates the window without laying out the text again: enough after scrolling.
    pub fn show(&mut self, window: &NoteWindow) {
        self.display.scroll = self.display.scroll.clamp(0.0, self.display.max_scroll()).round();
        self.display.show(&self.document, self.is_active, &mut app().fonts.borrow_mut());

        let display = &self.display;
        let (scale, scroll, margin_x) = (display.scale, display.scroll, display.margin_x());
        let (caret_x, caret_top, caret_height) = self.caret_rect();
        let has_selection = self.document.has_selection();
        window.set_caret_x((caret_x + margin_x).round() / scale);
        window.set_caret_y((caret_top - scroll).round() / scale);
        window.set_caret_height(caret_height.round() / scale);
        window.set_has_caret(self.is_active && !has_selection);
        window.set_is_active(self.is_active);
        window.set_is_empty(self.document.is_empty());
        window.set_tasks_done(display.tasks.0 as i32);
        window.set_task_count(display.tasks.1 as i32);
        window.set_font_size(display.theme.font_size / scale);
        window.set_visible_fraction((display.height / display.total_height.max(1.0)).min(1.0));
        window.set_scroll_position(if display.max_scroll() > 0.0 { scroll / display.max_scroll() } else { 0.0 });
        if self.shows_toolbar && has_selection {
            // Over the middle of the selection when it is in a single line.
            let (start, end) = self.document.selection();
            let (start_x, top, _) = display.caret_rect(start, false);
            let end_x = if start.line == end.line { display.caret_rect(end, true).0 } else { start_x };
            window.set_toolbar_x(((start_x + end_x) / 2.0 + margin_x) / scale);
            window.set_toolbar_y((top - scroll) / scale);
            window.set_formats(self.active_formats());
        }
        window.set_shows_toolbar(self.shows_toolbar && has_selection);
        self.place_input_method(window, (caret_x + margin_x, caret_top - scroll, caret_height));
    }

    /// The window that lists the candidates of an input method (Chinese, Japanese…) opens next to the caret.
    fn place_input_method(&mut self, window: &NoteWindow, (x, y, height): (f32, f32, f32)) {
        use slint::winit_030::{WinitWindowAccessor, winit::dpi};
        let header_height = (HEADER_HEIGHT * self.display.scale).round();
        let area = (x as i32, (y + header_height) as i32, height as u32);
        if self.is_active && area != self.display.input_method_area {
            self.display.input_method_area = area;
            window.window().with_winit_window(|window| {
                window
                    .set_ime_cursor_area(dpi::PhysicalPosition::new(area.0, area.1), dpi::PhysicalSize::new(2, area.2))
            });
        }
    }

    pub fn caret_rect(&self) -> (f32, f32, f32) {
        self.display.caret_rect(self.document.caret(), self.caret_at_row_end)
    }

    /// Formats at the caret, for the toolbar and the menu.
    pub fn active_formats(&self) -> ActiveFormats {
        let style = formatting::active_style(&self.document);
        let (start, _) = self.document.selection();
        ActiveFormats {
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strikethrough: style.strikethrough,
            highlight: style.highlight,
            code: style.code,
            link: style.link,
            paragraph: match ParagraphStyle::of_line(self.document.line(start.line)) {
                ParagraphStyle::Body => Command::Body,
                ParagraphStyle::Heading(1) => Command::Heading1,
                ParagraphStyle::Heading(2) => Command::Heading2,
                ParagraphStyle::Heading(_) => Command::Heading3,
                ParagraphStyle::Tasks => Command::Tasks,
                ParagraphStyle::Bullets => Command::Bullets,
                ParagraphStyle::Numbers => Command::Numbers,
                ParagraphStyle::Quote => Command::Quote,
            },
        }
    }

    /// Colors, name and state shown by the window around the text.
    pub fn show_settings(&self) {
        let Some(window) = &self.window else { return };
        let paper = self.paper();
        window.set_paper(colors::to_slint(paper));
        window.set_ink(colors::to_slint(colors::ink_on(paper)));
        window.set_accent(colors::to_slint(colors::accent_on(paper)));
        window.set_is_dark_paper(colors::is_dark(paper));
        window.set_is_pinned(self.content.pinned);
        window.set_name(self.content.title.as_str().into());
    }
}
