//! Note colors: the paper palette, and the ink, accent and border derived from a paper color.

pub type Rgb = [u8; 3];

/// Paper colors offered in the menu.
pub const PALETTE: [Rgb; 6] = [
    [0xFF, 0xF1, 0xA6],
    [0xFF, 0xC9, 0xDB],
    [0xBF, 0xE0, 0xFF],
    [0xC6, 0xEF, 0xC0],
    [0xDD, 0xCB, 0xFF],
    [0xFF, 0xD7, 0xA8],
];

/// Paper of the "System" color, which follows the light or dark theme of the desktop.
pub const SYSTEM_LIGHT: Rgb = [0xF8, 0xF8, 0xF6];
pub const SYSTEM_DARK: Rgb = [0x1E, 0x1F, 0x24];

pub const DARK_INK: Rgb = [0x1d, 0x1d, 0x1f];
pub const LIGHT_INK: Rgb = [0xf5, 0xf5, 0xf7];

/// Perceived brightness, from 0 to 255.
pub fn luma(c: Rgb) -> f32 {
    0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32
}

pub fn is_dark(c: Rgb) -> bool {
    luma(c) < 128.0
}

/// Text color readable on `paper`.
pub fn ink_on(paper: Rgb) -> Rgb {
    if is_dark(paper) { LIGHT_INK } else { DARK_INK }
}

/// Color of the caret, selection and checked boxes: the hue of the paper, at a lightness that stands out on it.
pub fn accent_on(paper: Rgb) -> Rgb {
    let dark = is_dark(paper);
    let (_, chroma, hue) = to_oklch(paper);
    if chroma < 0.02 {
        return if dark { [0x4c, 0xa6, 0xff] } else { [0x0a, 0x6c, 0xe0] };
    }
    // A dark yellow looks olive: lean towards amber, the color of the logo.
    let hue = if (80.0..118.0).contains(&hue) { 68.0 } else { hue };
    from_oklch(if dark { 0.76 } else { 0.53 }, 0.15, hue)
}

/// Thin border of the note window: the paper, slightly darker (or lighter when it is dark).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn border_of(paper: Rgb) -> Rgb {
    if is_dark(paper) { blend(paper, [255; 3], 0.12) } else { blend(paper, [0; 3], 0.14) }
}

/// `from`, mixed with some of `to` (0 to 1).
pub fn blend(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| (from[i] as f32 + (to[i] as f32 - from[i] as f32) * amount).round() as u8)
}

pub fn to_slint(c: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(c[0], c[1], c[2])
}

pub fn from_slint(c: slint::Color) -> Rgb {
    [c.red(), c.green(), c.blue()]
}

/// Hue (degrees), saturation and value (0 to 1).
pub fn to_hsv(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|channel| channel as f32 / 255.0);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / delta)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (hue.rem_euclid(360.0), if max == 0.0 { 0.0 } else { delta / max }, max)
}

/// Parses `#RRGGBB` or `RRGGBB`.
pub fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(s, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

pub fn to_hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

// --- OKLCH: a color space where equal lightness looks equally light, whatever the hue ---

fn to_oklch(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|channel| {
        let v = channel as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (lightness, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0))
}

/// Closest displayable color: chroma is reduced until the color fits in sRGB.
fn from_oklch(lightness: f32, chroma: f32, hue: f32) -> Rgb {
    let (sin, cos) = hue.to_radians().sin_cos();
    let mut chroma = chroma;
    loop {
        let (a, b) = (chroma * cos, chroma * sin);
        let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        let linear = [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ];
        if chroma <= 0.0 || linear.iter().all(|v| (-0.001..=1.001).contains(v)) {
            return linear.map(|v| {
                let v = v.clamp(0.0, 1.0);
                let encoded = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                (encoded * 255.0).round() as u8
            });
        }
        chroma -= 0.005;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_of_basic_colors() {
        for (color, expected) in [
            ([255, 0, 0], (0.0, 1.0, 1.0)),
            ([0, 255, 0], (120.0, 1.0, 1.0)),
            ([0, 0, 255], (240.0, 1.0, 1.0)),
            ([128, 128, 128], (0.0, 0.0, 128.0 / 255.0)),
        ] {
            let (h, s, v) = to_hsv(color);
            let close = (h - expected.0).abs() < 0.5 && (s - expected.1).abs() < 0.01 && (v - expected.2).abs() < 0.01;
            assert!(close, "{color:?} -> {h} {s} {v}");
        }
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(parse_hex("#FFA81F"), Some([0xFF, 0xA8, 0x1F]));
        assert_eq!(parse_hex(&to_hex([1, 2, 3])[1..]), Some([1, 2, 3]));
        for bad in ["", "#FFF", "+12345", "é2345", "GGGGGG"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn oklch_roundtrip() {
        for color in PALETTE {
            let (l, c, h) = to_oklch(color);
            let back = from_oklch(l, c, h);
            assert!(color.iter().zip(back).all(|(a, b)| a.abs_diff(b) <= 3), "{color:?} -> {back:?}");
        }
    }

    /// WCAG contrast ratio.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let luminance = |c: Rgb| {
            let [r, g, b] = c.map(|v| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn accents_are_visible_on_every_paper() {
        for paper in PALETTE.into_iter().chain([SYSTEM_LIGHT, SYSTEM_DARK, [0x10, 0x40, 0x20], [0x40, 0x10, 0x30]]) {
            let accent = accent_on(paper);
            assert!(contrast(paper, accent) >= 3.0, "{} on {}", to_hex(accent), to_hex(paper));
        }
    }
}
