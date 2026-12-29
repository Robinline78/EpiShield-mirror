//! `FileWatcher` backed by Linux inotify.

use super::watcher::{FileWatcher, RawEvent, RawKind};
use futures_util::StreamExt;
use inotify::{EventMask, EventOwned, EventStream, Inotify, WatchDescriptor, WatchMask};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

/// Room for many events per read (an event is 16 bytes + its name).
const BUFFER_SIZE: usize = 64 * 1024;

pub struct InotifyWatcher {
    stream: EventStream<Vec<u8>>,
    /// Watched directory of each watch descriptor, to rebuild full paths.
    dirs: HashMap<WatchDescriptor, PathBuf>,
}

impl InotifyWatcher {
    pub fn new() -> io::Result<Self> {
        let stream = Inotify::init()?.into_event_stream(vec![0; BUFFER_SIZE])?;
        Ok(InotifyWatcher {
            stream,
            dirs: HashMap::new(),
        })
    }

    /// Stops watching "dir" and everything below it. Used when a watched
    /// directory is moved: inotify would keep reporting it under its old path.
    fn unwatch_tree(&mut self, dir: &Path) {
        let moved: Vec<WatchDescriptor> = self
            .dirs
            .iter()
            .filter(|(_, path)| path.starts_with(dir))
            .map(|(wd, _)| wd.clone())
            .collect();

        for wd in moved {
            self.dirs.remove(&wd);
            // Fails if the kernel already dropped it: nothing to do.
            let _ = self.stream.watches().remove(wd);
        }
    }

    /// Turns an inotify event into a raw event.
    fn convert(&mut self, event: EventOwned) -> Option<RawEvent> {
        if event.mask.contains(EventMask::Q_OVERFLOW) {
            eprintln!("FIM: inotify queue overflow, some file events were lost");
            return None;
        }
        if event.mask.contains(EventMask::IGNORED) {
            // Watch removed: directory deleted, unmounted or unwatched.
            self.dirs.remove(&event.wd);
            return None;
        }

        // Unknown descriptor: event queued before its watch was removed.
        let path = self.dirs.get(&event.wd)?.join(event.name?);
        let is_dir = event.mask.contains(EventMask::ISDIR);

        let kind = if event.mask.contains(EventMask::CREATE) {
            RawKind::Created
        } else if event.mask.contains(EventMask::CLOSE_WRITE) {
            RawKind::ClosedWrite
        } else if event.mask.contains(EventMask::DELETE) {
            RawKind::Deleted
        } else if event.mask.contains(EventMask::MOVED_TO) {
            RawKind::MovedIn
        } else if event.mask.contains(EventMask::MOVED_FROM) {
            if is_dir {
                self.unwatch_tree(&path);
            }
            RawKind::MovedOut
        } else {
            return None;
        };

        Some(RawEvent { kind, path, is_dir })
    }
}

impl FileWatcher for InotifyWatcher {
    fn watch(&mut self, dir: &Path) -> io::Result<()> {
        let mask = WatchMask::CREATE
            | WatchMask::CLOSE_WRITE
            | WatchMask::DELETE
            | WatchMask::MOVED_FROM
            | WatchMask::MOVED_TO
            // Fails with ENOTDIR on a file, never follows a symlink.
            | WatchMask::ONLYDIR
            | WatchMask::DONT_FOLLOW
            // No more events for a file once it is unlinked.
            | WatchMask::EXCL_UNLINK;

        let wd = self.stream.watches().add(dir, mask)?;
        self.dirs.insert(wd, dir.to_path_buf());
        Ok(())
    }

    async fn next_event(&mut self) -> Option<RawEvent> {
        loop {
            let event = match self.stream.next().await? {
                Ok(event) => event,
                Err(e) => {
                    eprintln!("FIM: cannot read inotify events: {e}");
                    return None;
                }
            };
            if let Some(raw) = self.convert(event) {
                return Some(raw);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;
    use tokio::time::timeout;

    /// Next event, or "None" if nothing comes within the delay.
    async fn next(watcher: &mut InotifyWatcher) -> Option<RawEvent> {
        timeout(Duration::from_millis(500), watcher.next_event())
            .await
            .ok()
            .flatten()
    }

    fn raw(kind: RawKind, path: PathBuf, is_dir: bool) -> Option<RawEvent> {
        Some(RawEvent { kind, path, is_dir })
    }

    #[tokio::test]
    async fn reports_create_write_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let mut watcher = InotifyWatcher::new().unwrap();
        watcher.watch(dir.path()).unwrap();

        fs::write(&path, "hello").unwrap();
        assert_eq!(
            next(&mut watcher).await,
            raw(RawKind::Created, path.clone(), false)
        );
        assert_eq!(
            next(&mut watcher).await,
            raw(RawKind::ClosedWrite, path.clone(), false)
        );

        fs::remove_file(&path).unwrap();
        assert_eq!(next(&mut watcher).await, raw(RawKind::Deleted, path, false));
        assert_eq!(next(&mut watcher).await, None);
    }

    #[tokio::test]
    async fn reports_renames_and_new_directories() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old.txt");
        let new = dir.path().join("new.txt");
        let sub = dir.path().join("sub");
        fs::write(&old, "hello").unwrap();
        let mut watcher = InotifyWatcher::new().unwrap();
        watcher.watch(dir.path()).unwrap();

        fs::rename(&old, &new).unwrap();
        assert_eq!(next(&mut watcher).await, raw(RawKind::MovedOut, old, false));
        assert_eq!(next(&mut watcher).await, raw(RawKind::MovedIn, new, false));

        fs::create_dir(&sub).unwrap();
        assert_eq!(next(&mut watcher).await, raw(RawKind::Created, sub, true));
    }

    #[tokio::test]
    async fn watching_a_file_or_a_missing_path_fails() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "hello").unwrap();
        let mut watcher = InotifyWatcher::new().unwrap();

        assert!(watcher.watch(&file).is_err());
        assert!(watcher.watch(&dir.path().join("missing")).is_err());
    }

    #[tokio::test]
    async fn moved_out_directory_is_not_watched_anymore() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let mut watcher = InotifyWatcher::new().unwrap();
        watcher.watch(root.path()).unwrap();
        watcher.watch(&sub).unwrap();

        let moved = outside.path().join("sub");
        fs::rename(&sub, &moved).unwrap();
        assert_eq!(next(&mut watcher).await, raw(RawKind::MovedOut, sub, true));

        // Without unwatch_tree, this would be reported as root/sub/f.txt.
        fs::write(moved.join("f.txt"), "hello").unwrap();
        assert_eq!(next(&mut watcher).await, None);
    }

    #[tokio::test]
    async fn deleted_watched_directory_is_forgotten() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let mut watcher = InotifyWatcher::new().unwrap();
        watcher.watch(root.path()).unwrap();
        watcher.watch(&sub).unwrap();

        fs::remove_dir(&sub).unwrap();
        assert_eq!(next(&mut watcher).await, raw(RawKind::Deleted, sub, true));
        // The IGNORED event of `sub` is consumed silently.
        assert_eq!(next(&mut watcher).await, None);
        assert_eq!(watcher.dirs.len(), 1);
    }
}
