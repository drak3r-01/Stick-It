//! Icône de la zone de notification (Windows). Ailleurs : version vide.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Cmd { Show, New, Quit }

#[cfg(windows)]
pub use imp::Tray;

#[cfg(windows)]
mod imp {
    use super::Cmd;
    use std::sync::mpsc::{channel, Receiver};
    use tray_icon::{menu::{Menu, MenuEvent, MenuItem}, Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Tray { _icon: TrayIcon, rx: Receiver<Cmd> }

    /// Petit post-it jaune dessiné à la main (32x32).
    fn icon() -> Icon {
        let mut px = Vec::with_capacity(32 * 32 * 4);
        for y in 0..32u32 {
            for x in 0..32u32 {
                let fold = x + y > 52; // coin replié en bas à droite
                let c = if fold { [226, 190, 60, 255] } else if y < 7 { [240, 200, 60, 255] } else { [255, 235, 120, 255] };
                px.extend_from_slice(&if x < 2 || y < 2 || x > 29 || y > 29 { [150, 120, 20, 255] } else { c });
            }
        }
        Icon::from_rgba(px, 32, 32).expect("icône valide")
    }

    impl Tray {
        pub fn new(ctx: &eframe::egui::Context) -> Option<Self> {
            let menu = Menu::new();
            let (show, new, quit) = (MenuItem::new("Afficher les notes", true, None), MenuItem::new("Nouvelle note", true, None), MenuItem::new("Quitter", true, None));
            menu.append_items(&[&show, &new, &quit]).ok()?;
            let icon = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false)
                .with_tooltip("Stick-It").with_icon(icon()).build().ok()?;
            let (tx, rx) = channel();
            let (show_id, new_id) = (show.id().clone(), new.id().clone());
            let (t, c) = (tx.clone(), ctx.clone());
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                let _ = t.send(if e.id == show_id { Cmd::Show } else if e.id == new_id { Cmd::New } else { Cmd::Quit });
                c.request_repaint_of(eframe::egui::ViewportId::ROOT);
            })));
            let c = ctx.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    let _ = tx.send(Cmd::Show);
                    c.request_repaint_of(eframe::egui::ViewportId::ROOT);
                }
            }));
            Some(Tray { _icon: icon, rx })
        }
        pub fn poll(&self) -> Vec<Cmd> { self.rx.try_iter().collect() }
    }
}

#[cfg(not(windows))]
pub struct Tray;

#[cfg(not(windows))]
impl Tray {
    pub fn new(_: &eframe::egui::Context) -> Option<Self> { None }
    pub fn poll(&self) -> Vec<Cmd> { vec![] }
}
