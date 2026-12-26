// SPDX-License-Identifier: MIT

use std::{
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use super::*;

#[test]
fn history_persistence_frecency_recency_exclusions_and_jump_queries() {
    let dir = tempfile::tempdir().expect("ok");
    let store = dir.path().join("history.json");
    let raw = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/non-utf8-\xff".to_vec()));
    NavigationHistory::open(store.clone()).record_at(&raw, WEEK_SECONDS);
    assert!(crate::storage::writer::flush(
        std::time::Duration::from_secs(10)
    ));
    assert_eq!(
        NavigationHistory::open(store.clone()).search_at("", WEEK_SECONDS)[0].path,
        raw
    );
    for bad in [&b"not json"[..], br#"{"version":99,"entries":[]}"#] {
        std::fs::write(&store, bad).expect("ok");
        assert!(
            NavigationHistory::open(store.clone())
                .entries
                .borrow()
                .is_empty()
        );
    }

    // Repeated visits deduplicate; frecency vs recency ordering & decay.
    let h = NavigationHistory::open(dir.path().join("h2.json"));
    let now = 10 * WEEK_SECONDS;
    let (freq, recent, beta) = (
        PathBuf::from("/work/alpha-freq"),
        PathBuf::from("/work/alpha-last"),
        PathBuf::from("/work/beta"),
    );
    for _ in 0..20 {
        h.record_at(&freq, now - WEEK_SECONDS);
    }
    h.record_at(&beta, now - 100);
    h.record_at(&recent, now - 10);
    assert_eq!(h.entries.borrow().len(), 3);
    let paths = |v: Vec<crate::services::search::SearchItem>| {
        v.into_iter().map(|i| i.path).collect::<Vec<_>>()
    };
    assert_eq!(
        paths(h.search_at("", now)),
        [freq.clone(), recent.clone(), beta.clone()]
    );
    assert_eq!(
        paths(h.recent_excluding("", None)),
        [recent.clone(), beta, freq.clone()]
    );
    assert_eq!(
        paths(h.recent_excluding("alpha", None)),
        [recent.clone(), freq]
    );
    assert!(h.recent_excluding("zzz", None).is_empty());

    let sf = h.frecency_within_at(Path::new("/work"), now);
    assert!(sf.bias(&recent, true) > 0 && sf.bias(Path::new("/elsewhere/x"), true) == 0);

    // Excluded folder does not consume a MAX_RESULTS slot.
    let eh = NavigationHistory::open(dir.path().join("h4.json"));
    let excl = PathBuf::from("/work/current");
    for i in 0..MAX_RESULTS {
        eh.record_at(&PathBuf::from(format!("/work/other-{i:03}")), i as u64);
    }
    eh.record_at(&excl, MAX_RESULTS as u64);
    for list in [
        eh.search_excluding("", Some(&excl)),
        eh.recent_excluding("", Some(&excl)),
    ] {
        assert!(
            list.len() == MAX_RESULTS
                && list.iter().all(|i| i.path != excl)
                && list.iter().any(|i| i.path == Path::new("/work/other-000"))
        );
    }

    // Jump queries apply fzf terms and prefer exact folder name over frecency.
    let jh = NavigationHistory::open(dir.path().join("jump.json"));
    let (strata, source, stratagem, notes) = (
        PathBuf::from("/home/me/dev/strata"),
        PathBuf::from("/home/me/dev/strata/src"),
        PathBuf::from("/home/me/stratagem"),
        PathBuf::from("/home/me/notes/strata-notes"),
    );
    for (p, n) in [(&strata, 1), (&source, 30), (&stratagem, 30), (&notes, 30)] {
        for _ in 0..n {
            jh.record_at(p, now - 10);
        }
    }
    let jump = |q| paths(jh.search_at(q, now));
    assert_eq!(jump("strata")[0], strata);
    assert_eq!(jump("strata dev"), [strata, source]);
    assert!(jump("strata !notes").len() == 3 && !jump("strata !notes").contains(&notes));
    assert_eq!(jump("^/home/me/notes"), std::slice::from_ref(&notes));
    assert!(!jump("sta").is_empty() && jump("'sta").is_empty());
    assert_eq!(paths(jh.recent_excluding("notes strata", None)), [notes]);
}

fn volume_file(volume: &Path) -> PathBuf {
    volume
        .join(format!(".strata-{}", rustix::process::geteuid().as_raw()))
        .join(VOLUME_FILE_NAME)
}

fn flushed(file: &Path) -> String {
    assert!(crate::storage::writer::flush(
        std::time::Duration::from_secs(10)
    ));
    std::fs::read_to_string(file).unwrap_or_default()
}

fn visited(history: &NavigationHistory) -> std::collections::BTreeSet<PathBuf> {
    history
        .search_at("", 100)
        .into_iter()
        .map(|item| item.path)
        .collect()
}

#[test]
fn a_private_volumes_folders_are_kept_on_the_volume_and_leave_with_it() {
    let dir = tempfile::tempdir().expect("ok");
    let system = dir.path().join("history.json");
    let volume = tempfile::tempdir().expect("ok");
    let kept = volume_file(volume.path());
    let plain = PathBuf::from("/work/visited-plain");
    let (docs, taxes) = (
        volume.path().join("visited-docs"),
        volume.path().join("visited-taxes"),
    );
    let everything = [plain.clone(), docs.clone(), taxes.clone()].into();
    let history = NavigationHistory::open(system.clone());
    history.record_at(&plain, 10);
    // From before the volume kept its own: the system disk's file names its folder.
    history.record_at(&docs, 20);
    assert!(flushed(&system).contains("visited-docs"));

    let _declared = private_volumes::declare_for_test(volume.path());
    let roots = [volume.path().to_path_buf()];
    assert_eq!(history.follow(&roots), roots);
    assert!(history.follow(&roots).is_empty());
    assert!(!flushed(&system).contains("visited-docs"));
    // A visit before the volume's file is read must not replace that file.
    history.record_at(&taxes, 30);
    assert!(flushed(&kept).is_empty());
    history.loaded(volume.path(), None);
    let on_volume = flushed(&kept);
    assert!(
        on_volume.contains("visited-docs")
            && on_volume.contains("visited-taxes")
            && !on_volume.contains("visited-plain")
            && !on_volume.contains(volume.path().to_str().expect("utf-8")),
        "{on_volume}"
    );
    let on_system = flushed(&system);
    assert!(
        !on_system.contains("visited-taxes") && on_system.contains("file:///work/visited-plain"),
        "{on_system}"
    );
    assert_eq!(visited(&history), everything);

    assert!(history.follow(&[]).is_empty());
    assert_eq!(visited(&history), [plain.clone()].into());
    history.record_at(&taxes, 40);
    assert!(!flushed(&system).contains("visited-taxes"));

    let later = NavigationHistory::open(system);
    assert_eq!(later.follow(&roots), roots);
    later.loaded(volume.path(), read_volume_file(volume.path()).as_deref());
    assert_eq!(visited(&later), everything);
}

#[test]
fn a_volumes_folders_are_named_from_its_root_and_found_wherever_it_is_mounted() {
    let (first, second) = (Path::new("/run/media/me/DATA"), Path::new("/mnt/data"));
    let entry = |path: PathBuf| HistoryEntry {
        path,
        rank: 2.0,
        last_accessed: 5,
    };
    let raw = std::ffi::OsString::from_vec(b"odd-\xff:name".to_vec());
    let paths = |contents: &[u8], root: Option<&Path>| {
        load_entries(contents, root)
            .into_iter()
            .map(|entry| entry.path)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let written = stored_entries(
        &[
            entry(first.to_path_buf()),
            entry(first.join("docs/taxes")),
            entry(first.join(&raw)),
            entry(PathBuf::from("/elsewhere")),
        ],
        Some(first),
    )
    .expect("ok");
    let text = String::from_utf8_lossy(&written);
    assert!(
        !text.contains("DATA") && !text.contains("elsewhere") && !text.contains("file:"),
        "{text}"
    );
    assert_eq!(
        paths(&written, Some(second)),
        [
            second.to_path_buf(),
            second.join("docs/taxes"),
            second.join(&raw)
        ]
        .into()
    );
    assert!(paths(&written, None).is_empty(), "the system disk's file");

    // Written before folders were named from the root, or by the system disk's history.
    let absolute = stored_entries(
        &[
            entry(first.join("docs")),
            entry(PathBuf::from("/elsewhere")),
        ],
        None,
    )
    .expect("ok");
    assert!(String::from_utf8_lossy(&absolute).contains("file:///run/media/me/DATA/docs"));
    for (root, found) in [
        (Some(first), vec![first.join("docs")]),
        (Some(second), vec![]),
        (None, vec![first.join("docs"), PathBuf::from("/elsewhere")]),
    ] {
        assert_eq!(
            paths(&absolute, root),
            found.into_iter().collect(),
            "{root:?}"
        );
    }

    let escaping =
        br#"{"version":1,"entries":[{"uri":"../outside","rank":1.0,"last_accessed":1}]}"#;
    assert!(paths(escaping, Some(second)).is_empty());
}
