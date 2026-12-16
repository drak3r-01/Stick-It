//! Dessin anti-crénelé (GDI+) : rectangles arrondis, cercles, traits à bouts ronds, dégradés.
use std::ptr::null_mut;
use windows::Win32::Graphics::{Gdi::HDC, GdiPlus::*};

static mut TOKEN: usize = 0;

pub fn start() {
    let inp = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let mut out = GdiplusStartupOutput::default();
    unsafe { GdiplusStartup(&raw mut TOKEN, &inp, &mut out); }
}

fn argb(c: [u8; 3], a: u8) -> u32 { (a as u32) << 24 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32 }

pub struct G(*mut GpGraphics);

impl G {
    pub fn new(hdc: HDC) -> G {
        let mut g = null_mut();
        unsafe {
            GdipCreateFromHDC(hdc, &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        }
        G(g)
    }

    fn rpath(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let d = (r * 2.0).min(w).min(h);
        let mut p = null_mut();
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(p);
        }
        p
    }

    pub fn rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: [u8; 3], a: u8) {
        unsafe {
            let (mut b, p) = (null_mut(), Self::rpath(x, y, w, h, r));
            GdipCreateSolidFill(argb(c, a), &mut b);
            GdipFillPath(self.0, b as _, p);
            GdipDeleteBrush(b as _);
            GdipDeletePath(p);
        }
    }

    pub fn rrect_line(&self, x: f32, y: f32, w: f32, h: f32, r: f32, lw: f32, c: [u8; 3], a: u8) {
        unsafe {
            let (mut pen, p) = (null_mut(), Self::rpath(x, y, w, h, r));
            GdipCreatePen1(argb(c, a), lw, UnitPixel, &mut pen);
            GdipDrawPath(self.0, pen, p);
            GdipDeletePen(pen);
            GdipDeletePath(p);
        }
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: [u8; 3], a: u8) {
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(argb(c, a), &mut b);
            GdipFillEllipse(self.0, b as _, cx - r, cy - r, 2.0 * r, 2.0 * r);
            GdipDeleteBrush(b as _);
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, lw: f32, c: [u8; 3], a: u8) {
        unsafe {
            let mut pen = null_mut();
            GdipCreatePen1(argb(c, a), lw, UnitPixel, &mut pen);
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapFlat);
            GdipDrawLine(self.0, pen, x1, y1, x2, y2);
            GdipDeletePen(pen);
        }
    }

    pub fn tri(&self, pts: [(f32, f32); 3], c: [u8; 3], a: u8) {
        let v = pts.map(|(x, y)| PointF { X: x, Y: y });
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(argb(c, a), &mut b);
            GdipFillPolygon(self.0, b as _, v.as_ptr(), 3, FillModeAlternate);
            GdipDeleteBrush(b as _);
        }
    }

    /// Dégradé vertical sur un rectangle.
    pub fn vgrad(&self, x: f32, y: f32, w: f32, h: f32, c1: [u8; 3], a1: u8, c2: [u8; 3], a2: u8) {
        unsafe {
            let mut b = null_mut();
            GdipCreateLineBrush(&PointF { X: x, Y: y }, &PointF { X: x, Y: y + h }, argb(c1, a1), argb(c2, a2), WrapModeTileFlipXY, &mut b);
            GdipFillRectangle(self.0, b as _, x, y, w, h);
            GdipDeleteBrush(b as _);
        }
    }
}

impl Drop for G { fn drop(&mut self) { unsafe { GdipDeleteGraphics(self.0); } } }
