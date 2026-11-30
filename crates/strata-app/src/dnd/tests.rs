// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_components::{
    contract::{
        EntryId,
        dnd::{
            DragPayload, DropAction, DropActions, DropData, DropHover, DropOffer, DropZone,
            Dropped, URI_LIST, file_uri,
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
