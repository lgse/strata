// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, PointerEvent};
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

fn row_centre(host: &mut Offscreen, depth: usize, text: &str) -> (f32, f32) {
    let seg = format!("/{}/", host.app().columns.column_key(depth).expect("col"));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.text.as_deref() == Some(text)
                && el.path.contains(&seg)
                && el.path.contains("/viewport/rows/")
        })
        .expect("row")
        .visible;
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}
fn col_bg(host: &mut Offscreen, depth: usize) -> (f32, f32) {
    let vp = host
        .app()
        .columns
        .state
        .column(depth)
        .expect("col")
        .collection
        .viewport();
    (vp.x + vp.w / 2.0, vp.y + vp.h - 24.0)
}
fn move_held(host: &mut Offscreen, a: (f32, f32), b: (f32, f32)) {
    for i in 1..=6 {
        let t = i as f32 / 6.0;
        host.runtime()
            .pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        host.turn();
    }
    idle(host);
}
fn drag_to(host: &mut Offscreen, a: (f32, f32), b: (f32, f32)) {
    host.runtime().pointer_move(a.0, a.1);
    host.turn();
    host.runtime().pointer_down(a.0, a.1);
    host.turn();
    move_held(host, a, b);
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
fn has_wash(host: &mut Offscreen, depth: usize) -> bool {
    let Some(k) = host.app().columns.column_key(depth) else {
        return false;
    };
    let wash = format!("{k}-drop");
    host.runtime()
        .elements()
        .into_iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(wash.as_str()))
}

#[test]
fn column_drag_highlights_refusals_autoscroll_and_drops() {
    hosted(
        "dnd::column_drag_highlights_refusals_autoscroll_and_drops",
        |mut host| {
            // 1) Self-column/descendant refusals vs accepted row/background highlights & cancel.
            let dir = fixture();
            let docs = dir.path().join("documents");
            std::fs::create_dir(docs.join("child_dir")).expect("child");
            std::fs::write(docs.join("notes.txt"), "notes\n").expect("notes");
            open(&mut host, dir.path());
            press(&mut host, "Down");
            press(&mut host, "Right");
            wait(&mut host, "docs", |s| {
                s.pane("documents")
                    .is_some_and(|p| p.names().contains(&"child_dir"))
            });
            idle(&mut host);

            let drop_over = |h: &Offscreen, d: usize| {
                h.app()
                    .columns
                    .state
                    .column(d)
                    .unwrap()
                    .collection
                    .drop_over()
            };
            let (readme, docs_r, arch_r) = (
                row_centre(&mut host, 0, "readme.md"),
                row_centre(&mut host, 0, "documents"),
                row_centre(&mut host, 0, "archive"),
            );
            let (child_r, notes) = (
                row_centre(&mut host, 1, "child_dir"),
                row_centre(&mut host, 1, "notes.txt"),
            );
            let (root_bg, docs_bg) = (col_bg(&mut host, 0), col_bg(&mut host, 1));

            drag_to(&mut host, readme, root_bg);
            assert!(
                crate::dnd::is_dragging(host.app())
                    && host.app().columns.state.drop_column().is_none()
                    && !has_wash(&mut host, 0)
            );
            cancel_drag(&mut host, root_bg);

            drag_to(&mut host, docs_r, child_r);
            assert!(
                host.app().columns.state.drop_column().is_none() && drop_over(&host, 1).is_none()
            );
            move_held(&mut host, child_r, docs_bg);
            assert!(host.app().columns.state.drop_column().is_none() && !has_wash(&mut host, 1));
            cancel_drag(&mut host, docs_bg);

            drag_to(&mut host, readme, arch_r);
            assert!(
                matches!(drop_over(&host, 0), Some(DropOver::Row(_))) && !has_wash(&mut host, 0)
            );
            move_held(&mut host, arch_r, docs_bg);
            assert!(
                host.app().columns.state.drop_column() == Some(1)
                    && drop_over(&host, 1) == Some(DropOver::Background)
                    && has_wash(&mut host, 1)
            );
            move_held(&mut host, docs_bg, child_r);
            assert!(
                matches!(drop_over(&host, 1), Some(DropOver::Row(_))) && !has_wash(&mut host, 1)
            );
            cancel_drag(&mut host, child_r);

            drag_to(&mut host, notes, root_bg);
            assert!(host.app().columns.state.drop_column() == Some(0) && has_wash(&mut host, 0));
            cancel_drag(&mut host, root_bg);
            assert!(host.app().columns.state.drop_column().is_none() && !has_wash(&mut host, 0));

            // 2) Non-URI drags skip autoscroll/wash while URI drags autoscroll & text drops save files.
            let ptr = |(x, y): (f32, f32)| {
                let mut e = PointerEvent::default();
                (e.x, e.y, e.window_x, e.window_y) = (x, y, x, y);
                e
            };
            let step = |h: &mut Offscreen, n: usize| {
                for _ in 0..n {
                    let _ = h.step_virtual(1.0 / 60.0);
                }
                while h.turn() {}
            };
            let (root, ext) = (
                tempfile::tempdir().expect("r"),
                tempfile::tempdir().expect("e"),
            );
            let ext_file = ext.path().join("outside.txt");
            std::fs::write(&ext_file, b"outside").expect("w");
            let mut cur = root.path().to_path_buf();
            let mut dirs = vec![cur.clone()];
            for d in 1..=5 {
                cur = cur.join(format!("level{d}"));
                std::fs::create_dir(&cur).expect("mkdir");
                dirs.push(cur.clone());
            }
            host.runtime().set_viewport((760.0, 520.0), 1.0);
            open(&mut host, root.path());
            for d in 1..=5 {
                let name = format!("level{d}");
                press(&mut host, "Right");
                wait(&mut host, &name, |s| s.pane(&name).is_some());
            }
            step(&mut host, 20);
            idle(&mut host);
            assert!(
                host.app().columns.state.strip_overflows()
                    && host.app().columns.state.strip_offset() > 20.0
            );

            let strip = host.app().columns.state.strip_rect();
            let left_edge = ptr((strip.x + 8.0, strip.y + strip.h - 24.0));
            let last = host.app().columns.state.len() - 1;
            let bg_ev = ptr(col_bg(&mut host, last));
            let host_zone = crate::dnd::drop_zone_for_test(host.app(), "columns-host").expect("hz");
            let col_zone = crate::dnd::drop_zone_for_test(
                host.app(),
                &host.app().columns.column_key(last).unwrap(),
            )
            .expect("cz");
            let text_offer = DropOffer::new(vec!["text/plain".into()], DropActions::COPY);
            let img_offer = DropOffer::new(vec!["image/png".into()], DropActions::COPY);
            assert_eq!(
                strip_action(host.app(), &text_offer, Mods::default(), bg_ev),
                Some(DropAction::Copy)
            );
            assert_eq!(
                col_zone.choose(host.app(), &img_offer, Mods::default()),
                Some(DropAction::Copy)
            );

            let before = host.app().columns.state.strip_offset();
            let (z, o) = (col_zone.clone(), img_offer.clone());
            host.runtime().update(move |a: &mut App, tx| {
                z.hover(a, DropHover::Accepting, &o, tx);
                z.moved(a, bg_ev, tx);
            });
            step(&mut host, 4);
            assert!(host.app().columns.state.drop_column().is_none() && !has_wash(&mut host, last));
            let z = col_zone.clone();
            host.runtime()
                .update(move |a: &mut App, tx| z.moved(a, left_edge, tx));
            step(&mut host, 24);
            assert!((host.app().columns.state.strip_offset() - before).abs() <= 0.5);
            host.runtime()
                .update(move |a: &mut App, tx| col_zone.hover(a, DropHover::Left, &img_offer, tx));
            idle(&mut host);

            let uri_offer =
                DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE)
                    .uris(vec![format!("file://{}", ext_file.display())]);
            let (z, o) = (host_zone.clone(), uri_offer.clone());
            host.runtime().update(move |a: &mut App, tx| {
                z.hover(a, DropHover::Accepting, &o, tx);
                z.moved(a, bg_ev, tx);
            });
            step(&mut host, 2);
            assert!(
                host.app().columns.state.drop_column() == Some(last) && has_wash(&mut host, last)
            );
            let before = host.app().columns.state.strip_offset();
            let z = host_zone.clone();
            host.runtime()
                .update(move |a: &mut App, tx| z.moved(a, left_edge, tx));
            step(&mut host, 24);
            assert!(host.app().columns.state.strip_offset() < before - 5.0);
            let z = host_zone.clone();
            host.runtime()
                .update(move |a: &mut App, tx| z.hover(a, DropHover::Left, &uri_offer, tx));
            idle(&mut host);

            host.runtime()
                .update(|a: &mut App, tx| a.columns.reveal_active(&a.look, tx));
            step(&mut host, 20);
            idle(&mut host);
            let target_dir = dirs[last].clone();
            let dropped = Dropped::new(
                text_offer,
                DropData::new(vec![DropItem::new("text/plain", b"dropped note".to_vec())]),
                Mods::default(),
            )
            .point(Some(ptr(col_bg(&mut host, last))));
            host.runtime()
                .update(move |a: &mut App, tx| host_zone.deliver(a, dropped, tx));
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_dir(&target_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| {
                        e.path().is_file()
                            && std::fs::read(e.path()).ok().as_deref()
                                == Some(b"dropped note".as_slice())
                    })
            }));
        },
    );
}
