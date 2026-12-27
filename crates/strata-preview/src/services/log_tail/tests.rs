// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, fs, io::Write};

use super::*;

fn append(path: &Path, bytes: &[u8]) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("open log")
        .write_all(bytes)
        .expect("append");
}

#[test]
fn log_names_are_recognised_by_extension() {
    for (name, log) in [
        ("build.log", true),
        ("SERVICE.LOG", true),
        ("app.log.1", false),
        ("log", false),
        ("notes.txt", false),
    ] {
        assert_eq!(is_log_name(OsStr::new(name)), log, "{name}");
    }
}

#[test]
fn window_starts_at_a_whole_line_and_appends_follow() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("run.log");
    fs::write(&path, "first line\nsecond\nthird\n").expect("write");

    let (mut cursor, shown) = LogCursor::open(&path, 12).expect("open");
    assert_eq!(
        shown,
        LogWindow {
            text: "third\n".into(),
            clipped: true
        }
    );
    assert_eq!(cursor.poll().expect("poll"), LogStep::Unchanged);

    append(&path, b"fourth\n");
    assert_eq!(
        cursor.poll().expect("poll"),
        LogStep::Appended("fourth\n".into())
    );

    let (_, long_line) = LogCursor::open(&path, 5).expect("open inside the last line");
    assert_eq!(
        long_line,
        LogWindow {
            text: "urth\n".into(),
            clipped: true
        }
    );

    let (_, whole) = LogCursor::open(&path, 1024).expect("open whole");
    assert_eq!(
        whole,
        LogWindow {
            text: "first line\nsecond\nthird\nfourth\n".into(),
            clipped: false
        }
    );
}

#[test]
fn a_utf8_sequence_split_across_writes_is_held_until_complete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("utf8.log");
    fs::write(&path, "").expect("write");
    let (mut cursor, _) = LogCursor::open(&path, 1024).expect("open");

    let snowman = "☃".as_bytes();
    append(&path, &[b'a', snowman[0]]);
    assert_eq!(cursor.poll().expect("poll"), LogStep::Appended("a".into()));
    append(&path, &snowman[1..2]);
    assert_eq!(cursor.poll().expect("poll"), LogStep::Unchanged);
    append(&path, &snowman[2..]);
    assert_eq!(cursor.poll().expect("poll"), LogStep::Appended("☃".into()));
}

#[test]
fn truncation_rotation_and_bursts_restart_from_the_last_window() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("app.log");
    fs::write(&path, "old one\nold two\n").expect("write");
    let (mut cursor, _) = LogCursor::open(&path, 16).expect("open");

    fs::write(&path, "new\n").expect("truncate");
    assert_eq!(
        cursor.poll().expect("poll"),
        LogStep::Restarted(LogWindow {
            text: "new\n".into(),
            clipped: false
        })
    );

    fs::rename(&path, dir.path().join("app.log.1")).expect("rotate");
    fs::write(&path, "rotated\n").expect("recreate");
    assert_eq!(
        cursor.poll().expect("poll"),
        LogStep::Restarted(LogWindow {
            text: "rotated\n".into(),
            clipped: false
        })
    );

    append(&path, b"0123456789\nabcdefghij\nlast\n");
    assert_eq!(
        cursor.poll().expect("poll"),
        LogStep::Restarted(LogWindow {
            text: "last\n".into(),
            clipped: true
        })
    );
}

#[test]
fn utf16_logs_and_missing_files_are_not_followed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("wide.log");
    fs::write(&path, [0xFF, 0xFE, b'a', 0, b'b', 0]).expect("write");
    for window in [1024, 4] {
        assert_eq!(
            LogCursor::open(&path, window).expect_err("utf-16").kind(),
            io::ErrorKind::InvalidData,
            "window of {window}"
        );
    }
    assert!(LogCursor::open(&dir.path().join("gone.log"), 1024).is_err());
}
