// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::dialog::CLOSING_SHIELD_KEY;
use strata_core::{
    i18n::tr,
    model::{Location, hidden_names::HiddenName},
};
use strata_fs::services::file_activity::{self, OperationScope};

use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    menus::Request,
    test_support::{
        PATIENCE, send_key,
        view::{self, hosted_in, hosted_with},
    },
};

const MODULE: &str = "leftovers::tests";

fn pump(host: &mut Offscreen) {
    while host.turn_virtual_zero() {}
    host.step_virtual(0.0);
}

fn has_closing_shield(host: &Offscreen) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|el| el.key.as_deref() == Some(CLOSING_SHIELD_KEY))
}

fn wait_for_closing_shield_to_clear(host: &mut Offscreen) {
    assert!(
        has_closing_shield(host),
        "closing shield mounts while the dismissed dialog fades out"
    );
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
        if !has_closing_shield(host) {
            return;
        }
    }
    panic!("closing shield did not unmount after the dialog exit fade");
}

fn open_folder(host: &mut Offscreen, path: &Path) {
    let location = Location::local(path);
    host.app().open(location.clone());
    let loaded = host.run_until(PATIENCE, |host| {
        let browser = host.app().browser();
        let depth = browser.open_depth(&location);
        depth.is_some_and(|d| browser.column_snapshot(d).is_some_and(|s| !s.loading))
    });
    assert!(loaded, "folder {path:?} loaded");
    pump(host);
}

fn run_command(host: &mut Offscreen, name: &'static str) {
    host.runtime().update(move |app, tx| {
        assert_eq!(
            commands::run(app, name, On::Focus, tx),
            commands::Outcome::Ran,
            "command {name} did not run"
        );
    });
    pump(host);
}

fn leftover_buttons(tree: &Value) -> Vec<&Value> {
    let label = tr("Items left by an interrupted operation");
    view::all(tree, &|node| {
        node["role"] == "button" && node["name"] == label
    })
}

fn find_button<'a>(tree: &'a Value, label: &str) -> Option<&'a Value> {
    view::all(tree, &|node| {
        node["role"] == "button" && node["name"] == label
    })
    .into_iter()
    .next()
}

fn shows_text(host: &Offscreen, needle: &str) -> bool {
    let tree = host.tree();
    !view::all(&tree, &|node| {
        node["name"]
            .as_str()
            .is_some_and(|text| text.contains(needle))
            || node["description"]
                .as_str()
                .is_some_and(|text| text.contains(needle))
            || node["value"]
                .as_str()
                .is_some_and(|text| text.contains(needle))
    })
    .is_empty()
}

fn rename_field_text(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    view::all(&tree, &|node| node["role"] == "text-input")
        .into_iter()
        .find_map(|node| node["value"].as_str().map(str::to_owned))
}

fn click_key(host: &mut Offscreen, key: &str) {
    pump(host);
    let elements = host.runtime().elements();
    let el = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key:?} not drawn"));
    let [x, y, w, h] = el.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    pump(host);
}

fn click_button(host: &mut Offscreen, label: &str) {
    let tree = host.tree();
    let key = find_button(&tree, label)
        .and_then(|node| node["key"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("button {label:?} not found"));
    click_key(host, &key);
}

#[test]
fn pane_header_button_follows_columns_list_and_icons_and_clears_after_restore() {
    let name = "pane_header_button_follows_columns_list_and_icons_and_clears_after_restore";
    hosted_in(MODULE, "columns", name, |mut host| {
        let root = tempfile::tempdir().expect("fixture");
        let clean = root.path().join("clean");
        let affected = root.path().join("affected");
        std::fs::create_dir(&clean).expect("clean dir");
        std::fs::write(clean.join("notes.txt"), b"hello").expect("clean file");
        let originals = affected.join(HiddenName::Originals.fresh());
        std::fs::create_dir_all(&originals).expect("originals container");
        std::fs::write(originals.join("song.flac"), b"old").expect("original file");
        std::fs::write(affected.join("readme.txt"), b"readme").expect("readme");

        // No leftovers -> button absent in all three views.
        open_folder(&mut host, &clean);
        for cmd in ["view-columns", "view-list", "view-icons"] {
            run_command(&mut host, cmd);
            let tree = host.tree();
            assert!(
                leftover_buttons(&tree).is_empty(),
                "{cmd}: no leftovers button when folder has no leftovers"
            );
        }

        // Folder with leftovers -> button shown in Icons, List, and Columns.
        open_folder(&mut host, &affected);
        for cmd in ["view-icons", "view-list", "view-columns"] {
            run_command(&mut host, cmd);
            let shown = host.run_until(PATIENCE, |h| !leftover_buttons(&h.tree()).is_empty());
            assert!(shown, "{cmd}: expected leftovers header button");
        }

        // Clicking the header button opens the review dialog; Restore recovers song.flac and clears the button.
        let button_label = tr("Items left by an interrupted operation");
        click_button(&mut host, &button_label);
        assert!(
            host.run_until(PATIENCE, |h| shows_text(h, "song.flac")),
            "review dialog lists original file contents"
        );
        assert!(shows_text(&host, &tr("Set-aside originals")));
        assert!(shows_text(
            &host,
            &tr(
                "Another program or computer may still be using these items. Restore never replaces an existing item."
            )
        ));

        click_button(&mut host, &tr("Restore"));
        let restored = affected.join("song.flac");
        assert!(
            host.run_until(PATIENCE, |_| restored.exists() && !originals.exists()),
            "Restore puts original back and removes empty container"
        );
        assert_eq!(std::fs::read(&restored).expect("read restored"), b"old");
        let cleared = host.run_until(PATIENCE, |h| leftover_buttons(&h.tree()).is_empty());
        assert!(cleared, "header button disappears once leftovers are gone");
    });
}

#[test]
fn originals_folder_posts_once_per_session_dock_card_with_review_action() {
    let name = "originals_folder_posts_once_per_session_dock_card_with_review_action";
    hosted_in(MODULE, "columns", name, |mut host| {
        let root = tempfile::tempdir().expect("fixture");
        let copies = root.path().join("downloads");
        let originals = root.path().join("music");
        let elsewhere = root.path().join("documents");
        std::fs::create_dir(&copies).expect("copies");
        std::fs::write(copies.join(HiddenName::Copy.fresh()), b"partial").expect("copy");
        std::fs::create_dir_all(originals.join(HiddenName::Merge.fresh())).expect("merge");
        std::fs::create_dir(&elsewhere).expect("elsewhere");

        // Incomplete copy alone shows the pane header button but posts no dock card.
        open_folder(&mut host, &copies);
        assert_eq!(leftover_buttons(&host.tree()).len(), 1);
        assert!(
            find_button(&host.tree(), &tr("Review")).is_none(),
            "incomplete copy must not post a dock card"
        );

        // Folder with merge originals posts the 15s dock card with Review.
        open_folder(&mut host, &originals);
        let card_appeared = host.run_until(PATIENCE, |h| {
            find_button(&h.tree(), &tr("Review")).is_some()
        });
        assert!(card_appeared, "expected Review dock card");
        let expected_body = rust_i18n::t!(
            "“%{folder}” holds originals that an interrupted operation set aside.",
            folder = "music"
        )
        .into_owned();
        assert!(shows_text(&host, &expected_body));

        // Focusing Review pauses the countdown.
        let review_key = find_button(&host.tree(), &tr("Review"))
            .and_then(|n| n["key"].as_str())
            .map(str::to_owned)
            .expect("Review button key");
        host.runtime()
            .update(move |_: &mut App, tx: &mut Tx| tx.focus(review_key, true));
        pump(&mut host);
        assert!(
            host.run_until(PATIENCE, |h| shows_text(h, &tr("paused"))),
            "focusing Review pauses the countdown"
        );

        // Clicking Review dismisses the card and opens the review dialog.
        click_button(&mut host, &tr("Review"));
        assert!(
            find_button(&host.tree(), &tr("Review")).is_none(),
            "card dismisses when Review is pressed"
        );
        assert!(
            host.run_until(PATIENCE, |h| {
                shows_text(h, &tr("Originals set aside by a merge"))
            }),
            "Review opens the Leftovers Review dialog"
        );

        // Escape closes the dialog and returns focus to the view.
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        pump(&mut host);
        assert!(
            !host.app().leftovers.open,
            "Escape closes the review dialog"
        );
        wait_for_closing_shield_to_clear(&mut host);

        // Leaving and reopening the same folder in the same session does not post a second card.
        open_folder(&mut host, &elsewhere);
        open_folder(&mut host, &originals);
        assert_eq!(leftover_buttons(&host.tree()).len(), 1);
        assert!(
            find_button(&host.tree(), &tr("Review")).is_none(),
            "dock card must be posted at most once per folder per session"
        );

        // Pressing Review after leaving a newly announced folder navigates back to it.
        let second = root.path().join("second");
        std::fs::create_dir_all(second.join(HiddenName::Originals.fresh())).expect("second");
        open_folder(&mut host, &second);
        assert!(
            host.run_until(PATIENCE, |h| find_button(&h.tree(), &tr("Review"))
                .is_some()),
            "second folder posts its own Review card"
        );
        open_folder(&mut host, &elsewhere);
        click_button(&mut host, &tr("Review"));
        let returned = host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&Location::local(&second))
        });
        assert!(
            returned,
            "Review navigates back to the folder when it was closed meanwhile"
        );
    });
}

#[test]
fn review_dialog_actions_cover_show_delete_flat_restore_and_busy_refusal() {
    let name = "review_dialog_actions_cover_show_delete_flat_restore_and_busy_refusal";
    hosted_in(MODULE, "list", name, |mut host| {
        let root = tempfile::tempdir().expect("fixture");
        let flat = ".strata-replaced-11111111-2222-3333-4444-555555555555";
        let stage = HiddenName::Copy.fresh().to_string_lossy().into_owned();
        std::fs::write(root.path().join(flat), b"original").expect("flat leftover");
        std::fs::write(root.path().join(&stage), b"partial").expect("incomplete copy");

        open_folder(&mut host, root.path());
        click_button(&mut host, &tr("Items left by an interrupted operation"));
        assert!(
            host.run_until(PATIENCE, |h| {
                shows_text(h, &tr("Set-aside original")) && shows_text(h, &tr("Incomplete copy"))
            }),
            "review dialog displays both leftover items"
        );
        assert!(shows_text(&host, flat));
        assert!(shows_text(&host, &stage));

        // 1. Delete… on IncompleteCopy opens the usual Delete confirmation dialog.
        click_button(&mut host, &tr("Delete…"));
        let confirmed_delete = host.run_until(PATIENCE, |h| {
            shows_text(
                h,
                &rust_i18n::t!(
                    "Move %{value1} to Trash?",
                    value1 = strata_core::i18n::count("items", 1)
                ),
            ) || shows_text(h, &tr("This location doesn't support Trash."))
        });
        assert!(confirmed_delete, "Delete… opens confirmed delete dialog");
        // Dismiss the confirmation without deleting.
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        pump(&mut host);
        wait_for_closing_shield_to_clear(&mut host);

        // 2. Show reveals the hidden incomplete copy and turns hidden files on.
        click_button(&mut host, &tr("Items left by an interrupted operation"));
        assert!(host.run_until(PATIENCE, |h| h.app().leftovers.open));
        let stage_show_key = host
            .app()
            .leftovers
            .review
            .as_ref()
            .and_then(|review| {
                let index = review
                    .items
                    .iter()
                    .position(|item| item.entry.display_name == stage)?;
                Some(format!(
                    "leftover-review-{}-item-{index}-show",
                    review.generation
                ))
            })
            .expect("stage Show button key");
        click_key(&mut host, &stage_show_key);
        wait_for_closing_shield_to_clear(&mut host);
        let revealed = host.run_until(PATIENCE, |h| {
            h.app().browser().preferences().show_hidden
                && h.app()
                    .browser()
                    .cursor_entry(0)
                    .is_some_and(|entry| entry.display_name == stage)
        });
        assert!(
            revealed,
            "Show reveals hidden leftover and turns hidden files on"
        );

        // 3. Busy folder refuses Restore with the busy error dialog and preserves the file.
        let busy_scope = OperationScope {
            roots: Vec::new(),
            folders: vec![root.path().to_path_buf()],
        };
        click_button(&mut host, &tr("Items left by an interrupted operation"));
        assert!(host.run_until(PATIENCE, |h| h.app().leftovers.open));
        let activity = file_activity::begin(busy_scope);
        click_button(&mut host, &tr("Restore"));
        let refused = host.run_until(PATIENCE, |h| {
            shows_text(
                h,
                &tr("Wait for the running operation to finish, then try again."),
            )
        });
        assert!(refused, "busy folder refuses Restore");
        assert!(root.path().join(flat).exists());
        drop(activity);
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        pump(&mut host);
        wait_for_closing_shield_to_clear(&mut host);

        // 4. Restore on flat legacy leftover renames to "Recovered item" and opens inline rename.
        assert!(
            host.run_until(PATIENCE, |h| !leftover_buttons(&h.tree()).is_empty()),
            "header button returns once busy activity ends"
        );
        click_button(&mut host, &tr("Items left by an interrupted operation"));
        assert!(host.run_until(PATIENCE, |h| h.app().leftovers.open));
        click_button(&mut host, &tr("Restore"));
        let recovered = root.path().join(tr("Recovered item"));
        assert!(
            host.run_until(PATIENCE, |_| {
                recovered.exists() && !root.path().join(flat).exists()
            }),
            "flat leftover renamed to Recovered item"
        );
        assert_eq!(std::fs::read(&recovered).expect("recovered"), b"original");
        let rename_open = host.run_until(PATIENCE, |h| {
            h.app().rename.state.is_open()
                && rename_field_text(h).as_deref() == Some(tr("Recovered item").as_str())
        });
        assert!(rename_open, "inline rename opens on Recovered item");
    });
}

#[test]
fn context_menu_offers_restore_only_for_eligible_hidden_leftover_rows() {
    let name = "context_menu_offers_restore_only_for_eligible_hidden_leftover_rows";
    hosted_with(
        MODULE,
        "columns",
        "show_hidden = true\n".to_owned(),
        name,
        |mut host| {
            let root = tempfile::tempdir().expect("fixture");
            let originals = HiddenName::Originals.fresh().to_string_lossy().into_owned();
            let copy = HiddenName::Copy.fresh().to_string_lossy().into_owned();
            let ordinary_hidden = ".ordinary-hidden";
            std::fs::create_dir(root.path().join(&originals)).expect("originals dir");
            std::fs::write(root.path().join(&originals).join("photo.png"), b"img").expect("img");
            std::fs::write(root.path().join(&copy), b"partial").expect("copy");
            std::fs::write(root.path().join(ordinary_hidden), b"plain").expect("ordinary");

            open_folder(&mut host, root.path());

            let menu_labels_for = |host: &mut Offscreen, entry_name: &str| -> Vec<String> {
                let target_loc = Location::local(root.path().join(entry_name));
                let id = crate::shell::id_of(host.app(), &target_loc);
                host.runtime().update(move |app, tx| {
                    crate::menus::open(
                        app,
                        Request {
                            depth: 0,
                            entry: Some(id),
                            anchor: strata_components::contract::Rect::new(100.0, 100.0, 1.0, 1.0),
                        },
                        tx,
                    );
                });
                pump(host);
                let labels: Vec<String> = host
                    .app()
                    .menu
                    .state
                    .model()
                    .map(|model| {
                        model
                            .sections
                            .iter()
                            .flat_map(|s| s.items.iter())
                            .map(|item| item.label.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                send_key(
                    host,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
                pump(host);
                labels
            };

            let restore_label = tr("Restore");
            let originals_menu = menu_labels_for(&mut host, &originals);
            assert!(
                originals_menu.contains(&restore_label),
                "originals leftover must offer Restore: {originals_menu:?}"
            );
            let copy_menu = menu_labels_for(&mut host, &copy);
            assert!(
                !copy_menu.contains(&restore_label),
                "incomplete copy must not offer Restore: {copy_menu:?}"
            );
            let hidden_menu = menu_labels_for(&mut host, ordinary_hidden);
            assert!(
                !hidden_menu.contains(&restore_label),
                "ordinary hidden file must not offer Restore: {hidden_menu:?}"
            );

            // Invoking Restore command on the originals row restores photo.png.
            let target_loc = Location::local(root.path().join(&originals));
            let id = crate::shell::id_of(host.app(), &target_loc);
            host.runtime().update(move |app, tx| {
                assert_eq!(
                    commands::run(app, "restore", On::Row((0, id)), tx),
                    commands::Outcome::Ran
                );
            });
            pump(&mut host);
            let restored = root.path().join("photo.png");
            assert!(
                host.run_until(PATIENCE, |_| restored.exists()),
                "context-menu Restore recovers original file"
            );
            assert_eq!(std::fs::read(&restored).expect("read"), b"img");
        },
    );
}

#[test]
fn chooser_mode_hides_leftover_ui_and_large_text_review_stays_usable() {
    let name = "chooser_mode_hides_leftover_ui_and_large_text_review_stays_usable";
    hosted_with(
        MODULE,
        "columns",
        "text_size = 48\n".to_owned(),
        name,
        |mut host| {
            let root = tempfile::tempdir().expect("fixture");
            let originals = root.path().join(HiddenName::Originals.fresh());
            std::fs::create_dir(&originals).expect("originals");
            std::fs::write(originals.join("track.wav"), b"audio").expect("audio");

            // In chooser mode, neither header button nor dock card appears.
            host.app().browser().set_chooser_mode(true);
            open_folder(&mut host, root.path());
            assert!(
                leftover_buttons(&host.tree()).is_empty(),
                "chooser mode must hide leftovers header button"
            );
            assert!(
                find_button(&host.tree(), &tr("Review")).is_none(),
                "chooser mode must suppress leftovers dock card"
            );

            // Outside chooser mode at text_size = 48, the review dialog renders all controls cleanly.
            host.app().browser().set_chooser_mode(false);
            run_command(&mut host, "refresh");
            assert!(
                host.run_until(PATIENCE, |h| !leftover_buttons(&h.tree()).is_empty()),
                "button appears once chooser mode is off"
            );
            click_button(&mut host, &tr("Items left by an interrupted operation"));
            assert!(
                host.run_until(PATIENCE, |h| shows_text(h, "track.wav")),
                "review dialog lists contents at text_size = 48"
            );
            assert!(find_button(&host.tree(), &tr("Restore")).is_some());
            assert!(find_button(&host.tree(), &tr("Show")).is_some());
            let close_key = format!(
                "leftover-review-{}-primary",
                host.app()
                    .leftovers
                    .review
                    .as_ref()
                    .expect("open review")
                    .generation
            );
            click_key(&mut host, &close_key);
            assert!(
                !host.app().leftovers.open,
                "Close button dismisses the review dialog at text_size = 48"
            );
        },
    );
}
