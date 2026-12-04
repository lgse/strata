// SPDX-License-Identifier: MIT

use rune::Key;
use strata_components::contract::Rect;
use strata_core::model::Location;

use super::{key, open_req, run_chooser};
use crate::{
    host::offscreen::Offscreen,
    menus, preview, shell,
    tenxer::ChordKind,
    test_support::{PATIENCE, view::idle},
};

fn assert_go_labels(h: &Offscreen, first: &str) {
    let labels: Vec<_> = h
        .app()
        .tenxer
        .chord
        .armed()
        .unwrap()
        .options
        .iter()
        .map(|o| o.label.as_str())
        .collect();
    for refused in ["Trash", "Network", "Pin / unpin folder"] {
        assert!(!labels.contains(&refused), "{refused}");
    }
    for allowed in [first, "Home", "Recent", "Pins", "Type a path"] {
        assert!(labels.contains(&allowed), "{allowed}");
    }
}

fn menu_shortcut(h: &Offscreen, label: &str) -> Option<String> {
    h.app()
        .menu
        .state
        .model()
        .unwrap()
        .sections
        .iter()
        .flat_map(|s| &s.items)
        .find(|i| i.label == label)
        .unwrap()
        .shortcut
        .clone()
}

#[test]
fn tenxer_chooser_go_chord_and_context_menu_hints_follow_chooser_rules() {
    run_chooser(
        "tenxer_hints::tenxer_chooser_go_chord_and_context_menu_hints_follow_chooser_rules",
        "tenxer_mode = true\n",
        |dir| (open_req(dir, false, false), None),
        |mut h, _, folder| {
            let todo = Location::local(folder.path().join("todo.txt"));
            h.runtime().update(|a, tx| {
                if let Some(v) = shell::view_focus(a) {
                    tx.focus(v, true);
                }
            });
            idle(&mut h);

            key(&mut h, Key::Text("g".into()));
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
            assert_go_labels(&h, "First item");
            key(&mut h, Key::Escape);

            let t = todo.clone();
            h.runtime().update(move |a, tx| {
                let id = shell::id_of(a, &t);
                let (entry, _) = menus::context_entries(a, 0, id).unwrap();
                assert!(preview::toggle_file_without_focus(a, entry, Some(0), tx));
            });
            assert!(h.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("preview-code"))
            }));
            h.runtime().update(|_, tx| tx.focus("preview-code", true));
            idle(&mut h);
            key(&mut h, Key::Text("g".into()));
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert_go_labels(&h, "Top");
            key(&mut h, Key::Escape);

            let open_menu = |h: &mut Offscreen| {
                let target = todo.clone();
                h.runtime().update(move |a, tx| {
                    let id = shell::id_of(a, &target);
                    menus::open(
                        a,
                        menus::Request {
                            depth: 0,
                            entry: Some(id),
                            anchor: Rect::new(40.0, 40.0, 0.0, 0.0),
                        },
                        tx,
                    );
                });
                idle(h);
            };
            open_menu(&mut h);
            assert_eq!(
                (
                    menu_shortcut(&h, "Quick preview"),
                    menu_shortcut(&h, "Rename").as_deref(),
                    menu_shortcut(&h, "Move to Trash").as_deref()
                ),
                (None, Some("r"), Some("d"))
            );
            key(&mut h, Key::Escape);
            h.runtime()
                .update(|a, tx| crate::tenxer::set_mode(a, false, tx));
            idle(&mut h);
            open_menu(&mut h);
            assert_eq!(menu_shortcut(&h, "Quick preview").as_deref(), Some("Space"));
        },
    );
}
