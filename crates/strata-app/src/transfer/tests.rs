// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::{
    dialog::Tone,
    progress_dock::{Op, OpId},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    adapters::TransferTargetCollision,
    services::{KeptCause, KeptItem, OperationRequestId, RenameCause, RenamedItem, TransferReport},
};
use strata_kit::icons::IconName;

use super::{
    ConflictFocus, begin_transfer,
    collisions::{TransferCollision, TransferPlan, transfer_conflict_text},
    dock, paste_destination, transfer_to_chosen,
};
use crate::{
    clipboard,
    commands::{On, Outcome, run},
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    removable::{
        RemovableDestination, clear_removable_for_test, offer_removable_destinations_for_test,
    },
    shell,
    slots::TabKey,
    test_support::{PATIENCE, hosted, hosted_after, send_key},
};

const MODULE: &str = "transfer::tests";

pub(super) fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

pub(super) fn ctrl_key(host: &mut Offscreen, ch: char) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command(ch),
            mods: ctrl(),
        },
    );
    while host.turn() {}
}

pub(super) fn wait_exists(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |_| path.exists() == exists),
        "{} exists={exists}",
        path.display()
    );
    while host.turn() {}
}

pub(super) fn wait_listed(host: &mut Offscreen, loc: &Location) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(loc)
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
}

pub(super) fn dir_entry(path: &Path) -> FileEntry {
    let name = path
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::Directory,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Known(0o755),
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

pub(super) fn file_entries(root: &Path, count: usize) -> Vec<FileEntry> {
    (0..count)
        .map(|i| {
            let mut e = dir_entry(&root.join(format!("item-{i:02}.txt")));
            e.kind = EntryKind::File;
            e
        })
        .collect()
}

pub(super) fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

pub(super) fn a11y_node(
    host: &Offscreen,
    key: &str,
) -> Option<(String, String, Option<String>, bool)> {
    host.runtime_ref()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(key))
        .map(|(_, n)| {
            (
                n.label().unwrap_or_default().to_owned(),
                n.description().unwrap_or_default().to_owned(),
                n.value().map(ToOwned::to_owned),
                n.is_busy(),
            )
        })
}

pub(super) fn dock_op(host: &Offscreen, op: OpId) -> Option<&Op> {
    host.app().progress_dock.ops.dock.op(op)
}

pub(super) fn dock_op_for(host: &Offscreen, tab: TabKey, req: OperationRequestId) -> OpId {
    host.app()
        .progress_dock
        .ops
        .dock_op_for_request(tab, req)
        .expect("op")
}

pub(super) fn last_op(host: &Offscreen) -> OperationRequestId {
    host.app()
        .browser()
        .last_started_operation()
        .expect("started")
}

pub(super) fn collect_role<'a>(node: &'a Value, role: &str, out: &mut Vec<&'a Value>) {
    for c in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if c["role"] == role {
            out.push(c);
        }
        collect_role(c, role, out);
    }
}

fn png_1x1() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0x12, 0x34, 0x56, 0xff]))
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

#[test]
fn paste_destination_and_conflict_explanations() {
    let col = Location::local(Path::new("/tmp/root"));
    let child = dir_entry(Path::new("/tmp/root/sub"));
    assert_eq!(
        paste_destination(std::slice::from_ref(&child), Some(col.clone()), false),
        Some(child.location.clone())
    );
    assert_eq!(
        paste_destination(std::slice::from_ref(&child), Some(col.clone()), true),
        Some(col)
    );
    assert_eq!(
        paste_destination(&[], Some(Location::uri("trash:///")), false),
        None
    );
    assert_eq!(
        paste_destination(&[], Some(Location::uri("recent:///")), false),
        None
    );

    let plan = TransferPlan {
        origin_tab: TabKey(1),
        destination: Location::uri("admin:///etc"),
        move_sources: false,
        reveal: true,
        replace_cursor: false,
        focus: ConflictFocus::Replace,
        navigate_if_unrevealed: false,
        send_to: None,
    };
    let no_trash = transfer_conflict_text(
        &TransferCollision {
            source: Location::local("/src/hosts"),
            target_name: None,
            kinds: TransferTargetCollision::between(false, false),
            fixes_inside: false,
        },
        &plan,
        false,
    );
    assert!(no_trash.contains("Replaced items can't be moved to Trash here and will be deleted."));
}

#[test]
fn keyboard_copy_cut_paste_duplicate_conflicts_and_move_to_chosen() {
    hosted(
        MODULE,
        "keyboard_copy_cut_paste_duplicate_conflicts_and_move_to_chosen",
        run_keyboard_transfers,
    );
}

fn run_keyboard_transfers(mut host: Offscreen) {
    // 1. Duplicate (Ctrl+D), Cut (Ctrl+X), Paste (Ctrl+V) into selected folder.
    let temp = tempfile::tempdir().expect("tempdir");
    let sub = temp.path().join("dest");
    fs::create_dir(&sub).expect("dest");
    fs::write(temp.path().join("note.txt"), "hello\n").expect("note");
    host.app().open(Location::local(temp.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 2)
    }));
    while host.turn() {}

    let sel = |h: &mut Offscreen, name: &str| {
        assert!(
            h.app()
                .browser()
                .select_entries_by_name_at(0, &[name.to_owned()])
        );
        while h.turn() {}
    };
    sel(&mut host, "note.txt");
    ctrl_key(&mut host, 'd');
    let dup = temp.path().join("note (1).txt");
    wait_exists(&mut host, &dup, true);
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 3)
    }));
    sel(&mut host, "note (1).txt");
    ctrl_key(&mut host, 'x');
    sel(&mut host, "dest");
    ctrl_key(&mut host, 'v');
    wait_exists(&mut host, &sub.join("note (1).txt"), true);
    wait_exists(&mut host, &dup, false);
    assert!(!clipboard::has_files(host.app()));

    // 2. Mixed collision paste: Escape preserves both & cut marks; Skip moves remaining.
    let mix = tempfile::tempdir().expect("mix");
    let (src, dest, other) = (
        mix.path().join("src"),
        mix.path().join("dest"),
        mix.path().join("other"),
    );
    for d in [&src, &dest, &other] {
        fs::create_dir(d).expect("dir");
    }
    let (alpha, beta) = (src.join("alpha.txt"), src.join("beta.txt"));
    fs::write(&alpha, "a\n").expect("a");
    fs::write(&beta, "b\n").expect("b");
    fs::write(dest.join("alpha.txt"), "old\n").expect("old");

    let (src_loc, dest_loc) = (Location::local(&src), Location::local(&dest));
    host.app().open(src_loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&src_loc)
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == 2)
    }));
    while host.turn() {}
    ctrl_key(&mut host, 'a');
    ctrl_key(&mut host, 'x');
    let d1 = dest_loc.clone();
    host.runtime()
        .update(move |app, tx| assert_eq!(run(app, "paste", On::Place(d1), tx), Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}
    let (aid, bid) = (
        shell::id_of(host.app(), &Location::local(&alpha)),
        shell::id_of(host.app(), &Location::local(&beta)),
    );
    assert!(
        !conflict_dialog::is_open(host.app())
            && !dest.join("beta.txt").exists()
            && clipboard::marks(host.app(), aid).cut
            && clipboard::marks(host.app(), bid).cut
    );

    let d2 = dest_loc.clone();
    host.runtime()
        .update(move |app, tx| assert_eq!(run(app, "paste", On::Place(d2), tx), Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    for _ in 0..2 {
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            },
        );
    }
    send_key(&mut host, KeyEvent::from(Key::Enter));
    wait_exists(&mut host, &dest.join("beta.txt"), true);
    wait_exists(&mut host, &beta, false);
    assert!(alpha.exists() && clipboard::marks(host.app(), aid).cut);

    // 3. transfer_to_chosen clears pending_navigate on Escape cancel; group move stays in place.
    host.app().open(src_loc.clone());
    wait_listed(&mut host, &src_loc);
    let alpha_loc = Location::local(&alpha);
    let d3 = dest_loc;
    host.runtime()
        .update(move |app, _| transfer_to_chosen(app, d3, vec![alpha_loc], true));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}
    assert_eq!(host.app().transfer.pending_navigate, None);

    let gamma = src.join("gamma.txt");
    fs::write(&gamma, "g").expect("g");
    let (g_loc, o_loc) = (Location::local(&gamma), Location::local(&other));
    host.runtime()
        .update(move |app, _| super::move_into_group_folder(app, o_loc, vec![g_loc]));
    wait_exists(&mut host, &other.join("gamma.txt"), true);
    assert_eq!(host.app().browser().active_location(), Some(src_loc));
}

#[test]
fn duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage() {
    hosted_after(
        MODULE,
        "duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
            fs::write(file, "tenxer_mode = false\n[keymap.tenxer]\nduplicate = [\"<Control>d\"]\nhalf_page_down = []\n").expect("settings");
        },
        run_tenxer_filter_duplicate,
    );
}

fn run_tenxer_filter_duplicate(mut host: Offscreen) {
    let temp = tempfile::tempdir().expect("tempdir");
    let beta = temp.path().join("beta.txt");
    fs::write(temp.path().join("alpha.txt"), "a\n").expect("a");
    fs::write(&beta, "b\n").expect("b");
    host.app().open(Location::local(temp.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 2)
    }));
    host.app().browser().select(0, 0);
    while host.turn() {}
    let beta_id = shell::id_of(host.app(), &Location::local(&beta));

    send_key(
        &mut host,
        KeyEvent {
            key: Key::Text("f".into()),
            mods: ctrl(),
        },
    );
    for ch in "beta".chars() {
        send_key(&mut host, KeyEvent::from(Key::Text(ch.to_string())));
    }
    assert!(host.run_until(PATIENCE, |h| {
        crate::filter::targets::at(h.app(), 0, beta_id).is_some()
    }));
    send_key(&mut host, KeyEvent::from(Key::Down));
    while host.turn() {}

    ctrl_key(&mut host, 'd');
    assert!(
        host.app().browser().last_started_operation().is_none()
            && !temp.path().join("beta (1).txt").exists()
    );
    host.runtime()
        .update(|app, _| shell::saved(app).change(|s| s.tenxer_mode = true));
    while host.turn() {}
    ctrl_key(&mut host, 'd');
    wait_exists(&mut host, &temp.path().join("beta (1).txt"), true);
    assert!(!temp.path().join("alpha (1).txt").exists());
}

#[test]
fn reports_image_paste_tab_scoping_and_hidden_tab_preparation() {
    hosted(
        MODULE,
        "reports_image_paste_tab_scoping_and_hidden_tab_preparation",
        run_reports_and_image_paste,
    );
}

fn run_reports_and_image_paste(mut host: Offscreen) {
    // 1. present_report FIFO queue: info rename report + danger partial-failure report.
    let single = TransferReport {
        renamed: (1..=10)
            .map(|i| RenamedItem {
                requested: Location::local(format!("/d/f{i}.txt")),
                saved_as: Location::local(format!("/d/f{i} (1).txt")),
                cause: RenameCause::Taken,
            })
            .collect(),
        ..TransferReport::default()
    };
    let partial = TransferReport {
        kept: vec![KeptItem {
            location: Location::local("/src/locked.txt"),
            cause: KeptCause::StillOpen(None),
        }],
        kept_out_of_undo: vec![Location::local("/src/dir")],
        ..TransferReport::default()
    };
    host.runtime().update(move |app, tx| {
        assert!(dock::present_report(app, &single, tx) && dock::present_report(app, &partial, tx))
    });
    while host.turn() {}
    let d1 = error_dialog::shown_details(host.app()).expect("single");
    assert!(
        d1.0 == IconName::Info && d1.1 == Tone::Accent && d1.4.ends_with("\n\n… and 2 more items")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}
    let d2 = error_dialog::shown_details(host.app()).expect("partial");
    assert!(
        d2.0 == IconName::Close
            && d2.1 == Tone::Danger
            && d2.4.contains("Undo can’t move this item back")
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}

    // 2. Clipboard image paste saves PNG, numbers collisions, and aborts closed tab.
    let img_dir = tempfile::tempdir().expect("img");
    let img_loc = Location::local(img_dir.path());
    host.app().open(img_loc.clone());
    wait_listed(&mut host, &img_loc);
    let png = png_1x1();
    for name in ["image.png", "image (1).png"] {
        let b = png.clone();
        host.runtime()
            .update(move |app, _| clipboard::write_test_image(app, b));
        ctrl_key(&mut host, 'v');
        wait_exists(&mut host, &img_dir.path().join(name), true);
    }

    let closed_dir = tempfile::tempdir().expect("closed");
    let closed_loc = Location::local(closed_dir.path());
    let mut closed_tab = TabKey(0);
    let cl = closed_loc.clone();
    host.runtime()
        .update(|app, tx| closed_tab = shell::tabs::open(app, Some(cl), 1, tx));
    while host.turn() {}
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, closed_tab, tx)));
    while host.turn() {}
    let called = Rc::new(Cell::new(false));
    let f1 = Rc::clone(&called);
    host.runtime().update(move |app, tx| {
        clipboard::write_test_image(app, png);
        let req = super::image_paste::ImagePasteRequest {
            origin_tab: closed_tab,
            destination: closed_loc,
            on_empty: Some(Rc::new(move |_, _| f1.set(true))),
        };
        super::image_paste::paste_image_into(app, req, tx);
    });
    let _ = host.run_until(Duration::from_millis(80), |_| {
        closed_dir.path().join("image.png").exists()
    });
    assert!(!closed_dir.path().join("image.png").exists() && !called.get());

    // 3. Async paste callback & hidden-tab preparation stay scoped to origin tab.
    let (dir1, dir2) = (
        tempfile::tempdir().expect("d1"),
        tempfile::tempdir().expect("d2"),
    );
    let (note, collide) = (
        dir1.path().join("note.txt"),
        dir1.path().join("collide.txt"),
    );
    let (dest1, dest2) = (dir1.path().join("dest1"), dir2.path().join("dest2"));
    for d in [&dest1, &dest2] {
        fs::create_dir(d).expect("d");
    }
    fs::write(&note, "tab1\n").expect("n");
    fs::write(&collide, "new\n").expect("c");
    fs::write(dest1.join("collide.txt"), "old\n").expect("old");

    let (d1_loc, d2_loc) = (Location::local(dir1.path()), Location::local(dir2.path()));
    host.app().open(d1_loc.clone());
    wait_listed(&mut host, &d1_loc);
    let tab1 = shell::tabs::shown_tab(host.app());
    let tab1_later = host.app().transfer.later.clone();

    let (n_loc, dst1_loc) = (Location::local(&note), Location::local(&dest1));
    host.runtime().update(move |app, tx| {
        begin_transfer(app, dst1_loc, vec![n_loc], false);
        assert!(
            shell::tabs::is_busy(app, tab1) && run(app, "tab-new", On::Focus, tx) == Outcome::Ran
        );
    });
    let tab2 = shell::tabs::shown_tab(host.app());
    host.app().open(d2_loc.clone());
    wait_listed(&mut host, &d2_loc);
    wait_exists(&mut host, &dest1.join("note.txt"), true);
    assert!(!dest2.join("note.txt").exists());

    let (c_loc, dst1_loc) = (Location::local(&collide), Location::local(&dest1));
    host.runtime().update(move |app, tx| {
        assert!(shell::tabs::show(app, tab1, tx));
        begin_transfer(app, dst1_loc, vec![c_loc], false);
        assert!(shell::tabs::show(app, tab2, tx));
    });
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    send_key(&mut host, KeyEvent::from(Key::Enter));
    assert!(host.run_until(PATIENCE, |_| {
        fs::read_to_string(dest1.join("collide.txt"))
            .ok()
            .as_deref()
            == Some("new\n")
    }));

    let later_file = dir1.path().join("later.txt");
    fs::write(&later_file, "later").expect("later");
    let (lf_loc, dst1_loc) = (Location::local(&later_file), Location::local(&dest1));
    host.runtime().update(move |app, tx| {
        tab1_later.then(move |app, _| {
            begin_transfer(app, dst1_loc, vec![lf_loc], false);
            false
        });
        shell::settle(app, tx);
    });
    while host.turn() {}
    assert!(!dest1.join("later.txt").exists());
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::show(app, tab1, tx)));
    wait_exists(&mut host, &dest1.join("later.txt"), true);
}

#[test]
fn send_to_copies_canonicalizes_recent_notices_and_revalidates_failures() {
    hosted(
        MODULE,
        "send_to_copies_canonicalizes_recent_notices_and_revalidates_failures",
        run_send_to,
    );
}

fn run_send_to(mut host: Offscreen) {
    clear_removable_for_test();
    let temp = tempfile::tempdir().expect("tempdir");
    let (src, drive, outside) = (
        temp.path().join("src"),
        temp.path().join("usb"),
        temp.path().join("outside"),
    );
    let photos = drive.join("Photos");
    for d in [&src, &photos, &outside] {
        fs::create_dir_all(d).expect("dir");
    }
    symlink(&photos, drive.join("PicsLink")).expect("link");
    symlink(&outside, drive.join("Escape")).expect("escape");
    let (one, two) = (src.join("one.txt"), src.join("two.txt"));
    fs::write(&one, "1").expect("1");
    fs::write(&two, "2").expect("2");

    let _guard = offer_removable_destinations_for_test(vec![RemovableDestination {
        id: "volume:kingston".into(),
        name: "Kingston".into(),
        root: drive.clone(),
    }]);
    assert!(host.run_until(PATIENCE, |_| {
        !crate::removable::removable_destinations().is_empty()
    }));
    let src_loc = Location::local(&src);
    host.app().open(src_loc.clone());
    wait_listed(&mut host, &src_loc);

    host.runtime().update(|app, _| {
        shell::saved(app).change(|p| {
            p.remember_send_to_destination("volume:kingston", Path::new("PicsLink"), None);
        })
    });
    let (pair, d2) = (
        vec![Location::local(&one), Location::local(&two)],
        drive.clone(),
    );
    host.runtime().update(move |app, _| {
        super::send_to::send_to_recent_destination_with_resolver(
            app,
            "volume:kingston",
            Path::new("PicsLink"),
            pair,
            move |_| Some(d2),
        )
    });
    wait_exists(&mut host, &photos.join("one.txt"), true);
    wait_exists(&mut host, &photos.join("two.txt"), true);
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .progress_dock
            .ops
            .dock
            .notices()
            .any(|n| n.notice.text == "2 items copied to Kingston")
    }));
    assert_eq!(
        shell::preferences(host.app()).send_to_recent_destinations("volume:kingston"),
        [std::path::PathBuf::from("Photos")]
    );
    assert_eq!(host.app().browser().active_location(), Some(src_loc));

    let expect_unavail = |h: &mut Offscreen| {
        assert!(h.run_until(PATIENCE, |h| {
            error_dialog::shown_details(h.app()).is_some_and(|d| d.2 == "Destination unavailable")
        }));
        send_key(h, KeyEvent::from(Key::Escape));
        while h.turn() {}
    };
    let (o1, o2, o3, d3, d4) = (
        Location::local(&one),
        Location::local(&one),
        Location::local(&one),
        drive.clone(),
        drive.clone(),
    );
    host.runtime().update(move |app, _| {
        super::send_to::send_to_removable_device_with_resolver(app, "volume:gone", vec![o1], |_| {
            None
        })
    });
    expect_unavail(&mut host);

    host.runtime().update(move |app, _| {
        super::send_to::send_to_recent_destination_with_resolver(
            app,
            "volume:usb",
            Path::new("Escape"),
            vec![o2],
            move |_| Some(d3),
        )
    });
    expect_unavail(&mut host);
    assert!(!outside.join("one.txt").exists());

    fs::set_permissions(&drive, fs::Permissions::from_mode(0o555)).expect("chmod");
    host.runtime().update(move |app, _| {
        super::send_to::send_to_removable_device_with_resolver(
            app,
            "volume:usb",
            vec![o3],
            move |_| Some(d4),
        )
    });
    expect_unavail(&mut host);
    let _ = fs::set_permissions(&drive, fs::Permissions::from_mode(0o755));
}

mod deletion_dock;
mod dock_focus;
mod preparing;
mod tenxer_move;
mod window_dock;
