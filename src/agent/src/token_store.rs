//! Storage of the agent token, readable only by the user running the agent.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const TOKEN_FILE: &str = "agent_token";

pub struct TokenStore {
    dir: PathBuf,
}

impl TokenStore {
    pub fn new(state_dir: &Path) -> Self {
        TokenStore {
            dir: state_dir.to_path_buf(),
        }
    }

    /// Saved agent token, or "None" if this machine is not paired yet.
    pub fn load(&self) -> io::Result<Option<String>> {
        let path = self.path();
        match fs::read_to_string(&path) {
            Ok(content) => Ok(Some(content.trim().to_string()).filter(|token| !token.is_empty())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(with_path(&path, e)),
        }
    }

    /// Checks that a token can be saved, creating the state directory if needed.
    /// Call it before pairing: the pairing token works only once, so a failure
    /// to save the agent token afterwards would lose both.
    pub fn check_writable(&self) -> io::Result<()> {
        self.create_temp_file()?;
        let temp = self.temp_path();
        fs::remove_file(&temp).map_err(|e| with_path(&temp, e))
    }

    /// Saves the token, replacing the previous one. The write is atomic:
    /// after a crash, the file holds either the old token or the new one.
    pub fn save(&self, token: &str) -> io::Result<()> {
        let temp = self.temp_path();
        let mut file = self.create_temp_file()?;
        file.write_all(token.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| with_path(&temp, e))?;

        let path = self.path();
        fs::rename(&temp, &path).map_err(|e| with_path(&path, e))?;
        // The rename itself is only durable once the directory is synced.
        File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| with_path(&self.dir, e))
    }

    fn path(&self) -> PathBuf {
        self.dir.join(TOKEN_FILE)
    }

    fn temp_path(&self) -> PathBuf {
        self.dir.join(format!("{TOKEN_FILE}.tmp"))
    }

    /// Creates an empty temporary file in mode 600, next to the token file.
    fn create_temp_file(&self) -> io::Result<File> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)
            .map_err(|e| with_path(&self.dir, e))?;

        let temp = self.temp_path();
        // Left by a crash: "create_new" below refuses to reuse it, since an
        // existing file would keep its own permissions.
        match fs::remove_file(&temp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(with_path(&temp, e)),
            _ => {}
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|e| with_path(&temp, e))
    }
}

/// io errors do not say which file they are about.
fn with_path(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn no_token_before_pairing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(TokenStore::new(dir.path()).load().unwrap(), None);
        // The state directory itself may not exist yet.
        let missing = dir.path().join("missing");
        assert_eq!(TokenStore::new(&missing).load().unwrap(), None);
    }

    #[test]
    fn saved_token_is_private_and_can_be_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("lib/epishield");
        let store = TokenStore::new(&state_dir);

        store.save("secret").unwrap();

        assert_eq!(store.load().unwrap().as_deref(), Some("secret"));
        assert_eq!(mode(&store.path()), 0o600);
        assert_eq!(mode(&state_dir), 0o700);
        assert!(!store.temp_path().exists());
    }

    #[test]
    fn new_token_replaces_the_old_one_and_its_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        fs::write(store.path(), "old").unwrap();
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o644)).unwrap();

        store.save("new").unwrap();

        assert_eq!(store.load().unwrap().as_deref(), Some("new"));
        assert_eq!(mode(&store.path()), 0o600);
    }

    #[test]
    fn temp_file_left_by_a_crash_is_not_reused() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        fs::write(store.temp_path(), "partial token").unwrap();
        fs::set_permissions(store.temp_path(), fs::Permissions::from_mode(0o644)).unwrap();

        store.save("new").unwrap();

        assert_eq!(store.load().unwrap().as_deref(), Some("new"));
        assert_eq!(mode(&store.path()), 0o600);
    }

    #[test]
    fn empty_file_counts_as_not_paired() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        fs::write(store.path(), "\n").unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn check_writable_keeps_the_saved_token() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        store.save("secret").unwrap();

        store.check_writable().unwrap();

        assert_eq!(store.load().unwrap().as_deref(), Some("secret"));
        assert!(!store.temp_path().exists());
    }

    #[test]
    fn unusable_state_dir_is_an_error_with_its_path() {
        // A file instead of a directory: fails even when running as root.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        let store = TokenStore::new(&file.join("state"));

        let error = store.check_writable().unwrap_err();
        assert!(error.to_string().contains("file/state"), "{error}");
        assert!(store.save("secret").is_err());
    }
}
