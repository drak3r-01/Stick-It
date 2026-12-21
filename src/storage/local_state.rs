//! What stays on this computer and is never shared: the chosen notes folder, the place of each note on the screen,
//! and the last version of each note known to be shared with the other computers (used to merge).
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

/// Place of a note on the screens of this computer (logical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLayout {
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    /// Shown on the desktop, or only listed in the "All notes" window.
    pub open: bool,
}

impl Default for WindowLayout {
    fn default() -> Self {
        WindowLayout { position: None, size: [300.0, 320.0], open: true }
    }
}

impl WindowLayout {
    /// Keeps a hand-edited or damaged file from asking for a window of several gigabytes.
    pub fn clamp_size(size: [f32; 2]) -> [f32; 2] {
        size.map(|v| v.clamp(140.0, 8000.0))
    }
}

// --- Settings ---

/// The folder chosen by the user, or `Documents/Stick-It`.
pub fn notes_folder() -> PathBuf {
    // For demonstrations and benches.
    if let Some(folder) = std::env::var_os("STICKIT_DIR") {
        return PathBuf::from(folder);
    }
    chosen_folder().unwrap_or_else(default_folder)
}

/// The user chose this folder: it must not be created again if it disappears, for example with its drive.
pub fn is_chosen(folder: &Path) -> bool {
    chosen_folder().is_some_and(|chosen| chosen == folder)
}

fn chosen_folder() -> Option<PathBuf> {
    let settings = settings_folder();
    // `dossier.txt` is the name used by version 1.0.
    let chosen =
        ["folder.txt", "dossier.txt"].iter().find_map(|name| std::fs::read_to_string(settings.join(name)).ok())?;
    Some(chosen.trim()).filter(|path| !path.is_empty()).map(PathBuf::from)
}

fn default_folder() -> PathBuf {
    let documents = dirs::document_dir().or_else(|| dirs::home_dir().map(|home| home.join("Documents")));
    documents.unwrap_or_else(|| PathBuf::from(".")).join("Stick-It")
}

pub fn choose_folder(folder: &Path) -> io::Result<()> {
    super::write_atomically(&settings_folder().join("folder.txt"), &folder.to_string_lossy())
}

fn settings_folder() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("stick-it")
}

// --- State of one notes folder on this computer ---

pub struct LocalState {
    folder: PathBuf,
}

impl LocalState {
    /// State kept for the notes stored in `notes_folder`.
    pub fn for_folder(notes_folder: &Path) -> Self {
        let root = match std::env::var_os("STICKIT_STATE_DIR") {
            Some(folder) => PathBuf::from(folder),
            None => dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("stick-it"),
        };
        let path = std::fs::canonicalize(notes_folder).unwrap_or_else(|_| notes_folder.to_path_buf());
        LocalState { folder: root.join(format!("{:016x}", super::stable_hash(&path.to_string_lossy()))) }
    }

    #[cfg(test)]
    pub fn at(folder: PathBuf) -> Self {
        LocalState { folder }
    }

    pub fn load_layouts(&self) -> HashMap<String, WindowLayout> {
        let file = std::fs::read_to_string(self.folder.join("layouts.txt")).unwrap_or_default();
        file.lines().filter_map(parse_layout).collect()
    }

    pub fn save_layouts(&self, layouts: &HashMap<String, WindowLayout>) -> io::Result<()> {
        let mut lines: Vec<String> = layouts.iter().map(|(id, layout)| format_layout(id, layout)).collect();
        lines.sort();
        super::write_atomically(&self.folder.join("layouts.txt"), &lines.join("\n"))
    }

    /// Last version of a note known to exist on the other computers too.
    pub fn shared_version(&self, id: &str) -> Option<String> {
        std::fs::read_to_string(self.shared_version_path(id)).ok()
    }

    pub fn has_shared_version(&self, id: &str) -> bool {
        self.shared_version_path(id).is_file()
    }

    pub fn set_shared_version(&self, id: &str, file: &str) {
        // Only used to merge better: without it, a conflicting copy is kept instead.
        let _ = super::write_atomically(&self.shared_version_path(id), file);
    }

    fn shared_version_path(&self, id: &str) -> PathBuf {
        self.folder.join("shared").join(format!("{id}.md"))
    }
}

/// `x,y width,height open id`, the position being `-` when unknown. The id comes last: it may contain spaces.
fn format_layout(id: &str, layout: &WindowLayout) -> String {
    let position = layout.position.map_or("-".to_string(), |[x, y]| format!("{x:.0},{y:.0}"));
    let [width, height] = layout.size;
    format!("{position} {width:.0},{height:.0} {} {id}", if layout.open { "open" } else { "hidden" })
}

fn parse_layout(line: &str) -> Option<(String, WindowLayout)> {
    let mut parts = line.splitn(4, ' ');
    let mut pair = || {
        let (a, b) = parts.next()?.split_once(',').unwrap_or(("nan", "nan"));
        Some([a.parse::<f32>().ok()?, b.parse::<f32>().ok()?])
    };
    let position = pair()?;
    let size = pair()?;
    let open = parts.next()? == "open";
    let id = parts.next().filter(|id| !id.is_empty())?;
    let is_finite = |pair: [f32; 2]| pair.iter().all(|v| v.is_finite());
    let layout = WindowLayout {
        position: is_finite(position).then_some(position),
        size: if is_finite(size) { WindowLayout::clamp_size(size) } else { WindowLayout::default().size },
        open,
    };
    Some((id.to_string(), layout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_roundtrip() {
        for layout in [
            WindowLayout { position: Some([-1200.0, 40.0]), size: [300.0, 200.0], open: true },
            WindowLayout { position: None, size: [310.0, 220.0], open: false },
        ] {
            let line = format_layout("a note 😀", &layout);
            assert_eq!(parse_layout(&line), Some(("a note 😀".to_string(), layout)));
        }
        for damaged in ["", "1,2", "1,2 3,4", "1,2 3,4 open", "x,y 3,4 open id"] {
            assert_eq!(parse_layout(damaged), None, "{damaged}");
        }
        assert_eq!(parse_layout("1,2 NaN,1e30 open id").unwrap().1.size, WindowLayout::default().size);
    }
}
