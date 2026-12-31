//! Makes a meeting of a sound or video file (`meetings-import.ts`, `audio/decode.ts`). `ffmpeg` writes it
//! as the track of the Mac: a file has no microphone of its own.

use crate::tracks::{self, SYSTEM};
use std::{fs, io, path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

const ENDINGS: [&str; 9] = [
    "wav", "mp3", "m4a", "aac", "ogg", "mp4", "webm", "mkv", "flac",
];
/// Of the file, and also of its sound: about 9 hours.
const LARGEST: u64 = 1 << 30;
const LONGEST: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Openstyle cannot import this kind of file. It takes {}.", ENDINGS.join(", "))]
    Kind,
    #[error("The file is larger than 1 GB.")]
    Large,
    #[error("The sound in this file is longer than 9 hours.")]
    Long,
    #[error("This file has no sound that Openstyle can read.")]
    Sound,
    #[error("Openstyle did not finish this file in 10 minutes.")]
    Slow,
    #[error("This build of Openstyle has no program to read sound files.")]
    NoProgram,
    #[error("The file cannot be read or saved: {0}")]
    File(#[from] io::Error),
}

/// Removes the new folder again, also when the person cancels.
struct Folder<'p> {
    path: &'p Path,
    keep: bool,
}

impl Drop for Folder<'_> {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(self.path);
        }
    }
}

/// The name of a file without its ending, for the title.
pub fn title(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_string_lossy();
    Some(name.rsplit_once('.')?.0.to_owned()).filter(|t| !t.is_empty())
}

/// Writes the sound of `file` into the new folder of a meeting, and gives its length in milliseconds.
/// `folder` must not be there. After an error or a cancel it is not there again.
pub async fn import(ffmpeg: Option<&Path>, file: &Path, folder: &Path) -> Result<i64, Error> {
    let ending = file.extension().map(|e| e.to_string_lossy().to_lowercase());
    if !ending.is_some_and(|e| ENDINGS.contains(&&*e)) {
        return Err(Error::Kind);
    }
    let size = fs::metadata(file)?;
    if size.len() > LARGEST {
        return Err(Error::Large);
    }
    if !size.is_file() || size.len() == 0 {
        return Err(Error::Sound);
    }
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(folder)?; // never into a recording
    let mut new = Folder {
        path: folder,
        keep: false,
    };
    // Not `.wav` before it is complete.
    let part = folder.join("system.wav.part");
    if tracks::open(file).is_ok_and(|f| f.plain) {
        let (from, to) = (file.to_owned(), part.clone());
        let copy = tokio::task::spawn_blocking(move || fs::copy(from, to));
        copy.await.map_err(io::Error::other)??;
    } else {
        decode(ffmpeg.ok_or(Error::NoProgram)?, file, &part).await?;
    }
    let sound = tracks::open(&part).map_err(|_| Error::Sound)?;
    if sound.rate != tracks::RATE || sound.ms() == 0 {
        return Err(Error::Sound);
    }
    fs::rename(&part, folder.join(SYSTEM))?;
    new.keep = true;
    Ok(sound.ms())
}

async fn decode(ffmpeg: &Path, file: &Path, to: &Path) -> Result<(), Error> {
    let mut command = Command::new(ffmpeg);
    // `file:` so that no name of a file means another thing to ffmpeg.
    let url = |path: &Path| {
        let mut url = std::ffi::OsString::from("file:");
        url.push(path);
        url
    };
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"]);
    command.arg(url(file));
    // The first sound track, without pictures, subtitles and names.
    command.args([
        "-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1", "-ar", "16000",
    ]);
    command.args([
        "-c:a",
        "pcm_s16le",
        "-map_metadata",
        "-1",
        "-fflags",
        "+bitexact",
    ]);
    command.args(["-f", "wav"]).arg(url(to));
    // Its messages can hold the name of the file, so they go nowhere.
    let quiet = command.stdin(Stdio::null()).stdout(Stdio::null());
    let mut child = quiet.stderr(Stdio::null()).kill_on_drop(true).spawn()?;
    let too_long = async {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if fs::metadata(to).is_ok_and(|m| m.len() > LARGEST) {
                return;
            }
        }
    };
    // Each early return kills the program.
    let end = tokio::select! {
        end = child.wait() => end?,
        () = too_long => return Err(Error::Long),
        () = tokio::time::sleep(LONGEST) => return Err(Error::Slow),
    };
    match end.success() {
        true => Ok(()),
        false => Err(Error::Sound),
    }
}
