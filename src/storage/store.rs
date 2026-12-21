//! Runs the notes folder on a background thread: typing never waits for the disk, an antivirus or a cloud service.
use super::WindowLayout;
use super::folder::{Event, Folder};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

enum Job {
    Save {
        id: String,
        file: String,
        version: u32,
    },
    SaveLayouts(HashMap<String, WindowLayout>),
    Scan,
    /// Answers when every job requested before it is done.
    Barrier(Sender<()>),
}

/// Handle on the notes folder. Dropping it stops watching the folder.
pub struct NoteStore {
    folder: Arc<Mutex<Folder>>,
    jobs: Sender<Job>,
    stopped: Arc<AtomicBool>,
}

impl NoteStore {
    /// `on_event` is called from a background thread for each change made by someone else, and each failure.
    pub fn start(folder: Folder, on_event: impl Fn(Event) + Send + 'static) -> Self {
        let path = folder.path().to_path_buf();
        let folder = Arc::new(Mutex::new(folder));
        let (jobs, requested) = channel();
        let worker_folder = folder.clone();
        let worker_jobs = jobs.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stopped = stopped.clone();
        std::thread::spawn(move || run_jobs(&worker_folder, &requested, &worker_jobs, &worker_stopped, &on_event));

        watch(path, jobs.clone(), stopped.clone());
        NoteStore { folder, jobs, stopped }
    }

    /// Saves in the background.
    pub fn save(&self, id: &str, file: String, version: u32) {
        let _ = self.jobs.send(Job::Save { id: id.to_string(), file, version });
    }

    /// Saves the places of the windows in the background.
    pub fn save_layouts(&self, layouts: HashMap<String, WindowLayout>) {
        let _ = self.jobs.send(Job::SaveLayouts(layouts));
    }

    /// Looks for changes in the background.
    pub fn scan(&self) {
        let _ = self.jobs.send(Job::Scan);
    }

    /// Waits for the saves already requested to reach the disk.
    pub fn finish_saves(&self) {
        let (done, wait) = channel();
        if self.jobs.send(Job::Barrier(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    /// Direct access, once the saves already requested are done.
    pub fn folder(&self) -> MutexGuard<'_, Folder> {
        self.finish_saves();
        lock(&self.folder)
    }
}

impl Drop for NoteStore {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

fn lock(folder: &Mutex<Folder>) -> MutexGuard<'_, Folder> {
    folder.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run_jobs(
    folder: &Mutex<Folder>,
    requested: &Receiver<Job>,
    jobs: &Sender<Job>,
    stopped: &AtomicBool,
    on_event: &dyn Fn(Event),
) {
    while let Ok(job) = requested.recv() {
        match job {
            Job::Save { id, file, version } => {
                let event = lock(folder).save(&id, &file, version);
                if let Some(event) = event {
                    on_event(event);
                }
            }
            Job::SaveLayouts(layouts) => {
                // Not worth a warning: at worst, a window opens at its previous place.
                let _ = lock(folder).local().save_layouts(&layouts);
            }
            // The notes moved to another folder: this one no longer matters.
            Job::Scan if stopped.load(Ordering::Relaxed) => {}
            Job::Scan => {
                let (events, scan_again) = lock(folder).scan();
                events.into_iter().for_each(on_event);
                if scan_again {
                    let jobs = jobs.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(2));
                        let _ = jobs.send(Job::Scan);
                    });
                }
            }
            Job::Barrier(done) => {
                let _ = done.send(());
            }
        }
    }
}

/// Requests a scan shortly after something changes in the folder. The thread sleeps the rest of the time.
fn watch(path: PathBuf, jobs: Sender<Job>, stopped: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        crate::platform::watch_folder(&path, || {
            // Sync clients write in several steps: look once they are done.
            std::thread::sleep(Duration::from_millis(400));
            !stopped.load(Ordering::Relaxed) && jobs.send(Job::Scan).is_ok()
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::local_state::LocalState;

    #[test]
    fn saves_keep_their_order_and_changes_are_noticed() {
        let root = std::env::temp_dir().join(format!("stickit-store-{}", std::process::id()));
        let notes = root.join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        let (sender, events) = channel();
        let folder = Folder::new(notes.clone(), LocalState::at(root.join("state")));
        let store = NoteStore::start(folder, move |event| sender.send(event).unwrap());
        for text in ["one", "two", "three"] {
            store.save("a", text.into(), 0);
        }
        store.finish_saves();
        assert_eq!(std::fs::read_to_string(notes.join("a.md")).unwrap(), "three");

        std::fs::write(notes.join("b.md"), "from elsewhere").unwrap();
        // Without a folder watcher on this system, the scan requested when a note gets the focus finds it.
        if cfg!(not(any(windows, target_os = "linux"))) {
            store.scan();
        }
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event, Event::Added { id: "b".into(), file: "from elsewhere".into(), version: 0 });
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }
}
