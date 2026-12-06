// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::progress_dock::{Op, OpId};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    adapters::TransferTargetCollision,
    services::{KeptCause, KeptItem, OperationRequestId, RenameCause, RenamedItem, TransferReport},
};

use super::{
    ConflictFocus, begin_transfer,
    collisions::{TransferCollision, TransferPlan, transfer_conflict_text},
    dock, paste_destination, transfer_to_chosen,
};
use crate::{
    App, clipboard,
    commands::{On, Outcome, run},
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    removable::{
        RemovableDestination, clear_removable_for_test, offer_removable_destinations_for_test,
    },
    shell,
    slots::TabKey,
    test_support::{PATIENCE, hosted, hosted_after, remote::remote_file_entry, send_key},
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
        kind: EntryKind::Directory,
        mode: MetadataValue::Known(0o755),
        ..remote_file_entry(Location::local(path), &name)
    }
}
pub(super) fn file_entries(root: &Path, count: usize) -> Vec<FileEntry> {
    (0..count)
        .map(|i| FileEntry {
            kind: EntryKind::File,
            ..dir_entry(&root.join(format!("item-{i:02}.txt")))
        })
        .collect()
}
pub(super) fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap()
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
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    while h.turn() {}
}
fn esc(h: &mut Offscreen) {
    send_key(h, KeyEvent::from(Key::Escape));
    while h.turn() {}
}
fn wait_count(h: &mut Offscreen, n: usize) {
    assert!(h.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == n)
    }));
    while h.turn() {}
}
fn png_1x1() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0x12, 0x34, 0x56, 0xff]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn paste_destination_and_conflict_explanations() {
    let col = Location::local(Path::new("/tmp/root"));
    let child = dir_entry(Path::new("/tmp/root/sub"));
    assert_eq!(
        paste_destination(std::slice::from_ref(&child), Some(col.clone()), false),
        Some(child.location)
    );
    assert_eq!(
        paste_destination(
            &[dir_entry(Path::new("/tmp/root/sub"))],
            Some(col.clone()),
            true
        ),
        Some(col)
    );
    assert!(paste_destination(&[], Some(Location::uri("trash:///")), false).is_none());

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
    let c = TransferCollision {
        source: Location::local("/src/hosts"),
        target_name: None,
        kinds: TransferTargetCollision::between(false, false),
        fixes_inside: false,
    };
    assert!(
        transfer_conflict_text(&c, &plan, false)
            .contains("Replaced items can't be moved to Trash here and will be deleted.")
    );
}

#[test]
fn keyboard_transfers_conflicts_pending_navigate_and_send_to() {
    hosted(
        MODULE,
        "keyboard_transfers_conflicts_pending_navigate_and_send_to",
        run_transfers_and_send_to,
    );
}
fn run_transfers_and_send_to(mut host: Offscreen) {
    clear_removable_for_test();
    let temp = tempfile::tempdir().unwrap();
    let (src, dest) = (temp.path().join("src"), temp.path().join("out"));
    for d in [&src, &dest] {
        fs::create_dir(d).unwrap();
    }
    let (alpha, beta) = (src.join("alpha.txt"), src.join("beta.txt"));
    fs::write(&alpha, "a\n").unwrap();
    fs::write(&beta, "b\n").unwrap();
    fs::write(dest.join("alpha.txt"), "old\n").unwrap();

    let (src_loc, dest_loc) = (Location::local(&src), Location::local(&dest));
    host.app().open(src_loc.clone());
    wait_listed(&mut host, &src_loc);
    wait_count(&mut host, 2);
    ctrl_key(&mut host, 'a');
    ctrl_key(&mut host, 'x');

    let paste_at = |h: &mut Offscreen, loc: Location| {
        h.runtime()
            .update(move |app, tx| assert_eq!(run(app, "paste", On::Place(loc), tx), Outcome::Ran));
        assert!(h.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
        while h.turn() {}
    };
    paste_at(&mut host, dest_loc.clone());
    esc(&mut host);
    let (aid, bid) = (
        shell::id_of(host.app(), &Location::local(&alpha)),
        shell::id_of(host.app(), &Location::local(&beta)),
    );
    assert!(!conflict_dialog::is_open(host.app()) && !dest.join("beta.txt").exists());
    assert!(clipboard::marks(host.app(), aid).cut && clipboard::marks(host.app(), bid).cut);

    paste_at(&mut host, dest_loc.clone());
    let st = Mods {
        shift: true,
        ..Mods::default()
    };
    for _ in 0..2 {
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Tab,
                mods: st,
            },
        );
    }
    send_key(&mut host, KeyEvent::from(Key::Enter));
    wait_exists(&mut host, &dest.join("beta.txt"), true);
    wait_exists(&mut host, &beta, false);
    assert!(alpha.exists() && clipboard::marks(host.app(), aid).cut);

    host.app().open(src_loc.clone());
    wait_listed(&mut host, &src_loc);
    let alpha_loc = Location::local(&alpha);
    host.runtime()
        .update(move |app, _| transfer_to_chosen(app, dest_loc, vec![alpha_loc], true));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    esc(&mut host);
    assert_eq!(host.app().transfer.pending_navigate, None);

    let (drive, outside) = (temp.path().join("usb"), temp.path().join("outside"));
    let photos = drive.join("Photos");
    for d in [&photos, &outside] {
        fs::create_dir_all(d).unwrap();
    }
    symlink(&photos, drive.join("PicsLink")).unwrap();
    symlink(&outside, drive.join("Escape")).unwrap();
    let (one, two) = (src.join("one.txt"), src.join("two.txt"));
    fs::write(&one, "1").unwrap();
    fs::write(&two, "2").unwrap();

    let _guard = offer_removable_destinations_for_test(vec![RemovableDestination {
        id: "volume:kingston".into(),
        name: "Kingston".into(),
        root: drive.clone(),
    }]);
    assert!(host.run_until(PATIENCE, |_| {
        !crate::removable::removable_destinations().is_empty()
    }));
    host.runtime().update(|app, _| {
        shell::saved(app).change(|p| {
            _ = p.remember_send_to_destination("volume:kingston", Path::new("PicsLink"), None)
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
        esc(h);
    };
    let (o2, d3) = (Location::local(&one), drive.clone());
    host.runtime().update(move |a, _| {
        super::send_to::send_to_recent_destination_with_resolver(
            a,
            "volume:usb",
            Path::new("Escape"),
            vec![o2],
            move |_| Some(d3),
        )
    });
    expect_unavail(&mut host);
    assert!(!outside.join("one.txt").exists());
    fs::set_permissions(&drive, fs::Permissions::from_mode(0o555)).unwrap();
    let (o3, d4) = (Location::local(&one), drive.clone());
    host.runtime().update(move |a, _| {
        super::send_to::send_to_removable_device_with_resolver(
            a,
            "volume:usb",
            vec![o3],
            move |_| Some(d4),
        )
    });
    expect_unavail(&mut host);
    let _ = fs::set_permissions(&drive, fs::Permissions::from_mode(0o755));
}

#[test]
fn duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage() {
    hosted_after(
        MODULE,
        "duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "tenxer_mode = false\n[keymap.tenxer]\nduplicate = [\"<Control>d\"]\nhalf_page_down = []\n").unwrap();
        },
        run_tenxer_filter_duplicate,
    );
}
fn run_tenxer_filter_duplicate(mut host: Offscreen) {
    let temp = tempfile::tempdir().unwrap();
    let beta = temp.path().join("beta.txt");
    fs::write(temp.path().join("alpha.txt"), "a\n").unwrap();
    fs::write(&beta, "b\n").unwrap();
    host.app().open(Location::local(temp.path()));
    wait_count(&mut host, 2);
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
    upd(&mut host, |app, _| {
        shell::saved(app).change(|s| s.tenxer_mode = true)
    });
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
    let renamed = (1..=10)
        .map(|i| RenamedItem {
            requested: Location::local(format!("/d/f{i}.txt")),
            saved_as: Location::local(format!("/d/f{i} (1).txt")),
            cause: RenameCause::Taken,
        })
        .collect();
    let single = TransferReport {
        renamed,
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
    upd(&mut host, move |app, tx| {
        assert!(dock::present_report(app, &single, tx) && dock::present_report(app, &partial, tx))
    });
    assert!(
        error_dialog::shown_details(host.app())
            .unwrap()
            .4
            .ends_with("\n\n… and 2 more items")
    );
    esc(&mut host);
    assert!(
        error_dialog::shown_details(host.app())
            .unwrap()
            .4
            .contains("Undo can’t move this item back")
    );
    esc(&mut host);

    let img_dir = tempfile::tempdir().unwrap();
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

    let closed_dir = tempfile::tempdir().unwrap();
    let closed_loc = Location::local(closed_dir.path());
    let mut closed_tab = TabKey(0);
    let cl = closed_loc.clone();
    upd(&mut host, |app, tx| {
        closed_tab = shell::tabs::open(app, Some(cl), 1, tx)
    });
    upd(&mut host, move |app, tx| {
        assert!(shell::tabs::close(app, closed_tab, tx))
    });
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

    let (dir1, dir2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (note, later_file) = (dir1.path().join("note.txt"), dir1.path().join("later.txt"));
    let (dest1, dest2) = (dir1.path().join("dest1"), dir2.path().join("dest2"));
    for d in [&dest1, &dest2] {
        fs::create_dir(d).unwrap();
    }
    fs::write(&note, "tab1\n").unwrap();
    fs::write(&later_file, "later").unwrap();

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
    host.app().open(d2_loc.clone());
    wait_listed(&mut host, &d2_loc);
    wait_exists(&mut host, &dest1.join("note.txt"), true);
    assert!(!dest2.join("note.txt").exists());

    let (lf_loc, dst1_loc) = (Location::local(&later_file), Location::local(&dest1));
    upd(&mut host, move |app, tx| {
        tab1_later.then(move |app, _| {
            begin_transfer(app, dst1_loc, vec![lf_loc], false);
            false
        });
        shell::settle(app, tx);
    });
    assert!(!dest1.join("later.txt").exists());
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::show(app, tab1, tx)));
    wait_exists(&mut host, &dest1.join("later.txt"), true);
}

mod deletion_dock;
mod dock_focus;
mod preparing;
mod tenxer_move;
mod window_dock;

#[test]
fn report_formats_name_not_restored_for_stranded_and_direct_paths() {
    let stranded = TransferReport {
        kept: vec![KeptItem {
            location: Location::local("/origin/p/Report.txt"),
            cause: KeptCause::NameNotRestored {
                saved_as: Location::local("/origin/p/.strata-originals-abc123/report.txt"),
                error: "A device input/output error occurred".into(),
            },
        }],
        ..TransferReport::default()
    };
    let rendered = super::reported(&stranded).expect("stranded report");
    assert!(
        rendered.contains(
            "• “.strata-originals-abc123/report.txt” could not be renamed back to “Report.txt”: A device input/output error occurred"
        ),
        "unexpected stranded report: {rendered}"
    );
    assert!(
        !rendered.contains("Could not rename"),
        "report should not double-wrap: {rendered}"
    );

    let direct = TransferReport {
        kept: vec![KeptItem {
            location: Location::local("/origin/p/failed:3"),
            cause: KeptCause::NameNotRestored {
                saved_as: Location::local("/origin/p/failed_3"),
                error: "Permission denied".into(),
            },
        }],
        ..TransferReport::default()
    };
    let rendered_direct = super::reported(&direct).expect("direct report");
    assert!(
        rendered_direct
            .contains("• “failed_3” could not be renamed back to “failed:3”: Permission denied"),
        "unexpected direct report: {rendered_direct}"
    );

    let remote = TransferReport {
        kept: vec![KeptItem {
            location: Location::uri("smb://server/share/item:1.txt"),
            cause: KeptCause::NameNotRestored {
                saved_as: Location::uri("smb://server/share/item_1.txt"),
                error: "Operation not supported".into(),
            },
        }],
        ..TransferReport::default()
    };
    let rendered_remote = super::reported(&remote).expect("remote report");
    assert!(
        rendered_remote.contains(
            "• “item_1.txt” could not be renamed back to “item:1.txt”: Operation not supported"
        ),
        "unexpected remote report: {rendered_remote}"
    );
}
