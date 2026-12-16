//! Mise en page et rendu du texte des notes, sur le processeur.
//! Chaque ligne est mise en page une fois (le résultat est mis en cache par la vue), puis seules les
//! lignes visibles sont dessinées dans l'image de la fenêtre. Les glyphes rastérisés sont aussi en cache.
use crate::md::{self, Deco, St};
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::collections::HashMap;

static FACES: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.otf"),
    include_bytes!("../assets/fonts/Inter-Bold.otf"),
    include_bytes!("../assets/fonts/Inter-Italic.otf"),
    include_bytes!("../assets/fonts/Inter-BoldItalic.otf"),
    include_bytes!("../assets/fonts/Mono-Regular.ttf"),
];
const MONO: u8 = 4;

pub type Rgb = [u8; 3];

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GKey { face: u8, id: u16, size: u32, sub: u8 }

struct Bmp { left: i32, top: i32, w: usize, h: usize, cov: Vec<u8> }

pub struct Fonts {
    faces: Vec<FontRef<'static>>,
    cache: HashMap<GKey, Bmp>,
    /// Courbe de contraste appliquée à la couverture (texte un peu plus net et plus noir).
    lut: [u8; 256],
}

/// Échelle ab_glyph pour une taille « em » en pixels (comme CSS).
fn sc(f: &FontRef, em: f32) -> PxScale { PxScale::from(em * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0)) }

impl Fonts {
    pub fn load() -> Self {
        let faces = FACES.iter().map(|b| FontRef::try_from_slice(b).expect("police intégrée")).collect();
        let lut = std::array::from_fn(|i| ((i as f32 / 255.0).powf(0.82) * 255.0 + 0.5) as u8);
        Fonts { faces, cache: HashMap::new(), lut }
    }

    fn face_for(st: &St) -> u8 { if st.code { MONO } else { st.bold as u8 + 2 * st.italic as u8 } }

    /// Glyphe du caractère, avec repli sur les autres polices.
    fn glyph(&self, face: u8, c: char) -> (u8, GlyphId) {
        let g = self.faces[face as usize].glyph_id(c);
        if g.0 != 0 { return (face, g); }
        for f in [0u8, MONO] { let g = self.faces[f as usize].glyph_id(c); if g.0 != 0 { return (f, g); } }
        (face, g)
    }

    fn metrics(&self, face: u8, size: f32) -> (f32, f32) {
        let f = &self.faces[face as usize];
        let s = f.as_scaled(sc(f, size));
        (s.ascent(), -s.descent())
    }

    fn bmp(&mut self, k: GKey) -> &Bmp {
        let Fonts { faces, cache, lut } = self;
        if cache.len() > 6000 { cache.clear(); }
        cache.entry(k).or_insert_with(|| {
            let f = &faces[k.face as usize];
            let g = GlyphId(k.id).with_scale_and_position(sc(f, k.size as f32 / 64.0), ab_glyph::point(k.sub as f32 / 4.0, 0.0));
            let Some(o) = f.outline_glyph(g) else { return Bmp { left: 0, top: 0, w: 0, h: 0, cov: vec![] } };
            let b = o.px_bounds();
            let (w, h) = (b.width() as usize, b.height() as usize);
            let mut cov = vec![0u8; w * h];
            o.draw(|x, y, c| { if let Some(p) = cov.get_mut(y as usize * w + x as usize) { *p = lut[(c.min(1.0) * 255.0) as usize]; } });
            Bmp { left: b.min.x as i32, top: b.min.y as i32, w, h, cov }
        })
    }
}

/// Couleurs et tailles de rendu d'une note (en pixels physiques).
#[derive(Clone, PartialEq)]
pub struct Theme {
    pub px: f32,
    pub ink: Rgb,
    pub paper: Rgb,
    pub accent: Rgb,
    pub link: Rgb,
    pub mark: Rgb,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

#[derive(Clone, Copy, Debug)]
pub struct Row { pub y: f32, pub h: f32, pub base: f32, pub x0: f32 }

/// Position possible du curseur : limite de caractère (octet) et abscisse.
#[derive(Clone, Copy, Debug)]
pub struct Stop { pub byte: usize, pub x: f32, pub row: u16, pub eol: bool }

#[derive(Clone, Copy)]
struct G { x: f32, row: u16, face: u8, id: u16, size: f32, col: Rgb, a: f32 }

#[derive(Clone, Copy, PartialEq)]
enum SegK { Mark, Code, Under, Strike, LinkUnder }
#[derive(Clone, Copy)]
struct Seg { row: u16, x0: f32, x1: f32, k: SegK, col: Rgb, a: f32, size: f32 }

pub struct LineLayout {
    /// Hauteur totale, marges comprises.
    pub h: f32,
    pub rows: Vec<Row>,
    pub stops: Vec<Stop>,
    glyphs: Vec<G>,
    segs: Vec<Seg>,
    pub deco: Deco,
    pub level: usize,
    pub links: Vec<(Rect, String)>,
    pub check: Option<Rect>,
    unit: f32,
    width: f32,
}

/// Hauteur de ligne relative à la taille de police.
pub const LH: f32 = 1.5;

struct It { byte: usize, adv: f32, g: Option<(u8, GlyphId, f32, Rgb, f32)>, space: bool, st: St }

/// Met en page une ligne analysée sur `width` pixels.
pub fn layout(fonts: &Fonts, text: &str, m: &md::Line, th: &Theme, width: f32, first: bool) -> LineLayout {
    let px = th.px;
    let hscale = [1.0, 1.5, 1.3, 1.15, 1.05, 1.0, 1.0][m.heading as usize];
    let size = px * hscale;
    let code_blk = matches!(m.deco, Deco::Code { .. });
    let unit = (px * if matches!(m.deco, Deco::Check(_)) { 1.7 } else { 1.5 }).round();
    let (pad_top, pad_bot) = match m.deco {
        Deco::Code { first: f, last: l } => (if f { (px * 0.15).round() } else { 0.0 }, if l { (px * 0.15).round() } else { 0.0 }),
        _ if m.heading > 0 && !first => ((px * 0.45).round(), 0.0),
        _ => (0.0, 0.0),
    };
    let x0 = if code_blk { px * 0.75 } else if let Deco::Quote(d) = m.deco { d as f32 * px * 0.95 } else { m.level as f32 * unit };
    let max_x = width - if code_blk { px * 0.75 } else { 0.0 };

    // 1. Suite de glyphes sans retour à la ligne.
    let mut items: Vec<It> = Vec::with_capacity(text.len());
    let mut prev: Option<(u8, GlyphId, f32)> = None;
    for sp in &m.spans {
        for (i, c) in text[sp.start..sp.end].char_indices() {
            let byte = sp.start + i;
            let st = sp.st;
            if st.hide { items.push(It { byte, adv: 0.0, g: None, space: false, st }); continue; }
            let face = Fonts::face_for(&st);
            let sz = if st.code { size * 0.9 } else { size };
            let (face, id) = fonts.glyph(face, if c == '\t' { ' ' } else { c });
            let f = &fonts.faces[face as usize];
            let s = f.as_scaled(sc(f, sz));
            let mut adv = s.h_advance(id);
            if c == '\t' { adv *= 4.0; }
            if let (Some((pf, pid, psz)), Some(last)) = (prev, items.last_mut()) {
                if pf == face && psz == sz { last.adv += s.kern(pid, id); }
            }
            prev = Some((face, id, sz));
            let (col, a) = if st.hl { ([0x1d, 0x1d, 0x1f], 1.0) }
                else if st.link { (th.link, 1.0) }
                else if st.dim { (th.ink, if th.dark { 0.55 } else { 0.5 }) }
                else { (th.ink, 1.0) };
            let space = c.is_whitespace();
            items.push(It { byte, adv, g: (!space).then_some((face, id, sz, col, a)), space, st });
        }
    }

    // 2. Coupure en lignes affichées : après les espaces, sinon au caractère.
    // Les lignes suivantes d'un élément de liste s'alignent sur son texte (retrait suspendu).
    let hang_x = x0 + items.iter().take_while(|t| t.byte < m.hang).map(|t| t.adv).sum::<f32>();
    let cont_x0 = if m.hang > 0 && hang_x < max_x * 0.5 { hang_x } else { x0 };
    let mut breaks = vec![0usize];
    let (mut x, mut last_break) = (x0, None::<usize>);
    for i in 0..items.len() {
        let it = &items[i];
        if it.space { x += it.adv; last_break = Some(i + 1); continue; }
        let rx0 = if breaks.len() > 1 { cont_x0 } else { x0 };
        if it.g.is_some() && x + it.adv > max_x && x > rx0 + 0.5 {
            let row_start = *breaks.last().unwrap();
            let b = match last_break { Some(b) if b > row_start && b <= i => b, _ => i };
            breaks.push(b);
            x = cont_x0 + items[b..i].iter().map(|t| t.adv).sum::<f32>();
            last_break = None;
        }
        x += it.adv;
    }

    // 3. Positions.
    let (asc, desc) = fonts.metrics(Fonts::face_for(&md::PLAIN), size);
    let hidden_fence = code_blk && !m.spans.is_empty() && m.spans.iter().all(|s| s.st.hide);
    let rh = if hidden_fence { (px * 0.5).round() } else { (size * if m.heading > 0 { 1.3 } else { LH }).round().max((asc + desc).ceil()) };
    let mut rows = vec![];
    let mut stops = Vec::with_capacity(items.len() + 2);
    let mut glyphs = Vec::with_capacity(items.len());
    let mut segs: Vec<Seg> = vec![];
    let mut links = vec![];
    for (r, w) in breaks.iter().enumerate() {
        let y = pad_top + r as f32 * rh;
        let rx0 = if r > 0 { cont_x0 } else { x0 };
        rows.push(Row { y, h: rh, base: (y + (rh - asc - desc) / 2.0 + asc).round(), x0: rx0 });
        let end = breaks.get(r + 1).copied().unwrap_or(items.len());
        let mut x = rx0;
        for it in &items[*w..end] {
            stops.push(Stop { byte: it.byte, x: x.min(max_x), row: r as u16, eol: false });
            if let Some((face, id, sz, col, a)) = it.g { glyphs.push(G { x, row: r as u16, face, id: id.0, size: sz, col, a }); }
            let st = it.st;
            if !st.hide && it.adv > 0.0 {
                let mut add = |k, col: Rgb, a: f32| match segs.last_mut() {
                    Some(s) if s.k == k && s.row == r as u16 && (s.x1 - x).abs() < 0.5 => s.x1 = x + it.adv,
                    _ => segs.push(Seg { row: r as u16, x0: x, x1: x + it.adv, k, col, a, size: if st.code { size * 0.9 } else { size } }),
                };
                if st.hl { add(SegK::Mark, th.mark, 1.0); }
                if st.code && !st.blk { add(SegK::Code, th.ink, if th.dark { 0.14 } else { 0.08 }); }
                if st.under { add(SegK::Under, th.ink, 1.0); }
                if st.strike { add(SegK::Strike, th.ink, if st.dim { 0.5 } else { 1.0 }); }
                if st.link { add(SegK::LinkUnder, th.link, 0.4); }
            }
            x += it.adv;
        }
        // Fin de ligne affichée (curseur « en amont » d'une coupure, ou fin du texte).
        let byte = items.get(end).map_or(text.len(), |t| t.byte);
        stops.push(Stop { byte, x: x.min(max_x), row: r as u16, eol: end < items.len() });
    }
    // Les espaces en fin de ligne affichée ne doivent pas dépasser à l'écran.
    for s in &mut segs { s.x1 = s.x1.min(max_x + 1.0); }
    // Liens : rectangles cliquables par ligne affichée.
    for l in &m.links {
        for (r, row) in rows.iter().enumerate() {
            let xs: Vec<f32> = stops.iter().filter(|s| s.row == r as u16 && s.byte >= l.start && s.byte <= l.end).map(|s| s.x).collect();
            if let (Some(a), Some(b)) = (xs.first(), xs.last()) {
                if b - a > 1.0 { links.push((Rect { x: *a, y: row.y, w: b - a, h: row.h }, l.url.clone())); }
            }
        }
    }
    let check = match m.deco {
        Deco::Check(_) => {
            let s = (px * 1.08).round();
            let r0 = rows[0];
            Some(Rect { x: (x0 - unit * 0.56 - s / 2.0).round(), y: (r0.base - (asc * 0.36) - s / 2.0).round(), w: s, h: s })
        }
        _ => None,
    };
    let h = pad_top + rows.len() as f32 * rh + pad_bot;
    LineLayout { h, rows, stops, glyphs, segs, deco: m.deco, level: m.level, links, check, unit, width }
}

impl LineLayout {
    /// Abscisse et ligne affichée de l'octet `byte` ; `upstream` : fin de ligne affichée plutôt que début de la suivante.
    pub fn caret(&self, byte: usize, upstream: bool) -> (f32, usize) {
        let mut found: Option<&Stop> = None;
        for s in &self.stops {
            if s.byte == byte {
                if s.eol == upstream { return (s.x, s.row as usize); }
                found.get_or_insert(s);
            } else if s.byte > byte { break; }
        }
        let s = found.or_else(|| self.stops.iter().rev().find(|s| s.byte <= byte)).or(self.stops.last());
        s.map_or((0.0, 0), |s| (s.x, s.row as usize))
    }

    /// Octet le plus proche du point (x, y relatif au haut de la ligne) et s'il est en fin de ligne affichée.
    pub fn hit(&self, x: f32, y: f32) -> (usize, bool) {
        let r = self.rows.iter().rposition(|r| y >= r.y).unwrap_or(0) as u16;
        let mut best: Option<(f32, &Stop)> = None;
        for s in self.stops.iter().filter(|s| s.row == r) {
            let d = (s.x - x).abs();
            // À égalité (marqueurs masqués), on préfère la position la plus à droite dans le texte.
            if best.is_none_or(|(bd, _)| d <= bd + 0.01) { best = Some((d, s)); }
        }
        best.map_or((0, false), |(_, s)| (s.byte, s.eol))
    }

    /// Octet de début et de fin de la ligne affichée `r`.
    pub fn row_bounds(&self, r: usize) -> (usize, usize) {
        let mut it = self.stops.iter().filter(|s| s.row as usize == r);
        let a = it.next().map_or(0, |s| s.byte);
        let b = it.last().map_or(a, |s| s.byte);
        (a, b)
    }

    /// Abscisses de début et de fin de la ligne affichée `r`.
    pub fn row_x(&self, r: usize) -> (f32, f32) {
        let mut it = self.stops.iter().filter(|s| s.row as usize == r).map(|s| s.x);
        let a = it.next().unwrap_or(0.0);
        (a, it.last().unwrap_or(a))
    }
}

/// Image RGB opaque dans laquelle on dessine.
pub struct Canvas<'a> { pub w: usize, pub h: usize, pub data: &'a mut [u8] }

impl Canvas<'_> {
    pub fn clear(&mut self, c: Rgb) { for p in self.data.chunks_exact_mut(3) { p.copy_from_slice(&c); } }

    #[inline]
    fn blend(&mut self, x: usize, y: usize, c: Rgb, a: f32) {
        let i = (y * self.w + x) * 3;
        let p = &mut self.data[i..i + 3];
        for k in 0..3 { p[k] = (p[k] as f32 + (c[k] as f32 - p[k] as f32) * a + 0.5) as u8; }
    }

    /// Rectangle arrondi anti-crénelé (fonction de distance signée).
    pub fn rrect(&mut self, r: Rect, rad: f32, c: Rgb, a: f32) { let h = self.h as f32; self.rrect_clip(r, rad, c, a, (0.0, h)); }

    pub fn rrect_clip(&mut self, r: Rect, rad: f32, c: Rgb, a: f32, clip: (f32, f32)) {
        if a <= 0.0 || r.w <= 0.0 || r.h <= 0.0 { return; }
        let rad = rad.min(r.w / 2.0).min(r.h / 2.0);
        let (cx, cy, hw, hh) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0 - rad, r.h / 2.0 - rad);
        let (x0, x1) = (r.x.floor().max(0.0) as usize, ((r.x + r.w).ceil().max(0.0) as usize).min(self.w));
        let (y0, y1) = (r.y.max(clip.0).floor().max(0.0) as usize, ((r.y + r.h).min(clip.1).ceil().max(0.0) as usize).min(self.h));
        for y in y0..y1 {
            let qy = ((y as f32 + 0.5 - cy).abs() - hh).max(0.0);
            let qy_in = (y as f32 + 0.5 - cy).abs() - hh;
            for x in x0..x1 {
                let qx_in = (x as f32 + 0.5 - cx).abs() - hw;
                let qx = qx_in.max(0.0);
                let d = (qx * qx + qy * qy).sqrt() + qx_in.max(qy_in).min(0.0) - rad;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 { self.blend(x, y, c, cov * a); }
            }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: Rgb, a: f32) { self.rrect(Rect { x: cx - rad, y: cy - rad, w: 2.0 * rad, h: 2.0 * rad }, rad, c, a); }

    pub fn ring(&mut self, cx: f32, cy: f32, rad: f32, width: f32, c: Rgb, a: f32) {
        let e = rad + width;
        let (x0, x1) = ((cx - e).floor().max(0.0) as usize, ((cx + e).ceil().max(0.0) as usize).min(self.w));
        let (y0, y1) = ((cy - e).floor().max(0.0) as usize, ((cy + e).ceil().max(0.0) as usize).min(self.h));
        for y in y0..y1 { for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - rad).abs() - width / 2.0;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 { self.blend(x, y, c, cov * a); }
        } }
    }

    /// Trait épais à bouts ronds de (ax, ay) à (bx, by).
    pub fn segment(&mut self, (ax, ay): (f32, f32), (bx, by): (f32, f32), width: f32, c: Rgb, a: f32) {
        let e = width;
        let (x0, x1) = ((ax.min(bx) - e).floor().max(0.0) as usize, ((ax.max(bx) + e).ceil().max(0.0) as usize).min(self.w));
        let (y0, y1) = ((ay.min(by) - e).floor().max(0.0) as usize, ((ay.max(by) + e).ceil().max(0.0) as usize).min(self.h));
        let (dx, dy) = (bx - ax, by - ay);
        let l2 = (dx * dx + dy * dy).max(1e-6);
        for y in y0..y1 { for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
            let t = ((px * dx + py * dy) / l2).clamp(0.0, 1.0);
            let d = (px - t * dx).hypot(py - t * dy) - width / 2.0;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 { self.blend(x, y, c, cov * a); }
        } }
    }

    fn glyph(&mut self, b: &Bmp, x: i32, y: i32, c: Rgb, a: f32, clip: (i32, i32)) {
        for gy in 0..b.h {
            let py = y + b.top + gy as i32;
            if py < clip.0.max(0) || py >= clip.1.min(self.h as i32) { continue; }
            for gx in 0..b.w {
                let cov = b.cov[gy * b.w + gx];
                if cov == 0 { continue; }
                let px = x + b.left + gx as i32;
                if px < 0 || px >= self.w as i32 { continue; }
                self.blend(px as usize, py as usize, c, cov as f32 / 255.0 * a);
            }
        }
    }
}

/// Sélection à dessiner sur une ligne : octets `[a, b)`, et `nl` si elle continue sur la ligne suivante.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LineSel { pub a: usize, pub b: usize, pub nl: bool }

/// Dessine une ligne dont le coin haut-gauche du contenu est en (ox, oy) dans le canevas.
pub fn draw(fonts: &mut Fonts, cv: &mut Canvas, l: &LineLayout, ox: f32, oy: f32, th: &Theme, sel: Option<(LineSel, Rgb, f32)>, clip: (i32, i32)) {
    let px = th.px;
    // Fond des blocs de code : seules les extrémités du bloc sont arrondies.
    if let Deco::Code { first, last } = l.deco {
        let rad = px * 0.45;
        let inset = (px * 0.15).round();
        let top = if first { oy + inset } else { oy - rad * 2.0 };
        let bot = if last { oy + l.h - inset } else { oy + l.h + rad * 2.0 };
        cv.rrect_clip(Rect { x: ox, y: top, w: l.width, h: bot - top }, rad, th.ink, if th.dark { 0.12 } else { 0.07 }, (oy, oy + l.h));
    }
    // Sélection.
    if let Some((s, col, a)) = sel {
        let n = l.rows.len();
        for (r, row) in l.rows.iter().enumerate() {
            let (rb, re) = l.row_bounds(r);
            let last = r + 1 == n;
            if s.b < rb || (s.b == rb && r > 0) || s.a > re || (s.a == re && !last) { continue; }
            let xa = if s.a <= rb { l.row_x(r).0 } else { l.caret(s.a, false).0 };
            let mut xb = if s.b >= re { l.row_x(r).1 } else { l.caret(s.b, false).0 };
            if last && s.nl && s.b >= re { xb += px * 0.4; }
            if xb > xa { cv.rrect(Rect { x: ox + xa, y: oy + row.y, w: xb - xa, h: row.h }, 0.0, col, a); }
        }
    }
    // Fonds en ligne (surlignage, code).
    for s in l.segs.iter().filter(|s| matches!(s.k, SegK::Mark | SegK::Code)) {
        let row = l.rows[s.row as usize];
        let (y0, y1) = (row.base as f32 - s.size * 0.86, row.base as f32 + s.size * 0.3);
        cv.rrect(Rect { x: ox + s.x0 - px * 0.12, y: oy + y0, w: s.x1 - s.x0 + px * 0.24, h: y1 - y0 }, px * 0.22, s.col, s.a);
    }
    // Décorations de début de ligne.
    let r0 = l.rows.first().copied();
    match (l.deco, r0) {
        (Deco::Bullet, Some(r)) => {
            let cx = ox + r.x0 - l.unit * 0.5;
            let cy = oy + r.base as f32 - px * 0.33;
            if l.level % 2 == 1 { cv.circle(cx, cy, px * 0.14, th.ink, 0.85); } else { cv.ring(cx, cy, px * 0.12, px * 0.075, th.ink, 0.85); }
        }
        (Deco::Check(done), Some(_)) => {
            let b = l.check.unwrap();
            let (cx, cy, rad) = (ox + b.x + b.w / 2.0, oy + b.y + b.h / 2.0, b.w / 2.0);
            if done {
                cv.circle(cx, cy, rad, th.accent, 1.0);
                let s = b.w;
                let w = (s * 0.11).max(1.4);
                let p = |fx: f32, fy: f32| (ox + b.x + s * fx, oy + b.y + s * fy);
                let white = if th.dark { [0x1d, 0x1d, 0x1f] } else { [255, 255, 255] };
                cv.segment(p(0.29, 0.52), p(0.44, 0.67), w, white, 1.0);
                cv.segment(p(0.44, 0.67), p(0.72, 0.36), w, white, 1.0);
            } else {
                cv.ring(cx, cy, rad - px * 0.06, (px * 0.085).max(1.2), th.ink, if th.dark { 0.45 } else { 0.32 });
            }
        }
        (Deco::Quote(d), Some(_)) => for k in 0..d {
            let w = (px * 0.2).round().max(2.0);
            cv.rrect(Rect { x: ox + k as f32 * px * 0.95 + px * 0.1, y: oy, w, h: l.h }, w / 2.0, th.ink, if th.dark { 0.3 } else { 0.18 });
        },
        (Deco::Rule, Some(r)) => {
            let h = (px * 0.07).max(1.0);
            cv.rrect(Rect { x: ox, y: oy + r.y + r.h / 2.0 - h / 2.0, w: l.width, h }, 0.0, th.ink, if th.dark { 0.25 } else { 0.15 });
        }
        _ => {}
    }
    // Texte.
    for g in &l.glyphs {
        let row = l.rows[g.row as usize];
        let x = ox + g.x;
        let xi = x.floor();
        let sub = ((x - xi) * 4.0) as u8 & 3;
        let k = GKey { face: g.face, id: g.id, size: (g.size * 64.0) as u32, sub };
        let y = (oy + row.base).round() as i32;
        cv.glyph(fonts.bmp(k), xi as i32, y, g.col, g.a, clip);
    }
    // Traits (souligné, barré, liens).
    for s in l.segs.iter().filter(|s| !matches!(s.k, SegK::Mark | SegK::Code)) {
        let row = l.rows[s.row as usize];
        let t = (s.size * 0.065).max(1.0);
        let y = match s.k { SegK::Strike => row.base - s.size * 0.3, _ => row.base + s.size * 0.14 };
        cv.rrect(Rect { x: ox + s.x0, y: oy + y, w: s.x1 - s.x0, h: t }, 0.0, s.col, s.a);
    }
}
