// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, Mods, accesskit::SortDirection as A11ySort};
use strata_components::{contract::EntrySource, thumbnails::State};
use strata_core::model::Location;

use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, in_own_process,
        view::{
            Shape, all, assert_browser_agrees, browser_holds, field, idle, open, press, seen, shift,
        },
    },
};

const MODULE: &str = "list::tests";
const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn mixed() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("folder");
    std::fs::create_dir(dir.path().join("docs")).expect("folder");
    for name in ["a.png", "b.txt", "c.txt", "z.png"] {
        std::fs::write(dir.path().join(name), name).expect("file");
    }
    dir
}
fn settle(host: &mut Offscreen) {
    host.run_until(Duration::from_millis(300), |_| false);
    idle(host);
}
fn host_list(ui: UiThread, extra: &str) -> Offscreen {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
    std::fs::write(file, format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\ngroup_by_type = true\n{extra}")).expect("settings");
    Offscreen::new(ui, startup::load_settings())
}

#[test]
fn grouped_ordering_shift_range_tab_rename_sort_headers_and_thumbnails() {
    in_own_process(
        &format!("{MODULE}::grouped_ordering_shift_range_tab_rename_sort_headers_and_thumbnails"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let folder = mixed();
            let missing = Location::local(folder.path().join("missing"));

            // 1) Grouped ordering ends agree across sort key, direction, and folders_first matrix.
            for cfg in [
                "sort_key = \"name\"\nfolders_first = true\n",
                "sort_key = \"type\"\nsort_direction = \"ascending\"\nfolders_first = true\n",
                "sort_key = \"type\"\nsort_direction = \"descending\"\nfolders_first = false\n",
            ] {
                let mut host = host_list(ui, cfg);
                let listed = open(&mut host, LIST, folder.path());
                settle(&mut host);
                let shown = seen(&host, LIST);
                let names = shown.names();
                assert!(
                    listed.names() == names
                        && all(&host.tree(), &|n| n["role"] == "heading").len() == 3
                );
                assert_eq!(
                    browser_holds(&host).1.as_deref(),
                    names.first().copied(),
                    "{cfg}"
                );
                let b = host.app().browser().clone();
                b.reveal_locations(Location::local(folder.path()), vec![missing.clone()]);
                settle(&mut host);
                b.move_selection(-1);
                settle(&mut host);
                assert_eq!(
                    browser_holds(&host).1.as_deref(),
                    names.last().copied(),
                    "{cfg}"
                );
            }

            // 2) Shift range and Tab rename cross group boundaries in shown order.
            let mut host = host_list(ui, "");
            open(&mut host, LIST, folder.path());
            settle(&mut host);
            let names: Vec<String> = seen(&host, LIST)
                .names()
                .into_iter()
                .map(str::to_owned)
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            fn ext(n: &str) -> &str {
                n.rsplit_once('.').map_or("", |(_, e)| e)
            }
            let at = (1..refs.len())
                .find(|i| ext(refs[*i]) != ext(refs[i - 1]))
                .expect("2 groups");

            press(&mut host, Key::Home, Mods::default());
            for _ in 1..at {
                press(&mut host, Key::Down, Mods::default());
            }
            press(&mut host, Key::Down, shift());
            let after = seen(&host, LIST);
            assert!(
                after.selected == [refs[at - 1], refs[at]]
                    && after.focused.as_deref() == Some(refs[at])
            );
            assert_browser_agrees(&host, LIST, "Shift+Down");

            press(&mut host, Key::Home, Mods::default());
            for _ in 1..at {
                press(&mut host, Key::Down, Mods::default());
            }
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.run_until(PATIENCE, |h| field(h)
                == Some((names[at - 1].clone(), true))));
            press(&mut host, Key::Tab, Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| field(h) == Some((names[at].clone(), true)))
                    && browser_holds(&host).0 == [names[at].clone()]
            );
            press(&mut host, Key::Escape, Mods::default());

            // 3) Column sort headers expose AccessKit sort_direction + description.
            let header = |h: &mut Offscreen, key: &str| {
                h.runtime()
                    .accessibility_tree()
                    .nodes
                    .into_iter()
                    .find(|(_, n)| n.author_id() == Some(key))
                    .map(|(_, n)| (n.description().map(str::to_owned), n.sort_direction()))
            };
            let click = |h: &mut Offscreen, key: &str| {
                let r = h
                    .elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .expect(key)
                    .visible;
                let (x, y) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
                h.runtime().pointer_move(x, y);
                h.runtime().pointer_down(x, y);
                h.turn();
                h.runtime().pointer_up(x, y);
                settle(h);
            };
            assert_eq!(
                header(&mut host, "head-name"),
                Some((Some("Sorted ascending".into()), Some(A11ySort::Ascending)))
            );
            click(&mut host, "head-name");
            assert_eq!(
                header(&mut host, "head-name"),
                Some((Some("Sorted descending".into()), Some(A11ySort::Descending)))
            );
            click(&mut host, "head-size");
            assert_eq!(header(&mut host, "head-name"), Some((None, None)));
            assert_eq!(
                header(&mut host, "head-size"),
                Some((Some("Sorted descending".into()), Some(A11ySort::Descending)))
            );

            // 4) Image rows request thumbnails in each opened folder.
            let img = tempfile::tempdir().expect("img");
            std::fs::write(img.path().join("one.png"), "one").expect("w");
            std::fs::create_dir(img.path().join("inner")).expect("mkdir");
            std::fs::write(img.path().join("inner/two.png"), "two").expect("w");
            for (shown, image) in [
                (img.path().to_owned(), "one.png"),
                (img.path().join("inner"), "two.png"),
            ] {
                open(&mut host, LIST, &shown);
                settle(&mut host);
                let l = host.app().list.single.pane.listing().expect("listing");
                let key = (0..l.len())
                    .find_map(|i| (l.entry(i).name == image).then(|| l.entry(i).thumbnail))
                    .flatten()
                    .expect("key");
                assert_ne!(
                    shell::thumbnails(host.app()).state(key),
                    State::Empty,
                    "{image}"
                );
            }
        },
    );
}

mod menu;
mod plugin_columns;
mod refresh;
mod saved;
mod tooltips;
