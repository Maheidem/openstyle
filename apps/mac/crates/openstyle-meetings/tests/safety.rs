//! Files and numbers that no app of ours writes: a damaged one, or one that somebody put there.

use openstyle_meetings::{
    folders::{Folders, Place},
    tracks,
    voices::{from_bytes, to_bytes, unit},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    fs,
    os::unix::fs::{FileExt, symlink},
    path::Path,
};

thread_local!(static LARGEST: Cell<usize> = const { Cell::new(0) });

/// Remembers the largest piece of memory that this thread asked for.
struct Watch;

impl Watch {
    fn saw(size: usize) {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(size)));
    }
}

unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::saw(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::saw(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        Self::saw(size);
        unsafe { System.realloc(at, layout, size) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static WATCH: Watch = Watch;

/// A WAV file with this rate. `says`: the bytes of sound that its header promises.
fn wav(path: &Path, rate: u32, says: u32, there: u64) {
    let mut head = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    head.extend(rate.to_le_bytes());
    head.extend(rate.wrapping_mul(2).to_le_bytes());
    head.extend(b"\x02\0\x10\0data");
    head.extend(says.to_le_bytes());
    let file = fs::File::create(path).unwrap();
    std::io::Write::write_all(&mut &file, &head).unwrap();
    file.set_len(44 + there).unwrap(); // the rest takes no place on the disk
}

#[test]
fn a_sound_with_a_bad_header() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("system.wav");
    for rate in [0, 1, 7_999, 192_001, 400_000_000, u32::MAX] {
        wav(&file, rate, u32::MAX - 1, 3 << 30);
        assert!(tracks::open(&file).is_err(), "{rate}");
        assert!(tracks::read(&file).is_err(), "{rate}");
    }
    for rate in [8_000, 16_000, 48_000, 192_000] {
        wav(&file, rate, 3 << 30, 3 << 30);
        let mut track = tracks::open(&file).unwrap();
        // Ten seconds are good. Some hours at once are an error, and take no memory.
        let cut = track.cut(1_000, 11_000).unwrap();
        assert_eq!(cut.len(), 44 + rate as usize * 20);
        assert!(track.cut(0, i64::MAX).is_err(), "{rate}");
        assert!(track.cut(i64::MIN, i64::MAX).is_err(), "{rate}");
        assert_eq!(track.cut(9_000, 1_000).unwrap().len(), 44);
    }
    // A part for the format that is too short.
    fs::write(
        &file,
        b"RIFF\0\0\0\0WAVEfmt \x02\0\0\0\x01\0data\x02\0\0\0\0\0",
    )
    .unwrap();
    assert!(tracks::open(&file).is_err());
}

#[test]
fn a_whole_track_takes_only_the_memory_of_its_sound() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("system.wav");
    let read = || {
        LARGEST.set(0);
        (tracks::read(&file), LARGEST.get())
    };
    let most = tracks::LONGEST_TRACK;
    for (says, there) in [
        (u32::MAX, u64::from(u32::MAX)),
        (u32::MAX, most + 2),
        (most as u32 + 2, most + 2),
        (most as u32 + 2, 8 << 30),
    ] {
        wav(&file, 16_000, says, there);
        let (sound, largest) = read();
        assert!(sound.is_err(), "{says} {there}");
        assert!(largest < 64 << 10, "{largest} bytes for {says} {there}");
    }
    // The header of a recording after a crash can say anything. What is there counts: 54 minutes.
    let there = 100 << 20;
    wav(&file, 16_000, u32::MAX, there);
    let last = fs::OpenOptions::new().write(true).open(&file).unwrap();
    last.write_all_at(&7i16.to_le_bytes(), 44 + there - 2)
        .unwrap();
    let (sound, largest) = read();
    let pcm = sound.unwrap().pcm;
    assert_eq!((pcm.len() as u64 * 2, pcm.last()), (there, Some(&7)));
    assert_eq!(largest as u64, there);
}

#[test]
fn a_sound_with_another_name_or_place() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let (own, away) = (data.join("meetings/a"), dir.path().join("away.wav"));
    fs::create_dir_all(&own).unwrap();
    wav(&away, 16_000, 320, 320);
    let file = own.join("system.wav");
    let place = || Folders::new(&data).find("a", &own.to_string_lossy());

    fs::copy(&away, &file).unwrap();
    assert!(tracks::open(&file).is_ok() && matches!(place(), Place::Own(_)));
    fs::remove_file(&file).unwrap();
    fs::hard_link(&away, &file).unwrap();
    assert!(tracks::open(&file).is_err());
    assert_eq!(place(), Place::Linked);
    fs::remove_file(&file).unwrap();
    symlink(&away, &file).unwrap();
    assert!(tracks::open(&file).is_err());
    assert_eq!(place(), Place::Linked);
    fs::remove_file(&file).unwrap();
    // A pipe would wait for ever.
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&file)
        .status();
    assert!(made.unwrap().success());
    assert!(tracks::open(&file).is_err());
}

#[test]
fn numbers_that_are_no_voice() {
    for bad in [1e39, f64::MAX, -1e300, f64::NAN, f64::INFINITY, 0.0] {
        assert_eq!(unit([bad]), None, "{bad}");
        assert_eq!(unit([bad, bad]), None, "{bad}");
    }
    assert_eq!(unit([]), None);
    let most = vec![1.0; 4_096];
    assert!(unit(most.iter().copied()).is_some());
    assert_eq!(unit(most.iter().copied().chain([1.0])), None);
    for numbers in [vec![3.0, 4.0], vec![1e-5, 0.0], vec![1e30, 1e30]] {
        let vector = unit(numbers).unwrap();
        let length: f64 = vector.iter().map(|n| f64::from(*n).powi(2)).sum();
        assert!((length - 1.0).abs() < 1e-5, "{vector:?}");
        assert_eq!(from_bytes(&to_bytes(&vector)), Some(vector));
    }
    assert!(from_bytes(&vec![0; 4_096 * 4]).is_some());
    assert_eq!(from_bytes(&vec![0; 4_097 * 4]), None);
    assert_eq!(from_bytes(&f32::NAN.to_le_bytes()), None);
    assert_eq!(from_bytes(&f32::INFINITY.to_le_bytes()), None);
    assert_eq!(from_bytes(&[0; 5]), None);
}

#[test]
fn a_clock_that_no_recording_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, file) = (dir.path(), dir.path().join(tracks::SYNC));
    let clock = r#"{"sampleRate":16000,"micT0":{"wallclockMs":5}}"#;
    let all = || {
        LARGEST.set(0);
        let none = tracks::journal(folder).is_none() && tracks::sync(folder).is_none();
        let none = none && tracks::repair_system(folder).unwrap().is_none();
        (none, LARGEST.get())
    };
    // Good JSON, but far too long. And one that takes no place on the disk.
    for size in [tracks::LONGEST_SYNC + 1, 8 << 30] {
        fs::write(&file, clock).unwrap();
        let long = fs::OpenOptions::new().write(true).open(&file).unwrap();
        long.set_len(size).unwrap();
        let (none, largest) = all();
        assert!(none && largest < 64 << 10, "{size}: {largest} bytes");
    }
    let mut spaces = clock.as_bytes().to_vec();
    spaces.resize(tracks::LONGEST_SYNC as usize, b' ');
    fs::write(&file, &spaces).unwrap();
    assert!(tracks::journal(folder).is_some(), "the longest good one");
    spaces.push(b' ');
    fs::write(&file, &spaces).unwrap();
    assert!(all().0);
    // A link and a pipe. The pipe would wait for ever.
    let away = tempfile::NamedTempFile::new().unwrap();
    fs::write(away.path(), clock).unwrap();
    fs::remove_file(&file).unwrap();
    symlink(away.path(), &file).unwrap();
    assert!(all().0);
    fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&file)
        .status();
    assert!(made.unwrap().success());
    assert!(all().0);
}
