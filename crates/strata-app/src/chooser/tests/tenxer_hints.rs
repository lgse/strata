// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_components::contract::Rect;
use strata_core::model::Location;

use super::{chooser_request, run_chooser};
use crate::{
    App,
    host::offscreen::Offscreen,
    menus,
    portal::ChooserKind,
    preview, shell,
    tenxer::ChordKind,
    test_support::{
        PATIENCE,
        view::{idle, press},
    },
};

fn armed_labels(host: &Offscreen) -> Vec<String> {
    host.app()
        .tenxer
        .chord
        .armed()
        .expect("chord panel armed")
        .options
        .iter()
        .map(|option| option.label.clone())
        .collect()
}

fn open_entry_menu(host: &mut Offscreen, location: &Location) {
    let target = location.clone();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = shell::id_of(app, &target);
        menus::open(
            app,
            menus::Request {
                depth: 0,
                entry: Some(id),
                anchor: Rect::new(40.0, 40.0, 0.0, 0.0),
            },
            tx,
        );
    });
    idle(host);
}

fn menu_shortcut(host: &Offscreen, label: &str) -> Option<String> {
    let model = host.app().menu.state.model().expect("context menu open");
    model
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.label == label)
        .expect("menu item present")
        .shortcut
        .clone()
}

fn assert_omits_chooser_refused_go_steps(labels: &[String], expected_first: &str) {
    for refused in ["Trash", "Network", "Pin / unpin folder"] {
        assert!(
            !labels.iter().any(|label| label == refused),
            "chooser g chord must omit {refused:?}, got {labels:?}"
        );
    }
    for allowed in [expected_first, "Home", "Recent", "Pins", "Type a path"] {
        assert!(
            labels.iter().any(|label| label == allowed),
            "chooser g chord must keep {allowed:?}, got {labels:?}"
        );
    }
}

#[test]
fn tenxer_chooser_go_chord_omits_refused_steps_in_listing_and_preview() {
    run_chooser(
        "tenxer_hints::tenxer_chooser_go_chord_omits_refused_steps_in_listing_and_preview",
        "tenxer_mode = true\n",
        |dir| {
            (
                chooser_request(
                    dir.to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    Vec::new(),
                ),
                None,
            )
        },
        |mut host, _chosen, folder| {
            let todo = Location::local(folder.path().join("todo.txt"));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                if let Some(view) = shell::view_focus(app) {
                    tx.focus(view, true);
                }
            });
            idle(&mut host);

            press(&mut host, Key::Text("g".into()), Mods::default());
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::Go));
            assert!(
                host.runtime()
                    .elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some("footer-chord-panel")),
                "g chord panel renders in chooser"
            );
            assert_omits_chooser_refused_go_steps(&armed_labels(&host), "First item");
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(host.app().tenxer.armed, None);

            let todo_for_preview = todo.clone();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &todo_for_preview);
                let (entry, _) = menus::context_entries(app, 0, id).expect("todo.txt entry");
                assert!(preview::toggle_file_without_focus(app, entry, Some(0), tx));
            });
            let loaded = host.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some("preview-code"))
            });
            assert!(loaded, "quick preview loaded in chooser");
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("preview-code", true);
            });
            idle(&mut host);

            press(&mut host, Key::Text("g".into()), Mods::default());
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert_omits_chooser_refused_go_steps(&armed_labels(&host), "Top");
        },
    );
}

#[test]
fn tenxer_chooser_context_menu_hides_quick_preview_hint_while_default_keeps_space() {
    run_chooser(
        "tenxer_hints::tenxer_chooser_context_menu_hides_quick_preview_hint_while_default_keeps_space",
        "tenxer_mode = true\n",
        |dir| {
            (
                chooser_request(
                    dir.to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    Vec::new(),
                ),
                None,
            )
        },
        |mut host, _chosen, folder| {
            let todo = Location::local(folder.path().join("todo.txt"));
            open_entry_menu(&mut host, &todo);
            assert_eq!(
                menu_shortcut(&host, "Quick preview"),
                None,
                "chooser Quick preview row hides 10xer shortcut hint"
            );
            assert_eq!(
                menu_shortcut(&host, "Rename").as_deref(),
                Some("r"),
                "other chooser rows keep their 10xer hints"
            );
            assert_eq!(
                menu_shortcut(&host, "Move to Trash").as_deref(),
                Some("d"),
                "delete rows keep their 10xer hints in chooser"
            );

            press(&mut host, Key::Escape, Mods::default());
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                crate::tenxer::set_mode(app, false, tx);
            });
            idle(&mut host);

            open_entry_menu(&mut host, &todo);
            assert_eq!(
                menu_shortcut(&host, "Quick preview").as_deref(),
                Some("Space"),
                "chooser Quick preview row keeps Space hint in default mode"
            );
        },
    );
}
