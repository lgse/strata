// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::{
    TextSize,
    folder_views::{FolderView, key_for_location},
};

use super::{
    BUTTON, ICONS, LIST, MODULE, focus, focused, has_state, node, open_in_columns, open_popover,
    popover_open, return_on, wait_saved,
};
use crate::{
    App, columns, folder_views,
    host::offscreen::Offscreen,
    icons, list, shell,
    test_support::{
        PATIENCE, fixture,
        sizes::{ctrl_alt, hold_slider, saved_size},
        view::{browser_holds, hosted_with, idle, open, press, text},
    },
    transfer,
};

const SLIDER: &str = "appearance-thumbnail-size";
const DEFAULT: &str = "appearance-thumbnail-size-snap-0";
const MEDIUM: &str = "appearance-thumbnail-size-snap-1";
const LARGE: &str = "appearance-thumbnail-size-snap-2";

fn drawn(host: &Offscreen, key: &str) -> bool {
    node(host, key).is_some()
}

fn slider_says(host: &Offscreen) -> String {
    text(&node(host, SLIDER).expect("the slider"), "value")
}

fn tap(host: &mut Offscreen, key: Key) {
    press(host, key, Mods::default());
}

fn on_slider(host: &mut Offscreen) {
    if !popover_open(host) {
        open_popover(host);
    }
    focus(host, SLIDER);
}

/// The snap toggles that are on, by name.
fn checked(host: &Offscreen) -> Vec<String> {
    [DEFAULT, MEDIUM, LARGE]
        .into_iter()
        .map(|key| node(host, key).expect("a snap toggle"))
        .filter(|snap| has_state(snap, "checked"))
        .map(|snap| text(&snap, "name"))
        .collect()
}

/// Presses a snap toggle, which leaves the popover open and keeps the keyboard.
fn choose(host: &mut Offscreen, key: &'static str) {
    return_on(host, key);
    assert!(popover_open(host));
    assert_eq!(focused(host).as_deref(), Some(key));
}

fn click(host: &mut Offscreen, key: &str) {
    let snap = node(host, key).expect("a snap toggle");
    let at = |index: usize| snap["bounds"][index].as_f64().expect("a bound") as f32;
    let (x, y) = (at(0) + at(2) / 2.0, at(1) + at(3) / 2.0);
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    idle(host);
}

fn folder_view(host: &Offscreen, folder: &Path) -> FolderView {
    folder_views::views(host.app())
        .view(&key_for_location(&Location::local(folder)).expect("a key"))
}

#[test]
fn the_slider_sizes_the_shown_view_and_follows_other_changes() {
    let name = "thumbnails::the_slider_sizes_the_shown_view_and_follows_other_changes";
    let saved = "remember_folder_views = false\n".to_owned();
    hosted_with(MODULE, "columns", saved, name, |mut host| {
        let folder = fixture();
        open_in_columns(&mut host, folder.path());
        for (mode, default, stepped, medium, large, outside) in [
            ("columns", 17, 20, 32, 64, 36),
            ("list", 18, 20, 32, 64, 36),
            ("icons", 64, 80, 128, 256, 96),
        ] {
            let default = format!("Default · {default} px");
            let outside = format!("Custom · {outside} px");
            // The popover stays open over the view changing under it.
            on_slider(&mut host);
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                shell::show_view(app, mode, tx);
                tx.focus(SLIDER, true);
            });
            idle(&mut host);
            assert!(popover_open(&host), "{mode}");
            let slider = node(&host, SLIDER).expect("the slider");
            assert_eq!(text(&slider, "name"), "Thumbnail size");
            assert_eq!(slider_says(&host), default, "{mode}");
            assert_eq!(checked(&host), ["Default"], "{mode}");

            tap(&mut host, Key::Right);
            assert_eq!(slider_says(&host), format!("Custom · {stepped} px"));
            assert!(checked(&host).is_empty(), "{mode}");
            choose(&mut host, MEDIUM);
            assert_eq!(slider_says(&host), format!("Medium · {medium} px"));
            assert_eq!(checked(&host), ["Medium"], "{mode}");
            click(&mut host, LARGE);
            assert_eq!(slider_says(&host), format!("Large · {large} px"));
            assert_eq!(checked(&host), ["Large"], "{mode}");
            assert!(transfer::dock_notices(host.app()).is_empty(), "{mode}");

            shell::saved(host.app_mut()).change(|saved| match mode {
                "columns" => saved.columns_thumbnail_size = Some(36),
                "list" => saved.list_thumbnail_size = Some(36),
                _ => saved.icons_thumbnail_size = 96,
            });
            assert!(
                host.run_until(PATIENCE, |h| slider_says(h) == outside),
                "{mode}"
            );
            // The knob follows too: a step starts from there.
            focus(&mut host, SLIDER);
            tap(&mut host, Key::Left);
            assert_ne!(slider_says(&host), outside, "{mode}");

            click(&mut host, DEFAULT);
            assert_eq!(slider_says(&host), default, "{mode}");
            assert_eq!(checked(&host), ["Default"], "{mode}");
        }
        let saved = shell::preferences(host.app());
        assert_eq!(saved.columns_thumbnail_size, None);
        assert_eq!(saved.list_thumbnail_size, None);
        assert_eq!(saved.icons_thumbnail_size, 64);
    });
}

#[test]
fn a_cancelled_columns_drag_and_default_both_follow_the_text_size() {
    let name = "thumbnails::a_cancelled_columns_drag_and_default_both_follow_the_text_size";
    hosted_with(MODULE, "columns", String::new(), name, |mut host| {
        let folder = fixture();
        open_in_columns(&mut host, folder.path());
        let state = |host: &Offscreen| {
            let chosen = shell::preferences(host.app()).columns_thumbnail_size;
            (chosen, columns::size::shown(host.app()))
        };
        open_popover(&mut host);

        hold_slider(&mut host, SLIDER);
        assert!(state(&host).0.is_some_and(|size| size > 40));
        tap(&mut host, Key::Escape);
        assert_eq!(state(&host), (None, 17));

        on_slider(&mut host);
        tap(&mut host, Key::End);
        wait_saved(&mut host, "columns_thumbnail_size = 64");
        tap(&mut host, Key::Tab);
        assert_eq!(focused(&mut host).as_deref(), Some(DEFAULT));
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (None, 17));
        assert!(host.run_until(PATIENCE, |_| saved_size("columns_thumbnail_size").is_none()));

        // A drag let go on Default unsets the size too.
        choose(&mut host, LARGE);
        hold_slider(&mut host, SLIDER);
        let slider = node(&host, SLIDER).expect("the slider");
        let at = |index: usize| slider["bounds"][index].as_f64().expect("a bound") as f32;
        let (x, y) = (at(0) + 1.0, at(1) + at(3) / 2.0);
        host.runtime().pointer_move(x, y);
        host.runtime().pointer_up(x, y);
        idle(&mut host);
        assert_eq!(state(&host), (None, 17));
    });
}

#[test]
fn icons_slider_sizes_the_folder_and_default_resets_it() {
    let name = "thumbnails::icons_slider_sizes_the_folder_and_default_resets_it";
    hosted_with(MODULE, "icons", String::new(), name, |mut host| {
        let folder = fixture();
        let docs = folder.path().join("documents");
        open(&mut host, ICONS, &docs);
        let state = |host: &Offscreen| {
            (
                icons::size::shown(host.app()),
                folder_view(host, &docs).icons_size,
                shell::preferences(host.app()).icons_thumbnail_size,
            )
        };

        // Delete on the slider reaches no file, and Escape gives the keyboard back.
        tap(&mut host, Key::End);
        let chosen = docs.join(&browser_holds(&host).0[0]);
        on_slider(&mut host);
        tap(&mut host, Key::Delete);
        for _ in 0..8 {
            host.turn();
        }
        assert!(chosen.exists() && drawn(&host, SLIDER));
        tap(&mut host, Key::Right);
        assert_eq!(state(&host), (80, Some(80), 64));
        tap(&mut host, Key::Escape);
        assert!(!popover_open(&host));
        assert_eq!(focused(&mut host).as_deref(), Some(BUTTON));

        // Default drops the folder's own size and lays the grid out again.
        on_slider(&mut host);
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (64, None, 64));
        let default_step = host.app().icons.synced_step();
        choose(&mut host, MEDIUM);
        assert_eq!(state(&host), (128, Some(128), 64));
        assert_ne!(host.app().icons.synced_step(), default_step);
        focus(&mut host, DEFAULT);
        // The press itself resizes the grid, before any poll could follow the change.
        let poll = host.runtime().poll.take();
        crate::test_support::send_key(
            &mut host,
            rune::KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
        );
        host.runtime().frame(1.0 / 60.0);
        host.runtime().settle_all();
        host.runtime().poll = poll;
        assert_eq!(state(&host), (64, None, 64));
        assert_eq!(host.app().icons.synced_step(), default_step);

        // Over another saved default, Default is still 64 px, as the folder's own size.
        shell::saved(host.app_mut()).change(|saved| saved.icons_thumbnail_size = 96);
        assert!(host.run_until(PATIENCE, |h| slider_says(h) == "Custom · 96 px"));
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (64, Some(64), 96));

        // Large text in a small window still offers the sizes.
        tap(&mut host, Key::Escape);
        host.runtime().update(|app: &mut App, _| {
            shell::saved(app).change(|saved| saved.text_size = TextSize::new(48));
            shell::follow_look(app);
        });
        host.runtime().set_viewport((420.0, 320.0), 1.0);
        idle(&mut host);
        on_slider(&mut host);
        choose(&mut host, LARGE);
        assert_eq!(slider_says(&host), "Large · 256 px");
    });
}

#[test]
fn list_slider_sizes_the_folder_and_default_resets_it() {
    let name = "thumbnails::list_slider_sizes_the_folder_and_default_resets_it";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        let docs = folder.path().join("documents");
        open(&mut host, LIST, &docs);
        let state = |host: &Offscreen| {
            let default = shell::preferences(host.app()).list_thumbnail_size;
            (
                list::size::shown(host.app()),
                folder_view(host, &docs).list_size,
                default,
            )
        };
        assert_eq!(state(&host), (18, None, None));

        on_slider(&mut host);
        tap(&mut host, Key::Right);
        assert_eq!(state(&host), (20, Some(20), None));
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (18, None, None));

        // Over a chosen default, Default is still 18 px, as the folder's own size.
        shell::saved(host.app_mut()).change(|saved| saved.list_thumbnail_size = Some(40));
        assert!(host.run_until(PATIENCE, |h| slider_says(h) == "Custom · 40 px"));
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (18, Some(18), Some(40)));
        assert_eq!(slider_says(&host), "Default · 18 px");
        choose(&mut host, MEDIUM);
        shell::saved(host.app_mut()).change(|saved| saved.list_thumbnail_size = None);
        idle(&mut host);
        choose(&mut host, DEFAULT);
        assert_eq!(state(&host), (18, None, None));

        // A cancelled drag leaves the folder with no size of its own.
        hold_slider(&mut host, SLIDER);
        assert!(state(&host).1.is_some_and(|size| size > 40));
        tap(&mut host, Key::Escape);
        assert_eq!(state(&host), (18, None, None));
        assert!(transfer::dock_notices(host.app()).is_empty());
    });
}

#[test]
fn a_drag_over_one_folder_leaves_the_folder_opened_under_it_alone() {
    let name = "thumbnails::a_drag_over_one_folder_leaves_the_folder_opened_under_it_alone";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        let docs = folder.path().join("documents");
        open(&mut host, LIST, &docs);
        on_slider(&mut host);
        hold_slider(&mut host, SLIDER);
        let dragged = folder_view(&host, &docs).list_size;
        assert!(dragged.is_some_and(|size| size > 40));

        let root = Location::local(folder.path());
        host.app().open(root.clone());
        assert!(host.run_until(PATIENCE, |h| {
            list::size::shown_location(h.app()) == Some(&root) && list::size::shown(h.app()) == 18
        }));
        idle(&mut host);
        host.runtime().pointer_move(600.0, 400.0);
        host.runtime().pointer_up(600.0, 400.0);
        idle(&mut host);
        assert_eq!(folder_view(&host, folder.path()).list_size, None);
        assert_eq!(folder_view(&host, &docs).list_size, dragged);
        assert_eq!(list::size::shown(host.app()), 18);
    });
}

#[test]
fn the_popover_and_the_reset_keys_agree_without_folder_views() {
    let name = "thumbnails::the_popover_and_the_reset_keys_agree_without_folder_views";
    let saved = "remember_folder_views = false\nicons_thumbnail_size = 128\n\
                 list_thumbnail_size = 48\n"
        .to_owned();
    hosted_with(MODULE, "list", saved, name, |mut host| {
        let folder = fixture();
        open(&mut host, LIST, folder.path());
        for (mode, chosen, reset) in [
            ("list", "Custom · 48 px", "Default · 18 px"),
            ("icons", "Medium · 128 px", "Default · 64 px"),
        ] {
            if mode == "icons" {
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    let _ = crate::appearance::views::switch(app, "icons", tx);
                });
                idle(&mut host);
            }
            on_slider(&mut host);
            assert_eq!(slider_says(&host), chosen);
            tap(&mut host, Key::Escape);
            press(&mut host, Key::Command('0'), ctrl_alt());
            on_slider(&mut host);
            assert_eq!(slider_says(&host), reset, "{mode}: the keys");
            tap(&mut host, Key::End);
            choose(&mut host, DEFAULT);
            assert_eq!(slider_says(&host), reset, "{mode}: the popover");
            tap(&mut host, Key::Escape);
        }
        assert!(host.run_until(PATIENCE, |_| {
            saved_size("list_thumbnail_size").is_none()
                && saved_size("icons_thumbnail_size") == Some(64)
        }));
    });
}
