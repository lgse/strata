// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{LIST, MODULE};
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{self, shown_tab, tab_browser},
    },
    test_support::{
        PATIENCE, fixture,
        view::{all, field, hosted_in, idle, open, press},
    },
};

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}
fn focus(host: &mut Offscreen, key: &str) {
    let owned = key.to_owned();
    host.runtime().update(move |_, tx| tx.focus(owned, true));
    idle(host);
}
fn click_key(host: &mut Offscreen, key: &str) {
    idle(host);
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}
fn wait_loc(host: &mut Offscreen, expected: &Location) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(expected)
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading)
    }));
    idle(host);
}

#[test]
fn single_pane_focus_lifecycle() {
    hosted_in(
        MODULE,
        "list",
        "focus::single_pane_focus_lifecycle",
        |mut host| {
            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
            std::fs::write(home.join("home_file.txt"), "home").expect("home");
            let home_loc = Location::local(&home);

            let folder = fixture();
            let nested_path = folder.path().join("documents/nested");
            std::fs::create_dir(&nested_path).expect("nested");
            std::fs::write(nested_path.join("leaf.txt"), "leaf").expect("leaf");
            let (root, docs, nested, archive) = (
                Location::local(folder.path()),
                Location::local(folder.path().join("documents")),
                Location::local(&nested_path),
                Location::local(folder.path().join("archive")),
            );
            let root_name = root.display_name();

            // 1) Back/Forward/Up buttons keep focus until disabled (disabling hands focus to Forward).
            for loc in [&root, &docs, &nested] {
                host.app().open(loc.clone());
                wait_loc(&mut host, loc);
            }
            focus(&mut host, "list-back");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            wait_loc(&mut host, &docs);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list-back"));

            press(&mut host, Key::Text(" ".into()), Mods::default());
            wait_loc(&mut host, &root);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list-forward"));
            assert_eq!(
                all(&host.tree(), &|n| n["key"] == "list-back"
                    && n["states"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|x| x == "disabled")))
                .len(),
                1
            );

            press(&mut host, Key::Text(" ".into()), Mods::default());
            wait_loc(&mut host, &docs);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list-forward"));
            focus(&mut host, "list-up");
            press(&mut host, Key::Enter, Mods::default());
            wait_loc(&mut host, &root);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list-up"));

            // 2) Alt+Left/Up preserve sidebar and header button focus.
            host.app().open(docs.clone());
            wait_loc(&mut host, &docs);
            assert!(host.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("sidebar-place-home"))
            }));
            focus(&mut host, "sidebar-place-home");
            press(&mut host, Key::Left, alt);
            wait_loc(&mut host, &root);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("sidebar-place-home")
            );
            press(&mut host, Key::Right, alt);
            wait_loc(&mut host, &docs);
            focus(&mut host, "header-search");
            press(&mut host, Key::Up, alt);
            wait_loc(&mut host, &root);
            assert_eq!(focused_key(&mut host).as_deref(), Some("header-search"));

            // 3) Entering folder, filter history-back, sidebar, breadcrumb, and Ctrl+L focus listing.
            open(&mut host, LIST, folder.path());
            focus(&mut host, "list");
            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            wait_loc(&mut host, &docs);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list"));

            press(&mut host, Key::Text("f".into()), ctrl);
            assert!(host.run_until(PATIENCE, |h| field(h).is_some_and(|(_, f)| f)));
            host.runtime().update(|a, tx| {
                commands::run(a, "history-back", On::Focus, tx);
            });
            wait_loc(&mut host, &root);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list"));

            click_key(&mut host, "sidebar-place-home");
            wait_loc(&mut host, &home_loc);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list"));

            host.app().open(docs.clone());
            wait_loc(&mut host, &docs);
            let crumb = all(&host.tree(), &|n| {
                n["key"]
                    .as_str()
                    .is_some_and(|k| k.starts_with("location-"))
                    && n["name"] == root_name
            })[0]["key"]
                .as_str()
                .unwrap()
                .to_owned();
            click_key(&mut host, &crumb);
            wait_loc(&mut host, &root);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list"));

            press(&mut host, Key::Text("l".into()), ctrl);
            assert!(host.run_until(PATIENCE, |h| field(h).is_some_and(|(_, f)| f)));
            for ch in docs.display_path().chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            press(&mut host, Key::Enter, Mods::default());
            wait_loc(&mut host, &docs);
            assert_eq!(focused_key(&mut host).as_deref(), Some("list"));

            // 4) Parked tab nav, open Settings modal, and active F2 rename keep focus.
            open(&mut host, LIST, folder.path());
            let first_tab = shown_tab(host.app());
            host.runtime().update({
                let a = archive.clone();
                move |app, tx| {
                    tabs::open(app, Some(a), 1, tx);
                }
            });
            wait_loc(&mut host, &archive);
            focus(&mut host, "sidebar-place-home");
            let parked = tab_browser(host.app(), first_tab).expect("parked").clone();
            parked.navigate(docs.clone());
            assert!(
                host.run_until(PATIENCE, |_| parked.active_location().as_ref()
                    == Some(&docs)
                    && parked.column_snapshot(0).is_some_and(|s| !s.loading))
            );
            idle(&mut host);
            assert!(
                host.app().browser().active_location().as_ref() == Some(&archive)
                    && focused_key(&mut host).as_deref() == Some("sidebar-place-home")
            );

            host.runtime().update(|a, tx| {
                commands::run(a, "settings", On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| shell::modal_open(h.app())));
            idle(&mut host);
            let modal_focus = focused_key(&mut host);
            assert_ne!(modal_focus.as_deref(), Some("list"));
            host.app().open(root.clone());
            wait_loc(&mut host, &root);
            assert!(shell::modal_open(host.app()) && focused_key(&mut host) == modal_focus);
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| !shell::modal_open(h.app())));
            idle(&mut host);

            focus(&mut host, "list");
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.run_until(PATIENCE, |h| field(h) == Some(("todo.txt".into(), true))));
            let rename_focus = focused_key(&mut host);
            host.runtime().update(shell::regroup);
            idle(&mut host);
            assert!(
                field(&host) == Some(("todo.txt".into(), true))
                    && focused_key(&mut host) == rename_focus
            );
        },
    );
}
