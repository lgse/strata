// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, TitlebarAction, Tx};
use strata_components::tabs::TabIcon;
use strata_core::model::{FolderColor, FolderColorValue, Location};
use strata_desktop::settings::Preferences;
use strata_kit::icons::IconName;

use super::{named, select, tab_icon};
use crate::{
    App, columns,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{shown_tab, tab_browser, tabs},
    },
    slots::color_of,
    test_support::{
        PATIENCE, fixture, held, hosted,
        view::{all, field, hosted_with, idle, press, text},
    },
};

mod badges;
mod drops;
mod reopen;

const MODULE: &str = "tab_strip::tests";
pub(super) const OPERATIONS_ACTIVE: &str = "File operations are still active";

pub(super) fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}
pub(super) fn opened(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
}
pub(super) fn located(host: &mut Offscreen, count: usize) -> Vec<Option<Location>> {
    assert!(host.run_until(PATIENCE, |h| {
        let o = tabs(h.app());
        o.len() == count
            && o.iter()
                .all(|&k| tab_browser(h.app(), k).is_some_and(|t| t.active_location().is_some()))
    }));
    tabs(host.app())
        .iter()
        .map(|k| tab_browser(host.app(), *k).and_then(|t| t.active_location()))
        .collect()
}
pub(super) fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|app, tx| out = Some(f(app, tx)));
    idle(host);
    out.unwrap()
}
pub(super) fn dialog(host: &Offscreen) -> Option<String> {
    all(&host.tree(), &|n| n["role"] == "dialog")
        .first()
        .map(|d| text(d, "name"))
}
fn bounds(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect("mounted")
        .visible
}
pub(super) fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = bounds(host, key);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let rt = host.runtime();
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    idle(host);
}
pub(super) fn keyboard(host: &mut Offscreen) -> Option<String> {
    act(host, |_, tx| tx.focused().map(str::to_owned))
}
fn typed(host: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(host);
}
fn drawn_in_shown_tab(host: &mut Offscreen, key: &str) -> bool {
    let tab = format!("tab-{}", shown_tab(host.app()).0);
    let els = host.runtime().elements();
    els.iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some(key))
        .any(|e| {
            std::iter::successors(e.parent, |&i| els[i].parent)
                .find(|&i| els[i].key.as_deref() == Some(tab.as_str()))
                .is_some_and(|i| !els[i].exiting)
        })
}

#[test]
fn empty_strip_drags_and_zooms_the_window_but_tabs_and_buttons_keep_their_presses() {
    hosted(
        MODULE,
        "empty_strip_drags_and_zooms_the_window_but_tabs_and_buttons_keep_their_presses",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            press(&mut host, Key::Text("t".into()), ctrl());
            located(&mut host, 2);
            let order = tabs(host.app()).to_vec();
            let key = strata_components::tabs::tab_key("tabs", super::id(order[0]));
            let [x, y, w, h] = bounds(&mut host, &key);
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            let rt = host.runtime();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x + w, y);
            assert_eq!(rt.take_titlebar_action(), None);
            rt.pointer_up(x + w, y);
            idle(&mut host);
            assert_eq!(tabs(host.app()), [order[1], order[0]]);

            click_key(&mut host, "tabs-new");
            located(&mut host, 3);

            let [x, y, w, h] = bounds(&mut host, "tabs");
            let (x, y) = (x + w - 10.0, y + h / 2.0);
            let rt = host.runtime();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_move(x - 16.0, y);
            assert_eq!(rt.take_titlebar_action(), Some(TitlebarAction::Drag));
            rt.pointer_up(x - 16.0, y);
            idle(&mut host);

            let interval = host.runtime_ref().double_click_interval;
            let _ = host.step_virtual(interval + 0.05);
            let rt = host.runtime();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            assert_eq!(rt.take_titlebar_action(), None);
            rt.pointer_down(x, y);
            assert_eq!(rt.take_titlebar_action(), Some(TitlebarAction::DoubleClick));
            rt.pointer_up(x, y);
        },
    );
}

#[test]
fn tab_switching_sidebar_focus_rename_mirror_and_busy_close_guards() {
    hosted(
        MODULE,
        "tab_switching_sidebar_focus_rename_mirror_and_busy_close_guards",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            assert!(drawn_in_shown_tab(&mut host, "sidebar"));

            let first = shown_tab(host.app());
            press(&mut host, Key::Text("t".into()), ctrl());
            assert!(tabs(host.app()).len() == 2 && drawn_in_shown_tab(&mut host, "sidebar"));
            let _ = located(&mut host, 2);
            let (second, view) = (
                shown_tab(host.app()),
                shell::view_focus(host.app()).unwrap(),
            );
            assert_eq!(keyboard(&mut host).as_deref(), Some(view));

            let b = all(&host.tree(), &|n| n["role"] == "tab")[0]["bounds"].clone();
            let at = |i: usize| b[i].as_f64().unwrap();
            #[expect(clippy::cast_possible_truncation, reason = "window points")]
            let (tx, ty) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
            let rt = host.runtime();
            rt.pointer_move(tx, ty);
            rt.pointer_down(tx, ty);
            rt.pointer_up(tx, ty);
            idle(&mut host);
            assert_eq!(shown_tab(host.app()), first);
            assert!(
                act(&mut host, |app, tx| select(app, second, tx))
                    && keyboard(&mut host).as_deref() == Some(view)
            );

            // Pending mirror in hidden tab opens child column only in its own tab.
            let docs = Location::local(folder.path().join("documents"));
            act(&mut host, |_, tx| tx.focus(view, true));
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.app().browser().focused_item().map(|(d, i, _)| (d, i)),
                Some((0, 1))
            );
            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            host.run_until(columns::MIRROR_WAIT.saturating_mul(3), |_| false);
            assert_eq!(host.app().browser().location_at(1), None);
            assert!(act(&mut host, |app, tx| select(app, second, tx)));
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().location_at(1)
                    == Some(docs.clone()))
            );

            // Pending rename commits on tab switch and closes editor on return.
            let todo = Location::local(folder.path().join("todo.txt"));
            act(&mut host, |app, tx| {
                assert_eq!(
                    run(app, "rename", On::Row((0, shell::id_of(app, &todo))), tx),
                    Outcome::Ran
                )
            });
            typed(&mut host, "zz");
            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            assert!(
                host.run_until(PATIENCE, |_| folder.path().join("zz.txt").exists()
                    && !folder.path().join("todo.txt").exists())
            );
            assert!(act(&mut host, |app, tx| select(app, second, tx)) && field(&host).is_none());

            // Active operation blocks closing its tab and blocks closing window when hidden.
            act(&mut host, |app, _| held::busy(&app.browser, "readme.md"));
            act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx));
            assert!(
                host.run_until(PATIENCE, |h| dialog(h).as_deref()
                    == Some(OPERATIONS_ACTIVE))
                    && tabs(host.app()).len() == 2
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| dialog(h).is_none()));
            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            click_key(&mut host, "window-close");
            assert!(
                host.run_until(PATIENCE, |h| dialog(h).as_deref()
                    == Some(OPERATIONS_ACTIVE))
                    && !shell::close_requested(host.app())
            );
        },
    );
}

#[test]
fn tab_numbers_past_the_end_select_the_last_tab() {
    hosted(
        MODULE,
        "tab_numbers_past_the_end_select_the_last_tab",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            for _ in 0..2 {
                press(&mut host, Key::Text("t".into()), ctrl());
            }
            let _ = located(&mut host, 3);
            let order = tabs(host.app()).to_vec();
            let ctrl_shift = Mods {
                shift: true,
                ..ctrl()
            };
            for tenxer in [false, true] {
                act(&mut host, |app, _| {
                    shell::saved(app).change(|s| s.tenxer_mode = tenxer);
                });
                for (digit, index) in [("1", 0), ("2", 1), ("3", 2), ("8", 2), ("0", 2)] {
                    let start = order[usize::from(index == 0)];
                    act(&mut host, |app, tx| select(app, start, tx));
                    if tenxer {
                        let view = shell::view_focus(host.app()).unwrap();
                        act(&mut host, |_, tx| tx.focus(view, true));
                        press(&mut host, Key::Text("t".into()), Mods::default());
                        press(&mut host, Key::Text(digit.into()), Mods::default());
                    } else {
                        press(&mut host, Key::Text(digit.into()), ctrl_shift);
                    }
                    assert_eq!(
                        shown_tab(host.app()),
                        order[index],
                        "digit {digit}, 10xer {tenxer}"
                    );
                }
            }
        },
    );
}

#[test]
fn open_in_tab_menu_ctrl_enter_and_tenxer_ctrl_shift_enter() {
    hosted(
        MODULE,
        "open_in_tab_menu_ctrl_enter_and_tenxer_ctrl_shift_enter",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            let first = Location::local(folder.path());
            let at = |n: &str| Location::local(folder.path().join(n));
            let cs = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };

            let names = ["documents", "pictures", "readme.md"].map(str::to_owned);
            act(&mut host, |app, _| {
                app.browser.select_entries_by_name_at(0, &names)
            });
            assert_eq!(
                act(&mut host, |app, tx| run(
                    app,
                    "open-in-tab",
                    On::Row((0, shell::id_of(app, &at("documents")))),
                    tx
                )),
                Outcome::Ran
            );
            assert_eq!(
                located(&mut host, 3),
                [
                    Some(first.clone()),
                    Some(at("documents")),
                    Some(at("pictures"))
                ]
            );
            assert_eq!(Some(&shown_tab(host.app())), tabs(host.app()).last());

            let (root_tab, view) = (tabs(host.app())[0], shell::view_focus(host.app()).unwrap());
            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));
            assert_eq!(
                act(&mut host, |app, tx| run(
                    app,
                    "open-in-tab",
                    On::Column(0),
                    tx
                )),
                Outcome::Ran
            );
            assert_eq!(located(&mut host, 4)[3], Some(first));
            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));
            act(&mut host, |app, tx| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
                app.browser
                    .select_entries_by_name_at(0, &["archive".into()]);
                tx.focus(view, true);
            });
            press(&mut host, Key::Enter, cs);
            assert_eq!(
                (tabs(host.app()).len(), shown_tab(host.app())),
                (4, root_tab)
            );
            press(&mut host, Key::Enter, ctrl());
            assert_eq!(located(&mut host, 5)[4], Some(at("archive")));
        },
    );
}

#[test]
fn filter_persistence_across_tab_switch_and_localized_strip_labels() {
    hosted_with(
        MODULE,
        "list",
        "language = \"fr\"\n".into(),
        "filter_persistence_across_tab_switch_and_localized_strip_labels",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            for (mode, expected) in [
                ("list", Some(("photo".to_owned(), true))),
                ("columns", None),
            ] {
                act(&mut host, |app, tx| {
                    let _ = crate::appearance::views::switch(app, mode, tx);
                    if let Some(v) = shell::view_focus(app) {
                        tx.focus(v.to_owned(), true);
                    }
                });
                press(&mut host, Key::Text("f".into()), ctrl());
                typed(&mut host, "photo");
                assert!(host.run_until(PATIENCE, |h| field(h) == Some(("photo".into(), true))));
                let first = shown_tab(host.app());
                act(&mut host, |app, tx| run(app, "tab-new", On::Focus, tx));
                assert!(act(&mut host, |app, tx| select(app, first, tx)));
                assert!(host.run_until(PATIENCE, |h| field(h) == expected));
                if expected.is_some() {
                    press(&mut host, Key::Escape, Mods::default());
                }
            }
            let tree = host.tree();
            let list = all(&tree, &|n| n["role"] == "tab-list")[0];
            assert_eq!(
                text(list, "name"),
                rust_i18n::t!("Tabs", locale = "fr").as_ref()
            );
            let exp = rust_i18n::t!("Close tab", locale = "fr").into_owned();
            let close: Vec<_> = all(list, &|n| n["role"] == "button")
                .into_iter()
                .map(|n| text(n, "name"))
                .collect();
            assert!(close.len() >= 2 && close.iter().all(|n| n == &exp));
        },
    );
}

#[test]
fn tab_icons_and_live_customization_clear_and_folder_rename() {
    let (home, proj, docs) = (
        Location::local("/home/tester"),
        Location::local("/home/tester/project"),
        Location::local("/home/tester/docs"),
    );
    let mut prefs = Preferences::default();
    for (loc, icon) in [
        (None, IconName::Home),
        (Some(Location::uri("trash:///")), IconName::Trash),
        (Some(Location::uri("sftp://e/s")), IconName::Network),
    ] {
        assert_eq!(
            tab_icon(loc.as_ref(), &home, &prefs),
            (TabIcon::Name(icon), None)
        );
    }
    let custom = FolderColorValue::Custom("#34d399".into());
    prefs.set_item_colors(
        &[Path::new("/home/tester/project").to_path_buf()],
        Some(&custom),
    );
    prefs.set_item_icon(Path::new("/home/tester/project"), Some("strata-terminal"));
    prefs.set_item_icon(Path::new("/home/tester/docs"), Some("emoji:🚀"));
    assert_eq!(
        tab_icon(Some(&proj), &home, &prefs),
        (
            TabIcon::Catalog("strata-terminal".into()),
            color_of(&custom)
        )
    );
    assert_eq!(
        tab_icon(Some(&docs), &home, &prefs),
        (TabIcon::Emoji("🚀".into()), None)
    );
    prefs.clear_item_customization(Path::new("/home/tester/project"));
    assert_eq!(
        tab_icon(Some(&proj), &home, &prefs),
        (TabIcon::Name(IconName::Folder), None)
    );

    hosted(
        MODULE,
        "tab_icons_and_live_customization_clear_and_folder_rename",
        |mut host| {
            let folder = fixture();
            let (documents, pictures) = (
                folder.path().join("documents"),
                folder.path().join("pictures"),
            );
            opened(&mut host, &documents);
            act(&mut host, |app, tx| {
                super::open_in_new_tab(app, Location::local(folder.path()), tx)
            });
            assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 2
                && h.app().browser().active_location() == Some(Location::local(folder.path()))
                && h.app().browser().column_entry_counts(0).is_some()));
            idle(&mut host);
            act(&mut host, |app, _| {
                app.browser
                    .select_entries_by_name_at(0, &["pictures".into()]);
                app.browser.activate_focused();
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(Location::local(&pictures))
                    && h.app().browser().column_entry_counts(1).is_some())
            );
            idle(&mut host);

            let (blue, green) = (
                FolderColorValue::Preset(FolderColor::Blue),
                FolderColorValue::Preset(FolderColor::Green),
            );
            act(&mut host, |app, _| {
                shell::change_customization(app, |s| {
                    s.set_item_colors(std::slice::from_ref(&documents), Some(&blue));
                    s.set_item_icon(&documents, Some("strata-terminal"));
                    s.set_item_colors(std::slice::from_ref(&pictures), Some(&green));
                    s.set_item_icon(&pictures, Some("emoji:🚀"));
                });
            });
            let c = named(host.app());
            assert_eq!(
                (&c[0].icon, c[0].tint),
                (&TabIcon::Catalog("strata-terminal".into()), color_of(&blue))
            );
            assert_eq!(
                (&c[1].icon, c[1].tint),
                (&TabIcon::Emoji("🚀".into()), color_of(&green))
            );

            act(&mut host, |app, _| {
                shell::change_customization(app, |s| s.clear_item_customization(&documents))
            });
            assert_eq!(
                (&named(host.app())[0].icon, named(host.app())[0].tint),
                (&TabIcon::Name(IconName::Folder), None)
            );

            act(&mut host, |app, tx| {
                assert_eq!(
                    run(
                        app,
                        "rename",
                        On::Row((0, shell::id_of(app, &Location::local(&pictures)))),
                        tx
                    ),
                    Outcome::Ran
                )
            });
            typed(&mut host, "photos");
            press(&mut host, Key::Enter, Mods::default());
            let new_path = folder.path().join("photos");
            assert!(host.run_until(PATIENCE, |h| new_path.exists()
                && h.app().browser().location_at(1) == Some(Location::local(&new_path))
                && shell::preferences(h.app()).item_icon(&new_path) == Some("emoji:🚀")));
            idle(&mut host);
            if host.app().browser().active_location() != Some(Location::local(&new_path)) {
                act(&mut host, |app, _| {
                    app.browser.select_entries_by_name_at(0, &["photos".into()]);
                    app.browser.activate_focused();
                });
                assert!(
                    host.run_until(PATIENCE, |h| h.app().browser().active_location()
                        == Some(Location::local(&new_path)))
                );
                idle(&mut host);
            }
            let r = named(host.app());
            assert_eq!(
                (&*r[1].name, &r[1].icon, r[1].tint),
                ("photos", &TabIcon::Emoji("🚀".into()), color_of(&green))
            );
        },
    );
}
