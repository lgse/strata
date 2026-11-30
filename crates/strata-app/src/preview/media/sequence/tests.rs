// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{Checks, Family, Fingerprint, counted, entry_family, named_family};

fn file(name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(format!("/media/{name}")),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

fn with(
    name: &str,
    duration: MetadataValue<u64>,
    dimensions: MetadataValue<(u32, u32)>,
) -> FileEntry {
    FileEntry {
        duration_seconds: duration,
        image_dimensions: dimensions,
        ..file(name)
    }
}

fn names(files: &[FileEntry]) -> Vec<&str> {
    files
        .iter()
        .map(|file| file.display_name.as_str())
        .collect()
}

fn paths(unread: &[(PathBuf, Fingerprint)]) -> Vec<String> {
    unread
        .iter()
        .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_name_counts_unless_its_probe_found_no_media() {
    use MetadataValue::{Known, Unavailable, Unknown};
    let folder = FileEntry {
        kind: EntryKind::Directory,
        ..file("clips.mp4")
    };
    let cases = [
        (file("clip.mp4"), Some(Family::Video), "not probed yet"),
        (
            with("clip.mp4", Known(4), Unknown),
            Some(Family::Video),
            "a length",
        ),
        (
            with("clip.mp4", Unavailable, Unknown),
            None,
            "no media in it",
        ),
        (
            with("clip.h264", Unavailable, Known((320, 180))),
            Some(Family::Video),
            "a raw stream: dimensions, no length",
        ),
        (
            with("song.flac", Unavailable, Known((500, 500))),
            None,
            "audio with only a cover",
        ),
        (
            file("song.flac"),
            Some(Family::Audio),
            "audio not probed yet",
        ),
        (file("notes.txt"), None, "not a media name"),
        (folder, None, "a folder"),
    ];
    for (entry, family, why) in cases {
        assert_eq!(entry_family(&entry), family, "{why}");
    }
}

#[test]
fn named_family_keeps_audio_and_video_regardless_of_probe_state() {
    use MetadataValue::{Unavailable, Unknown};
    let folder = FileEntry {
        kind: EntryKind::Directory,
        ..file("clips.mp4")
    };
    let cases = [
        (
            with("unreadable.mp4", Unavailable, Unknown),
            Some(Family::Video),
            "video whose metadata probe failed",
        ),
        (
            with("unreadable.mp3", Unavailable, Unknown),
            Some(Family::Audio),
            "audio whose metadata probe failed",
        ),
        (file("anim.gif"), None, "animated gif is not audio/video"),
        (file("anim.webp"), None, "webp is not audio/video"),
        (file("playlist.m3u"), None, "playlist excluded from audio"),
        (file("tune.mid"), None, "midi excluded from audio"),
        (folder, None, "directory excluded"),
    ];
    for (entry, family, why) in cases {
        assert_eq!(named_family(&entry), family, "{why}");
    }
}

#[test]
fn unread_files_stay_out_and_are_read_nearest_first() {
    use MetadataValue::{Known, Unknown};
    let named = vec![
        file("a.mp4"),
        with("b.mp4", Known(4), Unknown),
        file("c.mp4"),
        file("shown.mp4"),
        file("d.mp4"),
        file("e.mp4"),
    ];
    let current = Location::local("/media/shown.mp4");
    let (files, unread) = counted(&Checks::default(), named, Family::Video, &current);
    assert_eq!(
        names(&files),
        ["b.mp4", "shown.mp4"],
        "the probed one and the shown one"
    );
    assert_eq!(
        paths(&unread),
        ["shown.mp4", "d.mp4", "c.mp4", "e.mp4", "a.mp4"],
        "the shown one, then outward, the next before the previous, as GTK reads them"
    );
}

#[test]
fn an_answer_holds_while_the_file_is_the_one_read() {
    let read = FileEntry {
        size: MetadataValue::Known(10),
        ..file("clip.mp4")
    };
    let mut checks = Checks::default();
    let path = PathBuf::from("/media/clip.mp4");
    checks.answers.insert(path, (Fingerprint::of(&read), false));
    let shown = Location::local("/media/shown.mp4");
    let cases = [
        (read.clone(), 0, "the same file: text, left out"),
        (
            file("clip.mp4"),
            0,
            "its size not listed yet: the answer still holds",
        ),
        (
            FileEntry {
                size: MetadataValue::Known(20),
                ..file("clip.mp4")
            },
            1,
            "changed since: read again",
        ),
    ];
    for (entry, unread_count, why) in cases {
        let (files, unread) = counted(&checks, vec![entry], Family::Video, &shown);
        assert!(files.is_empty(), "{why}");
        assert_eq!(unread.len(), unread_count, "{why}");
    }
}

#[test]
fn keep_only_forgets_covered_reads_for_dropped_entries() {
    let alpha = file("alpha.mp4");
    let beta = file("beta.mp4");
    let alpha_path = alpha.location.native_path().unwrap().to_path_buf();
    let beta_path = beta.location.native_path().unwrap().to_path_buf();
    let mut checks = Checks::default();
    checks
        .answers
        .insert(alpha_path.clone(), (Fingerprint::of(&alpha), true));
    checks
        .answers
        .insert(beta_path.clone(), (Fingerprint::of(&beta), true));
    checks.reads = Some(super::Reads {
        anchor: alpha.location.clone(),
        covered: [alpha_path, beta_path.clone()].into_iter().collect(),
        cancellable: gio::Cancellable::new(),
    });

    checks.keep_only(std::slice::from_ref(&alpha));

    assert!(
        !checks.answers.contains_key(&beta_path),
        "dropped entry answer is evicted"
    );
    assert!(
        !checks.already_reading(&alpha.location, &[(beta_path, Fingerprint::of(&beta))]),
        "dropped entry must not stay marked covered so clearing a filter re-reads it"
    );
}
