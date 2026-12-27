//! Live markdown in the manner of Obsidian, parsed line by line (positions are in bytes).
//!
//! The text is never modified. Parsing gives styled spans that cover the line exactly; the markers (`**`, `# `…) are
//! hidden, except where the user is editing ("revealed" lines).

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub underline: bool,
    pub highlight: bool,
    pub code: bool,
    pub link: bool,
    /// Secondary text: revealed markers, done tasks, quotes, list numbers.
    pub dim: bool,
    /// Hidden marker, of zero width.
    pub hidden: bool,
    /// Line of a code block, as opposed to `code` in the middle of a sentence.
    pub code_block: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// A link: the span of the displayed text, and the address.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub url: String,
}

/// What is drawn at the beginning of a line, or behind it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Decoration {
    None,
    Bullet,
    Checkbox { done: bool },
    Quote { depth: usize },
    Rule,
    Code { first: bool, last: bool },
}

/// Which markers of a line are shown as typed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Reveal {
    /// Markers inside the text: `**`, `==`, `[…](…)`…
    pub inline: bool,
    /// Bullet, checkbox or quote marker at the beginning of the line.
    pub prefix: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedLine {
    pub spans: Vec<Span>,
    pub links: Vec<Link>,
    pub decoration: Decoration,
    /// Number of indentation steps before the text (lists).
    pub indent_level: usize,
    /// 1 to 6 for a heading, 0 otherwise.
    pub heading: u8,
    /// Byte below which the wrapped rows are aligned (text of a list item), 0 when they are not.
    pub hanging_indent: usize,
}

// ---------- Beginning of the line ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PrefixKind {
    None,
    Bullet,
    Ordered,
    Task { done: bool },
    Quote { depth: usize },
    Heading(u8),
}

/// Structure at the beginning of a line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Prefix {
    /// Length of the leading spaces and tabs.
    pub indent: usize,
    /// End of the marker, 0 when there is none.
    pub end: usize,
    pub kind: PrefixKind,
}

/// Position of the mark in `- [x] `, after the indentation.
pub const TASK_MARK_OFFSET: usize = 3;

pub fn prefix(line: &str) -> Prefix {
    let text = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - text.len();
    let with = |length: usize, kind| Prefix { indent, end: indent + length, kind };

    let hashes = text.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&hashes) && text[hashes..].starts_with(' ') {
        return with(hashes + 1, PrefixKind::Heading(hashes as u8));
    }
    if text.starts_with("> ") || text == ">" {
        let mut length = 0;
        let mut depth = 0;
        while text[length..].starts_with("> ") {
            (length, depth) = (length + 2, depth + 1);
        }
        if &text[length..] == ">" {
            (length, depth) = (length + 1, depth + 1);
        }
        return with(length, PrefixKind::Quote { depth });
    }
    if text.starts_with("- ") || text.starts_with("* ") || text.starts_with("+ ") {
        let task = |mark: &str| text[2..].starts_with(mark);
        if task("[ ] ") {
            return with(6, PrefixKind::Task { done: false });
        }
        if task("[x] ") || task("[X] ") {
            return with(6, PrefixKind::Task { done: true });
        }
        return with(2, PrefixKind::Bullet);
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if (1..10).contains(&digits) && (text[digits..].starts_with(". ") || text[digits..].starts_with(") ")) {
        return with(digits + 2, PrefixKind::Ordered);
    }
    Prefix { indent, end: 0, kind: PrefixKind::None }
}

/// Number of steps for an indentation: two spaces or one tab each.
fn indent_level(indent: &str) -> usize {
    indent.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum::<usize>() / 2
}

pub fn is_list_item(line: &str) -> bool {
    matches!(prefix(line).kind, PrefixKind::Bullet | PrefixKind::Ordered | PrefixKind::Task { .. })
}

fn is_rule(text: &str) -> bool {
    let text = text.trim();
    text.len() >= 3 && b"-*_".iter().any(|mark| text.bytes().all(|byte| byte == *mark))
}

// ---------- Code blocks ----------

/// Place of a line in a ``` block.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CodeLine {
    /// The line is one of the ``` around the block.
    pub is_fence: bool,
    pub first: bool,
    pub last: bool,
    /// Number of the block in the note.
    pub block: usize,
}

/// For each line, its place in a code block if it belongs to one.
pub fn code_blocks<S: AsRef<str>>(lines: &[S]) -> Vec<Option<CodeLine>> {
    let (mut inside, mut block) = (false, 0);
    let mut places: Vec<Option<CodeLine>> = Vec::with_capacity(lines.len());
    for line in lines {
        let is_fence = line.as_ref().trim_start().starts_with("```");
        let first = is_fence && !inside;
        let last = is_fence && inside;
        block += usize::from(first);
        places.push((inside || is_fence).then_some(CodeLine { is_fence, first, last, block }));
        inside = (inside || first) && !last;
    }
    if inside && let Some(Some(line)) = places.last_mut() {
        line.last = true; // block not closed yet
    }
    places
}

/// Is this line in a ``` block, or one of its ends? Lists and tasks do not exist there.
pub fn is_code(lines: &[String], line: usize) -> bool {
    let is_fence = |line: &String| line.trim_start().starts_with("```");
    is_fence(&lines[line]) || lines[..line].iter().filter(|line| is_fence(line)).count() % 2 == 1
}

/// Tasks of a note: how many are done, and how many there are.
pub fn count_tasks<'a>(lines: impl Iterator<Item = &'a str>) -> (usize, usize) {
    let (mut done, mut total, mut is_in_code) = (0, 0, false);
    for line in lines {
        // Most lines are ruled out by their first character.
        match line.trim_start_matches([' ', '\t']).as_bytes().first() {
            Some(b'`') if line.trim_start().starts_with("```") => is_in_code = !is_in_code,
            Some(b'-' | b'*' | b'+') if !is_in_code => {
                if let PrefixKind::Task { done: is_done } = prefix(line).kind {
                    total += 1;
                    done += usize::from(is_done);
                }
            }
            _ => {}
        }
    }
    (done, total)
}

// ---------- Whole line ----------

pub fn parse_line(line: &str, code: Option<CodeLine>, reveal: Reveal) -> ParsedLine {
    const PLAIN: Style = Style {
        bold: false,
        italic: false,
        strikethrough: false,
        underline: false,
        highlight: false,
        code: false,
        link: false,
        dim: false,
        hidden: false,
        code_block: false,
    };
    let hidden = Style { hidden: true, ..PLAIN };
    let dim = Style { dim: true, ..PLAIN };
    let mut parser = InlineParser { text: line, spans: vec![], links: vec![], position: 0, reveal: reveal.inline };
    let mut parsed = ParsedLine {
        spans: vec![],
        links: vec![],
        decoration: Decoration::None,
        indent_level: 0,
        heading: 0,
        hanging_indent: 0,
    };

    if let Some(code) = code {
        let hide = code.is_fence && !reveal.inline;
        parser.push(
            line.len(),
            Style { code: true, code_block: true, dim: code.is_fence && !hide, hidden: hide, ..PLAIN },
        );
        parsed.decoration = Decoration::Code { first: code.first, last: code.last };
        parsed.spans = parser.spans;
        return parsed;
    }

    let prefix = prefix(line);
    if prefix.kind == PrefixKind::None && is_rule(line) {
        parser.push(line.len(), if reveal.inline { dim } else { hidden });
        if !reveal.inline {
            parsed.decoration = Decoration::Rule;
        }
        parsed.spans = parser.spans;
        return parsed;
    }

    let list_level = indent_level(&line[..prefix.indent]);
    let marker_length = prefix.end.saturating_sub(prefix.indent);
    let mut text_style = PLAIN;
    match prefix.kind {
        PrefixKind::None => {}
        PrefixKind::Heading(level) => {
            parsed.heading = level;
            text_style.bold = true;
            parser.push_marker(prefix.end, PLAIN);
        }
        PrefixKind::Ordered => {
            // The number stays visible.
            parser.push(prefix.indent, if reveal.prefix { PLAIN } else { hidden });
            parser.push(marker_length, dim);
            parsed.indent_level = if reveal.prefix { 0 } else { list_level };
            parsed.hanging_indent = prefix.end;
        }
        PrefixKind::Bullet | PrefixKind::Task { .. } | PrefixKind::Quote { .. } => {
            let is_quote = matches!(prefix.kind, PrefixKind::Quote { .. });
            if let PrefixKind::Task { done: true } = prefix.kind {
                (text_style.dim, text_style.strikethrough) = (true, true);
            }
            text_style.dim |= is_quote;
            if reveal.prefix {
                parser.push(prefix.indent, PLAIN);
                parser.push(marker_length, dim);
                parsed.indent_level = if is_quote { 0 } else { list_level };
                parsed.hanging_indent = prefix.end;
            } else {
                parser.push(prefix.end, hidden);
                (parsed.decoration, parsed.indent_level) = match prefix.kind {
                    PrefixKind::Quote { depth } => (Decoration::Quote { depth }, depth),
                    PrefixKind::Task { done } => (Decoration::Checkbox { done }, list_level + 1),
                    _ => (Decoration::Bullet, list_level + 1),
                };
            }
        }
    }
    parser.parse(prefix.end, line.len(), text_style);
    parsed.spans = parser.spans;
    parsed.links = parser.links;
    parsed
}

/// Style of the character at `byte`, to show which formats are active.
pub fn style_at(line: &str, byte: usize) -> Style {
    let spans = parse_line(line, None, Reveal::default()).spans;
    // Inside a marker, the text it applies to is what matters.
    let visible = |span: &&Span| !span.style.hidden;
    let at = spans.iter().filter(visible).find(|span| byte < span.end);
    at.or_else(|| spans.iter().rev().find(visible)).map_or(Style::default(), |span| span.style)
}

// ---------- Inside the text ----------

struct InlineParser<'a> {
    text: &'a str,
    spans: Vec<Span>,
    links: Vec<Link>,
    /// End of the last span.
    position: usize,
    reveal: bool,
}

/// Markers that surround a formatted text.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Delimiter {
    BoldItalic,
    Bold,
    Italic,
    BoldUnderscores,
    ItalicUnderscore,
    Strikethrough,
    Highlight,
    Underline,
}

impl Delimiter {
    const COUNT: usize = 8;

    /// The repeated character, and how many of them.
    fn marker(self) -> (u8, usize) {
        match self {
            Delimiter::BoldItalic => (b'*', 3),
            Delimiter::Bold => (b'*', 2),
            Delimiter::Italic => (b'*', 1),
            Delimiter::BoldUnderscores => (b'_', 2),
            Delimiter::ItalicUnderscore => (b'_', 1),
            Delimiter::Strikethrough => (b'~', 2),
            Delimiter::Highlight => (b'=', 2),
            Delimiter::Underline => (b'+', 2),
        }
    }

    fn apply(self, style: Style) -> Style {
        match self {
            Delimiter::BoldItalic => Style { bold: true, italic: true, ..style },
            Delimiter::Bold | Delimiter::BoldUnderscores => Style { bold: true, ..style },
            Delimiter::Italic | Delimiter::ItalicUnderscore => Style { italic: true, ..style },
            Delimiter::Strikethrough => Style { strikethrough: true, ..style },
            Delimiter::Highlight => Style { highlight: true, ..style },
            Delimiter::Underline => Style { underline: true, ..style },
        }
    }

    /// The delimiters that a run of `length` times `byte` may open.
    fn candidates(byte: u8, length: usize) -> &'static [Delimiter] {
        use Delimiter::*;
        match (byte, length) {
            (b'*', 1) => &[Italic],
            (b'*', 2) => &[Bold],
            (b'*', 3) => &[BoldItalic, Italic, Bold],
            (b'_', 1) => &[ItalicUnderscore],
            (b'_', 2) => &[BoldUnderscores],
            (b'~', 2) => &[Strikethrough],
            (b'=', 2) => &[Highlight],
            (b'+', 2) => &[Underline],
            _ => &[],
        }
    }
}

fn run_length(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take_while(|byte| **byte == bytes[at]).count()
}

fn char_before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn char_at(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// `\*` shows a plain `*`. Only for characters that would format the text: other backslashes (Windows paths) stay.
fn is_escape(bytes: &[u8], at: usize) -> bool {
    bytes[at] == b'\\' && bytes.get(at + 1).is_some_and(|next| b"*_~=+`[".contains(next))
}

/// End of the code span that opens at `at` with `length` backticks: position of the closing backticks.
fn closing_backticks(bytes: &[u8], at: usize, length: usize) -> Option<usize> {
    let mut i = at + length;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = run_length(bytes, i);
            if run == length {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// Finds where `delimiter` closes in `text`, for a content starting at `start`.
fn find_closing(text: &str, start: usize, delimiter: Delimiter) -> Option<usize> {
    let bytes = text.as_bytes();
    let (marker, length) = delimiter.marker();
    let mut i = start;
    while i < bytes.len() {
        if is_escape(bytes, i) {
            i += 2;
        } else if bytes[i] == b'`' {
            // Markers in a code span are not markers.
            let run = run_length(bytes, i);
            i = closing_backticks(bytes, i, run).unwrap_or(i) + run;
        } else if bytes[i] == marker {
            let run = run_length(bytes, i);
            // `**a *b***`: the last characters of a longer run close the outer format.
            let long_enough = run == length || (marker == b'*' && run > length && run >= 3);
            let follows_text = i > start && char_before(text, i).is_some_and(|c| !c.is_whitespace());
            let inside_word = marker == b'_' && char_at(text, i + run).is_some_and(char::is_alphanumeric);
            if long_enough && follows_text && !inside_word {
                return Some(i + run - length);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// `[text](address)` at `at`: positions of `]` and of the last `)`.
fn find_link(text: &str, at: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    if bytes[at] != b'[' {
        return None;
    }
    let text_end = at + 1 + bytes[at + 1..].iter().position(|byte| matches!(byte, b'[' | b']'))?;
    if text_end == at + 1 || !text[text_end..].starts_with("](") {
        return None;
    }
    // Addresses may contain parentheses, if they are balanced. No address is longer than a few thousand characters.
    let mut depth = 0;
    for (i, byte) in bytes.iter().enumerate().skip(text_end + 1).take(4096) {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return (i > text_end + 2).then_some((text_end, i));
        }
    }
    None
}

/// End of the address (`https://…`) that starts at `at`.
fn find_bare_url(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at..];
    let scheme = ["https://", "http://"].iter().find(|scheme| rest.starts_with(**scheme))?;
    if char_before(text, at).is_some_and(|c| !c.is_whitespace() && c != '(') {
        return None;
    }
    let mut url = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
    // The punctuation of the sentence is not part of the address.
    let mut extra_closing = url.matches(')').count().saturating_sub(url.matches('(').count());
    loop {
        if extra_closing > 0 && url.ends_with(')') {
            extra_closing -= 1;
        } else if !url.ends_with(['.', ',', ';', ':', '!', '?']) {
            break;
        }
        url = &url[..url.len() - 1];
    }
    (url.len() > scheme.len()).then_some(at + url.len())
}

impl InlineParser<'_> {
    fn push(&mut self, length: usize, style: Style) {
        if length == 0 {
            return;
        }
        let end = self.position + length;
        match self.spans.last_mut() {
            Some(last) if last.style == style => last.end = end,
            _ => self.spans.push(Span { start: self.position, end, style }),
        }
        self.position = end;
    }

    /// A markdown marker: dimmed where the user is editing, hidden elsewhere.
    fn push_marker(&mut self, length: usize, style: Style) {
        let style =
            if self.reveal { Style { dim: true, highlight: false, ..style } } else { Style { hidden: true, ..style } };
        self.push(length, style);
    }

    /// Plain text up to `to`.
    fn push_until(&mut self, to: usize, style: Style) {
        self.push(to - self.position, style);
    }

    fn parse(&mut self, from: usize, to: usize, style: Style) {
        let whole: &str = self.text;
        let text = &whole[..to];
        let bytes = text.as_bytes();
        // A delimiter that does not close after some point does not close later either: without this, a line made of
        // thousands of lonely `*` would be read thousands of times.
        let mut never_closes = [false; Delimiter::COUNT];
        let mut i = from;
        while i < to {
            match bytes[i] {
                b'\\' if is_escape(bytes, i) => {
                    self.push_until(i, style);
                    self.push_marker(1, style);
                    i += 2;
                }
                b'`' => {
                    let run = run_length(bytes, i);
                    let closing = closing_backticks(bytes, i, run);
                    if let Some(end) = closing {
                        self.push_until(i, style);
                        self.push_marker(run, style);
                        self.push_until(end, Style { code: true, ..style });
                        self.push_marker(run, style);
                        i = end + run;
                    } else {
                        i += run;
                    }
                }
                b'[' => {
                    if let Some((text_end, end)) = find_link(text, i) {
                        self.push_until(i, style);
                        self.push_marker(1, style);
                        self.parse(i + 1, text_end, Style { link: true, ..style });
                        let url = text[text_end + 2..end].trim();
                        // `[text](address "title")`
                        let url = url.split_once(" \"").map_or(url, |(url, _)| url).to_string();
                        self.links.push(Link { start: i + 1, end: text_end, url });
                        self.push_marker(end + 1 - text_end, style);
                        i = end + 1;
                    } else {
                        i += 1;
                    }
                }
                b'h' if !style.link => {
                    if let Some(end) = find_bare_url(text, i) {
                        self.push_until(i, style);
                        self.push_until(end, Style { link: true, ..style });
                        self.links.push(Link { start: i, end, url: text[i..end].to_string() });
                        i = end;
                    } else {
                        i += 1;
                    }
                }
                byte @ (b'*' | b'_' | b'~' | b'=' | b'+') => {
                    let run = run_length(bytes, i);
                    let opens = char_at(text, i + run).is_some_and(|c| !c.is_whitespace())
                        && !(byte == b'_' && char_before(text, i).is_some_and(char::is_alphanumeric));
                    let formatted = opens.then(|| {
                        let closed = Delimiter::candidates(byte, run).iter().filter_map(|delimiter| {
                            if never_closes[*delimiter as usize] {
                                return None;
                            }
                            let closing = find_closing(text, i + delimiter.marker().1, *delimiter);
                            never_closes[*delimiter as usize] = closing.is_none();
                            Some((*delimiter, closing?))
                        });
                        // `***a* b**` or `***a** b*`: the outer format is the one that closes last.
                        closed.max_by_key(|(delimiter, closing)| (*delimiter == Delimiter::BoldItalic, *closing))
                    });
                    if let Some((delimiter, closing)) = formatted.flatten() {
                        let length = delimiter.marker().1;
                        self.push_until(i, style);
                        self.push_marker(length, style);
                        self.parse(i + length, closing, delimiter.apply(style));
                        self.push_marker(length, style);
                        i = closing + length;
                    } else {
                        i += run;
                    }
                }
                _ => i += 1,
            }
        }
        self.push_until(to, style);
    }
}

// ---------- Editing helpers ----------

/// What the Enter key does in a list or a quote.
#[derive(Debug, PartialEq)]
pub enum EnterAction {
    /// Start a new line with this prefix.
    Continue(String),
    /// Empty item: replace the line with this text (one level less, or out of the list).
    ReplaceLine(String),
}

pub fn on_enter(line: &str, caret: usize) -> Option<EnterAction> {
    let prefix = prefix(line);
    if matches!(prefix.kind, PrefixKind::None | PrefixKind::Heading(_)) || caret < prefix.end {
        return None;
    }
    let indent = &line[..prefix.indent];
    let marker = &line[prefix.indent..prefix.end];
    if line[prefix.end..].trim().is_empty() {
        let is_quote = matches!(prefix.kind, PrefixKind::Quote { .. });
        let replacement = if prefix.indent > 0 && !is_quote {
            format!("{}{marker}", &line[outdent_width(line)..prefix.indent])
        } else {
            String::new()
        };
        return Some(EnterAction::ReplaceLine(replacement));
    }
    let next_marker = match prefix.kind {
        PrefixKind::Task { .. } => format!("{}[ ] ", &marker[..2]),
        PrefixKind::Ordered => {
            let (number, separator) = split_number(marker);
            format!("{}{separator}", number + 1)
        }
        _ => marker.to_string(),
    };
    Some(EnterAction::Continue(format!("{indent}{next_marker}")))
}

/// `12. ` gives 12 and `. `.
fn split_number(marker: &str) -> (u64, &str) {
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    (marker[..digits].parse().unwrap_or(0), &marker[digits..])
}

/// Numbered items that follow line `from`, at the same level, and whose number should change to follow the previous
/// one: `(line, start, end, new number)`.
pub fn renumbered_items<S: AsRef<str>>(lines: &[S], from: usize) -> Vec<(usize, usize, usize, u64)> {
    let mut changes = vec![];
    let Some(first) = lines.get(from).map(AsRef::as_ref) else { return changes };
    let first_prefix = prefix(first);
    if first_prefix.kind != PrefixKind::Ordered {
        return changes;
    }
    let mut expected = split_number(&first[first_prefix.indent..]).0;
    for (i, line) in lines.iter().enumerate().skip(from + 1) {
        let line = line.as_ref();
        let item = prefix(line);
        if item.kind != PrefixKind::None && item.indent > first_prefix.indent {
            continue; // item of a nested list
        }
        if item.kind != PrefixKind::Ordered || item.indent < first_prefix.indent {
            break;
        }
        expected += 1;
        let (number, separator) = split_number(&line[item.indent..]);
        if number != expected {
            let digits = line.len() - item.indent - separator.len();
            changes.push((i, item.indent, item.indent + digits, expected));
        }
    }
    changes
}

/// Number of bytes to remove at the beginning of the line to go back one indentation step.
pub fn outdent_width(line: &str) -> usize {
    if line.starts_with('\t') { 1 } else { line.bytes().take(2).take_while(|byte| *byte == b' ').count() }
}

/// Is `line[start..end]` already surrounded by `marker`? Tells `*` from `**`.
pub fn is_wrapped(line: &str, start: usize, end: usize, marker: &str) -> bool {
    if marker == "*" || marker == "**" {
        let before = line[..start].bytes().rev().take_while(|byte| *byte == b'*').count();
        let after = line[end..].bytes().take_while(|byte| *byte == b'*').count();
        return if marker == "*" { before % 2 == 1 && after % 2 == 1 } else { before >= 2 && after >= 2 };
    }
    line[..start].ends_with(marker) && line[end..].starts_with(marker)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDE: Reveal = Reveal { inline: false, prefix: false };
    const INLINE: Reveal = Reveal { inline: true, prefix: false };
    const ALL: Reveal = Reveal { inline: true, prefix: true };

    /// Visible text with its style written as letters: `a[b]c` means that `b` is bold.
    fn styled(line: &str) -> String {
        let mut out = String::new();
        for span in parse_line(line, None, HIDE).spans.iter().filter(|span| !span.style.hidden) {
            let s = span.style;
            let letters: String = [
                (s.bold, 'b'),
                (s.italic, 'i'),
                (s.strikethrough, 's'),
                (s.underline, 'u'),
                (s.highlight, 'h'),
                (s.code, 'c'),
                (s.link, 'l'),
            ]
            .iter()
            .filter_map(|(on, letter)| on.then_some(*letter))
            .collect();
            let text = &line[span.start..span.end];
            out += &if letters.is_empty() { text.to_string() } else { format!("<{letters}:{text}>") };
        }
        out
    }

    #[test]
    fn spans_cover_the_line_exactly() {
        let samples = [
            "",
            "# T",
            "**a *b* c** ==h== ++u++ ~~s~~ `c`",
            "- [x] done",
            "1. one",
            "> quote",
            ">> two",
            "é**à**ü😀",
            "snake_case_name *oops",
            "** **",
            "***",
            "[a](http://x) [b]( [c](d",
            "---",
            "- [ ]",
            "  - a",
            "\t- b",
            "see https://ex.org/a, end",
            "\\*a\\*",
            "***a** b*",
            "``a`b``",
            "`",
            "[]()",
            "[a]()",
            "> > a",
            "\\",
            "_",
        ];
        let fence = CodeLine { is_fence: true, first: true, last: false, block: 1 };
        for line in samples {
            for (reveal, code) in
                [(HIDE, None), (INLINE, None), (ALL, None), (HIDE, Some(fence)), (INLINE, Some(fence))]
            {
                let mut position = 0;
                for span in parse_line(line, code, reveal).spans {
                    assert!(span.start == position && span.end > span.start, "{line:?}");
                    position = span.end;
                }
                assert_eq!(position, line.len(), "{line:?}");
            }
        }
    }

    #[test]
    fn nested_formats() {
        for (line, expected) in [
            ("a **b** c", "a <b:b> c"),
            ("***x***", "<bi:x>"),
            ("***a** b*", "<bi:a><i: b>"),
            ("***a* b**", "<bi:a><b: b>"),
            ("**a *b***", "<b:a ><bi:b>"),
            ("*a **b***", "<i:a ><bi:b>"),
            ("*a **b** c*", "<i:a ><bi:b><i: c>"),
            ("__a__ _b_", "<b:a> <i:b>"),
            ("==a **b**==", "<h:a ><bh:b>"),
            ("snake_case_name", "snake_case_name"),
            ("2 * 3 * 4", "2 * 3 * 4"),
            ("**not closed", "**not closed"),
            ("**** a", "**** a"),
        ] {
            assert_eq!(styled(line), expected, "{line}");
        }
    }

    #[test]
    fn code_and_escapes() {
        for (line, expected) in [
            ("`a **b**`", "<c:a **b**>"),
            ("**a `**` b**", "<b:a ><bc:**><b: b>"),
            ("``a`b``", "<c:a`b>"),
            ("\\*a\\* \\`b\\`", "*a* `b`"),
            ("C:\\Users\\me", "C:\\Users\\me"),
            ("*a\\*b*", "<i:a><i:*b>"),
        ] {
            assert_eq!(styled(line), expected, "{line}");
        }
    }

    #[test]
    fn links() {
        let links = |line: &str| -> Vec<(String, String)> {
            let parsed = parse_line(line, None, HIDE);
            parsed.links.iter().map(|link| (line[link.start..link.end].to_string(), link.url.clone())).collect()
        };
        let link = |text: &str, url: &str| (text.to_string(), url.to_string());
        assert_eq!(
            links("[site](https://a.org) and https://b.org."),
            [link("site", "https://a.org"), link("https://b.org", "https://b.org")]
        );
        let wiki = "https://en.wikipedia.org/wiki/Rust_(fungus)";
        assert_eq!(links(&format!("[r]({wiki}) ({wiki})")), [link("r", wiki), link(wiki, wiki)]);
        assert_eq!(links("[a](b.org \"title\")"), [link("a", "b.org")]);
        assert_eq!(links("[] [x] [y]() nothttps://a.org"), []);
    }

    #[test]
    fn hostile_lines_are_parsed_quickly() {
        let start = std::time::Instant::now();
        for pattern in ["*a ", "[", "[a](", "`` ` ", "**~~a ", "https://a((", "https://a))", "_a", "\\*"] {
            let line = pattern.repeat(200_000 / pattern.len());
            parse_line(&line, None, HIDE);
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn decorations() {
        let decoration = |line, reveal| parse_line(line, None, reveal).decoration;
        assert_eq!(decoration("- [ ] a", HIDE), Decoration::Checkbox { done: false });
        // The box stays on the line of the caret, and becomes text when the caret is inside it.
        assert_eq!(decoration("- [x] a", INLINE), Decoration::Checkbox { done: true });
        assert_eq!(decoration("- [ ] a", ALL), Decoration::None);
        assert_eq!(decoration("> c", HIDE), Decoration::Quote { depth: 1 });
        assert_eq!(decoration("---", HIDE), Decoration::Rule);
        assert_eq!(decoration("-*-", HIDE), Decoration::None);
        assert_eq!(parse_line("  - b", None, HIDE).indent_level, 2);
        assert_eq!(parse_line("## T", None, HIDE).heading, 2);
    }

    #[test]
    fn markers_are_shown_while_editing() {
        let has_hidden = |reveal| parse_line("a **b**", None, reveal).spans.iter().any(|span| span.style.hidden);
        assert!(has_hidden(HIDE) && !has_hidden(INLINE));
    }

    #[test]
    fn active_style() {
        let line = "a **bold** and *it*";
        assert!(!style_at(line, 0).bold && style_at(line, 2).bold && style_at(line, 5).bold);
        assert!(!style_at(line, 11).bold && style_at(line, line.len()).italic);
        assert_eq!(style_at("", 0), Style::default());
    }

    #[test]
    fn code_block_lines() {
        let places = code_blocks(&["a", "```", "x", "```", "```", "y"]);
        assert_eq!(places[0], None);
        assert!(places[1].unwrap().first && places[3].unwrap().last && !places[2].unwrap().is_fence);
        assert!(places[5].unwrap().last && places[5].unwrap().block == 2);
    }

    #[test]
    fn enter_continues_lists() {
        let enter = |line: &str| on_enter(line, line.len());
        let continues = |text: &str| Some(EnterAction::Continue(text.into()));
        let replaces = |text: &str| Some(EnterAction::ReplaceLine(text.into()));
        assert_eq!(enter("- a"), continues("- "));
        assert_eq!(enter("  - [x] done"), continues("  - [ ] "));
        assert_eq!(enter("9. one"), continues("10. "));
        assert_eq!(enter("> quote"), continues("> "));
        assert_eq!(enter("- "), replaces(""));
        assert_eq!(enter("    - "), replaces("  - "));
        assert_eq!(enter("\t1. "), replaces("1. "));
        assert_eq!(enter("text"), None);
        assert_eq!(on_enter("- a", 1), None);
    }

    #[test]
    fn numbered_items_follow_each_other() {
        let lines = ["1. a", "2. new", "   - nested", "2. b", "3. c", "text", "9. other"];
        assert_eq!(renumbered_items(&lines, 1), [(3, 0, 1, 3), (4, 0, 1, 4)]);
        assert_eq!(renumbered_items(&lines, 5), []);
        assert_eq!(renumbered_items(&["9. a", "9. b"], 0), [(1, 0, 1, 10)]);
    }

    #[test]
    fn wrap_detection() {
        assert!(is_wrapped("a **b** c", 4, 5, "**") && !is_wrapped("a **b** c", 4, 5, "*"));
        assert!(is_wrapped("***b***", 3, 4, "*") && is_wrapped("***b***", 3, 4, "**"));
        assert!(is_wrapped("x ==y==", 4, 5, "=="));
    }
}
