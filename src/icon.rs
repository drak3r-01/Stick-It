//! Logo de l'application (assets/logo), décodé en RGBA pour les fenêtres et l'icône de notification.
use std::{io::Cursor, sync::Arc};

pub const BIG: &[u8] = include_bytes!("../assets/logo/png/icon-256.png");
#[cfg_attr(not(windows), allow(dead_code))]
pub const SMALL: &[u8] = include_bytes!("../assets/logo/png/icon-32.png"); // version « petites tailles » du kit

pub fn rgba(png: &[u8]) -> (Vec<u8>, u32, u32) {
    let mut r = png::Decoder::new(Cursor::new(png)).read_info().expect("PNG valide");
    let mut buf = vec![0; r.output_buffer_size().expect("taille")];
    let info = r.next_frame(&mut buf).expect("PNG décodable");
    assert_eq!(info.color_type, png::ColorType::Rgba); // le kit fournit du RGBA 8 bits
    buf.truncate(info.buffer_size());
    (buf, info.width, info.height)
}

pub fn window_icon() -> Arc<eframe::egui::IconData> {
    let (rgba, width, height) = rgba(BIG);
    Arc::new(eframe::egui::IconData { rgba, width, height })
}

#[cfg(test)]
mod tests {
    #[test]
    fn logos_decode() {
        assert_eq!((super::rgba(super::BIG).1, super::rgba(super::SMALL).1), (256, 32));
    }
}
