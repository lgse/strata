// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_core::model::Location;
use strata_desktop::settings::ListColumnId;

use super::{HELD_EVENTS, Held, close, move_to, open, show, shown_tab, tab_browser, tabs};
use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    shell::{self, hidden_tabs},
    slots::{Source, TabKey},
    test_support::{
        PATIENCE, fixture, folder_of, hosted,
        view::{all, browser_holds, drawn, field, idle, press, text, wheel},
    },
};

fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.expect("update")
}
fn wait_for(host: &mut Offscreen, wanted: &Location) {
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(wanted))
    );
    idle(host);
}
fn opened(host: &mut Offscreen, folder: &Path) {
    let w = Location::local(folder);
    host.app().open(w.clone());
    wait_for(host, &w);
}
fn second_tab(host: &mut Offscreen, folder: &Path) -> TabKey {
    let at = Location::local(folder);
    let key = act(host, |a, tx| open(a, Some(at.clone()), 1, tx));
    wait_for(host, &at);
    key
}
fn named(tree: &Value, name: &str) -> bool {
    !all(tree, &|n| text(n, "name") == name).is_empty()
}
fn focused_name(tree: &Value) -> Option<String> {
    let node = *all(tree, &|n| {
        n["states"]
            .as_array()
            .is_some_and(|s| s.iter().any(|x| x == "focused"))
    })
    .last()?;
    if node["activeDescendant"].is_string() {
        return all(node, &|e| e["key"] == node["activeDescendant"])
            .first()
            .map(|e| text(e, "name"));
    }
    Some(text(node, "name"))
}

#[test]
fn tab_lifecycle_held_queue_settings_focus_view_sync_and_scroll() {
    // 1) Held outcomes outlast dropped event overflow.
    let mut held = Held::default();
    held.hold(Source::Outcome, Box::new(|_, _| true));
    for _ in 0..=HELD_EVENTS {
        held.hold(Source::Event { rows: 0 }, Box::new(|_, _| false));
    }
    held.hold(Source::Outcome, Box::new(|_, _| true));
    assert!(held.outran() && held.len() == 2);

    hosted(
        "shell::tabs::tests",
        "tab_lifecycle_held_queue_settings_focus_view_sync_and_scroll",
        |mut host| {
            let folder = fixture();
            let (root, docs, archive) = (
                folder.path(),
                folder.path().join("documents"),
                folder.path().join("archive"),
            );

            // 2) Independent browsers, reorder, close, last-tab guard.
            opened(&mut host, &docs);
            let first = shown_tab(host.app());
            let second = second_tab(&mut host, &archive);
            assert_eq!(tabs(host.app()), [first, second]);
            assert!(act(&mut host, |a, tx| show(a, first, tx)));
            wait_for(&mut host, &Location::local(&docs));
            assert!(!act(&mut host, |a, tx| show(a, first, tx)));
            assert!(
                act(&mut host, |a, _| move_to(a, first, 9)) && tabs(host.app()) == [second, first]
            );
            assert!(act(&mut host, |a, tx| close(a, first, tx)));
            wait_for(&mut host, &Location::local(&archive));
            assert!(!act(&mut host, |a, tx| close(a, second, tx)));

            // 3) Hidden tab bounds event queue, applies on return, and follows live settings.
            opened(&mut host, root);
            let t1 = shown_tab(host.app());
            let t2 = second_tab(&mut host, &docs);
            let hidden = tab_browser(host.app(), t1).expect("hidden").clone();
            for _ in 0..=HELD_EVENTS * 2 {
                hidden.toggle_hidden();
            }
            idle(&mut host);
            assert!(
                !named(&host.tree(), ".hidden.txt") && hidden_tabs(host.app()).all(|(_, ok)| ok)
            );
            assert!(
                host.app()
                    .window
                    .tabs
                    .held()
                    .all(|(_, h)| h.len() <= HELD_EVENTS && h.outran())
            );
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(host.run_until(PATIENCE, |h| named(&h.tree(), ".hidden.txt")));

            act(&mut host, |a, tx| {
                show(a, t2, tx);
                a.browser().toggle_hidden();
            });
            assert!(host.run_until(PATIENCE, |h| !shell::preferences(h.app()).show_hidden));
            let has_home =
                |h: &Offscreen| !all(&h.tree(), &|n| n["key"] == "sidebar-place-home").is_empty();
            assert!(host.run_until(PATIENCE, has_home));
            act(&mut host, |a, _| {
                shell::saved(a).change(|s| s.sidebar_show_home = false)
            });
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(
                host.run_until(PATIENCE, |h| !named(&h.tree(), ".hidden.txt")
                    && !has_home(h))
            );

            // 4) Location edit ends on switch; sidebar focus restores or falls back to files; parked tab syncs view & columns.
            act(&mut host, |a, tx| {
                commands::run(a, "location", On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| field(h).is_some_and(|(_, f)| f)));
            act(&mut host, |a, tx| show(a, t2, tx));
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(host.run_until(PATIENCE, |h| field(h).is_none()));

            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Left, Mods::default());
            let left = focused_name(&host.tree());
            assert!(
                left.as_deref()
                    .is_some_and(|n| !n.ends_with(".txt") && n != "archive")
            );
            act(&mut host, |a, tx| show(a, t2, tx));
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(host.run_until(PATIENCE, |h| focused_name(&h.tree()) == left));

            act(&mut host, |a, tx| {
                show(a, t2, tx);
                shell::saved(a).change(|s| s.sidebar_expanded = false);
            });
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(
                host.run_until(PATIENCE, |h| focused_name(&h.tree()).as_deref()
                    == Some("todo.txt"))
            );

            act(&mut host, |a, tx| {
                show(a, t2, tx);
                commands::run(a, "view-list", On::Focus, tx);
                shell::saved(a).change(|s| s.list_hidden_columns = vec![ListColumnId::Size]);
            });
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(host.run_until(PATIENCE, |h| {
                let t = h.tree();
                focused_name(&t).as_deref() == Some("todo.txt")
                    && named(&t, "Name")
                    && !named(&t, "Size")
            }));

            // 5) Tab switch preserves scrolled offset across tabs.
            let owned: Vec<String> = (0..300).map(|n| format!("file{n:03}.txt")).collect();
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            let tall = folder_of(&refs);
            let at_end = |h: &Offscreen| {
                let d = drawn(h);
                d.iter().any(|n| n == "file299.txt") && !d.iter().any(|n| n == "file000.txt")
            };
            opened(&mut host, tall.path());
            assert!(host.run_until(PATIENCE, |h| named(&h.tree(), "file000.txt")));
            press(&mut host, Key::Home, Mods::default());
            wheel(&mut host, -400.0, 40);
            assert!(host.run_until(PATIENCE, at_end));
            second_tab(&mut host, tall.path());
            assert!(host.run_until(PATIENCE, |h| named(&h.tree(), "file000.txt")));
            act(&mut host, |a, tx| show(a, t1, tx));
            assert!(
                host.run_until(PATIENCE, at_end)
                    && browser_holds(&host).1.as_deref() == Some("file000.txt")
            );
        },
    );
}
