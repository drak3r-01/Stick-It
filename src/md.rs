//! Markdown « en direct » façon Obsidian, analysé ligne par ligne (positions en octets).
//! Le texte n'est jamais modifié : on produit des plages de style qui couvrent exactement la ligne,
//! et les marqueurs sont masqués (largeur nulle) sauf sur les lignes révélées (celles du curseur).

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Deco { None, Bullet, Check(bool), Quote(usize), Rule, Code { first: bool, last: bool } }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct St {
    pub bold: bool, pub italic: bool, pub strike: bool, pub under: bool, pub hl: bool, pub code: bool,
    /// Couleur secondaire (marqueurs révélés, tâches faites, citations, numéros).
    pub dim: bool,
    /// Largeur nulle : marqueur masqué.
    pub hide: bool,
    pub link: bool,
    /// Ligne d'un bloc de code.
    pub blk: bool,
}

pub const PLAIN: St = St { bold: false, italic: false, strike: false, under: false, hl: false, code: false, dim: false, hide: false, link: false, blk: false };

#[derive(Clone, Debug, PartialEq)]
pub struct Span { pub start: usize, pub end: usize, pub st: St }

/// Lien : plage du texte affiché et adresse.
#[derive(Clone, Debug, PartialEq)]
pub struct Link { pub start: usize, pub end: usize, pub url: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub spans: Vec<Span>,
    pub deco: Deco,
    /// Retrait en niveaux de gouttière (listes, citations).
    pub level: usize,
    /// Niveau de titre (0 : pas un titre).
    pub heading: u8,
    pub links: Vec<Link>,
    /// Octet où commencent les lignes affichées suivantes (retrait suspendu des listes), 0 si aucun.
    pub hang: usize,
}

/// Ligne d'un bloc ``` : `fence` pour les lignes de clôture, `first`/`last` pour l'arrondi du fond.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Code { pub fence: bool, pub first: bool, pub last: bool, pub block: usize }

struct B<'a> { s: &'a str, spans: Vec<Span>, links: Vec<Link>, n: usize, reveal: bool }

impl B<'_> {
    fn put(&mut self, len: usize, st: St) {
        if len == 0 { return; }
        match self.spans.last_mut() {
            Some(l) if l.st == st => l.end += len,
            _ => self.spans.push(Span { start: self.n, end: self.n + len, st }),
        }
        self.n += len;
    }
    /// Marqueur markdown : masqué hors édition, atténué sur une ligne révélée.
    fn mark(&mut self, len: usize, st: St) {
        let st = if self.reveal { St { dim: true, hl: false, ..st } } else { St { hide: true, ..st } };
        self.put(len, st);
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
    if *d == "_" && rest[j + 1..].chars().next().is_some_and(char::is_alphanumeric) { return None; }
    Some((d, start, start + j))
}

/// Lien `[texte](url)` en `i` : (fin du texte, fin de l'url).
fn link(s: &str, i: usize) -> Option<(usize, usize)> {
    if !s[i..].starts_with('[') { return None; }
    let a = s[i..].find("](")? + i;
    let b = s[a..].find(')')? + a;
    (a > i + 1 && b > a + 2 && !s[i + 1..a].contains('[')).then_some((a, b))
}

/// Adresse nue `https://…` en `i` : fin de l'adresse.
fn bare_url(s: &str, i: usize) -> Option<usize> {
    let r = &s[i..];
    if !(r.starts_with("https://") || r.starts_with("http://")) { return None; }
    if s[..i].chars().next_back().is_some_and(|c| !c.is_whitespace() && c != '(') { return None; }
    let mut end = r.find(char::is_whitespace).map_or(s.len(), |e| i + e);
    while end > i && s[..end].ends_with(['.', ',', ';', ':', ')', '!', '?']) { end -= 1; }
    (end > i + 8).then_some(end)
}

fn inline(b: &mut B, from: usize, to: usize, st: St) {
    let src: &str = b.s;
    let s = &src[..to];
    let (mut i, mut plain) = (from, from);
    while i < to {
        if let Some((a, e)) = link(s, i) {
            b.put(i - plain, st);
            b.mark(1, st);
            let t0 = b.n;
            inline(b, i + 1, a, St { link: true, ..st });
            b.links.push(Link { start: t0, end: b.n, url: s[a + 2..e].trim().to_string() });
            b.mark(e + 1 - a, st);
            i = e + 1;
            plain = i;
        } else if let Some(e) = (!st.code).then(|| bare_url(s, i)).flatten() {
            b.put(i - plain, st);
            b.links.push(Link { start: i, end: e, url: s[i..e].to_string() });
            b.put(e - i, St { link: true, ..st });
            i = e;
            plain = i;
        } else if let Some((d, a, e)) = opener(s, i) {
            b.put(i - plain, st);
            b.mark(d.len(), st);
            let inner = match d {
                "**" => St { bold: true, ..st },
                "*" | "_" => St { italic: true, ..st },
                "~~" => St { strike: true, ..st },
                "++" => St { under: true, ..st },
                "==" => St { hl: true, ..st },
                _ => St { code: true, ..st },
            };
            if d == "`" { b.put(e - a, inner) } else { inline(b, a, e, inner) }
            b.mark(d.len(), st);
            i = e + d.len();
            plain = i;
        } else {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    b.put(to - plain, st);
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

/// Marqueur de liste en début de `s` (sans indentation) : longueur en octets, 0 si aucun.
fn list_marker(s: &str) -> usize {
    if ["- ", "* ", "+ "].iter().any(|m| s.starts_with(m)) { return 2; }
    let d = s.bytes().take_while(u8::is_ascii_digit).count();
    if d > 0 && d < 10 && (s[d..].starts_with(". ") || s[d..].starts_with(") ")) { d + 2 } else { 0 }
}

/// Niveau d'imbrication d'après l'indentation (2 espaces ou 1 tabulation par niveau).
fn level_of(indent: &str) -> usize { indent.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum::<usize>() / 2 }

const TASKS: [&str; 3] = ["[ ] ", "[x] ", "[X] "];

/// Structure de début de ligne, indépendante de l'affichage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Prefix {
    pub indent: usize,
    /// Fin du préfixe remplacé par une décoration (puce, case, citation), en octets ; 0 si aucun.
    pub end: usize,
    pub kind: PrefixKind,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PrefixKind { None, Bullet, Ordered, Task(bool), Quote(usize), Heading(u8) }

pub fn prefix(l: &str) -> Prefix {
    let t = l.trim_start_matches([' ', '\t']);
    let indent = l.len() - t.len();
    let hashes = t.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
        return Prefix { indent, end: indent + hashes + 1, kind: PrefixKind::Heading(hashes as u8) };
    }
    let (depth, q) = quote_prefix(t);
    if depth > 0 { return Prefix { indent, end: indent + q, kind: PrefixKind::Quote(depth) }; }
    let m = list_marker(t);
    if m == 2 {
        if let Some(tag) = TASKS.iter().find(|x| t[2..].starts_with(**x)) {
            return Prefix { indent, end: indent + 2 + tag.len(), kind: PrefixKind::Task(*tag != "[ ] ") };
        }
        return Prefix { indent, end: indent + 2, kind: PrefixKind::Bullet };
    }
    if m > 0 { return Prefix { indent, end: indent + m, kind: PrefixKind::Ordered }; }
    Prefix { indent, end: 0, kind: PrefixKind::None }
}

fn is_rule(t: &str) -> bool {
    let t = t.trim_end();
    t.len() >= 3 && (t.bytes().all(|c| c == b'-') || t.bytes().all(|c| c == b'*') || t.bytes().all(|c| c == b'_'))
}

/// Analyse une ligne. `reveal` : marqueurs en ligne visibles ; `reveal_prefix` : puce/case/citation en texte brut.
pub fn parse(l: &str, code: Option<Code>, reveal: bool, reveal_prefix: bool) -> Line {
    let mut b = B { s: l, spans: vec![], links: vec![], n: 0, reveal };
    let mut out = Line { spans: vec![], deco: Deco::None, level: 0, heading: 0, links: vec![], hang: 0 };
    if let Some(c) = code {
        let st = St { code: true, blk: true, ..PLAIN };
        if c.fence && !reveal { b.put(l.len(), St { hide: true, ..st }) } else { b.put(l.len(), St { dim: c.fence, ..st }) }
        out.deco = Deco::Code { first: c.first, last: c.last };
        out.spans = b.spans;
        return out;
    }
    let p = prefix(l);
    let lvl = level_of(&l[..p.indent]);
    if p.kind == PrefixKind::None && is_rule(l.trim_start()) {
        if reveal { b.put(l.len(), St { dim: true, ..PLAIN }) } else { b.put(l.len(), St { hide: true, ..PLAIN }); out.deco = Deco::Rule; }
        out.spans = b.spans;
        return out;
    }
    let deco = !reveal_prefix;
    let body = match p.kind {
        PrefixKind::Heading(h) => {
            out.heading = h;
            b.mark(p.end, PLAIN);
            St { bold: true, ..PLAIN }
        }
        PrefixKind::Quote(d) => {
            if deco { b.put(p.end, St { hide: true, ..PLAIN }); out.deco = Deco::Quote(d); out.level = d; }
            else { b.put(p.end, St { dim: true, ..PLAIN }); }
            St { dim: true, ..PLAIN }
        }
        PrefixKind::Task(done) => {
            if deco { b.put(p.end, St { hide: true, ..PLAIN }); out.deco = Deco::Check(done); out.level = lvl + 1; }
            else { b.put(p.indent, PLAIN); b.put(p.end - p.indent, St { dim: true, ..PLAIN }); out.level = lvl; }
            St { dim: done, strike: done, ..PLAIN }
        }
        PrefixKind::Bullet => {
            if deco { b.put(p.end, St { hide: true, ..PLAIN }); out.deco = Deco::Bullet; out.level = lvl + 1; }
            else { b.put(p.indent, PLAIN); b.put(p.end - p.indent, St { dim: true, ..PLAIN }); out.level = lvl; }
            PLAIN
        }
        PrefixKind::Ordered => {
            if deco { b.put(p.indent, St { hide: true, ..PLAIN }); out.level = lvl; } else { b.put(p.indent, PLAIN); }
            b.put(p.end - p.indent, St { dim: true, ..PLAIN });
            PLAIN
        }
        PrefixKind::None => PLAIN,
    };
    if matches!(p.kind, PrefixKind::Ordered) || (!deco && matches!(p.kind, PrefixKind::Bullet | PrefixKind::Task(_) | PrefixKind::Quote(_))) { out.hang = p.end; }
    inline(&mut b, p.end, l.len(), body);
    out.spans = b.spans;
    out.links = b.links;
    out
}

/// Pour chaque ligne : `Some(Code)` si elle appartient à un bloc ```.
pub fn fences<S: AsRef<str>>(lines: &[S]) -> Vec<Option<Code>> {
    let mut out: Vec<Option<Code>> = Vec::with_capacity(lines.len());
    let (mut open, mut id) = (false, 0);
    for l in lines {
        let f = l.as_ref().trim_start().starts_with("```");
        let c = if f && !open { open = true; id += 1; Some(Code { fence: true, first: true, last: false, block: id }) }
            else if f { open = false; Some(Code { fence: true, first: false, last: true, block: id }) }
            else if open { Some(Code { fence: false, first: false, last: false, block: id }) } else { None };
        out.push(c);
    }
    if open { if let Some(Some(c)) = out.last_mut() { c.last = true; } }
    out
}

/// Appui sur Entrée en `caret` (octets) dans la ligne `l`.
#[derive(Debug, PartialEq)]
pub enum Enter {
    /// Insérer un saut de ligne suivi de ce préfixe.
    Continue(String),
    /// Élément vide : remplacer la ligne par ce texte (désindenter ou sortir de la liste).
    Replace(String),
}

pub fn enter(l: &str, caret: usize) -> Option<Enter> {
    let p = prefix(l);
    let indent = &l[..p.indent];
    let marker = &l[p.indent..p.end];
    match p.kind {
        PrefixKind::None | PrefixKind::Heading(_) => return None,
        _ if caret < p.end => return None,
        _ => {}
    }
    if l[p.end..].trim().is_empty() {
        // Élément vide : on remonte d'un niveau, ou on sort de la liste.
        return Some(Enter::Replace(if p.indent > 0 && !matches!(p.kind, PrefixKind::Quote(_)) {
            format!("{}{}", outdent_str(indent), marker)
        } else { String::new() }));
    }
    let next = match p.kind {
        PrefixKind::Task(_) => format!("{}[ ] ", &marker[..2]),
        PrefixKind::Ordered => {
            let d = marker.bytes().take_while(u8::is_ascii_digit).count();
            format!("{}{}", marker[..d].parse::<u64>().unwrap_or(0) + 1, &marker[d..])
        }
        _ => marker.to_string(),
    };
    Some(Enter::Continue(format!("{indent}{next}")))
}

fn outdent_str(indent: &str) -> &str {
    if let Some(r) = indent.strip_suffix('\t') { return r; }
    let n = indent.bytes().rev().take(2).take_while(|c| *c == b' ').count();
    &indent[..indent.len() - n]
}

/// Nombre d'octets à retirer en tête de ligne pour désindenter (0 si aucun).
pub fn outdent_len(l: &str) -> usize {
    if l.starts_with('\t') { 1 } else { l.bytes().take(2).take_while(|c| *c == b' ').count() }
}

/// La ligne est un élément de liste ou de citation (Tab indente plutôt que d'insérer une tabulation).
pub fn is_list(l: &str) -> bool { matches!(prefix(l).kind, PrefixKind::Bullet | PrefixKind::Ordered | PrefixKind::Task(_)) }

/// Le marqueur `m` entoure-t-il déjà `[a, b)` ? Gère `*` vs `**` (gras-italique `***`).
pub fn wrapped(l: &str, a: usize, b: usize, m: &str) -> bool {
    if m == "*" || m == "**" {
        let before = l[..a].bytes().rev().take_while(|c| *c == b'*').count();
        let after = l[b..].bytes().take_while(|c| *c == b'*').count();
        return if m == "*" { before % 2 == 1 && after % 2 == 1 } else { before >= 2 && after >= 2 };
    }
    l[..a].ends_with(m) && l[b..].starts_with(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covers(l: &str, line: &Line) {
        let mut pos = 0;
        for sp in &line.spans { assert_eq!(sp.start, pos, "{l:?}"); assert!(sp.end > sp.start); pos = sp.end; }
        assert_eq!(pos, l.len(), "{l:?}");
    }

    #[test]
    fn spans_cover_line_exactly() {
        for l in ["", "# T", "**a *b* c** ==h== ++u++ ~~s~~ `c`", "- [x] fait", "1. un", "> cit", ">> deux", "snake_case_name *oops",
                  "é**à**ü😀", "** **", "***", "[a](http://x) [b]( [c](d", "---", "- [ ]", "  - a", "\t- b", "voir https://ex.fr/a, fin"] {
            for (r, rp) in [(false, false), (true, false), (true, true)] {
                covers(l, &parse(l, None, r, rp));
            }
            covers(l, &parse(l, Some(Code { fence: true, first: true, last: false, block: 1 }), false, false));
        }
    }

    #[test]
    fn decorations() {
        assert_eq!(parse("- [ ] a", None, false, false).deco, Deco::Check(false));
        assert_eq!(parse("- [x] a", None, true, false).deco, Deco::Check(true)); // case gardée sur la ligne du curseur
        assert_eq!(parse("- [ ] a", None, true, true).deco, Deco::None); // curseur dans le préfixe : texte brut
        assert_eq!(parse("  - b", None, false, false).level, 2);
        assert_eq!(parse("> c", None, false, false).deco, Deco::Quote(1));
        assert_eq!(parse("---", None, false, false).deco, Deco::Rule);
        assert_eq!(parse("## T", None, false, false).heading, 2);
    }

    #[test]
    fn markers_hidden_only_off_cursor() {
        let hidden = |s: &str, r| parse(s, None, r, false).spans.iter().any(|sp| sp.st.hide);
        assert!(hidden("a **b**", false));
        assert!(!hidden("a **b**", true));
        assert!(parse("a **b**", None, false, false).spans.iter().any(|sp| sp.st.bold));
        assert!(!parse("snake_case_x", None, false, false).spans.iter().any(|sp| sp.st.italic));
    }

    #[test]
    fn links() {
        let l = parse("[site](https://a.fr) et https://b.fr.", None, false, false);
        assert_eq!(l.links.iter().map(|k| (k.start, k.end, k.url.as_str())).collect::<Vec<_>>(), [(1, 5, "https://a.fr"), (24, 36, "https://b.fr")]);
    }

    #[test]
    fn fences_mark_blocks() {
        let f = fences(&["a", "```", "x", "```", "```", "y"]);
        assert_eq!(f[0], None);
        assert!(f[1].unwrap().first && f[3].unwrap().last && !f[2].unwrap().fence);
        assert!(f[5].unwrap().last); // bloc non fermé
    }

    #[test]
    fn enter_continues_lists() {
        let go = |s: &str| enter(s, s.len());
        assert_eq!(go("- a"), Some(Enter::Continue("- ".into())));
        assert_eq!(go("  - [x] fait"), Some(Enter::Continue("  - [ ] ".into())));
        assert_eq!(go("9. un"), Some(Enter::Continue("10. ".into())));
        assert_eq!(go("> cit"), Some(Enter::Continue("> ".into())));
        assert_eq!(go("- "), Some(Enter::Replace(String::new())));
        assert_eq!(go("    - "), Some(Enter::Replace("  - ".into())));
        assert_eq!(go("texte"), None);
        assert_eq!(enter("- a", 1), None);
    }

    #[test]
    fn wrap_detection() {
        assert!(wrapped("a **b** c", 4, 5, "**"));
        assert!(!wrapped("a **b** c", 4, 5, "*"));
        assert!(wrapped("***b***", 3, 4, "*") && wrapped("***b***", 3, 4, "**"));
        assert!(wrapped("x ==y==", 4, 5, "=="));
    }
}
