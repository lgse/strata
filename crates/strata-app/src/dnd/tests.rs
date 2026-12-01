// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_components::{
    contract::{
        EntryId,
        dnd::{
            DragPayload, DropAction, DropActions, DropData, DropHover, DropItem, DropOffer,
            DropZone, Dropped, URI_LIST, file_uri,
        },
    },
    sidebar::{DropSite as SidebarDropSite, ItemId},
    tabs::{TabId, tab_key},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{CrossVolumeDropStrategy, VolumeRelation as FsVolumeRelation};
use strata_platform::dnd::{
    Actions as P1Actions, Dnd as P1Dnd, DragAction as P1Action, DropData as P1Data,
    DropOffer as P1Offer,
};

use crate::{
    commands::{On, Outcome, run},
    drop_dialog,
    error_dialog::{self, Error as DialogError},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{shown_tab, tab_browser, tabs},
    },
    slots::TabKey,
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "dnd::tests";

fn open_listed(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    assert!(
        host.run_until(PATIENCE, |h| h
            .app()
            .browser()
            .column_entry_counts(0)
            .is_some()),
        "listing ready"
    );
    idle(host);
}

/// The visible rectangle of the first live element `wanted` picks; `what` names it on failure.
fn visible(host: &mut Offscreen, what: &str, wanted: impl Fn(&ElementInfo) -> bool) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && wanted(el))
        .unwrap_or_else(|| panic!("missing element {what}"))
        .visible
}

fn label_centre(host: &mut Offscreen, text: &str) -> (f32, f32) {
    let [x, y, w, h] = visible(host, &format!("with text `{text}`"), |el| {
        el.text.as_deref() == Some(text)
    });
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn key_centre(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = visible(host, &format!("`{key}`"), |el| {
        el.key.as_deref() == Some(key)
    });
    (x + w / 2.0, y + h / 2.0)
}

/// Escape during a held drag, then the release at `at`.
fn escape_and_release(host: &mut Offscreen, at: (f32, f32)) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    host.turn();
    host.runtime().pointer_up(at.0, at.1);
    host.turn();
    idle(host);
}

fn drag_steps(host: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let x = from.0 + (to.0 - from.0) * t;
        let y = from.1 + (to.1 - from.1) * t;
        host.runtime().pointer_move(x, y);
        host.turn();
    }
    if release {
        host.runtime().pointer_up(to.0, to.1);
        host.turn();
    }
    idle(host);
}

fn wait_path(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |_| path.exists() == exists),
        "expected {} exists={exists}",
        path.display()
    );
    idle(host);
}

#[test]
fn columns_row_drag_moves_by_default_copies_with_ctrl_and_cancels_on_escape() {
    hosted(
        MODULE,
        "columns_row_drag_moves_by_default_copies_with_ctrl_and_cancels_on_escape",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);

            // Escape cancels an active drag without moving the file or clearing selection.
            let from = label_centre(&mut host, "todo.txt");
            let dest = label_centre(&mut host, "archive");
            drag_steps(&mut host, from, dest, false);
            assert!(super::is_dragging(host.app()));
            escape_and_release(&mut host, dest);
            assert!(!super::is_dragging(host.app()));
            assert!(root.join("todo.txt").exists());
            assert!(!root.join("archive/todo.txt").exists());

            // Ctrl+drag copies and preserves the source file.
            host.modifiers(Mods {
                ctrl: true,
                ..Mods::default()
            });
            let from = label_centre(&mut host, "todo.txt");
            let dest = label_centre(&mut host, "archive");
            drag_steps(&mut host, from, dest, true);
            host.modifiers(Mods::default());
            wait_path(&mut host, &root.join("archive/todo.txt"), true);
            assert!(root.join("todo.txt").exists());

            // Plain drag moves the file into another folder.
            let from = label_centre(&mut host, "todo.txt");
            let dest = label_centre(&mut host, "documents");
            drag_steps(&mut host, from, dest, true);
            wait_path(&mut host, &root.join("documents/todo.txt"), true);
            wait_path(&mut host, &root.join("todo.txt"), false);
        },
    );
}

#[test]
fn hovering_inactive_tab_springs_tab_and_keeps_drag_alive_until_drop() {
    hosted(
        MODULE,
        "hovering_inactive_tab_springs_tab_and_keeps_drag_alive_until_drop",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive = root.join("archive");
            open_listed(&mut host, root);
            let first: TabKey = shown_tab(host.app());

            host.runtime().update(|app, tx| {
                assert_eq!(run(app, "tab-new", On::Focus, tx), Outcome::Ran);
            });
            idle(&mut host);
            let second = shown_tab(host.app());
            host.app().open(Location::local(&archive));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::local(&archive))
            }));
            idle(&mut host);

            let first_centre = key_centre(&mut host, &tab_key("tabs", TabId(first.0)));
            host.runtime().pointer_move(first_centre.0, first_centre.1);
            host.runtime().pointer_down(first_centre.0, first_centre.1);
            host.runtime().pointer_up(first_centre.0, first_centre.1);
            host.turn();
            idle(&mut host);
            assert_eq!(shown_tab(host.app()), first);

            let from = label_centre(&mut host, "todo.txt");
            let second_centre = key_centre(&mut host, &tab_key("tabs", TabId(second.0)));
            for cancelled in [true, false] {
                drag_steps(&mut host, from, second_centre, false);
                assert!(
                    host.run_until(PATIENCE, |h| shown_tab(h.app()) == second),
                    "the hover springs the tab"
                );
                assert!(super::is_dragging(host.app()));
                if !cancelled {
                    break;
                }
                escape_and_release(&mut host, second_centre);
                assert!(!super::is_dragging(host.app()));
                host.runtime().update(move |app, tx| {
                    assert!(crate::tab_strip::select(app, first, tx));
                });
                idle(&mut host);
            }

            // Move into the sprung tab's listing (exercising `keep_alive_drag`) and release.
            host.runtime().pointer_move(400.0, 220.0);
            host.turn();
            host.runtime().pointer_up(400.0, 220.0);
            host.turn();
            idle(&mut host);
            wait_path(&mut host, &archive.join("todo.txt"), true);
            wait_path(&mut host, &root.join("todo.txt"), false);
            assert_eq!(tabs(host.app()).len(), 2);
            assert_eq!(
                tab_browser(host.app(), second).and_then(|b| b.active_location()),
                Some(Location::local(&archive))
            );
        },
    );
}

#[test]
fn dragging_folder_across_inactive_tab_onto_tabs_new_does_not_spring_tab() {
    hosted(
        MODULE,
        "dragging_folder_across_inactive_tab_onto_tabs_new_does_not_spring_tab",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);
            let first = shown_tab(host.app());

            let from = label_centre(&mut host, "documents");
            let new_btn = key_centre(&mut host, "header-new-tab");
            drag_steps(&mut host, from, new_btn, true);
            assert_eq!(tabs(host.app()).len(), 2);

            let second = shown_tab(host.app());
            host.runtime().update(move |app, tx| {
                assert!(crate::tab_strip::select(app, first, tx));
            });
            idle(&mut host);

            let from_pic = label_centre(&mut host, "pictures");
            drag_steps(&mut host, from_pic, (1156.0, 18.0), true);
            assert_eq!(tabs(host.app()).len(), 3);

            host.runtime().update(move |app, tx| {
                assert!(crate::tab_strip::select(app, second, tx));
            });
            idle(&mut host);
            host.runtime().update(move |app, tx| {
                assert!(crate::tab_strip::select(app, first, tx));
            });
            idle(&mut host);
            assert_eq!(shown_tab(host.app()), first);

            let from = label_centre(&mut host, "archive");
            let tabs_new = key_centre(&mut host, "tabs-new");
            drag_steps(&mut host, from, tabs_new, false);
            host.runtime().frame(0.8);
            host.turn();
            idle(&mut host);
            assert_eq!(
                shown_tab(host.app()),
                first,
                "dragging across an inactive tab to tabs-new must not spring the tab"
            );
            escape_and_release(&mut host, tabs_new);
            assert_eq!(tabs(host.app()).len(), 3);
            assert_eq!(shown_tab(host.app()), first);
        },
    );
}

#[test]
fn dragging_folder_back_over_itself_does_not_spring_open_while_other_folder_does() {
    hosted(
        MODULE,
        "dragging_folder_back_over_itself_does_not_spring_open_while_other_folder_does",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);

            let docs = label_centre(&mut host, "documents");
            let todo = label_centre(&mut host, "todo.txt");
            let archive = label_centre(&mut host, "archive");
            // Cross the drag threshold over a plain file so a slow tick cannot spring a folder.
            drag_steps(&mut host, docs, todo, false);
            // Return the held drag back over its own folder and dwell past the 750 ms spring delay.
            host.runtime().pointer_move(docs.0, docs.1);
            host.turn();
            host.runtime().frame(0.9);
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(root)),
                "returning a dragged folder over itself must not spring-open it"
            );

            // Moving over a different folder still spring-opens it once async descent completes.
            host.runtime().pointer_move(archive.0, archive.1);
            host.turn();
            host.runtime().frame(0.9);
            let wanted = Location::local(root.join("archive"));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(wanted.clone())
                }),
                "hovering a different folder must still spring-open it; active = {:?}",
                host.app().browser().active_location()
            );
            idle(&mut host);
            escape_and_release(&mut host, archive);
        },
    );
}

struct NarrowedDrop<'a> {
    source: &'a Path,
    dest: &'a Path,
    local_actions: Option<DropActions>,
    mods: Mods,
}

fn commit_narrowed_drop(host: &mut Offscreen, drop: NarrowedDrop<'_>) {
    let uri = file_uri(drop.source);
    let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY)
        .local(drop.local_actions.is_some())
        .uris(vec![uri.clone()]);
    let mut data = DropData::files(&[drop.source.to_path_buf()]);
    if let Some(actions) = drop.local_actions {
        data = data.local(DragPayload::new(vec![EntryId::new(1)], vec![uri]).actions(actions));
    }
    let dropped = Dropped::new(offer, data, drop.mods);
    let destination = Location::local(drop.dest);
    host.runtime().update(move |app, tx| {
        assert!(super::commit_file_drop(app, destination, &dropped, tx));
    });
    host.turn();
}

#[test]
fn in_app_same_volume_drop_keeps_move_when_offer_is_narrowed_to_copy() {
    hosted(
        MODULE,
        "in_app_same_volume_drop_keeps_move_when_offer_is_narrowed_to_copy",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive = root.join("archive");
            let documents = root.join("documents");
            open_listed(&mut host, root);

            // In-app drag offering COPY|MOVE whose platform offer was narrowed to COPY still moves.
            let moved = root.join("todo.txt");
            commit_narrowed_drop(
                &mut host,
                NarrowedDrop {
                    source: &moved,
                    dest: &archive,
                    local_actions: Some(DropActions::COPY | DropActions::MOVE),
                    mods: Mods::default(),
                },
            );
            wait_path(&mut host, &archive.join("todo.txt"), true);
            wait_path(&mut host, &moved, false);

            // Ctrl at drop still copies even when the in-app source offered COPY|MOVE.
            let ctrl_copied = root.join("readme.md");
            commit_narrowed_drop(
                &mut host,
                NarrowedDrop {
                    source: &ctrl_copied,
                    dest: &archive,
                    local_actions: Some(DropActions::COPY | DropActions::MOVE),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            wait_path(&mut host, &archive.join("readme.md"), true);
            assert!(ctrl_copied.exists());

            // An in-app source that offered COPY only still copies.
            commit_narrowed_drop(
                &mut host,
                NarrowedDrop {
                    source: &ctrl_copied,
                    dest: &documents,
                    local_actions: Some(DropActions::COPY),
                    mods: Mods::default(),
                },
            );
            wait_path(&mut host, &documents.join("readme.md"), true);
            assert!(ctrl_copied.exists());

            // An external drop narrowed/limited to COPY still copies.
            let external = archive.join("todo.txt");
            commit_narrowed_drop(
                &mut host,
                NarrowedDrop {
                    source: &external,
                    dest: &documents,
                    local_actions: None,
                    mods: Mods::default(),
                },
            );
            wait_path(&mut host, &documents.join("todo.txt"), true);
            assert!(external.exists());
        },
    );
}

fn ctrl_mods() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn shift_mods() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn set_cross_volume_strategy(host: &mut Offscreen, strategy: CrossVolumeDropStrategy) {
    let value = strategy.as_str();
    host.runtime().update(move |app, _| {
        shell::saved(app).change(move |saved| {
            saved.cross_volume_drop_strategy = value.to_owned();
        });
    });
    assert!(
        host.run_until(PATIENCE, |h| {
            shell::preferences(h.app()).cross_volume_drop_strategy == value
        }),
        "cross_volume_drop_strategy updated to {value}"
    );
    idle(host);
}

fn release_drop(host: &mut Offscreen, at: (f32, f32)) {
    host.runtime().pointer_up(at.0, at.1);
    host.turn();
    idle(host);
}

fn test_file_entry(name: &str, location: Location) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        display_name: name.to_owned(),
        native_name: name.into(),
        kind: EntryKind::File,
        is_hidden: false,
        listable: MetadataValue::Known(false),
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        size: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
    }
}

fn drag_with_mods(host: &mut Offscreen, labels: (&str, &str), start: Mods, drop: Mods) {
    host.modifiers(start);
    let from = label_centre(host, labels.0);
    let dest = label_centre(host, labels.1);
    drag_steps(host, from, dest, false);
    assert!(super::is_dragging(host.app()));
    if drop != start {
        host.modifiers(drop);
        host.turn();
    }
    release_drop(host, dest);
    host.modifiers(Mods::default());
}

#[test]
fn ctrl_held_at_drag_start_moves_when_released_and_copies_when_kept() {
    hosted(
        MODULE,
        "ctrl_held_at_drag_start_moves_when_released_and_copies_when_kept",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);

            // Ctrl held at drag start, released before same-volume drop -> moves.
            drag_with_mods(
                &mut host,
                ("todo.txt", "archive"),
                ctrl_mods(),
                Mods::default(),
            );
            wait_path(&mut host, &root.join("archive/todo.txt"), true);
            wait_path(&mut host, &root.join("todo.txt"), false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .with_column_entries(0, |entries| {
                            !entries.iter().any(|entry| entry.display_name == "todo.txt")
                        })
                        .unwrap_or(false)
                }),
                "column 0 refreshed after moving todo.txt"
            );
            idle(&mut host);

            // Ctrl held at drag start and kept through drop -> copies.
            drag_with_mods(
                &mut host,
                ("readme.md", "archive"),
                ctrl_mods(),
                ctrl_mods(),
            );
            wait_path(&mut host, &root.join("archive/readme.md"), true);
            assert!(root.join("readme.md").exists());
        },
    );
}

#[test]
fn shift_held_at_drag_start_follows_cross_volume_policy_when_released() {
    hosted(
        MODULE,
        "shift_held_at_drag_start_follows_cross_volume_policy_when_released",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);
            host.runtime().update(|app, _| {
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Different));
            });

            // Shift held at drag start, released before cross-volume drop under Ask -> prompts.
            set_cross_volume_strategy(&mut host, CrossVolumeDropStrategy::Ask);
            drag_with_mods(
                &mut host,
                ("todo.txt", "archive"),
                shift_mods(),
                Mods::default(),
            );
            assert!(
                drop_dialog::is_open(host.app()),
                "releasing Shift before a cross-volume drop under Ask must open Copy or move?"
            );
            assert!(root.join("todo.txt").exists());
            assert!(!root.join("archive/todo.txt").exists());
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.turn();
            idle(&mut host);
            assert!(!drop_dialog::is_open(host.app()));

            // Shift held at drag start, released before cross-volume drop under Copy -> copies.
            set_cross_volume_strategy(&mut host, CrossVolumeDropStrategy::Copy);
            drag_with_mods(
                &mut host,
                ("todo.txt", "archive"),
                shift_mods(),
                Mods::default(),
            );
            assert!(!drop_dialog::is_open(host.app()));
            wait_path(&mut host, &root.join("archive/todo.txt"), true);
            assert!(
                root.join("todo.txt").exists(),
                "releasing Shift before a cross-volume drop under Copy must preserve the source"
            );

            // Keeping Shift held through a cross-volume drop moves even under Ask.
            set_cross_volume_strategy(&mut host, CrossVolumeDropStrategy::Ask);
            drag_with_mods(
                &mut host,
                ("readme.md", "documents"),
                shift_mods(),
                shift_mods(),
            );
            assert!(!drop_dialog::is_open(host.app()));
            wait_path(&mut host, &root.join("documents/readme.md"), true);
            wait_path(&mut host, &root.join("readme.md"), false);
        },
    );
}

#[test]
fn non_movable_source_offers_copy_only_while_movable_source_offers_copy_and_move() {
    hosted(
        MODULE,
        "non_movable_source_offers_copy_only_while_movable_source_offers_copy_and_move",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);

            let movable = test_file_entry("todo.txt", Location::local(root.join("todo.txt")));
            let non_movable =
                test_file_entry("nested.txt", Location::uri("trash:///folder/nested.txt"));
            let archive = Location::local(root.join("archive"));

            let (movable_payload, _) =
                super::build_entries_payload(host.app(), std::slice::from_ref(&movable))
                    .expect("movable payload");
            assert_eq!(
                movable_payload.actions,
                DropActions::COPY | DropActions::MOVE,
                "movable entries must offer COPY|MOVE"
            );

            let (readonly_payload, _) =
                super::build_entries_payload(host.app(), std::slice::from_ref(&non_movable))
                    .expect("non-movable payload");
            assert_eq!(
                readonly_payload.actions,
                DropActions::COPY,
                "non-movable entries must offer COPY only"
            );

            // A mixed selection containing any non-movable entry also offers COPY only.
            let (mixed_payload, _) =
                super::build_entries_payload(host.app(), &[movable.clone(), non_movable.clone()])
                    .expect("mixed payload");
            assert_eq!(
                mixed_payload.actions,
                DropActions::COPY,
                "mixed selections with a non-movable entry must offer COPY only"
            );

            // Even with Shift held, a non-movable payload resolves to Copy, never Move.
            let offer = DropOffer::new(vec![URI_LIST.into()], readonly_payload.actions)
                .local(true)
                .uris(readonly_payload.uris);
            assert_eq!(
                super::drop_action(host.app(), &archive, &offer, shift_mods()),
                Some(DropAction::Copy)
            );
        },
    );
}

#[test]
fn external_offer_without_mods_honors_live_held_modifiers_on_hover_and_drop() {
    hosted(
        MODULE,
        "external_offer_without_mods_honors_live_held_modifiers_on_hover_and_drop",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive = root.join("archive");
            let documents = root.join("documents");
            open_listed(&mut host, root);

            // Direct adapter check: None falls back to held modifiers; Some overrides held.
            let todo_uri = file_uri(&root.join("todo.txt"));
            let uri_bytes = super::adapter::encode_uri_list(std::slice::from_ref(&todo_uri));
            let mut offer_none = P1Offer::for_test(
                vec![URI_LIST.to_owned()],
                P1Actions::COPY | P1Actions::MOVE,
                None,
            );
            offer_none
                .peeked
                .push((URI_LIST.to_owned(), uri_bytes.clone()));
            let data_none = P1Data::for_test(
                offer_none.clone(),
                vec![(URI_LIST.to_owned(), uri_bytes.clone())],
                P1Action::Copy,
            );
            assert_eq!(
                super::adapter::dropped_of_p1(&data_none, ctrl_mods()).mods,
                ctrl_mods(),
                "None offer.mods must fall back to live held modifiers"
            );
            let offer_explicit = P1Offer::for_test(
                vec![URI_LIST.to_owned()],
                P1Actions::COPY | P1Actions::MOVE,
                Some(shift_mods()),
            );
            let data_explicit = P1Data::for_test(
                offer_explicit,
                vec![(URI_LIST.to_owned(), uri_bytes.clone())],
                P1Action::Move,
            );
            assert_eq!(
                super::adapter::dropped_of_p1(&data_explicit, ctrl_mods()).mods,
                shift_mods(),
                "explicit offer.mods must take precedence over held fallback"
            );

            // End-to-end target_of check: same-volume external drop with Ctrl held copies.
            host.runtime().update(|app, _| {
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Same));
            });
            let archive_loc = Location::local(&archive);
            let choose_dest = archive_loc.clone();
            let commit_dest = archive_loc;
            let zone = DropZone::new(move |app: &mut crate::App, dropped, tx| {
                super::commit_file_drop(app, commit_dest.clone(), &dropped, tx);
            })
            .mime_types(&[URI_LIST])
            .action(move |app: &crate::App, offer, mods| {
                super::drop_action(app, &choose_dest, offer, mods)
            });
            let target = super::adapter::target_of(zone);

            host.modifiers(Mods::default());
            assert_eq!(
                target.choose_action_for_test(host.app(), &offer_none, None, None),
                Some(P1Action::Move),
                "without held modifiers, same-volume external offer chooses Move"
            );

            host.modifiers(ctrl_mods());
            assert_eq!(
                target.choose_action_for_test(host.app(), &offer_none, None, None),
                Some(P1Action::Copy),
                "with Ctrl held, None offer.mods must choose Copy"
            );
            let drop_copy = P1Data::for_test(
                offer_none.clone(),
                vec![(URI_LIST.to_owned(), uri_bytes)],
                P1Action::Copy,
            );
            let target_copy = target.clone();
            host.runtime().update(move |app, tx| {
                target_copy.deliver_for_test(app, drop_copy, tx);
            });
            host.turn();
            wait_path(&mut host, &archive.join("todo.txt"), true);
            assert!(
                root.join("todo.txt").exists(),
                "Ctrl held on external drop with offer.mods=None must copy, not move"
            );

            // Cross-volume external drop under Copy strategy with Shift held moves.
            host.runtime().update(|app, _| {
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Different));
            });
            set_cross_volume_strategy(&mut host, CrossVolumeDropStrategy::Copy);
            let docs_loc = Location::local(&documents);
            let choose_docs = docs_loc.clone();
            let commit_docs = docs_loc;
            let docs_zone = DropZone::new(move |app: &mut crate::App, dropped, tx| {
                super::commit_file_drop(app, commit_docs.clone(), &dropped, tx);
            })
            .mime_types(&[URI_LIST])
            .action(move |app: &crate::App, offer, mods| {
                super::drop_action(app, &choose_docs, offer, mods)
            });
            let docs_target = super::adapter::target_of(docs_zone);

            host.modifiers(Mods::default());
            assert_eq!(
                docs_target.choose_action_for_test(host.app(), &offer_none, None, None),
                Some(P1Action::Copy)
            );
            host.modifiers(shift_mods());
            assert_eq!(
                docs_target.choose_action_for_test(host.app(), &offer_none, None, None),
                Some(P1Action::Move),
                "with Shift held, cross-volume external offer with mods=None must choose Move"
            );
            let readme_uri = file_uri(&root.join("readme.md"));
            let readme_bytes = super::adapter::encode_uri_list(std::slice::from_ref(&readme_uri));
            let drop_move = P1Data::for_test(
                offer_none,
                vec![(URI_LIST.to_owned(), readme_bytes)],
                P1Action::Move,
            );
            host.runtime().update(move |app, tx| {
                docs_target.deliver_for_test(app, drop_move, tx);
            });
            host.turn();
            host.modifiers(Mods::default());
            wait_path(&mut host, &documents.join("readme.md"), true);
            wait_path(&mut host, &root.join("readme.md"), false);
        },
    );
}

#[test]
fn wiring_repick_forwards_to_windowed_dnd() {
    hosted(
        MODULE,
        "wiring_repick_forwards_to_windowed_dnd",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);
            set_cross_volume_strategy(&mut host, CrossVolumeDropStrategy::Copy);

            let p1 = P1Dnd::new();
            let bind_p1 = p1.clone();
            host.runtime().update(move |app, _| {
                super::bind(app, bind_p1);
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Different));
            });
            idle(&mut host);

            let outside = tempfile::tempdir().expect("outside dir");
            let external = outside.path().join("note.txt");
            std::fs::write(&external, "hi").expect("external file");
            let target = label_centre(&mut host, "archive");
            let uri = file_uri(&external);
            let mut offer = P1Offer::for_test(
                vec![URI_LIST.to_owned()],
                P1Actions::COPY | P1Actions::MOVE,
                Some(Mods::default()),
            );
            offer.peeked.push((
                URI_LIST.to_owned(),
                super::adapter::encode_uri_list(std::slice::from_ref(&uri)),
            ));

            let mut statuses = None;
            host.runtime().update(|app, tx| {
                statuses = Some(p1.enter_for_test(offer.clone(), target, app, tx));
            });
            host.turn();
            let statuses = statuses.expect("enter_for_test statuses");
            assert_eq!(
                statuses
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last()
                    .and_then(|(_, action)| *action),
                Some(P1Action::Copy),
                "cross-volume external drag starts with Copy status"
            );

            // Flip volume relation without pointer motion and invoke `dnd::repick`.
            host.runtime().update(|app, tx| {
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Same));
                super::repick(app, tx);
            });
            host.turn();
            assert_eq!(
                statuses
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last()
                    .and_then(|(_, action)| *action),
                Some(P1Action::Move),
                "windowed dnd::repick must immediately recompute port.status to Move"
            );
        },
    );
}

#[test]
fn wiring_repick_keeps_in_window_working() {
    hosted(
        MODULE,
        "wiring_repick_keeps_in_window_working",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            open_listed(&mut host, root);

            let from = label_centre(&mut host, "todo.txt");
            let trash = label_centre(&mut host, "Trash");
            let trash_site = SidebarDropSite::Item(ItemId::Place("trash".to_owned()));
            drag_steps(&mut host, from, trash, false);
            assert!(super::is_dragging(host.app()));
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(trash_site.clone(), DropHover::Accepting)),
                "dragging a file over Trash accepts before a modal blocks drops"
            );

            host.runtime().update(|app, tx| {
                error_dialog::show(app, DialogError::new("Blocked", "modal active"));
                super::repick(app, tx);
            });
            host.turn();
            assert_eq!(
                host.app().sidebar.drop_over(),
                Some(&(trash_site, DropHover::Rejecting)),
                "in-window dnd::repick must immediately update hover to Rejecting without pointer motion"
            );
            escape_and_release(&mut host, trash);
        },
    );
}

struct RunningDragGuard;

impl RunningDragGuard {
    fn set(payload: DragPayload) -> Self {
        super::adapter::set_running(Some(payload));
        Self
    }
}

impl Drop for RunningDragGuard {
    fn drop(&mut self) {
        super::adapter::set_running(None);
    }
}

fn bind_windowed(host: &mut Offscreen) -> P1Dnd<crate::App> {
    let p1 = P1Dnd::new();
    let bind_p1 = p1.clone();
    host.runtime().update(move |app, _| {
        super::bind(app, bind_p1);
    });
    idle(host);
    p1
}

fn enter_incoming(host: &mut Offscreen, p1: &P1Dnd<crate::App>, offer: P1Offer, at: (f32, f32)) {
    let p1 = p1.clone();
    host.runtime().update(move |app, tx| {
        let _ = p1.enter_for_test(offer, at, app, tx);
    });
    host.turn();
}

fn leave_incoming(host: &mut Offscreen, p1: &P1Dnd<crate::App>) {
    let p1 = p1.clone();
    host.runtime().update(move |app, tx| {
        p1.leave_for_test(app, tx);
    });
    host.turn();
    idle(host);
}

fn dwell(host: &mut Offscreen, secs: f64) {
    host.runtime().frame(secs);
    host.turn();
}

fn external_file_offer(path: &Path, actions: P1Actions, serial: u64) -> P1Offer {
    let uri = file_uri(path);
    let mut offer = P1Offer::for_test(vec![URI_LIST.to_owned()], actions, Some(Mods::default()));
    offer.serial = serial;
    offer.peeked.push((
        URI_LIST.to_owned(),
        super::adapter::encode_uri_list(std::slice::from_ref(&uri)),
    ));
    offer
}

fn wait_active_location(host: &mut Offscreen, expected: &Location, why: &str) {
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(expected)
        }),
        "{why}; active = {:?}",
        host.app().browser().active_location()
    );
    idle(host);
}

fn show_view(host: &mut Offscreen, id: &'static str) {
    host.runtime().update(move |app, tx| {
        if shell::shown_view(app).is_none_or(|v| !(v.shows)(id)) {
            assert!(shell::show_view(app, id, tx), "show view `{id}`");
        }
    });
    idle(host);
}

#[test]
fn external_file_drag_spring_opens_folders_in_all_views_and_sidebar_and_leave_cancels() {
    hosted(
        MODULE,
        "external_file_drag_spring_opens_folders_in_all_views_and_sidebar_and_leave_cancels",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let root_loc = Location::local(root);
            let archive_loc = Location::local(root.join("archive"));
            let p1 = bind_windowed(&mut host);
            open_listed(&mut host, root);

            let outside = tempfile::tempdir().expect("outside dir");
            let external = outside.path().join("note.txt");
            std::fs::write(&external, "hello").expect("external file");

            // Leaving before the 750 ms spring delay must cancel the timer immediately.
            let archive_pos = label_centre(&mut host, "archive");
            enter_incoming(
                &mut host,
                &p1,
                external_file_offer(&external, P1Actions::COPY | P1Actions::MOVE, 10),
                archive_pos,
            );
            assert!(!super::is_dragging(host.app()));
            assert!(super::has_incoming_drag(host.app()));
            dwell(&mut host, 0.4);
            leave_incoming(&mut host, &p1);
            assert!(!super::has_incoming_drag(host.app()));
            dwell(&mut host, 0.9);
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root_loc.clone()),
                "leaving before 750 ms must disarm spring-loading"
            );

            // External file drag spring-opens a folder row in Columns, List, and Icons views.
            for (idx, view) in ["columns", "list", "icons"].into_iter().enumerate() {
                show_view(&mut host, view);
                open_listed(&mut host, root);
                let target = label_centre(&mut host, "archive");
                enter_incoming(
                    &mut host,
                    &p1,
                    external_file_offer(
                        &external,
                        P1Actions::COPY | P1Actions::MOVE,
                        20 + idx as u64,
                    ),
                    target,
                );
                dwell(&mut host, 0.9);
                wait_active_location(
                    &mut host,
                    &archive_loc,
                    &format!("external file drag must spring-open folder row in {view} view"),
                );
                leave_incoming(&mut host, &p1);
            }

            // External file drag spring-opens a sidebar place (Home).
            show_view(&mut host, "columns");
            open_listed(&mut host, root);
            let home_loc = host
                .app()
                .sidebar
                .item_location(&ItemId::Place("home".to_owned()))
                .cloned()
                .expect("Home sidebar place");
            let home_pos = label_centre(&mut host, "Home");
            enter_incoming(
                &mut host,
                &p1,
                external_file_offer(&external, P1Actions::COPY | P1Actions::MOVE, 30),
                home_pos,
            );
            dwell(&mut host, 0.9);
            wait_active_location(
                &mut host,
                &home_loc,
                "external file drag must spring-open sidebar place",
            );
            leave_incoming(&mut host, &p1);
        },
    );
}

#[test]
fn external_content_drags_spring_open_folder_row_and_sidebar_item() {
    hosted(
        MODULE,
        "external_content_drags_spring_open_folder_row_and_sidebar_item",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive_loc = Location::local(root.join("archive"));
            let p1 = bind_windowed(&mut host);
            open_listed(&mut host, root);
            let home_loc = host
                .app()
                .sidebar
                .item_location(&ItemId::Place("home".to_owned()))
                .cloned()
                .expect("Home sidebar place");

            let web_url = "https://example.com/photo.png".to_owned();
            let mut url_offer = P1Offer::for_test(
                vec![URI_LIST.to_owned()],
                P1Actions::COPY,
                Some(Mods::default()),
            );
            url_offer.peeked.push((
                URI_LIST.to_owned(),
                super::adapter::encode_uri_list(std::slice::from_ref(&web_url)),
            ));

            let cases = [
                (
                    "image/png",
                    P1Offer::for_test(
                        vec!["image/png".to_owned()],
                        P1Actions::COPY,
                        Some(Mods::default()),
                    ),
                ),
                (
                    "text/plain",
                    P1Offer::for_test(
                        vec!["text/plain".to_owned()],
                        P1Actions::COPY,
                        Some(Mods::default()),
                    ),
                ),
                ("web URL", url_offer),
            ];

            for (idx, (label, mut offer)) in cases.into_iter().enumerate() {
                open_listed(&mut host, root);
                offer.serial = 100 + idx as u64 * 2;
                let archive_pos = label_centre(&mut host, "archive");
                enter_incoming(&mut host, &p1, offer.clone(), archive_pos);
                dwell(&mut host, 0.9);
                wait_active_location(
                    &mut host,
                    &archive_loc,
                    &format!("external {label} drag must spring-open folder row"),
                );
                leave_incoming(&mut host, &p1);

                open_listed(&mut host, root);
                offer.serial = 101 + idx as u64 * 2;
                let home_pos = label_centre(&mut host, "Home");
                enter_incoming(&mut host, &p1, offer, home_pos);
                dwell(&mut host, 0.9);
                wait_active_location(
                    &mut host,
                    &home_loc,
                    &format!("external {label} drag must spring-open sidebar place"),
                );
                leave_incoming(&mut host, &p1);
            }
        },
    );
}

#[test]
fn cross_window_drag_springs_folders_and_sidebar_while_blocking_self_or_descendant() {
    hosted(
        MODULE,
        "cross_window_drag_springs_folders_and_sidebar_while_blocking_self_or_descendant",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let root_loc = Location::local(root);
            let archive_path = root.join("archive");
            let archive_loc = Location::local(&archive_path);
            let p1 = bind_windowed(&mut host);
            open_listed(&mut host, root);

            let home_loc = host
                .app()
                .sidebar
                .item_location(&ItemId::Place("home".to_owned()))
                .cloned()
                .expect("Home sidebar place");
            let home_path = home_loc
                .native_path()
                .expect("Home native path")
                .to_path_buf();

            let local_offer = |serial| {
                let mut offer = P1Offer::for_test(
                    vec![URI_LIST.to_owned()],
                    P1Actions::COPY | P1Actions::MOVE,
                    Some(Mods::default()),
                );
                offer.local = true;
                offer.serial = serial;
                offer
            };

            // 1. Cross-window file drag from Window 1 spring-opens a folder row in Window 2.
            {
                let todo_uri = file_uri(&root.join("todo.txt"));
                let _guard =
                    RunningDragGuard::set(DragPayload::new(vec![EntryId::new(1)], vec![todo_uri]));
                let archive_pos = label_centre(&mut host, "archive");
                enter_incoming(&mut host, &p1, local_offer(200), archive_pos);
                assert!(!super::is_dragging(host.app()));
                assert!(super::has_incoming_drag(host.app()));
                dwell(&mut host, 0.9);
                wait_active_location(
                    &mut host,
                    &archive_loc,
                    "cross-window drag must spring-open a hovered folder row",
                );
                leave_incoming(&mut host, &p1);
            }

            // 2. Cross-window same-parent no-op drag (file inside Home hovered over Home in
            //    sidebar) still spring-opens Home so the user can drop into its children.
            {
                open_listed(&mut host, root);
                let home_file = home_path.join("in-home.txt");
                std::fs::write(&home_file, "x").expect("home file");
                let _guard = RunningDragGuard::set(DragPayload::new(
                    vec![EntryId::new(2)],
                    vec![file_uri(&home_file)],
                ));
                let home_pos = label_centre(&mut host, "Home");
                enter_incoming(&mut host, &p1, local_offer(201), home_pos);
                assert_eq!(
                    host.app().sidebar.drop_over(),
                    Some(&(
                        SidebarDropSite::Item(ItemId::Place("home".to_owned())),
                        DropHover::Rejecting,
                    )),
                    "same-parent sidebar hover rejects the direct drop"
                );
                dwell(&mut host, 0.9);
                wait_active_location(
                    &mut host,
                    &home_loc,
                    "cross-window same-parent no-op drag must still spring-open sidebar folder",
                );
                leave_incoming(&mut host, &p1);
            }

            // 3. Cross-window self-or-descendant drag: dragging Home (or its parent) over Home
            //    in Window 2's sidebar must NOT spring-open Home.
            for (idx, dragged) in [
                home_path.clone(),
                home_path.parent().expect("home parent").to_path_buf(),
            ]
            .into_iter()
            .enumerate()
            {
                open_listed(&mut host, root);
                let _guard = RunningDragGuard::set(DragPayload::new(
                    vec![EntryId::new(3 + idx as u64)],
                    vec![file_uri(&dragged)],
                ));
                let home_pos = label_centre(&mut host, "Home");
                enter_incoming(&mut host, &p1, local_offer(210 + idx as u64), home_pos);
                dwell(&mut host, 0.9);
                idle(&mut host);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(root_loc.clone()),
                    "cross-window drag of self or ancestor must not spring-open sidebar target"
                );
                leave_incoming(&mut host, &p1);
            }

            // 4. Cross-window drag of `archive` over `archive` row must NOT spring-open it.
            {
                open_listed(&mut host, root);
                let _guard = RunningDragGuard::set(DragPayload::new(
                    vec![EntryId::new(9)],
                    vec![file_uri(&archive_path)],
                ));
                let archive_pos = label_centre(&mut host, "archive");
                enter_incoming(&mut host, &p1, local_offer(220), archive_pos);
                dwell(&mut host, 0.9);
                idle(&mut host);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(root_loc),
                    "cross-window drag of a folder over itself must not spring-open it"
                );
                leave_incoming(&mut host, &p1);
            }
        },
    );
}

#[test]
fn non_springable_targets_and_refused_external_offers_do_not_spring_open() {
    hosted(
        MODULE,
        "non_springable_targets_and_refused_external_offers_do_not_spring_open",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let root_loc = Location::local(root);
            let p1 = bind_windowed(&mut host);
            open_listed(&mut host, root);

            let outside = tempfile::tempdir().expect("outside dir");
            let external = outside.path().join("note.txt");
            std::fs::write(&external, "hello").expect("external file");

            let home_path = host
                .app()
                .sidebar
                .item_location(&ItemId::Place("home".to_owned()))
                .and_then(|loc| loc.native_path())
                .expect("Home native path")
                .to_path_buf();

            let archive_pos = label_centre(&mut host, "archive");
            let home_pos = label_centre(&mut host, "Home");
            let trash_pos = label_centre(&mut host, "Trash");

            // 1. Trash in sidebar never spring-opens.
            enter_incoming(
                &mut host,
                &p1,
                external_file_offer(&external, P1Actions::COPY | P1Actions::MOVE, 300),
                trash_pos,
            );
            dwell(&mut host, 0.9);
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root_loc.clone()),
                "Trash must never spring-open on external drag"
            );
            leave_incoming(&mut host, &p1);

            // 2. Unsupported MIME type never spring-opens folder rows or sidebar items.
            let mut unsupported = P1Offer::for_test(
                vec!["application/x-strata-unsupported".to_owned()],
                P1Actions::COPY,
                Some(Mods::default()),
            );
            for (idx, (name, pos)) in [("folder row", archive_pos), ("sidebar Home", home_pos)]
                .into_iter()
                .enumerate()
            {
                unsupported.serial = 310 + idx as u64;
                enter_incoming(&mut host, &p1, unsupported.clone(), pos);
                dwell(&mut host, 0.9);
                idle(&mut host);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(root_loc.clone()),
                    "unsupported MIME offer over {name} must not spring-open"
                );
                leave_incoming(&mut host, &p1);
            }

            // 3. File offers with empty or link-only actions never spring-open.
            for (idx, actions) in [P1Actions::NONE, P1Actions::LINK].into_iter().enumerate() {
                for (target_idx, (name, pos)) in
                    [("folder row", archive_pos), ("sidebar Home", home_pos)]
                        .into_iter()
                        .enumerate()
                {
                    let serial = 320 + idx as u64 * 2 + target_idx as u64;
                    enter_incoming(
                        &mut host,
                        &p1,
                        external_file_offer(&external, actions, serial),
                        pos,
                    );
                    dwell(&mut host, 0.9);
                    idle(&mut host);
                    assert_eq!(
                        host.app().browser().active_location(),
                        Some(root_loc.clone()),
                        "file offer with {actions:?} over {name} must not spring-open"
                    );
                    leave_incoming(&mut host, &p1);
                }
            }

            // 4. External file drag of Home itself (via peeked URI_LIST) must not spring-open Home.
            enter_incoming(
                &mut host,
                &p1,
                external_file_offer(&home_path, P1Actions::COPY | P1Actions::MOVE, 330),
                home_pos,
            );
            dwell(&mut host, 0.9);
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root_loc.clone()),
                "external drag of Home over sidebar Home must not spring-open"
            );
            leave_incoming(&mut host, &p1);

            // 5. An open modal blocks spring-loading for external drags.
            host.runtime().update(|app, _| {
                error_dialog::show(app, DialogError::new("Blocked", "modal active"));
            });
            host.turn();
            for (idx, (name, pos)) in [("folder row", archive_pos), ("sidebar Home", home_pos)]
                .into_iter()
                .enumerate()
            {
                enter_incoming(
                    &mut host,
                    &p1,
                    external_file_offer(
                        &external,
                        P1Actions::COPY | P1Actions::MOVE,
                        340 + idx as u64,
                    ),
                    pos,
                );
                dwell(&mut host, 0.9);
                idle(&mut host);
                assert_eq!(
                    host.app().browser().active_location(),
                    Some(root_loc.clone()),
                    "open modal must block external drag spring-loading over {name}"
                );
                leave_incoming(&mut host, &p1);
            }
        },
    );
}

#[test]
fn dnd_hit_testing_succeeds_at_rest_and_while_motion_layer_is_playing() {
    hosted(
        MODULE,
        "dnd_hit_testing_succeeds_at_rest_and_while_motion_layer_is_playing",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            std::fs::write(root.join("at-rest.txt"), "move at rest").expect("write at-rest");
            std::fs::write(root.join("ephemeral.txt"), "gone soon").expect("write ephemeral");
            open_listed(&mut host, root);

            // 1. At rest, `c23-motion` is not mounted and in-window DnD resolves targets normally.
            assert!(
                !host.elements().iter().any(|el| {
                    !el.exiting && el.key.as_deref() == Some(strata_components::motion::LAYER)
                }),
                "motion layer must not be mounted at rest"
            );
            let from = label_centre(&mut host, "at-rest.txt");
            let dest = label_centre(&mut host, "documents");
            drag_steps(&mut host, from, dest, true);
            wait_path(&mut host, &root.join("documents/at-rest.txt"), true);
            wait_path(&mut host, &root.join("at-rest.txt"), false);

            // 2. Start a permanent-delete dissolve so `c23-motion` IS actively mounted over the window.
            let ephemeral = Location::local(root.join("ephemeral.txt"));
            let held =
                std::rc::Rc::new(strata_fs::test_support::operations::HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            host.runtime().update({
                let ephemeral = ephemeral.clone();
                move |app, tx| {
                    let id = shell::id_of(app, &ephemeral);
                    let view = shell::shown_view(app).expect("shown view");
                    (view.rows.select_only)(app, (0, id), tx);
                    if let Some(focus) = shell::view_focus(app).map(str::to_owned) {
                        tx.focus(focus, true);
                    }
                }
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Delete,
                    mods: Mods {
                        shift: true,
                        ..Mods::default()
                    },
                },
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.elements().iter().any(|el| {
                        !el.exiting
                            && el
                                .key
                                .as_deref()
                                .is_some_and(|k| k.starts_with("delete-confirm-"))
                    })
                }),
                "delete confirmation dialog opened"
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            host.runtime().frame(1.0 / 60.0);
            host.runtime().frame(1.0 / 60.0);
            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("permanent delete started");
            held.emit(
                req_id,
                strata_fs::services::OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![ephemeral],
                },
            );
            host.runtime().frame(1.0 / 60.0);
            host.runtime().frame(1.0 / 60.0);
            assert!(
                host.app().motion.is_dissolving(),
                "dissolve animation is active"
            );
            assert!(
                host.elements().iter().any(|el| {
                    !el.exiting && el.key.as_deref() == Some(strata_components::motion::LAYER)
                }),
                "c23-motion is mounted while animation plays"
            );

            // Wait for the delete confirmation dialog's close fade (~300 ms) to finish while the
            // 560 ms dissolve remains actively playing on `c23-motion`.
            for _ in 0..17 {
                host.runtime().frame(1.0 / 60.0);
            }
            assert!(
                host.app().motion.is_dissolving(),
                "dissolve animation is still active after dialog close finishes"
            );
            assert!(
                host.elements().iter().any(|el| {
                    !el.exiting && el.key.as_deref() == Some(strata_components::motion::LAYER)
                }),
                "c23-motion is still mounted while dissolve plays"
            );

            // Restore the local operation provider so the DnD move executes on disk while the
            // dissolve remains active on `c23-motion`.
            host.app()
                .browser()
                .set_operation_provider(std::rc::Rc::new(
                    strata_fs::adapters::LocalOperationProvider,
                ));

            let from = label_centre(&mut host, "todo.txt");
            let dest = label_centre(&mut host, "archive");
            host.runtime().pointer_move(from.0, from.1);
            host.runtime().frame(1.0 / 60.0);
            host.runtime().pointer_down(from.0, from.1);
            host.runtime().frame(1.0 / 60.0);
            for step in 1..=6 {
                let t = step as f32 / 6.0;
                let x = from.0 + (dest.0 - from.0) * t;
                let y = from.1 + (dest.1 - from.1) * t;
                host.runtime().pointer_move(x, y);
                host.runtime().frame(1.0 / 60.0);
            }
            assert!(
                host.app().motion.is_dissolving(),
                "motion layer is still actively playing during drag and drop"
            );
            host.runtime().pointer_up(dest.0, dest.1);
            host.runtime().frame(1.0 / 60.0);

            wait_path(&mut host, &root.join("archive/todo.txt"), true);
            wait_path(&mut host, &root.join("todo.txt"), false);
        },
    );
}

#[test]
fn content_drop_hover_accepts_image_with_non_file_or_credentialed_uris_and_refuses_mixed_or_remote()
{
    hosted(
        MODULE,
        "content_drop_hover_accepts_image_with_non_file_or_credentialed_uris_and_refuses_mixed_or_remote",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive = Location::local(root.join("archive"));
            let remote = Location::uri("sftp://host.example/share");
            let todo_uri = file_uri(&root.join("todo.txt"));
            open_listed(&mut host, root);
            host.runtime().update(|app, _| {
                app.dnd
                    .volumes
                    .set_test_relation(Some(FsVolumeRelation::Same));
            });

            let offer = |mimes: &[&'static str], uris: Vec<String>| {
                let mimes: Vec<std::borrow::Cow<'static, str>> =
                    mimes.iter().map(|&m| m.into()).collect();
                DropOffer::new(mimes, DropActions::COPY | DropActions::MOVE).uris(uris)
            };

            let data_uri = "data:image/png;base64,iVBORw0KGgo=".to_owned();
            let credentialed = "https://user:pass@example.com/pic.png".to_owned();
            let web_url = "https://example.com/pic.png".to_owned();
            let named_bin = "application/octet-stream;name=\"foo.bin\"";

            let cases: Vec<(&str, &Location, DropOffer, Option<DropAction>)> = vec![
                (
                    "image/png with data: URI into local folder",
                    &archive,
                    offer(&[URI_LIST, "image/png"], vec![data_uri.clone()]),
                    Some(DropAction::Copy),
                ),
                (
                    "image/png with credentialed web URL into local folder",
                    &archive,
                    offer(&[URI_LIST, "image/png"], vec![credentialed.clone()]),
                    Some(DropAction::Copy),
                ),
                (
                    "application/octet-stream;name with data: URI into local folder",
                    &archive,
                    offer(&[URI_LIST, named_bin], vec![data_uri.clone()]),
                    Some(DropAction::Copy),
                ),
                (
                    "application/octet-stream;name with credentialed URL into local folder",
                    &archive,
                    offer(&[URI_LIST, named_bin], vec![credentialed.clone()]),
                    Some(DropAction::Copy),
                ),
                (
                    "mixed file + web URI list is refused even with image/png",
                    &archive,
                    offer(
                        &[URI_LIST, "image/png"],
                        vec![web_url.clone(), todo_uri.clone()],
                    ),
                    None,
                ),
                (
                    "mixed file + data URI list is refused even with image/png",
                    &archive,
                    offer(
                        &[URI_LIST, "image/png"],
                        vec![data_uri.clone(), todo_uri.clone()],
                    ),
                    None,
                ),
                (
                    "image/png with data: URI into remote folder is refused",
                    &remote,
                    offer(&[URI_LIST, "image/png"], vec![data_uri.clone()]),
                    None,
                ),
                (
                    "image/png with credentialed URL into remote folder is refused",
                    &remote,
                    offer(&[URI_LIST, "image/png"], vec![credentialed.clone()]),
                    None,
                ),
                (
                    "credentialed URL with text/plain only (no image) is refused",
                    &archive,
                    offer(&[URI_LIST, "text/plain"], vec![credentialed]),
                    None,
                ),
                (
                    "in-app local drag with data: URI and image/png is refused",
                    &archive,
                    offer(&[URI_LIST, "image/png"], vec![data_uri]).local(true),
                    None,
                ),
                (
                    "real local file alongside image/png keeps file move semantics",
                    &archive,
                    offer(&[URI_LIST, "image/png"], vec![todo_uri]),
                    Some(DropAction::Move),
                ),
                (
                    "normal web link into local folder copies",
                    &archive,
                    offer(&[URI_LIST], vec![web_url.clone()]),
                    Some(DropAction::Copy),
                ),
                (
                    "normal web link into remote folder is refused",
                    &remote,
                    offer(&[URI_LIST], vec![web_url]),
                    None,
                ),
            ];

            for (label, destination, offer, expected) in cases {
                assert_eq!(
                    super::drop_action(host.app(), destination, &offer, Mods::default()),
                    expected,
                    "{label}"
                );
            }
        },
    );
}

#[test]
fn tab_drop_policy_allows_only_external_image_drops_under_a_modal_without_running_before() {
    hosted(
        MODULE,
        "tab_drop_policy_allows_only_external_image_drops_under_a_modal_without_running_before",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            let archive = Location::local(root.join("archive"));
            let remote = Location::uri("sftp://host.example/share");
            let trash = Location::uri("trash:///");
            open_listed(&mut host, root);

            host.runtime().update(|app, _| {
                error_dialog::show(app, DialogError::new("Blocked", "modal active"));
            });
            idle(&mut host);
            assert!(shell::modal_open(host.app()));

            let offer = |mimes: &[&str], uris: Option<Vec<String>>| {
                let mimes: Vec<std::borrow::Cow<'static, str>> =
                    mimes.iter().map(|&m| m.to_owned().into()).collect();
                let mut o = DropOffer::new(mimes, DropActions::COPY | DropActions::MOVE);
                if let Some(uris) = uris {
                    o = o.uris(uris);
                }
                o
            };

            let todo_uri = file_uri(&root.join("todo.txt"));
            let web_url = "https://example.com/pic.png".to_owned();
            let cases = [
                (
                    "external image/png on local tab copies",
                    &archive,
                    offer(&["image/png"], None),
                    Some(DropAction::Copy),
                ),
                (
                    "browser file contents image on local tab copies",
                    &archive,
                    offer(&["application/octet-stream;name=\"pic.png\""], None),
                    Some(DropAction::Copy),
                ),
                (
                    "web link alongside image/png on local tab copies",
                    &archive,
                    offer(&[URI_LIST, "image/png"], Some(vec![web_url.clone()])),
                    Some(DropAction::Copy),
                ),
                (
                    "real file alongside image/png stays blocked",
                    &archive,
                    offer(&[URI_LIST, "image/png"], Some(vec![todo_uri])),
                    None,
                ),
                (
                    "plain text without image stays blocked",
                    &archive,
                    offer(&["text/plain"], None),
                    None,
                ),
                (
                    "web link without image stays blocked",
                    &archive,
                    offer(&[URI_LIST], Some(vec![web_url])),
                    None,
                ),
                (
                    "in-app local image offer stays blocked",
                    &archive,
                    offer(&["image/png"], None).local(true),
                    None,
                ),
                (
                    "external image/png on remote tab stays blocked",
                    &remote,
                    offer(&["image/png"], None),
                    None,
                ),
                (
                    "external image/png on Trash tab stays blocked",
                    &trash,
                    offer(&["image/png"], None),
                    None,
                ),
            ];

            for (label, destination, offer, expected) in cases {
                assert_eq!(
                    super::tab_drop_action(host.app(), destination, &offer, Mods::default()),
                    expected,
                    "{label}"
                );
                assert_eq!(
                    super::drop_action(host.app(), destination, &offer, Mods::default()),
                    None,
                    "non-tab drop_action stays blocked under modal ({label})"
                );
            }

            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_pixel(2, 2, image::Rgb([10, 200, 90]))
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("encode png");
            let dropped = Dropped::new(
                offer(&["image/png"], None),
                DropData::new(vec![DropItem::new("image/png", png.into_inner())]),
                Mods::default(),
            );

            // Standard FileDrop (without allow_modal_image) still rejects under modal.
            let mut non_tab_ran = false;
            host.runtime().update(|app, tx| {
                non_tab_ran = super::commit_file_drop(app, archive.clone(), &dropped, tx);
            });
            assert!(!non_tab_ran, "non-tab commit_file_drop rejects under modal");

            // Tab FileDrop (with allow_modal_image) commits while skipping `before`.
            let before_called = std::rc::Rc::new(std::cell::Cell::new(false));
            let flag = std::rc::Rc::clone(&before_called);
            let mut tab_ran = false;
            host.runtime().update(|app, tx| {
                let drop = super::FileDrop::to(archive.clone())
                    .allow_modal_image()
                    .before(move |_, _| flag.set(true));
                tab_ran = super::commit(app, drop, &dropped, tx);
            });
            assert!(tab_ran, "tab FileDrop commits external image under modal");
            assert!(
                !before_called.get(),
                "tab FileDrop must skip `before` (tab selection) while modal is open"
            );
        },
    );
}

#[test]
fn animated_dialog_closing_shield_does_not_block_dnd_at_startup_or_after_close() {
    hosted(
        MODULE,
        "animated_dialog_closing_shield_does_not_block_dnd_at_startup_or_after_close",
        |mut host| {
            let dir = fixture();
            let root = dir.path();
            std::fs::write(root.join("second.txt"), "second\n").expect("second.txt");
            open_listed(&mut host, root);
            assert!(
                host.app().look.animations,
                "test requires interface animations enabled"
            );

            let has_shield = |host: &Offscreen| {
                host.runtime_ref().elements().iter().any(|el| {
                    el.key.as_deref() == Some(strata_components::dialog::CLOSING_SHIELD_KEY)
                })
            };
            assert!(
                !has_shield(&host),
                "no closing shield may mount at startup before any dialog opens"
            );

            // At startup with animations enabled, dragging a file into a folder succeeds.
            let from = label_centre(&mut host, "todo.txt");
            let dest = label_centre(&mut host, "archive");
            drag_steps(&mut host, from, dest, true);
            wait_path(&mut host, &root.join("archive/todo.txt"), true);
            wait_path(&mut host, &root.join("todo.txt"), false);

            let dest = label_centre(&mut host, "documents");
            let pick_top = |host: &mut Offscreen, at: (f32, f32)| -> Option<String> {
                let picked_path = std::rc::Rc::new(std::cell::RefCell::new(None));
                let out = std::rc::Rc::clone(&picked_path);
                host.runtime().update(move |_, tx| {
                    tx.elements_at_with(
                        at.0,
                        at.1,
                        rune::Pick::new().transparent(true),
                        move |_: &mut crate::App, picked: Vec<rune::Picked>, _| {
                            *out.borrow_mut() = strata_platform::dnd::top_target(&picked)
                                .map(|p| p.path().to_owned());
                        },
                    );
                });
                let _ = host.step_virtual(1.0 / 60.0);
                picked_path.borrow().clone()
            };

            // While an animated modal dialog is open, its backdrop/layer blocks drops underneath.
            host.runtime().update(|app, _| {
                error_dialog::show(app, DialogError::new("Failed", "Disk full"));
            });
            for _ in 0..20 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            assert!(
                has_shield(&host),
                "closing shield arms behind open animated dialog"
            );
            let while_open = pick_top(&mut host, dest);
            assert!(
                while_open
                    .as_deref()
                    .is_some_and(|p| p.contains("error-layer") || p.contains("dialog-backdrop")),
                "open modal must still block drop targets underneath, got {while_open:?}"
            );

            // Dismiss the modal and verify mid-close that `pass_through` keeps the mounted
            // closing shield transparent to DnD `top_target` hit-testing.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            let _ = host.step_virtual(0.02);
            assert!(
                has_shield(&host),
                "closing shield remains mounted during exit fade"
            );
            let while_closing = pick_top(&mut host, dest);
            assert!(
                while_closing
                    .as_deref()
                    .is_none_or(|p| { !p.contains(strata_components::dialog::CLOSING_SHIELD_KEY) }),
                "mounted closing shield must be marked DnD pass_through, got {while_closing:?}"
            );

            // Once the exit animation finishes, the shield unmounts cleanly and DnD succeeds again.
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            assert!(
                !has_shield(&host),
                "closing shield must unmount once exit animation settles"
            );
            let from = label_centre(&mut host, "second.txt");
            let dest = label_centre(&mut host, "documents");
            drag_steps(&mut host, from, dest, true);
            wait_path(&mut host, &root.join("documents/second.txt"), true);
            wait_path(&mut host, &root.join("second.txt"), false);
        },
    );
}
