//! Editing a remote file in a local editor (M6-05): the private folder the copies sit in, and
//! telling a save from a file that is still being written. Moving bytes is the Transfer
//! engine's work; this only says when.

use std::fs;
use std::hash::Hasher;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One folder for every copy of this run. Everything in it is deleted when it is made (what a
/// crash left) and when it is dropped, so no copy outlives the app.
pub struct EditDir {
    root: PathBuf,
}

impl EditDir {
    pub fn new(root: PathBuf) -> io::Result<Self> {
        let _ = fs::remove_dir_all(&root);
        private_dir(&root)?;
        Ok(EditDir { root })
    }

    /// A new, empty, private folder for copy `id`; the copy keeps the remote file's name inside
    /// it, so the editor knows its type.
    pub fn make(&self, id: u64) -> io::Result<PathBuf> {
        let dir = self.root.join(id.to_string());
        let _ = fs::remove_dir_all(&dir);
        private_dir(&dir)?;
        Ok(dir)
    }

    pub fn remove(&self, id: u64) {
        let _ = fs::remove_dir_all(self.root.join(id.to_string()));
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for EditDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn private_dir(p: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p)
}

/// A remote file's size and modification time: the server changed it when these differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified: Option<u32>,
}

impl From<&crate::sftp::Entry> for Stamp {
    fn from(e: &crate::sftp::Entry) -> Self {
        Stamp {
            size: e.size,
            modified: e.modified,
        }
    }
}

/// Watches the local copy. A save is a change that has held still for one poll (an editor
/// writing a large file is not caught halfway) and whose bytes differ from what was last
/// uploaded (saving without changes uploads nothing).
pub struct Watch {
    path: PathBuf,
    seen: Option<(u64, SystemTime)>,
    settled: Option<(u64, SystemTime)>,
    uploaded: u64,
}

impl Watch {
    /// Starts from the copy as downloaded, which is what the server has.
    pub fn new(path: PathBuf) -> io::Result<Self> {
        let uploaded = hash(&fs::read(&path)?);
        let seen = stamp(&path).ok();
        Ok(Watch {
            path,
            seen,
            settled: seen,
            uploaded,
        })
    }

    /// The bytes to upload, when the copy was saved since the last upload.
    pub fn poll(&mut self) -> io::Result<Option<Vec<u8>>> {
        // A missing file is an editor between writing a new one and renaming it into place.
        let Ok(now) = stamp(&self.path) else {
            return Ok(None);
        };
        if self.seen != Some(now) {
            self.seen = Some(now);
            return Ok(None);
        }
        if self.settled == Some(now) {
            return Ok(None);
        }
        self.settled = Some(now);
        let bytes = fs::read(&self.path)?;
        Ok((hash(&bytes) != self.uploaded).then_some(bytes))
    }

    /// `bytes` reached the server.
    pub fn uploaded(&mut self, bytes: &[u8]) {
        self.uploaded = hash(bytes);
    }
}

fn stamp(p: &Path) -> io::Result<(u64, SystemTime)> {
    let m = fs::metadata(p)?;
    Ok((m.len(), m.modified()?))
}

fn hash(b: &[u8]) -> u64 {
    // Telling a real edit from a save of the same bytes; not a security boundary.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(b);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("terminax-edit-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn a_save_is_seen_once_it_holds_still_and_only_if_the_bytes_changed() {
        let dir = EditDir::new(root("save")).unwrap();
        let f = dir.make(1).unwrap().join("nginx.conf");
        fs::write(&f, b"worker_processes 1;\n").unwrap();
        let mut w = Watch::new(f.clone()).unwrap();
        assert_eq!(w.poll().unwrap(), None, "nothing saved yet");

        // mtime granularity can be coarse: change the length so the stamp surely moves.
        fs::write(&f, b"worker_processes auto;\n").unwrap();
        assert_eq!(w.poll().unwrap(), None, "just written: wait one poll");
        let saved = w.poll().unwrap().expect("held still: a save");
        assert_eq!(saved, b"worker_processes auto;\n");
        w.uploaded(&saved);
        assert_eq!(w.poll().unwrap(), None, "uploaded once");

        // The same bytes saved again: nothing to upload.
        fs::write(&f, b"worker_processes 1;\n").unwrap();
        fs::write(&f, b"worker_processes auto;\n").unwrap();
        let _ = w.poll().unwrap();
        assert_eq!(w.poll().unwrap(), None);

        // An editor's rename dance: briefly gone, then back with new bytes.
        fs::remove_file(&f).unwrap();
        assert_eq!(w.poll().unwrap(), None);
        fs::write(&f, b"worker_processes 4; # tuned\n").unwrap();
        let _ = w.poll().unwrap();
        assert!(w.poll().unwrap().is_some());
    }

    #[test]
    fn copies_are_private_and_deleted_on_close_and_on_exit() {
        let r = root("close");
        fs::create_dir_all(r.join("7")).unwrap();
        fs::write(r.join("7").join("left-by-a-crash"), b"x").unwrap();
        let dir = EditDir::new(r.clone()).unwrap();
        assert!(!r.join("7").exists(), "what a crash left is gone at start");

        let a = dir.make(1).unwrap();
        let b = dir.make(2).unwrap();
        fs::write(a.join("a.txt"), b"a").unwrap();
        fs::write(b.join("b.txt"), b"b").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&a).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }

        dir.remove(1);
        assert!(!a.exists(), "closing deletes that copy");
        assert!(b.join("b.txt").exists(), "and only that one");
        drop(dir);
        assert!(!r.exists(), "exit deletes the rest");
    }
}
