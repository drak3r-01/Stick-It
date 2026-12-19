//! Mise en page et rendu du texte des notes, sur le processeur.
//! Chaque ligne est mise en page une fois (le résultat est mis en cache par la vue), puis seules les
//! lignes visibles sont dessinées dans l'image de la fenêtre. Les glyphes rastérisés sont aussi en cache.
use crate::md::{self, Deco, St};
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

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

/// Image d'emoji redimensionnée (RGBA, couleurs prémultipliées).
struct Pic { w: usize, h: usize, px: Vec<u8> }

pub struct Fonts {
    /// Polices intégrées, puis polices du système chargées à la demande (caractères absents d'Inter).
    faces: Vec<FontRef<'static>>,
    cache: HashMap<GKey, Bmp>,
    /// Courbes de contraste appliquées à la couverture : le mélange se fait en sRVB, qui amincit l'encre foncée sur
    /// papier clair et épaissit l'encre claire sur papier sombre. On compense dans les deux sens.
    lut_dark_ink: [u8; 256],
    lut_light_ink: [u8; 256],
    /// Crénage OpenType (table GPOS) des polices intégrées : Inter n'a pas de table `kern`, qu'ab_glyph est seul à lire.
    gpos: Vec<Option<ttf_parser::opentype_layout::LayoutTable<'static>>>,
    kern_lookups: Vec<Vec<u16>>,
    kerns: HashMap<(u8, u16, u16), i16>,
    pics: HashMap<(usize, u32), Option<Pic>>,
    next_sys: usize,
}

/// Polices de repli du système, essayées dans l'ordre et seulement si un caractère manque : symboles, puis écritures asiatiques.
const SYS_FONTS: [&str; 7] = [
    "C:\\Windows\\Fonts\\seguisym.ttf", "C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\YuGothR.ttc", "C:\\Windows\\Fonts\\malgun.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/System/Library/Fonts/Apple Symbols.ttf",
];

/// Caractères sans largeur ni dessin (liaison, sélecteurs de variante, marques de direction).
fn invisible(c: char) -> bool { matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{202A}'..='\u{202E}') }

/// Échelle ab_glyph pour une taille « em » en pixels (comme CSS).
fn sc(f: &FontRef, em: f32) -> PxScale { PxScale::from(em * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0)) }

impl Fonts {
    pub fn load() -> Self {
        let faces = FACES.iter().map(|b| FontRef::try_from_slice(b).expect("police intégrée")).collect();
        let curve = |e: f32| std::array::from_fn(|i| ((i as f32 / 255.0).powf(e) * 255.0 + 0.5) as u8);
        let gpos: Vec<_> = FACES.iter().map(|b| ttf_parser::Face::parse(b, 0).ok().and_then(|f| f.tables().gpos)).collect();
        let kern_lookups = gpos.iter().map(|t| t.as_ref().map_or(vec![], kern_lookups)).collect();
        Fonts { faces, cache: HashMap::new(), lut_dark_ink: curve(0.82), lut_light_ink: curve(1.14), gpos, kern_lookups, kerns: HashMap::new(), pics: HashMap::new(), next_sys: 0 }
    }

    /// Crénage entre deux glyphes d'une même police, en unités de la police.
    fn kern(&mut self, face: u8, a: GlyphId, b: GlyphId) -> f32 {
        let Some(Some(table)) = self.gpos.get(face as usize) else {
            return self.faces[face as usize].kern_unscaled(a, b);
        };
        if self.kerns.len() > 50_000 { self.kerns.clear(); }
        let lookups = &self.kern_lookups[face as usize];
        *self.kerns.entry((face, a.0, b.0)).or_insert_with(|| gpos_pair(table, lookups, a.0, b.0)) as f32
    }

    /// Charge la police de repli suivante du système (si elle existe) ; faux quand il n'y en a plus.
    fn load_sys(&mut self) -> bool {
        while let Some(path) = SYS_FONTS.get(self.next_sys) {
            self.next_sys += 1;
            let Ok(data) = std::fs::read(path) else { continue };
            let data: &'static [u8] = Box::leak(data.into_boxed_slice());
            if let Ok(f) = FontRef::try_from_slice_and_index(data, 0) { self.faces.push(f); return true; }
        }
        false
    }

    /// Image Noto de l'amas de caractères `g`, si c'est un emoji (les emojis peuvent former des séquences :
    /// drapeaux, familles, teintes de peau). Un symbole que les polices savent dessiner (☀ ♥ ✔) reste du texte,
    /// sauf s'il est suivi du sélecteur d'emoji (U+FE0F) ou qu'il s'affiche en emoji par défaut (✅ ⭐).
    fn emoji(&mut self, g: &str) -> Option<&'static [u8]> {
        let first = g.chars().next()?;
        if (first as u32) < 0xA9 { return (g.contains('\u{20E3}') && g.contains('\u{FE0F}')).then(|| lookup_emoji(g)).flatten(); }
        let forced = g.contains('\u{FE0F}') || g.contains('\u{200D}') || first as u32 >= 0x1F000 || emoji_presentation(first);
        if !forced && self.glyph(0, first).1.0 != 0 { return None; }
        lookup_emoji(g)
    }

    /// Emoji dessiné sur un carré de `side` pixels.
    fn pic(&mut self, png: &'static [u8], side: u32) -> Option<&Pic> {
        if self.pics.len() > 600 { self.pics.clear(); }
        self.pics.entry((png.as_ptr() as usize, side)).or_insert_with(|| decode_png(png, side as usize)).as_ref()
    }

    fn face_for(st: &St) -> u8 { if st.code { MONO } else { st.bold as u8 + 2 * st.italic as u8 } }

    /// Glyphe du caractère, avec repli sur les autres polices.
    fn glyph(&mut self, face: u8, c: char) -> (u8, GlyphId) {
        let g = self.faces[face as usize].glyph_id(c);
        if g.0 != 0 { return (face, g); }
        for f in [0u8, MONO] { let g = self.faces[f as usize].glyph_id(c); if g.0 != 0 { return (f, g); } }
        // Repli sur les polices déjà chargées du système, puis chargement des suivantes (une seule fois par police).
        loop {
            for f in FACES.len()..self.faces.len() { let g = self.faces[f].glyph_id(c); if g.0 != 0 { return (f as u8, g); } }
            if c.is_whitespace() || c.is_control() || !self.load_sys() { return (face, GlyphId(0)); }
        }
    }

    fn metrics(&self, face: u8, size: f32) -> (f32, f32) {
        let f = &self.faces[face as usize];
        let s = f.as_scaled(sc(f, size));
        (s.ascent(), -s.descent())
    }

    fn bmp(&mut self, k: GKey) -> &Bmp {
        let Fonts { faces, cache, .. } = self;
        if cache.len() > 6000 { cache.clear(); }
        cache.entry(k).or_insert_with(|| {
            let f = &faces[k.face as usize];
            let g = GlyphId(k.id).with_scale_and_position(sc(f, k.size as f32 / 64.0), ab_glyph::point(k.sub as f32 / 4.0, 0.0));
            let Some(o) = f.outline_glyph(g) else { return Bmp { left: 0, top: 0, w: 0, h: 0, cov: vec![] } };
            let b = o.px_bounds();
            let (w, h) = (b.width() as usize, b.height() as usize);
            let mut cov = vec![0u8; w * h];
            o.draw(|x, y, c| { if let Some(p) = cov.get_mut(y as usize * w + x as usize) { *p = (c.min(1.0) * 255.0 + 0.5) as u8; } });
            Bmp { left: b.min.x as i32, top: b.min.y as i32, w, h, cov }
        })
    }
}

/// Recherches (lookups) de la fonction OpenType `kern`, sans doublon, dans l'ordre de la table.
fn kern_lookups(t: &ttf_parser::opentype_layout::LayoutTable) -> Vec<u16> {
    let kern = ttf_parser::Tag::from_bytes(b"kern");
    let mut v: Vec<u16> = t.features.into_iter().filter(|f| f.tag == kern).flat_map(|f| f.lookup_indices.into_iter()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Ajustement d'avance entre les glyphes `a` et `b` (ajustements par paires de glyphes ou de classes), en unités.
fn gpos_pair(t: &ttf_parser::opentype_layout::LayoutTable, lookups: &[u16], a: u16, b: u16) -> i16 {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let (a, b) = (ttf_parser::GlyphId(a), ttf_parser::GlyphId(b));
    let mut total = 0i16;
    for &li in lookups {
        let Some(lookup) = t.lookups.get(li) else { continue };
        // Dans une recherche, la première sous-table qui couvre la paire s'applique.
        for st in lookup.subtables.into_iter::<PositioningSubtable>() {
            let PositioningSubtable::Pair(pa) = st else { continue };
            let v = match pa {
                PairAdjustment::Format1 { coverage, sets } => {
                    let Some(i) = coverage.get(a) else { continue };
                    let Some(rec) = sets.get(i).and_then(|s| s.get(b)) else { continue };
                    rec.0.x_advance
                }
                PairAdjustment::Format2 { coverage, classes, matrix } => {
                    if coverage.get(a).is_none() { continue; }
                    matrix.get((classes.0.get(a), classes.1.get(b))).map_or(0, |r| r.0.x_advance)
                }
            };
            total = total.saturating_add(v);
            break;
        }
    }
    total
}

/// Caractères du plan de base qui s'affichent en emoji même sans U+FE0F (propriété Emoji_Presentation).
fn emoji_presentation(c: char) -> bool {
    matches!(c as u32, 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1
        | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B
        | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}

/// Emojis Noto Color Emoji (2D, Unicode 18) embarqués : fichier produit par `tools/pack_emoji.py`.
static EMOJI_PACK: &[u8] = include_bytes!("../assets/emoji/noto-emoji.bin");

/// Clé de l'emoji dans le fichier : points de code en hexadécimal, sans U+FE0F, séparés par « - ».
fn emoji_key(g: &str) -> String {
    let parts: Vec<String> = g.chars().filter(|c| *c != '\u{FE0F}').map(|c| format!("{:x}", c as u32)).collect();
    parts.join("-")
}

fn emoji_index() -> &'static HashMap<&'static str, &'static [u8]> {
    static INDEX: std::sync::OnceLock<HashMap<&'static str, &'static [u8]>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        let d = EMOJI_PACK;
        let u32_at = |p: usize| u32::from_le_bytes(d[p..p + 4].try_into().unwrap()) as usize;
        let (n, mut p) = (u32_at(4), 8);
        let mut m = HashMap::with_capacity(n);
        for _ in 0..n {
            let l = d[p] as usize;
            let k = std::str::from_utf8(&d[p + 1..p + 1 + l]).unwrap();
            let (off, len) = (u32_at(p + 1 + l), u32_at(p + 5 + l));
            m.insert(k, &d[off..off + len]);
            p += 9 + l;
        }
        m
    })
}

fn lookup_emoji(g: &str) -> Option<&'static [u8]> { emoji_index().get(emoji_key(g).as_str()).copied() }

/// Décode un PNG et le redimensionne en moyennant les pixels (RGBA prémultiplié) sur un carré de `side` pixels.
fn decode_png(data: &[u8], side: usize) -> Option<Pic> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut rd = dec.read_info().ok()?;
    let mut buf = vec![0u8; rd.output_buffer_size()];
    let info = rd.next_frame(&mut buf).ok()?;
    let (sw, sh) = (info.width as usize, info.height as usize);
    let n = info.color_type.samples();
    let src = |x: usize, y: usize| -> [f32; 4] {
        let p = &buf[(y * sw + x) * n..][..n];
        let (r, g, b, a) = match info.color_type {
            png::ColorType::Rgba => (p[0], p[1], p[2], p[3]),
            png::ColorType::Rgb => (p[0], p[1], p[2], 255),
            png::ColorType::GrayscaleAlpha => (p[0], p[0], p[0], p[1]),
            _ => (p[0], p[0], p[0], 255),
        };
        let a = a as f32 / 255.0;
        [r as f32 * a, g as f32 * a, b as f32 * a, a * 255.0]
    };
    let mut px = vec![0u8; side * side * 4];
    let (kx, ky) = (sw as f32 / side as f32, sh as f32 / side as f32);
    for y in 0..side {
        let (y0, y1) = (y as f32 * ky, (y + 1) as f32 * ky);
        for x in 0..side {
            let (x0, x1) = (x as f32 * kx, (x + 1) as f32 * kx);
            let (mut acc, mut wsum) = ([0f32; 4], 0f32);
            for sy in (y0.floor() as usize)..(y1.ceil() as usize).min(sh) {
                let wy = ((sy + 1) as f32).min(y1) - (sy as f32).max(y0);
                for sx in (x0.floor() as usize)..(x1.ceil() as usize).min(sw) {
                    let w = wy * (((sx + 1) as f32).min(x1) - (sx as f32).max(x0));
                    let v = src(sx, sy);
                    for k in 0..4 { acc[k] += v[k] * w; }
                    wsum += w;
                }
            }
            if wsum > 0.0 { for k in 0..4 { px[(y * side + x) * 4 + k] = (acc[k] / wsum + 0.5).min(255.0) as u8; } }
        }
    }
    Some(Pic { w: side, h: side, px })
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

/// Emoji à dessiner : abscisse, ligne affichée, taille du texte, image.
#[derive(Clone, Copy)]
struct Emo { x: f32, row: u16, size: f32, png: &'static [u8], a: f32 }

/// Largeur d'un emoji, et taille de son image, relatives à la taille du texte.
const EMO_ADV: f32 = 1.2;
const EMO_SIDE: f32 = 1.12;

#[derive(Clone, Copy, PartialEq)]
enum SegK { Mark, Code, Under, Strike, LinkUnder }
#[derive(Clone, Copy)]
struct Seg { row: u16, x0: f32, x1: f32, k: SegK, col: Rgb, a: f32, size: f32 }

pub struct LineLayout {
    /// Hauteur totale, marges comprises.
    pub h: f32,
    pub rows: Vec<Row>,
    pub stops: Vec<Stop>,
    /// Indice du premier arrêt de chaque ligne affichée (plus un dernier élément : le nombre d'arrêts) : les recherches
    /// restent rapides sur une ligne immense (texte collé sans retour à la ligne).
    row_stop: Vec<u32>,
    glyphs: Vec<G>,
    emos: Vec<Emo>,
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

struct It { byte: usize, adv: f32, g: Option<(u8, GlyphId, f32, Rgb, f32)>, emo: Option<&'static [u8]>, space: bool, ch: char, st: St }

/// Espaces insécables (français : « Bonjour ! », 10 000) : elles ont une largeur mais ne permettent pas de couper.
fn no_break(c: char) -> bool { matches!(c, '\u{A0}' | '\u{202F}' | '\u{2007}') }
/// Ponctuation qui ne commence jamais une ligne, et ouvrante qui ne la termine jamais (même séparées par une espace).
fn closer(c: char) -> bool { matches!(c, '!' | '?' | ':' | ';' | '»' | ')' | ']' | '}' | '…' | '%' | ',' | '.') }
fn opener(c: char) -> bool { matches!(c, '«' | '(' | '[' | '{') }

/// Met en page une ligne analysée sur `width` pixels.
pub fn layout(fonts: &mut Fonts, text: &str, m: &md::Line, th: &Theme, width: f32, first: bool) -> LineLayout {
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

    // 1. Suite de glyphes sans retour à la ligne. On avance par amas de caractères (graphèmes) :
    // un emoji, même formé de plusieurs caractères, est un seul élément.
    let mut items: Vec<It> = Vec::with_capacity(text.len());
    let mut prev: Option<(u8, GlyphId, f32)> = None;
    for sp in &m.spans {
        let st = sp.st;
        for (gi, gr) in text[sp.start..sp.end].grapheme_indices(true) {
            let g0 = sp.start + gi;
            if st.hide {
                items.extend(gr.char_indices().map(|(j, ch)| It { byte: g0 + j, adv: 0.0, g: None, emo: None, space: false, ch, st }));
                continue;
            }
            if let Some(png) = fonts.emoji(gr) {
                items.push(It { byte: g0, adv: (size * EMO_ADV).round(), g: None, emo: Some(png), space: false, ch: '\u{1F600}', st });
                items.extend(gr.char_indices().skip(1).map(|(j, ch)| It { byte: g0 + j, adv: 0.0, g: None, emo: None, space: false, ch, st }));
                prev = None;
                continue;
            }
            for (j, c) in gr.char_indices() {
                let byte = g0 + j;
                if invisible(c) { items.push(It { byte, adv: 0.0, g: None, emo: None, space: false, ch: c, st }); continue; }
                let face = Fonts::face_for(&st);
                let sz = if st.code { size * 0.9 } else { size };
                let (face, id) = fonts.glyph(face, if c == '\t' { ' ' } else { c });
                let (mut adv, units) = {
                    let f = &fonts.faces[face as usize];
                    let s = f.as_scaled(sc(f, sz));
                    (s.h_advance(id), s.h_scale_factor())
                };
                if c == '\t' { adv *= 4.0; }
                if let Some((pf, pid, psz)) = prev {
                    // Crénage (« AV », « Te », « y. ») : avance du glyphe précédent ajustée.
                    if pf == face && psz == sz {
                        let k = fonts.kern(face, pid, id) * units;
                        if let Some(last) = items.iter_mut().rev().find(|t| t.g.is_some() || t.space) { last.adv += k; }
                    }
                }
                prev = Some((face, id, sz));
                let (col, a) = if st.hl { ([0x1d, 0x1d, 0x1f], 1.0) }
                    else if st.link { (th.link, 1.0) }
                    else if st.dim { (th.ink, if th.dark { 0.55 } else { 0.5 }) }
                    else { (th.ink, 1.0) };
                let space = c.is_whitespace();
                items.push(It { byte, adv, g: (!space).then_some((face, id, sz, col, a)), emo: None, space, ch: c, st });
            }
        }
    }

    // 2. Coupure en lignes affichées : après les espaces, sinon au caractère.
    // Les lignes suivantes d'un élément de liste s'alignent sur son texte (retrait suspendu).
    let hang_x = x0 + items.iter().take_while(|t| t.byte < m.hang).map(|t| t.adv).sum::<f32>();
    let cont_x0 = if m.hang > 0 && hang_x < max_x * 0.5 { hang_x } else { x0 };
    // Caractère visible voisin (les marqueurs masqués, de largeur nulle, ne comptent pas).
    let visible = |t: &It| t.adv > 0.0 || t.g.is_some();
    // Bornée : une ligne de 100 000 espaces collées ne doit pas coûter un temps quadratique.
    let next_ch = |i: usize| items[i + 1..].iter().take(8).find(|t| visible(t) && !t.space).map(|t| t.ch);
    let prev_ch = |i: usize| items[..i].iter().rev().take(8).find(|t| visible(t) && !t.space).map(|t| t.ch);
    let mut breaks = vec![0usize];
    let (mut x, mut last_break) = (x0, None::<usize>);
    for i in 0..items.len() {
        let it = &items[i];
        if it.space && !no_break(it.ch) {
            x += it.adv;
            // Pas de coupure qui laisserait « ! », « » » ou « : » en début de ligne, ni « « » en fin de ligne.
            if !next_ch(i).is_some_and(closer) && !prev_ch(i).is_some_and(opener) { last_break = Some(i + 1); }
            continue;
        }
        let rx0 = if breaks.len() > 1 { cont_x0 } else { x0 };
        if (it.g.is_some() || it.emo.is_some() || it.space) && x + it.adv > max_x && x > rx0 + 0.5 {
            let row_start = *breaks.last().unwrap();
            let b = match last_break { Some(b) if b > row_start && b <= i => b, _ => i };
            breaks.push(b);
            x = cont_x0 + items[b..i].iter().map(|t| t.adv).sum::<f32>();
            last_break = None;
        }
        x += it.adv;
        // Coupure possible après un trait d'union entre deux lettres (mot-clé), un tiret long, ou une barre oblique
        // d'adresse (pas entre les deux de « https:// »).
        let after = match it.ch {
            '-' | '\u{2010}' => prev_ch(i).is_some_and(char::is_alphanumeric) && next_ch(i).is_some_and(char::is_alphabetic),
            '\u{2013}' | '\u{2014}' => next_ch(i).is_some(),
            '/' => i + 1 < items.len() && items[i + 1].ch != '/' && !items[i + 1].space,
            _ => false,
        };
        if after && it.g.is_some() { last_break = Some(i + 1); }
    }

    // 3. Positions.
    let (asc, desc) = fonts.metrics(Fonts::face_for(&md::PLAIN), size);
    let hidden_fence = code_blk && !m.spans.is_empty() && m.spans.iter().all(|s| s.st.hide);
    let rh = if hidden_fence { (px * 0.5).round() } else { (size * if m.heading > 0 { 1.3 } else { LH }).round().max((asc + desc).ceil()) };
    let mut rows = vec![];
    let mut stops = Vec::with_capacity(items.len() + 2);
    let mut glyphs = Vec::with_capacity(items.len());
    let mut emos = vec![];
    let mut segs: Vec<Seg> = vec![];
    let mut links = vec![];
    let mut row_stop = Vec::with_capacity(breaks.len() + 1);
    for (r, w) in breaks.iter().enumerate() {
        row_stop.push(stops.len() as u32);
        let y = pad_top + r as f32 * rh;
        let rx0 = if r > 0 { cont_x0 } else { x0 };
        rows.push(Row { y, h: rh, base: (y + (rh - asc - desc) / 2.0 + asc).round(), x0: rx0 });
        let end = breaks.get(r + 1).copied().unwrap_or(items.len());
        let mut x = rx0;
        for it in &items[*w..end] {
            stops.push(Stop { byte: it.byte, x: x.min(max_x), row: r as u16, eol: false });
            if let Some((face, id, sz, col, a)) = it.g { glyphs.push(G { x, row: r as u16, face, id: id.0, size: sz, col, a }); }
            if let Some(png) = it.emo { emos.push(Emo { x, row: r as u16, size, png, a: if it.st.dim { if th.dark { 0.55 } else { 0.5 } } else { 1.0 } }); }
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
    row_stop.push(stops.len() as u32);
    // Les espaces en fin de ligne affichée ne doivent pas dépasser à l'écran.
    for s in &mut segs { s.x1 = s.x1.min(max_x + 1.0); }
    // Liens : rectangles cliquables par ligne affichée.
    for l in &m.links {
        for (r, row) in rows.iter().enumerate() {
            let mut xs = stops[row_stop[r] as usize..row_stop[r + 1] as usize].iter().filter(|s| s.byte >= l.start && s.byte <= l.end).map(|s| s.x);
            if let Some(a) = xs.next() {
                let b = xs.last().unwrap_or(a);
                if b - a > 1.0 { links.push((Rect { x: a, y: row.y, w: b - a, h: row.h }, l.url.clone())); }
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
    LineLayout { h, rows, stops, row_stop, glyphs, emos, segs, deco: m.deco, level: m.level, links, check, unit, width }
}

impl LineLayout {
    /// Arrêts de la ligne affichée `r`.
    fn row_stops(&self, r: usize) -> &[Stop] {
        let r = r.min(self.rows.len().saturating_sub(1));
        match (self.row_stop.get(r), self.row_stop.get(r + 1)) {
            (Some(&a), Some(&b)) => &self.stops[a as usize..b as usize],
            _ => &[],
        }
    }

    /// Abscisse et ligne affichée de l'octet `byte` ; `upstream` : fin de ligne affichée plutôt que début de la suivante.
    /// Les arrêts sont rangés par octet croissant : recherche dichotomique.
    pub fn caret(&self, byte: usize, upstream: bool) -> (f32, usize) {
        let i = self.stops.partition_point(|s| s.byte < byte);
        let mut found: Option<&Stop> = None;
        for s in self.stops[i..].iter().take_while(|s| s.byte == byte) {
            if s.eol == upstream { return (s.x, s.row as usize); }
            found.get_or_insert(s);
        }
        let s = found.or_else(|| self.stops[..i].last()).or(self.stops.last());
        s.map_or((0.0, 0), |s| (s.x, s.row as usize))
    }

    /// Octet le plus proche du point (x, y relatif au haut de la ligne) et s'il est en fin de ligne affichée.
    pub fn hit(&self, x: f32, y: f32) -> (usize, bool) {
        let r = self.rows.partition_point(|r| r.y <= y).saturating_sub(1);
        let mut best: Option<(f32, &Stop)> = None;
        for s in self.row_stops(r) {
            let d = (s.x - x).abs();
            // À égalité (marqueurs masqués), on préfère la position la plus à droite dans le texte.
            if best.is_none_or(|(bd, _)| d <= bd + 0.01) { best = Some((d, s)); }
        }
        best.map_or((0, false), |(_, s)| (s.byte, s.eol))
    }

    /// Octet de début et de fin de la ligne affichée `r`.
    pub fn row_bounds(&self, r: usize) -> (usize, usize) {
        let st = self.row_stops(r);
        let a = st.first().map_or(0, |s| s.byte);
        (a, st.last().map_or(a, |s| s.byte))
    }

    /// Abscisses de début et de fin de la ligne affichée `r`.
    pub fn row_x(&self, r: usize) -> (f32, f32) {
        let st = self.row_stops(r);
        let a = st.first().map_or(0.0, |s| s.x);
        (a, st.last().map_or(a, |s| s.x))
    }
}

/// Image RGB opaque dans laquelle on dessine.
pub struct Canvas<'a> { pub w: usize, pub h: usize, pub data: &'a mut [u8] }

impl Canvas<'_> {
    pub fn clear(&mut self, c: Rgb) { for p in self.data.chunks_exact_mut(3) { p.copy_from_slice(&c); } }

    /// Mélange la couleur `c` au pixel (x, y) avec la couverture `a` (0 à 1).
    #[inline]
    fn blend(&mut self, x: usize, y: usize, c: Rgb, a: f32) { self.mix(x, y, c, (a * 256.0 + 0.5) as u32); }

    /// Même chose avec la couverture en 256e (0 à 256), sans calcul flottant.
    #[inline]
    fn mix(&mut self, x: usize, y: usize, c: Rgb, k: u32) {
        let i = (y * self.w + x) * 3;
        let p = &mut self.data[i..i + 3];
        for j in 0..3 { p[j] = (p[j] as i32 + ((c[j] as i32 - p[j] as i32) * k as i32 + 128 >> 8)) as u8; }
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

    fn glyph(&mut self, b: &Bmp, x: i32, y: i32, c: Rgb, a: f32, clip: (i32, i32), lut: &[u8; 256]) {
        let a = (a * 256.0) as u32;
        for gy in 0..b.h {
            let py = y + b.top + gy as i32;
            if py < clip.0.max(0) || py >= clip.1.min(self.h as i32) { continue; }
            let x0 = x + b.left;
            // Plage de colonnes visibles de la ligne du glyphe.
            let (gx0, gx1) = ((-x0).max(0) as usize, ((self.w as i32 - x0).max(0) as usize).min(b.w));
            for gx in gx0..gx1 {
                let cov = lut[b.cov[gy * b.w + gx] as usize] as u32;
                if cov != 0 { self.mix((x0 + gx as i32) as usize, py as usize, c, (cov * a + 127) / 255); }
            }
        }
    }

    /// Emoji (RGBA prémultiplié) dont le coin haut-gauche est en (x, y).
    fn pic(&mut self, p: &Pic, x: i32, y: i32, a: f32, clip: (i32, i32)) {
        for gy in 0..p.h {
            let py = y + gy as i32;
            if py < clip.0.max(0) || py >= clip.1.min(self.h as i32) { continue; }
            for gx in 0..p.w {
                let px = x + gx as i32;
                if px < 0 || px >= self.w as i32 { continue; }
                let s = &p.px[(gy * p.w + gx) * 4..][..4];
                if s[3] == 0 { continue; }
                let inv = 1.0 - s[3] as f32 / 255.0 * a;
                let i = (py as usize * self.w + px as usize) * 3;
                for k in 0..3 { self.data[i + k] = (self.data[i + k] as f32 * inv + s[k] as f32 * a + 0.5).min(255.0) as u8; }
            }
        }
    }
}

fn luma(c: Rgb) -> f32 { 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32 }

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
    // Lignes affichées hors de la zone à dessiner (ligne immense, en partie visible) : rien à faire.
    let out = |r: u16| { let row = l.rows[r as usize]; oy + row.y > clip.1 as f32 + row.h || oy + row.y + 2.0 * row.h < clip.0 as f32 };
    // Texte : courbe de contraste selon que l'encre est foncée ou claire (texte surligné en noir sur papier sombre).
    let (lut_dark, lut_light) = (fonts.lut_dark_ink, fonts.lut_light_ink);
    for g in &l.glyphs {
        if out(g.row) { continue; }
        let row = l.rows[g.row as usize];
        let x = ox + g.x;
        let xi = x.floor();
        let sub = ((x - xi) * 4.0) as u8 & 3;
        let k = GKey { face: g.face, id: g.id, size: (g.size * 64.0) as u32, sub };
        let y = (oy + row.base).round() as i32;
        let lut = if luma(g.col) < 128.0 { &lut_dark } else { &lut_light };
        cv.glyph(fonts.bmp(k), xi as i32, y, g.col, g.a, clip, lut);
    }
    // Emojis.
    for e in &l.emos {
        if out(e.row) { continue; }
        let side = (e.size * EMO_SIDE).round();
        let row = l.rows[e.row as usize];
        let x = (ox + e.x + (e.size * EMO_ADV).round() / 2.0 - side / 2.0).round() as i32;
        let y = (oy + row.base + e.size * 0.17 - side).round() as i32;
        if let Some(p) = fonts.pic(e.png, side as u32) { cv.pic(p, x, y, e.a, clip); }
    }
    // Traits (souligné, barré, liens).
    for s in l.segs.iter().filter(|s| !matches!(s.k, SegK::Mark | SegK::Code)) {
        let row = l.rows[s.row as usize];
        let t = (s.size * 0.065).max(1.0);
        let y = match s.k { SegK::Strike => row.base - s.size * 0.3, _ => row.base + s.size * 0.14 };
        cv.rrect(Rect { x: ox + s.x0, y: oy + y, w: s.x1 - s.x0, h: t }, 0.0, s.col, s.a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(px: f32) -> Theme { Theme { px, ink: [0x1d, 0x1d, 0x1f], paper: [0xFF, 0xF1, 0xA6], accent: [0, 0x7a, 0xff], link: [0x0a, 0x5c, 0xd0], mark: [0xff, 0xe0, 0x5c], dark: false } }

    /// Dessine `lines` et renvoie l'image (largeur, hauteur, RGB).
    fn render(lines: &[&str], px: f32, w: usize) -> (usize, usize, Vec<u8>) {
        let mut fonts = Fonts::load();
        let th = theme(px);
        let fences = md::fences(lines);
        let lays: Vec<_> = lines.iter().enumerate().map(|(i, l)| layout(&mut fonts, l, &md::parse(l, fences[i], false, false), &th, w as f32 - 32.0, i == 0)).collect();
        let h = lays.iter().map(|l| l.h).sum::<f32>() as usize + 24;
        let mut data = vec![0u8; w * h * 3];
        let mut cv = Canvas { w, h, data: &mut data };
        cv.clear(th.paper);
        let mut y = 8.0;
        for l in &lays { draw(&mut fonts, &mut cv, l, 16.0, y, &th, None, (0, h as i32)); y += l.h; }
        (w, h, data)
    }

    #[test]
    fn emoji_sequences_are_single_items() {
        let mut f = Fonts::load();
        for g in ["😀", "👍🏽", "🇫🇷", "👨\u{200D}👩\u{200D}👧", "❤\u{FE0F}", "✔\u{FE0F}", "1\u{FE0F}\u{20E3}"] { assert!(f.emoji(g).is_some(), "{g:?}"); }
        for g in ["a", "é", "©", "→", "1", "#"] { assert!(f.emoji(g).is_none(), "{g:?}"); }
        let smile = f.emoji("😀").unwrap();
        assert!(f.pic(smile, 20).is_some_and(|p| p.px.chunks(4).any(|c| c[3] == 255)));
    }

    #[test]
    fn every_packed_emoji_is_recognized() {
        let mut f = Fonts::load();
        let keys: Vec<&str> = emoji_index().keys().copied().collect();
        assert!(keys.len() > 3900);
        for k in keys {
            let g: String = k.split('-').map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()).collect();
            // Saisi tel quel, ou avec U+FE0F après le premier caractère (symboles à présentation texte par défaut).
            let c0 = g.chars().next().unwrap();
            let fe: String = std::iter::once(c0).chain(['\u{FE0F}']).chain(g.chars().skip(1)).collect();
            assert!(f.emoji(&g).is_some() || f.emoji(&fe).is_some(), "{k}");
        }
    }

    #[test]
    fn emoji_stops_stay_on_cluster_boundaries() {
        let mut f = Fonts::load();
        let t = "a👍🏽b";
        let m = md::parse(t, None, false, false);
        let l = layout(&mut f, t, &m, &theme(16.0), 300.0, true);
        // Le curseur ne peut se poser qu'avant ou après l'emoji ; cliquer dessus choisit l'un ou l'autre.
        let (x1, _) = l.caret(1, false);
        let (x2, _) = l.caret(9, false);
        assert!(x2 - x1 > 10.0);
        assert_eq!(l.hit(x1 + 2.0, 5.0).0, 1);
        assert_eq!(l.hit(x2 - 2.0, 5.0).0, 9);
    }

    #[test]
    fn opentype_kerning_is_applied() {
        let mut f = Fonts::load();
        let (a, v, b) = (f.glyph(0, 'A').1, f.glyph(0, 'V').1, f.glyph(0, 'B').1);
        assert!(f.kern(0, a, v) < -10.0, "Inter crène « AV » dans sa table GPOS");
        assert!(f.kern(0, a, b) == 0.0);
        let w = |t: &str, f: &mut Fonts| layout(f, t, &md::parse(t, None, false, false), &theme(16.0), 1000.0, false).row_x(0).1;
        assert!(w("AVAV", &mut f) < w("AVAV", &mut Fonts { gpos: vec![], ..Fonts::load() }) - 1.0);
    }

    /// Texte de chaque ligne affichée après mise en page sur `width` pixels.
    fn rows_of(t: &str, width: f32) -> Vec<String> {
        let mut f = Fonts::load();
        let l = layout(&mut f, t, &md::parse(t, None, false, false), &theme(16.0), width, false);
        (0..l.rows.len()).map(|r| { let (a, b) = l.row_bounds(r); t[a..b].to_string() }).collect()
    }

    #[test]
    fn line_breaking_rules() {
        // Espace insécable avant « ! » : jamais séparés ; espace ordinaire avant « ? » : pas de « ? » en début de ligne.
        for t in ["Bonjour tout le monde\u{A0}!", "Bonjour tout le monde ?"] {
            for w in [90.0, 110.0, 130.0, 150.0, 170.0, 190.0] {
                for r in rows_of(t, w) { assert!(!r.starts_with(['!', '?', '\u{A0}']), "{t:?} sur {w} : {r:?}"); }
            }
        }
        // Trait d'union : coupure après lui plutôt qu'au milieu d'un mot.
        let r = rows_of("un mot-clé important", 72.0);
        assert!(r.iter().any(|r| r.ends_with("mot-")), "{r:?}");
        // Adresse : coupure après une barre oblique, jamais entre les deux de « https:// ».
        let r = rows_of("https://exemple.fr/chemin/vers/une/page", 120.0);
        assert!(r.len() > 1 && r.iter().all(|r| !r.ends_with("https:/")) && r[0].ends_with('/'), "{r:?}");
    }

    #[test]
    fn long_line_lookups_match_scan() {
        // Ligne immense sans espace (texte collé) : les recherches dichotomiques donnent les mêmes résultats qu'un parcours.
        let mut f = Fonts::load();
        let t: String = "abc**gras** déf 😀 ".repeat(150) + &"x".repeat(3000);
        let l = layout(&mut f, &t, &md::parse(&t, None, false, false), &theme(16.0), 300.0, false);
        assert!(l.rows.len() > 40);
        for byte in (0..t.len()).filter(|b| t.is_char_boundary(*b)).step_by(7) {
            for up in [false, true] {
                let scan = l.stops.iter().find(|s| s.byte == byte && s.eol == up).or_else(|| l.stops.iter().find(|s| s.byte == byte))
                    .or_else(|| l.stops.iter().rev().find(|s| s.byte <= byte)).unwrap();
                assert_eq!(l.caret(byte, up), (scan.x, scan.row as usize), "octet {byte}");
            }
        }
        for r in 0..l.rows.len() {
            let mut it = l.stops.iter().filter(|s| s.row as usize == r);
            let first = it.next().unwrap();
            assert_eq!(l.row_bounds(r), (first.byte, it.last().unwrap_or(first).byte));
            let y = l.rows[r].y + 2.0;
            assert_eq!(l.hit(-5.0, y).0, first.byte);
        }
    }

    /// Mesures : `STICKIT_BENCH=1 cargo test --release bench -- --nocapture`.
    #[test]
    fn bench() {
        if std::env::var_os("STICKIT_BENCH").is_none() { return; }
        let line = "Un post-it **sombre** avec du ==surlignage== et un [lien](https://exemple.fr), des mots pour faire une ligne un peu longue 😀 fin.";
        let lines: Vec<&str> = std::iter::repeat_n(line, 1000).collect();
        let mut fonts = Fonts::load();
        let th = theme(24.0);
        let t = std::time::Instant::now();
        let lays: Vec<_> = lines.iter().enumerate().map(|(i, l)| layout(&mut fonts, l, &md::parse(l, None, false, false), &th, 600.0, i == 0)).collect();
        println!("mise en page de 1000 lignes : {:?} ({:?} par ligne)", t.elapsed(), t.elapsed() / 1000);
        let (w, h) = (640usize, 720usize);
        let mut data = vec![0u8; w * h * 3];
        for round in 0..3 {
            let t = std::time::Instant::now();
            let mut cv = Canvas { w, h, data: &mut data };
            cv.clear(th.paper);
            let mut y = 0.0;
            for l in lays.iter().take(12) { draw(&mut fonts, &mut cv, l, 16.0, y, &th, None, (0, h as i32)); y += l.h; }
            println!("dessin de la page (essai {round}) : {:?}", t.elapsed());
        }
        let t = std::time::Instant::now();
        let m = md::parse(lines[0], None, true, false);
        let _ = layout(&mut fonts, lines[0], &m, &th, 600.0, false);
        println!("une ligne rééditée : {:?}", t.elapsed());
    }

    /// Aperçu visuel : `STICKIT_PREVIEW=chemin.ppm cargo test preview -- --nocapture`.
    #[test]
    fn preview() {
        let Some(out) = std::env::var_os("STICKIT_PREVIEW") else { return };
        let lines = ["# Titre 😀 avec emoji", "", "Bonjour 👋 le monde 🌍 — ça va ? 👍🏽 🇫🇷 ❤️ ✔️ 1️⃣", "Famille 👨‍👩‍👧 et **gras 🔥** et ==surligné 🎉==", "- [ ] Tâche 📌 à faire", "- [x] Fait ✅", "Symboles : → ← ↑ © ™ ½ ≠ ★ ☀ ♥ 日本語 한국어",
            "Un très long texte avec des emojis 😀😃😄😁😆😅🤣😂🙂🙃 qui passe à la ligne pour tester le retour"];
        let (w, h, data) = render(&lines, 15.0 * 1.5, 640);
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        ppm.extend(data);
        std::fs::write(out, ppm).unwrap();
    }
}
