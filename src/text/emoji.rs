//! Color emojis: images of Noto Color Emoji embedded in the application, the same on every system.
use std::collections::HashMap;
use std::sync::OnceLock;

/// File made by `tools/pack_emoji.py`: an index, then PNG images.
static PACK: &[u8] = include_bytes!("../../assets/emoji/noto-emoji.bin");
const MAX_CACHED_IMAGES: usize = 600;

/// A PNG file of the pack.
pub type Png = &'static [u8];

/// Resized image: red, green, blue already multiplied by the opacity, then the opacity.
pub struct EmojiImage {
    pub side: usize,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct EmojiImages {
    /// By address of the PNG and size.
    images: HashMap<(usize, u32), Option<EmojiImage>>,
}

impl EmojiImages {
    /// The emoji drawn in a square of `side` pixels.
    pub fn get(&mut self, png: Png, side: u32) -> Option<&EmojiImage> {
        if self.images.len() > MAX_CACHED_IMAGES {
            self.images.clear();
        }
        let decode = || decode_png(png, side as usize);
        self.images.entry((png.as_ptr() as usize, side)).or_insert_with(decode).as_ref()
    }
}

/// Image of a cluster of characters displayed as one (flags, families and skin tones are made of several), if it is
/// an emoji. A symbol that fonts can draw (☀ ♥ ✔) remains text, unless it is followed by the emoji selector (U+FE0F)
/// or is an emoji by default (✅ ⭐).
pub fn find(cluster: &str, has_glyph: impl FnOnce(char) -> bool) -> Option<Png> {
    let first = cluster.chars().next()?;
    if (first as u32) < 0xA9 {
        // Keycaps: 1️⃣ is made of "1", U+FE0F and U+20E3.
        return (cluster.contains('\u{20E3}') && cluster.contains('\u{FE0F}')).then(|| lookup(cluster)).flatten();
    }
    let is_emoji = cluster.contains(['\u{FE0F}', '\u{200D}']) || first as u32 >= 0x1F000 || is_emoji_by_default(first);
    if !is_emoji && has_glyph(first) {
        return None;
    }
    lookup(cluster)
}

/// Unicode property Emoji_Presentation, for the characters below U+1F000.
#[rustfmt::skip]
fn is_emoji_by_default(c: char) -> bool {
    matches!(c as u32,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653
        | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA
        | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E
        | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}

/// Name of an emoji in the pack: hexadecimal code points, without U+FE0F, separated by `-`.
fn lookup(cluster: &str) -> Option<Png> {
    let codes = cluster.chars().filter(|c| *c != '\u{FE0F}').map(|c| format!("{:x}", c as u32));
    index().get(codes.collect::<Vec<_>>().join("-").as_str()).copied()
}

fn index() -> &'static HashMap<&'static str, Png> {
    static INDEX: OnceLock<HashMap<&'static str, Png>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let number_at = |at: usize| u32::from_le_bytes(PACK[at..at + 4].try_into().unwrap()) as usize;
        let count = number_at(4);
        let mut at = 8;
        let mut index = HashMap::with_capacity(count);
        for _ in 0..count {
            let name_end = at + 1 + PACK[at] as usize;
            let name = std::str::from_utf8(&PACK[at + 1..name_end]).unwrap();
            let (offset, length) = (number_at(name_end), number_at(name_end + 4));
            index.insert(name, &PACK[offset..offset + length]);
            at = name_end + 8;
        }
        index
    })
}

/// Decodes a PNG and resizes it to `side` pixels, each one being the average of the pixels it covers.
fn decode_png(png: Png, side: usize) -> Option<EmojiImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).ok()?;
    let (width, height) = (info.width as usize, info.height as usize);
    let samples = info.color_type.samples();
    let source = |x: usize, y: usize| -> [f32; 4] {
        let pixel = &buffer[(y * width + x) * samples..][..samples];
        let [r, g, b, a] = match *pixel {
            [r, g, b, a] => [r, g, b, a],
            [r, g, b] => [r, g, b, 255],
            [gray, a] => [gray, gray, gray, a],
            _ => [pixel[0], pixel[0], pixel[0], 255],
        };
        let opacity = a as f32 / 255.0;
        [r as f32 * opacity, g as f32 * opacity, b as f32 * opacity, a as f32]
    };
    /// Source pixels covered by the target pixel `i`, and by how much.
    fn covered(i: usize, ratio: f32, length: usize) -> impl Iterator<Item = (usize, f32)> {
        let (start, end) = (i as f32 * ratio, (i + 1) as f32 * ratio);
        let pixels = start.floor() as usize..(end.ceil() as usize).min(length);
        pixels.map(move |pixel| (pixel, ((pixel + 1) as f32).min(end) - (pixel as f32).max(start)))
    }
    let (ratio_x, ratio_y) = (width as f32 / side as f32, height as f32 / side as f32);
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut total_weight) = ([0f32; 4], 0f32);
            for (source_y, weight_y) in covered(y, ratio_y, height) {
                for (source_x, weight_x) in covered(x, ratio_x, width) {
                    let weight = weight_x * weight_y;
                    let color = source(source_x, source_y);
                    sum = std::array::from_fn(|i| sum[i] + color[i] * weight);
                    total_weight += weight;
                }
            }
            rgba.extend(sum.map(|channel| (channel / total_weight.max(1e-6) + 0.5).min(255.0) as u8));
        }
    }
    Some(EmojiImage { side, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Fonts;

    fn find_with_fonts(cluster: &str) -> Option<Png> {
        let mut fonts = Fonts::load();
        find(cluster, |c| fonts.has_glyph(c))
    }

    #[test]
    fn sequences_are_single_emojis() {
        for cluster in ["😀", "👍🏽", "🇫🇷", "👨\u{200D}👩\u{200D}👧", "❤\u{FE0F}", "✔\u{FE0F}", "1\u{FE0F}\u{20E3}"]
        {
            assert!(find_with_fonts(cluster).is_some(), "{cluster:?}");
        }
        for text in ["a", "é", "©", "→", "1", "#"] {
            assert!(find_with_fonts(text).is_none(), "{text:?}");
        }
        let mut images = EmojiImages::default();
        let smile = images.get(find_with_fonts("😀").unwrap(), 20).unwrap();
        assert_eq!(smile.rgba.len(), 20 * 20 * 4);
        assert!(smile.rgba.chunks(4).any(|pixel| pixel[3] == 255));
    }

    #[test]
    fn every_emoji_of_the_pack_is_recognized() {
        let mut fonts = Fonts::load();
        assert!(index().len() > 3900);
        for name in index().keys() {
            let codes = name.split('-').map(|code| u32::from_str_radix(code, 16).unwrap());
            let typed: String = codes.map(|code| char::from_u32(code).unwrap()).collect();
            // Symbols displayed as text by default need U+FE0F after the first character.
            let first = typed.chars().next().unwrap();
            let selected = format!("{first}\u{FE0F}{}", &typed[first.len_utf8()..]);
            let found = [typed, selected].iter().any(|cluster| find(cluster, |c| fonts.has_glyph(c)).is_some());
            assert!(found, "{name}");
        }
    }
}
