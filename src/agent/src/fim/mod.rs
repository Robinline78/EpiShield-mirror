//! File integrity monitoring probe (inotify).

mod hash;
mod inotify;
mod probe;
mod watcher;

use crate::event::Event;
use inotify::InotifyWatcher;
use probe::FimProbe;
use std::io;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Starts the FIM probe on `paths` in its own task.
/// A missing or unreadable directory is reported and skipped, so it does
/// not stop the other probes. Returns `None` when nothing can be watched.
pub fn spawn(
    paths: &[PathBuf],
    recursive: bool,
    events: mpsc::Sender<Event>,
) -> io::Result<Option<JoinHandle<()>>> {
    if paths.is_empty() {
        println!("FIM: no directory configured (EPISHIELD_WATCH_PATHS), probe not started");
        return Ok(None);
    }

    let mut probe = FimProbe::new(InotifyWatcher::new()?, recursive);
    let mut watched = 0;
    for path in paths {
        match probe.add_root(path) {
            Ok(()) => watched += 1,
            Err(e) => eprintln!("FIM: cannot watch {}: {e}", path.display()),
        }
    }

    if watched == 0 {
        eprintln!("FIM: none of the configured directories can be watched, probe not started");
        return Ok(None);
    }
    println!("FIM: watching {watched} director(y/ies) (recursive={recursive})");
    Ok(Some(tokio::spawn(probe.run(events))))
}
