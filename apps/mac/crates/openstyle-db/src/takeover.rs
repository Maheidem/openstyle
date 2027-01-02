//! The first start after the Electron app: its data in the file of this app. The files of the Electron app are only read,
//! byte by byte, and SQLite never opens them. So the person can go back to the Electron app at each moment.

use crate::{Db, Error, FILE, SCHEMA, check, copy_all, load_vec, schema_version};
use rusqlite::{Connection, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub const OLD: &str = "freestyle.db";
const WAL: &str = "freestyle.db-wal";
/// In the settings: what the files of the Electron app were when this app took them.
const TAKEN: &str = "native_taken_from";
/// Their sizes and times, so that a normal start does not read them.
const ABOUT: &str = "native_taken_about";
const PART: &str = ".openstyle-takeover";

#[derive(Debug, PartialEq)]
pub enum Took {
    /// There is nothing to take, or it is taken already.
    Nothing,
    Data,
    /// The person went back to the Electron app and worked there. Its data counts now, and what this app had is in
    /// this file.
    Again(PathBuf),
}

/// What two looks at a file must agree on.
fn about(file: &Path) -> io::Result<Option<(u64, SystemTime)>> {
    match file.metadata() {
        Ok(m) => Ok(Some((m.len(), m.modified()?))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn both(dir: &Path) -> io::Result<[Option<(u64, SystemTime)>; 2]> {
    Ok([about(&dir.join(OLD))?, about(&dir.join(WAL))?])
}

/// An empty WAL says nothing: SQLite leaves it there, or takes it away.
fn in_words(both: &[Option<(u64, SystemTime)>; 2]) -> String {
    let word = |one: &Option<(u64, SystemTime)>| {
        let (size, at) = one.filter(|(size, _)| *size > 0)?;
        let at = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        Some(format!("{size}@{}", at.as_nanos()))
    };
    both.each_ref()
        .map(|one| word(one).unwrap_or_default())
        .join(" ")
}

/// Copies both files as they are at one moment, and gives their fingerprint and what they look like.
fn copy_files(dir: &Path, to: &Path) -> Result<(String, String), Error> {
    for _ in 0..20 {
        let before = both(dir)?;
        let mut hash = Sha256::new();
        for (name, there) in [OLD, WAL].into_iter().zip(&before) {
            let copy = to.join(name);
            match there {
                // A clone: it takes no time and no room.
                Some((size, _)) if name == OLD || *size > 0 => _ = fs::copy(dir.join(name), &copy)?,
                _ => match fs::remove_file(&copy) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                    _ => continue,
                },
            }
            hash.update(name);
            io::copy(&mut fs::File::open(copy)?, &mut hash)?;
        }
        if both(dir)? == before {
            let hash = hash.finalize();
            let hash = hash.iter().map(|b| format!("{b:02x}")).collect();
            return Ok((hash, in_words(&before)));
        }
        // The Electron app still writes.
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(Error::Invalid(
        "The old Openstyle is still open. Quit it, and start this one again.",
    ))
}

/// What the Electron app keeps in `settings.json`. A value of another kind is no value.
fn settings(dir: &Path) -> Vec<(&'static str, String)> {
    let text = fs::read(dir.join("settings.json")).ok();
    let all: Value = text
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default();
    let mut out = vec![("native_setup_done", "true".to_owned())];
    if let Some(on) = all["autoUpdate"].as_bool() {
        out.push(("app_auto_update", on.to_string()));
    }
    for (key, name, good) in [
        (
            "updateChannel",
            "app_update_channel",
            &["stable", "dev"][..],
        ),
        (
            "pillPosition",
            "app_pill_position",
            &["top-center", "top-right", "bottom-center", "bottom-right"],
        ),
    ] {
        if let Some(value) = all[key].as_str().filter(|v| good.contains(v)) {
            out.push((name, value.into()));
        }
    }
    out
}

/// `key`: one of the two marks.
fn taken(file: &Path, key: &str) -> Option<String> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
    let conn = Connection::open_with_flags(file, flags).ok()?;
    let sql = "SELECT value FROM settings WHERE key = ?1";
    conn.query_row(sql, [key], |r| r.get(0)).ok()
}

/// A folder of ours that goes away with this value.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Before `Db::open_or_create`. After an error, this app has no data, and the next start tries it again.
pub fn take_over(dir: &Path, vec0: &Path) -> Result<Took, Error> {
    if about(&dir.join(OLD))?.is_none() {
        return Ok(Took::Nothing);
    }
    let file = dir.join(FILE);
    let had = file.exists();
    if had && taken(&file, ABOUT).is_some_and(|t| both(dir).is_ok_and(|b| in_words(&b) == t)) {
        return Ok(Took::Nothing);
    }
    let part = Part(dir.join(PART));
    let _ = fs::remove_dir_all(&part.0); // of a crash
    fs::create_dir(&part.0)?;
    let (print, looks) = copy_files(dir, &part.0)?;
    // Without the mark, this file never came from the Electron app. Then it stays too.
    if had && taken(&file, TAKEN).is_none_or(|t| t == print) {
        return Ok(Took::Nothing);
    }

    let new = part.0.join("new");
    {
        // SQLite brings the WAL into the copy.
        let source = Connection::open(part.0.join(OLD))?;
        load_vec(&source, vec0)?;
        let version = schema_version(&source).map_err(|_| Error::Damaged("no version".into()))?;
        if version != SCHEMA {
            return Err(Error::Schema(version));
        }
        check(&source)?;
        let mut target = Connection::open(&new)?;
        load_vec(&target, vec0)?;
        copy_all(&source, &mut target)?;
        let tx = target.transaction()?;
        let sql = "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value";
        for (key, value) in settings(dir) {
            tx.execute(sql, params![key, value])?;
        }
        tx.execute(sql, params![TAKEN, print])?;
        tx.execute(sql, params![ABOUT, looks])?;
        tx.commit()?;
        check(&target)?;
        target.pragma_update(None, "journal_mode", "DELETE")?; // one file, without a WAL next to it
        target.close().map_err(|(_, e)| e)?;
    }
    fs::File::open(&new)?.sync_all()?;
    let aside = had.then(|| aside(dir, &file, vec0)).transpose()?;
    fs::rename(&new, &file)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(aside.map_or(Took::Data, Took::Again))
}

/// Gives the file of this app another name, with all its rows in it.
fn aside(dir: &Path, file: &Path, vec0: &Path) -> Result<PathBuf, Error> {
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    let to = dir.join(format!("openstyle-native-{}.sqlite", now.as_secs()));
    Db::open(file, vec0)?.back_up(&to)?;
    for end in ["-wal", "-shm"] {
        match fs::remove_file(dir.join(format!("{FILE}{end}"))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(to)
}
