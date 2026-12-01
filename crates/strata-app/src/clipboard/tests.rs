// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};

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
    test_support::{PATIENCE, hosted, send_key},
};

const MODULE: &str = "clipboard::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn open_count(host: &mut Offscreen, path: &Path, expected: usize) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == expected)
    }));
    while host.turn() {}
}

fn open_two_files(host: &mut Offscreen) -> (tempfile::TempDir, Location, Location) {
    let folder = tempfile::tempdir().expect("tempdir");
    let (alpha, beta) = (
        folder.path().join("alpha file.txt"),
        folder.path().join("beta.txt"),
    );
    std::fs::write(&alpha, "a\n").expect("a");
    std::fs::write(&beta, "b\n").expect("b");
    open_count(host, folder.path(), 2);
    (folder, Location::local(&alpha), Location::local(&beta))
}

fn entry_id(app: &App, name: &str) -> EntryId {
    let n = app.browser().column_snapshot(0).expect("snap").count;
    let loc = app
        .browser()
        .with_entries(0, 0..n, |es| {
            es.iter()
                .find(|e| e.display_name == name)
                .map(|e| e.location.clone())
        })
        .flatten()
        .expect(name);
    app.clipboard.ids.of(&loc)
}

fn emit(host: &mut Offscreen, change: Change) {
    host.runtime()
        .update(move |app, tx| changed(app, &change, tx));
}

fn offered(mimes: &[&str]) -> Change {
    Change::Offered {
        selection: Selection::Clipboard,
        mimes: mimes.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn run_row(host: &mut Offscreen, cmd: &'static str, id: EntryId) {
    host.runtime()
        .update(move |app, tx| assert_eq!(run(app, cmd, On::Row((0, id)), tx), Outcome::Ran));
}

fn type_filter(host: &mut Offscreen, query: &str) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text("f".into()),
            mods: ctrl(),
        },
    );
    for ch in query.chars() {
        send_key(host, KeyEvent::from(Key::Text(ch.to_string())));
    }
}

#[test]
fn copy_path_text_and_location_reconciliation() {
    for (loc, is_dir, exp) in [
        (
            Location::local(r#"/tmp/$draft `v2` \final "notes""#),
            false,
            r#"/tmp/$draft `v2` \final "notes""#,
        ),
        (
            Location::local("/tmp/line\nbob's notes"),
            false,
            "/tmp/line\nbob's notes",
        ),
        (Location::local("/My Documents"), true, "/My Documents/"),
        (Location::local("/"), true, "/"),
        (
            Location::uri("smb://host/share/My%20Files"),
            true,
            "smb://host/share/My%20Files",
        ),
    ] {
        assert_eq!(paths::copy_path_text(&loc, is_dir), exp);
    }

    let raw = Path::new(OsStr::from_bytes(b"/tmp/My Documents/bad\xff"));
    for is_dir in [false, true] {
        let copied = paths::copy_path_text(&Location::local(raw), is_dir);
        assert!(
            copied.ends_with('/') == is_dir
                && gio::File::for_uri(&copied).path().as_deref() == Some(raw)
        );
    }

    assert!(
        !paths::can_remove(&Location::uri("trash:///"))
            && paths::can_remove(&Location::uri("trash:///note.txt"))
            && !paths::can_remove(&Location::uri("trash:///folder/note.txt"))
    );

    let (native, uri) = (
        Location::local("/fixture/first"),
        Location::uri("file:///fixture/first"),
    );
    assert!(same_locations(
        std::slice::from_ref(&native),
        std::slice::from_ref(&uri)
    ));
    assert!(!same_locations(
        std::slice::from_ref(&native),
        &[Location::uri("file:///fixture/other")]
    ));
    let (a, b, c) = (
        Location::local("/f/1"),
        Location::local("/f/2"),
        Location::local("/f/3"),
    );
    let mut cut = vec![a.clone(), b.clone(), c.clone()];
    retain_untransferred(&mut cut, &LocationSet::new(&[a, c]));
    assert_eq!(cut, vec![b]);

    assert_eq!(
        probe::decide(Err(ReadError::TimedOut), true),
        ProbeDecision::RetryUriList
    );
    assert_eq!(
        probe::decide(Err(ReadError::TimedOut), false),
        ProbeDecision::Apply(false)
    );
}

#[test]
fn single_window_marks_probes_text_commands_and_image_offers() {
    hosted(
        MODULE,
        "single_window_marks_probes_text_commands_and_image_offers",
        run_single_window,
    );
}

fn run_single_window(mut host: Offscreen) {
    let local = Location::local(Path::new("/tmp"));
    assert!(!may_paste(host.app(), &local));

    let (folder, alpha_loc, beta_loc) = open_two_files(&mut host);
    let alpha_id = entry_id(host.app(), "alpha file.txt");
    let beta_id = entry_id(host.app(), "beta.txt");

    // 1. Copy marks, paste guards, partial/GIO-equivalent cut consumption.
    run_row(&mut host, "copy", alpha_id);
    assert!(
        has_files(host.app())
            && marks(host.app(), alpha_id).copied
            && !marks(host.app(), alpha_id).cut
    );
    assert!(may_paste(host.app(), &Location::local(folder.path())));
    for blocked in ["trash:///", "trash:///note.txt", "recent:///"] {
        assert!(!may_paste(host.app(), &Location::uri(blocked)));
    }

    host.runtime().update(|app, _| {
        app.clipboard
            .write_files(&[alpha_loc.clone(), beta_loc.clone()], true);
        app.clipboard
            .set_marks(Vec::new(), vec![alpha_loc.clone(), beta_loc.clone()]);
    });
    assert!(
        marks(host.app(), alpha_id).cut
            && is_cut_match(host.app(), &[beta_loc.clone(), alpha_loc.clone()])
    );
    let ma = alpha_loc.clone();
    host.runtime()
        .update(move |app, _| complete_cut_transfer(app, &[ma]));
    assert!(
        !marks(host.app(), alpha_id).cut && marks(host.app(), beta_id).cut && has_files(host.app())
    );
    let mb = Location::uri(
        gio::File::for_path(beta_loc.native_path().expect("beta"))
            .uri()
            .to_string(),
    );
    host.runtime()
        .update(move |app, _| complete_cut_transfer(app, &[mb]));
    assert!(!marks(host.app(), beta_id).cut && !has_files(host.app()));

    // 2. Empty filter stops `y` and `copy-path` on hidden selection; text commands clear file marks.
    host.app().browser().select(0, 0);
    while host.turn() {}
    type_filter(&mut host, "zzz");
    assert!(
        host.run_until(PATIENCE, |h| crate::filter::status(h.app()).as_deref()
            == Some("No matching files"))
    );
    host.runtime().update(|_, tx| tx.focus("columns-0", true));
    while host.turn() {}
    send_key(&mut host, KeyEvent::from(Key::Text("y".into())));
    while host.turn() {}
    assert_eq!(fallback_text(host.app()), None);
    host.runtime()
        .update(|app, tx| assert_eq!(run(app, "copy-path", On::Focus, tx), Outcome::Declined));
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}

    run_row(&mut host, "copy", alpha_id);
    run_row(&mut host, "copy-path", alpha_id);
    assert_eq!(
        fallback_text(host.app()),
        Some(paths::copy_path_text(&alpha_loc, false).as_str())
    );
    assert!(!has_files(host.app()) && !marks(host.app(), alpha_id).copied);

    // 3. External probes: stale rev ignored, settled_since, coalescing + TooLarge, Lost invalidation, URI_LIST fallback, image offers.
    run_row(&mut host, "copy", alpha_id);
    emit(&mut host, offered(&[URI_LIST]));
    let stale_rev = host.app().clipboard.probe.read_revision;
    assert!(!has_files(host.app()) && !marks(host.app(), alpha_id).copied);
    host.runtime().state.clipboard.write_text("newer");
    host.runtime()
        .state
        .clipboard
        .apply_offered_read(stale_rev, true);
    assert!(!has_files(host.app()));

    let before = offer_serial(host.app());
    let first_rev = host.runtime().state.clipboard.bump_revision();
    host.runtime().state.clipboard.probe.pending_read = Some(first_rev);
    emit(&mut host, offered(&[URI_LIST]));
    let second_rev = host.app().clipboard.probe.read_revision;
    assert!(host.app().clipboard.probe.needs_probe && !settled_since(host.app(), before));
    host.runtime()
        .update(|app, _| probe::finish(app, first_rev, Err(ReadError::Gone)));
    assert!(!host.app().clipboard.probe.needs_probe && settled_since(host.app(), before));
    host.runtime().update(move |app, _| {
        app.clipboard.probe.pending_read = Some(second_rev);
        probe::finish(app, second_rev, Err(ReadError::TooLarge));
    });
    assert!(has_files(host.app()));

    emit(&mut host, offered(&[GNOME_COPIED_FILES, URI_LIST]));
    let rev = host.app().clipboard.probe.read_revision;
    host.runtime().state.clipboard.probe.pending_read = Some(rev);
    host.runtime().state.clipboard.probe.needs_probe = true;
    emit(
        &mut host,
        Change::Lost {
            selection: Selection::Clipboard,
            copy: CopyId::from_raw(99),
            why: Lost::Cleared,
        },
    );
    assert!(
        host.app().clipboard.probe.read_revision != rev && !host.app().clipboard.probe.needs_probe
    );
    host.runtime().update(move |app, _| {
        probe::finish(
            app,
            rev,
            Ok(Data {
                mime: URI_LIST.into(),
                bytes: b"file:///tmp/s.txt\n".to_vec(),
            }),
        )
    });
    assert!(!has_files(host.app()) && host.app().clipboard.probe.pending_read.is_none());

    emit(&mut host, offered(&[GNOME_COPIED_FILES, URI_LIST]));
    let rev = host.app().clipboard.probe.read_revision;
    assert!(host.app().clipboard.probe.uri_list_fallback);
    host.runtime().update(move |app, _| {
        app.clipboard.probe.pending_read = Some(rev);
        probe::finish(app, rev, Err(ReadError::Platform("refused".into())));
    });
    assert!(!host.app().clipboard.probe.uri_list_fallback && !has_files(host.app()));
    host.runtime().update(move |app, _| {
        app.clipboard.probe.pending_read = Some(rev);
        probe::finish(
            app,
            rev,
            Ok(Data {
                mime: URI_LIST.into(),
                bytes: b"file:///tmp/ok.txt\n".to_vec(),
            }),
        );
    });
    assert!(has_files(host.app()));

    emit(&mut host, offered(&["image/png"]));
    assert!(has_image(host.app()) && !has_files(host.app()) && may_paste(host.app(), &local));
    for blocked in ["sftp://host/share", "trash:///", "recent:///"] {
        assert!(!may_paste(host.app(), &Location::uri(blocked)));
    }
    emit(
        &mut host,
        Change::Emptied {
            selection: Selection::Clipboard,
        },
    );
    assert!(!has_image(host.app()) && !may_paste(host.app(), &local));
}

#[test]
fn multi_window_marks_cut_consumption_window_close_and_stale_hub_events() {
    hosted(
        MODULE,
        "multi_window_marks_cut_consumption_window_close_and_stale_hub_events",
        run_multi_window,
    );
}

fn run_multi_window(mut first: Offscreen) {
    let ui = first.ui();
    let (folder, alpha_loc, beta_loc) = open_two_files(&mut first);
    let dest = folder.path().join("dest");
    std::fs::create_dir(&dest).expect("dest");
    open_count(&mut first, folder.path(), 3);
    let alpha_a = entry_id(first.app(), "alpha file.txt");
    let beta_a = entry_id(first.app(), "beta.txt");
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    open_count(&mut second, folder.path(), 3);
    let alpha_b = entry_id(second.app(), "alpha file.txt");
    let beta_b = entry_id(second.app(), "beta.txt");

    // 1. Copy/cut propagate across sibling & filtered views; unyank clears all.
    run_row(&mut first, "copy", alpha_a);
    while second.turn() {}
    assert!(marks(second.app(), alpha_b).copied && !marks(second.app(), beta_b).copied);
    type_filter(&mut second, "alpha");
    assert!(second.run_until(PATIENCE, |h| {
        crate::filter::targets::at(h.app(), 0, alpha_b).is_some()
    }));
    while second.turn() {}
    assert!(
        crate::columns::row_marks(second.app(), 0, alpha_b).copied
            && crate::single::result_marks(second.app(), alpha_b).copied
    );

    run_row(&mut first, "cut", alpha_a);
    while second.turn() {}
    assert!(
        marks(second.app(), alpha_b).cut
            && is_cut_match(second.app(), std::slice::from_ref(&alpha_loc))
    );
    second.runtime().update(|app, _| unyank(app));
    while first.turn() {}
    assert!(
        !marks(first.app(), alpha_a).cut
            && !marks(second.app(), alpha_b).cut
            && !has_files(first.app())
    );
    send_key(&mut second, KeyEvent::from(Key::Escape));
    while second.turn() {}

    // 2. Partial cut consumption & sibling copy-path clear originating marks; old CopyId loss doesn't clobber newer.
    first.runtime().update(|app, _| {
        assert!(
            app.clipboard
                .write_files(&[alpha_loc.clone(), beta_loc.clone()], true)
        );
        app.clipboard
            .set_marks(Vec::new(), vec![alpha_loc.clone(), beta_loc.clone()]);
    });
    let ma = alpha_loc.clone();
    second
        .runtime()
        .update(move |app, _| complete_cut_transfer(app, &[ma]));
    while first.turn() {}
    assert!(
        !marks(first.app(), alpha_a).cut
            && marks(first.app(), beta_a).cut
            && has_files(first.app())
    );

    run_row(&mut first, "cut", alpha_a);
    while second.turn() {}
    run_row(&mut second, "copy-path", beta_b);
    while first.turn() {}
    assert!(!marks(first.app(), alpha_a).cut && !has_files(first.app()));

    let (old_id, new_id) = (CopyId::from_raw(10), CopyId::from_raw(11));
    let (ac, bc) = (alpha_loc.clone(), beta_loc.clone());
    first.runtime().update(move |app, _| {
        app.clipboard.owned = Some(old_id);
        app.clipboard.set_marks(vec![ac], Vec::new());
    });
    second.runtime().update(move |app, _| {
        app.clipboard.owned = Some(new_id);
        app.clipboard.set_marks(vec![bc], Vec::new());
    });
    while first.turn() {}
    emit(
        &mut first,
        Change::Lost {
            selection: Selection::Clipboard,
            copy: old_id,
            why: Lost::Replaced,
        },
    );
    while second.turn() {}
    assert!(marks(first.app(), beta_a).copied && marks(second.app(), beta_b).copied);
    emit(
        &mut first,
        Change::Lost {
            selection: Selection::Clipboard,
            copy: new_id,
            why: Lost::Taken,
        },
    );
    while second.turn() {}
    assert!(!marks(first.app(), beta_a).copied && !marks(second.app(), beta_b).copied);

    // 3. Stale Offered preserves Holding shared offer; cut survives closing source window; closing last resets marks.
    let held_id = CopyId::from_raw(20);
    peers::set_mock_hub(
        Some(Offered {
            mimes: vec![GNOME_COPIED_FILES.into(), URI_LIST.into()],
            ours: Some(held_id),
        }),
        [(held_id, CopyState::Holding)],
    );
    let ac = alpha_loc.clone();
    first.runtime().update(move |app, _| {
        app.clipboard.owned = Some(held_id);
        app.clipboard.has_files = true;
        app.clipboard.set_marks(vec![ac], Vec::new());
    });
    while second.turn() {}
    emit(
        &mut second,
        Change::Holding {
            selection: Selection::Clipboard,
            copy: held_id,
        },
    );
    let s1 = offer_serial(first.app());
    emit(&mut first, offered(&[URI_LIST, "image/png"]));
    while second.turn() {}
    assert!(
        offer_serial(first.app()) == s1
            && has_files(first.app())
            && marks(second.app(), alpha_b).copied
    );

    peers::clear_all();
    run_row(&mut first, "cut", alpha_a);
    while second.turn() {}
    drop(first);
    assert!(marks(second.app(), alpha_b).cut && has_files(second.app()));
    let dest_loc = Location::local(&dest);
    second.runtime().update(move |app, tx| {
        assert_eq!(run(app, "paste", On::Place(dest_loc), tx), Outcome::Ran)
    });
    let alpha_path = alpha_loc.native_path().expect("alpha").to_path_buf();
    assert!(
        second.run_until(PATIENCE, |_| dest.join("alpha file.txt").exists()
            && !alpha_path.exists())
    );
    assert!(second.run_until(PATIENCE, |h| !marks(h.app(), alpha_b).cut
        && !has_files(h.app())));

    let settings = shell::share_settings(second.app());
    run_row(&mut second, "copy", beta_b);
    assert!(marks(second.app(), beta_b).copied);
    drop(second);

    let mut next = Offscreen::new(ui, settings);
    open_count(&mut next, folder.path(), 2);
    let beta_next = entry_id(next.app(), "beta.txt");
    assert!(!marks(next.app(), beta_next).copied && !has_files(next.app()));
}
