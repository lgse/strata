// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};
use strata_components::sidebar::Step;
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    startup::{UiThread, load_settings},
    tenxer::tests::{char_key, flash, has_key, k, key, node_name, pill, tap},
    test_support::{
        PATIENCE, in_own_process,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::keys::tests";
const STRIP_BUTTONS: [&str; 4] = [
    "tabs-new",
    "window-minimize",
    "window-maximize",
    "window-close",
];

fn mods(ctrl: bool, shift: bool) -> Mods {
    let mut m = Mods::default();
    (m.ctrl, m.cmd, m.shift) = (ctrl, ctrl, shift);
    m
}
fn focused(h: &Offscreen) -> Option<String> {
    h.elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}
fn focus(h: &mut Offscreen, target: &'static str) {
    h.runtime().update(move |_, tx| tx.focus(target, true));
    while h.turn() {}
}
fn wait_key(h: &mut Offscreen, name: &str) {
    assert!(h.run_until(PATIENCE, |h| has_key(h, name)), "{name}");
}
fn open_loc(h: &mut Offscreen, path: &Path) {
    let want = Some(Location::local(path));
    h.app().open(Location::local(path));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == want
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total > 0)
    }));
    while h.turn() {}
    h.app().browser().select(0, 0);
    while h.turn() {}
}
fn open_nested(h: &mut Offscreen) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let sub = root.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    for n in ["alpha.txt", "beta.txt", "gamma.txt"] {
        std::fs::write(sub.join(n), n).unwrap();
    }
    open_loc(h, &sub);
    (root, sub)
}
fn write_settings(body: &str) {
    let f = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, body).unwrap();
}
fn select_named(h: &mut Offscreen, name: &str) {
    let n = h.app().browser().column_entry_counts(0).unwrap().total;
    let pos = (0..n)
        .find(|&p| {
            h.app()
                .browser()
                .entry_at(0, p)
                .is_some_and(|e| e.display_name == name)
        })
        .unwrap();
    h.app().browser().select(0, pos);
    while h.turn() {}
}
fn hit_name(h: &Offscreen) -> Option<String> {
    crate::filter::targets::under_cursor(h.app()).map(|(_, e)| e.display_name)
}
fn prompt_hits(h: &mut Offscreen, trig: &str, q: &str, count: Option<usize>, cur: Option<&str>) {
    k(h, trig);
    for ch in q.chars() {
        k(h, &ch.to_string());
    }
    key(h, Key::Enter);
    assert!(h.run_until(PATIENCE, |h| {
        count.is_none_or(|n| {
            crate::filter::targets::displayed_at(h.app(), 0).is_some_and(|e| e.len() == n)
        }) && cur.map_or_else(
            || hit_name(h).is_some(),
            |w| hit_name(h).as_deref() == Some(w),
        )
    }));
    while h.turn() {}
}

#[test]
fn chrome_location_tabs_sidebar_menu_and_popover_blocking() {
    in_own_process(
        &format!("{MODULE}::chrome_location_tabs_sidebar_menu_and_popover_blocking"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let sb_items = |h: &Offscreen| -> Vec<String> {
                all(&h.tree(), &|n| {
                    text(n, "key").starts_with("sidebar-menu-item-")
                })
                .into_iter()
                .map(|n| text(n, "name"))
                .collect()
            };

            // 1. Columns: header keys, sidebar context menu & chord cancel, popover blocks Ctrl+Shift+K.
            {
                write_settings("tenxer_mode = true\nsingle_click_previews = false\n");
                let mut h = Offscreen::new(ui, load_settings());
                let (_root, sub) = open_nested(&mut h);
                let sub_loc = Some(Location::local(&sub));
                wait_key(&mut h, "header-sidebar-toggle");
                wait_key(&mut h, "sidebar-place-home");

                for ch in ["j", "h"] {
                    focus(&mut h, "header-sidebar-toggle");
                    k(&mut h, ch);
                    assert_eq!(focused(&h).as_deref(), Some(crate::columns::VIEW));
                    assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(0));
                    assert_eq!(h.app().browser().active_location(), sub_loc);
                }
                focus(&mut h, "header-sidebar-toggle");
                tap(&mut h, char_key("A"), mods(false, true));
                key(&mut h, Key::Delete);
                assert_eq!(focused(&h).as_deref(), Some("header-sidebar-toggle"));
                assert!(sub.join("alpha.txt").exists());
                tap(&mut h, Key::Tab, mods(false, true));
                assert_ne!(focused(&h).as_deref(), Some("header-sidebar-toggle"));

                focus(&mut h, "header-sidebar-toggle");
                k(&mut h, " ");
                assert_eq!(h.app().sidebar.step(), Step::Rail);
                focus(&mut h, "header-sidebar-toggle");
                key(&mut h, Key::Enter);
                key(&mut h, Key::Enter);
                wait_key(&mut h, "sidebar-place-home");

                focus(&mut h, "header-appearance");
                tap(&mut h, Key::Command('l'), mods(true, false));
                k(&mut h, "h");
                assert!(h.app().location.is_editing());
                key(&mut h, Key::Escape);

                for (mk, mm) in [
                    (Key::Function(10), mods(false, true)),
                    (Key::ContextMenu, Mods::default()),
                ] {
                    focus(&mut h, "sidebar-place-home");
                    tap(&mut h, mk, mm);
                    wait_key(&mut h, "sidebar-menu-menu");
                    assert_eq!(
                        sb_items(&h),
                        ["Open in New Tab", "Unpin", "Customize…", "Properties"]
                    );
                    key(&mut h, Key::Escape);
                }
                focus(&mut h, crate::columns::VIEW);
                k(&mut h, "g");
                focus(&mut h, "sidebar-place-home");
                tap(&mut h, Key::Function(10), mods(false, true));
                wait_key(&mut h, "sidebar-menu-menu");
                assert_eq!((pill(&h), flash(&h)), (None, None));
                key(&mut h, Key::Escape);

                focus(&mut h, "header-appearance");
                key(&mut h, Key::Enter);
                wait_key(&mut h, "appearance-columns");
                tap(&mut h, Key::Command('k'), mods(true, true));
                assert!(!h.app().palette.state().is_open());
                h.runtime().update(|a, _| {
                    shell::saved(a).change(|s| s.tenxer_mode = false);
                    shell::live_keys(a).follow(shell::preferences(a));
                });
                while h.turn() {}
                tap(&mut h, Key::Command('k'), mods(true, true));
                assert!(!h.app().palette.state().is_open());
                key(&mut h, Key::Escape);
                assert!(h.run_until(PATIENCE, |h| !has_key(h, "appearance-columns")));
                tap(&mut h, Key::Command('k'), mods(true, true));
                assert!(h.app().palette.state().is_open());
            }

            // 2. List + remapped context_menu: location bar, tab strip, remapped Alt+M sidebar menu.
            {
                write_settings(
                    "browser_mode = \"list\"\ntenxer_mode = true\nwindow_show_minimize = true\nwindow_show_maximize = true\nwindow_show_close = true\n[keymap.tenxer]\ncontext_menu = [\"<Alt>m\"]\n",
                );
                let mut h = Offscreen::new(ui, load_settings());
                let (_root, sub) = open_nested(&mut h);
                wait_key(&mut h, "location-copy");
                wait_key(&mut h, "sidebar-place-home");

                focus(&mut h, "location-copy");
                k(&mut h, "j");
                assert_eq!(focused(&h).as_deref(), Some(crate::list::VIEW));
                focus(&mut h, "location-copy");
                key(&mut h, Key::Delete);
                assert!(sub.join("alpha.txt").exists());
                key(&mut h, Key::Enter);
                assert!(
                    h.run_until(PATIENCE, |h| node_name(h, "location-copy").as_deref()
                        == Some("Path copied"))
                );

                focus(&mut h, crate::list::VIEW);
                k(&mut h, "t");
                k(&mut h, "n");
                wait_key(&mut h, "tabs-new");
                open_loc(&mut h, &sub);
                for held in STRIP_BUTTONS {
                    focus(&mut h, held);
                    assert_eq!(focused(&h).as_deref(), Some(held));
                    key(&mut h, Key::Delete);
                    assert!(sub.join("alpha.txt").exists(), "{held}");
                    k(&mut h, "j");
                    assert_eq!(focused(&h).as_deref(), Some(crate::list::VIEW), "{held}");
                }

                focus(&mut h, "sidebar-place-home");
                tap(&mut h, Key::Function(10), mods(false, true));
                key(&mut h, Key::ContextMenu);
                assert!(!has_key(&h, "sidebar-menu-menu"));
                let alt = Mods {
                    alt: true,
                    ..Default::default()
                };
                tap(&mut h, char_key("m"), alt);
                wait_key(&mut h, "sidebar-menu-menu");
                assert_eq!(
                    sb_items(&h),
                    ["Open in New Tab", "Unpin", "Customize…", "Properties"]
                );
            }
        },
    );
}

#[test]
fn preview_i_search_hit_paging_and_tab_round_trip_across_views() {
    in_own_process(
        &format!("{MODULE}::preview_i_search_hit_paging_and_tab_round_trip_across_views"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let miller = tempfile::tempdir().unwrap();
            let (alpha_dir, nested_dir, link_dir) = (
                miller.path().join("alpha_folder"),
                miller.path().join("beta_folder/deep/nested_dir"),
                miller.path().join("link_folder"),
            );
            std::fs::create_dir(&alpha_dir).unwrap();
            std::fs::create_dir_all(&nested_dir).unwrap();
            std::fs::write(alpha_dir.join("inside.txt"), "in").unwrap();
            std::fs::write(nested_dir.join("leaf.txt"), "leaf").unwrap();
            std::fs::write(miller.path().join("notes.txt"), "previewable\n").unwrap();
            std::fs::write(miller.path().join("package.deb"), b"!<arch>\n").unwrap();
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&alpha_dir, &link_dir).unwrap();
                std::os::unix::fs::symlink(
                    miller.path().join("missing"),
                    miller.path().join("broken_link"),
                )
                .unwrap();
            }

            let paging = tempfile::tempdir().unwrap();
            let sub = paging.path().join("sub");
            std::fs::create_dir(&sub).unwrap();
            for i in 0..24 {
                std::fs::write(paging.path().join(format!("doc-{i:02}.txt")), "top").unwrap();
            }
            for i in 0..4 {
                std::fs::write(sub.join(format!("deep-{i:02}.txt")), "deep").unwrap();
            }

            for (mode, view) in [
                ("columns", crate::columns::VIEW),
                ("list", crate::list::VIEW),
                ("icons", crate::icons::VIEW),
            ] {
                write_settings(&format!(
                    "browser_mode = \"{mode}\"\ntenxer_mode = true\nsingle_click_previews = false\ncolumns_mirror_selection = false\n"
                ));
                let mut h = Offscreen::new(ui, load_settings());
                open_loc(&mut h, miller.path());
                focus(&mut h, view);

                // 1. Columns `i` opens Miller child on dirs/symlink/`f`/`s` hits without moving focus.
                if mode == "columns" {
                    for (name, dir) in [("alpha_folder", &alpha_dir), ("link_folder", &link_dir)] {
                        select_named(&mut h, name);
                        k(&mut h, "i");
                        assert!(h.run_until(PATIENCE, |h| h.app().browser().location_at(1)
                            == Some(Location::local(dir))));
                        assert_eq!(h.app().columns.active_depth(), 0);
                    }
                    h.app().browser().close_column(1);
                    while h.turn() {}
                    for (trig, q, dir, search) in [
                        ("f", "alpha_folder", &alpha_dir, false),
                        ("s", "nested_dir", &nested_dir, true),
                    ] {
                        prompt_hits(&mut h, trig, q, None, Some(q));
                        k(&mut h, "i");
                        assert!(h.run_until(PATIENCE, |h| h.app().browser().location_at(1)
                            == Some(Location::local(dir))));
                        assert!(if search {
                            crate::filter::search_active(h.app())
                        } else {
                            crate::filter::results_shown(h.app())
                        });
                        key(&mut h, Key::Escape);
                    }
                    h.app().browser().close_column(1);
                    while h.turn() {}
                }

                // 2. `i` on non-previewable/broken link, Space no preview, `i` open/close, Tab with preview.
                for name in ["package.deb", "broken_link"] {
                    h.runtime().update(|a, _| a.tenxer.flash.clear());
                    while h.turn() {}
                    select_named(&mut h, name);
                    k(&mut h, "i");
                    assert!(
                        !crate::preview::is_open(h.app())
                            && flash(&h).as_deref() == Some("Nothing to preview")
                    );
                }
                select_named(&mut h, "notes.txt");
                k(&mut h, " ");
                assert!(!crate::preview::is_open(h.app()));
                select_named(&mut h, "notes.txt");
                k(&mut h, "i");
                assert!(h.run_until(PATIENCE, |h| crate::preview::is_open(h.app())));
                assert_eq!(focused(&h).as_deref(), Some(view));

                if mode == "columns" {
                    key(&mut h, Key::Tab);
                    assert_eq!(focused(&h).as_deref(), Some("header-sidebar-toggle"));
                    k(&mut h, "h");
                    k(&mut h, "l");
                    assert!(h.run_until(PATIENCE, |h| {
                        focused(h)
                            .as_deref()
                            .is_some_and(|x| x.starts_with("preview"))
                    }));
                    key(&mut h, Key::Tab);
                    assert_ne!(focused(&h).as_deref(), Some(view));
                    focus(&mut h, "preview-code");
                    tap(&mut h, Key::Tab, mods(false, true));
                    assert!(h.run_until(PATIENCE, |h| focused(h).as_deref() == Some(view)));
                }
                h.runtime().update(|a, _| a.tenxer.flash.clear());
                while h.turn() {}
                select_named(&mut h, "package.deb");
                k(&mut h, "i");
                assert!(!crate::preview::is_open(h.app()) && flash(&h).is_none());

                // 3. Tab round-trip: listing -> header, h/j return, Shift+Tab stays, footer->listing.
                wait_key(&mut h, "header-sidebar-toggle");
                focus(&mut h, view);
                for back in ["h", "j"] {
                    key(&mut h, Key::Tab);
                    assert_eq!(focused(&h).as_deref(), Some("header-sidebar-toggle"));
                    k(&mut h, back);
                    assert_eq!(focused(&h).as_deref(), Some(view));
                }
                tap(&mut h, Key::Tab, mods(false, true));
                assert_eq!(focused(&h).as_deref(), Some(view));
                focus(&mut h, "footer-shortcuts");
                key(&mut h, Key::Tab);
                assert_eq!(focused(&h).as_deref(), Some(view));

                // 4. `s` search hits swallow paging/Home/End/Ctrl+R; G/gg, `f`, and listing page & invert.
                open_loc(&mut h, paging.path());
                focus(&mut h, view);
                let sb0 = h.app().sidebar.step();
                prompt_hits(&mut h, "s", "txt", Some(28), None);
                let first = hit_name(&h).unwrap();
                let sw = |h: &mut Offscreen, cur: &str, ks: &[(Key, Mods)]| {
                    for (kk, mm) in ks {
                        tap(h, kk.clone(), *mm);
                        assert_eq!(hit_name(h).as_deref(), Some(cur));
                        assert!(
                            crate::filter::targets::selected(h.app())
                                .unwrap_or_default()
                                .is_empty()
                        );
                        assert_eq!(h.app().sidebar.step(), sb0);
                    }
                };
                sw(
                    &mut h,
                    &first,
                    &[
                        (Key::End, Mods::default()),
                        (Key::PageDown, Mods::default()),
                        (Key::Command('d'), mods(true, false)),
                        (Key::Command('r'), mods(true, false)),
                    ],
                );
                tap(&mut h, char_key("G"), mods(false, true));
                let last = hit_name(&h).unwrap();
                assert_ne!(last, first);
                sw(
                    &mut h,
                    &last,
                    &[
                        (Key::Home, Mods::default()),
                        (Key::PageUp, Mods::default()),
                        (Key::Command('u'), mods(true, false)),
                    ],
                );
                k(&mut h, "g");
                k(&mut h, "g");
                assert_eq!(hit_name(&h).as_deref(), Some(first.as_str()));
                key(&mut h, Key::Escape);

                prompt_hits(&mut h, "f", "txt", Some(24), None);
                let f0 = hit_name(&h).unwrap();
                tap(&mut h, Key::Command('d'), mods(true, false));
                assert_ne!(hit_name(&h).as_deref(), Some(f0.as_str()));
                tap(&mut h, Key::Command('u'), mods(true, false));
                assert_eq!(hit_name(&h).as_deref(), Some(f0.as_str()));
                tap(&mut h, Key::Command('r'), mods(true, false));
                assert_eq!(
                    crate::filter::targets::selected(h.app())
                        .unwrap_or_default()
                        .len(),
                    24
                );
                key(&mut h, Key::Escape);

                h.app().browser().select(0, 0);
                while h.turn() {}
                let sb_exp = shell::preferences(h.app()).sidebar_expanded;
                for (dn, up) in [
                    (
                        (Key::PageDown, Mods::default()),
                        (Key::PageUp, Mods::default()),
                    ),
                    (
                        (Key::Command('f'), mods(true, false)),
                        (Key::Command('b'), mods(true, false)),
                    ),
                ] {
                    tap(&mut h, dn.0, dn.1);
                    assert!(
                        h.app()
                            .browser()
                            .focused_item()
                            .is_some_and(|(_, p, _)| p > 0)
                    );
                    assert!(
                        !crate::filter::is_open(h.app()) && h.app().tenxer.prompt.kind().is_none()
                    );
                    tap(&mut h, up.0, up.1);
                    assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(0));
                    assert_eq!(
                        (
                            h.app().sidebar.step(),
                            shell::preferences(h.app()).sidebar_expanded
                        ),
                        (sb0, sb_exp)
                    );
                }
                tap(&mut h, Key::Command('r'), mods(true, false));
                assert_eq!(h.app().browser().selected_positions(0).len(), 24);
            }
        },
    );
}

#[test]
fn multi_window_tenxer_and_type_to_search_sync_updates_sibling_shortcuts_and_dispatch() {
    use crate::{
        chooser::source::ChooserFileSource,
        portal::{ChooserKind, ChooserRequest},
    };
    use strata_desktop::keys::Map;

    in_own_process(
        &format!(
            "{MODULE}::multi_window_tenxer_and_type_to_search_sync_updates_sibling_shortcuts_and_dispatch"
        ),
        &[],
        || {
            write_settings(
                "tenxer_mode = false\ntype_to_search = true\n[keymap.default]\nrename = [\"F2\", \"o\"]\n",
            );
            let ui = UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let (_root, sub) = open_nested(&mut first);
            open_loc(&mut second, &sub);
            let req = ChooserRequest {
                token: "tenxer-sync-chooser".into(),
                kind: ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                title: "Open".into(),
                accept_label: "Open".into(),
                modal: false,
                parent: None,
                initial_directory: sub.clone(),
                filters: vec![],
                current_filter: None,
                choices: vec![],
                parent_size_hint: None,
            };
            let app = App::new_chooser(
                &ui,
                shell::share_settings(first.app()),
                (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
            );
            let mut chooser = Offscreen::from_app(ui, app, (1200.0, 800.0));
            open_loc(&mut chooser, &sub);

            focus(&mut second, crate::columns::VIEW);
            key(&mut second, Key::Function(1));
            assert_eq!(
                crate::shortcuts::row_keys(second.app(), "Rename").as_deref(),
                Some("F2")
            );
            for (tts, want) in [(false, "F2 / o"), (true, "F2")] {
                first
                    .runtime()
                    .update(move |a, _| shell::saved(a).change(|s| s.type_to_search = tts));
                assert!(second.run_until(PATIENCE, |h| {
                    crate::shortcuts::row_keys(h.app(), "Rename").as_deref() == Some(want)
                }));
            }
            key(&mut second, Key::Escape);

            tap(&mut first, Key::Command('m'), mods(true, true));
            assert!(second.run_until(PATIENCE, |h| shell::preferences(h.app()).tenxer_mode));
            assert!(chooser.run_until(PATIENCE, |h| shell::preferences(h.app()).tenxer_mode));
            focus(&mut second, crate::columns::VIEW);
            k(&mut second, "g");
            assert_eq!(
                (pill(&second).as_deref(), Map::active()),
                (Some("g-"), Map::Tenxer)
            );
            key(&mut second, Key::Escape);
            focus(&mut chooser, crate::columns::VIEW);
            k(&mut chooser, "y");
            assert_eq!(
                flash(&chooser).as_deref(),
                Some("Not available in the file chooser")
            );

            tap(&mut first, Key::Command('m'), mods(true, true));
            assert!(second.run_until(PATIENCE, |h| !shell::preferences(h.app()).tenxer_mode));
            focus(&mut second, crate::columns::VIEW);
            k(&mut second, "a");
            assert_eq!(Map::active(), Map::Default);
            assert!(crate::filter::is_open(second.app()));
            key(&mut second, Key::Escape);
            first
                .runtime()
                .update(|a, _| shell::saved(a).change(|s| s.type_to_search = false));
            assert!(second.run_until(PATIENCE, |h| !shell::preferences(h.app()).type_to_search));
            focus(&mut second, crate::columns::VIEW);
            k(&mut second, "a");
            assert!(!crate::filter::is_open(second.app()));
        },
    );
}
