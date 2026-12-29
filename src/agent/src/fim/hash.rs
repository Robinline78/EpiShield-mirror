use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// SHA-256 of a file, as lowercase hex. The file is read in chunks,
/// so a large file is never fully loaded in memory.
/// Blocking: call it from `tokio::task::spawn_blocking`.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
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
}
