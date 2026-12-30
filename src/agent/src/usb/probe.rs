//! Turns uevents into "usb" events ("plugged", "removed") for storage devices.

use super::source::UeventSource;
use super::uevent::{Action, Uevent};
use crate::event::{Details, Event, EventKind, UsbAction};
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

/// A device is mounted after it is plugged, if at all: "plugged" waits
/// at most this long to include the mount point.
const MOUNT_TIMEOUT: Duration = Duration::from_secs(5);
const MOUNT_POLL_PERIOD: Duration = Duration::from_millis(250);

pub struct UsbProbe<S> {
    source: S,
    sysfs: PathBuf,
    /// Mounts of the host, in the format of /proc/mounts.
    mounts: PathBuf,
    /// Disks currently plugged, by devpath. Their description is kept for
    /// "removed": sysfs no longer has it once the device is gone.
    plugged: HashMap<String, Details>,
    /// "plugged" events waiting for their mount point.
    pending: Vec<Pending>,
}

struct Pending {
    devpath: String,
    devname: String,
    event: Event,
    deadline: Instant,
}

impl<S: UeventSource> UsbProbe<S> {
    /// "source" must be already listening, so that no device plugged
    /// from now on is missed. Devices already plugged are not reported.
    pub fn new(source: S, sysfs: &Path, proc_path: &Path) -> Self {
        let mut probe = UsbProbe {
            source,
            sysfs: sysfs.to_path_buf(),
            // Process 1 sees the mounts of the host, even when read from a
            // container where "self" would be the container itself.
            mounts: proc_path.join("1/mounts"),
            plugged: HashMap::new(),
            pending: Vec::new(),
        };
        probe.scan();
        probe
    }

    /// Number of devices currently plugged.
    pub fn plugged_count(&self) -> usize {
        self.plugged.len()
    }

    /// Sends the events to "events" until the source closes
    /// or the receiver is dropped.
    pub async fn run(mut self, events: mpsc::Sender<Event>) {
        let mut mount_poll = interval(MOUNT_POLL_PERIOD);
        mount_poll.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            let ready = tokio::select! {
                uevent = self.source.next_uevent() => match uevent {
                    Some(uevent) => self.handle(&uevent, Instant::now()),
                    None => break,
                },
                _ = mount_poll.tick(), if !self.pending.is_empty() => {
                    self.resolve_mounts(Instant::now())
                }
            };
            for event in ready {
                if events.send(event).await.is_err() {
                    return;
                }
            }
        }

        // Source closed: do not lose the events still waiting.
        for pending in self.pending {
            let _ = events.send(pending.event).await;
        }
    }

    fn handle(&mut self, uevent: &Uevent, now: Instant) -> Vec<Event> {
        // Synthetic uevents ("udevadm trigger", at boot for instance)
        // repeat "add" for devices that are already there.
        if !uevent.is_disk() || uevent.is_synthetic() {
            return Vec::new();
        }

        match uevent.action {
            Action::Add => {
                let (Some(devname), Some(details)) =
                    (uevent.devname(), self.describe(&uevent.devpath))
                else {
                    return Vec::new();
                };
                self.plugged.insert(uevent.devpath.clone(), details.clone());
                self.pending.push(Pending {
                    devpath: uevent.devpath.clone(),
                    devname: devname.to_string(),
                    event: Event::new(EventKind::Usb(UsbAction::Plugged), details),
                    deadline: now + MOUNT_TIMEOUT,
                });
                Vec::new()
            }
            Action::Remove => {
                // Removed before its mount point was found: "plugged" goes first.
                let mut events: Vec<Event> = self
                    .pending
                    .extract_if(.., |pending| pending.devpath == uevent.devpath)
                    .map(|pending| pending.event)
                    .collect();
                if let Some(details) = self.plugged.remove(&uevent.devpath) {
                    events.push(Event::new(EventKind::Usb(UsbAction::Removed), details));
                }
                events
            }
            Action::Other => Vec::new(),
        }
    }

    /// Returns the pending events whose device is now mounted, or that
    /// have waited long enough.
    fn resolve_mounts(&mut self, now: Instant) -> Vec<Event> {
        let mounts = self.read_mounts();
        let mut ready = Vec::new();

        for mut pending in std::mem::take(&mut self.pending) {
            let mount_point = find_mount_point(&mounts, &pending.devname);
            if mount_point.is_none() && now < pending.deadline {
                self.pending.push(pending);
                continue;
            }
            let mount_point = Value::from(mount_point);
            if let Some(details) = self.plugged.get_mut(&pending.devpath) {
                details.insert("mount_point".into(), mount_point.clone());
            }
            pending
                .event
                .details
                .insert("mount_point".into(), mount_point);
            ready.push(pending.event);
        }
        ready
    }

    /// Records the devices already plugged, for their future "removed" event.
    fn scan(&mut self) {
        // Each entry of /sys/block is a symlink to the device directory.
        let entries = match fs::read_dir(self.sysfs.join("block")) {
            Ok(entries) => entries,
            Err(e) => {
                eprintln!("USB: cannot list the devices already plugged: {e}");
                return;
            }
        };
        let mounts = self.read_mounts();

        for entry in entries.flatten() {
            let Ok(device) = fs::canonicalize(entry.path()) else {
                continue;
            };
            let Some(devpath) = self.devpath_of(&device) else {
                continue;
            };
            if let Some(mut details) = self.describe(&devpath) {
                let devname = entry.file_name().to_string_lossy().into_owned();
                let mount_point = find_mount_point(&mounts, &devname);
                details.insert("mount_point".into(), Value::from(mount_point));
                self.plugged.insert(devpath, details);
            }
        }
    }

    /// Path of a sysfs directory as found in uevents, without "/sys".
    fn devpath_of(&self, device: &Path) -> Option<String> {
        let sysfs = fs::canonicalize(&self.sysfs).ok()?;
        let relative = device.strip_prefix(sysfs).ok()?;
        Some(format!("/{}", relative.to_str()?))
    }

    /// Description of the USB device a disk belongs to, "None" if the disk
    /// is not connected through USB. "mount_point" is filled later.
    fn describe(&self, devpath: &str) -> Option<Details> {
        let disk = self.sysfs.join(devpath.trim_start_matches('/'));
        // The disk is several levels below its USB device
        // (2-1/2-1:1.0/host6/target6:0:0/6:0:0:0/block/sdb).
        let device = disk
            .ancestors()
            .take_while(|dir| *dir != self.sysfs)
            .find(|dir| dir.join("idVendor").exists())?;

        let name = [
            attribute(device, "manufacturer"),
            attribute(device, "product"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");

        Some(Details::from_iter([
            ("vendor_id".into(), attribute(device, "idVendor").into()),
            ("product_id".into(), attribute(device, "idProduct").into()),
            ("serial".into(), attribute(device, "serial").into()),
            (
                "name".into(),
                Some(name).filter(|name| !name.is_empty()).into(),
            ),
            ("mount_point".into(), Value::Null),
        ]))
    }

    fn read_mounts(&self) -> Vec<u8> {
        fs::read(&self.mounts).unwrap_or_else(|e| {
            eprintln!("USB: cannot read {}: {e}", self.mounts.display());
            Vec::new()
        })
    }
}

/// Attribute of a USB device, "None" if the device does not provide it.
fn attribute(device: &Path, name: &str) -> Option<String> {
    let bytes = fs::read(device.join(name)).ok()?;
    // The text comes from the device itself. The server refuses NUL
    // characters: a forged device must not get its event rejected.
    let text = String::from_utf8_lossy(&bytes).replace('\0', "");
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Where the disk "devname" ("sdb") or one of its partitions ("sdb1") is
/// mounted. Only the first mount point is returned.
fn find_mount_point(mounts: &[u8], devname: &str) -> Option<String> {
    mounts.split(|&byte| byte == b'\n').find_map(|line| {
        let mut fields = line.split(|&byte| byte == b' ');
        let device = str::from_utf8(fields.next()?).ok()?;
        let mount_point = fields.next()?;

        let partition = device.strip_prefix("/dev/")?.strip_prefix(devname)?;
        // "sdb1" is a partition of "sdb", but "sdba" is another disk.
        partition
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| {
                OsString::from_vec(unescape(mount_point))
                    .to_string_lossy()
                    .into_owned()
            })
    })
}

/// /proc/mounts writes spaces, tabs, newlines and backslashes in octal: "\040".
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, tail)) = rest.split_first() {
        let code = tail
            .get(..3)
            .filter(|_| byte == b'\\')
            .and_then(|digits| str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match code {
            Some(code) => {
                result.push(code);
                rest = &tail[3..];
            }
            None => {
                result.push(byte);
                rest = tail;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::source::MockSource;
    use serde_json::json;

    const USB_DEVICE: &str = "devices/pci0000:00/0000:00:14.0/usb2/2-1";
    const USB_DISK: &str =
        "/devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host6/target6:0:0/6:0:0:0/block/sdb";
    const SATA_DISK: &str =
        "/devices/pci0000:00/0000:00:17.0/ata1/host0/target0:0:0/0:0:0:0/block/sda";

    /// Fake /sys and /proc: one SATA disk (sda) and one USB key (sdb).
    struct Machine(tempfile::TempDir);

    impl Machine {
        fn new() -> Self {
            let machine = Machine(tempfile::tempdir().unwrap());
            machine.write("proc/1/mounts", "/dev/sda2 / btrfs rw 0 0\n");
            fs::create_dir_all(machine.path("sys/block")).unwrap();
            machine.add_disk(SATA_DISK, "sda");
            machine
        }

        fn path(&self, path: &str) -> PathBuf {
            self.0.path().join(path)
        }

        fn write(&self, path: &str, content: &str) {
            let path = self.path(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn add_disk(&self, devpath: &str, devname: &str) {
            let device = self.path(&format!("sys{devpath}"));
            fs::create_dir_all(&device).unwrap();
            std::os::unix::fs::symlink(device, self.path(&format!("sys/block/{devname}"))).unwrap();
        }

        fn plug_usb_key(&self) {
            for (name, value) in [
                ("idVendor", "0781\n"),
                ("idProduct", "5567\n"),
                ("serial", "4C530001\n"),
                ("manufacturer", "SanDisk\n"),
                ("product", "Cruzer Blade\n"),
            ] {
                self.write(&format!("sys/{USB_DEVICE}/{name}"), value);
            }
            self.add_disk(USB_DISK, "sdb");
        }

        fn unplug_usb_key(&self) {
            fs::remove_file(self.path("sys/block/sdb")).unwrap();
            fs::remove_dir_all(self.path(&format!("sys/{USB_DEVICE}"))).unwrap();
        }

        fn mount(&self, line: &str) {
            self.write(
                "proc/1/mounts",
                &format!("/dev/sda2 / btrfs rw 0 0\n{line}\n"),
            );
        }

        fn probe(&self) -> UsbProbe<MockSource> {
            self.probe_with(MockSource::default())
        }

        fn probe_with(&self, source: MockSource) -> UsbProbe<MockSource> {
            UsbProbe::new(source, &self.path("sys"), &self.path("proc"))
        }
    }

    fn uevent(action: &str, devpath: &str, extra: &str) -> Uevent {
        let (_, devname) = devpath.rsplit_once('/').unwrap();
        let message = format!(
            "{action}@{devpath}\0SUBSYSTEM=block\0DEVNAME={devname}\0DEVTYPE=disk\0{extra}\0"
        );
        Uevent::parse(message.as_bytes()).unwrap()
    }

    fn sandisk(mount_point: Option<&str>) -> Value {
        json!({
            "vendor_id": "0781",
            "product_id": "5567",
            "serial": "4C530001",
            "name": "SanDisk Cruzer Blade",
            "mount_point": mount_point,
        })
    }

    fn summary(events: Vec<Event>) -> Vec<(EventKind, Value)> {
        events
            .into_iter()
            .map(|event| (event.kind, Value::Object(event.details)))
            .collect()
    }

    const PLUGGED: EventKind = EventKind::Usb(UsbAction::Plugged);
    const REMOVED: EventKind = EventKind::Usb(UsbAction::Removed);

    #[test]
    fn plugged_waits_for_the_mount_point_and_removed_keeps_the_description() {
        let machine = Machine::new();
        let mut probe = machine.probe();
        let start = Instant::now();

        machine.plug_usb_key();
        assert!(probe.handle(&uevent("add", USB_DISK, ""), start).is_empty());
        assert!(probe.resolve_mounts(start).is_empty());

        machine.mount("/dev/sdb1 /run/media/alice/MY\\040KEY vfat rw 0 0");
        let events = probe.resolve_mounts(start + Duration::from_secs(1));
        let mounted = sandisk(Some("/run/media/alice/MY KEY"));
        assert_eq!(summary(events), [(PLUGGED, mounted.clone())]);
        assert!(probe.pending.is_empty());

        machine.unplug_usb_key();
        let events = probe.handle(&uevent("remove", USB_DISK, ""), start);
        assert_eq!(summary(events), [(REMOVED, mounted)]);
        assert_eq!(probe.plugged_count(), 0);
    }

    #[test]
    fn device_never_mounted_is_reported_after_the_timeout() {
        let machine = Machine::new();
        let mut probe = machine.probe();
        let start = Instant::now();
        machine.plug_usb_key();
        probe.handle(&uevent("add", USB_DISK, ""), start);

        let just_before = start + MOUNT_TIMEOUT - Duration::from_millis(1);
        assert!(probe.resolve_mounts(just_before).is_empty());
        let events = probe.resolve_mounts(start + MOUNT_TIMEOUT);
        assert_eq!(summary(events), [(PLUGGED, sandisk(None))]);
    }

    #[test]
    fn device_removed_before_being_mounted_sends_both_events() {
        let machine = Machine::new();
        let mut probe = machine.probe();
        let now = Instant::now();
        machine.plug_usb_key();
        probe.handle(&uevent("add", USB_DISK, ""), now);
        machine.unplug_usb_key();

        let events = probe.handle(&uevent("remove", USB_DISK, ""), now);
        assert_eq!(
            summary(events),
            [(PLUGGED, sandisk(None)), (REMOVED, sandisk(None))]
        );
        assert!(probe.resolve_mounts(now + MOUNT_TIMEOUT).is_empty());
    }

    #[test]
    fn device_plugged_before_the_agent_only_sends_removed() {
        let machine = Machine::new();
        machine.plug_usb_key();
        machine.mount("/dev/sdb /mnt/key ext4 rw 0 0");
        let mut probe = machine.probe();
        assert_eq!(probe.plugged_count(), 1);

        let now = Instant::now();
        // "udevadm trigger" announces it again.
        let events = probe.handle(&uevent("add", USB_DISK, "SYNTH_UUID=0"), now);
        assert!(events.is_empty() && probe.pending.is_empty());

        let events = probe.handle(&uevent("remove", USB_DISK, ""), now);
        assert_eq!(summary(events), [(REMOVED, sandisk(Some("/mnt/key")))]);
    }

    #[test]
    fn other_disks_and_partitions_are_ignored() {
        let machine = Machine::new();
        let mut probe = machine.probe();
        machine.plug_usb_key();
        let partition = format!("add@{USB_DISK}/sdb1\0SUBSYSTEM=block\0DEVTYPE=partition\0");

        for uevent in [
            uevent("add", SATA_DISK, ""),
            uevent("remove", SATA_DISK, ""),
            uevent("change", USB_DISK, ""),
            Uevent::parse(partition.as_bytes()).unwrap(),
        ] {
            assert!(probe.handle(&uevent, Instant::now()).is_empty());
            assert!(probe.pending.is_empty(), "{uevent:?}");
        }
    }

    #[test]
    fn missing_or_forged_attributes_do_not_break_the_event() {
        let machine = Machine::new();
        machine.plug_usb_key();
        fs::remove_file(machine.path(&format!("sys/{USB_DEVICE}/serial"))).unwrap();
        machine.write(&format!("sys/{USB_DEVICE}/manufacturer"), "\n");
        machine.write(&format!("sys/{USB_DEVICE}/product"), "Evil\0Key\n");

        let details = machine.probe().describe(USB_DISK).unwrap();
        assert_eq!(details["serial"], Value::Null);
        assert_eq!(details["name"], "EvilKey");
    }

    #[test]
    fn mount_points() {
        let mounts = b"proc /proc proc rw 0 0\n\
            /dev/sdba1 /other-disk ext4 rw 0 0\n\
            /dev/sdb2 /mnt/a\\134b\\011c ext4 rw 0 0\n\
            /dev/sdb1 /second ext4 rw 0 0\n";
        assert_eq!(
            find_mount_point(mounts, "sdb").as_deref(),
            Some("/mnt/a\\b\tc")
        );
        assert_eq!(find_mount_point(mounts, "sdc"), None);
        assert_eq!(find_mount_point(b"", "sdb"), None);
    }

    #[tokio::test]
    async fn run_sends_everything_before_closing() {
        let machine = Machine::new();
        let mut source = MockSource::default();
        source.uevents.push_back(uevent("add", USB_DISK, ""));
        let probe = machine.probe_with(source);
        machine.plug_usb_key();

        let (tx, mut rx) = mpsc::channel(4);
        probe.run(tx).await;

        assert_eq!(rx.recv().await.unwrap().kind, PLUGGED);
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn run_finds_the_mount_point_while_no_uevent_arrives() {
        /// One uevent, then silence without closing, like the kernel.
        struct QuietSource(Option<Uevent>);
        impl UeventSource for QuietSource {
            async fn next_uevent(&mut self) -> Option<Uevent> {
                match self.0.take() {
                    Some(uevent) => Some(uevent),
                    None => std::future::pending().await,
                }
            }
        }

        let machine = Machine::new();
        let source = QuietSource(Some(uevent("add", USB_DISK, "")));
        let probe = UsbProbe::new(source, &machine.path("sys"), &machine.path("proc"));
        machine.plug_usb_key();
        machine.mount("/dev/sdb1 /mnt/key vfat rw 0 0");

        let (tx, mut rx) = mpsc::channel(4);
        let task = tokio::spawn(probe.run(tx));
        let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("no event received")
            .unwrap();
        assert_eq!(event.details["mount_point"], "/mnt/key");
        task.abort();
    }
}
