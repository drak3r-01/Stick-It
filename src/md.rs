//! Coloration markdown « en direct » : les marqueurs restent visibles mais atténués,
//! le texte est mis en forme. Aucune modification du texte, donc le curseur reste exact.
use eframe::egui::{text::{LayoutJob, TextFormat}, Color32, FontFamily, FontId, Stroke};

#[derive(Clone, Copy)]
pub struct Theme { pub text: Color32, pub size: f32 }

#[derive(Clone, Copy)]
struct St { bold: bool, italic: bool, strike: bool, under: bool, hl: bool, code: bool, dim: bool, scale: f32 }

const PLAIN: St = St { bold: false, italic: false, strike: false, under: false, hl: false, code: false, dim: false, scale: 1.0 };
const HL_BG: Color32 = Color32::from_rgb(255, 224, 70);

fn put(job: &mut LayoutJob, t: &Theme, s: &str, st: St) {
    if s.is_empty() { return; }
    let family = if st.code { FontFamily::Monospace } else if st.bold { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
    let color = if st.hl { Color32::from_rgb(40, 34, 10) } else if st.dim { t.text.gamma_multiply(0.38) } else { t.text };
    let line = |on| if on { Stroke::new(1.0, color) } else { Stroke::NONE };
    job.append(s, 0.0, TextFormat {
        font_id: FontId::new(t.size * st.scale, family),
        color,
        italics: st.italic,
        underline: line(st.under),
        strikethrough: line(st.strike),
        background: if st.hl { HL_BG } else if st.code { t.text.gamma_multiply(0.1) } else { Color32::TRANSPARENT },
        ..Default::default()
    });
}

const DELIMS: [&str; 7] = ["**", "~~", "==", "++", "`", "*", "_"];

/// Cherche un marqueur ouvrant en `i` avec son marqueur fermant ; renvoie (marqueur, début du contenu, fin du contenu).
fn opener<'a>(s: &'a str, i: usize) -> Option<(&'static str, usize, usize)> {
    let d = DELIMS.iter().find(|d| s[i..].starts_with(**d))?;
    let start = i + d.len();
    let rest = &s[start..];
    if rest.chars().next().is_none_or(char::is_whitespace) { return None; }
    if *d == "_" && s[..i].chars().next_back().is_some_and(char::is_alphanumeric) { return None; }
    let j = rest.find(d)?;
    if j == 0 || rest[..j].ends_with(char::is_whitespace) { return None; }
    Some((d, start, start + j))
}

fn inline(job: &mut LayoutJob, t: &Theme, s: &str, st: St) {
    let (mut i, mut plain) = (0, 0);
    while i < s.len() {
        if let Some((d, a, b)) = opener(s, i) {
            put(job, t, &s[plain..i], st);
            let mark = St { dim: true, ..st };
            put(job, t, d, mark);
            let inner = match d {
                "**" => St { bold: true, ..st },
                "*" | "_" => St { italic: true, ..st },
                "~~" => St { strike: true, ..st },
                "++" => St { under: true, ..st },
                "==" => St { hl: true, ..st },
                _ => St { code: true, ..st },
            };
            if d == "`" { put(job, t, &s[a..b], inner) } else { inline(job, t, &s[a..b], inner) }
            put(job, t, d, mark);
            i = b + d.len();
            plain = i;
        } else {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    put(job, t, &s[plain..], st);
}

fn line(job: &mut LayoutJob, t: &Theme, l: &str) {
    let trimmed = l.trim_start();
    let indent = &l[..l.len() - trimmed.len()];
    let dim = St { dim: true, ..PLAIN };
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let scale = [1.0, 1.7, 1.45, 1.25, 1.12, 1.05, 1.0][hashes];
        put(job, t, &trimmed[..hashes + 1], St { scale, ..dim });
        inline(job, t, &trimmed[hashes + 1..], St { bold: true, scale, ..PLAIN });
        return;
    }
    if let Some(rest) = trimmed.strip_prefix("> ") {
        put(job, t, "> ", dim);
        return inline(job, t, rest, St { italic: true, ..PLAIN });
    }
    if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-') {
        return put(job, t, l, dim);
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    let marker = if ["- ", "* ", "+ "].iter().any(|m| trimmed.starts_with(m)) { 2 }
        else if digits > 0 && trimmed[digits..].starts_with(". ") { digits + 2 } else { 0 };
    if marker > 0 {
        put(job, t, indent, PLAIN);
        put(job, t, &trimmed[..marker], St { bold: true, ..PLAIN });
        let rest = &trimmed[marker..];
        for (tag, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if let Some(r) = rest.strip_prefix(tag) {
                put(job, t, tag, dim);
                return inline(job, t, r, St { strike: done, dim: done, ..PLAIN });
            }
        }
        return inline(job, t, rest, PLAIN);
    }
    inline(job, t, l, PLAIN);
}

pub fn layout(text: &str, t: &Theme, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut fence = false;
    for (n, l) in text.split('\n').enumerate() {
        if n > 0 { put(&mut job, t, "\n", PLAIN); }
        if l.trim_start().starts_with("```") {
            fence = !fence;
            put(&mut job, t, l, St { code: true, dim: true, ..PLAIN });
        } else if fence {
            put(&mut job, t, l, St { code: true, ..PLAIN });
        } else {
            line(&mut job, t, l);
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_is_never_altered() {
        let t = Theme { text: Color32::BLACK, size: 14.0 };
        for s in ["", "# T\n**a *b* c** ==h== ++u++ ~~s~~ `c`", "- [x] fait\n1. un\n> cit", "snake_case_name *oops\n**", "é**à**ü\n```\n**x**\n```", "** **", "***"] {
            assert_eq!(layout(s, &t, 100.0).text, s, "{s:?}");
        }
    }
    #[test]
    fn unmatched_markers_stay_plain() {
        let t = Theme { text: Color32::BLACK, size: 14.0 };
        assert_eq!(layout("a * b", &t, 1.0).sections.len(), 1);
    }
}
