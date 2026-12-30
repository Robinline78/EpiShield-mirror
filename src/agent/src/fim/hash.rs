use sha2::{Digest, Sha256};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Larger files are not hashed. Without a limit, a huge sparse file
/// (`truncate -s 1T`) would block the probe for hours.
const MAX_HASHED_SIZE: u64 = 256 * 1024 * 1024;

/// SHA-256 of a regular file, as lowercase hex. The file is read in chunks,
/// so a large file is never fully loaded in memory.
/// Blocking: call it from `tokio::task::spawn_blocking`.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    sha256_up_to(path, MAX_HASHED_SIZE)
}

fn sha256_up_to(path: &Path, max_size: u64) -> io::Result<String> {
    // The path may be replaced at any time by another user: never follow
    // a symlink, and never block on opening a fifo.
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let too_large = || {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("larger than {max_size} bytes"),
        )
    };
    if metadata.len() > max_size {
        return Err(too_large());
    }

    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        // Checked again: the file may be growing while it is read.
        total += read as u64;
        if total > max_size {
            return Err(too_large());
        }
        hasher.update(&buffer[..read]);
    }

    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn known_digests() {
        let mut empty = tempfile::NamedTempFile::new().unwrap();
        empty.flush().unwrap();
        assert_eq!(
            sha256_file(empty.path()).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut abc = tempfile::NamedTempFile::new().unwrap();
        abc.write_all(b"abc").unwrap();
        assert_eq!(
            sha256_file(abc.path()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn file_larger_than_the_buffer() {
        let mut big = tempfile::NamedTempFile::new().unwrap();
        big.write_all(&vec![b'a'; 1_000_000]).unwrap();
        // Reference value: `head -c 1000000 /dev/zero | tr '\0' a | sha256sum`
        assert_eq!(
            sha256_file(big.path()).unwrap(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(sha256_file(Path::new("/nonexistent/epishield")).is_err());
    }

    #[test]
    fn file_over_the_size_limit_is_not_hashed() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"abcd").unwrap();
        assert!(sha256_up_to(file.path(), 4).is_ok());
        let error = sha256_up_to(file.path(), 3).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);

        // Sparse file: 1 TiB announced, nothing on disk.
        file.as_file().set_len(1 << 40).unwrap();
        let error = sha256_file(file.path()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    }

    #[test]
    fn symlinks_and_special_files_are_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        std::fs::write(&target, "hello").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(sha256_file(&link).is_err());

        let fifo = dir.path().join("fifo");
        let status = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(status.unwrap().success());
        assert!(sha256_file(&fifo).is_err());
        assert!(sha256_file(dir.path()).is_err());
    }
}
