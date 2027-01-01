//! Which folder belongs to a meeting.

use openstyle_meetings::folders::{Folders, Place};
use std::{fs, io::ErrorKind, os::unix::fs::symlink};

#[test]
fn the_folder_of_a_meeting() {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let data = base.join("data");
    fs::create_dir(&data).unwrap();
    let folders = Folders::new(&data);
    let find = |id: &str, folder: &str| folders.find(id, folder);
    let own = folders.path("a").to_string_lossy().into_owned();
    assert_eq!(find("a", &own), Place::Gone, "no meeting yet");
    let new = folders.create("a").unwrap();
    assert_eq!(new.path(), data.join("meetings/a"));
    new.keep();
    assert_eq!(find("a", &own), Place::Own(data.join("meetings/a")));
    assert_eq!(fs::read_dir(&own).unwrap().count(), 0, "no marker any more");
    // Another name for the same place.
    symlink(&data, base.join("alias")).unwrap();
    let alias = base.join("alias/meetings/a").to_string_lossy().into_owned();
    assert_eq!(find("a", &alias), Place::Own(data.join("meetings/a")));
    let gone = folders.path("gone").to_string_lossy().into_owned();
    assert_eq!(find("gone", &gone), Place::Gone);

    fs::create_dir_all(base.join("other/a")).unwrap();
    let other = base.join("other/a").to_string_lossy().into_owned();
    let around = data
        .join("meetings/../../other/a")
        .to_string_lossy()
        .into_owned();
    let deep = data.join("meetings/a/a").to_string_lossy().into_owned();
    for (id, folder) in [
        ("b", &*own),
        ("a", &other),
        ("a", &around),
        ("a", &deep),
        ("", &own),
        ("a", ""),
        ("..", &format!("{own}/..")),
        (".", &own),
        ("a", "a"),
    ] {
        assert_eq!(find(id, folder), Place::Foreign, "{id} {folder}");
    }
    symlink(&other, data.join("meetings/link")).unwrap();
    assert_eq!(
        find("link", &folders.path("link").to_string_lossy()),
        Place::Linked
    );
    symlink(base.join("nothing"), data.join("meetings/a/sync.json")).unwrap();
    assert_eq!(find("a", &own), Place::Linked, "a file is a link");

    // The folder of all meetings is a link.
    fs::rename(data.join("meetings"), base.join("moved")).unwrap();
    symlink(base.join("moved"), data.join("meetings")).unwrap();
    assert_eq!(find("a", &own), Place::Linked);
    assert_eq!(find("a", &other), Place::Foreign);
}

#[test]
fn a_new_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folders = Folders::new(dir.path());
    let new = folders.create("a").unwrap();
    let path = new.path().to_owned();
    fs::write(path.join("system.wav"), "x").unwrap();
    // It is not free, and the second one changes nothing.
    assert_eq!(
        folders.create("a").unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    folders.sweep(|_| false).unwrap();
    assert!(path.join("system.wav").exists(), "somebody makes it now");
    drop(new);
    assert!(!path.exists());
    // An empty one is fine, and one with a sound never.
    fs::create_dir(&path).unwrap();
    folders.create("a").unwrap().keep();
    fs::write(path.join("mic.wav"), "x").unwrap();
    assert_eq!(
        folders.create("a").unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(path.join("mic.wav")).unwrap(), b"x");
}
