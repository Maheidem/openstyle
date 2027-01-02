//! Files and numbers that no app of ours writes: a damaged one, or one that somebody put there.

use openstyle_meetings::{
    folders::{Folders, Place},
    tracks,
    voices::{from_bytes, to_bytes, unit},
};
use std::{fs, os::unix::fs::symlink, path::Path};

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
