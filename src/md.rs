//! Analyse markdown « en direct » façon Obsidian. Produit des plages de formatage (positions en unités UTF-16,
//! comme RichEdit) : les marqueurs sont masqués sauf sur la ligne du curseur. Le texte n'est jamais modifié.
//! Les puces, cases, barres de citation, filets et fonds de code sont décrits par des `Overlay` à dessiner.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Bullet, Check(bool), Quote(usize), Rule, CodeLine }

/// Décoration sur la plage `[start, end)` d'une ligne finissant en `line_end`.
pub struct Overlay { pub kind: Kind, pub start: usize, pub end: usize, pub line_end: usize }

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct St { pub bold: bool, pub italic: bool, pub strike: bool, pub under: bool, pub hl: bool, pub code: bool, pub dim: bool,
                pub hide: bool, pub ghost: bool, pub link: bool, pub blk: bool, pub scale: f32 }

pub const PLAIN: St = St { bold: false, italic: false, strike: false, under: false, hl: false, code: false, dim: false, hide: false, ghost: false, link: false, blk: false, scale: 1.0 };

pub struct Span { pub start: usize, pub end: usize, pub st: St }

/// Retrait de paragraphe (en niveaux de gouttière) pour les lignes décorées.
pub struct Indent { pub start: usize, pub end: usize, pub level: usize }

pub struct Layout { pub spans: Vec<Span>, pub overlays: Vec<Overlay>, pub indents: Vec<Indent> }

struct B { spans: Vec<Span>, hide: bool, ov: Vec<Overlay>, n: usize, level: usize }

impl B {
    fn put(&mut self, s: &str, st: St) {
        if s.is_empty() { return; }
        let len = s.encode_utf16().count();
        self.spans.push(Span { start: self.n, end: self.n + len, st });
        self.n += len;
    }
    /// Marqueur markdown : masqué hors édition, atténué sur la ligne du curseur.
    fn mark(&mut self, s: &str, st: St) {
        self.put(s, if self.hide { St { hide: true, ..st } } else { St { dim: true, ..st } });
    }
    /// Zone réservée (largeur conservée) sur laquelle on dessine une décoration.
    fn ghost(&mut self, s: &str, kind: Kind) {
        let start = self.n;
        self.put(s, St { hide: true, ..PLAIN });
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

/// Niveau d'imbrication d'après l'indentation (2 espaces ou 1 tabulation par niveau).
fn level_of(indent: &str) -> usize { indent.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum::<usize>() / 2 }

fn line(b: &mut B, l: &str) {
    let trimmed = l.trim_start();
    let indent = &l[..l.len() - trimmed.len()];
    let lvl = level_of(indent);
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let scale = [1.0, 1.7, 1.45, 1.25, 1.12, 1.05, 1.0][hashes];
        b.mark(indent, PLAIN);
        b.mark(&trimmed[..hashes + 1], St { scale, ..PLAIN });
        return inline(b, &trimmed[hashes + 1..], St { bold: true, scale, ..PLAIN });
    }
    let (depth, qlen) = quote_prefix(trimmed);
    if depth > 0 {
        b.mark(indent, PLAIN);
        if b.hide { b.level = depth; b.ghost(&trimmed[..qlen], Kind::Quote(depth)) } else { b.mark(&trimmed[..qlen], PLAIN) }
        return inline(b, &trimmed[qlen..], St { italic: true, ..PLAIN });
    }
    if trimmed.len() >= 3 && (trimmed.chars().all(|c| c == '-') || trimmed.chars().all(|c| c == '*')) {
        if b.hide { return b.ghost(l, Kind::Rule) }
        return b.put(l, St { dim: true, ..PLAIN });
    }
    let m = list_marker(trimmed);
    if m > 0 {
        b.mark(indent, PLAIN);
        let (marker, rest) = trimmed.split_at(m);
        let bullet = m == 2;
        let task = ["[ ] ", "[x] ", "[X] "].into_iter().find(|t| bullet && rest.starts_with(t));
        if let Some(tag) = task {
            let done = tag != "[ ] ";
            if b.hide {
                let start = b.n;
                b.level = lvl + 1;
                b.put(marker, St { hide: true, ..PLAIN });
                b.put(tag, St { hide: true, ..PLAIN });
                b.ov.push(Overlay { kind: Kind::Check(done), start, end: b.n, line_end: 0 });
            } else {
                b.put(marker, St { bold: true, ..PLAIN });
                b.put(tag, St { dim: true, ..PLAIN });
            }
            return inline(b, &rest[tag.len()..], St { strike: done, dim: done, ..PLAIN });
        }
        if bullet && b.hide { b.level = lvl + 1; b.ghost(marker, Kind::Bullet) }
        else { if b.hide { b.level = lvl; } b.put(marker, St { bold: true, ..PLAIN }) }
        return inline(b, rest, PLAIN);
    }
    inline(b, l, PLAIN);
}

/// Pour chaque ligne : Some((numéro de bloc, est une clôture)) si elle appartient à un bloc ```.
fn fences(lines: &[&str]) -> Vec<Option<(usize, bool)>> {
    let (mut open, mut id) = (false, 0);
    lines.iter().map(|l| {
        let f = l.trim_start().starts_with("```");
        if f && !open { open = true; id += 1; Some((id, true)) }
        else if f { open = false; Some((id, true)) }
        else if open { Some((id, false)) } else { None }
    }).collect()
}

/// `cursor_line` : paragraphe en cours d'édition, dont les marqueurs restent visibles.
pub fn layout(text: &str, cursor_line: Option<usize>) -> Layout {
    let mut b = B { spans: vec![], hide: true, ov: vec![], n: 0, level: 0 };
    let lines: Vec<&str> = text.split('\n').collect();
    let fz = fences(&lines);
    let cursor_block = cursor_line.and_then(|c| fz.get(c).copied().flatten()).map(|f| f.0);
    let mut indents = vec![];
    for (n, l) in lines.iter().enumerate() {
        if n > 0 { b.hide = false; b.put("\n", PLAIN); }
        let first_ov = b.ov.len();
        let start = b.n;
        b.level = 0;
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
                // Liste ordonnée / puce visible : retrait sans décoration.
                if b.level == 0 && b.hide {
                    let t = l.trim_start();
                    if list_marker(t) > 0 { b.level = level_of(&l[..l.len() - t.len()]) + 1; }
                }
            }
        }
        let end = b.n;
        for o in &mut b.ov[first_ov..] { o.line_end = end; }
        if b.level > 0 && b.hide { indents.push(Indent { start, end, level: b.level }); }
    }
    Layout { spans: b.spans, overlays: b.ov, indents }
}

/// Remplacement `[start, end)` (unités UTF-16) par `insert`.
#[derive(Debug, PartialEq)]
pub struct Edit { pub start: usize, pub end: usize, pub insert: String }

fn byte_of(s: &str, u16pos: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= u16pos { return i; }
        n += c.len_utf16();
    }
    s.len()
}
fn u16_of(s: &str, byte: usize) -> usize { s[..byte].encode_utf16().count() }

/// Appui sur Entrée : prolonge une liste, une case ou une citation (ou termine la liste si l'élément est vide).
/// Renvoie l'édition à appliquer ; le curseur doit être placé à `start + insert.len()` (en UTF-16).
pub fn continue_list(text: &str, caret: usize) -> Option<Edit> {
    let bc = byte_of(text, caret);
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
    let (start, end) = (u16_of(text, ls), caret);
    if trimmed.len() == plen && text[bc..].lines().next().is_none_or(str::is_empty) {
        return Some(Edit { start, end, insert: String::new() });
    }
    let marker = &body[..m];
    let next_marker = match marker.trim_end().trim_end_matches('.').parse::<usize>() {
        Ok(n) if m > 2 => format!("{}. ", n + 1),
        _ => marker.to_string(),
    };
    let insert = format!("\n{indent}{}{}{}", &trimmed[..qlen], next_marker, if task { "[ ] " } else { "" });
    Some(Edit { start: caret, end: caret, insert })
}

#[derive(Clone, Copy)]
pub enum Fmt { Wrap(&'static str), Prefix(&'static str), Block }

/// Mise en forme de la sélection `[a, b)` (UTF-16) : renvoie les éditions (de la fin vers le début) et la nouvelle sélection.
pub fn apply_fmt(text: &str, a: usize, b: usize, f: Fmt) -> (Vec<Edit>, (usize, usize)) {
    let (ba, bb) = (byte_of(text, a), byte_of(text, b));
    let ed = |start, end, s: &str| Edit { start, end, insert: s.to_string() };
    match f {
        Fmt::Wrap(m) => {
            let n = m.encode_utf16().count();
            if text[..ba].ends_with(m) && text[bb..].starts_with(m) {
                (vec![ed(b, b + n, ""), ed(a - n, a, "")], (a - n, b - n))
            } else {
                (vec![ed(b, b, m), ed(a, a, m)], (a + n, b + n))
            }
        }
        Fmt::Block => {
            let sel = &text[ba..bb];
            (vec![ed(a, b, &format!("```\n{sel}\n```"))], (a + 4, a + 4 + sel.encode_utf16().count()))
        }
        Fmt::Prefix(p) => {
            let ls_byte = text[..ba].rfind('\n').map_or(0, |i| i + 1);
            let ls = u16_of(text, ls_byte);
            let n = p.encode_utf16().count();
            if text[ls_byte..].starts_with(p) {
                (vec![ed(ls, ls + n, "")], (a.saturating_sub(n), b.saturating_sub(n)))
            } else {
                (vec![ed(ls, ls, p)], (a + n, b + n))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, edits: &[Edit]) -> String {
        let mut u: Vec<u16> = text.encode_utf16().collect();
        for e in edits { u.splice(e.start..e.end, e.insert.encode_utf16()); }
        String::from_utf16(&u).unwrap()
    }

    #[test]
    fn spans_cover_text_exactly() {
        for s in ["", "# T\n**a *b* c** ==h== ++u++ ~~s~~ `c`", "- [x] fait\n1. un\n> cit\n>> deux", "snake_case_name *oops\n**", "é**à**ü😀\n```\n**x**\n```", "** **", "***", "[a](http://x) [b]( [c](d", "---\n***\n- [ ]", "```\nouvert", "  - a\n\t- b"] {
            for cur in [None, Some(0), Some(1)] {
                let l = layout(s, cur);
                let mut pos = 0;
                for sp in &l.spans { assert_eq!(sp.start, pos, "{s:?}"); pos = sp.end; }
                assert_eq!(pos, s.encode_utf16().count(), "{s:?}");
            }
        }
    }

    #[test]
    fn overlays() {
        let l = layout("- [ ] a\n- b\n> c\n---\n```\nx\n```", None);
        let kinds: Vec<_> = l.overlays.iter().map(|o| o.kind).collect();
        assert_eq!(kinds, [Kind::Check(false), Kind::Bullet, Kind::Quote(1), Kind::Rule, Kind::CodeLine, Kind::CodeLine, Kind::CodeLine]);
        assert_eq!((l.overlays[0].start, l.overlays[0].end), (0, 6));
        assert_eq!(l.indents.iter().map(|i| i.level).collect::<Vec<_>>(), [1, 1, 1]);
        assert!(layout("- [ ] a", Some(0)).overlays.is_empty()); // ligne du curseur : tout reste visible
    }

    #[test]
    fn markers_hidden_only_off_cursor() {
        let hidden = |s: &str, cur| layout(s, cur).spans.iter().any(|sp| sp.st.hide);
        assert!(hidden("a **b**", None));
        assert!(!hidden("a **b**", Some(0)));
        assert!(layout("a **b**", None).spans.iter().any(|sp| sp.st.bold));
    }

    #[test]
    fn enter_continues_lists() {
        let go = |s: &str| continue_list(s, s.encode_utf16().count()).map(|e| apply(s, std::slice::from_ref(&e)));
        assert_eq!(go("- a").as_deref(), Some("- a\n- "));
        assert_eq!(go("  - [x] fait").as_deref(), Some("  - [x] fait\n  - [ ] "));
        assert_eq!(go("9. un").as_deref(), Some("9. un\n10. "));
        assert_eq!(go("> cit").as_deref(), Some("> cit\n> "));
        assert_eq!(go("a\n- ").as_deref(), Some("a\n"));
        assert_eq!(go("texte"), None);
    }

    #[test]
    fn formatting() {
        let run = |s: &str, a, b, f| { let (e, sel) = apply_fmt(s, a, b, f); (apply(s, &e), sel) };
        assert_eq!(run("a b c", 2, 3, Fmt::Wrap("**")), ("a **b** c".into(), (4, 5)));
        assert_eq!(run("a **b** c", 4, 5, Fmt::Wrap("**")), ("a b c".into(), (2, 3)));
        assert_eq!(run("a", 1, 1, Fmt::Wrap("==")), ("a====".into(), (3, 3)));
        assert_eq!(run("x\ny", 2, 3, Fmt::Prefix("- ")), ("x\n- y".into(), (4, 5)));
        assert_eq!(run("- y", 3, 3, Fmt::Prefix("- ")), ("y".into(), (1, 1)));
        assert_eq!(run("é😀", 1, 3, Fmt::Wrap("*")), ("é*😀*".into(), (2, 4)));
        assert_eq!(run("c", 0, 1, Fmt::Block), ("```\nc\n```".into(), (4, 5)));
    }
}
