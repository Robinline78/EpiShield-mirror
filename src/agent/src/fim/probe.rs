//! Turns raw notifications into `file` events (`created`, `modified`, `deleted`).

use super::hash::sha256_file;
use super::watcher::{FileWatcher, RawEvent, RawKind};
use crate::event::{Details, Event, EventKind, FileAction};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

pub struct FimProbe<W> {
    watcher: W,
    recursive: bool,
    /// Files created but not closed yet: their `created` event is sent
    /// at `ClosedWrite`, so the hash is the one of the written content.
    pending_created: HashSet<PathBuf>,
}

impl<W: FileWatcher> FimProbe<W> {
    pub fn new(watcher: W, recursive: bool) -> Self {
        FimProbe {
            watcher,
            recursive,
            pending_created: HashSet::new(),
        }
    }

    /// Starts watching `dir`, and its sub-directories when recursive.
    /// Files already present are not reported.
    pub fn add_root(&mut self, dir: &Path) -> io::Result<()> {
        self.watcher.watch(dir)?;
        if self.recursive {
            self.watch_tree(dir, &mut Vec::new());
        }
        Ok(())
    }

    /// Sends the events to `events` until the watcher closes
    /// or the receiver is dropped.
    pub async fn run(mut self, events: mpsc::Sender<Event>) {
        while let Some(raw) = self.watcher.next_event().await {
            for event in self.handle(raw).await {
                if events.send(event).await.is_err() {
                    return;
                }
            }
        }
    }

    async fn handle(&mut self, raw: RawEvent) -> Vec<Event> {
        if raw.is_dir {
            return self.handle_dir(raw).await;
        }

        match raw.kind {
            RawKind::Created if is_regular_file(&raw.path) => {
                self.pending_created.insert(raw.path);
                Vec::new()
            }
            // Symlink, fifo...: no ClosedWrite will follow.
            RawKind::Created => vec![file_event(FileAction::Created, &raw.path, None)],
            RawKind::ClosedWrite => {
                let action = if self.pending_created.remove(&raw.path) {
                    FileAction::Created
                } else {
                    FileAction::Modified
                };
                vec![hashed_event(action, raw.path).await]
            }
            // A move does not trigger ClosedWrite: hash it now.
            RawKind::MovedIn => vec![hashed_event(FileAction::Created, raw.path).await],
            RawKind::Deleted | RawKind::MovedOut => {
                self.pending_created.remove(&raw.path);
                vec![file_event(FileAction::Deleted, &raw.path, None)]
            }
        }
    }

    /// A new directory is watched when recursive. Files already inside
    /// (moved in with it, or written before the watch was added) are
    /// reported as created. Deleted directories are ignored: each file
    /// inside has its own `deleted` event. A directory moved out gets no
    /// event for its files, so it is reported itself as deleted.
    async fn handle_dir(&mut self, raw: RawEvent) -> Vec<Event> {
        if raw.kind == RawKind::MovedOut {
            return vec![file_event(FileAction::Deleted, &raw.path, None)];
        }
        if !self.recursive || !matches!(raw.kind, RawKind::Created | RawKind::MovedIn) {
            return Vec::new();
        }
        if let Err(e) = self.watcher.watch(&raw.path) {
            eprintln!("FIM: cannot watch {}: {e}", raw.path.display());
            return Vec::new();
        }

        let mut files = Vec::new();
        self.watch_tree(&raw.path, &mut files);

        let mut events = Vec::with_capacity(files.len());
        for file in files {
            events.push(hashed_event(FileAction::Created, file).await);
        }
        events
    }

    /// Watches every sub-directory of `dir` and collects the other entries
    /// in `files`. Symlinks to directories are not followed (no loops).
    fn watch_tree(&mut self, dir: &Path, files: &mut Vec<PathBuf>) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                eprintln!("FIM: cannot read {}: {e}", dir.display());
                return;
            }
        };

        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if !file_type.is_dir() {
                files.push(path);
                continue;
            }
            match self.watcher.watch(&path) {
                Ok(()) => self.watch_tree(&path, files),
                Err(e) => eprintln!("FIM: cannot watch {}: {e}", path.display()),
            }
        }
    }
}

/// Event with the file hash. A file that cannot be read (deleted
/// meanwhile, permission denied) is still reported, without `sha256`.
async fn hashed_event(action: FileAction, path: PathBuf) -> Event {
    let sha256 = if is_regular_file(&path) {
        let to_hash = path.clone();
        match tokio::task::spawn_blocking(move || sha256_file(&to_hash)).await {
            Ok(Ok(hash)) => Some(hash),
            Ok(Err(e)) => {
                eprintln!("FIM: cannot hash {}: {e}", path.display());
                None
            }
            Err(e) => {
                eprintln!("FIM: hashing task failed for {}: {e}", path.display());
                None
            }
        }
    } else {
        None
    };
    file_event(action, &path, sha256)
}

fn file_event(action: FileAction, path: &Path, sha256: Option<String>) -> Event {
    let mut details = Details::new();
    details.insert(
        "path".into(),
        Value::String(path.to_string_lossy().into_owned()),
    );
    if let Some(hash) = sha256 {
        details.insert("sha256".into(), Value::String(hash));
    }
    Event::new(EventKind::File(action), details)
}

/// Regular file, without following symlinks.
fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fim::watcher::MockWatcher;

    const HELLO_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn raw(kind: RawKind, path: &Path, is_dir: bool) -> RawEvent {
        RawEvent {
            kind,
            path: path.to_path_buf(),
            is_dir,
        }
    }

    fn summary(events: &[Event]) -> Vec<(EventKind, String, Option<String>)> {
        events
            .iter()
            .map(|event| {
                (
                    event.kind,
                    event.details["path"].as_str().unwrap().to_string(),
                    event
                        .details
                        .get("sha256")
                        .map(|h| h.as_str().unwrap().to_string()),
                )
            })
            .collect()
    }

    fn created(path: &Path, sha256: Option<&str>) -> (EventKind, String, Option<String>) {
        file(FileAction::Created, path, sha256)
    }

    fn file(
        action: FileAction,
        path: &Path,
        sha256: Option<&str>,
    ) -> (EventKind, String, Option<String>) {
        (
            EventKind::File(action),
            path.to_string_lossy().into_owned(),
            sha256.map(String::from),
        )
    }

    #[tokio::test]
    async fn new_file_sends_one_created_with_the_written_content_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        fs::write(&path, "").unwrap();
        assert!(
            probe
                .handle(raw(RawKind::Created, &path, false))
                .await
                .is_empty()
        );

        fs::write(&path, "hello").unwrap();
        let events = probe.handle(raw(RawKind::ClosedWrite, &path, false)).await;
        assert_eq!(summary(&events), [created(&path, Some(HELLO_SHA256))]);
    }

    #[tokio::test]
    async fn existing_file_written_is_modified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "hello").unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        let events = probe.handle(raw(RawKind::ClosedWrite, &path, false)).await;
        assert_eq!(
            summary(&events),
            [file(FileAction::Modified, &path, Some(HELLO_SHA256))]
        );
    }

    #[tokio::test]
    async fn deleted_and_moved_out_files_are_deleted_without_hash() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.txt");
        let moved = dir.path().join("moved.txt");
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        let mut events = probe.handle(raw(RawKind::Deleted, &gone, false)).await;
        events.extend(probe.handle(raw(RawKind::MovedOut, &moved, false)).await);

        assert_eq!(
            summary(&events),
            [
                file(FileAction::Deleted, &gone, None),
                file(FileAction::Deleted, &moved, None)
            ]
        );
    }

    #[tokio::test]
    async fn moved_in_file_is_created_with_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moved.txt");
        fs::write(&path, "hello").unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        let events = probe.handle(raw(RawKind::MovedIn, &path, false)).await;
        assert_eq!(summary(&events), [created(&path, Some(HELLO_SHA256))]);
    }

    #[tokio::test]
    async fn created_then_deleted_before_close_is_not_pending_anymore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tmp.txt");
        fs::write(&path, "").unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        probe.handle(raw(RawKind::Created, &path, false)).await;
        probe.handle(raw(RawKind::Deleted, &path, false)).await;

        // Same name written again later: it is a modification of nothing
        // pending, not the end of the first creation.
        fs::write(&path, "hello").unwrap();
        let events = probe.handle(raw(RawKind::ClosedWrite, &path, false)).await;
        assert_eq!(events[0].kind, EventKind::File(FileAction::Modified));
    }

    #[tokio::test]
    async fn symlink_is_created_immediately_without_hash() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.txt");
        let link = dir.path().join("link");
        fs::write(&target, "hello").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        let events = probe.handle(raw(RawKind::Created, &link, false)).await;
        assert_eq!(summary(&events), [created(&link, None)]);
    }

    #[tokio::test]
    async fn unreadable_file_is_reported_without_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vanished.txt");
        let mut probe = FimProbe::new(MockWatcher::default(), false);

        let events = probe.handle(raw(RawKind::ClosedWrite, &path, false)).await;
        assert_eq!(summary(&events), [file(FileAction::Modified, &path, None)]);
    }

    #[test]
    fn add_root_watches_sub_directories_only_when_recursive() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        let deep = sub.join("deep");
        fs::create_dir_all(&deep).unwrap();
        fs::write(sub.join("existing.txt"), "hello").unwrap();

        let mut flat = FimProbe::new(MockWatcher::default(), false);
        flat.add_root(dir.path()).unwrap();
        assert_eq!(flat.watcher.watched, [dir.path().to_path_buf()]);

        let mut recursive = FimProbe::new(MockWatcher::default(), true);
        recursive.add_root(dir.path()).unwrap();
        let mut watched = recursive.watcher.watched.clone();
        watched.sort();
        assert_eq!(watched, [dir.path().to_path_buf(), sub, deep]);
    }

    #[test]
    fn add_root_on_a_missing_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), true);
        assert!(probe.add_root(&dir.path().join("missing")).is_err());
    }

    #[tokio::test]
    async fn new_directory_is_watched_and_its_files_reported_when_recursive() {
        let dir = tempfile::tempdir().unwrap();
        let new_dir = dir.path().join("new");
        let nested = new_dir.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("f.txt"), "hello").unwrap();

        let mut probe = FimProbe::new(MockWatcher::default(), true);
        let events = probe.handle(raw(RawKind::Created, &new_dir, true)).await;

        assert_eq!(probe.watcher.watched, [new_dir.clone(), nested.clone()]);
        assert_eq!(
            summary(&events),
            [created(&nested.join("f.txt"), Some(HELLO_SHA256))]
        );
    }

    #[tokio::test]
    async fn new_directory_is_ignored_when_not_recursive() {
        let dir = tempfile::tempdir().unwrap();
        let new_dir = dir.path().join("new");
        fs::create_dir(&new_dir).unwrap();
        fs::write(new_dir.join("f.txt"), "hello").unwrap();

        let mut probe = FimProbe::new(MockWatcher::default(), false);
        let events = probe.handle(raw(RawKind::Created, &new_dir, true)).await;

        assert!(events.is_empty());
        assert!(probe.watcher.watched.is_empty());
    }

    #[tokio::test]
    async fn deleted_directory_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut probe = FimProbe::new(MockWatcher::default(), true);

        let events = probe
            .handle(raw(RawKind::Deleted, &dir.path().join("old"), true))
            .await;
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn directory_moved_out_is_reported_as_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let moved = dir.path().join("sub");

        // Recursive or not: its files leave the watched tree without events.
        for recursive in [true, false] {
            let mut probe = FimProbe::new(MockWatcher::default(), recursive);
            let events = probe.handle(raw(RawKind::MovedOut, &moved, true)).await;
            assert_eq!(
                summary(&events),
                [file(FileAction::Deleted, &moved, None)],
                "recursive={recursive}"
            );
        }
    }

    #[tokio::test]
    async fn run_sends_events_in_order_until_the_watcher_closes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "hello").unwrap();

        let mut watcher = MockWatcher::default();
        watcher.push(RawKind::Created, &path, false);
        watcher.push(RawKind::ClosedWrite, &path, false);
        watcher.push(RawKind::Deleted, &path, false);

        let (tx, mut rx) = mpsc::channel(16);
        FimProbe::new(watcher, false).run(tx).await;

        let mut events = Vec::new();
        while let Some(event) = rx.recv().await {
            events.push(event);
        }
        assert_eq!(
            summary(&events),
            [
                created(&path, Some(HELLO_SHA256)),
                file(FileAction::Deleted, &path, None)
            ]
        );
    }
}
