//! The file Node runs the worker from.
//!
//! Linux takes no single argument of 128 KiB or more, so Node reads the source from a file.
//! One file for each version of the source, shared by every build and kept: a folder for each
//! worker would be left behind whenever the process ends without dropping the worker (Ctrl-C,
//! a kill, a build that ends while the replay check's workers start).

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::client::SOURCE_FILE;

/// The worker's source on disk, for as long as this is held.
pub(crate) struct SourceFile {
    path: PathBuf,
    /// A folder of this worker's own, where the shared one can't be trusted.
    _own: Option<tempfile::TempDir>,
}

impl SourceFile {
    /// `source` in a file under the temp folder `temp`.
    pub(crate) fn new(temp: &Path, source: &str) -> io::Result<SourceFile> {
        // Node runs in the project folder: a relative `TMPDIR` would mean another folder.
        let temp = std::path::absolute(temp)?;
        if let Ok(path) = shared(&temp, source) {
            return Ok(SourceFile { path, _own: None });
        }
        let own = tempfile::Builder::new()
            .prefix("brrrty-worker-")
            .tempdir_in(&temp)?;
        let path = own.path().join(SOURCE_FILE);
        std::fs::write(&path, source)?;
        Ok(SourceFile {
            path,
            _own: Some(own),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// The shared file holding `source`, written if it isn't there or holds something else.
fn shared(temp: &Path, source: &str) -> io::Result<PathBuf> {
    // Each user has a folder of their own in a temp folder they share.
    #[cfg(unix)]
    let name = {
        // SAFETY: getuid only reads the process's user id, and can't fail.
        let uid = unsafe { libc::getuid() };
        format!("brrrty-source-{uid}")
    };
    #[cfg(not(unix))]
    let name = "brrrty-source".to_string();
    let user = temp.join(name);
    private_folder(&user)?;
    let mut hash = DefaultHasher::new();
    source.hash(&mut hash);
    let version = user.join(format!("{:016x}", hash.finish()));
    private_folder(&version)?;
    let path = version.join(SOURCE_FILE);
    let written = || std::fs::read(&path).is_ok_and(|b| b == source.as_bytes());
    if written() {
        return Ok(path);
    }
    // Written beside it and renamed, so a build running now never reads a part of it.
    let mut new = tempfile::NamedTempFile::new_in(&version)?;
    new.write_all(source.as_bytes())?;
    match new.persist(&path) {
        Ok(_) => Ok(path),
        // Another build put it there first, and has it open (Windows).
        Err(_) if written() => Ok(path),
        Err(e) => Err(e.error),
    }
}

/// Make `folder`, or check that the one there is only this user's to write: another user who
/// could write to it could make Node run their code.
fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(folder) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // Not following a link.
    let found = std::fs::symlink_metadata(folder)?;
    let mut private = found.is_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: getuid only reads the process's user id, and can't fail.
        private &= found.uid() == unsafe { libc::getuid() } && found.mode() & 0o022 == 0;
    }
    if private {
        Ok(())
    } else {
        Err(io::Error::other("not a folder of this user's own"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// The folder `SourceFile` shares in `temp`.
    fn user_folder(temp: &Path) -> PathBuf {
        let file = shared(temp, "x").unwrap();
        file.parent().unwrap().parent().unwrap().to_path_buf()
    }

    #[test]
    fn workers_share_a_file_that_stays() {
        let t = temp();
        let one = SourceFile::new(t.path(), "a").unwrap();
        let path = one.path().to_path_buf();
        assert_eq!(SourceFile::new(t.path(), "a").unwrap().path(), path);
        drop(one);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a");
        // Another version of Brrrty has another file, with the same name.
        let other = SourceFile::new(t.path(), "b").unwrap();
        assert_ne!(other.path(), path);
        assert_eq!(other.path().file_name(), path.file_name());
    }

    #[test]
    fn a_file_holding_something_else_is_written_again() {
        let t = temp();
        let path = SourceFile::new(t.path(), "abc")
            .unwrap()
            .path()
            .to_path_buf();
        for found in ["", "ab", "planted"] {
            std::fs::write(&path, found).unwrap();
            SourceFile::new(t.path(), "abc").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "abc");
        }
    }

    /// A shared folder that can't be trusted isn't used: the worker gets its own, removed
    /// with it.
    fn gets_its_own(t: &Path) {
        let file = SourceFile::new(t, "a").unwrap();
        let folder = file.path().parent().unwrap().to_path_buf();
        assert_eq!(folder.parent(), Some(t));
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), "a");
        drop(file);
        assert!(!folder.exists());
    }

    #[test]
    fn a_file_where_the_shared_folder_goes_is_not_used() {
        let t = temp();
        let user = user_folder(t.path());
        std::fs::remove_dir_all(&user).unwrap();
        std::fs::write(&user, "").unwrap();
        gets_its_own(t.path());
    }

    #[cfg(unix)]
    #[test]
    fn a_shared_folder_others_can_write_is_not_used() {
        use std::os::unix::fs::PermissionsExt;
        let t = temp();
        let user = user_folder(t.path());
        std::fs::set_permissions(&user, std::fs::Permissions::from_mode(0o777)).unwrap();
        gets_its_own(t.path());
    }

    #[cfg(unix)]
    #[test]
    fn a_shared_folder_that_is_a_link_is_not_used() {
        let (t, elsewhere) = (temp(), temp());
        let user = user_folder(t.path());
        std::fs::remove_dir_all(&user).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &user).unwrap();
        gets_its_own(t.path());
    }
}
