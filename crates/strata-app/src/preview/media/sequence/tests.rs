// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{Checks, Family, Fingerprint, counted, entry_family, named_family};

fn file(name: &str) -> FileEntry {
    crate::preview::tests::file_entry(PathBuf::from(format!("/media/{name}")))
}

fn with(name: &str, dur: MetadataValue<u64>, dims: MetadataValue<(u32, u32)>) -> FileEntry {
    FileEntry {
        duration_seconds: dur,
        image_dimensions: dims,
        ..file(name)
    }
}

#[test]
fn entry_and_named_family_classification() {
    use MetadataValue::{Known, Unavailable, Unknown};
    let dir = FileEntry {
        kind: EntryKind::Directory,
        ..file("clips.mp4")
    };

    for (e, exp) in [
        (file("clip.mp4"), Some(Family::Video)),
        (with("clip.mp4", Known(4), Unknown), Some(Family::Video)),
        (with("clip.mp4", Unavailable, Unknown), None),
        (
            with("clip.h264", Unavailable, Known((320, 180))),
            Some(Family::Video),
        ),
        (with("song.flac", Unavailable, Known((500, 500))), None),
        (file("song.flac"), Some(Family::Audio)),
        (file("notes.txt"), None),
        (dir.clone(), None),
    ] {
        assert_eq!(entry_family(&e), exp, "entry_family({})", e.display_name);
    }

    for (e, exp) in [
        (
            with("unreadable.mp4", Unavailable, Unknown),
            Some(Family::Video),
        ),
        (
            with("unreadable.mp3", Unavailable, Unknown),
            Some(Family::Audio),
        ),
        (file("anim.gif"), None),
        (file("anim.webp"), None),
        (file("playlist.m3u"), None),
        (file("tune.mid"), None),
        (dir, None),
    ] {
        assert_eq!(named_family(&e), exp, "named_family({})", e.display_name);
    }
}

#[test]
fn counted_ordering_fingerprints_and_keep_only() {
    use MetadataValue::{Known, Unknown};
    let named = vec![
        file("a.mp4"),
        with("b.mp4", Known(4), Unknown),
        file("c.mp4"),
        file("shown.mp4"),
        file("d.mp4"),
        file("e.mp4"),
    ];
    let cur = Location::local("/media/shown.mp4");
    let (files, unread) = counted(&Checks::default(), named, Family::Video, &cur);
    assert_eq!(
        files
            .iter()
            .map(|f| f.display_name.as_str())
            .collect::<Vec<_>>(),
        ["b.mp4", "shown.mp4"]
    );
    assert_eq!(
        unread
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
            .collect::<Vec<_>>(),
        ["shown.mp4", "d.mp4", "c.mp4", "e.mp4", "a.mp4"]
    );

    // Fingerprint answer holds for unchanged/unknown size, invalidates on size change.
    let read = FileEntry {
        size: Known(10),
        ..file("clip.mp4")
    };
    let mut checks = Checks::default();
    checks.answers.insert(
        PathBuf::from("/media/clip.mp4"),
        (Fingerprint::of(&read), false),
    );
    for (e, exp_unread) in [
        (read.clone(), 0),
        (file("clip.mp4"), 0),
        (
            FileEntry {
                size: Known(20),
                ..file("clip.mp4")
            },
            1,
        ),
    ] {
        let (f, u) = counted(&checks, vec![e], Family::Video, &cur);
        assert!(f.is_empty() && u.len() == exp_unread);
    }

    // keep_only evicts dropped entries from answers & covered read set.
    let (a, b) = (file("alpha.mp4"), file("beta.mp4"));
    let (ap, bp) = (
        a.location.native_path().unwrap().to_path_buf(),
        b.location.native_path().unwrap().to_path_buf(),
    );
    let mut checks = Checks::default();
    checks
        .answers
        .insert(ap.clone(), (Fingerprint::of(&a), true));
    checks
        .answers
        .insert(bp.clone(), (Fingerprint::of(&b), true));
    checks.reads = Some(super::Reads {
        anchor: a.location.clone(),
        covered: [ap, bp.clone()].into_iter().collect(),
        cancellable: gio::Cancellable::new(),
    });
    checks.keep_only(std::slice::from_ref(&a));
    assert!(
        !checks.answers.contains_key(&bp)
            && !checks.already_reading(&a.location, &[(bp, Fingerprint::of(&b))])
    );
}
