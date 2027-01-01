//! What stays on this computer and is never shared: the chosen notes folder, the place of each note on the screen,
//! and the last version of each note known to be shared with the other computers (used to merge).
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Position of a window on the screens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScreenPosition {
    Physical([i32; 2]),
    /// Written by the first versions. It depends on the scale of a screen, and cannot tell which one: a note went to
    /// another place when two screens had different scales.
    Logical([f32; 2]),
}

/// Place of a note on the screens of this computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLayout {
    pub position: Option<ScreenPosition>,
    /// In logical pixels.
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

/// Stick-It never showed a note on this computer. Otherwise a missing notes folder disappeared, for example with its
/// drive, and an empty one must not take its place.
pub fn is_first_start() -> bool {
    let has_layouts = |folder: std::fs::DirEntry| folder.path().join("layouts.txt").is_file();
    chosen_folder().is_none() && !std::fs::read_dir(state_folder()).into_iter().flatten().flatten().any(has_layouts)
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

fn state_folder() -> PathBuf {
    let default = || dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("stick-it");
    std::env::var_os("STICKIT_STATE_DIR").map_or_else(default, PathBuf::from)
}

/// Replaces the report of the previous crash.
pub fn save_crash_report(report: &str) {
    let _ = super::write_atomically(&state_folder().join("crash.txt"), report);
}

/// Folder of the PDF files made to print notes. The ones of the previous days are deleted.
pub fn prepare_print_folder() -> io::Result<PathBuf> {
    const KEPT: Duration = Duration::from_secs(24 * 3600);
    let folder = state_folder().join("print");
    super::create_private_folder(&folder)?;
    for entry in std::fs::read_dir(&folder)?.flatten() {
        let age = entry.metadata().and_then(|metadata| metadata.modified()).ok().and_then(|time| time.elapsed().ok());
        if age.is_some_and(|age| age > KEPT) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(folder)
}

pub struct LocalState {
    folder: PathBuf,
}

impl LocalState {
    /// State kept for the notes stored in `notes_folder`.
    pub fn for_folder(notes_folder: &Path) -> Self {
        let path = std::fs::canonicalize(notes_folder).unwrap_or_else(|_| notes_folder.to_path_buf());
        LocalState { folder: state_folder().join(format!("{:016x}", super::stable_hash(&path.to_string_lossy()))) }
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

    /// Deletes what is kept for notes that no longer exist: a deleted note must not leave a copy here for ever.
    pub fn forget_other_notes(&self, ids: &HashSet<&str>) {
        // An empty folder may only be unavailable for a moment.
        if ids.is_empty() {
            return;
        }
        super::remove_leftovers(&self.folder);
        super::remove_leftovers(&self.folder.join("shared"));
        for entry in std::fs::read_dir(self.folder.join("shared")).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if name.to_str().and_then(|name| name.strip_suffix(".md")).is_some_and(|id| !ids.contains(id)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn shared_version_path(&self, id: &str) -> PathBuf {
        self.folder.join("shared").join(format!("{id}.md"))
    }
}

/// `@x,y width,height open id`, the position being `-` when unknown, and without `@` when it is in logical pixels. The id
/// comes last: it may contain spaces.
fn format_layout(id: &str, layout: &WindowLayout) -> String {
    let position = match layout.position {
        None => "-".to_string(),
        Some(ScreenPosition::Physical([x, y])) => format!("@{x},{y}"),
        Some(ScreenPosition::Logical([x, y])) => format!("{x:.0},{y:.0}"),
    };
    let [width, height] = layout.size;
    format!("{position} {width:.0},{height:.0} {} {id}", if layout.open { "open" } else { "hidden" })
}

fn parse_layout(line: &str) -> Option<(String, WindowLayout)> {
    let is_physical = line.starts_with('@');
    let mut parts = line.trim_start_matches('@').splitn(4, ' ');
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
        position: is_finite(position).then_some(match is_physical {
            true => ScreenPosition::Physical(position.map(|v| v.clamp(-1e5, 1e5) as i32)),
            false => ScreenPosition::Logical(position.map(|v| v.clamp(-1e5, 1e5))),
        }),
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
            WindowLayout { position: Some(ScreenPosition::Physical([-1200, 40])), size: [300.0, 200.0], open: true },
            WindowLayout { position: Some(ScreenPosition::Logical([12.0, 40.0])), size: [300.0, 200.0], open: true },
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
