//! The notes folder: one `.md` file per note, possibly synchronized with other computers by a cloud service.
//!
//! `Folder` remembers the content of every file as this computer last read or wrote it. A file whose content differs
//! was changed by someone else: it is never overwritten blindly, but reported as an `Event` so that both versions can
//! be merged.
use super::local_state::LocalState;
use super::{remove_leftovers, write_atomically};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TRASH: &str = ".trash";
/// Name of the trash in version 1.0.
const OLD_TRASH: &str = ".corbeille";
/// A sticky note is never this big: such a file is something else, and would take gigabytes of memory to display.
pub const MAX_NOTE_BYTES: u64 = 4 << 20;
/// Sync clients sometimes replace a file by deleting it first: wait before believing that a note was deleted.
const DELETION_DELAY: Duration = Duration::from_millis(1500);

/// A change made outside of this process: by another computer, a text editor, the file explorer…
#[derive(Debug, PartialEq)]
pub enum Event {
    /// `base` is the previous content, from which both the new one and our unsaved changes come.
    Changed {
        id: String,
        base: String,
        file: String,
        version: u32,
    },
    Added {
        id: String,
        file: String,
        version: u32,
    },
    Removed {
        id: String,
    },
    /// The cloud service kept two versions of note `id`, the second one in a file named after `copy_id`.
    /// `base` is the last version known to be shared by all computers.
    ConflictCopy {
        id: String,
        copy_id: String,
        base: Option<String>,
        file: String,
    },
    SaveFailed {
        id: String,
        error: String,
    },
}

/// What this computer knows about a file.
struct KnownFile {
    content: String,
    stamp: Stamp,
    /// Incremented when someone else changes the file.
    version: u32,
    missing_since: Option<Instant>,
}

/// Modification time and size: when both are unchanged, there is no need to read the file again.
type Stamp = (Option<SystemTime>, u64);

pub struct LoadedFile {
    pub id: String,
    pub file: String,
    pub version: u32,
}

pub struct TrashedFile {
    pub id: String,
    pub file: String,
}

pub struct Folder {
    path: PathBuf,
    local: LocalState,
    known: HashMap<String, KnownFile>,
}

impl Folder {
    pub fn new(path: PathBuf, local: LocalState) -> Self {
        Folder { path, local, known: HashMap::new() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn local(&self) -> &LocalState {
        &self.local
    }

    /// Is this note in the folder, as far as this computer knows?
    pub fn is_known(&self, id: &str) -> bool {
        self.known.contains_key(id)
    }

    fn file_path(&self, id: &str) -> PathBuf {
        self.path.join(format!("{id}.md"))
    }

    fn trash_path(&self, id: &str) -> PathBuf {
        self.path.join(TRASH).join(format!("{id}.md"))
    }

    /// Reads every note, sorted by id. The second value is the number of files skipped (too big or not text).
    pub fn load(&mut self) -> (Vec<LoadedFile>, usize) {
        self.adopt_old_trash();
        remove_leftovers(&self.path);
        let (mut loaded, mut skipped) = (vec![], 0);
        let files = self.list_files().unwrap_or_default();
        self.local.forget_other_notes(&files.iter().map(|(id, _)| id.as_str()).collect());
        for (id, stamp) in files {
            match self.read(&id, stamp) {
                Some(content) => {
                    loaded.push(LoadedFile { id: id.clone(), file: content.clone(), version: 0 });
                    self.known.insert(id, KnownFile { content, stamp, version: 0, missing_since: None });
                }
                None => skipped += 1,
            }
        }
        loaded.sort_by(|a, b| a.id.cmp(&b.id));
        (loaded, skipped)
    }

    /// Ids and stamps of the note files. Links are ignored: they could lead out of the folder.
    fn list_files(&self) -> io::Result<Vec<(String, Stamp)>> {
        let mut files = vec![];
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|name| name.to_str()) else { continue };
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.is_file() && path.extension().is_some_and(|extension| extension == "md") {
                files.push((id.to_string(), (metadata.modified().ok(), metadata.len())));
            }
        }
        Ok(files)
    }

    fn read(&self, id: &str, stamp: Stamp) -> Option<String> {
        if stamp.1 > MAX_NOTE_BYTES {
            return None;
        }
        fs::read_to_string(self.file_path(id)).ok()
    }

    fn stamp_on_disk(&self, id: &str) -> Option<Stamp> {
        let metadata = fs::metadata(self.file_path(id)).ok()?;
        Some((metadata.modified().ok(), metadata.len()))
    }

    /// Writes a note. `version` is the version of the file that `file` takes into account: when someone else changed
    /// the file since, nothing is written and the change is returned, to be merged first.
    pub fn save(&mut self, id: &str, file: &str, version: u32) -> Option<Event> {
        let failed = |error: &str| Some(Event::SaveFailed { id: id.to_string(), error: error.to_string() });
        if !self.path.is_dir() {
            // Unplugged drive, folder moved by its cloud service… A new one at the same place would prevent the notes
            // from coming back there. The application only creates it when it starts for the first time.
            return failed("the notes folder cannot be found");
        }
        if !self.known.contains_key(id)
            && let Some(stamp) = self.stamp_on_disk(id)
        {
            // The file came back after its deletion, for example because the other computer still edits the note.
            let Some(content) = self.read(id, stamp) else {
                return failed("another file has the same name and cannot be read");
            };
            let base = self.local.shared_version(id).unwrap_or_default();
            let is_same = content == file;
            let known = KnownFile { content: content.clone(), stamp, version: version + 1, missing_since: None };
            self.known.insert(id.to_string(), known);
            if !is_same {
                return Some(Event::Changed { id: id.to_string(), base, file: content, version: version + 1 });
            }
            self.known.get_mut(id)?.version = version;
        }
        if let Some(known) = self.known.get(id) {
            if known.version != version {
                return None; // the change was reported already, and the merged note will be saved again
            }
            let on_disk = self.stamp_on_disk(id);
            if let Some(stamp) = on_disk.filter(|stamp| *stamp != known.stamp) {
                if let Some(event) = self.check_file(id, stamp) {
                    return Some(event);
                }
                if self.known[id].stamp != stamp {
                    return failed("the file was changed by another program and cannot be read");
                }
            }
            if on_disk.is_some() && self.known[id].content == file {
                return None;
            }
            if !self.local.has_shared_version(id) {
                self.local.set_shared_version(id, &self.known[id].content);
            }
        }
        if let Err(error) = write_atomically(&self.file_path(id), file) {
            return failed(&error.to_string());
        }
        let stamp = self.stamp_on_disk(id).unwrap_or((None, 0));
        self.known.insert(id.to_string(), KnownFile { content: file.to_string(), stamp, version, missing_since: None });
        None
    }

    /// Reads a file whose stamp changed, and reports it if its content changed too.
    fn check_file(&mut self, id: &str, stamp: Stamp) -> Option<Event> {
        let content = self.read(id, stamp)?;
        let known = self.known.get_mut(id)?;
        known.stamp = stamp;
        known.missing_since = None;
        if known.content == content {
            return None;
        }
        known.version += 1;
        let base = std::mem::replace(&mut known.content, content.clone());
        let version = known.version;
        self.local.set_shared_version(id, &content);
        Some(Event::Changed { id: id.to_string(), base, file: content, version })
    }

    /// Looks for changes made by others. The second value tells to scan again soon, to confirm a deletion.
    pub fn scan(&mut self) -> (Vec<Event>, bool) {
        // Folder unavailable (unplugged drive, cloud service stopped): this does not mean the notes were deleted.
        let Ok(files) = self.list_files() else { return (vec![], false) };
        // Everything disappears at once: an empty mount point, or a cloud service that signs out. The notes stay open.
        if files.is_empty() && self.known.len() > 1 {
            return (vec![], false);
        }
        let mut events = vec![];
        for (id, stamp) in &files {
            let Some(known) = self.known.get_mut(id) else {
                events.extend(self.new_file(id, *stamp));
                continue;
            };
            known.missing_since = None;
            if known.stamp != *stamp {
                events.extend(self.check_file(id, *stamp));
            }
        }
        let present: HashSet<&str> = files.iter().map(|(id, _)| id.as_str()).collect();
        let (mut removed, mut to_confirm) = (vec![], false);
        for (id, known) in self.known.iter_mut().filter(|(id, _)| !present.contains(id.as_str())) {
            if known.missing_since.get_or_insert_with(Instant::now).elapsed() >= DELETION_DELAY {
                removed.push(id.clone());
            } else {
                to_confirm = true;
            }
        }
        for id in removed {
            self.known.remove(&id);
            events.push(Event::Removed { id });
        }
        (events, to_confirm)
    }

    fn new_file(&mut self, id: &str, stamp: Stamp) -> Option<Event> {
        let content = self.read(id, stamp)?;
        self.known
            .insert(id.to_string(), KnownFile { content: content.clone(), stamp, version: 0, missing_since: None });
        Some(match conflict_copy_of(id, |original| self.known.contains_key(original)) {
            Some(original) => Event::ConflictCopy {
                base: self.local.shared_version(&original),
                id: original,
                copy_id: id.to_string(),
                file: content,
            },
            None => Event::Added { id: id.to_string(), file: content, version: 0 },
        })
    }

    /// Conflicting copies already in the folder when Stick-It starts: `(original, copy)`.
    pub fn conflict_copies(&self) -> Vec<Event> {
        let copies = self.known.iter().filter_map(|(copy_id, known)| {
            let id = conflict_copy_of(copy_id, |original| self.known.contains_key(original))?;
            let base = self.local.shared_version(&id);
            Some(Event::ConflictCopy { id, copy_id: copy_id.clone(), base, file: known.content.clone() })
        });
        copies.collect()
    }

    /// Moves a note to the `.trash` subfolder rather than destroying it, and returns its id there.
    pub fn trash(&mut self, id: &str) -> io::Result<String> {
        // Fails if the notes folder itself is missing.
        let _ = fs::create_dir(self.path.join(TRASH));
        // Another note of the same name may be in the trash already.
        let taken = self.trash_path(id).exists();
        let trashed_id = if taken { format!("{id} {}", self.new_id()) } else { id.to_string() };
        fs::rename(self.file_path(id), self.trash_path(&trashed_id))?;
        self.known.remove(id);
        // Date of deletion, to list the latest first.
        if let Ok(file) = fs::File::options().write(true).open(self.trash_path(&trashed_id)) {
            let _ = file.set_modified(SystemTime::now());
        }
        Ok(trashed_id)
    }

    /// Deletes for good the notes of the trash: exactly the ones that `list_trash` shows. Whatever else the folder
    /// contains stays.
    pub fn empty_trash(&mut self) -> io::Result<()> {
        self.list_trash().iter().try_for_each(|note| fs::remove_file(self.trash_path(&note.id)))
    }

    /// Removes a file just written by `save`, when the notes cannot move to this folder after all.
    pub fn take_back(&mut self, id: &str) {
        let is_unchanged = self.known.get(id).is_some_and(|known| self.stamp_on_disk(id) == Some(known.stamp));
        if is_unchanged && fs::remove_file(self.file_path(id)).is_ok() {
            self.known.remove(id);
        }
    }

    /// Takes a note out of the trash and returns its content.
    pub fn restore(&mut self, id: &str) -> io::Result<LoadedFile> {
        let content = fs::read_to_string(self.trash_path(id))?;
        let restored_id = self.free_id(id);
        fs::rename(self.trash_path(id), self.file_path(&restored_id))?;
        let stamp = self.stamp_on_disk(&restored_id).unwrap_or((None, 0));
        let known = KnownFile { content: content.clone(), stamp, version: 0, missing_since: None };
        self.known.insert(restored_id.clone(), known);
        Ok(LoadedFile { id: restored_id, file: content, version: 0 })
    }

    /// Notes in the trash, latest first.
    pub fn list_trash(&self) -> Vec<TrashedFile> {
        let trash = self.path.join(TRASH);
        let mut files: Vec<(SystemTime, String)> = fs::read_dir(&trash)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let id = entry.path().file_name()?.to_str()?.strip_suffix(".md")?.to_string();
                let metadata = entry.metadata().ok()?;
                let is_note = metadata.is_file() && metadata.len() <= MAX_NOTE_BYTES;
                is_note.then(|| (metadata.modified().unwrap_or(UNIX_EPOCH), id))
            })
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        let read = |id: String| Some(TrashedFile { file: fs::read_to_string(self.trash_path(&id)).ok()?, id });
        files.into_iter().take(200).filter_map(|(_, id)| read(id)).collect()
    }

    /// Notes deleted with version 1.0 join the others.
    fn adopt_old_trash(&self) {
        let old = self.path.join(OLD_TRASH);
        let Ok(entries) = fs::read_dir(&old) else { return };
        let _ = fs::create_dir(self.path.join(TRASH));
        for entry in entries.flatten() {
            let target = self.path.join(TRASH).join(entry.file_name());
            if !target.exists() {
                let _ = fs::rename(entry.path(), target);
            }
        }
        let _ = fs::remove_dir(&old); // only succeeds when it is empty
    }

    /// An id made from the current time, unused in this folder.
    pub fn new_id(&self) -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());
        (now..).map(|ms| format!("note-{ms}")).find(|id| self.is_free(id)).unwrap()
    }

    /// `id`, or a new one if it is taken.
    pub fn free_id(&self, id: &str) -> String {
        if self.is_free(id) { id.to_string() } else { self.new_id() }
    }

    fn is_free(&self, id: &str) -> bool {
        !self.known.contains_key(id) && !self.file_path(id).exists()
    }
}

/// The note that `id` is a conflicting copy of, according to how sync services name these copies:
/// - OneDrive: `note-DESKTOP-1A2B3C`
/// - Google Drive: `note (1)`
/// - Dropbox, Nextcloud, Box…: `note (Ann's conflicted copy 2026-12-21)`, sometimes translated
/// - Syncthing: `note.sync-conflict-20261221-101010-ABCDEFG`
fn conflict_copy_of(id: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let mut candidates = vec![];
    if let Some((original, _)) = id.split_once(".sync-conflict-") {
        candidates.push(original);
    }
    if let Some((original, detail)) = id.rsplit_once(" (")
        && detail.to_lowercase().contains("confli")
    {
        candidates.push(original);
    }
    // Ids made by Stick-It are `note-` and digits: anything after them was added by a sync service. The names chosen
    // by the user are left alone: "report-2026" is not a copy of "report".
    if let Some(rest) = id.strip_prefix("note-") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (original, suffix) = id.split_at("note-".len() + digits);
        let numbered = suffix.strip_prefix(" (").and_then(|s| s.strip_suffix(')'));
        let is_number = numbered.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if digits >= 13 && (is_number || suffix.len() > 1 && suffix.starts_with('-')) {
            candidates.push(original);
        }
    }
    candidates.into_iter().find(|original| exists(original)).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two computers sharing one folder; removed when the test ends.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("stickit-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("notes")).unwrap();
            TestFolder(path)
        }

        fn computer(&self, name: &str) -> Folder {
            let mut folder = Folder::new(self.0.join("notes"), LocalState::at(self.0.join(name)));
            folder.load();
            folder
        }

        fn write(&self, file_name: &str, content: &str) {
            fs::write(self.0.join("notes").join(file_name), content).unwrap();
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_change_from_another_computer_is_never_overwritten() {
        let shared = TestFolder::new("overwrite");
        shared.write("a.md", "one");
        let (mut home, mut work) = (shared.computer("home"), shared.computer("work"));
        assert_eq!(home.save("a", "one, two", 0), None);
        // The other computer did not notice yet, and saves its own change.
        let expected = Event::Changed { id: "a".into(), base: "one".into(), file: "one, two".into(), version: 1 };
        assert_eq!(work.save("a", "ONE", 0), Some(expected));
        assert_eq!(fs::read_to_string(work.file_path("a")).unwrap(), "one, two");
        // A save requested before the merge is ignored; the merged note is written.
        assert_eq!(work.save("a", "ONE!", 0), None);
        assert_eq!(fs::read_to_string(work.file_path("a")).unwrap(), "one, two");
        assert_eq!(work.save("a", "ONE, two", 1), None);
        assert_eq!(home.scan().0.len(), 1);
    }

    #[test]
    fn own_saves_are_not_reported() {
        let shared = TestFolder::new("own");
        let mut home = shared.computer("home");
        assert_eq!(home.save("a", "one", 0), None);
        assert_eq!(home.save("a", "two", 0), None);
        assert_eq!(home.scan(), (vec![], false));
    }

    #[test]
    fn added_and_removed_notes() {
        let shared = TestFolder::new("added");
        let (mut home, mut work) = (shared.computer("home"), shared.computer("work"));
        home.save("a", "text", 0);
        let added = Event::Added { id: "a".into(), file: "text".into(), version: 0 };
        assert_eq!(work.scan(), (vec![added], false));
        home.trash("a").unwrap();
        // Only believed after a while.
        assert_eq!(work.scan(), (vec![], true));
        work.known.get_mut("a").unwrap().missing_since = Some(Instant::now() - DELETION_DELAY);
        assert_eq!(work.scan(), (vec![Event::Removed { id: "a".into() }], false));
        // The folder itself disappears: nothing was deleted.
        home.save("b", "text", 0);
        work.scan();
        fs::rename(shared.0.join("notes"), shared.0.join("away")).unwrap();
        assert_eq!(work.scan(), (vec![], false));
        // And nothing takes its place.
        assert!(matches!(work.save("b", "new text", 0), Some(Event::SaveFailed { .. })));
        assert!(work.trash("b").is_err());
        assert!(!shared.0.join("notes").exists());
    }

    #[test]
    fn conflict_copies_come_with_the_last_shared_version() {
        let shared = TestFolder::new("conflict");
        shared.write("note-1766000000000.md", "one");
        let mut home = shared.computer("home");
        home.save("note-1766000000000", "one\nhome", 0);
        shared.write("note-1766000000000-DESKTOP-42.md", "one\nwork");
        let expected = Event::ConflictCopy {
            id: "note-1766000000000".into(),
            copy_id: "note-1766000000000-DESKTOP-42".into(),
            base: Some("one".into()),
            file: "one\nwork".into(),
        };
        assert_eq!(home.scan(), (vec![expected], false));
        assert_eq!(home.conflict_copies().len(), 1);
    }

    #[test]
    fn names_of_conflict_copies() {
        let exists = |id: &str| matches!(id, "note-1766000000000" | "todo" | "my list");
        for (id, original) in [
            ("note-1766000000000-DESKTOP-42", Some("note-1766000000000")),
            ("note-1766000000000 (1)", Some("note-1766000000000")),
            ("note-1766000000000 (Ann's conflicted copy 2026-12-21)", Some("note-1766000000000")),
            ("todo (Copie en conflit de PC 2026-12-21)", Some("todo")),
            ("my list.sync-conflict-20261221-101010-ABCDEFG", Some("my list")),
            ("todo-2026", None),
            ("todo (1)", None),
            ("note-1766000000000", None),
            ("note-1766000000001", None),
            ("note-1766000000000 - Copy", None),
            ("note-1766000000002-PC", None),
        ] {
            assert_eq!(conflict_copy_of(id, exists).as_deref(), original, "{id}");
        }
    }

    #[test]
    fn trash_and_restore() {
        let shared = TestFolder::new("trash");
        let mut home = shared.computer("home");
        home.save("a", "first", 0);
        home.trash("a").unwrap();
        home.save("a", "second", 0);
        // The name is taken: the restored note gets another one instead of replacing the current note.
        let restored = home.restore("a").unwrap();
        assert!(restored.id != "a" && restored.file == "first");
        assert_eq!(fs::read_to_string(home.file_path("a")).unwrap(), "second");
        assert!(home.list_trash().is_empty());
    }

    #[test]
    fn emptying_the_trash_only_deletes_its_notes() {
        let shared = TestFolder::new("empty-trash");
        let mut home = shared.computer("home");
        for id in ["a", "b"] {
            home.save(id, "text", 0);
        }
        home.trash("a").unwrap();
        fs::create_dir_all(shared.0.join("notes/.trash/folder.md")).unwrap();
        shared.write(".trash/photo.jpg", "not a note");
        home.empty_trash().unwrap();
        assert!(home.list_trash().is_empty());
        assert!(shared.0.join("notes/.trash/photo.jpg").exists() && shared.0.join("notes/.trash/folder.md").exists());
        assert_eq!(fs::read_to_string(home.file_path("b")).unwrap(), "text");
    }

    #[test]
    fn a_file_that_comes_back_is_not_overwritten() {
        let shared = TestFolder::new("back");
        let mut home = shared.computer("home");
        home.save("a", "one", 0);
        home.known.remove("a"); // its deletion was reported
        shared.write("a.md", "from the other computer");
        let changed = home.save("a", "mine", 0);
        assert!(matches!(changed, Some(Event::Changed { version: 1, .. })), "{changed:?}");
        assert_eq!(fs::read_to_string(home.file_path("a")).unwrap(), "from the other computer");
        assert_eq!(home.save("a", "both", 1), None);
        assert_eq!(fs::read_to_string(home.file_path("a")).unwrap(), "both");
    }

    #[test]
    fn an_emptied_folder_does_not_close_the_notes() {
        let shared = TestFolder::new("emptied");
        let mut home = shared.computer("home");
        home.save("a", "one", 0);
        home.save("b", "two", 0);
        for id in ["a", "b"] {
            fs::remove_file(home.file_path(id)).unwrap();
        }
        assert_eq!(home.scan(), (vec![], false));
        assert!(home.known["a"].missing_since.is_none());
    }

    #[test]
    fn deleted_notes_are_forgotten_by_the_local_state() {
        let shared = TestFolder::new("forgotten");
        let mut home = shared.computer("home");
        for id in ["a", "b"] {
            home.save(id, "one", 0);
            home.save(id, "two", 0);
        }
        home.trash("a").unwrap();
        let home = shared.computer("home");
        assert!(!home.local().has_shared_version("a") && home.local().has_shared_version("b"));
    }

    #[test]
    fn trash_of_version_1_0_is_adopted() {
        let shared = TestFolder::new("old-trash");
        fs::create_dir_all(shared.0.join("notes/.corbeille")).unwrap();
        shared.write(".corbeille/old.md", "old");
        let home = shared.computer("home");
        assert_eq!(home.list_trash().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["old"]);
        assert!(!shared.0.join("notes/.corbeille").exists());
    }

    #[test]
    fn huge_and_binary_files_are_skipped() {
        let shared = TestFolder::new("skipped");
        shared.write("a.md", "fine");
        fs::write(shared.0.join("notes/binary.md"), [0xFF, 0xFE, 0x00]).unwrap();
        shared.write("huge.md", &"x".repeat(MAX_NOTE_BYTES as usize + 1));
        let mut folder = Folder::new(shared.0.join("notes"), LocalState::at(shared.0.join("home")));
        let (loaded, skipped) = folder.load();
        assert_eq!((loaded.len(), skipped), (1, 2));
    }

    /// Two computers and another program do anything in the same folder. Nothing written by someone else may be
    /// overwritten without having been read, and the files that are not notes may not be touched.
    #[test]
    fn random_actions_lose_nothing() {
        use crate::random_tests::for_each_seed;
        use std::collections::HashSet;
        for_each_seed(60, |random| {
            let shared = TestFolder::new(&format!("random-{}", random.below(usize::MAX)));
            let others =
                ["photo.jpg", "notes.txt", "a.md.bak", "b", "sub/c.md", ".obsidian/app.json", ".trash/old.pdf"];
            for name in others {
                let path = shared.0.join("notes").join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, name).unwrap();
            }
            let mut computers = [shared.computer("home"), shared.computer("work")];
            let mut seen = [HashSet::new(), HashSet::new()];
            let mut versions = [HashMap::new(), HashMap::new()];
            for step in 0..60 {
                let (who, id) = (random.below(2), ["a", "b", "c d", "é"][random.below(4)]);
                let (computer, seen, versions) = (&mut computers[who], &mut seen[who], &mut versions[who]);
                // Always another length: a file is recognized by its size and its date.
                let text = "x".repeat(step + 1);
                let path = shared.0.join("notes").join(format!("{id}.md"));
                let before = fs::read_to_string(&path).ok();
                let events = match random.below(10) {
                    0..=3 => computer.save(id, &text, versions.get(id).copied().unwrap_or(0)).into_iter().collect(),
                    4..=6 => computer.scan().0,
                    7 => {
                        let was_known = computer.is_known(id);
                        assert_eq!(computer.trash(id).is_ok(), before.is_some());
                        assert!(before.is_none() || !path.exists(), "{was_known}");
                        vec![]
                    }
                    8 => {
                        let trashed = computer.list_trash();
                        if let Some(note) = trashed.get(random.below(trashed.len().max(1))) {
                            let restored = computer.restore(&note.id).unwrap();
                            assert_eq!(restored.file, note.file);
                            seen.insert(restored.file);
                        }
                        vec![]
                    }
                    _ => {
                        fs::write(&path, &text).unwrap(); // the other program
                        continue;
                    }
                };
                let after = fs::read_to_string(&path).ok();
                if after.as_ref() == Some(&text) {
                    assert!(before.is_none_or(|before| seen.contains(&before)), "{id} was overwritten");
                    seen.insert(text);
                }
                for event in events {
                    if let Event::Changed { id, file, version, .. } | Event::Added { id, file, version } = event {
                        seen.insert(file);
                        versions.insert(id, version);
                    }
                }
            }
            computers[0].empty_trash().unwrap();
            assert!(computers[0].list_trash().is_empty());
            for name in others {
                assert_eq!(fs::read_to_string(shared.0.join("notes").join(name)).unwrap(), name);
            }
            let names = fs::read_dir(shared.0.join("notes")).unwrap().map(|entry| entry.unwrap().file_name());
            let names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
            let is_expected = |name: &String| {
                name.ends_with(".md")
                    || name == ".trash"
                    || others.iter().any(|other| other.split('/').next() == Some(name))
            };
            assert!(names.iter().all(is_expected), "{names:?}");
        });
    }
}
