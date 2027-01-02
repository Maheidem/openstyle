//! The program that runs the MLX models: a folder of 700 MB that does not come with the app. It is in the place of the
//! Electron app with the same `metadata.json` (`mlx-asr/runtime.ts`), so the two apps take it from each other.

use crate::http::Error;
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{File, Metadata},
    io::{self, BufReader},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};
use tar::{Archive, EntryType};

/// The worker that this build of the app needs. The app has it as a signed file, so nobody can put another one in its
/// place, not even the server of the download.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    /// Of the script and of its libraries. Another version does not know the same options.
    pub version: String,
    /// Or the name of a file next to the one that says this: then the app carries the archive itself.
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Of the program in the archive, for the look before each start.
    pub program_sha256: String,
    /// Where that archive is.
    #[serde(skip)]
    pub inside: Option<PathBuf>,
}

impl Release {
    /// `None`: the file is not good, and then there is no download.
    pub fn read(file: &Path) -> Option<Self> {
        let mut own: Self = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        if !own.url.contains("://") {
            let name = Path::new(&own.url).file_name()?;
            own.inside = Some(file.with_file_name(name)).filter(|f| f.is_file());
            own.inside.as_ref()?;
        }
        let is_hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        let hashes = is_hash(&own.sha256) && is_hash(&own.program_sha256);
        (hashes && own.size > 0 && !own.version.is_empty()).then_some(own)
    }
}

#[derive(Clone, Debug)]
pub struct Managed {
    /// `mlx-asr` in the folder of the models.
    pub folder: PathBuf,
    pub wanted: Release,
    /// Two models at once need it one time.
    pub(crate) installs: Arc<tokio::sync::Mutex<()>>,
    /// The file whose content was the right one.
    seen: Arc<Mutex<Option<Seen>>>,
}

/// Its place on the disk with its size, and its times. Nobody can set the last two, so a change always shows.
type Seen = ([u64; 3], [i64; 4]);

/// The name of the folder in the archive, and of the program in it.
const ROOT: &str = "mlx_asr_worker";
/// The libraries. Only here the real archive has links.
const INSIDE: &str = "mlx_asr_worker/_internal";

impl Managed {
    pub fn new(folder: PathBuf, wanted: Release) -> Self {
        Self {
            folder,
            wanted,
            installs: Arc::default(),
            seen: Arc::default(),
        }
    }

    pub(crate) fn place(&self) -> PathBuf {
        self.folder.join("runtime/darwin-arm64")
    }

    pub fn program(&self) -> PathBuf {
        self.place().join(ROOT).join(ROOT)
    }

    /// The right version is there, complete, and the program is the one that the signed file of the app names. Ask this
    /// before each start: another process can change the folder.
    pub fn there(&self) -> bool {
        let text = std::fs::read(self.place().join("metadata.json")).ok();
        let about: Value = text
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        about["workerVersion"] == *self.wanted.version && self.is_whole()
    }

    /// The program has 55 MB, so the content counts again only after a change of the file.
    fn is_whole(&self) -> bool {
        let Ok(about) = program_of(&self.place()) else {
            return false;
        };
        let now = (
            [about.dev(), about.ino(), about.size()],
            [
                about.mtime(),
                about.mtime_nsec(),
                about.ctime(),
                about.ctime_nsec(),
            ],
        );
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if *seen != Some(now) {
            *seen = None;
            if check_tree(&self.place(), &self.wanted.program_sha256).is_ok() {
                *seen = Some(now);
            }
        }
        seen.is_some()
    }

    /// Unpacks the archive. Its content is known already. Afterwards the old one is gone.
    pub(crate) async fn unpack(
        &self,
        archive: &Path,
        last: impl FnOnce(&dyn Fn() -> Result<(), Error>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let disk = crate::models::disk;
        let part = crate::models::part_folder(&self.folder)?;
        let (from, to) = (archive.to_owned(), part.path().to_owned());
        let hash = self.wanted.program_sha256.clone();
        let done = tokio::task::spawn_blocking(move || {
            unpack_all(&from, &to)?;
            check_tree(&to, &hash)
        });
        let done = done.await.map_err(|e| Error::Worker(e.to_string()))?;
        done.map_err(|e| match e.kind() {
            // Not the fault of the archive.
            io::ErrorKind::StorageFull | io::ErrorKind::PermissionDenied => disk(e),
            _ => Error::Answer("The program for the models has not all its files.".into()),
        })?;
        let now = openstyle_time();
        let about = json!({
            "downloadedAt": now, "sourceUrl": self.wanted.url, "workerVersion": self.wanted.version, "syncedAppVersion": null,
        });
        let text = serde_json::to_vec_pretty(&about).expect("JSON");
        std::fs::write(part.path().join("metadata.json"), text).map_err(disk)?;
        let (to, old) = (self.place(), part.path().with_extension("old"));
        last(&|| {
            std::fs::create_dir_all(to.parent().expect("in a folder")).map_err(disk)?;
            let had = to.exists();
            if had {
                std::fs::rename(&to, &old).map_err(disk)?;
            }
            if let Err(e) = std::fs::rename(part.path(), &to) {
                if had {
                    let _ = std::fs::rename(&old, &to);
                }
                return Err(disk(e));
            }
            Ok(())
        })?;
        let _ = std::fs::remove_dir_all(&old);
        // It has its place now, so nothing takes it away.
        let _ = part.keep();
        Ok(())
    }
}

fn bad(what: &str, path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{what}: {}", path.display()),
    )
}

/// Where the link `path` with this target ends, by its words. `None`: not in the folder of the libraries.
fn end_of(path: &Path, target: &Path) -> Option<PathBuf> {
    let mut end = path.parent()?.to_owned();
    for part in target.components() {
        match part {
            Component::Normal(name) => end.push(name),
            Component::CurDir => {}
            Component::ParentDir => _ = end.pop(),
            _ => return None,
        }
        if !end.starts_with(INSIDE) {
            return None;
        }
    }
    Some(end)
}

/// Looks at each entry before the first one is written. Then the links come last, so no file can go through one.
fn unpack_all(archive: &Path, to: &Path) -> io::Result<()> {
    let open = || {
        Ok::<_, io::Error>(Archive::new(GzDecoder::new(BufReader::new(File::open(
            archive,
        )?))))
    };
    // The disk of a Mac does not see a difference between large and small letters.
    let (mut all, mut links) = (HashSet::new(), HashSet::new());
    for entry in open()?.entries()? {
        let entry = entry?;
        let path = entry.path()?.into_owned();
        let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || !path.starts_with(ROOT) {
            return Err(bad("an entry outside", &path));
        }
        let name = PathBuf::from(path.to_string_lossy().to_lowercase());
        if entry.header().entry_type() == EntryType::Symlink {
            links.insert(name.clone());
        }
        if !all.insert(name) {
            return Err(bad("an entry twice", &path));
        }
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Directory => {}
            EntryType::Symlink if path.starts_with(INSIDE) => {
                let target = entry.link_name()?.unwrap_or_default();
                end_of(&path, &target).ok_or_else(|| bad("a link to the outside", &path))?;
            }
            _ => return Err(bad("an entry of another kind", &path)),
        }
    }
    let through = |p: &&PathBuf| p.ancestors().skip(1).any(|a| links.contains(a));
    if let Some(path) = all.iter().find(through) {
        return Err(bad("an entry through a link", path));
    }
    for links in [false, true] {
        for entry in open()?.entries()? {
            let mut entry = entry?;
            // `unpack_in` also refuses each place outside of `to`.
            if (entry.header().entry_type() == EntryType::Symlink) == links
                && !entry.unpack_in(to)?
            {
                return Err(bad("an entry outside", &entry.path()?));
            }
        }
    }
    Ok(())
}

/// The program, without going through a link on the way to it.
fn program_of(place: &Path) -> io::Result<Metadata> {
    let folder = place.join(ROOT);
    for path in [place, &folder] {
        if !path.symlink_metadata()?.is_dir() {
            return Err(bad("no folder", path));
        }
    }
    let program = folder.join(ROOT);
    let about = program.symlink_metadata()?;
    if !about.is_file() || about.nlink() != 1 || about.mode() & 0o100 == 0 {
        return Err(bad("no program", &program));
    }
    Ok(about)
}

/// The content of the program is the right one, and each link stays with the libraries.
fn check_tree(place: &Path, sha256: &str) -> io::Result<()> {
    program_of(place)?;
    let program = place.join(ROOT).join(ROOT);
    let (mut file, mut hash) = (File::open(&program)?, Sha256::new());
    io::copy(&mut file, &mut hash)?;
    let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !hash.eq_ignore_ascii_case(sha256) {
        return Err(bad("another program", &program));
    }
    let libraries = place.join(INSIDE);
    let mut folders = vec![place.join(ROOT)];
    while let Some(folder) = folders.pop() {
        for entry in folder.read_dir()? {
            let entry = entry?;
            let (kind, path) = (entry.file_type()?, entry.path());
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_symlink() {
                // The real place, also through other links. A link to nothing is an error.
                let end = path.canonicalize()?;
                if !path.starts_with(&libraries) || !end.starts_with(libraries.canonicalize()?) {
                    return Err(bad("a link to the outside", &path));
                }
            } else if !kind.is_file() {
                return Err(bad("an entry of another kind", &path));
            }
        }
    }
    Ok(())
}

/// For a person who looks at the file. The Electron app only needs a text.
fn openstyle_time() -> String {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    format!("{}", now.as_secs())
}
