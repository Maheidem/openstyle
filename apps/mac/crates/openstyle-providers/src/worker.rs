//! The program that runs the MLX models: a folder of 700 MB that does not come with the app. It is in the place of the
//! Electron app with the same `metadata.json` (`mlx-asr/runtime.ts`), so the two apps take it from each other.

use crate::http::Error;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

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
        let hash = own.sha256.len() == 64 && own.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        (hash && own.size > 0 && !own.version.is_empty()).then_some(own)
    }
}

#[derive(Clone, Debug)]
pub struct Managed {
    /// `mlx-asr` in the folder of the models.
    pub folder: PathBuf,
    pub wanted: Release,
    /// Two models at once need it one time.
    pub(crate) installs: Arc<tokio::sync::Mutex<()>>,
}

impl Managed {
    pub fn new(folder: PathBuf, wanted: Release) -> Self {
        Self {
            folder,
            wanted,
            installs: Arc::default(),
        }
    }

    pub(crate) fn place(&self) -> PathBuf {
        self.folder.join("runtime/darwin-arm64")
    }

    pub fn program(&self) -> PathBuf {
        inside(&self.place())
    }

    /// The right version is there and complete.
    pub fn there(&self) -> bool {
        let text = std::fs::read(self.place().join("metadata.json")).ok();
        let about: Value = text
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        about["workerVersion"] == *self.wanted.version && self.program().is_file()
    }

    /// Unpacks the archive. Its content is known already. Afterwards the old one is gone.
    pub(crate) async fn unpack(
        &self,
        archive: &Path,
        last: impl FnOnce(&dyn Fn() -> Result<(), Error>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let disk = crate::models::disk;
        let part = crate::models::part_folder(&self.folder)?;
        let args = [
            "-xzf".as_ref(),
            archive.as_os_str(),
            "-C".as_ref(),
            part.path().as_os_str(),
        ];
        crate::models::command("/usr/bin/tar", args).await?;
        if !inside(part.path()).is_file() {
            let text = "The program for the models has not all its files.";
            return Err(Error::Answer(text.into()));
        }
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

fn inside(folder: &Path) -> PathBuf {
    folder.join("mlx_asr_worker/mlx_asr_worker")
}

/// For a person who looks at the file. The Electron app only needs a text.
fn openstyle_time() -> String {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    format!("{}", now.as_secs())
}
