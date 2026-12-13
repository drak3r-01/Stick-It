//! Rendu markdown « en direct », façon Obsidian : les marqueurs sont masqués (police minuscule
//! et transparente) sauf sur la ligne où se trouve le curseur. Le texte du tampon n'est jamais
//! modifié, donc le curseur reste exact. Les puces, cases, barres de citation et fonds de code
//! sont dessinés par-dessus via les `Overlay`.
use eframe::egui::{text::{LayoutJob, TextFormat}, Color32, FontFamily, FontId, Stroke};

#[derive(Clone, Copy)]
pub struct Theme { pub text: Color32, pub size: f32 }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Bullet, Check(bool), Quote(usize), Rule, CodeLine }

/// Décoration à dessiner sur une plage de caractères `[start, end)` d'une ligne finissant en `line_end`.
pub struct Overlay { pub kind: Kind, pub start: usize, pub end: usize, pub line_end: usize }

#[derive(Clone, Copy)]
struct St { bold: bool, italic: bool, strike: bool, under: bool, hl: bool, code: bool, dim: bool, hide: bool, ghost: bool, link: bool, blk: bool, scale: f32 }

const PLAIN: St = St { bold: false, italic: false, strike: false, under: false, hl: false, code: false, dim: false, hide: false, ghost: false, link: false, blk: false, scale: 1.0 };
const HL_BG: Color32 = Color32::from_rgb(255, 224, 70);

struct B<'a> { job: LayoutJob, t: &'a Theme, hide: bool, ov: Vec<Overlay>, n: usize }

impl B<'_> {
    fn put(&mut self, s: &str, st: St) {
        if s.is_empty() { return; }
        self.n += s.chars().count();
        let t = self.t;
        let family = if st.code { FontFamily::Monospace } else if st.bold { FontFamily::Name("bold".into()) } else { FontFamily::Proportional };
        let link = if t.text.r() > 128 { Color32::from_rgb(140, 185, 255) } else { Color32::from_rgb(25, 85, 200) };
        let color = if st.ghost || st.hide { Color32::TRANSPARENT } else if st.hl { Color32::from_rgb(40, 34, 10) }
            else if st.link { link } else if st.dim { t.text.gamma_multiply(0.38) } else { t.text };
        let size = if st.hide { 0.5 } else { t.size * st.scale };
        let line = |on| if on && color != Color32::TRANSPARENT { Stroke::new(1.0, color) } else { Stroke::NONE };
        self.job.append(s, 0.0, TextFormat {
            font_id: FontId::new(size, family), color, italics: st.italic,
            underline: line(st.under || st.link), strikethrough: line(st.strike),
            background: if st.hl { HL_BG } else if st.code && !st.hide && !st.blk { t.text.gamma_multiply(0.1) } else { Color32::TRANSPARENT },
            ..Default::default()
        });
    }
    /// Marqueur markdown : masqué hors édition, atténué sur la ligne du curseur.
    fn mark(&mut self, s: &str, st: St) {
        self.put(s, if self.hide { St { hide: true, ..st } } else { St { dim: true, ..st } });
    }
    /// Zone réservée (largeur conservée) sur laquelle on dessine une décoration.
    fn ghost(&mut self, s: &str, kind: Kind) {
        let start = self.n;
        self.put(s, St { ghost: true, ..PLAIN });
        self.ov.push(Overlay { kind, start, end: self.n, line_end: 0 });
    }
}

const DELIMS: [&str; 7] = ["**", "~~", "==", "++", "`", "*", "_"];

/// Marqueur ouvrant en `i` : (marqueur, début du contenu, fin du contenu).
fn opener(s: &str, i: usize) -> Option<(&'static str, usize, usize)> {
    let d = DELIMS.iter().find(|d| s[i..].starts_with(**d))?;
    let start = i + d.len();
    let rest = &s[start..];
    if rest.chars().next().is_none_or(char::is_whitespace) { return None; }
    if *d == "_" && s[..i].chars().next_back().is_some_and(char::is_alphanumeric) { return None; }
    let j = rest.find(d)?;
    if j == 0 || rest[..j].ends_with(char::is_whitespace) { return None; }
    Some((d, start, start + j))
}

/// Lien `[texte](url)` en `i` : (fin du texte, fin de l'url).
fn link(s: &str, i: usize) -> Option<(usize, usize)> {
    if !s[i..].starts_with('[') { return None; }
    let a = s[i..].find("](")? + i;
    let b = s[a..].find(')')? + a;
    (a > i + 1 && b > a + 2 && !s[i + 1..a].contains('[')).then_some((a, b))
}

fn inline(b: &mut B, s: &str, st: St) {
    let (mut i, mut plain) = (0, 0);
    while i < s.len() {
        if let Some((a, e)) = link(s, i) {
            b.put(&s[plain..i], st);
            b.mark("[", st);
            inline(b, &s[i + 1..a], St { link: true, ..st });
            b.mark(&s[a..=e], st);
            i = e + 1;
            plain = i;
        } else if let Some((d, a, e)) = opener(s, i) {
            b.put(&s[plain..i], st);
            b.mark(d, st);
            let inner = match d {
                "**" => St { bold: true, ..st },
                "*" | "_" => St { italic: true, ..st },
                "~~" => St { strike: true, ..st },
                "++" => St { under: true, ..st },
                "==" => St { hl: true, ..st },
                _ => St { code: true, ..st },
            };
            if d == "`" { b.put(&s[a..e], inner) } else { inline(b, &s[a..e], inner) }
            b.mark(d, st);
            i = e + d.len();
            plain = i;
        } else {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    b.put(&s[plain..], st);
}

/// Préfixe de citation : (nombre de `>`, longueur en octets).
fn quote_prefix(s: &str) -> (usize, usize) {
    let (mut depth, mut len) = (0, 0);
    loop {
        let r = &s[len..];
        if r.starts_with("> ") { len += 2 } else if r == ">" { len += 1 } else { break }
        depth += 1;
    }
    (depth, len)
}

/// Marqueur de liste en début de `s` (déjà sans indentation) : longueur en octets, 0 si aucun.
fn list_marker(s: &str) -> usize {
    if ["- ", "* ", "+ "].iter().any(|m| s.starts_with(m)) { return 2; }
    let d = s.chars().take_while(char::is_ascii_digit).count();
    if d > 0 && s[d..].starts_with(". ") { d + 2 } else { 0 }
}

fn line(b: &mut B, l: &str) {
    let trimmed = l.trim_start();
    let indent = &l[..l.len() - trimmed.len()];
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let scale = [1.0, 1.7, 1.45, 1.25, 1.12, 1.05, 1.0][hashes];
        b.put(indent, PLAIN);
        b.mark(&trimmed[..hashes + 1], St { scale, ..PLAIN });
        return inline(b, &trimmed[hashes + 1..], St { bold: true, scale, ..PLAIN });
    }
    let (depth, qlen) = quote_prefix(trimmed);
    if depth > 0 {
        b.put(indent, PLAIN);
        if b.hide { b.ghost(&trimmed[..qlen], Kind::Quote(depth)) } else { b.mark(&trimmed[..qlen], PLAIN) }
        return inline(b, &trimmed[qlen..], St { italic: true, ..PLAIN });
    }
    if trimmed.len() >= 3 && (trimmed.chars().all(|c| c == '-') || trimmed.chars().all(|c| c == '*')) {
        if b.hide { return b.ghost(l, Kind::Rule) }
        return b.put(l, St { dim: true, ..PLAIN });
    }
    let m = list_marker(trimmed);
    if m > 0 {
        b.put(indent, PLAIN);
        let (marker, rest) = trimmed.split_at(m);
        let bullet = m == 2;
        let task = ["[ ] ", "[x] ", "[X] "].into_iter().find(|t| bullet && rest.starts_with(t));
        if let Some(tag) = task {
            let done = tag != "[ ] ";
            if b.hide {
                let start = b.n;
                b.put(marker, St { ghost: true, ..PLAIN });
                b.put(tag, St { ghost: true, ..PLAIN });
                b.ov.push(Overlay { kind: Kind::Check(done), start, end: b.n, line_end: 0 });
            } else {
                b.put(marker, St { bold: true, ..PLAIN });
                b.put(tag, St { dim: true, ..PLAIN });
            }
            return inline(b, &rest[tag.len()..], St { strike: done, dim: done, ..PLAIN });
        }
        if bullet && b.hide { b.ghost(marker, Kind::Bullet) } else { b.put(marker, St { bold: true, ..PLAIN }) }
        return inline(b, rest, PLAIN);
    }
    inline(b, l, PLAIN);
}

/// Pour chaque ligne : Some(numéro de bloc de code) si elle appartient à un bloc ```, avec son rôle (true = clôture).
fn fences(lines: &[&str]) -> Vec<Option<(usize, bool)>> {
    let (mut open, mut id) = (false, 0);
    lines.iter().map(|l| {
        let f = l.trim_start().starts_with("```");
        if f && !open { open = true; id += 1; Some((id, true)) }
        else if f { open = false; Some((id, true)) }
        else if open { Some((id, false)) } else { None }
    }).collect()
}

/// `cursor_line` : ligne en cours d'édition, dont les marqueurs restent visibles.
pub fn layout(text: &str, t: &Theme, wrap: f32, cursor_line: Option<usize>) -> (LayoutJob, Vec<Overlay>) {
    let mut b = B { job: LayoutJob::default(), t, hide: true, ov: vec![], n: 0 };
    b.job.wrap.max_width = wrap;
    let lines: Vec<&str> = text.split('\n').collect();
    let fz = fences(&lines);
    let cursor_block = cursor_line.and_then(|c| fz.get(c).copied().flatten()).map(|f| f.0);
    for (n, l) in lines.iter().enumerate() {
        if n > 0 { b.hide = false; b.put("\n", PLAIN); }
        let first_ov = b.ov.len();
        let start = b.n;
        match fz[n] {
            Some((id, fence)) => {
                let show = cursor_block == Some(id);
                if fence { b.put(l, if show { St { code: true, dim: true, blk: true, ..PLAIN } } else { St { ghost: true, code: true, blk: true, ..PLAIN } }) }
                else { b.put(l, St { code: true, blk: true, ..PLAIN }) }
                b.ov.push(Overlay { kind: Kind::CodeLine, start, end: b.n, line_end: 0 });
            }
            None => {
                b.hide = cursor_line != Some(n);
                line(&mut b, l);
            }
        }
        let end = b.n;
        for o in &mut b.ov[first_ov..] { o.line_end = end; }
    }
    (b.job, b.ov)
}

/// Appui sur Entrée : prolonge une liste, une case ou une citation (ou termine la liste si l'élément est vide).
/// Modifie `text` et renvoie la nouvelle position du curseur (en caractères).
pub fn continue_list(text: &mut String, caret: usize) -> Option<usize> {
    let bc = text.char_indices().nth(caret).map_or(text.len(), |(i, _)| i);
    let ls = text[..bc].rfind('\n').map_or(0, |i| i + 1);
    let head = &text[ls..bc];
    let trimmed = head.trim_start();
    let indent = &head[..head.len() - trimmed.len()];
    let (depth, qlen) = quote_prefix(trimmed);
    let body = &trimmed[qlen..];
    let m = list_marker(body);
    let task = body[m..].starts_with("[ ] ") || body[m..].starts_with("[x] ") || body[m..].starts_with("[X] ");
    let plen = qlen + m + if m == 2 && task { 4 } else { 0 };
    if depth == 0 && m == 0 { return None; }
    let content_empty = trimmed.len() == plen && text[bc..].lines().next().is_none_or(str::is_empty);
    if content_empty {
        text.replace_range(ls..bc, "");
        return Some(text[..ls].chars().count());
    }
    let marker = &body[..m];
    let next_marker = match marker.trim_end().trim_end_matches('.').parse::<usize>() {
        Ok(n) if m > 2 => format!("{}. ", n + 1),
        _ => marker.to_string(),
    };
    let next = format!("\n{indent}{}{}{}", &trimmed[..qlen], next_marker, if task { "[ ] " } else { "" });
    text.insert_str(bc, &next);
    Some(caret + next.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: Theme = Theme { text: Color32::BLACK, size: 14.0 };

    #[test]
    fn text_is_never_altered() {
        for s in ["", "# T\n**a *b* c** ==h== ++u++ ~~s~~ `c`", "- [x] fait\n1. un\n> cit\n>> deux", "snake_case_name *oops\n**", "é**à**ü\n```\n**x**\n```", "** **", "***", "[a](http://x) [b]( [c](d", "---\n***\n- [ ]", "```\nouvert"] {
            for cur in [None, Some(0), Some(1)] {
                assert_eq!(layout(s, &T, 100.0, cur).0.text, s, "{s:?}");
            }
        }
    }

    #[test]
    fn overlays() {
        let (_, ov) = layout("- [ ] a\n- b\n> c\n---\n```\nx\n```", &T, 1.0, None);
        let kinds: Vec<_> = ov.iter().map(|o| o.kind).collect();
        assert_eq!(kinds, [Kind::Check(false), Kind::Bullet, Kind::Quote(1), Kind::Rule, Kind::CodeLine, Kind::CodeLine, Kind::CodeLine]);
        assert_eq!((ov[0].start, ov[0].end), (0, 6));
        // ligne du curseur : tout reste visible, aucune décoration
        assert!(layout("- [ ] a", &T, 1.0, Some(0)).1.is_empty());
    }

    #[test]
    fn enter_continues_lists() {
        let go = |s: &str| { let mut t = s.to_string(); let c = continue_list(&mut t, s.chars().count()); (t, c) };
        assert_eq!(go("- a"), ("- a\n- ".into(), Some(6)));
        assert_eq!(go("  - [x] fait"), ("  - [x] fait\n  - [ ] ".into(), Some(21)));
        assert_eq!(go("9. un"), ("9. un\n10. ".into(), Some(10)));
        assert_eq!(go("> cit"), ("> cit\n> ".into(), Some(8)));
        assert_eq!(go("- "), ("".into(), Some(0)));
        assert_eq!(go("texte"), ("texte".into(), None));
    }
}
