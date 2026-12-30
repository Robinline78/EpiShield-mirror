//! Description of this machine, sent when pairing and with each heartbeat.

use crate::config::parse_env_file;
use serde::Serialize;
use std::path::Path;
use std::{fs, io};

const HOSTNAME_FILE: &str = "/proc/sys/kernel/hostname";
/// The second file is the fallback defined by os-release(5).
const OS_RELEASE_FILES: [&str; 2] = ["/etc/os-release", "/usr/lib/os-release"];

/// Limits of the API contract, in bytes.
const MAX_HOSTNAME: usize = 255;
const MAX_OS: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostInfo {
    pub hostname: String,
    /// Distribution name and version, "None" if unknown.
    pub os: Option<String>,
    pub agent_version: &'static str,
}

impl HostInfo {
    /// Fails without a hostname: the server requires it.
    pub fn read() -> io::Result<Self> {
        Self::read_from(HOSTNAME_FILE.as_ref(), &OS_RELEASE_FILES.map(Path::new))
    }

    fn read_from(hostname_file: &Path, os_release_files: &[&Path]) -> io::Result<Self> {
        let hostname = fs::read_to_string(hostname_file)?;
        let hostname = hostname.trim();
        if hostname.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the hostname of this machine is empty",
            ));
        }

        Ok(HostInfo {
            hostname: truncate(hostname, MAX_HOSTNAME),
            os: os_release_files
                .iter()
                .find_map(|file| fs::read_to_string(file).ok())
                .and_then(|content| os_name(&content)),
            agent_version: env!("CARGO_PKG_VERSION"),
        })
    }
}

/// PRETTY_NAME of an os-release file, e.g. "Debian GNU/Linux 12 (bookworm)".
fn os_name(os_release: &str) -> Option<String> {
    let vars = parse_env_file(os_release).ok()?;
    let name = vars.get("PRETTY_NAME")?.trim();
    (!name.is_empty()).then(|| truncate(name, MAX_OS))
}

/// Keeps at most "max" bytes, without cutting a character in half.
fn truncate(text: &str, max: usize) -> String {
    text[..text.floor_char_boundary(max)].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn write(dir: &tempfile::TempDir, name: &str, content: &str) -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn serializes_to_the_contract_fields() {
        let dir = tempfile::tempdir().unwrap();
        let hostname = write(&dir, "hostname", "poste-01\n");
        let os_release = write(
            &dir,
            "os-release",
            "NAME=\"Fedora Linux\"\nVERSION_ID=43\nPRETTY_NAME=\"Fedora Linux 43 (Workstation Edition)\"\n",
        );

        let host = HostInfo::read_from(&hostname, &[&os_release]).unwrap();
        assert_eq!(
            serde_json::to_value(&host).unwrap(),
            json!({
                "hostname": "poste-01",
                "os": "Fedora Linux 43 (Workstation Edition)",
                "agent_version": env!("CARGO_PKG_VERSION"),
            })
        );
    }

    #[test]
    fn os_release_falls_back_to_the_second_file() {
        let dir = tempfile::tempdir().unwrap();
        let hostname = write(&dir, "hostname", "poste-01\n");
        let fallback = write(&dir, "os-release", "PRETTY_NAME='Alpine Linux v3.23'\n");

        let host =
            HostInfo::read_from(&hostname, &[&dir.path().join("missing"), &fallback]).unwrap();
        assert_eq!(host.os.as_deref(), Some("Alpine Linux v3.23"));
    }

    #[test]
    fn unknown_os_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let hostname = write(&dir, "hostname", "poste-01\n");

        let host = HostInfo::read_from(&hostname, &[&dir.path().join("missing")]).unwrap();
        assert_eq!(host.os, None);
        assert_eq!(os_name("NAME=Linux\n"), None);
        assert_eq!(os_name("PRETTY_NAME=\"\"\n"), None);
    }

    #[test]
    fn missing_or_empty_hostname_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let empty = write(&dir, "hostname", "\n");

        assert!(HostInfo::read_from(&empty, &[]).is_err());
        assert!(HostInfo::read_from(&dir.path().join("missing"), &[]).is_err());
    }

    #[test]
    fn truncate_respects_the_byte_limit_and_characters() {
        assert_eq!(truncate("poste-01", 255), "poste-01");
        assert_eq!(truncate(&"a".repeat(300), 255).len(), 255);
        // "é" takes 2 bytes: 127 fit in 255 bytes, the 128th would be cut.
        assert_eq!(truncate(&"é".repeat(200), 255), "é".repeat(127));
    }

    #[test]
    fn reads_this_machine() {
        assert!(!HostInfo::read().unwrap().hostname.is_empty());
    }
}
