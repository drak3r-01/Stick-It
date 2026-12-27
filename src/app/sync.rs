//! Changes made to the note files by other computers (through a cloud service) or by other programs.
use super::note_windows::Focus;
use super::{App, notes_from_files};
use crate::note::SharedNote;
use crate::storage::folder::{Event, LoadedFile};
use crate::storage::merge::merge_notes;
use crate::storage::{NoteContent, stable_hash};
use std::collections::HashMap;

impl App {
    pub(super) fn handle_folder_event(&self, event: Event) {
        match event {
            Event::Added { id, file, version } => self.add_received_note(LoadedFile { id, file, version }),
            Event::Changed { id, base, file, version } => match self.find_note(&id) {
                Some(note) => self.receive_change(&note, &base, &file, version),
                // Unless it was just moved to the trash.
                None if self.store().folder().is_known(&id) => self.add_received_note(LoadedFile { id, file, version }),
                None => {}
            },
            Event::Removed { id } => self.receive_removal(&id),
            Event::ConflictCopy { id, copy_id, base, file } => {
                self.receive_conflict_copy(&id, copy_id, base.as_deref(), file);
            }
            Event::SaveFailed { id, error } => {
                if let Some(note) = self.find_note(&id) {
                    note.borrow_mut().save_failed();
                }
                self.show_message(&format!("A note could not be saved: {error}"));
            }
        }
        self.update_list();
    }

    fn add_received_note(&self, file: LoadedFile) {
        if self.find_note(&file.id).is_some() {
            return;
        }
        for note in notes_from_files(vec![file], &HashMap::new()) {
            self.notes.borrow_mut().insert(0, note.clone());
            self.show_note(&note, Focus::Unchanged);
        }
    }

    /// The file of a note changed: combine the new version with what is being typed here.
    fn receive_change(&self, note: &SharedNote, base: &str, file: &str, version: u32) {
        let base = NoteContent::parse(base).content;
        let theirs = NoteContent::parse(file).content;
        let ours = note.borrow().content();
        note.borrow_mut().file_version = version;
        match merge_notes(&base, &ours, &theirs) {
            Some(merged) => {
                let must_save = merged != theirs;
                let mut note = note.borrow_mut();
                if merged != ours {
                    note.apply_external_change(merged);
                }
                if must_save {
                    note.save(&self.store());
                } else {
                    note.changes_are_saved();
                }
            }
            None => {
                // Both changed the same line: ours stays in the note, theirs becomes another note.
                self.keep_other_version(theirs);
                note.borrow_mut().save(&self.store());
            }
        }
    }

    fn receive_removal(&self, id: &str) {
        let Some(note) = self.find_note(id) else { return };
        if note.borrow().has_unsaved_changes() {
            return; // being edited here: the next save brings it back
        }
        self.notes.borrow_mut().retain(|other| !std::rc::Rc::ptr_eq(other, &note));
        self.hide_note(&note);
    }

    /// The cloud service could not choose between two versions of a note, and kept both in separate files.
    fn receive_conflict_copy(&self, id: &str, copy_id: String, base: Option<&str>, file: String) {
        let Some(note) = self.find_note(id) else {
            return self.add_received_note(LoadedFile { id: copy_id, file, version: 0 });
        };
        let ours = note.borrow().content();
        let theirs = NoteContent::parse(&file).content;
        if theirs != ours {
            let base = base.map(|base| NoteContent::parse(base).content);
            match base.and_then(|base| merge_notes(&base, &ours, &theirs)) {
                Some(merged) => {
                    let mut note = note.borrow_mut();
                    note.apply_external_change(merged);
                    note.save(&self.store());
                }
                None => self.keep_other_version(theirs),
            }
        }
        // Its content is safe now, in the note or in a new one.
        let _ = self.store().folder().trash(&copy_id);
        if let Some(copy) = self.find_note(&copy_id) {
            self.notes.borrow_mut().retain(|other| !std::rc::Rc::ptr_eq(other, &copy));
            self.hide_note(&copy);
        }
    }

    /// Copies that appeared while Stick-It was not running.
    pub(super) fn merge_conflict_copies(&self) {
        let copies = self.store().folder().conflict_copies();
        copies.into_iter().for_each(|copy| self.handle_folder_event(copy));
    }

    /// Keeps a version that could not be merged, as a note of its own.
    fn keep_other_version(&self, content: NoteContent) {
        let title = NoteContent::clean_title(&format!("{} (other version)", content.display_title()));
        // Several computers may do this at the same time: with an identifier made from the content, they all write the
        // same file.
        let id = format!("conflict-{:016x}", stable_hash(&content.serialize()));
        if self.find_note(&id).is_none() {
            let note = self.add_note(id, NoteContent { title, ..content }, Default::default());
            self.show_note(&note, Focus::Unchanged);
        }
    }
}
