// SPDX-License-Identifier: MIT

use rune::{ElementInfo, Key, KeyEvent, Mods, PointerEvent};
use strata_components::{
    collection::element::DropOver,
    contract::dnd::{
        DropAction, DropActions, DropData, DropHover, DropItem, DropOffer, Dropped, URI_LIST,
    },
};

use super::{hosted, idle, open, press, wait};
use crate::{
    App,
    columns::intents::strip_action,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, send_key},
};

fn visible(host: &mut Offscreen, what: &str, wanted: impl Fn(&ElementInfo) -> bool) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && wanted(el))
        .unwrap_or_else(|| panic!("missing element {what}"))
        .visible
}

fn row_centre(host: &mut Offscreen, depth: usize, text: &str) -> (f32, f32) {
    let col_key = host
        .app()
        .columns
        .column_key(depth)
        .unwrap_or_else(|| panic!("missing column {depth}"));
    let col_seg = format!("/{col_key}/");
    let [x, y, w, h] = visible(host, &format!("row `{text}` in column {depth}"), |el| {
        el.text.as_deref() == Some(text)
            && el.path.contains(&col_seg)
            && el.path.contains("/viewport/rows/")
    });
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn column_background(host: &mut Offscreen, depth: usize) -> (f32, f32) {
    let vp = host
        .app()
        .columns
        .state
        .column(depth)
        .unwrap_or_else(|| panic!("missing column {depth}"))
        .collection
        .viewport();
    assert!(vp.w > 0.0 && vp.h > 0.0, "unlaid column {depth}: {vp:?}");
    (vp.x + vp.w / 2.0, vp.y + vp.h - 24.0)
}

fn drag_to(host: &mut Offscreen, from: (f32, f32), to: (f32, f32)) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    move_held(host, from, to);
}

fn move_held(host: &mut Offscreen, from: (f32, f32), to: (f32, f32)) {
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let x = from.0 + (to.0 - from.0) * t;
        let y = from.1 + (to.1 - from.1) * t;
        host.runtime().pointer_move(x, y);
        host.turn();
    }
    idle(host);
}

fn cancel_drag(host: &mut Offscreen, at: (f32, f32)) {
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

fn has_column_wash(host: &mut Offscreen, depth: usize) -> bool {
    let Some(col_key) = host.app().columns.column_key(depth) else {
        return false;
    };
    let wash_key = format!("{col_key}-drop");
    host.runtime()
        .elements()
        .into_iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(wash_key.as_str()))
}

fn open_documents_column(host: &mut Offscreen) {
    press(host, "Down");
    press(host, "Right");
    wait(host, "documents column listing", |seen| {
        seen.pane("documents")
            .is_some_and(|pane| pane.names().contains(&"child_dir"))
    });
    idle(host);
}

#[test]
fn refused_self_column_background_drop_does_not_highlight_column() {
    hosted(
        "dnd::refused_self_column_background_drop_does_not_highlight_column",
        |mut host| {
            let dir = fixture();
            open(&mut host, dir.path());

            let from = row_centre(&mut host, 0, "readme.md");
            let self_bg = column_background(&mut host, 0);
            drag_to(&mut host, from, self_bg);

            assert!(crate::dnd::is_dragging(host.app()));
            assert_eq!(
                host.app().columns.state.drop_column(),
                None,
                "self-column background drop is refused and must not highlight column 0"
            );
            assert_eq!(
                host.app()
                    .columns
                    .state
                    .column(0)
                    .expect("col 0")
                    .collection
                    .drop_over(),
                None
            );
            assert!(
                !has_column_wash(&mut host, 0),
                "no drop wash overlay may be rendered on a refused column"
            );

            cancel_drag(&mut host, self_bg);
            assert!(!crate::dnd::is_dragging(host.app()));
            assert_eq!(host.app().columns.state.drop_column(), None);
        },
    );
}

#[test]
fn refused_descendant_column_drop_does_not_highlight_column() {
    hosted(
        "dnd::refused_descendant_column_drop_does_not_highlight_column",
        |mut host| {
            let dir = fixture();
            let docs = dir.path().join("documents");
            std::fs::create_dir(docs.join("child_dir")).expect("child_dir");
            std::fs::write(docs.join("notes.txt"), "notes\n").expect("notes.txt");
            open(&mut host, dir.path());
            open_documents_column(&mut host);

            let from = row_centre(&mut host, 0, "documents");
            let child_row = row_centre(&mut host, 1, "child_dir");
            drag_to(&mut host, from, child_row);

            assert!(crate::dnd::is_dragging(host.app()));
            assert_eq!(
                host.app().columns.state.drop_column(),
                None,
                "dragging a folder onto its own child folder row must not highlight the column"
            );
            assert_eq!(
                host.app()
                    .columns
                    .state
                    .column(1)
                    .expect("col 1")
                    .collection
                    .drop_over(),
                None
            );
            assert!(!has_column_wash(&mut host, 1));

            let docs_bg = column_background(&mut host, 1);
            move_held(&mut host, child_row, docs_bg);
            assert_eq!(
                host.app().columns.state.drop_column(),
                None,
                "dragging a folder onto its own open column background must not highlight the column"
            );
            assert!(!has_column_wash(&mut host, 1));

            cancel_drag(&mut host, docs_bg);
            assert!(!crate::dnd::is_dragging(host.app()));
            assert_eq!(host.app().columns.state.drop_column(), None);
        },
    );
}

#[test]
fn accepted_column_background_highlights_and_clears_on_row_or_cancel() {
    hosted(
        "dnd::accepted_column_background_highlights_and_clears_on_row_or_cancel",
        |mut host| {
            let dir = fixture();
            let docs = dir.path().join("documents");
            std::fs::create_dir(docs.join("child_dir")).expect("child_dir");
            std::fs::write(docs.join("notes.txt"), "notes\n").expect("notes.txt");
            open(&mut host, dir.path());
            open_documents_column(&mut host);

            let from = row_centre(&mut host, 0, "readme.md");
            let archive_row = row_centre(&mut host, 0, "archive");
            let docs_bg = column_background(&mut host, 1);
            let child_row = row_centre(&mut host, 1, "child_dir");

            // Hovering an accepted folder row inside the source column highlights only the row.
            drag_to(&mut host, from, archive_row);
            assert!(crate::dnd::is_dragging(host.app()));
            assert!(matches!(
                host.app()
                    .columns
                    .state
                    .column(0)
                    .expect("col 0")
                    .collection
                    .drop_over(),
                Some(DropOver::Row(_))
            ));
            assert_eq!(host.app().columns.state.drop_column(), None);
            assert!(!has_column_wash(&mut host, 0));

            // Moving onto an accepted sibling column background highlights that column.
            move_held(&mut host, archive_row, docs_bg);
            assert_eq!(host.app().columns.state.drop_column(), Some(1));
            assert_eq!(
                host.app()
                    .columns
                    .state
                    .column(1)
                    .expect("col 1")
                    .collection
                    .drop_over(),
                Some(DropOver::Background)
            );
            assert!(
                has_column_wash(&mut host, 1),
                "accepted column background renders drop wash"
            );

            // Moving onto a folder row inside that column switches highlight from column to row.
            move_held(&mut host, docs_bg, child_row);
            assert!(matches!(
                host.app()
                    .columns
                    .state
                    .column(1)
                    .expect("col 1")
                    .collection
                    .drop_over(),
                Some(DropOver::Row(_))
            ));
            assert_eq!(host.app().columns.state.drop_column(), None);
            assert!(!has_column_wash(&mut host, 1));

            // Moving back to column 1 background restores the column highlight, and Escape clears it.
            move_held(&mut host, child_row, docs_bg);
            assert_eq!(host.app().columns.state.drop_column(), Some(1));
            assert!(has_column_wash(&mut host, 1));

            cancel_drag(&mut host, docs_bg);
            assert!(!crate::dnd::is_dragging(host.app()));
            assert_eq!(host.app().columns.state.drop_column(), None);
            assert!(!has_column_wash(&mut host, 1));

            // Dragging a child-column file back onto its accepted parent column background highlights column 0.
            let notes = row_centre(&mut host, 1, "notes.txt");
            let root_bg = column_background(&mut host, 0);
            drag_to(&mut host, notes, root_bg);
            assert!(crate::dnd::is_dragging(host.app()));
            assert_eq!(host.app().columns.state.drop_column(), Some(0));
            assert!(has_column_wash(&mut host, 0));

            cancel_drag(&mut host, root_bg);
            assert_eq!(host.app().columns.state.drop_column(), None);
            assert!(!has_column_wash(&mut host, 0));
        },
    );
}

fn pointer_at((x, y): (f32, f32)) -> PointerEvent {
    let mut e = PointerEvent::default();
    e.x = x;
    e.y = y;
    e.window_x = x;
    e.window_y = y;
    e
}

fn step_autoscroll(host: &mut Offscreen, frames: usize) {
    for _ in 0..frames {
        let _ = host.step_virtual(1.0 / 60.0);
    }
    while host.turn() {}
}

fn open_deep_overflowing_strip(
    host: &mut Offscreen,
    root: &std::path::Path,
) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![root.to_path_buf()];
    let mut cur = root.to_path_buf();
    for depth in 1..=5 {
        cur = cur.join(format!("level{depth}"));
        std::fs::create_dir(&cur).expect("nested dir");
        dirs.push(cur.clone());
    }
    host.runtime().set_viewport((760.0, 520.0), 1.0);
    open(host, root);
    for depth in 1..=5 {
        let name = format!("level{depth}");
        press(host, "Right");
        wait(host, &format!("column {name}"), |seen| {
            seen.pane(&name).is_some()
        });
    }
    step_autoscroll(host, 20);
    idle(host);
    assert!(
        host.app().columns.state.strip_overflows(),
        "deep strip should overflow horizontally"
    );
    assert!(
        host.app().columns.state.strip_offset() > 20.0,
        "deep strip should start scrolled right: {}",
        host.app().columns.state.strip_offset()
    );
    dirs
}

#[test]
fn non_uri_content_drag_does_not_autoscroll_or_highlight_strip_but_still_drops() {
    hosted(
        "dnd::non_uri_content_drag_does_not_autoscroll_or_highlight_strip_but_still_drops",
        |mut host| {
            let root = tempfile::tempdir().expect("root");
            let external = tempfile::tempdir().expect("external");
            let ext_file = external.path().join("outside.txt");
            std::fs::write(&ext_file, b"outside").expect("outside");
            let dirs = open_deep_overflowing_strip(&mut host, root.path());

            let strip = host.app().columns.state.strip_rect();
            let left_edge = (strip.x + 8.0, strip.y + strip.h - 24.0);
            let center_depth = host.app().columns.state.len() - 1;
            let col_bg = column_background(&mut host, center_depth);
            let col_key = host
                .app()
                .columns
                .column_key(center_depth)
                .expect("last column key");
            let host_zone =
                crate::dnd::drop_zone_for_test(host.app(), "columns-host").expect("columns-host");
            let col_zone = crate::dnd::drop_zone_for_test(host.app(), &col_key)
                .expect("column background zone");

            let text_offer = DropOffer::new(vec!["text/plain".into()], DropActions::COPY);
            let image_offer = DropOffer::new(vec!["image/png".into()], DropActions::COPY);
            let edge_event = pointer_at(left_edge);
            let bg_event = pointer_at(col_bg);

            assert_eq!(
                strip_action(host.app(), &text_offer, Mods::default(), bg_event),
                Some(DropAction::Copy),
                "plain text drop onto a local column must stay accepted"
            );
            assert_eq!(
                strip_action(host.app(), &image_offer, Mods::default(), bg_event),
                Some(DropAction::Copy),
                "image/png drop onto a local column must stay accepted"
            );
            assert_eq!(
                col_zone.choose(host.app(), &image_offer, Mods::default()),
                Some(DropAction::Copy),
                "column background zone must still accept image/png drops"
            );

            // Non-URI content drags must NOT highlight columns or trigger edge autoscroll.
            for (zone_name, zone) in [("columns-host", &host_zone), ("column", &col_zone)] {
                for offer in [&text_offer, &image_offer] {
                    let before = host.app().columns.state.strip_offset();
                    let offer_enter = offer.clone();
                    let zone_enter = zone.clone();
                    host.runtime().update(move |app: &mut App, tx| {
                        zone_enter.hover(app, DropHover::Accepting, &offer_enter, tx);
                        zone_enter.moved(app, bg_event, tx);
                    });
                    step_autoscroll(&mut host, 4);
                    assert_eq!(
                        host.app().columns.state.drop_column(),
                        None,
                        "{zone_name} ({:?}): non-URI drag over column background must not highlight",
                        offer.mime_types
                    );
                    assert!(
                        !has_column_wash(&mut host, center_depth),
                        "{zone_name} ({:?}): unexpected wash on column {center_depth}",
                        offer.mime_types
                    );

                    let zone_move = zone.clone();
                    host.runtime().update(move |app: &mut App, tx| {
                        zone_move.moved(app, edge_event, tx);
                    });
                    step_autoscroll(&mut host, 24);
                    let after = host.app().columns.state.strip_offset();
                    assert!(
                        (after - before).abs() <= 0.5,
                        "{zone_name} ({:?}): non-URI drag near edge must not autoscroll ({before} -> {after})",
                        offer.mime_types
                    );
                    assert_eq!(host.app().columns.state.drop_column(), None);

                    let offer_leave = offer.clone();
                    let zone_leave = zone.clone();
                    host.runtime().update(move |app: &mut App, tx| {
                        zone_leave.hover(app, DropHover::Left, &offer_leave, tx);
                    });
                    idle(&mut host);
                }
            }

            // URI-list drags MUST still highlight the hovered column AND drive edge autoscroll.
            let uri_offer =
                DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE)
                    .uris(vec![format!("file://{}", ext_file.display())]);
            for (zone_name, zone) in [("columns-host", &host_zone), ("column", &col_zone)] {
                let offer_enter = uri_offer.clone();
                let zone_enter = zone.clone();
                host.runtime().update(move |app: &mut App, tx| {
                    zone_enter.hover(app, DropHover::Accepting, &offer_enter, tx);
                    zone_enter.moved(app, bg_event, tx);
                });
                step_autoscroll(&mut host, 2);
                assert_eq!(
                    host.app().columns.state.drop_column(),
                    Some(center_depth),
                    "{zone_name}: URI-list drag over column background must highlight column {center_depth}"
                );
                assert!(
                    has_column_wash(&mut host, center_depth),
                    "{zone_name}: URI-list drag must render column wash on column {center_depth}"
                );

                let before = host.app().columns.state.strip_offset();
                assert!(
                    before > 10.0,
                    "{zone_name}: need positive strip_offset to test left edge autoscroll (got {before})"
                );
                let zone_edge = zone.clone();
                host.runtime().update(move |app: &mut App, tx| {
                    zone_edge.moved(app, edge_event, tx);
                });
                step_autoscroll(&mut host, 24);
                let after = host.app().columns.state.strip_offset();
                assert!(
                    after < before - 5.0,
                    "{zone_name}: URI-list drag near left edge must autoscroll left ({before} -> {after})"
                );
                let offer_leave = uri_offer.clone();
                let zone_leave = zone.clone();
                host.runtime().update(move |app: &mut App, tx| {
                    zone_leave.hover(app, DropHover::Left, &offer_leave, tx);
                });
                idle(&mut host);
                assert_eq!(host.app().columns.state.drop_column(), None);

                // Re-reveal the rightmost column so the next zone iteration starts scrolled right.
                host.runtime().update(|app: &mut App, tx| {
                    app.columns.reveal_active(&app.look, tx);
                });
                step_autoscroll(&mut host, 20);
                idle(&mut host);
            }

            // Dropping non-URI text content onto columns-host still saves into the target column.
            let target_dir = dirs[center_depth].clone();
            let dropped_text = Dropped::new(
                text_offer,
                DropData::new(vec![DropItem::new("text/plain", b"dropped note".to_vec())]),
                Mods::default(),
            )
            .point(Some(pointer_at(column_background(&mut host, center_depth))));
            host.runtime().update(move |app: &mut App, tx| {
                host_zone.deliver(app, dropped_text, tx);
            });
            let saved_text = host.run_until(PATIENCE, |_| {
                std::fs::read_dir(&target_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|entry| {
                        entry.path().is_file()
                            && std::fs::read(entry.path()).ok().as_deref()
                                == Some(b"dropped note".as_slice())
                    })
            });
            assert!(
                saved_text,
                "dropping text/plain onto a column must still save the file in {}",
                target_dir.display()
            );
        },
    );
}
