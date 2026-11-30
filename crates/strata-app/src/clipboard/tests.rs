// SPDX-License-Identifier: MIT

use std::{path::Path, time::Duration};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_components::contract::EntryId;
use strata_core::model::Location;

use strata_platform::clipboard::{
    CopyState, Data, Offered, ReadError,
    files::{GNOME_COPIED_FILES, URI_LIST},
};

use super::{
    Change, CopyId, LocationSet, Lost, Selection, changed, complete_cut_transfer, fallback_text,
    has_files, has_image, is_cut_match, marks, may_paste, offer_serial, paths, peers,
    probe::{self, ProbeDecision},
    retain_untransferred, same_locations, settled_since, unyank,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, fixture, hosted, send_key},
};

const MODULE: &str = "clipboard::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn open_fixture(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, listed), "the folder's listing");
    while host.turn() {}
    folder
}

fn open_two_files(host: &mut Offscreen) -> (tempfile::TempDir, Location, Location) {
    let folder = tempfile::tempdir().expect("tempdir");
    let alpha = folder.path().join("alpha file.txt");
    let beta = folder.path().join("beta.txt");
    std::fs::write(&alpha, "a\n").expect("alpha");
    std::fs::write(&beta, "b\n").expect("beta");
    host.app().open(Location::local(folder.path()));
    let listed = |h: &Offscreen| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 2)
    };
    assert!(host.run_until(PATIENCE, listed));
    while host.turn() {}
    (folder, Location::local(&alpha), Location::local(&beta))
}

fn entry_id(app: &App, name: &str) -> EntryId {
    let count = app.browser().column_snapshot(0).expect("snapshot").count;
    let loc = app
        .browser()
        .with_entries(0, 0..count, |entries| {
            entries
                .iter()
                .find(|entry| entry.display_name == name)
                .map(|entry| entry.location.clone())
        })
        .flatten()
        .expect("entry listed");
    app.clipboard.ids.of(&loc)
}

#[test]
fn copy_path_text_keeps_native_filenames_literal() {
    for path in [
        "/mnt/Mass 1/Movies⁄TV/12-10-2026 (1).txt",
        r#"/tmp/$draft `v2` \final "notes""#,
        "/tmp/line\nbob's notes",
    ] {
        assert_eq!(paths::copy_path_text(&Location::local(path), false), path);
    }
}

#[test]
fn copy_path_text_adds_trailing_slash_to_directories_only() {
    for (path, expected) in [("/My Documents", "/My Documents/"), ("/", "/")] {
        assert_eq!(
            paths::copy_path_text(&Location::local(path), true),
            expected
        );
    }
}

#[test]
fn copy_path_text_keeps_uris_unescaped() {
    let remote = Location::uri("smb://host/share/My%20Files");
    assert_eq!(
        paths::copy_path_text(&remote, true),
        "smb://host/share/My%20Files"
    );
}

#[test]
fn copy_path_text_preserves_non_utf8_paths_as_file_uris() {
    use gio::prelude::FileExt;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let path = Path::new(OsStr::from_bytes(b"/tmp/My Documents/bad\xff"));
    for is_directory in [false, true] {
        let copied = paths::copy_path_text(&Location::local(path), is_directory);
        assert_eq!(copied.ends_with('/'), is_directory);
        assert_eq!(gio::File::for_uri(&copied).path().as_deref(), Some(path));
    }
}

#[test]
fn trash_cut_and_paste_guards_match_gtk_rules() {
    let trash_root = Location::uri("trash:///");
    let trash_item = Location::uri("trash:///note.txt");
    let nested_trash = Location::uri("trash:///folder/note.txt");
    let recent = Location::uri("recent:///");

    assert!(!paths::can_remove(&trash_root));
    assert!(paths::can_remove(&trash_item));
    assert!(!paths::can_remove(&nested_trash));

    hosted(
        MODULE,
        "trash_cut_and_paste_guards_match_gtk_rules",
        |mut host| {
            let local = Location::local(Path::new("/tmp"));
            assert!(!may_paste(host.app(), &local));

            let folder = open_fixture(&mut host);
            host.app().browser().select(0, 0);
            while host.turn() {}
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('c'),
                    mods: ctrl(),
                },
            );
            while host.turn() {}

            assert!(has_files(host.app()));
            assert!(may_paste(host.app(), &Location::local(folder.path())));
            assert!(!may_paste(host.app(), &trash_root));
            assert!(!may_paste(host.app(), &trash_item));
            assert!(!may_paste(host.app(), &recent));
        },
    );
}

#[test]
fn copy_and_cut_marks_track_partial_and_full_transfer_consumption() {
    hosted(
        MODULE,
        "copy_and_cut_marks_track_partial_and_full_transfer_consumption",
        |mut host| {
            let (_folder, alpha_loc, beta_loc) = open_two_files(&mut host);
            let alpha_id = entry_id(host.app(), "alpha file.txt");
            let beta_id = entry_id(host.app(), "beta.txt");

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_id)), tx), Outcome::Ran);
            });
            assert!(marks(host.app(), alpha_id).copied);
            assert!(!marks(host.app(), alpha_id).cut);

            host.runtime().update(|app, _| {
                app.clipboard
                    .write_files(&[alpha_loc.clone(), beta_loc.clone()], true);
                app.clipboard
                    .set_marks(Vec::new(), vec![alpha_loc.clone(), beta_loc.clone()]);
            });
            assert!(marks(host.app(), alpha_id).cut);
            assert!(marks(host.app(), beta_id).cut);
            assert!(is_cut_match(
                host.app(),
                &[beta_loc.clone(), alpha_loc.clone()]
            ));

            let unrelated = Location::local("/fixture/unrelated");
            host.runtime()
                .update(move |app, _| complete_cut_transfer(app, std::slice::from_ref(&unrelated)));
            assert!(marks(host.app(), alpha_id).cut);
            assert!(marks(host.app(), beta_id).cut);
            assert!(has_files(host.app()));

            let moved_alpha = alpha_loc.clone();
            host.runtime().update(move |app, _| {
                complete_cut_transfer(app, std::slice::from_ref(&moved_alpha))
            });
            assert!(!marks(host.app(), alpha_id).cut);
            assert!(marks(host.app(), beta_id).cut);
            assert!(has_files(host.app()));

            let moved_beta = Location::uri(
                gio::File::for_path(beta_loc.native_path().expect("native beta"))
                    .uri()
                    .to_string(),
            );
            host.runtime().update(move |app, _| {
                complete_cut_transfer(app, std::slice::from_ref(&moved_beta))
            });
            assert!(!marks(host.app(), beta_id).cut);
            assert!(!has_files(host.app()));
        },
    );
}

#[test]
fn cut_matches_gio_equivalent_representations() {
    let native = Location::local("/fixture/first");
    let uri = Location::uri("file:///fixture/first");

    assert!(same_locations(
        std::slice::from_ref(&native),
        std::slice::from_ref(&uri)
    ));
    assert!(!same_locations(
        std::slice::from_ref(&native),
        std::slice::from_ref(&Location::uri("file:///fixture/other"))
    ));
    assert!(same_locations(
        &[native.clone(), uri.clone()],
        &[uri.clone(), native.clone()]
    ));
    assert!(!same_locations(
        &[native, uri.clone()],
        &[uri, Location::local("/fixture/second")]
    ));
}

#[test]
fn completed_moves_match_gio_equivalent_and_partial_cut_entries() {
    let mut single = vec![Location::local("/fixture/first")];
    retain_untransferred(
        &mut single,
        &LocationSet::new(&[Location::uri("file:///fixture/first")]),
    );
    assert!(single.is_empty());

    let first = Location::local("/fixture/first");
    let second = Location::local("/fixture/second");
    let third = Location::local("/fixture/third");
    let mut cut = vec![first.clone(), second.clone(), third.clone()];
    retain_untransferred(&mut cut, &LocationSet::new(&[first, third]));
    assert_eq!(cut, vec![second]);
}

#[test]
fn large_cut_lists_reconcile_without_pairwise_comparison() {
    let cut: Vec<_> = (0..20_000)
        .map(|index| Location::local(format!("/fixture/large/{index:05}.png")))
        .collect();
    let mut pasted: Vec<_> = cut
        .iter()
        .rev()
        .map(|location| {
            let path = location.native_path().expect("native fixture");
            Location::uri(gio::File::for_path(path).uri().to_string())
        })
        .collect();
    let moved: Vec<_> = pasted.iter().step_by(2).cloned().collect();
    let mut remaining = cut.clone();

    let started = std::time::Instant::now();
    assert!(same_locations(&pasted, &cut));
    retain_untransferred(&mut remaining, &LocationSet::new(&moved));
    pasted[0] = Location::uri("file:///fixture/large/other.png");
    assert!(!same_locations(&pasted, &cut));
    let elapsed = started.elapsed();

    let expected: Vec<_> = cut.iter().step_by(2).cloned().collect();
    assert_eq!(remaining, expected);
    assert!(
        elapsed < Duration::from_secs(20),
        "reconciling took {elapsed:?}"
    );
}

#[test]
fn copy_path_and_copy_name_write_text_and_clear_file_marks() {
    hosted(
        MODULE,
        "copy_path_and_copy_name_write_text_and_clear_file_marks",
        |mut host| {
            let (folder, alpha_loc, _) = open_two_files(&mut host);
            let alpha_id = entry_id(host.app(), "alpha file.txt");

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_id)), tx), Outcome::Ran);
                assert_eq!(
                    run(app, "copy-path", On::Row((0, alpha_id)), tx),
                    Outcome::Ran
                );
            });
            let expected = paths::copy_path_text(&alpha_loc, false);
            assert_eq!(fallback_text(host.app()), Some(expected.as_str()));
            assert!(!has_files(host.app()));
            assert!(!marks(host.app(), alpha_id).copied);

            host.runtime().update(|app, tx| {
                assert_eq!(
                    run(app, "copy-name", On::Row((0, alpha_id)), tx),
                    Outcome::Ran
                );
            });
            assert_eq!(fallback_text(host.app()), Some("alpha file.txt"));

            let folder_loc = Location::local(folder.path());
            let target = folder_loc.clone();
            host.runtime().update(move |app, tx| {
                assert_eq!(run(app, "copy-path", On::Place(target), tx), Outcome::Ran);
            });
            let expected_dir = paths::copy_path_text(&folder_loc, true);
            assert_eq!(fallback_text(host.app()), Some(expected_dir.as_str()));
        },
    );
}

fn type_filter(host: &mut Offscreen, query: &str) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text("f".to_owned()),
            mods: ctrl(),
        },
    );
    for ch in query.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
}

#[test]
fn copy_path_key_stops_on_filter_results_and_empty_results_never_copy_hidden_selection() {
    hosted(
        MODULE,
        "copy_path_key_stops_on_filter_results_and_empty_results_never_copy_hidden_selection",
        |mut host| {
            let (_folder, _, _) = open_two_files(&mut host);
            host.app().browser().select(0, 0);
            while host.turn() {}
            let beta_id = entry_id(host.app(), "beta.txt");

            type_filter(&mut host, "zzz");
            let empty_results = |h: &Offscreen| {
                crate::filter::status(h.app()).as_deref() == Some("No matching files")
            };
            assert!(host.run_until(PATIENCE, empty_results));
            host.runtime().update(|_, tx| {
                tx.focus("columns-0", true);
            });
            while host.turn() {}

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("y".to_owned()),
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert_eq!(fallback_text(host.app()), None);

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "copy-path", On::Focus, tx), Outcome::Declined);
            });
            assert_eq!(fallback_text(host.app()), None);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            type_filter(&mut host, "beta");
            let one_hit = |h: &Offscreen| crate::filter::targets::at(h.app(), 0, beta_id).is_some();
            assert!(host.run_until(PATIENCE, one_hit));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Down,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("y".to_owned()),
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert_eq!(fallback_text(host.app()), None);
        },
    );
}

#[test]
fn offered_clipboard_reads_update_file_availability_and_ignore_stale_revisions() {
    hosted(
        MODULE,
        "offered_clipboard_reads_update_file_availability_and_ignore_stale_revisions",
        |mut host| {
            let (_folder, _, _) = open_two_files(&mut host);
            let alpha_id = entry_id(host.app(), "alpha file.txt");

            host.runtime().update(move |app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_id)), tx), Outcome::Ran);
            });
            assert!(has_files(host.app()));
            assert!(marks(host.app(), alpha_id).copied);

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["text/uri-list".to_owned()],
                    },
                    tx,
                );
            });
            let stale_rev = host.app().clipboard.probe.read_revision;
            assert!(!has_files(host.app()));
            assert!(!marks(host.app(), alpha_id).copied);

            host.runtime().state.clipboard.write_text("newer text");
            host.runtime()
                .state
                .clipboard
                .apply_offered_read(stale_rev, true);
            assert!(
                !has_files(host.app()),
                "stale external file read must not override a newer text clipboard"
            );

            let before = offer_serial(host.app());
            assert!(!settled_since(host.app(), before));
            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["x-special/gnome-copied-files".to_owned()],
                    },
                    tx,
                );
            });
            let live_rev = host.app().clipboard.probe.read_revision;
            host.runtime().state.clipboard.probe.pending_read = Some(live_rev);
            assert!(
                !settled_since(host.app(), before),
                "an in-flight file offer read keeps settled_since false until resolved"
            );
            host.runtime()
                .state
                .clipboard
                .apply_offered_read(live_rev, true);
            assert!(settled_since(host.app(), before));
            assert!(has_files(host.app()));

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Emptied {
                        selection: Selection::Clipboard,
                    },
                    tx,
                );
            });
            assert!(!has_files(host.app()));
        },
    );
}

#[test]
fn offered_file_probes_coalesce_while_in_flight_and_accept_too_large_lists() {
    hosted(
        MODULE,
        "offered_file_probes_coalesce_while_in_flight_and_accept_too_large_lists",
        |mut host| {
            let before = offer_serial(host.app());
            let first_rev = host.runtime().state.clipboard.bump_revision();
            host.runtime().state.clipboard.probe.pending_read = Some(first_rev);

            // A newer file offer while a probe is in flight coalesces behind it instead of stacking reads.
            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["text/uri-list".to_owned()],
                    },
                    tx,
                );
            });
            let second_rev = host.app().clipboard.probe.read_revision;
            assert_eq!(host.app().clipboard.probe.pending_read, Some(first_rev));
            assert!(host.app().clipboard.probe.needs_probe);
            assert!(!settled_since(host.app(), before));

            // Finishing the stale probe clears pending_read and advances to the latest revision.
            host.runtime().update(|app, _| {
                probe::finish(app, first_rev, Err(ReadError::Gone));
            });
            assert!(!host.app().clipboard.probe.needs_probe);
            assert!(settled_since(host.app(), before));

            // A file list exceeding the bounded probe limit still marks files as available.
            host.runtime().update(|app, _| {
                app.clipboard.probe.pending_read = Some(second_rev);
                probe::finish(app, second_rev, Err(ReadError::TooLarge));
            });
            assert!(has_files(host.app()));
            assert!(settled_since(host.app(), before));
        },
    );
}

#[test]
fn sibling_holding_and_lost_invalidate_inflight_external_probes() {
    hosted(
        MODULE,
        "sibling_holding_and_lost_invalidate_inflight_external_probes",
        |mut host| {
            let events = [
                Change::Holding {
                    selection: Selection::Clipboard,
                    copy: CopyId::from_raw(42),
                },
                Change::Lost {
                    selection: Selection::Clipboard,
                    copy: CopyId::from_raw(99),
                    why: Lost::Cleared,
                },
            ];
            for event in events {
                host.runtime().update(|app, tx| {
                    changed(
                        app,
                        &Change::Offered {
                            selection: Selection::Clipboard,
                            mimes: vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()],
                        },
                        tx,
                    );
                });
                let stale_rev = host.app().clipboard.probe.read_revision;
                host.runtime().state.clipboard.probe.pending_read = Some(stale_rev);
                host.runtime().state.clipboard.probe.needs_probe = true;

                host.runtime().update(|app, tx| changed(app, &event, tx));
                assert_ne!(host.app().clipboard.probe.read_revision, stale_rev);
                assert!(!host.app().clipboard.probe.needs_probe);

                host.runtime().update(move |app, _| {
                    probe::finish(
                        app,
                        stale_rev,
                        Ok(Data {
                            mime: URI_LIST.to_owned(),
                            bytes: b"file:///tmp/stale.txt\n".to_vec(),
                        }),
                    );
                });
                assert!(!has_files(host.app()));
                assert_eq!(host.app().clipboard.probe.pending_read, None);
            }
        },
    );
}

#[test]
fn gnome_copied_files_error_or_empty_falls_back_to_uri_list_once() {
    let cases = [
        (Err(ReadError::TimedOut), true, ProbeDecision::RetryUriList),
        (Err(ReadError::TimedOut), false, ProbeDecision::Apply(false)),
        (
            Ok(Data {
                mime: GNOME_COPIED_FILES.to_owned(),
                bytes: Vec::new(),
            }),
            true,
            ProbeDecision::RetryUriList,
        ),
        (
            Ok(Data {
                mime: URI_LIST.to_owned(),
                bytes: Vec::new(),
            }),
            true,
            ProbeDecision::Apply(false),
        ),
    ];
    for (result, can_fallback, expected) in cases {
        assert_eq!(probe::decide(result, can_fallback), expected);
    }

    hosted(
        MODULE,
        "gnome_copied_files_error_or_empty_falls_back_to_uri_list_once",
        |mut host| {
            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()],
                    },
                    tx,
                );
            });
            let rev = host.app().clipboard.probe.read_revision;
            assert!(host.app().clipboard.probe.uri_list_fallback);

            // A read error on GNOME_COPIED_FILES consumes the fallback attempt to try URI_LIST.
            host.runtime().update(move |app, _| {
                app.clipboard.probe.pending_read = Some(rev);
                probe::finish(app, rev, Err(ReadError::Platform("target refused".into())));
            });
            assert!(!host.app().clipboard.probe.uri_list_fallback);
            assert!(!has_files(host.app()));

            // When the URI_LIST fallback succeeds, files become available.
            host.runtime().update(move |app, _| {
                app.clipboard.probe.pending_read = Some(rev);
                probe::finish(
                    app,
                    rev,
                    Ok(Data {
                        mime: URI_LIST.to_owned(),
                        bytes: b"file:///tmp/recovered.txt\n".to_vec(),
                    }),
                );
            });
            assert!(has_files(host.app()));
        },
    );
}

#[test]
fn offered_image_enables_paste_only_for_native_pasteable_locations() {
    hosted(
        MODULE,
        "offered_image_enables_paste_only_for_native_pasteable_locations",
        |mut host| {
            let local = Location::local(Path::new("/tmp"));
            let remote = Location::uri("sftp://host/share");
            let trash = Location::uri("trash:///");
            let recent = Location::uri("recent:///");

            assert!(!has_image(host.app()));
            assert!(!may_paste(host.app(), &local));

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["image/png".to_owned()],
                    },
                    tx,
                );
            });
            assert!(has_image(host.app()));
            assert!(!has_files(host.app()));
            assert!(may_paste(host.app(), &local));
            assert!(!may_paste(host.app(), &remote));
            assert!(!may_paste(host.app(), &trash));
            assert!(!may_paste(host.app(), &recent));

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["text/plain".to_owned()],
                    },
                    tx,
                );
            });
            assert!(!has_image(host.app()));
            assert!(!may_paste(host.app(), &local));

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["image/webp".to_owned()],
                    },
                    tx,
                );
            });
            assert!(has_image(host.app()));

            host.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Emptied {
                        selection: Selection::Clipboard,
                    },
                    tx,
                );
            });
            assert!(!has_image(host.app()));
        },
    );
}

#[test]
fn cut_pasted_in_another_window_clears_and_updates_source_window_cut_offer() {
    hosted(
        MODULE,
        "cut_pasted_in_another_window_clears_and_updates_source_window_cut_offer",
        |mut first| {
            let (_folder, alpha_loc, beta_loc) = open_two_files(&mut first);
            let alpha_id = entry_id(first.app(), "alpha file.txt");
            let beta_id = entry_id(first.app(), "beta.txt");
            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));

            first.runtime().update(|app, _| {
                assert!(
                    app.clipboard
                        .write_files(&[alpha_loc.clone(), beta_loc.clone()], true)
                );
                app.clipboard
                    .set_marks(Vec::new(), vec![alpha_loc.clone(), beta_loc.clone()]);
            });
            assert!(has_files(first.app()));
            assert!(marks(first.app(), alpha_id).cut);
            assert!(marks(first.app(), beta_id).cut);

            // Window B moves alpha: Window A updates its cut marks & offer to keep only beta.
            let moved_alpha = alpha_loc.clone();
            second.runtime().update(move |app, _| {
                complete_cut_transfer(app, std::slice::from_ref(&moved_alpha));
            });
            while first.turn() {}
            assert!(!marks(first.app(), alpha_id).cut);
            assert!(marks(first.app(), beta_id).cut);
            assert!(has_files(first.app()));
            assert!(is_cut_match(first.app(), std::slice::from_ref(&beta_loc)));

            // Window B moves beta: Window A clears its cut mark and its cut offer completely.
            let moved_beta = beta_loc.clone();
            second.runtime().update(move |app, _| {
                complete_cut_transfer(app, std::slice::from_ref(&moved_beta));
            });
            while first.turn() {}
            assert!(!marks(first.app(), beta_id).cut);
            assert!(!has_files(first.app()));

            // A sibling window notified that another window's copy was cleared also clears has_files.
            second.runtime().update(|app, tx| {
                app.clipboard.has_files = true;
                changed(
                    app,
                    &Change::Lost {
                        selection: Selection::Clipboard,
                        copy: CopyId::from_raw(99),
                        why: Lost::Cleared,
                    },
                    tx,
                );
            });
            assert!(!has_files(second.app()));
        },
    );
}

fn open_folder_with_count(host: &mut Offscreen, path: &Path, expected: usize) {
    host.app().open(Location::local(path));
    let listed = move |h: &Offscreen| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == expected)
    };
    assert!(host.run_until(PATIENCE, listed));
    while host.turn() {}
}

#[test]
fn copy_cut_marks_search_results_and_unyank_share_across_windows() {
    hosted(
        MODULE,
        "copy_cut_marks_search_results_and_unyank_share_across_windows",
        |mut first| {
            let (folder, alpha_loc, beta_loc) = open_two_files(&mut first);
            let alpha_a = entry_id(first.app(), "alpha file.txt");

            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            open_folder_with_count(&mut second, folder.path(), 2);
            let alpha_b = entry_id(second.app(), "alpha file.txt");
            let beta_b = entry_id(second.app(), "beta.txt");

            // Copy in Window A propagates copy marks to Window B and its Ctrl+F search results.
            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            while second.turn() {}
            assert!(marks(second.app(), alpha_b).copied);
            assert!(!marks(second.app(), alpha_b).cut);
            assert!(!marks(second.app(), beta_b).copied);

            type_filter(&mut second, "alpha");
            let hit_shown =
                |h: &Offscreen| crate::filter::targets::at(h.app(), 0, alpha_b).is_some();
            assert!(second.run_until(PATIENCE, hit_shown));
            while second.turn() {}
            assert!(crate::columns::row_marks(second.app(), 0, alpha_b).copied);
            assert!(crate::single::result_marks(second.app(), alpha_b).copied);

            // A window opened after the copy immediately reflects the active shared marks.
            let mut third = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            open_folder_with_count(&mut third, folder.path(), 2);
            let alpha_c = entry_id(third.app(), "alpha file.txt");
            assert!(marks(third.app(), alpha_c).copied);
            assert!(!marks(third.app(), alpha_c).cut);

            // Cut in Window A switches marks to cut in all windows, search results, and is_cut_match.
            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "cut", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            while second.turn() {}
            while third.turn() {}
            assert!(marks(second.app(), alpha_b).cut);
            assert!(!marks(second.app(), alpha_b).copied);
            assert!(crate::columns::row_marks(second.app(), 0, alpha_b).cut);
            assert!(crate::single::result_marks(second.app(), alpha_b).cut);
            assert!(marks(third.app(), alpha_c).cut);
            assert!(is_cut_match(second.app(), std::slice::from_ref(&alpha_loc)));
            assert!(!is_cut_match(second.app(), std::slice::from_ref(&beta_loc)));

            // Unyank in Window B clears marks and the shared file offer in every window.
            second.runtime().update(|app, _| unyank(app));
            while first.turn() {}
            while third.turn() {}
            assert!(!marks(first.app(), alpha_a).cut);
            assert!(!marks(second.app(), alpha_b).cut);
            assert!(!marks(third.app(), alpha_c).cut);
            assert!(!crate::columns::row_marks(second.app(), 0, alpha_b).cut);
            assert!(!crate::single::result_marks(second.app(), alpha_b).cut);
            assert!(!has_files(first.app()));
            assert!(!has_files(second.app()));
            assert!(!has_files(third.app()));
            assert!(!is_cut_match(first.app(), std::slice::from_ref(&alpha_loc)));
            assert!(!is_cut_match(
                second.app(),
                std::slice::from_ref(&alpha_loc)
            ));
        },
    );
}

#[test]
fn cut_in_closed_window_still_moves_and_clears_marks_when_pasted_in_sibling() {
    hosted(
        MODULE,
        "cut_in_closed_window_still_moves_and_clears_marks_when_pasted_in_sibling",
        |mut first| {
            let (folder, alpha_loc, _) = open_two_files(&mut first);
            let dest = folder.path().join("dest");
            std::fs::create_dir(&dest).expect("dest dir");
            let alpha_path = alpha_loc.native_path().expect("alpha path").to_path_buf();
            let moved_path = dest.join("alpha file.txt");

            let alpha_a = entry_id(first.app(), "alpha file.txt");
            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            open_folder_with_count(&mut second, folder.path(), 3);
            let alpha_b = entry_id(second.app(), "alpha file.txt");

            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "cut", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            while second.turn() {}
            assert!(marks(second.app(), alpha_b).cut);
            assert!(is_cut_match(second.app(), std::slice::from_ref(&alpha_loc)));
            assert!(has_files(second.app()));

            // Closing the originating window preserves the cut offer and marks for Window B.
            drop(first);
            assert!(marks(second.app(), alpha_b).cut);
            assert!(is_cut_match(second.app(), std::slice::from_ref(&alpha_loc)));
            assert!(has_files(second.app()));

            let dest_loc = Location::local(&dest);
            second.runtime().update(move |app, tx| {
                assert_eq!(run(app, "paste", On::Place(dest_loc), tx), Outcome::Ran);
            });
            assert!(second.run_until(PATIENCE, |_| moved_path.exists() && !alpha_path.exists()));
            assert!(second.run_until(PATIENCE, |h| {
                !marks(h.app(), alpha_b).cut && !has_files(h.app())
            }));
            assert!(!is_cut_match(
                second.app(),
                std::slice::from_ref(&alpha_loc)
            ));
        },
    );
}

#[test]
fn sibling_text_write_and_clipboard_loss_clear_shared_marks_without_clobbering_newer_copy() {
    hosted(
        MODULE,
        "sibling_text_write_and_clipboard_loss_clear_shared_marks_without_clobbering_newer_copy",
        |mut first| {
            let (folder, alpha_loc, beta_loc) = open_two_files(&mut first);
            let alpha_a = entry_id(first.app(), "alpha file.txt");
            let beta_a = entry_id(first.app(), "beta.txt");

            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            open_folder_with_count(&mut second, folder.path(), 2);
            let alpha_b = entry_id(second.app(), "alpha file.txt");
            let beta_b = entry_id(second.app(), "beta.txt");

            // Text copy in Window B clears file cut marks in Window A.
            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "cut", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            while second.turn() {}
            assert!(marks(second.app(), alpha_b).cut);

            second.runtime().update(move |app, tx| {
                assert_eq!(
                    run(app, "copy-path", On::Row((0, beta_b)), tx),
                    Outcome::Ran
                );
            });
            while first.turn() {}
            assert!(!marks(first.app(), alpha_a).cut);
            assert!(!has_files(first.app()));

            // External clipboard offer in Window A clears shared copy marks in Window B.
            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            while second.turn() {}
            assert!(marks(second.app(), alpha_b).copied);

            first.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["text/plain".to_owned()],
                    },
                    tx,
                );
            });
            while second.turn() {}
            assert!(!marks(first.app(), alpha_a).copied);
            assert!(!marks(second.app(), alpha_b).copied);

            // Losing a replaced older CopyId in Window A must not wipe Window B's newer copy marks.
            let old_copy = CopyId::from_raw(10);
            let new_copy = CopyId::from_raw(11);
            let alpha_copy = alpha_loc.clone();
            first.runtime().update(move |app, _| {
                app.clipboard.owned = Some(old_copy);
                app.clipboard.set_marks(vec![alpha_copy], Vec::new());
            });
            while second.turn() {}
            assert!(marks(second.app(), alpha_b).copied);

            let beta_copy = beta_loc.clone();
            second.runtime().update(move |app, _| {
                app.clipboard.owned = Some(new_copy);
                app.clipboard.set_marks(vec![beta_copy], Vec::new());
            });
            while first.turn() {}
            assert!(marks(first.app(), beta_a).copied);

            first.runtime().update(move |app, tx| {
                changed(
                    app,
                    &Change::Lost {
                        selection: Selection::Clipboard,
                        copy: old_copy,
                        why: Lost::Replaced,
                    },
                    tx,
                );
            });
            while second.turn() {}
            assert!(marks(first.app(), beta_a).copied);
            assert!(marks(second.app(), beta_b).copied);

            // Losing the active CopyId clears shared marks in every window even when heard on a non-owner.
            first.runtime().update(move |app, tx| {
                changed(
                    app,
                    &Change::Lost {
                        selection: Selection::Clipboard,
                        copy: new_copy,
                        why: Lost::Taken,
                    },
                    tx,
                );
            });
            while second.turn() {}
            assert!(!marks(first.app(), beta_a).copied);
            assert!(!marks(second.app(), beta_b).copied);
        },
    );
}

#[test]
fn closing_last_window_resets_shared_marks_for_next_window() {
    hosted(
        MODULE,
        "closing_last_window_resets_shared_marks_for_next_window",
        |mut first| {
            let ui = first.ui();
            let settings = shell::share_settings(first.app());
            let (folder, _, _) = open_two_files(&mut first);
            let alpha_a = entry_id(first.app(), "alpha file.txt");

            first.runtime().update(move |app, tx| {
                assert_eq!(run(app, "copy", On::Row((0, alpha_a)), tx), Outcome::Ran);
            });
            assert!(marks(first.app(), alpha_a).copied);
            assert!(has_files(first.app()));

            drop(first);

            let mut next = Offscreen::new(ui, settings);
            open_folder_with_count(&mut next, folder.path(), 2);
            let alpha_next = entry_id(next.app(), "alpha file.txt");
            assert!(!marks(next.app(), alpha_next).copied);
            assert!(!marks(next.app(), alpha_next).cut);
            assert!(!has_files(next.app()));
        },
    );
}

#[test]
fn stale_offered_and_emptied_events_preserve_active_and_pending_shared_offers() {
    hosted(
        MODULE,
        "stale_offered_and_emptied_events_preserve_active_and_pending_shared_offers",
        |mut first| {
            let (folder, alpha_loc, beta_loc) = open_two_files(&mut first);
            let alpha_a = entry_id(first.app(), "alpha file.txt");
            let beta_a = entry_id(first.app(), "beta.txt");

            let mut second = Offscreen::new(first.ui(), shell::share_settings(first.app()));
            open_folder_with_count(&mut second, folder.path(), 2);
            let alpha_b = entry_id(second.app(), "alpha file.txt");
            let beta_b = entry_id(second.app(), "beta.txt");

            // Case 1: Window A holds an active shared file copy; a stale Change::Offered must not
            // clear owned/marks/has_files or start an external probe on either window.
            let held_copy = CopyId::from_raw(20);
            peers::set_mock_hub(
                Some(Offered {
                    mimes: vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()],
                    ours: Some(held_copy),
                }),
                [(held_copy, CopyState::Holding)],
            );
            let alpha_copy = alpha_loc.clone();
            first.runtime().update(move |app, _| {
                app.clipboard.owned = Some(held_copy);
                app.clipboard.has_files = true;
                app.clipboard.set_marks(vec![alpha_copy], Vec::new());
            });
            while second.turn() {}
            second.runtime().update(move |app, tx| {
                changed(
                    app,
                    &Change::Holding {
                        selection: Selection::Clipboard,
                        copy: held_copy,
                    },
                    tx,
                );
            });
            assert!(has_files(second.app()));
            assert!(marks(second.app(), alpha_b).copied);

            let stale_offered = Change::Offered {
                selection: Selection::Clipboard,
                mimes: vec![URI_LIST.to_owned(), "image/png".to_owned()],
            };
            let first_serial = offer_serial(first.app());
            let second_serial = offer_serial(second.app());
            first
                .runtime()
                .update(|app, tx| changed(app, &stale_offered, tx));
            second
                .runtime()
                .update(|app, tx| changed(app, &stale_offered, tx));
            while first.turn() {}
            while second.turn() {}

            assert_eq!(first.app().clipboard.owned, Some(held_copy));
            assert!(has_files(first.app()));
            assert!(!has_image(first.app()));
            assert!(marks(first.app(), alpha_a).copied);
            assert_eq!(offer_serial(first.app()), first_serial);
            assert_eq!(first.app().clipboard.probe.pending_read, None);

            assert!(has_files(second.app()));
            assert!(!has_image(second.app()));
            assert!(marks(second.app(), alpha_b).copied);
            assert_eq!(offer_serial(second.app()), second_serial);
            assert_eq!(second.app().clipboard.probe.pending_read, None);

            // Once an external client actually owns the selection, Change::Offered clears marks.
            peers::set_mock_hub(
                Some(Offered {
                    mimes: vec!["image/png".to_owned()],
                    ours: None,
                }),
                [(held_copy, CopyState::Lost(Lost::Taken))],
            );
            first.runtime().update(|app, tx| {
                changed(
                    app,
                    &Change::Offered {
                        selection: Selection::Clipboard,
                        mimes: vec!["image/png".to_owned()],
                    },
                    tx,
                );
            });
            while second.turn() {}
            assert_eq!(first.app().clipboard.owned, None);
            assert!(!has_files(first.app()));
            assert!(has_image(first.app()));
            assert!(!marks(first.app(), alpha_a).copied);
            assert!(!marks(second.app(), alpha_b).copied);

            // Case 2: Window B starts a new cut offer (Pending, offered == None) before Window A
            // drains an earlier Change::Emptied; the stale Emptied must preserve the pending cut.
            let pending_copy = CopyId::from_raw(21);
            peers::set_mock_hub(None, [(pending_copy, CopyState::Pending)]);
            let beta_cut = beta_loc.clone();
            second.runtime().update(move |app, _| {
                app.clipboard.owned = Some(pending_copy);
                app.clipboard.has_files = true;
                app.clipboard.has_image = false;
                app.clipboard.set_marks(Vec::new(), vec![beta_cut]);
            });
            while first.turn() {}
            assert!(marks(first.app(), beta_a).cut);
            assert!(marks(second.app(), beta_b).cut);
            assert!(is_cut_match(first.app(), std::slice::from_ref(&beta_loc)));

            let stale_emptied = Change::Emptied {
                selection: Selection::Clipboard,
            };
            let first_serial = offer_serial(first.app());
            first
                .runtime()
                .update(|app, tx| changed(app, &stale_emptied, tx));
            second
                .runtime()
                .update(|app, tx| changed(app, &stale_emptied, tx));
            while first.turn() {}
            while second.turn() {}

            assert_eq!(second.app().clipboard.owned, Some(pending_copy));
            assert!(has_files(second.app()));
            assert!(marks(first.app(), beta_a).cut);
            assert!(marks(second.app(), beta_b).cut);
            assert!(is_cut_match(first.app(), std::slice::from_ref(&beta_loc)));
            assert_eq!(offer_serial(first.app()), first_serial);

            // Once the copy is actually lost, Change::Emptied clears shared marks everywhere.
            peers::set_mock_hub(None, [(pending_copy, CopyState::Lost(Lost::Taken))]);
            first
                .runtime()
                .update(|app, tx| changed(app, &stale_emptied, tx));
            while second.turn() {}
            assert!(!marks(first.app(), beta_a).cut);
            assert!(!marks(second.app(), beta_b).cut);
            assert!(!is_cut_match(first.app(), std::slice::from_ref(&beta_loc)));
        },
    );
}
