// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_components::dialog::Tone;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    adapters::TransferTargetCollision,
    services::{KeptCause, KeptItem, RenameCause, RenamedItem, ShownName, TransferReport},
};
use strata_kit::icons::IconName;

use super::{
    begin_transfer,
    collisions::{TransferCollision, TransferPlan, transfer_conflict_text},
    dock, paste_destination, transfer_to_chosen,
};
use crate::{
    clipboard,
    commands::{On, Outcome, run},
    conflict_dialog::{self, ConflictFocus},
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    slots::TabKey,
    test_support::{PATIENCE, hosted, hosted_after, send_key},
};

const MODULE: &str = "transfer::tests";

mod deletion_dock;
mod dock_focus;
mod preparing;
mod tenxer_move;
mod window_dock;

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn ctrl_key(host: &mut Offscreen, ch: char) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command(ch),
            mods: ctrl(),
        },
    );
    while host.turn() {}
}

fn wait_exists(host: &mut Offscreen, path: &Path, exists: bool) {
    let ok = host.run_until(PATIENCE, |_| path.exists() == exists);
    assert!(ok, "expected {} exists={exists}", path.display());
    while host.turn() {}
}

fn dir_entry(path: &Path) -> FileEntry {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dir")
        .to_owned();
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

#[test]
fn paste_destination_targets_selected_folder_unless_load_cursor_or_invalid() {
    let column = Location::local(Path::new("/tmp/root"));
    let child = dir_entry(Path::new("/tmp/root/sub"));

    assert_eq!(
        paste_destination(std::slice::from_ref(&child), Some(column.clone()), false),
        Some(child.location.clone())
    );
    assert_eq!(
        paste_destination(std::slice::from_ref(&child), Some(column.clone()), true),
        Some(column)
    );
    assert_eq!(
        paste_destination(&[], Some(Location::uri("trash:///")), false),
        None
    );
    assert_eq!(
        paste_destination(&[], Some(Location::uri("recent:///")), false),
        None
    );
}

#[test]
fn copy_paste_cut_paste_and_duplicate_run_through_keyboard_shortcuts() {
    hosted(
        MODULE,
        "copy_paste_cut_paste_and_duplicate_run_through_keyboard_shortcuts",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let sub = temp.path().join("dest");
            std::fs::create_dir(&sub).expect("dest");
            let note = temp.path().join("note.txt");
            std::fs::write(&note, "hello\n").expect("note");

            host.app().open(Location::local(temp.path()));
            let ready = |h: &Offscreen| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            };
            assert!(host.run_until(PATIENCE, ready));
            while host.turn() {}

            let note_pos = host
                .app()
                .browser()
                .with_entries(0, 0..2, |entries| {
                    entries.iter().position(|e| e.display_name == "note.txt")
                })
                .flatten()
                .expect("note position");
            host.app().browser().select(0, note_pos);
            while host.turn() {}

            ctrl_key(&mut host, 'd');
            let dup = temp.path().join("note (1).txt");
            wait_exists(&mut host, &dup, true);
            assert_eq!(std::fs::read_to_string(&dup).expect("dup"), "hello\n");

            let ready_three = |h: &Offscreen| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 3)
            };
            assert!(host.run_until(PATIENCE, ready_three));
            while host.turn() {}

            let dup_pos = host
                .app()
                .browser()
                .with_entries(0, 0..3, |entries| {
                    entries
                        .iter()
                        .position(|e| e.display_name == "note (1).txt")
                })
                .flatten()
                .expect("dup position");
            host.app().browser().select(0, dup_pos);
            while host.turn() {}
            ctrl_key(&mut host, 'x');
            assert!(clipboard::has_files(host.app()));

            let dest_pos = host
                .app()
                .browser()
                .with_entries(0, 0..3, |entries| {
                    entries.iter().position(|e| e.display_name == "dest")
                })
                .flatten()
                .expect("dest position");
            host.app().browser().select(0, dest_pos);
            while host.turn() {}
            ctrl_key(&mut host, 'v');

            let moved = sub.join("note (1).txt");
            wait_exists(&mut host, &moved, true);
            wait_exists(&mut host, &dup, false);
            assert!(!clipboard::has_files(host.app()));
        },
    );
}

#[test]
fn duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage() {
    hosted_after(
        MODULE,
        "duplicate_stops_on_filter_results_in_default_map_and_runs_in_tenxer_direct_stage",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("folder")).expect("settings folder");
            let saved = "tenxer_mode = false\n[keymap.tenxer]\nduplicate = [\"<Control>d\"]\nhalf_page_down = []\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let beta = temp.path().join("beta.txt");
            std::fs::write(temp.path().join("alpha.txt"), "a\n").expect("alpha");
            std::fs::write(&beta, "b\n").expect("beta");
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
                    key: Key::Text("f".to_owned()),
                    mods: ctrl(),
                },
            );
            for ch in "beta".chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            assert!(host.run_until(PATIENCE, |h| {
                crate::filter::targets::at(h.app(), 0, beta_id).is_some()
            }));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Down,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}

            ctrl_key(&mut host, 'd');
            assert!(host.app().transfer.preparing.is_empty());
            assert!(host.app().browser().last_started_operation().is_none());
            assert!(!host.app().browser().has_foreground_operation());
            assert!(!temp.path().join("alpha (1).txt").exists());
            assert!(!temp.path().join("beta (1).txt").exists());

            host.runtime()
                .update(|app, _| shell::saved(app).change(|s| s.tenxer_mode = true));
            while host.turn() {}
            ctrl_key(&mut host, 'd');
            wait_exists(&mut host, &temp.path().join("beta (1).txt"), true);
            assert!(!temp.path().join("alpha (1).txt").exists());
        },
    );
}

#[test]
fn mixed_collision_paste_dismissal_preserves_both_and_skip_moves_remaining() {
    hosted(
        MODULE,
        "mixed_collision_paste_dismissal_preserves_both_and_skip_moves_remaining",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src = temp.path().join("src");
            let dest = temp.path().join("dest");
            std::fs::create_dir(&src).expect("src");
            std::fs::create_dir(&dest).expect("dest");
            let alpha = src.join("alpha.txt");
            let beta = src.join("beta.txt");
            std::fs::write(&alpha, "source-a\n").expect("alpha");
            std::fs::write(&beta, "source-b\n").expect("beta");
            std::fs::write(dest.join("alpha.txt"), "existing-a\n").expect("existing");

            host.app().open(Location::local(&src));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            while host.turn() {}

            ctrl_key(&mut host, 'a');
            ctrl_key(&mut host, 'x');
            let dest_loc = Location::local(&dest);
            let dest_first = dest_loc.clone();
            host.runtime().update(move |app, tx| {
                assert_eq!(run(app, "paste", On::Place(dest_first), tx), Outcome::Ran);
            });
            assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
            while host.turn() {}

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(!dest.join("beta.txt").exists(), "beta must not move");
            assert_eq!(
                std::fs::read_to_string(dest.join("alpha.txt")).expect("dest alpha"),
                "existing-a\n"
            );
            assert!(alpha.exists() && beta.exists());
            let alpha_id = shell::id_of(host.app(), &Location::local(&alpha));
            let beta_id = shell::id_of(host.app(), &Location::local(&beta));
            assert!(clipboard::marks(host.app(), alpha_id).cut);
            assert!(clipboard::marks(host.app(), beta_id).cut);

            // Paste again and choose Skip via Shift+Tab x2 (Replace -> Keep Both -> Skip).
            host.runtime().update(move |app, tx| {
                assert_eq!(run(app, "paste", On::Place(dest_loc), tx), Outcome::Ran);
            });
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
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            wait_exists(&mut host, &dest.join("beta.txt"), true);
            wait_exists(&mut host, &beta, false);
            assert!(alpha.exists(), "skipped source stays");
            assert!(clipboard::marks(host.app(), alpha_id).cut);
        },
    );
}

#[test]
fn conflict_explanations_cover_merge_unreplaceable_renamed_and_no_trash_warnings() {
    let local_dest = Location::local(Path::new("/tmp/dest"));
    let admin_dest = Location::uri("admin:///etc");

    let merge_move = transfer_conflict_text(
        &TransferCollision {
            source: Location::local(Path::new("/src/docs")),
            target_name: None,
            kinds: TransferTargetCollision::between(true, true),
            fixes_inside: true,
        },
        &TransferPlan {
            origin_tab: TabKey(1),
            destination: local_dest.clone(),
            move_sources: true,
            reveal: true,
            replace_cursor: false,
            focus: ConflictFocus::Replace,
            navigate_if_unrevealed: false,
            send_to: None,
        },
        true,
    );
    assert!(
        merge_move.contains("Merging combines the contents"),
        "{merge_move}"
    );
    assert!(merge_move.contains("names change to suit"), "{merge_move}");
    assert!(
        merge_move.contains("removes the source folder"),
        "{merge_move}"
    );

    let unreplaceable = transfer_conflict_text(
        &TransferCollision {
            source: Location::local(Path::new("/src/col:name")),
            target_name: Some(ShownName {
                name: "col_name".into(),
                cause: Some(RenameCause::Invalid),
            }),
            kinds: TransferTargetCollision::between(false, true),
            fixes_inside: false,
        },
        &TransferPlan {
            origin_tab: TabKey(1),
            destination: local_dest,
            move_sources: false,
            reveal: true,
            replace_cursor: false,
            focus: ConflictFocus::Replace,
            navigate_if_unrevealed: false,
            send_to: None,
        },
        false,
    );
    assert!(
        unreplaceable.contains("“col:name” will be saved as “col_name”"),
        "{unreplaceable}"
    );
    assert!(
        unreplaceable.contains("A file and a folder can’t replace one another."),
        "{unreplaceable}"
    );

    let no_trash = transfer_conflict_text(
        &TransferCollision {
            source: Location::local(Path::new("/src/hosts")),
            target_name: None,
            kinds: TransferTargetCollision::between(false, false),
            fixes_inside: false,
        },
        &TransferPlan {
            origin_tab: TabKey(1),
            destination: admin_dest,
            move_sources: false,
            reveal: true,
            replace_cursor: false,
            focus: ConflictFocus::Replace,
            navigate_if_unrevealed: false,
            send_to: None,
        },
        false,
    );
    assert!(
        no_trash.contains("\n\nReplaced items can't be moved to Trash here and will be deleted."),
        "{no_trash}"
    );
}

#[test]
fn async_paste_callback_is_scoped_to_originating_tab() {
    hosted(
        MODULE,
        "async_paste_callback_is_scoped_to_originating_tab",
        |mut host| {
            let dir1 = tempfile::tempdir().expect("dir1");
            let dir2 = tempfile::tempdir().expect("dir2");
            let note = dir1.path().join("note.txt");
            let dest1 = dir1.path().join("dest1");
            let dest2 = dir2.path().join("dest2");
            std::fs::write(&note, "tab1\n").expect("note");
            std::fs::create_dir(&dest1).expect("dest1");
            std::fs::create_dir(&dest2).expect("dest2");

            host.app().open(Location::local(dir1.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            let tab1_later = host.app().transfer.later.clone();

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "tab-new", On::Focus, tx), Outcome::Ran);
            });
            host.app().open(Location::local(dir2.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(dir2.path()))
            }));
            while host.turn() {}

            let note_loc = Location::local(&note);
            let dest1_loc = Location::local(&dest1);
            host.runtime().update(move |app, tx| {
                tab1_later.then(move |app, _| {
                    begin_transfer(app, dest1_loc, vec![note_loc], false);
                    false
                });
                shell::settle(app, tx);
            });
            while host.turn() {}

            assert!(host.app().transfer.preparing.is_empty());
            assert!(!dest2.join("note.txt").exists());

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "tab-previous", On::Focus, tx), Outcome::Ran);
            });
            wait_exists(&mut host, &dest1.join("note.txt"), true);
            assert!(!dest2.join("note.txt").exists());
        },
    );
}

fn renamed_item(from: &str, to: &str, cause: RenameCause) -> RenamedItem {
    RenamedItem {
        requested: Location::local(Path::new(from)),
        saved_as: Location::local(Path::new(to)),
        cause,
    }
}

#[test]
fn present_report_distinguishes_info_renames_partial_failures_and_more_items() {
    hosted(
        MODULE,
        "present_report_distinguishes_info_renames_partial_failures_and_more_items",
        |mut host| {
            let ten_taken: Vec<RenamedItem> = (1..=10)
                .map(|i| {
                    renamed_item(
                        &format!("/d/f{i}.txt"),
                        &format!("/d/f{i} (1).txt"),
                        RenameCause::Taken,
                    )
                })
                .collect();
            let single_cause = TransferReport {
                renamed: ten_taken,
                ..TransferReport::default()
            };
            host.runtime().update(move |app, tx| {
                assert!(dock::present_report(app, &single_cause, tx));
            });
            let (icon, tone, title, summary, body) =
                error_dialog::shown_details(host.app()).expect("single-cause dialog");
            assert_eq!((icon, tone), (IconName::Info, Tone::Accent));
            assert_eq!(title, "10 items were saved under new names");
            assert_eq!(summary, Some("These names were already taken"));
            assert!(body.starts_with("• "), "{body}");
            assert!(body.contains("\n\n• "), "{body}");
            assert!(body.ends_with("\n\n… and 2 more items"), "{body}");

            let multi_cause = TransferReport {
                renamed: vec![
                    renamed_item("/d/long.txt", "/d/l.txt", RenameCause::TooLong),
                    renamed_item("/d/a.txt", "/d/a (1).txt", RenameCause::Alias),
                ],
                ..TransferReport::default()
            };
            let partial = TransferReport {
                kept: vec![KeptItem {
                    location: Location::local(Path::new("/src/locked.txt")),
                    cause: KeptCause::StillOpen(None),
                }],
                kept_out_of_undo: vec![Location::local(Path::new("/src/dir"))],
                ..TransferReport::default()
            };
            host.runtime().update(move |app, tx| {
                assert!(dock::present_report(app, &multi_cause, tx));
                assert!(dock::present_report(app, &partial, tx));
            });
            while host.turn() {}
            // Queued reports do not overwrite the dialog currently open; Escape advances FIFO.
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|d| d.2),
                Some("10 items were saved under new names")
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            let (icon, tone, _, summary, body) =
                error_dialog::shown_details(host.app()).expect("multi-cause dialog");
            assert_eq!((icon, tone), (IconName::Info, Tone::Accent));
            assert_eq!(summary, Some("Names changed for different reasons"));
            assert!(
                body.find("too long") < body.find("apart"),
                "first-appearance order: {body}"
            );

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            let (icon, tone, title, summary, body) =
                error_dialog::shown_details(host.app()).expect("partial-failure dialog");
            assert_eq!((icon, tone), (IconName::Close, Tone::Danger));
            assert_eq!(title, "Completed with errors");
            assert_eq!(summary, Some("Some items could not be processed"));
            assert!(body.contains("Undo can’t move this item back"), "{body}");
            assert!(body.contains("• “dir”"), "{body}");
        },
    );
}

fn encoded_1x1_image(format: image::ImageFormat) -> Vec<u8> {
    let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([0x12, 0x34, 0x56, 0xff]));
    let mut out = std::io::Cursor::new(Vec::new());
    pixel.write_to(&mut out, format).expect("encode test image");
    out.into_inner()
}

#[test]
fn pasting_clipboard_image_saves_png_numbers_collisions_and_converts_non_png() {
    hosted(
        MODULE,
        "pasting_clipboard_image_saves_png_numbers_collisions_and_converts_non_png",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let dest = Location::local(temp.path());
            host.app().open(dest.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}

            let png_bytes = encoded_1x1_image(image::ImageFormat::Png);
            let png_for_clip = png_bytes.clone();
            host.runtime().update(move |app, _| {
                clipboard::write_test_image(app, png_for_clip);
            });
            assert!(clipboard::has_image(host.app()));
            assert!(clipboard::may_paste(host.app(), &dest));
            assert!(!clipboard::may_paste(
                host.app(),
                &Location::uri("trash:///")
            ));
            assert!(!clipboard::may_paste(
                host.app(),
                &Location::uri("sftp://host/share")
            ));

            ctrl_key(&mut host, 'v');
            let first = temp.path().join("image.png");
            wait_exists(&mut host, &first, true);
            assert_eq!(std::fs::read(&first).expect("first png"), png_bytes);

            ctrl_key(&mut host, 'v');
            let second = temp.path().join("image (1).png");
            wait_exists(&mut host, &second, true);
            assert_eq!(std::fs::read(&second).expect("second png"), png_bytes);

            let bmp_bytes = encoded_1x1_image(image::ImageFormat::Bmp);
            host.runtime().update(move |app, _| {
                clipboard::write_test_image(app, bmp_bytes);
            });
            ctrl_key(&mut host, 'v');
            let third = temp.path().join("image (2).png");
            wait_exists(&mut host, &third, true);
            let converted = std::fs::read(&third).expect("converted png");
            assert_eq!(
                image::guess_format(&converted).expect("valid png"),
                image::ImageFormat::Png
            );
        },
    );
}

#[test]
fn hidden_tab_transfer_preparation_completes_and_surfaces_conflicts_without_switching_back() {
    hosted(
        MODULE,
        "hidden_tab_transfer_preparation_completes_and_surfaces_conflicts_without_switching_back",
        |mut host| {
            let dir1 = tempfile::tempdir().expect("dir1");
            let dir2 = tempfile::tempdir().expect("dir2");
            let note = dir1.path().join("note.txt");
            let collide = dir1.path().join("collide.txt");
            let dest1 = dir1.path().join("dest1");
            let dest2 = dir2.path().join("dest2");
            std::fs::write(&note, "from-tab1\n").expect("note");
            std::fs::write(&collide, "new-content\n").expect("collide");
            std::fs::create_dir(&dest1).expect("dest1");
            std::fs::create_dir(&dest2).expect("dest2");
            std::fs::write(dest1.join("collide.txt"), "old-content\n").expect("existing");

            host.app().open(Location::local(dir1.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            let tab1 = shell::tabs::shown_tab(host.app());

            // Start preparation on tab 1, then immediately switch to a new tab 2 while preparing.
            let note_loc = Location::local(&note);
            let dest1_loc = Location::local(&dest1);
            host.runtime().update(move |app, tx| {
                begin_transfer(app, dest1_loc, vec![note_loc], false);
                assert!(shell::tabs::is_busy(app, tab1));
                assert_eq!(run(app, "tab-new", On::Focus, tx), Outcome::Ran);
                assert!(shell::tabs::is_busy(app, tab1));
            });
            host.app().open(Location::local(dir2.path()));
            assert_ne!(shell::tabs::shown_tab(host.app()), tab1);

            // Without ever switching back to tab 1, preparation finishes and copies the file.
            wait_exists(&mut host, &dest1.join("note.txt"), true);
            assert_eq!(
                std::fs::read_to_string(dest1.join("note.txt")).expect("copied"),
                "from-tab1\n"
            );
            assert!(!dest2.join("note.txt").exists());

            // Now start a colliding transfer on tab 1 and immediately switch back to tab 2.
            let tab2 = shell::tabs::shown_tab(host.app());
            let collide_loc = Location::local(&collide);
            let dest1_loc = Location::local(&dest1);
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::show(app, tab1, tx));
                begin_transfer(app, dest1_loc, vec![collide_loc], false);
                assert!(shell::tabs::show(app, tab2, tx));
            });
            assert_eq!(shell::tabs::shown_tab(host.app()), tab2);
            assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
            while host.turn() {}

            // Confirming Replace while still on tab 2 dispatches on tab 1's browser.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(dest1.join("collide.txt"))
                    .ok()
                    .as_deref()
                    == Some("new-content\n")
            }));
            assert!(!dest2.join("collide.txt").exists());
        },
    );
}

#[test]
fn move_to_chosen_clears_navigation_target_when_no_transfer_starts() {
    hosted(
        MODULE,
        "move_to_chosen_clears_navigation_target_when_no_transfer_starts",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src = temp.path().join("src");
            let dest = temp.path().join("dest");
            let other_dest = temp.path().join("other");
            std::fs::create_dir(&src).expect("src");
            std::fs::create_dir(&dest).expect("dest");
            std::fs::create_dir(&other_dest).expect("other");
            let alpha = src.join("alpha.txt");
            let beta = src.join("beta.txt");
            std::fs::write(&alpha, "a\n").expect("alpha");
            std::fs::write(&beta, "b\n").expect("beta");
            std::fs::write(dest.join("alpha.txt"), "existing\n").expect("existing");

            let src_loc = Location::local(&src);
            host.app().open(src_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            while host.turn() {}

            // 1. Same-folder move is a no-op: must not leave a pending navigation target.
            let alpha_loc = Location::local(&alpha);
            let same_dest = src_loc.clone();
            let alpha_same = alpha_loc.clone();
            host.runtime().update(move |app, _| {
                transfer_to_chosen(app, same_dest, vec![alpha_same], true);
            });
            while host.turn() {}
            assert_eq!(host.app().transfer.pending_navigate, None);

            // 2. Refused destination (Trash): must not leave a pending navigation target.
            let alpha_refused = alpha_loc.clone();
            host.runtime().update(move |app, _| {
                transfer_to_chosen(app, Location::uri("trash:///"), vec![alpha_refused], true);
            });
            while host.turn() {}
            assert_eq!(host.app().transfer.pending_navigate, None);

            // 3. Collision cancelled with Escape: must not leave a pending navigation target.
            let dest_loc = Location::local(&dest);
            let dest_cancel = dest_loc.clone();
            let alpha_cancel = alpha_loc.clone();
            host.runtime().update(move |app, _| {
                transfer_to_chosen(app, dest_cancel, vec![alpha_cancel], true);
            });
            assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
            while host.turn() {}
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(!conflict_dialog::is_open(host.app()));
            assert_eq!(host.app().transfer.pending_navigate, None);

            // 4. Subsequent unrelated non-revealing transfer must not navigate to `dest`.
            let beta_loc = Location::local(&beta);
            let other_loc = Location::local(&other_dest);
            host.runtime().update(move |app, _| {
                super::move_into_group_folder(app, other_loc, vec![beta_loc]);
            });
            wait_exists(&mut host, &other_dest.join("beta.txt"), true);
            assert_eq!(host.app().browser().active_location(), Some(src_loc));
        },
    );
}

#[test]
fn paste_image_into_aborts_cleanly_when_origin_tab_is_closed() {
    use std::cell::Cell;
    use std::rc::Rc;

    hosted(
        MODULE,
        "paste_image_into_aborts_cleanly_when_origin_tab_is_closed",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let dest = Location::local(temp.path());
            host.app().open(dest.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}

            let closed_tab = {
                let mut key = TabKey(0);
                let dest_open = dest.clone();
                host.runtime().update(|app, tx| {
                    key = shell::tabs::open(app, Some(dest_open), 1, tx);
                });
                while host.turn() {}
                host.runtime().update(|app, tx| {
                    assert!(shell::tabs::close(app, key, tx));
                });
                while host.turn() {}
                key
            };

            let png_bytes = encoded_1x1_image(image::ImageFormat::Png);
            let on_empty_called = Rc::new(Cell::new(false));
            let flag = Rc::clone(&on_empty_called);
            let non_native_flag = Rc::clone(&on_empty_called);
            host.runtime().update(move |app, tx| {
                clipboard::write_test_image(app, png_bytes);
                super::image_paste::paste_image_into(
                    app,
                    super::image_paste::ImagePasteRequest {
                        origin_tab: closed_tab,
                        destination: dest,
                        on_empty: Some(Rc::new(move |_, _| flag.set(true))),
                    },
                    tx,
                );
                super::image_paste::paste_image_into(
                    app,
                    super::image_paste::ImagePasteRequest {
                        origin_tab: closed_tab,
                        destination: Location::uri("sftp://example/dir"),
                        on_empty: Some(Rc::new(move |_, _| non_native_flag.set(true))),
                    },
                    tx,
                );
            });
            while host.turn() {}
            let _ = host.run_until(std::time::Duration::from_millis(100), |_| {
                temp.path().join("image.png").exists()
            });
            assert!(
                !temp.path().join("image.png").exists(),
                "image paste for a closed tab must not write to disk"
            );
            assert!(
                !on_empty_called.get(),
                "image paste for a closed tab must not run on_empty"
            );
        },
    );
}

#[test]
fn send_to_copies_without_navigating_canonicalizes_recent_and_posts_two_second_notice() {
    use std::{fs, os::unix::fs::symlink};

    use crate::removable::{
        RemovableDestination, clear_removable_for_test, offer_removable_destinations_for_test,
    };

    hosted(
        MODULE,
        "send_to_copies_without_navigating_canonicalizes_recent_and_posts_two_second_notice",
        |mut host| {
            clear_removable_for_test();
            let temp = tempfile::tempdir().expect("tempdir");
            let src = temp.path().join("src");
            let drive = temp.path().join("usb");
            let canonical_folder = drive.join("Photos");
            fs::create_dir_all(&src).expect("src");
            fs::create_dir_all(&canonical_folder).expect("usb/Photos");
            symlink(&canonical_folder, drive.join("PicsLink")).expect("in-drive symlink");
            let one = src.join("one.txt");
            let two = src.join("two.txt");
            fs::write(&one, "1").expect("one");
            fs::write(&two, "2").expect("two");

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
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            while host.turn() {}

            // Single-item Send to drive root posts "Copied to Kingston" for 2 seconds.
            let one_loc = Location::local(&one);
            let drive_clone = drive.clone();
            host.runtime().update(move |app, _| {
                super::send_to::send_to_removable_device_with_resolver(
                    app,
                    "volume:kingston",
                    vec![one_loc],
                    move |_| Some(drive_clone),
                );
            });
            wait_exists(&mut host, &drive.join("one.txt"), true);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .progress_dock
                        .ops
                        .dock
                        .notices()
                        .any(|n| n.notice.text == "Copied to Kingston")
                }),
                "fast single-item Send to posts 2-second dock notice"
            );
            let single_notice = host
                .app()
                .progress_dock
                .ops
                .dock
                .notices()
                .find(|n| n.notice.text == "Copied to Kingston")
                .expect("Copied to Kingston notice");
            assert!(
                (single_notice.notice.shown_for - 2.0).abs() < f64::EPSILON,
                "notice duration is 2 seconds"
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(src_loc.clone()),
                "Send to does not navigate away from source"
            );

            // Multi-item Send to recent symlink canonicalizes the recent folder and posts plural notice.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| {
                    prefs.remember_send_to_destination(
                        "volume:kingston",
                        Path::new("PicsLink"),
                        None,
                    );
                });
            });
            let pair = vec![Location::local(&one), Location::local(&two)];
            let drive_clone = drive.clone();
            host.runtime().update(move |app, _| {
                super::send_to::send_to_recent_destination_with_resolver(
                    app,
                    "volume:kingston",
                    Path::new("PicsLink"),
                    pair,
                    move |_| Some(drive_clone),
                );
            });
            wait_exists(&mut host, &canonical_folder.join("one.txt"), true);
            wait_exists(&mut host, &canonical_folder.join("two.txt"), true);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .progress_dock
                        .ops
                        .dock
                        .notices()
                        .any(|n| n.notice.text == "2 items copied to Kingston")
                }),
                "fast multi-item Send to posts plural dock notice"
            );
            assert_eq!(
                shell::preferences(host.app()).send_to_recent_destinations("volume:kingston"),
                [std::path::PathBuf::from("Photos")],
                "in-drive symlink recent entry is replaced by its canonical relative path"
            );
            assert_eq!(host.app().browser().active_location(), Some(src_loc));
        },
    );
}

#[test]
fn send_to_revalidates_unavailable_device_and_escaping_recent_folder() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    use rune::{Key, KeyEvent};

    use crate::test_support::send_key;

    hosted(
        MODULE,
        "send_to_revalidates_unavailable_device_and_escaping_recent_folder",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let src = temp.path().join("src");
            let drive = temp.path().join("usb");
            let outside = temp.path().join("outside");
            for dir in [&src, &drive, &outside] {
                fs::create_dir_all(dir).expect("dir");
            }
            symlink(&outside, drive.join("Escape")).expect("escape symlink");
            let note = src.join("note.txt");
            fs::write(&note, "data").expect("note");

            host.app().open(Location::local(&src));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 1)
            }));
            while host.turn() {}

            let has_unavailable_dialog = |h: &crate::host::offscreen::Offscreen| {
                crate::error_dialog::shown_details(h.app())
                    .is_some_and(|(_, _, title, _, _)| title == "Destination unavailable")
            };

            // 1. Disappeared device (resolver returns None) immediately shows Destination unavailable.
            let note_loc = Location::local(&note);
            host.runtime().update(move |app, _| {
                super::send_to::send_to_removable_device_with_resolver(
                    app,
                    "volume:gone",
                    vec![note_loc],
                    |_| None,
                );
            });
            while host.turn() {}
            assert!(
                has_unavailable_dialog(&host),
                "disappeared device shows Destination unavailable dialog"
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            while host.turn() {}
            assert!(crate::error_dialog::shown_details(host.app()).is_none());

            // 2. Escaping symlink recent folder fails async re-validation with Destination unavailable.
            let note_loc = Location::local(&note);
            let drive_clone = drive.clone();
            host.runtime().update(move |app, _| {
                super::send_to::send_to_recent_destination_with_resolver(
                    app,
                    "volume:usb",
                    Path::new("Escape"),
                    vec![note_loc],
                    move |_| Some(drive_clone),
                );
            });
            assert!(
                host.run_until(PATIENCE, has_unavailable_dialog),
                "escaping recent symlink fails with Destination unavailable dialog"
            );
            assert!(
                !outside.join("note.txt").exists(),
                "escaping recent symlink must not copy outside the drive"
            );
            assert!(
                host.app().progress_dock.ops.dock.notices().next().is_none(),
                "failed re-validation posts no success notice"
            );
            send_key(&mut host, KeyEvent::from(Key::Escape));
            while host.turn() {}
            assert!(crate::error_dialog::shown_details(host.app()).is_none());

            // 3. Read-only drive fails async re-validation with Destination unavailable.
            fs::set_permissions(&drive, fs::Permissions::from_mode(0o555)).expect("chmod ro");
            let note_loc = Location::local(&note);
            let drive_clone = drive.clone();
            host.runtime().update(move |app, _| {
                super::send_to::send_to_removable_device_with_resolver(
                    app,
                    "volume:usb",
                    vec![note_loc],
                    move |_| Some(drive_clone),
                );
            });
            assert!(
                host.run_until(PATIENCE, has_unavailable_dialog),
                "read-only drive fails with Destination unavailable dialog"
            );
            let _ = fs::set_permissions(&drive, fs::Permissions::from_mode(0o755));
        },
    );
}
