//! USB storage probe (kernel uevents, without libudev).

mod netlink;
mod probe;
mod source;
mod uevent;

use crate::event::Event;
use netlink::NetlinkSource;
use probe::UsbProbe;
use std::io;
use std::path::Path;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Starts the USB probe in its own task. "proc_path" gives the mounts of the host.
pub fn spawn(proc_path: &Path, events: mpsc::Sender<Event>) -> io::Result<JoinHandle<()>> {
    // Opened before the probe lists the devices already plugged:
    // a device plugged in between is still announced.
    let source = NetlinkSource::new()?;
    // Containers also have the devices of the host in /sys.
    let probe = UsbProbe::new(source, Path::new("/sys"), proc_path);
    println!(
        "USB: listening, {} storage device(s) already plugged",
        probe.plugged_count()
    );
    Ok(tokio::spawn(probe.run(events)))
}
