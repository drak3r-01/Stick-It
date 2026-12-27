//! Where windows go on the screens. Everything is in physical pixels, the only unit shared by screens that have
//! different scales.
use crate::platform;
use slint::winit_030::winit::window::Window;

/// Offset between a note and the one created from it, in logical pixels.
pub const CASCADE_STEP: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    /// Nearest place where a window of this size is entirely visible, or at least its top left corner.
    pub fn fit(&self, [x, y]: [i32; 2], [width, height]: [i32; 2]) -> [i32; 2] {
        [x.min(self.right - width).max(self.left), y.min(self.bottom - height).max(self.top)]
    }

    fn contains(&self, [x, y]: [i32; 2]) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

/// Usable areas of the screens, without the taskbar.
pub fn screens(window: &Window) -> Vec<Area> {
    window.available_monitors().map(|screen| platform::work_area(&screen)).collect()
}

/// A screen may have been unplugged, or changed its resolution: brings back a window whose header cannot be reached.
pub fn bring_back(position: [i32; 2], size: [i32; 2], screens: &[Area]) -> [i32; 2] {
    let [x, y] = position;
    let is_reachable = |area: &Area| area.contains([x + 40, y + 10]) || area.contains([x + size[0] - 60, y + 10]);
    if screens.iter().any(is_reachable) {
        return position;
    }
    let fitted = screens.iter().map(|area| area.fit(position, size));
    let distance = |place: &[i32; 2]| ((place[0] - x) as i64).pow(2) + ((place[1] - y) as i64).pow(2);
    fitted.min_by_key(distance).unwrap_or(position)
}

/// Shifts a new window until it does not hide another one exactly.
pub fn avoid(taken: &[[i32; 2]], start: [i32; 2], step: i32) -> [i32; 2] {
    let is_taken = |place: [i32; 2]| taken.iter().any(|other| (0..2).all(|i| (other[i] - place[i]).abs() < step / 2));
    (0..=taken.len() as i32).map(|i| start.map(|v| v + i * step)).find(|place| !is_taken(*place)).unwrap_or(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Area = Area { left: 0, top: 0, right: 1920, bottom: 1040 };
    const EXTERNAL: Area = Area { left: 1920, top: -200, right: 4480, bottom: 1200 };

    #[test]
    fn windows_stay_reachable() {
        let size = [300, 320];
        for visible in [[0, 0], [1900, 500], [-200, 30], [4000, -200], [1919, 1000]] {
            assert_eq!(bring_back(visible, size, &[LAPTOP, EXTERNAL]), visible);
        }
        // The external screen is unplugged: nearest place on the other one, different for each note.
        assert_eq!(bring_back([2500, 100], size, &[LAPTOP]), [1620, 100]);
        assert_eq!(bring_back([2500, 900], size, &[LAPTOP]), [1620, 720]);
        assert_eq!(bring_back([-32000, -32000], size, &[LAPTOP]), [0, 0]);
        assert_eq!(bring_back([100, 100], size, &[]), [100, 100]);
        // Bigger than the screen: its header stays visible.
        assert_eq!(bring_back([5000, 5000], [9000, 9000], &[LAPTOP]), [0, 0]);
    }

    #[test]
    fn new_windows_do_not_hide_others() {
        assert_eq!(avoid(&[], [10, 10], 28), [10, 10]);
        assert_eq!(avoid(&[[12, 9], [38, 38]], [10, 10], 28), [66, 66]);
    }
}
