//! Makes a meeting of a sound or video file (`meetings-import.ts`, `audio/decode.ts`). `ffmpeg` writes it
//! as the track of the Mac: a file has no microphone of its own.

use crate::{
    tracks::{self, SYSTEM},
    works::Works,
};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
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

/// The name of a file without its ending, for the title.
pub fn title(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_string_lossy();
    Some(name.rsplit_once('.')?.0.to_owned()).filter(|t| !t.is_empty())
}

/// Writes the sound of `file` into the new folder of a meeting, and gives its length in milliseconds. A
/// file without a single sample is a meeting of 0 milliseconds.
pub async fn import(
    works: &Works,
    ffmpeg: Option<&Path>,
    file: &Path,
    folder: &Path,
) -> Result<i64, Error> {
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
    let to = folder.join(SYSTEM);
    if tracks::open(file).is_ok_and(|f| f.plain) {
        copy(works, File::open(file)?, File::create_new(&to)?).await?;
    } else {
        decode(works, ffmpeg.ok_or(Error::NoProgram)?, file, &to).await?;
    }
    let sound = tracks::open(&to).map_err(|_| Error::Sound)?;
    match sound.rate == tracks::RATE {
        true => Ok(sound.ms()),
        false => Err(Error::Sound),
    }
}

/// In parts, so that a cancel and the end of the app stop it. `Works::ended` waits for it.
async fn copy(works: &Works, mut from: impl Read + Send + 'static, mut to: File) -> io::Result<()> {
    /// The caller does not wait any more.
    struct Left(Arc<AtomicBool>);
    impl Drop for Left {
        fn drop(&mut self) {
            self.0.store(true, SeqCst);
        }
    }
    let ends = || io::Error::other("the app ends");
    let hold = works.hold().ok_or_else(ends)?;
    let (left, works) = (Left(Arc::default()), works.clone());
    let gone = left.0.clone();
    let copy = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        let mut part = vec![0; 1 << 20];
        loop {
            if gone.load(SeqCst) || works.stopped() {
                return Err(ends());
            }
            match from.read(&mut part)? {
                0 => return Ok(()),
                n => to.write_all(&part[..n])?,
            }
        }
    });
    copy.await.map_err(io::Error::other)?
}

async fn decode(works: &Works, ffmpeg: &Path, file: &Path, to: &Path) -> Result<(), Error> {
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
    let too_long = || fs::metadata(to).is_ok_and(|m| m.len() > LARGEST);
    let grows = async {
        while !too_long() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    // Each early return kills the program.
    let (end, _) = tokio::select! {
        end = works.output(&mut command) => end?,
        () = grows => return Err(Error::Long),
        () = tokio::time::sleep(LONGEST) => return Err(Error::Slow),
    };
    // It can write a large file faster than somebody looks.
    match end.success() {
        _ if too_long() => Err(Error::Long),
        true => Ok(()),
        false => Err(Error::Sound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A file that gives one part each time that the test says so.
    struct Slow {
        reads: tokio::sync::mpsc::UnboundedSender<()>,
        go: mpsc::Receiver<()>,
    }
    impl Read for Slow {
        fn read(&mut self, part: &mut [u8]) -> io::Result<usize> {
            let _ = self.reads.send(());
            self.go.recv().map_err(io::Error::other)?;
            part.fill(7);
            Ok(part.len())
        }
    }

    /// The copy is in the middle of a part. `ended` waits for it, and it reads no other part.
    #[tokio::test]
    async fn a_copy_stops_after_its_part() {
        for stop in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("copy");
            let (reads, mut read) = tokio::sync::mpsc::unbounded_channel();
            let (next, go) = mpsc::channel();
            let works = Works::default();
            let (own, to) = (works.clone(), File::create(&file).unwrap());
            let work = tokio::spawn(async move { copy(&own, Slow { reads, go }, to).await });
            for _ in 0..3 {
                read.recv().await.unwrap();
                next.send(()).unwrap();
            }
            read.recv().await.unwrap(); // it waits in the fourth part
            match stop {
                true => works.stop(),
                false => work.abort(),
            }
            let wait = Duration::from_millis(100);
            assert!(tokio::time::timeout(wait, works.ended()).await.is_err());
            next.send(()).unwrap();
            works.ended().await;
            assert!(read.recv().await.is_none(), "no fifth part");
            assert_eq!(fs::metadata(&file).unwrap().len(), 4 << 20);
            assert!(!matches!(work.await, Ok(Ok(()))));
        }
    }
}
