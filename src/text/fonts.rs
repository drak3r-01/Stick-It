//! Fonts: which glyph draws a character, how wide it is, its kerning, and its bitmap. All of it is cached.
use super::emoji::EmojiImages;
use crate::editor::markdown::Style;
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Mutex, PoisonError};

/// Fonts embedded in the application.
static EMBEDDED: [&[u8]; 5] = [
    include_bytes!("../../assets/fonts/Inter-Regular.otf"),
    include_bytes!("../../assets/fonts/Inter-Bold.otf"),
    include_bytes!("../../assets/fonts/Inter-Italic.otf"),
    include_bytes!("../../assets/fonts/Inter-BoldItalic.otf"),
    include_bytes!("../../assets/fonts/Mono-Regular.ttf"),
];
/// Indices in `EMBEDDED`; the bold and italic faces are at `REGULAR + bold + 2 * italic`.
const REGULAR: u8 = 0;
const MONOSPACE: u8 = 4;

/// Horizontal positions are rounded to a quarter of a pixel: each glyph has at most four bitmaps per size.
const SUBPIXEL_STEPS: f32 = 4.0;
const MAX_CACHED_BITMAPS: usize = 6_000;
const MAX_CACHED_PAIRS: usize = 50_000;

/// Gives the embedded fonts to Slint, for the text of the interface. Must be called before creating a window.
pub fn register_interface_fonts() {
    use slint::fontique_012::{fontique::Blob, shared_collection};
    let interface_only: [&[u8]; 2] = [
        include_bytes!("../../assets/fonts/Inter-Medium.otf"),
        include_bytes!("../../assets/fonts/Inter-SemiBold.otf"),
    ];
    let inter = &EMBEDDED[..MONOSPACE as usize];
    let mut collection = shared_collection();
    for data in inter.iter().copied().chain(interface_only) {
        collection.register_fonts(Blob::new(std::sync::Arc::new(data)), None);
    }
}

/// Fonts of the system that may contain `c`, when the embedded ones do not. Only the likely ones: some weigh 20 MB.
fn fallback_fonts(c: char) -> &'static [&'static str] {
    match c as u32 {
        // Korean.
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => &[
            "C:\\Windows\\Fonts\\malgun.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
        ],
        // Chinese and Japanese.
        0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF => &[
            "C:\\Windows\\Fonts\\YuGothR.ttc",
            "C:\\Windows\\Fonts\\msyh.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        ],
        _ => &[
            "C:\\Windows\\Fonts\\seguisym.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\LeelawUI.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
            "/System/Library/Fonts/Apple Symbols.ttf",
        ],
    }
}

/// Glyph of a character. Widths are relative to the font size.
#[derive(Clone, Copy)]
pub struct Glyph {
    pub face: u8,
    pub id: u16,
    pub advance: f32,
}

/// Identifies the bitmap of a glyph.
#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct BitmapKey {
    face: u8,
    subpixel: u8,
    id: u16,
    /// Font size in 64ths of a pixel.
    size: u32,
}

/// Coverage (0 to 255) of each pixel of a glyph, relative to its origin on the baseline.
pub struct Bitmap {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub coverage: Vec<u8>,
}

type KerningTable = ttf_parser::opentype_layout::LayoutTable<'static>;

pub struct Fonts {
    /// The embedded fonts, then the ones of the system, loaded on demand.
    faces: Vec<FontRef<'static>>,
    /// Face of each system font already looked for; `None` when it does not exist here.
    system_faces: HashMap<&'static str, Option<u8>>,
    glyphs: HashMap<(u8, char), Glyph, FastHash>,
    bitmaps: HashMap<BitmapKey, Bitmap, FastHash>,
    /// Kerning of the embedded fonts: Inter only has it in its OpenType GPOS table, which ab_glyph does not read.
    kerning_tables: Vec<Option<(KerningTable, Vec<u16>)>>,
    kerning_pairs: HashMap<(u8, u16, u16), f32, FastHash>,
    pub emoji_images: EmojiImages,
}

impl Fonts {
    pub fn load() -> Self {
        let faces = EMBEDDED.iter().map(|data| FontRef::try_from_slice(data).expect("embedded font")).collect();
        let kerning_table = |data: &&'static [u8]| {
            let table = ttf_parser::Face::parse(data, 0).ok()?.tables().gpos?;
            let lookups = kerning_lookups(&table);
            Some((table, lookups))
        };
        Fonts {
            faces,
            system_faces: HashMap::new(),
            glyphs: HashMap::default(),
            bitmaps: HashMap::default(),
            kerning_tables: EMBEDDED.iter().map(kerning_table).collect(),
            kerning_pairs: HashMap::default(),
            emoji_images: EmojiImages::default(),
        }
    }

    pub fn face_for(style: &Style) -> u8 {
        if style.code { MONOSPACE } else { REGULAR + style.bold as u8 + 2 * style.italic as u8 }
    }

    /// Glyph of `c` in `face`, or in another font if this one does not have it.
    pub fn glyph(&mut self, face: u8, c: char) -> Glyph {
        if let Some(glyph) = self.glyphs.get(&(face, c)) {
            return *glyph;
        }
        let (face_found, id) = self.find_glyph(face, c);
        let font = &self.faces[face_found as usize];
        let glyph = Glyph { face: face_found, id: id.0, advance: font.h_advance_unscaled(id) / units_per_em(font) };
        self.glyphs.insert((face, c), glyph);
        glyph
    }

    /// Do the embedded or system fonts have a drawing for this character?
    pub fn has_glyph(&mut self, c: char) -> bool {
        self.glyph(REGULAR, c).id != 0
    }

    fn find_glyph(&mut self, face: u8, c: char) -> (u8, GlyphId) {
        for face in [face, REGULAR, MONOSPACE] {
            let id = self.faces[face as usize].glyph_id(c);
            if id.0 != 0 {
                return (face, id);
            }
        }
        if !c.is_whitespace() && !c.is_control() {
            for path in fallback_fonts(c) {
                let Some(face) = self.system_face(path) else { continue };
                let id = self.faces[face as usize].glyph_id(c);
                if id.0 != 0 {
                    return (face, id);
                }
            }
        }
        (face, GlyphId(0))
    }

    fn system_face(&mut self, path: &'static str) -> Option<u8> {
        if let Some(face) = self.system_faces.get(path) {
            return *face;
        }
        let font = system_font(path).and_then(|data| FontRef::try_from_slice_and_index(data, 0).ok());
        let face = font.map(|font| {
            self.faces.push(font);
            self.faces.len() as u8 - 1
        });
        self.system_faces.insert(path, face);
        face
    }

    /// Space to add between two glyphs of the same face ("AV" are closer than "AB"), relative to the font size.
    pub fn kerning(&mut self, face: u8, left: u16, right: u16) -> f32 {
        let font = &self.faces[face as usize];
        let Some(Some((table, lookups))) = self.kerning_tables.get(face as usize) else {
            return font.kern_unscaled(GlyphId(left), GlyphId(right)) / units_per_em(font);
        };
        if self.kerning_pairs.len() > MAX_CACHED_PAIRS {
            self.kerning_pairs.clear();
        }
        *self
            .kerning_pairs
            .entry((face, left, right))
            .or_insert_with(|| pair_adjustment(table, lookups, left, right) as f32 / units_per_em(font))
    }

    /// Height above and below the baseline, in pixels.
    pub fn ascent_descent(&self, size: f32) -> (f32, f32) {
        let font = &self.faces[REGULAR as usize];
        let scaled = font.as_scaled(scale_for(font, size));
        (scaled.ascent(), -scaled.descent())
    }

    /// Bitmap of a glyph whose origin is at `x`, and the whole pixel its `left` is relative to.
    pub fn bitmap(&mut self, face: u8, id: u16, size: f32, x: f32) -> (&Bitmap, i32) {
        let pixel = x.floor();
        let subpixel = ((x - pixel) * SUBPIXEL_STEPS) as u8 & 3;
        let key = BitmapKey { face, subpixel, id, size: (size * 64.0) as u32 };
        let Fonts { faces, bitmaps, .. } = self;
        if bitmaps.len() > MAX_CACHED_BITMAPS {
            bitmaps.clear();
        }
        (bitmaps.entry(key).or_insert_with(|| rasterize(&faces[face as usize], key)), pixel as i32)
    }

    #[cfg(test)]
    pub fn without_kerning() -> Self {
        Fonts { kerning_tables: vec![], ..Fonts::load() }
    }
}

/// Content of a font of the system. It is kept until the application stops, hence the leak: printing, on another
/// thread, uses the same one.
fn system_font(path: &'static str) -> Option<&'static [u8]> {
    static LOADED: Mutex<BTreeMap<&str, Option<&[u8]>>> = Mutex::new(BTreeMap::new());
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    *loaded.entry(path).or_insert_with(|| Some(Box::leak(std::fs::read(path).ok()?.into_boxed_slice())))
}

fn units_per_em(font: &FontRef) -> f32 {
    font.units_per_em().unwrap_or(1000.0)
}

/// ab_glyph scale for a font size in the sense of CSS.
fn scale_for(font: &FontRef, size: f32) -> PxScale {
    PxScale::from(size * font.height_unscaled() / units_per_em(font))
}

fn rasterize(font: &FontRef, key: BitmapKey) -> Bitmap {
    let offset = ab_glyph::point(key.subpixel as f32 / SUBPIXEL_STEPS, 0.0);
    let glyph = GlyphId(key.id).with_scale_and_position(scale_for(font, key.size as f32 / 64.0), offset);
    let Some(outline) = font.outline_glyph(glyph) else {
        return Bitmap { left: 0, top: 0, width: 0, height: 0, coverage: vec![] };
    };
    let bounds = outline.px_bounds();
    let (width, height) = (bounds.width() as usize, bounds.height() as usize);
    let mut coverage = vec![0u8; width * height];
    outline.draw(|x, y, amount| {
        if let Some(pixel) = coverage.get_mut(y as usize * width + x as usize) {
            *pixel = (amount.min(1.0) * 255.0 + 0.5) as u8;
        }
    });
    Bitmap { left: bounds.min.x as i32, top: bounds.min.y as i32, width, height, coverage }
}

// ---------- OpenType kerning ----------

/// Lookups of the `kern` feature, in the order of the table.
fn kerning_lookups(table: &KerningTable) -> Vec<u16> {
    let kern = ttf_parser::Tag::from_bytes(b"kern");
    let features = table.features.into_iter().filter(|feature| feature.tag == kern);
    let mut lookups: Vec<u16> = features.flat_map(|feature| feature.lookup_indices.into_iter()).collect();
    lookups.sort_unstable();
    lookups.dedup();
    lookups
}

/// Change of the width of `left` when followed by `right`, in font units.
fn pair_adjustment(table: &KerningTable, lookups: &[u16], left: u16, right: u16) -> i16 {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let (left, right) = (ttf_parser::GlyphId(left), ttf_parser::GlyphId(right));
    let in_subtable = |subtable| match subtable {
        PositioningSubtable::Pair(PairAdjustment::Format1 { coverage, sets }) => {
            Some(sets.get(coverage.get(left)?)?.get(right)?.0.x_advance)
        }
        PositioningSubtable::Pair(PairAdjustment::Format2 { coverage, classes, matrix }) => {
            coverage.get(left)?;
            let pair = (classes.0.get(left), classes.1.get(right));
            Some(matrix.get(pair).map_or(0, |adjustment| adjustment.0.x_advance))
        }
        _ => None,
    };
    // In a lookup, only the first subtable that knows the pair applies.
    let in_lookup = |index: &u16| table.lookups.get(*index)?.subtables.into_iter().find_map(in_subtable);
    lookups.iter().filter_map(in_lookup).fold(0, i16::saturating_add)
}

// ---------- Hashing ----------

/// Hasher for the small keys above, several times faster than the one of the standard library. The keys come from our
/// own fonts, not from an attacker who could choose them to collide.
#[derive(Default)]
pub struct FastHasher(u64);
type FastHash = BuildHasherDefault<FastHasher>;

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(*byte as u64);
        }
    }
    fn write_u8(&mut self, value: u8) {
        self.write_u64(value as u64);
    }
    fn write_u16(&mut self, value: u16) {
        self.write_u64(value as u64);
    }
    fn write_u32(&mut self, value: u32) {
        self.write_u64(value as u64);
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opentype_kerning_is_read() {
        let mut fonts = Fonts::load();
        let [a, v, b] = ['A', 'V', 'B'].map(|c| fonts.glyph(REGULAR, c).id);
        assert!(fonts.kerning(REGULAR, a, v) < -0.005, "Inter brings A and V closer");
        assert_eq!(fonts.kerning(REGULAR, a, b), 0.0);
    }

    #[test]
    fn missing_characters_are_remembered() {
        let mut fonts = Fonts::load();
        // Unicode never assigns these characters. Unlike the private use area, which Segoe UI Symbol fills with icons.
        assert!(!fonts.has_glyph('\u{FDD0}'));
        let fonts_loaded = fonts.faces.len();
        for c in '\u{FDD1}'..='\u{FDEF}' {
            fonts.has_glyph(c);
        }
        assert_eq!(fonts.faces.len(), fonts_loaded);
    }
}
