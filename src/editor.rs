//! Tampon de texte de l'éditeur : lignes, curseur, sélection, annulation.
//! Toute modification passe par `replace`, qui enregistre de quoi l'annuler.
//! Les déplacements « visuels » (lignes affichées, haut/bas) sont faits par la vue, qui connaît la mise en page.
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub struct Pos { pub line: usize, pub col: usize }

impl Pos { pub fn new(line: usize, col: usize) -> Self { Pos { line, col } } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Typing, Backspace, Delete, Other }

#[derive(Clone, Debug)]
struct Step { at: Pos, removed: String, inserted: String }

#[derive(Clone, Debug)]
struct Group { steps: Vec<Step>, kind: Kind, sel_before: (Pos, Pos), sel_after: (Pos, Pos), at: Instant }

pub struct Doc {
    pub lines: Vec<String>,
    /// Identifiant de chaque ligne, renouvelé à chaque modification : la vue s'en sert comme clé de cache,
    /// sans relire le texte (une frappe ne coûte pas plus sur une note de 3 000 lignes que sur une de 3).
    pub ids: Vec<u64>,
    next_id: u64,
    pub caret: Pos,
    pub anchor: Pos,
    /// Incrémenté à chaque modification du texte.
    pub rev: u64,
    undo: Vec<Group>,
    redo: Vec<Group>,
    open: Option<Group>,
    sealed: bool,
}

const UNDO_MAX: usize = 500;

/// Fin du texte `t` inséré en `at`.
fn end_of(at: Pos, t: &str) -> Pos {
    match t.rfind('\n') {
        Some(i) => Pos::new(at.line + t.matches('\n').count(), t.len() - i - 1),
        None => Pos::new(at.line, at.col + t.len()),
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Class { Space, Word, Punct }
fn class(c: char) -> Class {
    if c.is_whitespace() { Class::Space } else if c.is_alphanumeric() || c == '_' { Class::Word } else { Class::Punct }
}

impl Doc {
    pub fn new(text: &str) -> Self {
        let lines: Vec<String> = text.split('\n').map(String::from).collect();
        let ids = (1..=lines.len() as u64).collect();
        let next_id = lines.len() as u64 + 1;
        Doc { lines, ids, next_id, caret: Pos::default(), anchor: Pos::default(), rev: 0, undo: vec![], redo: vec![], open: None, sealed: true }
    }

    pub fn text(&self) -> String { self.lines.join("\n") }
    pub fn has_sel(&self) -> bool { self.caret != self.anchor }
    pub fn sel(&self) -> (Pos, Pos) { (self.caret.min(self.anchor), self.caret.max(self.anchor)) }
    pub fn line(&self, i: usize) -> &str { &self.lines[i] }
    pub fn last(&self) -> Pos { let l = self.lines.len() - 1; Pos::new(l, self.lines[l].len()) }

    pub fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.lines.len() - 1);
        let l = &self.lines[line];
        let mut col = p.col.min(l.len());
        while !l.is_char_boundary(col) { col -= 1; }
        Pos::new(line, col)
    }

    pub fn slice(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line { return self.lines[a.line][a.col..b.col].to_string(); }
        let mut s = self.lines[a.line][a.col..].to_string();
        for l in &self.lines[a.line + 1..b.line] { s.push('\n'); s.push_str(l); }
        s.push('\n');
        s.push_str(&self.lines[b.line][..b.col]);
        s
    }
    pub fn selected(&self) -> String { let (a, b) = self.sel(); self.slice(a, b) }

    /// Place le curseur ; `extend` garde l'ancre (sélection).
    pub fn set_caret(&mut self, p: Pos, extend: bool) {
        self.caret = self.clamp(p);
        if !extend { self.anchor = self.caret; }
        self.sealed = true;
    }
    pub fn select(&mut self, a: Pos, b: Pos) { self.anchor = self.clamp(a); self.caret = self.clamp(b); self.sealed = true; }
    pub fn select_all(&mut self) { self.select(Pos::default(), self.last()); }

    /// Primitive unique de modification : remplace `[a, b)` par `t` et renvoie la fin du texte inséré.
    fn raw_replace(&mut self, a: Pos, b: Pos, t: &str) -> Pos {
        let tail = self.lines[b.line][b.col..].to_string();
        let mut parts = t.split('\n');
        let first = parts.next().unwrap_or("");
        let head = &mut self.lines[a.line];
        head.truncate(a.col);
        head.push_str(first);
        let mut new: Vec<String> = parts.map(String::from).collect();
        let end = end_of(a, t);
        match new.last_mut() { Some(l) => l.push_str(&tail), None => self.lines[a.line].push_str(&tail) }
        let first = self.next_id;
        self.next_id += new.len() as u64 + 1;
        self.ids[a.line] = first;
        self.ids.splice(a.line + 1..=b.line, first + 1..first + 1 + new.len() as u64);
        self.lines.splice(a.line + 1..=b.line, new.drain(..));
        self.rev += 1;
        end
    }

    /// Remplace `[a, b)` par `t` (annulable) ; le curseur se place après le texte inséré.
    pub fn replace(&mut self, a: Pos, b: Pos, t: &str, kind: Kind) -> Pos {
        let (a, b) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        let removed = self.slice(a, b);
        if removed.is_empty() && t.is_empty() { return a; }
        let before = (self.anchor, self.caret);
        let end = self.raw_replace(a, b, t);
        self.caret = end;
        self.anchor = end;
        self.record(Step { at: a, removed, inserted: t.to_string() }, kind, before);
        end
    }

    /// Remplace la sélection (frappe, collage).
    pub fn insert(&mut self, t: &str, kind: Kind) -> Pos {
        let (a, b) = self.sel();
        let kind = if a != b { Kind::Other } else { kind };
        self.replace(a, b, t, kind)
    }

    fn record(&mut self, s: Step, kind: Kind, before: (Pos, Pos)) {
        self.redo.clear();
        let after = (self.anchor, self.caret);
        if let Some(g) = &mut self.open {
            g.steps.push(s);
            g.sel_after = after;
            return;
        }
        let now = Instant::now();
        if let Some(g) = self.undo.last_mut().filter(|g| !self.sealed && g.kind == kind && kind != Kind::Other
            && now.duration_since(g.at) < Duration::from_millis(1500) && g.steps.len() == 1)
        {
            let p = &mut g.steps[0];
            let merged = match kind {
                // Frappe contiguë, sans saut de ligne ; une espace après un mot ferme le groupe.
                Kind::Typing => s.removed.is_empty() && p.removed.is_empty() && !s.inserted.contains('\n')
                    && end_of(p.at, &p.inserted) == s.at && !(p.inserted.ends_with(' ') && !s.inserted.starts_with(' ')),
                Kind::Backspace => s.inserted.is_empty() && p.inserted.is_empty() && end_of(s.at, &s.removed) == p.at,
                Kind::Delete => s.inserted.is_empty() && p.inserted.is_empty() && s.at == p.at,
                Kind::Other => false,
            };
            if merged {
                match kind {
                    Kind::Typing => p.inserted.push_str(&s.inserted),
                    Kind::Backspace => { p.removed.insert_str(0, &s.removed); p.at = s.at; }
                    _ => p.removed.push_str(&s.removed),
                }
                g.sel_after = after;
                g.at = now;
                self.sealed = false;
                return;
            }
        }
        self.undo.push(Group { steps: vec![s], kind, sel_before: before, sel_after: after, at: now });
        if self.undo.len() > UNDO_MAX { self.undo.remove(0); }
        self.sealed = false;
    }

    /// Regroupe plusieurs modifications en une seule étape d'annulation.
    pub fn group<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = (self.anchor, self.caret);
        self.open = Some(Group { steps: vec![], kind: Kind::Other, sel_before: before, sel_after: before, at: Instant::now() });
        let r = f(self);
        let g = self.open.take().unwrap();
        if !g.steps.is_empty() {
            self.undo.push(Group { sel_after: (self.anchor, self.caret), ..g });
            if self.undo.len() > UNDO_MAX { self.undo.remove(0); }
        }
        self.sealed = true;
        r
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn undo(&mut self) -> bool {
        let Some(g) = self.undo.pop() else { return false };
        for s in g.steps.iter().rev() { self.raw_replace(s.at, end_of(s.at, &s.inserted), &s.removed); }
        (self.anchor, self.caret) = g.sel_before;
        self.redo.push(g);
        self.sealed = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(g) = self.redo.pop() else { return false };
        for s in &g.steps { self.raw_replace(s.at, end_of(s.at, &s.removed), &s.inserted); }
        (self.anchor, self.caret) = g.sel_after;
        self.undo.push(g);
        self.sealed = true;
        true
    }

    // --- Déplacements logiques ---

    /// Caractère précédent, au sens de l'utilisateur : un emoji (même formé de plusieurs caractères) ou une lettre
    /// accentuée décomposée comptent pour un seul.
    pub fn prev_char(&self, p: Pos) -> Pos {
        if p.col > 0 {
            let l = &self.lines[p.line];
            Pos::new(p.line, l[..p.col].grapheme_indices(true).next_back().map_or(0, |(i, _)| i))
        } else if p.line > 0 { Pos::new(p.line - 1, self.lines[p.line - 1].len()) } else { p }
    }

    pub fn next_char(&self, p: Pos) -> Pos {
        let l = &self.lines[p.line];
        if p.col < l.len() { Pos::new(p.line, p.col + l[p.col..].graphemes(true).next().map_or(0, str::len)) }
        else if p.line + 1 < self.lines.len() { Pos::new(p.line + 1, 0) } else { p }
    }

    /// Déplace les lignes `a..=b` d'une ligne vers le haut (`dir < 0`) ou le bas, ou les duplique (`copy`) comme
    /// Alt+↑/↓ (Alt+Maj+↑/↓) dans VS Code. La sélection suit. Renvoie faux s'il n'y a rien à faire.
    pub fn move_lines(&mut self, a: usize, b: usize, dir: i32, copy: bool) -> bool {
        let (n, last) = (self.lines.len(), b);
        if !copy && (dir < 0 && a == 0 || dir > 0 && last + 1 >= n) { return false; }
        let (anchor, caret) = (self.anchor, self.caret);
        let block = self.lines[a..=b].join("\n");
        let mv = |p: Pos, d: i64| Pos::new((p.line as i64 + d) as usize, p.col);
        let end_b = Pos::new(b, self.lines[b].len());
        self.group(|d| {
            if copy {
                // Le double est inséré au-dessus (le curseur y reste) ou au-dessous (le curseur descend).
                if dir < 0 { d.replace(Pos::new(a, 0), Pos::new(a, 0), &format!("{block}\n"), Kind::Other); }
                else { d.replace(end_b, end_b, &format!("\n{block}"), Kind::Other); }
            } else if dir < 0 {
                let above = d.lines[a - 1].clone();
                d.replace(Pos::new(a - 1, 0), end_b, &format!("{block}\n{above}"), Kind::Other);
            } else {
                let below = d.lines[b + 1].clone();
                d.replace(Pos::new(a, 0), Pos::new(b + 1, d.lines[b + 1].len()), &format!("{below}\n{block}"), Kind::Other);
            }
        });
        let shift = if copy { if dir < 0 { 0 } else { (b - a + 1) as i64 } } else { dir.signum() as i64 };
        self.select(mv(anchor, shift), mv(caret, shift));
        true
    }

    /// Début du mot suivant (convention Windows : Ctrl+→).
    pub fn next_word(&self, mut p: Pos) -> Pos {
        let l = &self.lines[p.line];
        let Some(c) = l[p.col..].chars().next() else { return self.next_char(p) };
        let k = class(c);
        let skip = |p: &mut Pos, k: Class| while let Some(c) = l[p.col..].chars().next() { if class(c) != k { break; } p.col += c.len_utf8(); };
        if k != Class::Space { skip(&mut p, k); }
        skip(&mut p, Class::Space);
        p
    }

    /// Début du mot précédent (Ctrl+←).
    pub fn prev_word(&self, mut p: Pos) -> Pos {
        if p.col == 0 { return self.prev_char(p); }
        let l = &self.lines[p.line];
        let back = |p: &mut Pos, k: Class| while let Some(c) = l[..p.col].chars().next_back() { if class(c) != k { break; } p.col -= c.len_utf8(); };
        back(&mut p, Class::Space);
        if let Some(c) = l[..p.col].chars().next_back() { back(&mut p, class(c)); }
        p
    }

    /// Mot (ou suite d'espaces, ou de ponctuation) qui contient `p` : double-clic.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let l = &self.lines[p.line];
        let k = match l[p.col..].chars().next().or_else(|| l[..p.col].chars().next_back()) { Some(c) => class(c), None => return (p, p) };
        let mut a = p.col;
        while let Some(c) = l[..a].chars().next_back() { if class(c) != k { break; } a -= c.len_utf8(); }
        let mut b = p.col;
        while let Some(c) = l[b..].chars().next() { if class(c) != k { break; } b += c.len_utf8(); }
        (Pos::new(p.line, a), Pos::new(p.line, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_and_undo_roundtrip() {
        let mut d = Doc::new("ab\ncd");
        d.set_caret(Pos::new(0, 1), false);
        d.insert("X\nY", Kind::Other);
        assert_eq!(d.text(), "aX\nYb\ncd");
        assert_eq!(d.caret, Pos::new(1, 1));
        d.replace(Pos::new(0, 1), Pos::new(2, 1), "", Kind::Other);
        assert_eq!(d.text(), "ad");
        assert!(d.undo() && d.undo());
        assert_eq!(d.text(), "ab\ncd");
        assert!(d.redo());
        assert_eq!(d.text(), "aX\nYb\ncd");
    }

    #[test]
    fn typing_coalesces_by_word() {
        let mut d = Doc::new("");
        for c in ["s", "a", "l", "u", "t", " ", "t", "o", "i"] { d.insert(c, Kind::Typing); }
        assert_eq!(d.text(), "salut toi");
        d.undo();
        assert_eq!(d.text(), "salut ");
        d.undo();
        assert_eq!(d.text(), "");
    }

    #[test]
    fn backspace_coalesces() {
        let mut d = Doc::new("abcd");
        d.set_caret(Pos::new(0, 4), false);
        for _ in 0..3 { let p = d.prev_char(d.caret); d.replace(p, d.caret, "", Kind::Backspace); }
        assert_eq!(d.text(), "a");
        d.undo();
        assert_eq!(d.text(), "abcd");
    }

    #[test]
    fn utf8_moves_and_words() {
        let d = Doc::new("é😀 mot-clé\nx");
        assert_eq!(d.next_char(Pos::new(0, 0)), Pos::new(0, 2));
        assert_eq!(d.next_char(Pos::new(0, 2)), Pos::new(0, 6));
        assert_eq!(d.prev_char(Pos::new(1, 0)), Pos::new(0, 15));
        assert_eq!(d.word_at(Pos::new(0, 8)), (Pos::new(0, 7), Pos::new(0, 10)));
        assert_eq!(d.next_word(Pos::new(0, 7)), Pos::new(0, 10));
        assert_eq!(d.prev_word(Pos::new(0, 15)), Pos::new(0, 11));
        assert_eq!(d.next_word(Pos::new(0, 15)), Pos::new(1, 0));
        assert_eq!(d.prev_word(Pos::new(0, 7)), Pos::new(0, 2));
        assert_eq!(d.clamp(Pos::new(0, 1)), Pos::new(0, 0));
    }

    #[test]
    fn grapheme_moves() {
        // Teinte de peau, drapeau, famille et lettre décomposée : un seul « caractère » chacun.
        let d = Doc::new("a👍🏽🇫🇷👨\u{200D}👩\u{200D}👧e\u{301}b");
        let mut p = Pos::new(0, 0);
        let mut cols = vec![];
        for _ in 0..6 { p = d.next_char(p); cols.push(p.col); }
        assert_eq!(cols, [1, 9, 17, 35, 38, 39]);
        assert_eq!(d.prev_char(Pos::new(0, 17)), Pos::new(0, 9));
        assert_eq!(d.prev_char(Pos::new(0, 38)), Pos::new(0, 35));
    }

    #[test]
    fn move_lines_like_vscode() {
        let mut d = Doc::new("a\nb\nc\nd");
        d.select(Pos::new(1, 1), Pos::new(2, 0));
        assert!(d.move_lines(1, 2, -1, false));
        assert_eq!(d.text(), "b\nc\na\nd");
        assert_eq!(d.sel(), (Pos::new(0, 1), Pos::new(1, 0)));
        assert!(!d.move_lines(0, 1, -1, false));
        assert!(d.move_lines(0, 1, 1, false));
        assert_eq!(d.text(), "a\nb\nc\nd");
        assert!(d.undo());
        assert_eq!(d.text(), "b\nc\na\nd");
        assert!(d.move_lines(3, 3, 1, false) == false);
        d.set_caret(Pos::new(3, 1), false);
        assert!(d.move_lines(3, 3, -1, true));
        assert_eq!(d.text(), "b\nc\na\nd\nd");
        assert_eq!(d.caret, Pos::new(3, 1));
    }

    #[test]
    fn line_ids_follow_edits() {
        let mut d = Doc::new("a\nb\nc");
        let before = d.ids.clone();
        d.set_caret(Pos::new(1, 1), false);
        d.insert("x\ny", Kind::Other);
        assert_eq!(d.ids.len(), d.lines.len());
        // Lignes intactes : même identifiant ; lignes touchées ou créées : identifiants nouveaux et uniques.
        assert_eq!((d.ids[0], d.ids[3]), (before[0], before[2]));
        assert!(!before.contains(&d.ids[1]) && !before.contains(&d.ids[2]) && d.ids[1] != d.ids[2]);
        d.undo();
        assert_eq!((d.text(), d.ids.len()), ("a\nb\nc".to_string(), 3));
        assert!(d.move_lines(0, 0, 1, false));
        let mut u = d.ids.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), 3);
    }

    #[test]
    fn grouped_edits_undo_once() {
        let mut d = Doc::new("a b");
        d.group(|d| { d.replace(Pos::new(0, 3), Pos::new(0, 3), "**", Kind::Other); d.replace(Pos::new(0, 2), Pos::new(0, 2), "**", Kind::Other); });
        assert_eq!(d.text(), "a **b**");
        d.undo();
        assert_eq!(d.text(), "a b");
    }
}
