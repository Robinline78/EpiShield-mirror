//! Access to file system notifications, behind a trait so the probe
//! can be tested without inotify (see `MockWatcher`).

use std::io;
use std::path::{Path, PathBuf};

/// What happened to an entry of a watched directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawKind {
    /// Entry created (`IN_CREATE`). A new file is usually empty at this point.
    Created,
    /// File opened for writing, then closed (`IN_CLOSE_WRITE`).
    ClosedWrite,
    /// Entry deleted (`IN_DELETE`).
    Deleted,
    /// Entry moved into a watched directory (`IN_MOVED_TO`).
    MovedIn,
    /// Entry moved out of a watched directory (`IN_MOVED_FROM`).
    MovedOut,
}

/// One notification, before it is turned into an `Event` by the probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    pub kind: RawKind,
    /// Full path of the entry (watched directory + entry name).
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Source of file system notifications.
pub trait FileWatcher {
    /// Starts watching the entries of `dir`, without its sub-directories:
    /// the probe adds them itself when recursion is enabled.
    fn watch(&mut self, dir: &Path) -> io::Result<()>;

    /// Waits for the next notification. `None` once the watcher is closed.
    async fn next_event(&mut self) -> Option<RawEvent>;
}

/// Replays queued events and records the watched directories.
#[cfg(test)]
#[derive(Default)]
pub struct MockWatcher {
    pub events: std::collections::VecDeque<RawEvent>,
    pub watched: Vec<PathBuf>,
}

#[cfg(test)]
impl MockWatcher {
    pub fn push(&mut self, kind: RawKind, path: impl Into<PathBuf>, is_dir: bool) {
        self.events.push_back(RawEvent {
            kind,
            path: path.into(),
            is_dir,
        });
    }
}

#[cfg(test)]
impl FileWatcher for MockWatcher {
    fn watch(&mut self, dir: &Path) -> io::Result<()> {
        if !dir.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is not a directory", dir.display()),
            ));
        }
        self.watched.push(dir.to_path_buf());
        Ok(())
    }

    async fn next_event(&mut self) -> Option<RawEvent> {
        self.events.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_replays_events_in_order_then_closes() {
        let mut watcher = MockWatcher::default();
        watcher.push(RawKind::Created, "/watched/a.txt", false);
        watcher.push(RawKind::ClosedWrite, "/watched/a.txt", false);
        watcher.push(RawKind::MovedIn, "/watched/sub", true);
        watcher.push(RawKind::MovedOut, "/watched/b.txt", false);
        watcher.push(RawKind::Deleted, "/watched/a.txt", false);

        let mut kinds = Vec::new();
        while let Some(event) = watcher.next_event().await {
            kinds.push((event.kind, event.path, event.is_dir));
        }

        assert_eq!(
            kinds,
            [
                (RawKind::Created, "/watched/a.txt".into(), false),
                (RawKind::ClosedWrite, "/watched/a.txt".into(), false),
                (RawKind::MovedIn, "/watched/sub".into(), true),
                (RawKind::MovedOut, "/watched/b.txt".into(), false),
                (RawKind::Deleted, "/watched/a.txt".into(), false),
            ]
        );
    }

    #[test]
    fn mock_records_watched_dirs_and_rejects_missing_ones() {
        let dir = tempfile::tempdir().unwrap();
        let mut watcher = MockWatcher::default();

        watcher.watch(dir.path()).unwrap();
        assert!(watcher.watch(&dir.path().join("missing")).is_err());

        assert_eq!(watcher.watched, [dir.path().to_path_buf()]);
    }
}
