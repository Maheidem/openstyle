//! The folders of the meetings: `<data>/meetings/<id>`. Nothing here follows a link out of them.

use rustix::fs::{FlockOperation, flock};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// It is in a new folder until the row of the meeting is written, and its maker holds its lock.
const NEW: &str = "new";

pub struct Folders {
    data: PathBuf,
}

/// What the text in `meetings.audio_dir` means.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// The real path of the folder of this meeting. It holds no link.
    Own(PathBuf),
    /// It would be the folder of this meeting, but it is not there.
    Gone,
    /// It is at the place of this meeting, but it is a link, holds one, or cannot be read. Nothing may read,
    /// change or delete it. There can be sound of this meeting in it.
    Linked,
    /// The folder of another app or meeting. Nothing may read, change or delete it.
    Foreign,
}

/// The folder is a link, or one of its files is.
pub fn is_linked(folder: &Path) -> bool {
    let real = fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir());
    let entries = fs::read_dir(folder).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    let linked = |e: &fs::DirEntry| e.file_type().map_or(true, |t| t.is_symlink());
    !real || entries.map_or(true, |all| all.iter().any(linked))
}

impl Folders {
    pub fn new(data: &Path) -> Self {
        Self { data: data.into() }
    }

    /// As the row of a meeting has it.
    pub fn path(&self, id: &str) -> PathBuf {
        self.data.join("meetings").join(id)
    }

    /// The real path of `<data>/meetings`, which is no link.
    fn root(&self) -> io::Result<PathBuf> {
        let root = fs::canonicalize(&self.data)?.join("meetings");
        match fs::symlink_metadata(&root)?.is_dir() {
            true => Ok(root),
            false => Err(io::Error::other(
                "the folder of the meetings is a link or a file",
            )),
        }
    }

    /// `folder`: what the row of this meeting says. A copied database can name the folder of another app.
    pub fn find(&self, id: &str, folder: &str) -> Place {
        let folder = Path::new(folder);
        // The last part is the id, so the id is one name and not a way to another place.
        if id.is_empty() || folder.file_name() != Some(OsStr::new(id)) {
            return Place::Foreign;
        }
        let root = match self.root() {
            Ok(root) => root,
            Err(e) if e.kind() == ErrorKind::NotFound && folder == self.path(id) => {
                return Place::Gone;
            }
            Err(_) if folder == self.path(id) => return Place::Linked,
            Err(_) => return Place::Foreign,
        };
        let parent = folder.parent().and_then(|p| fs::canonicalize(p).ok());
        if parent.as_ref() != Some(&root) {
            return Place::Foreign;
        }
        let own = root.join(id);
        match fs::symlink_metadata(&own) {
            Err(e) if e.kind() == ErrorKind::NotFound => Place::Gone,
            _ if is_linked(&own) => Place::Linked,
            _ => Place::Own(own),
        }
    }

    /// For a new meeting. `AlreadyExists`: there is a folder with something in it.
    pub fn create(&self, id: &str) -> io::Result<New> {
        fs::create_dir_all(self.data.join("meetings"))?;
        New::create(self.root()?.join(id))
    }

    /// Deletes the new folders that a crash left without a row. `known`: there is a row for this id.
    pub fn sweep(&self, known: impl Fn(&str) -> bool) -> io::Result<()> {
        let root = match self.root() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            root => root?,
        };
        for entry in fs::read_dir(root)?.flatten() {
            let (folder, name) = (entry.path(), entry.file_name());
            let marker = folder.join(NEW);
            let is_new = !is_linked(&folder) && marker.is_file();
            let Some(id) = name.to_str().filter(|_| is_new) else {
                continue;
            };
            // Another copy of the app makes it now.
            let Ok(file) = File::open(&marker) else {
                continue;
            };
            if flock(&file, FlockOperation::NonBlockingLockExclusive).is_err() {
                continue;
            }
            let _ = match known(id) {
                true => fs::remove_file(marker),
                false => fs::remove_dir_all(folder),
            };
        }
        Ok(())
    }
}

/// A new folder. It goes away again when nobody keeps it: after an error, a cancel or a crash.
#[derive(Debug)]
pub struct New {
    path: PathBuf,
    /// Its lock ends with this value.
    _marker: File,
    keep: bool,
}

impl New {
    fn create(path: PathBuf) -> io::Result<Self> {
        if let Err(e) = fs::create_dir(&path) {
            let empty = !is_linked(&path) && fs::read_dir(&path)?.next().is_none();
            if e.kind() != ErrorKind::AlreadyExists || !empty {
                return Err(e);
            }
        }
        let marker = File::create_new(path.join(NEW))?;
        flock(&marker, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self {
            path,
            _marker: marker,
            keep: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The row is written.
    pub fn keep(mut self) {
        self.keep = true;
        let _ = fs::remove_file(self.path.join(NEW)); // else the next start removes it
    }
}

impl Drop for New {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
