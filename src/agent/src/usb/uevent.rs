//! Parsing of the messages sent by the kernel when a device changes.
//!
//! A message is a list of strings separated by NUL bytes: a header
//! "ACTION@DEVPATH", then "KEY=VALUE" pairs.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Add,
    Remove,
    /// "change", "bind", "unbind", "move"...: not used by the probe.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uevent {
    pub action: Action,
    /// Path of the device in sysfs, without the "/sys" prefix.
    pub devpath: String,
    vars: HashMap<String, String>,
}

impl Uevent {
    /// "None" if the message is not a kernel uevent. In particular, udevd
    /// sends its own messages ("libudev" header) in another format.
    pub fn parse(message: &[u8]) -> Option<Self> {
        let mut parts = message
            .split(|&byte| byte == 0)
            .map(String::from_utf8_lossy);

        let header = parts.next()?;
        let (action, devpath) = header.split_once('@')?;
        // Joined to "/sys" by the probe.
        if !devpath.starts_with('/') {
            return None;
        }

        Some(Uevent {
            action: match action {
                "add" => Action::Add,
                "remove" => Action::Remove,
                _ => Action::Other,
            },
            devpath: devpath.to_string(),
            vars: parts
                .filter_map(|part| {
                    let (key, value) = part.split_once('=')?;
                    Some((key.to_string(), value.to_string()))
                })
                .collect(),
        })
    }

    /// Whole disk, as opposed to one of its partitions.
    pub fn is_disk(&self) -> bool {
        self.var("SUBSYSTEM") == Some("block") && self.var("DEVTYPE") == Some("disk")
    }

    /// Sent on request of a program ("udevadm trigger"), not by a real change.
    pub fn is_synthetic(&self) -> bool {
        self.var("SYNTH_UUID").is_some()
    }

    /// Name of the device in "/dev", e.g. "sdb".
    pub fn devname(&self) -> Option<&str> {
        self.var("DEVNAME")
    }

    fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISK: &str =
        "/devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host6/target6:0:0/6:0:0:0/block/sdb";

    /// Message in the kernel format: every string ends with a NUL byte.
    fn message(parts: &[&str]) -> Vec<u8> {
        parts
            .iter()
            .flat_map(|part| part.bytes().chain([0]))
            .collect()
    }

    fn disk_message(action: &str) -> Vec<u8> {
        message(&[
            &format!("{action}@{DISK}"),
            &format!("ACTION={action}"),
            &format!("DEVPATH={DISK}"),
            "SUBSYSTEM=block",
            "MAJOR=8",
            "MINOR=16",
            "DEVNAME=sdb",
            "DEVTYPE=disk",
            "DISKSEQ=12",
            "SEQNUM=4711",
        ])
    }

    #[test]
    fn plugged_disk() {
        let uevent = Uevent::parse(&disk_message("add")).unwrap();
        assert_eq!(uevent.action, Action::Add);
        assert_eq!(uevent.devpath, DISK);
        assert_eq!(uevent.devname(), Some("sdb"));
        assert!(uevent.is_disk());
    }

    #[test]
    fn actions() {
        for (name, expected) in [
            ("remove", Action::Remove),
            ("change", Action::Other),
            ("bind", Action::Other),
        ] {
            let uevent = Uevent::parse(&disk_message(name)).unwrap();
            assert_eq!(uevent.action, expected, "{name}");
        }
    }

    #[test]
    fn partitions_and_other_devices_are_not_disks() {
        let partition = message(&[
            &format!("add@{DISK}/sdb1"),
            "SUBSYSTEM=block",
            "DEVNAME=sdb1",
            "DEVTYPE=partition",
            "PARTN=1",
        ]);
        let usb_device = message(&[
            "add@/devices/pci0000:00/0000:00:14.0/usb2/2-1",
            "SUBSYSTEM=usb",
            "DEVNAME=bus/usb/002/005",
            "DEVTYPE=usb_device",
            "PRODUCT=781/5567/100",
        ]);
        for message in [partition, usb_device] {
            assert!(!Uevent::parse(&message).unwrap().is_disk());
        }
    }

    #[test]
    fn values_may_contain_an_equal_sign_or_be_missing() {
        let uevent = Uevent::parse(&message(&["add@/devices/x", "A=b=c", "EMPTY=", "junk"]));
        let uevent = uevent.unwrap();
        assert_eq!(uevent.var("A"), Some("b=c"));
        assert_eq!(uevent.var("EMPTY"), Some(""));
        assert_eq!(uevent.var("junk"), None);
        assert_eq!(uevent.devname(), None);
    }

    #[test]
    fn messages_that_are_not_kernel_uevents_are_ignored() {
        let libudev = [
            b"libudev\0\xfe\xed\xca\xfe".as_slice(),
            &disk_message("add"),
        ]
        .concat();
        assert_eq!(Uevent::parse(&libudev), None);
        assert_eq!(Uevent::parse(b""), None);
        assert_eq!(Uevent::parse(b"no header\0A=b\0"), None);
        assert_eq!(Uevent::parse(b"add@relative/path\0"), None);
    }
}
