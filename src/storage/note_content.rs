//! A note as stored in its file: a small `key: value` header between two `---` lines, then markdown text.
use crate::colors::{self, Rgb};
use crate::editor::markdown;
use crate::storage::{ScreenPosition, WindowLayout};

pub const DEFAULT_FONT_SIZE: f32 = 16.0;
const MAX_TITLE_CHARS: usize = 60;

/// What a note contains, identical on every computer that shares the notes folder.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteContent {
    /// Name given by the user; when empty, the first line of the text is shown instead.
    pub title: String,
    pub color: Rgb,
    /// "System" color: the paper follows the light or dark theme of the desktop, and `color` is not used.
    pub follows_system: bool,
    pub font_size: f32,
    /// Keep the note above other windows.
    pub pinned: bool,
    /// Header lines written by other programs (Obsidian tags, for example), kept as they are.
    pub foreign_header: Vec<String>,
    pub text: String,
}

/// Result of reading a note file.
pub struct ParsedNote {
    pub content: NoteContent,
    /// Window layout found in the header: version 1.0 stored it there.
    pub layout: Option<WindowLayout>,
    /// False for an ordinary `.md` file that Stick-It never wrote.
    pub has_stickit_header: bool,
}

impl Default for NoteContent {
    fn default() -> Self {
        NoteContent {
            title: String::new(),
            color: colors::PALETTE[0],
            follows_system: false,
            font_size: DEFAULT_FONT_SIZE,
            pinned: false,
            foreign_header: vec![],
            text: String::new(),
        }
    }
}

impl NoteContent {
    /// Paper color; `dark_theme`: the desktop uses a dark theme.
    pub fn paper(&self, dark_theme: bool) -> Rgb {
        match (self.follows_system, dark_theme) {
            (false, _) => self.color,
            (true, false) => colors::SYSTEM_LIGHT,
            (true, true) => colors::SYSTEM_DARK,
        }
    }

    /// A title typed by the user, on a single line and of reasonable length.
    pub fn clean_title(typed: &str) -> String {
        let title: String =
            typed.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TITLE_CHARS).collect();
        title.trim_end().to_string()
    }

    /// The whole file.
    pub fn serialize(&self) -> String {
        let mut file = String::with_capacity(self.text.len() + 128);
        file.push_str("---\n");
        if !self.title.is_empty() {
            file += &format!("title: {}\n", self.title);
        }
        let color = if self.follows_system { "system".to_string() } else { colors::to_hex(self.color) };
        file += &format!("color: {color}\nfont: {}\npinned: {}\n", self.font_size, self.pinned);
        for line in &self.foreign_header {
            file.push_str(line);
            file.push('\n');
        }
        file.push_str("---\n");
        file.push_str(&self.text);
        file
    }

    pub fn parse(file: &str) -> ParsedNote {
        let file = file.strip_prefix('\u{FEFF}').unwrap_or(file).replace("\r\n", "\n");
        let (header, text) = split_header(&file).unwrap_or(("", &file));
        let mut content = NoteContent { text: text.to_string(), ..Default::default() };
        let (mut position, mut size, mut open) = (None, None, None);
        let mut has_stickit_header = false;
        let mut in_foreign_entry = false;
        // Not `lines`, which forgets an empty line at the end.
        for line in header.split('\n').filter(|_| !header.is_empty()) {
            let (key, value) = line.split_once(':').map_or(("", ""), |(key, value)| (key, value.trim()));
            let known = match key {
                "title" => {
                    content.title = NoteContent::clean_title(value);
                    true
                }
                "color" if value == "system" => {
                    content.follows_system = true;
                    true
                }
                "color" => {
                    match colors::parse_hex(value) {
                        // Light gray and graphite of early versions became the "System" color.
                        Some([0xE8, 0xE8, 0xE8] | [0x33, 0x36, 0x3F]) => content.follows_system = true,
                        Some(color) => content.color = color,
                        None => {}
                    }
                    true
                }
                "font" => {
                    if let Some(size) = value.parse::<f32>().ok().filter(|size| size.is_finite()) {
                        content.font_size = size.clamp(9.0, 48.0);
                    }
                    true
                }
                "pinned" => {
                    content.pinned = value == "true";
                    true
                }
                "pos" => {
                    position = parse_pair(value).map(|p| p.map(|v| v.clamp(-100_000.0, 100_000.0)));
                    true
                }
                "size" => {
                    size = parse_pair(value).map(WindowLayout::clamp_size);
                    true
                }
                "open" => {
                    open = Some(value != "false");
                    true
                }
                _ => false,
            };
            // An indented line or a list item continues the entry above it.
            let continuation = in_foreign_entry && line.starts_with([' ', '\t', '-']);
            if known && !continuation {
                has_stickit_header |= key == "color";
                in_foreign_entry = false;
            } else {
                content.foreign_header.push(line.to_string());
                in_foreign_entry = true;
            }
        }
        let layout = (position.is_some() || size.is_some() || open.is_some()).then(|| WindowLayout {
            position: position.map(ScreenPosition::Logical),
            size: size.unwrap_or(WindowLayout::default().size),
            open: open.unwrap_or(true),
        });
        ParsedNote { content, layout, has_stickit_header }
    }

    /// The name shown in lists: the title, or else the first line of the text.
    pub fn display_title(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let first = self.text.lines().find_map(visible_text);
        first.map_or("Empty note".into(), |line| line.chars().take(MAX_TITLE_CHARS).collect())
    }

    /// The first few lines after the title, in markdown.
    pub fn preview(&self) -> String {
        let mut lines = self.text.lines().filter(|line| !line.trim().is_empty());
        if self.title.is_empty() {
            lines.find(|line| visible_text(line).is_some());
        }
        lines.take(6).map(beginning).collect::<Vec<_>>().join("\n")
    }
}

/// A list only shows the beginning of a line: do not parse megabytes of pasted text.
fn beginning(line: &str) -> &str {
    line.char_indices().nth(300).map_or(line, |(end, _)| &line[..end])
}

/// Splits `---\nheader\n---\ntext`. A text that merely starts with a horizontal rule has no header.
fn split_header(file: &str) -> Option<(&str, &str)> {
    let rest = file.strip_prefix("---\n")?;
    let (header, text) =
        rest.split_once("\n---\n").or_else(|| rest.strip_suffix("\n---").map(|header| (header, "")))?;
    let is_entry = |line: &str| {
        let key = line.split_once(':').map_or("", |(key, _)| key);
        !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
    };
    let mut lines = header.lines();
    let starts_with_entry = lines.next().is_some_and(is_entry);
    let looks_like_header =
        lines.all(|line| line.is_empty() || line.starts_with([' ', '\t', '-', '#']) || is_entry(line));
    (starts_with_entry && looks_like_header).then_some((header, text))
}

fn parse_pair(value: &str) -> Option<[f32; 2]> {
    let (a, b) = value.split_once(',')?;
    let pair: [f32; 2] = [a.trim().parse().ok()?, b.trim().parse().ok()?];
    pair.iter().all(|v| v.is_finite()).then_some(pair)
}

/// Text of a line without its markdown markers, unless nothing is left: empty line, code fence, rule.
fn visible_text(line: &str) -> Option<String> {
    let line = beginning(line);
    if line.trim_start().starts_with("```") {
        return None;
    }
    let parsed = markdown::parse_line(line, None, markdown::Reveal::default());
    let visible: String =
        parsed.spans.iter().filter(|span| !span.style.hidden).map(|span| &line[span.start..span.end]).collect();
    let visible = visible.trim();
    (!visible.is_empty()).then(|| visible.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(file: &str) -> NoteContent {
        NoteContent::parse(file).content
    }

    #[test]
    fn roundtrip() {
        let note = NoteContent {
            title: "My name: special".into(),
            color: [1, 2, 3],
            pinned: true,
            font_size: 18.0,
            text: "# Hello\n**bold**\n---\nend".into(),
            ..Default::default()
        };
        assert_eq!(parse(&note.serialize()), note);
        let empty = NoteContent::default();
        assert_eq!(parse(&empty.serialize()), empty);
    }

    #[test]
    fn layout_of_version_1_0_is_read() {
        let parsed = NoteContent::parse("---\ncolor: #123456\npos: 10,20\nsize: 300,200\nopen: false\n---\nhi");
        let layout = parsed.layout.unwrap();
        assert_eq!(
            (layout.position, layout.size, layout.open),
            (Some(ScreenPosition::Logical([10.0, 20.0])), [300.0, 200.0], false)
        );
        assert!(!parsed.content.serialize().contains("pos:"));
    }

    #[test]
    fn hostile_values_are_clamped() {
        let parsed = NoteContent::parse("---\ncolor: x\nsize: 1e30,NaN\npos: inf,5\nfont: NaN\n---\nt");
        assert_eq!((parsed.layout.is_none(), parsed.content.font_size), (true, DEFAULT_FONT_SIZE));
        let layout = NoteContent::parse("---\nsize: 99999,1\npos: -1e9,20\n---\nt").layout.unwrap();
        assert_eq!(
            (layout.size, layout.position),
            ([8000.0, 140.0], Some(ScreenPosition::Logical([-100_000.0, 20.0])))
        );
    }

    #[test]
    fn windows_line_endings_and_byte_order_mark() {
        let note = parse("\u{FEFF}---\r\ncolor: #FFC9DB\r\n---\r\nhello\r\nagain");
        assert_eq!((note.color, note.text.as_str()), ([0xFF, 0xC9, 0xDB], "hello\nagain"));
    }

    #[test]
    fn header_of_other_programs_is_kept() {
        let file = "---\ntags:\n  - work\n  - color: red\naliases: [a, b]\ncolor: #FFC9DB\n---\ntext";
        let note = parse(file);
        assert_eq!(note.foreign_header, ["tags:", "  - work", "  - color: red", "aliases: [a, b]"]);
        assert_eq!((note.color, note.text.as_str()), ([0xFF, 0xC9, 0xDB], "text"));
        assert_eq!(parse(&note.serialize()), note);
    }

    #[test]
    fn ordinary_markdown_is_all_text() {
        for file in ["just text", "---\nA paragraph between rules.\n---\nend", "---\n\n---\n", "---", ""] {
            let parsed = NoteContent::parse(file);
            assert_eq!(parsed.content.text, file);
            assert!(!parsed.has_stickit_header);
        }
    }

    #[test]
    fn system_color() {
        let note = NoteContent { follows_system: true, ..Default::default() };
        let read = parse(&note.serialize());
        assert_eq!((read.paper(false), read.paper(true)), (colors::SYSTEM_LIGHT, colors::SYSTEM_DARK));
        assert!(parse("---\ncolor: #E8E8E8\n---\n").follows_system);
        assert!(parse("---\ncolor: #33363F\n---\n").follows_system);
        assert_eq!(parse("---\ncolor: #123456\n---\n").paper(true), [0x12, 0x34, 0x56]);
    }

    #[test]
    fn title_and_preview() {
        let mut note = NoteContent {
            text: "# Groceries\n\n- [ ] **Fresh** bread\n[site](https://a.org)".into(),
            ..Default::default()
        };
        assert_eq!(
            (note.display_title().as_str(), note.preview().as_str()),
            ("Groceries", "- [ ] **Fresh** bread\n[site](https://a.org)")
        );
        note.title = NoteContent::clean_title("  My\tname \n ");
        assert_eq!((note.display_title().as_str(), note.preview().starts_with("# Groceries")), ("My name", true));
        assert_eq!(NoteContent::default().display_title(), "Empty note");
    }
}
