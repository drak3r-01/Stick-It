//! Rastériseur des post-it : markdown rendu dans une image RGBA (CPU, ab_glyph + tiny-skia).
//! Les marqueurs masqués viennent du moteur partagé `md` ; la ligne active est laissée vide (le champ de saisie Slint la recouvre).
use crate::md::{self, Kind};
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

static REG: &[u8] = include_bytes!("../assets/Inter-Regular.otf");
static BOLD: &[u8] = include_bytes!("../assets/Inter-Bold.otf");
static ITAL: &[u8] = include_bytes!("../assets/Inter-Italic.otf");
static BOLDITAL: &[u8] = include_bytes!("../assets/Inter-BoldItalic.otf");
static MONO: &[u8] = include_bytes!("../assets/Mono-Regular.ttf");

pub struct Fonts { reg: FontRef<'static>, bold: FontRef<'static>, ital: FontRef<'static>, bital: FontRef<'static>, mono: FontRef<'static> }

impl Fonts {
    pub fn load() -> Self {
        let f = |b| FontRef::try_from_slice(b).expect("police");
        Fonts { reg: f(REG), bold: f(BOLD), ital: f(ITAL), bital: f(BOLDITAL), mono: f(MONO) }
    }
    fn pick(&self, st: &md::St) -> &FontRef<'static> {
        if st.code { &self.mono } else { match (st.bold, st.italic) { (true, true) => &self.bital, (true, false) => &self.bold, (false, true) => &self.ital, _ => &self.reg } }
    }
}

pub struct Params { pub width: u32, pub px: f32, pub ink: [u8; 3], pub paper: [u8; 3] }

#[derive(Clone, Copy, Default)]
pub struct LineBox { pub y: f32, pub h: f32 }

pub struct Check { pub line: usize, pub x: f32, pub y: f32, pub s: f32, pub idx16: usize }

pub struct Out { pub pixmap: Pixmap, pub lines: Vec<LineBox>, pub checks: Vec<Check>, pub height: f32 }

/// Échelle ab_glyph pour une taille de police en pixels « em » (comme CSS / Slint).
fn sc(f: &FontRef, em: f32) -> PxScale { PxScale::from(em * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0)) }

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] { std::array::from_fn(|i| (b[i] as f32 + (a[i] as f32 - b[i] as f32) * t) as u8) }

struct Word { text: String, st: md::St, w: f32 }

fn width_of(f: &FontRef, px: f32, s: &str) -> f32 {
    let sf = f.as_scaled(sc(f, px));
    let (mut w, mut prev) = (0.0, None);
    for c in s.chars() {
        let g = sf.scaled_glyph(c).id;
        if let Some(p) = prev { w += sf.kern(p, g); }
        w += sf.h_advance(g);
        prev = Some(g);
    }
    w
}

/// Découpe les plages visibles d'une ligne en mots (espaces collés au mot qui précède).
fn words(fonts: &Fonts, px: f32, runs: &[(String, md::St)]) -> Vec<Word> {
    let mut out: Vec<Word> = vec![];
    for (t, st) in runs {
        let size = px * st.scale;
        let mut cur = String::new();
        let flush = |cur: &mut String, out: &mut Vec<Word>| {
            if !cur.is_empty() { let w = width_of(fonts.pick(st), size, cur); out.push(Word { text: std::mem::take(cur), st: *st, w }); }
        };
        let mut prev_space = false;
        for c in t.chars() {
            let sp = c == ' ';
            if prev_space && !sp { flush(&mut cur, &mut out); }
            cur.push(c);
            prev_space = sp;
        }
        flush(&mut cur, &mut out);
    }
    out
}

/// Nombre de lignes visuelles d'un texte brut (utilisé pour réserver la place de la ligne en cours d'édition).
pub fn raw_rows(fonts: &Fonts, px: f32, max_w: f32, text: &str) -> usize {
    let ws = words(fonts, px, &[(text.to_string(), md::PLAIN)]);
    let (mut rows, mut x) = (1, 0.0);
    for w in &ws {
        let trimmed = width_of(&fonts.reg, px, w.text.trim_end());
        if x > 0.0 && x + trimmed > max_w { rows += 1; x = 0.0; }
        x += w.w;
    }
    rows
}

fn put_glyphs(pm: &mut Pixmap, f: &FontRef, px: f32, x: f32, base: f32, text: &str, col: [u8; 3]) -> f32 {
    let sf = f.as_scaled(sc(f, px));
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (mut x, mut prev) = (x, None);
    let data = pm.data_mut();
    for c in text.chars() {
        let id = sf.scaled_glyph(c).id;
        if let Some(p) = prev { x += sf.kern(p, id); }
        let g = id.with_scale_and_position(sc(f, px), ab_glyph::point(x, base));
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| {
                let (X, Y) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if X < 0 || Y < 0 || X >= w || Y >= h || cov <= 0.0 { return; }
                let i = ((Y * w + X) * 4) as usize;
                let a = cov.min(1.0);
                for k in 0..3 { data[i + k] = (col[k] as f32 * a + data[i + k] as f32 * (1.0 - a)) as u8; }
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * (1.0 - a)) as u8;
            });
        }
        x += sf.h_advance(id);
        prev = Some(id);
    }
    x
}

fn paint(c: [u8; 3], a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], a);
    p.anti_alias = true;
    p
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> tiny_skia::Path {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}

fn fill_rr(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: [u8; 3], a: u8) {
    pm.fill_path(&rrect(x, y, w, h, r), &paint(c, a), FillRule::Winding, Transform::identity(), None);
}

pub fn render(fonts: &Fonts, lines: &[String], active: Option<usize>, p: &Params) -> Out {
    let text = lines.join("\n");
    let lay = md::layout(&text, active);
    let px = p.px;
    let gutter = px * 1.5;
    let pad = px * 0.9;
    let max_w = p.width as f32 - 2.0 * pad;
    // positions UTF-16 du début de chaque ligne
    let mut starts = vec![];
    let mut pos = 0;
    for l in lines { starts.push(pos); pos += l.encode_utf16().count() + 1; }
    let line_of = |u: usize| starts.partition_point(|&s| s <= u).saturating_sub(1);

    // Première passe : hauteur de chaque ligne.
    let u16s: Vec<u16> = text.encode_utf16().collect();
    let mut per_line: Vec<Vec<(String, md::St)>> = vec![vec![]; lines.len()];
    for sp in &lay.spans {
        if sp.st.hide || sp.st.ghost || sp.end <= sp.start { continue; }
        let li = line_of(sp.start);
        if sp.start >= starts[li] + lines[li].encode_utf16().count() { continue; } // saut de ligne
        let t = String::from_utf16_lossy(&u16s[sp.start..sp.end.min(starts[li] + lines[li].encode_utf16().count())]);
        per_line[li].push((t, sp.st));
    }
    let indent_of = |li: usize| lay.indents.iter().find(|i| i.start == starts[li]).map_or(0, |i| i.level);
    let kind_of = |li: usize| lay.overlays.iter().find(|o| o.start >= starts[li] && o.start <= starts[li] + lines[li].encode_utf16().count()).map(|o| (o.kind, o.start, o.end));

    struct Row { words: Vec<Word>, x0: f32, y: f32 }
    let mut boxes = vec![LineBox::default(); lines.len()];
    let mut rows: Vec<(usize, Row)> = vec![];
    let mut y = pad;
    let mut prev_code = false;
    for (i, l) in lines.iter().enumerate() {
        let is_code = matches!(kind_of(i), Some((Kind::CodeLine, ..)));
        let scale = per_line[i].iter().map(|(_, s)| s.scale).fold(1.0, f32::max);
        let mut lh = px * 1.5 * scale;
        if per_line[i].is_empty() && Some(i) != active { lh *= if is_code { 0.45 } else { 0.55 }; }
        if i > 0 && !(is_code && prev_code) { y += px * 0.35; }
        prev_code = is_code;
        let x0 = pad + indent_of(i) as f32 * gutter;
        let start_y = y;
        if Some(i) == active {
            let n = raw_rows(fonts, px, max_w, l);
            y += n as f32 * lh;
        } else if matches!(kind_of(i), Some((Kind::Rule, ..))) {
            y += lh;
        } else {
            let ws = words(fonts, px, &per_line[i]);
            let (mut x, mut cy) = (x0, y);
            let mut cur: Vec<Word> = vec![];
            let mut row_x = x0;
            for w in ws {
                let tw = width_of(fonts.pick(&w.st), px * w.st.scale, w.text.trim_end());
                if x > x0 && x + tw > p.width as f32 - pad { rows.push((i, Row { words: std::mem::take(&mut cur), x0: row_x, y: cy })); cy += lh; x = x0; row_x = x0; }
                x += w.w;
                cur.push(w);
            }
            rows.push((i, Row { words: cur, x0: row_x, y: cy }));
            y = cy + lh;
        }
        boxes[i] = LineBox { y: start_y, h: y - start_y };
    }
    let height = (y + pad).ceil();
    let mut pm = Pixmap::new(p.width.max(1), height.max(1.0) as u32).unwrap();

    // Décorations.
    let mut checks = vec![];
    for (i, _) in lines.iter().enumerate() {
        if Some(i) == active { continue; }
        let b = boxes[i];
        let Some((kind, ostart, oend)) = kind_of(i) else { continue };
        let x0 = pad + indent_of(i) as f32 * gutter;
        let rh = px * 1.5;
        match kind {
            Kind::CodeLine => {
                let first = i == 0 || !matches!(kind_of(i - 1), Some((Kind::CodeLine, ..)));
                let last = i + 1 >= lines.len() || !matches!(kind_of(i + 1), Some((Kind::CodeLine, ..)));
                let (y0, y1) = (b.y - if first { px * 0.3 } else { 0.0 }, b.y + b.h + if last { px * 0.3 } else { 0.0 });
                fill_rr(&mut pm, pad * 0.5, y0, p.width as f32 - pad, y1 - y0, if first || last { px * 0.45 } else { 0.0 }, mix(p.ink, p.paper, 0.10), 255);
            }
            Kind::Rule => { fill_rr(&mut pm, pad, b.y + b.h / 2.0 - 1.0, p.width as f32 - 2.0 * pad, 2.0, 1.0, mix(p.ink, p.paper, 0.35), 255); }
            Kind::Bullet => { let mut pb = PathBuilder::new(); pb.push_circle(x0 - gutter * 0.42, b.y + rh / 2.0, px * 0.12); pm.fill_path(&pb.finish().unwrap(), &paint(p.ink, 255), FillRule::Winding, Transform::identity(), None); }
            Kind::Quote(d) => for k in 0..d { fill_rr(&mut pm, pad + (k as f32) * gutter * 0.6, b.y, px * 0.2, b.h, px * 0.1, mix(p.ink, p.paper, 0.45), 255); },
            Kind::Check(done) => {
                let s = px * 1.05;
                let (cx, cy) = (x0 - gutter * 0.95, b.y + (rh - s) / 2.0);
                if done {
                    fill_rr(&mut pm, cx, cy, s, s, s * 0.28, mix(p.ink, p.paper, 0.8), 255);
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx + s * 0.24, cy + s * 0.52);
                    pb.line_to(cx + s * 0.43, cy + s * 0.72);
                    pb.line_to(cx + s * 0.78, cy + s * 0.30);
                    let st = Stroke { width: s * 0.14, line_cap: LineCap::Round, ..Default::default() };
                    pm.stroke_path(&pb.finish().unwrap(), &paint(p.paper, 255), &st, Transform::identity(), None);
                } else {
                    let st = Stroke { width: s * 0.11, ..Default::default() };
                    pm.stroke_path(&rrect(cx + 1.0, cy + 1.0, s - 2.0, s - 2.0, s * 0.28), &paint(mix(p.ink, p.paper, 0.7), 255), &st, Transform::identity(), None);
                }
                checks.push(Check { line: i, x: cx, y: cy, s, idx16: oend - starts[i] - 3 });
                let _ = ostart;
            }
        }
    }
    // Texte.
    for (i, r) in &rows {
        let _ = i;
        let mut x = r.x0;
        let lh_scale = r.words.iter().map(|w| w.st.scale).fold(1.0, f32::max);
        let base = r.y + px * 1.5 * lh_scale * 0.74;
        for w in &r.words {
            let st = &w.st;
            let size = px * st.scale;
            let f = fonts.pick(st);
            let color = if st.hl { [40, 34, 10] } else if st.link { if p.ink[0] > 128 { [140, 185, 255] } else { [25, 85, 200] } } else if st.dim { mix(p.ink, p.paper, 0.45) } else { p.ink };
            if st.hl { fill_rr(&mut pm, x - 2.0, base - size * 1.0, w.w + 3.0, size * 1.3, size * 0.25, [255, 224, 70], 255); }
            if st.code && !st.blk { fill_rr(&mut pm, x - 2.0, base - size * 0.95, w.w + 3.0, size * 1.3, size * 0.25, mix(p.ink, p.paper, 0.12), 255); }
            let end = put_glyphs(&mut pm, f, size, x, base, &w.text, color);
            let tw = width_of(f, size, w.text.trim_end());
            if st.under || st.link { fill_rr(&mut pm, x, base + size * 0.13, tw, (size * 0.07).max(1.0), 0.5, color, 255); }
            if st.strike { fill_rr(&mut pm, x, base - size * 0.3, tw, (size * 0.07).max(1.0), 0.5, color, 255); }
            x = end;
        }
    }
    Out { pixmap: pm, lines: boxes, checks, height }
}

/// Index de caractère le plus proche de `x` dans une ligne brute (clic sur une ligne rendue).
pub fn hit_char(fonts: &Fonts, px: f32, x: f32, text: &str) -> usize {
    let sf = fonts.reg.as_scaled(sc(&fonts.reg, px));
    let mut acc = 0.0;
    for (n, c) in text.chars().enumerate() {
        let a = sf.h_advance(sf.scaled_glyph(c).id);
        if x < acc + a / 2.0 { return n; }
        acc += a;
    }
    text.chars().count()
}
