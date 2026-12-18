//! Emojis dessinés par Windows (police « Segoe UI Emoji » via DirectWrite + Direct2D) : ils suivent le style du système
//! et ses mises à jour. Rendu logiciel (image WIC), sans GPU. Les DLL ne sont chargées qu'au premier emoji.
use std::ffi::c_void;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapLockRead, WICRect};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, Interface, s, w};
use windows_numerics::Vector2;

struct Ctx { d2d: ID2D1Factory, dw: IDWriteFactory, wic: IWICImagingFactory, fmt: IDWriteTextFormat }

thread_local! {
    /// `None` : pas encore essayé ; `Some(None)` : indisponible (on garde Twemoji).
    static CTX: std::cell::RefCell<Option<Option<Ctx>>> = const { std::cell::RefCell::new(None) };
}

fn create() -> Option<Ctx> {
    // STICKIT_EMOJI=twemoji : images Twemoji intégrées plutôt que celles de Windows.
    if std::env::var_os("STICKIT_EMOJI").is_some_and(|v| v == "twemoji") { return None; }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        type D2dFn = unsafe extern "system" fn(D2D1_FACTORY_TYPE, *const GUID, *const D2D1_FACTORY_OPTIONS, *mut *mut c_void) -> HRESULT;
        type DwFn = unsafe extern "system" fn(DWRITE_FACTORY_TYPE, *const GUID, *mut *mut c_void) -> HRESULT;
        let d2d_fn: D2dFn = std::mem::transmute(GetProcAddress(LoadLibraryW(w!("d2d1.dll")).ok()?, s!("D2D1CreateFactory"))?);
        let dw_fn: DwFn = std::mem::transmute(GetProcAddress(LoadLibraryW(w!("dwrite.dll")).ok()?, s!("DWriteCreateFactory"))?);
        let mut p = std::ptr::null_mut();
        d2d_fn(D2D1_FACTORY_TYPE_SINGLE_THREADED, &ID2D1Factory::IID, std::ptr::null(), &mut p).ok().ok()?;
        let d2d = ID2D1Factory::from_raw(p);
        let mut p = std::ptr::null_mut();
        dw_fn(DWRITE_FACTORY_TYPE_SHARED, &IDWriteFactory::IID, &mut p).ok().ok()?;
        let dw = IDWriteFactory::from_raw(p);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let fmt = dw.CreateTextFormat(w!("Segoe UI Emoji"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, side_hint(), w!("en-us")).ok()?;
        Some(Ctx { d2d, dw, wic, fmt })
    }
}

fn side_hint() -> f32 { 64.0 }

/// Dessine l'emoji `g` sur un carré de `side` pixels : RGBA prémultiplié, ligne par ligne. `None` si Windows ne sait pas
/// le faire (ou ne renvoie qu'une forme sans couleur) : l'appelant retombe alors sur Twemoji.
pub fn render(g: &str, side: u32) -> Option<Vec<u8>> {
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        let ctx = c.get_or_insert_with(create).as_ref()?;
        let t = std::time::Instant::now();
        let r = unsafe { draw(ctx, g, side) };
        if std::env::var_os("STICKIT_PROFILE").is_some() { eprintln!("emoji Windows {g:?} {side}px : {} en {:?}", match &r { Ok(Some(_)) => "ok".into(), Ok(None) => "sans couleur".into(), Err(e) => format!("{e}") }, t.elapsed()); }
        r.ok().flatten()
    })
}

unsafe fn draw(c: &Ctx, g: &str, side: u32) -> windows::core::Result<Option<Vec<u8>>> {
    unsafe {
        let text: Vec<u16> = g.encode_utf16().collect();
        let layout = c.dw.CreateTextLayout(&text, &c.fmt, 4.0 * side as f32, 4.0 * side as f32)?;
        // Taille de police telle que l'emoji remplit le carré (mesurée sur le rendu, pas supposée).
        let range = DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 };
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.SetFontSize(side as f32, range)?;
        layout.GetMetrics(&mut m)?;
        let k = (side as f32 / m.widthIncludingTrailingWhitespace.max(m.height).max(1.0)).min(1.0);
        layout.SetFontSize(side as f32 * k, range)?;
        layout.GetMetrics(&mut m)?;
        let (w, h) = (m.widthIncludingTrailingWhitespace, m.height);

        let bmp = c.wic.CreateBitmap(side, side, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = c.d2d.CreateWicBitmapRenderTarget(&bmp, &props)?;
        let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)?;
        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        rt.DrawTextLayout(Vector2 { X: ((side as f32 - w) / 2.0).max(0.0), Y: ((side as f32 - h) / 2.0).max(0.0) }, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        rt.EndDraw(None, None)?;

        let lock = bmp.Lock(&WICRect { X: 0, Y: 0, Width: side as i32, Height: side as i32 }, WICBitmapLockRead.0 as u32)?;
        let stride = lock.GetStride()? as usize;
        let (mut len, mut ptr) = (0u32, std::ptr::null_mut());
        lock.GetDataPointer(&mut len, &mut ptr)?;
        let src = std::slice::from_raw_parts(ptr, len as usize);
        let mut out = vec![0u8; (side * side * 4) as usize];
        let mut colored = false;
        for y in 0..side as usize {
            for x in 0..side as usize {
                let s = &src[y * stride + x * 4..][..4];
                let d = &mut out[(y * side as usize + x) * 4..][..4];
                d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
                colored |= s[3] > 0 && (s[0].abs_diff(s[1]) > 12 || s[1].abs_diff(s[2]) > 12);
            }
        }
        Ok(colored.then_some(out))
    }
}
