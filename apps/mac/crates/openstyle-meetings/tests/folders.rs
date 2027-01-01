//! Which folder belongs to a meeting.

use openstyle_meetings::folders::{Folders, Place};
use std::{fs, io::ErrorKind, os::unix::fs::symlink, path::Path};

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

/// Each name that leads to the folder of the meeting, with a good root, a linked one and an unreadable one.
#[test]
fn the_names_of_a_folder() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let (data, other) = (base.join("data"), base.join("other"));
    fs::create_dir_all(data.join("meetings/a")).unwrap();
    fs::create_dir_all(data.join("meetings/x/y")).unwrap();
    fs::create_dir_all(other.join("a")).unwrap();
    symlink(&data, base.join("alias")).unwrap();
    symlink(other.join("a"), data.join("meetings/away")).unwrap();
    let (folders, meetings) = (Folders::new(&data), data.join("meetings"));
    let find = |folder: &str| folders.find("a", folder);
    let names = [
        "data/meetings/a",
        "data/meetings/x/../a",
        "data/meetings/x/y/../../a",
        "data/meetings/missing/../a",
        "data/./meetings//a/",
        "data/../data/meetings/a",
        "alias/meetings/a",
        "alias/meetings/missing/../a",
    ];
    let all = |what: &str, place: &Place| {
        for name in names {
            assert_eq!(
                find(&format!("{}/{name}", base.display())),
                *place,
                "{what}: {name}"
            );
        }
        // `away` is a link, so the disk goes to another place than the words say.
        for name in ["other/a", "other/missing/../a", "other/b/../a"] {
            let name = format!("{}/{name}", base.display());
            assert_eq!(find(&name), Place::Foreign, "{what}: {name}");
        }
    };
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    all("good", &Place::Own(meetings.join("a")));
    let away = format!("{}/away/../a", meetings.display());
    assert_eq!(find(&away), Place::Foreign);
    // The same folder, but not with the id at its end.
    let inside = format!("{}/a/x/..", meetings.display());
    fs::create_dir(meetings.join("a/x")).unwrap();
    assert_eq!(find(&inside), Place::Linked);

    // A folder on the way is closed, so nobody knows where it leads.
    mode(&meetings.join("x"), 0o000);
    let closed = format!("{}/x/../a", meetings.display());
    assert_eq!(find(&closed), Place::Linked);
    fs::rename(meetings.join("a"), base.join("kept")).unwrap();
    assert_eq!(find(&closed), Place::Foreign, "there is nothing of it here");
    fs::rename(base.join("kept"), meetings.join("a")).unwrap();
    mode(&meetings.join("x"), 0o700);

    mode(&meetings, 0o000);
    all("unreadable", &Place::Linked);
    assert_eq!(find(&inside), Place::Linked);
    mode(&meetings, 0o700);
    fs::rename(&meetings, base.join("moved")).unwrap();
    symlink(base.join("moved"), &meetings).unwrap();
    all("a link", &Place::Linked);
    fs::remove_file(&meetings).unwrap();
    let own = meetings.join("a").to_string_lossy().into_owned();
    assert_eq!(find(&own), Place::Gone, "no meetings at all");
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
