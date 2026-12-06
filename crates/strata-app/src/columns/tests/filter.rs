// SPDX-License-Identifier: MIT

use std::path::Path;

use super::{MODULE, find, fixture, idle, open, press, seen, text, wait};
use crate::{
    commands::Holds,
    filter::Filter,
    host::offscreen::Offscreen,
    slots::Part,
    test_support::{PATIENCE, hosted},
};

fn fields(host: &Offscreen) -> Vec<(String, String)> {
    find(&host.tree(), &|n| n["role"] == "text-input")
        .into_iter()
        .map(|n| (text(n, "name"), text(n, "value")))
        .collect()
}
fn focused_field(host: &Offscreen) -> bool {
    find(&host.tree(), &|n| n["role"] == "text-input")
        .iter()
        .any(|n| {
            n["states"]
                .as_array()
                .is_some_and(|s| s.iter().any(|st| st == "focused"))
        })
}
fn type_text(host: &mut Offscreen, typed: &str) {
    for ch in typed.chars() {
        press(host, &ch.to_string());
    }
}
fn found_under(folder: &Path, name: &str) -> bool {
    std::fs::read_dir(folder).ok().is_some_and(|es| {
        es.filter_map(Result::ok)
            .any(|e| e.file_name() == name || (e.path().is_dir() && found_under(&e.path(), name)))
    })
}
fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}

#[test]
fn columns_filter_view_switch_chrome_dismiss_tab_rename_and_hidden() {
    hosted(
        MODULE,
        "filter::columns_filter_view_switch_chrome_dismiss_tab_rename_and_hidden",
        |mut host| {
            // 1) Ctrl+F persists across Columns <-> Icons, Escape in Icons releases Holds::Filter; sort menu keeps it; chrome closes it.
            let folder = fixture();
            std::fs::write(folder.path().join(".hidden"), "secret-entry.txt\n").expect("hidden");
            std::fs::write(folder.path().join("secret-entry.txt"), "s").expect("secret");
            open(&mut host, folder.path());
            press(&mut host, "End");
            wait(&mut host, "todo", |s| {
                s.focused.as_deref() == Some("todo.txt")
            });
            press(&mut host, "ctrl+f");
            type_text(&mut host, "photo");
            wait(&mut host, "photo", |s| s.panes[0].names() == ["photo.txt"]);

            press(&mut host, "ctrl+2");
            assert!(host.run_until(PATIENCE, |h| seen(h).panes.is_empty()
                && fields(h) == [("Filter icons (Ctrl+F)".into(), "photo".into())]
                && focused_field(h)));
            assert!(
                <Filter as Part>::keyboard(host.app()) == Some(Holds::Filter)
                    && find(&host.tree(), &|n| n["name"] == "Search results").len() == 1
            );
            press(&mut host, "Escape");
            assert!(
                host.run_until(PATIENCE, |h| fields(h).is_empty())
                    && <Filter as Part>::keyboard(host.app()).is_none()
            );

            press(&mut host, "ctrl+1");
            wait(&mut host, "cols", |s| !s.panes.is_empty());
            press(&mut host, "ctrl+f");
            type_text(&mut host, "photo");
            wait(&mut host, "photo", |s| s.panes[0].names() == ["photo.txt"]);
            click_key(&mut host, "columns-sort-0");
            press(&mut host, "Escape");
            assert_eq!(
                fields(&host),
                [("Filter this pane (Ctrl+F)".into(), "photo".into())]
            );
            click_key(&mut host, "header-appearance");
            assert!(host.run_until(PATIENCE, |h| fields(h).is_empty()));
            assert_eq!(
                wait(&mut host, "restored", |s| s.panes[0]
                    .names()
                    .contains(&"todo.txt"))
                .panes[0]
                    .selected(),
                ["todo.txt"]
            );
            press(&mut host, "Escape");

            // 2) F2 + Tab renames filter hit on disk and commits without advancing; Ctrl+. reveals hidden hits.
            press(&mut host, "ctrl+f");
            type_text(&mut host, "t");
            wait(&mut host, "hits", |s| s.panes[0].names().len() > 2);
            press(&mut host, "Down");
            let first = wait(&mut host, "top", |s| s.focused.is_some())
                .focused
                .unwrap();
            press(&mut host, "F2");
            assert!(host.run_until(PATIENCE, |h| {
                fields(h).contains(&("Rename".into(), first.clone()))
            }));
            press(&mut host, "End");
            type_text(&mut host, "x");
            press(&mut host, "Tab");
            let renamed = format!("{first}x");
            assert!(host.run_until(PATIENCE, |_| found_under(folder.path(), &renamed)));
            let after = wait(&mut host, "ren", |s| {
                s.panes[0].names().contains(&renamed.as_str())
            });
            assert!(
                after.focused.as_deref() == Some(renamed.as_str())
                    && after.panes[0].selected() == [renamed.as_str()]
            );
            idle(&mut host);
            assert!(!fields(&host).iter().any(|(n, _)| n == "Rename"));
            press(&mut host, "Escape");

            press(&mut host, "ctrl+f");
            type_text(&mut host, "e");
            wait(&mut host, "report", |s| {
                s.panes[0].names().contains(&"report.md")
            });
            assert!(!seen(&host).panes[0].names().contains(&".hidden.txt"));
            press(&mut host, "ctrl+period");
            wait(&mut host, "hidden", |s| {
                let names = s.panes[0].names();
                names.contains(&".hidden.txt") && names.contains(&"secret-entry.txt")
            });
            idle(&mut host);

            let hidden_op = strata_kit::slots::collection::hidden_opacity(&host.app().look);
            let check_hits = |host: &mut Offscreen, mode: &'static str, detail_key: &str| {
                host.runtime().update(move |a, tx| {
                    let _ = crate::shell::show_view(a, mode, tx);
                });
                idle(host);
                let hits = if mode == "columns" {
                    host.app().columns.listings.shown(0).expect("columns hits")
                } else {
                    host.app().filter.pane.hits().expect("pane hits")
                };
                let id_of = |name: &str| {
                    use strata_components::contract::EntrySource;
                    (0..hits.len())
                        .map(|i| hits.entry(i))
                        .find(|e| e.name == name)
                        .unwrap_or_else(|| panic!("{mode} hits missing {name}"))
                        .id
                        .get()
                };
                let elements = host.runtime_ref().elements();
                for (name, want) in [
                    (".hidden.txt", hidden_op),
                    ("secret-entry.txt", hidden_op),
                    ("report.md", 1.0),
                ] {
                    let needle = format!("/row-{}/", id_of(name));
                    let label_op = elements
                        .iter()
                        .find(|e| {
                            !e.exiting
                                && e.path.contains(&needle)
                                && e.key.as_deref()
                                    == Some(strata_components::collection::element::LABEL)
                        })
                        .unwrap_or_else(|| panic!("{mode} hits missing label for {name}"))
                        .opacity;
                    assert!(
                        (label_op - want).abs() < 1e-4,
                        "{mode} hits label {name}: got {label_op}, want {want}"
                    );
                    let detail_op = elements
                        .iter()
                        .find(|e| {
                            !e.exiting
                                && e.path.contains(&needle)
                                && if detail_key == strata_components::icons_grid::DETAILS {
                                    e.key.as_deref() == Some(detail_key)
                                } else {
                                    e.path.contains(&format!("/{detail_key}/"))
                                        && e.key.as_deref()
                                            == Some(strata_components::collection::element::LABEL)
                                }
                        })
                        .unwrap_or_else(|| panic!("{mode} hits missing {detail_key} for {name}"))
                        .opacity;
                    assert!(
                        (detail_op - want).abs() < 1e-4,
                        "{mode} hits {detail_key} {name}: got {detail_op}, want {want}"
                    );
                }
            };
            check_hits(&mut host, "columns", "detail");
            check_hits(&mut host, "list", "path");
            check_hits(&mut host, "icons", strata_components::icons_grid::DETAILS);
        },
    );
}
