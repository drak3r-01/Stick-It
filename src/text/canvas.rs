//! Drawing of simple shapes, glyphs and images on an opaque picture, on the processor.
use super::emoji::EmojiImage;
use super::fonts::Bitmap;
use crate::colors::{self, Rgb};
use std::ops::Range;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Color and opacity (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub color: Rgb,
    pub opacity: f32,
}

impl Paint {
    pub const fn new(color: Rgb, opacity: f32) -> Self {
        Paint { color, opacity }
    }
}

/// An RGB picture.
pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a mut [u8],
}

/// Coverage of a pixel whose center is at this distance outside of the edge of a shape (negative inside).
pub fn coverage_at(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Whole pixels between two coordinates, within a picture of `limit` pixels.
fn pixels_between(start: f32, end: f32, limit: usize) -> Range<usize> {
    start.floor().max(0.0) as usize..(end.ceil().max(0.0) as usize).min(limit)
}

impl Canvas<'_> {
    pub fn fill(&mut self, color: Rgb) {
        self.pixels.as_chunks_mut().0.fill(color);
    }

    /// Fades the last rows into the paper.
    pub fn fade_bottom(&mut self, paper: Rgb, rows: usize) {
        let rows = rows.min(self.height);
        for row in 0..rows {
            let amount = (256 * (row + 1) / rows) as u32;
            for x in 0..self.width {
                self.blend(x, self.height - rows + row, paper, amount);
            }
        }
    }

    /// Mixes a color into a pixel; `amount` goes from 0 to 256.
    #[inline]
    fn blend(&mut self, x: usize, y: usize, color: Rgb, amount: u32) {
        let at = (y * self.width + x) * 3;
        for (channel, target) in self.pixels[at..at + 3].iter_mut().zip(color) {
            *channel = (*channel as i32 + (((target as i32 - *channel as i32) * amount as i32 + 128) >> 8)) as u8;
        }
    }

    /// Paints a shape given by the distance from each pixel to its edge.
    fn shape(&mut self, columns: Range<usize>, rows: Range<usize>, paint: Paint, distance: impl Fn(f32, f32) -> f32) {
        self.shade(columns, rows, |x, y| Paint::new(paint.color, coverage_at(distance(x, y)) * paint.opacity));
    }

    /// Paints each pixel with the paint given for its center.
    fn shade(&mut self, columns: Range<usize>, rows: Range<usize>, paint_at: impl Fn(f32, f32) -> Paint) {
        for y in rows {
            for x in columns.clone() {
                let paint = paint_at(x as f32 + 0.5, y as f32 + 0.5);
                if paint.opacity > 0.0 {
                    self.blend(x, y, paint.color, (paint.opacity * 256.0 + 0.5) as u32);
                }
            }
        }
    }

    /// Paints each pixel of a rectangle with the paint given for its center.
    pub fn shade_rect(&mut self, rect: Rect, paint_at: impl Fn(f32, f32) -> Paint) {
        let columns = pixels_between(rect.x, rect.x + rect.width, self.width);
        let rows = pixels_between(rect.y, rect.y + rect.height, self.height);
        self.shade(columns, rows, paint_at);
    }

    pub fn rounded_rect(&mut self, rect: Rect, radius: f32, paint: Paint) {
        self.rounded_rect_between(rect, radius, paint, (0.0, self.height as f32));
    }

    /// Rounded rectangle of which only the part between two heights is painted.
    pub fn rounded_rect_between(&mut self, rect: Rect, radius: f32, paint: Paint, (top, bottom): (f32, f32)) {
        if paint.opacity <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let columns = pixels_between(rect.x, rect.x + rect.width, self.width);
        let rows = pixels_between(rect.y.max(top), (rect.y + rect.height).min(bottom), self.height);
        self.shape(columns, rows, paint, |x, y| rounded_rect_distance(rect, radius, x, y));
    }

    pub fn disc(&mut self, (x, y): (f32, f32), radius: f32, paint: Paint) {
        self.rounded_rect(
            Rect { x: x - radius, y: y - radius, width: 2.0 * radius, height: 2.0 * radius },
            radius,
            paint,
        );
    }

    pub fn ring(&mut self, (center_x, center_y): (f32, f32), radius: f32, thickness: f32, paint: Paint) {
        let extent = radius + thickness;
        let columns = pixels_between(center_x - extent, center_x + extent, self.width);
        let rows = pixels_between(center_y - extent, center_y + extent, self.height);
        self.shape(columns, rows, paint, |x, y| ((x - center_x).hypot(y - center_y) - radius).abs() - thickness / 2.0);
    }

    /// Part of a ring with round ends, clockwise from the top. `fraction`: 1 for a whole ring.
    pub fn arc(&mut self, center: (f32, f32), radius: f32, thickness: f32, fraction: f32, paint: Paint) {
        let extent = radius + thickness;
        let area = Rect { x: center.0 - extent, y: center.1 - extent, width: 2.0 * extent, height: 2.0 * extent };
        let end = fraction * std::f32::consts::TAU;
        let (end_x, end_y) = (radius * end.sin(), -radius * end.cos());
        self.shade_rect(area, |x, y| {
            let (x, y) = (x - center.0, y - center.1);
            let distance = if x.atan2(-y).rem_euclid(std::f32::consts::TAU) <= end {
                (x.hypot(y) - radius).abs()
            } else {
                x.hypot(y + radius).min((x - end_x).hypot(y - end_y))
            };
            Paint::new(paint.color, coverage_at(distance - thickness / 2.0) * paint.opacity)
        });
    }

    /// Outline drawn inside a rounded rectangle.
    pub fn rounded_outline(&mut self, rect: Rect, radius: f32, thickness: f32, paint: Paint) {
        let columns = pixels_between(rect.x, rect.x + rect.width, self.width);
        let rows = pixels_between(rect.y, rect.y + rect.height, self.height);
        self.shape(columns, rows, paint, |x, y| {
            (rounded_rect_distance(rect, radius, x, y) + thickness / 2.0).abs() - thickness / 2.0
        });
    }

    /// Line with round ends.
    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), thickness: f32, paint: Paint) {
        let columns = pixels_between(from.0.min(to.0) - thickness, from.0.max(to.0) + thickness, self.width);
        let rows = pixels_between(from.1.min(to.1) - thickness, from.1.max(to.1) + thickness, self.height);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length_squared = (dx * dx + dy * dy).max(1e-6);
        self.shape(columns, rows, paint, |x, y| {
            let (px, py) = (x - from.0, y - from.1);
            let along = ((px * dx + py * dy) / length_squared).clamp(0.0, 1.0);
            (px - along * dx).hypot(py - along * dy) - thickness / 2.0
        });
    }

    /// Glyph whose origin is at (`x`, `y`).
    pub fn glyph(&mut self, bitmap: &Bitmap, x: i32, y: i32, paint: Paint) {
        let contrast = contrast_curve(paint.color);
        let opacity = (paint.opacity * 256.0) as u32;
        let (left, top) = (x + bitmap.left, y + bitmap.top);
        let visible_columns = (-left).max(0) as usize..((self.width as i32 - left).max(0) as usize).min(bitmap.width);
        let visible_rows = (-top).max(0) as usize..((self.height as i32 - top).max(0) as usize).min(bitmap.height);
        for row in visible_rows {
            let coverage = &bitmap.coverage[row * bitmap.width..][..bitmap.width];
            for column in visible_columns.clone() {
                let amount = contrast[coverage[column] as usize] as u32;
                if amount != 0 {
                    let (x, y) = ((left + column as i32) as usize, (top + row as i32) as usize);
                    self.blend(x, y, paint.color, (amount * opacity + 127) / 255);
                }
            }
        }
    }

    /// Image whose top left corner is at (`left`, `top`).
    pub fn image(&mut self, image: &EmojiImage, left: i32, top: i32, opacity: f32) {
        for (i, source) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (left + (i % image.side) as i32, top + (i / image.side) as i32);
            let inside = (0..self.width as i32).contains(&x) && (0..self.height as i32).contains(&y);
            if source[3] == 0 || !inside {
                continue;
            }
            let kept = 1.0 - source[3] as f32 / 255.0 * opacity;
            let at = (y as usize * self.width + x as usize) * 3;
            for (channel, added) in self.pixels[at..at + 3].iter_mut().zip(source) {
                *channel = (*channel as f32 * kept + *added as f32 * opacity + 0.5).min(255.0) as u8;
            }
        }
    }
}

/// Distance from a point to the edge of a rounded rectangle, negative inside.
pub fn rounded_rect_distance(rect: Rect, radius: f32, x: f32, y: f32) -> f32 {
    let radius = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let from_core_x = (x - rect.x - rect.width / 2.0).abs() - (rect.width / 2.0 - radius);
    let from_core_y = (y - rect.y - rect.height / 2.0).abs() - (rect.height / 2.0 - radius);
    let outside = (from_core_x.max(0.0).powi(2) + from_core_y.max(0.0).powi(2)).sqrt();
    outside + from_core_x.max(from_core_y).min(0.0) - radius
}

/// Correction of the coverage of glyphs. Colors are mixed without converting them to linear light, which makes dark
/// text on light paper look thinner, and light text on dark paper look bolder.
fn contrast_curve(ink: Rgb) -> &'static [u8; 256] {
    static CURVES: OnceLock<[[u8; 256]; 2]> = OnceLock::new();
    let curves = CURVES.get_or_init(|| {
        [0.82, 1.14].map(|power| std::array::from_fn(|i| ((i as f32 / 255.0).powf(power) * 255.0 + 0.5) as u8))
    });
    &curves[usize::from(!colors::is_dark(ink))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_are_cut_at_the_edges() {
        let mut pixels = vec![0u8; 10 * 10 * 3];
        let mut canvas = Canvas { width: 10, height: 10, pixels: &mut pixels };
        let white = Paint::new([255; 3], 1.0);
        canvas.rounded_rect(Rect { x: -5.0, y: -5.0, width: 30.0, height: 10.0 }, 0.0, white);
        canvas.disc((9.0, 9.0), 40.0, Paint::new([255; 3], 0.0));
        canvas.line((-50.0, 8.0), (50.0, 8.0), 2.0, white);
        let glyph = Bitmap { left: -3, top: -3, width: 6, height: 6, coverage: vec![255; 36] };
        for (x, y) in [(0, 0), (10, 10), (-20, 5), (5, 40)] {
            canvas.glyph(&glyph, x, y, white);
        }
        assert_eq!(pixels[..3], [255; 3]);
        assert_eq!(pixels[(5 * 10 + 5) * 3], 0);
        assert_eq!(pixels[(8 * 10 + 5) * 3], 255);
    }
}
