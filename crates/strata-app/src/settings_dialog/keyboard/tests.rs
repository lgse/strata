// SPDX-License-Identifier: MIT

use rune::{Color, Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::{model::ActionDefinition, storage::config_directory};
use strata_desktop::keys::{
    Active, Binding, Command, Key as DesktopKey, Map,
    bindings::{
        ACTIONS_FOLDER, COPY, DUPLICATE, ESCAPE, FILTER_SLASH, FIND, FOCUS_NEXT, GO, GO_HOME,
        MAKE_FIRST_COLUMN, RENAME, SCROLL_PREVIEW_DOWN, SEARCH_SUBFOLDERS, SORT_BY_NAME,
        TENXER_MODE, TERMINAL, UP, YANK,
    },
    registry,
};
use strata_fs::services::ActionWriteRequest;

use super::{
    super::{
        PageId,
        tests::{click, has_state, press, type_text},
    },
    names::{name, title},
    rows::RowKeys,
    sections::sections,
};
use crate::{
    custom_actions,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process,
        view::{self, hosted_with, idle},
    },
};

const MODULE: &str = "settings_dialog::keyboard::tests";

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn open_keyboard(h: &mut Offscreen, q: &str) {
    click(h, "header-settings");
    click(h, "settings-nav-keyboard");
    click(h, super::SEARCH_KEY);
    type_text(h, q);
}

fn focused(h: &Offscreen) -> Option<String> {
    let t = h.tree();
    view::all(&t, &|n| has_state(n, "focused"))
        .first()
        .and_then(|n| n["key"].as_str().map(str::to_owned))
}

fn named<'a>(tree: &'a Value, name: &str) -> Vec<&'a Value> {
    view::all(tree, &|n| view::text(n, "name") == name)
}

fn saved_rename(h: &Offscreen, map: Map) -> Option<toml::Value> {
    let km = &shell::preferences(h.app()).keymap;
    match map {
        Map::Default => km.default.get(RENAME.id()).cloned(),
        Map::Tenxer => km.tenxer.get(RENAME.id()).cloned(),
    }
}

fn accels(list: &[&str]) -> toml::Value {
    toml::Value::Array(
        list.iter()
            .map(|a| toml::Value::String((*a).to_owned()))
            .collect(),
    )
}

fn live_binds(h: &Offscreen, accel: &str) -> bool {
    let b = Binding::parse(accel).unwrap();
    shell::live_keys(h.app())
        .keymap()
        .bindings(Map::Default, RENAME)
        .contains(&b)
}

fn set_search(h: &mut Offscreen, q: &str) {
    click(h, "settings-search-field");
    press(h, Key::Command('a'), ctrl());
    press(h, Key::Backspace, Mods::default());
    if !q.is_empty() {
        type_text(h, q);
    }
    h.runtime().frame(0.05);
    idle(h);
}

fn disabled(h: &Offscreen, key: &str) -> bool {
    let t = h.tree();
    has_state(view::all(&t, &|n| n["key"] == key)[0], "disabled")
}

#[test]
fn tables_list_only_runnable_commands_with_unique_names() {
    crate::startup::install_key_library().unwrap();
    let has = |m, c| sections(m).iter().any(|(_, cmds)| cmds.contains(&c));
    let under = |m, h, c| {
        sections(m)
            .iter()
            .any(|(title, cmds)| *title == h && cmds.contains(&c))
    };

    assert!(
        sections(Map::Default)
            .iter()
            .all(|(t, _)| *t != "10xer mode")
    );
    for c in [FIND, YANK, GO_HOME, ACTIONS_FOLDER] {
        assert!(!has(Map::Default, c));
    }
    for c in [SORT_BY_NAME, SEARCH_SUBFOLDERS, TERMINAL] {
        assert!(has(Map::Default, c));
    }
    for c in [FILTER_SLASH, TERMINAL] {
        assert!(!has(Map::Tenxer, c));
    }
    for c in [FIND, GO_HOME, ACTIONS_FOLDER, DUPLICATE] {
        assert!(has(Map::Tenxer, c));
    }
    assert!(
        under(Map::Tenxer, "Places", GO_HOME)
            && under(Map::Tenxer, "Preview", SCROLL_PREVIEW_DOWN)
            && under(Map::Tenxer, "10xer mode", TENXER_MODE)
            && under(Map::Tenxer, "Navigation", MAKE_FIRST_COLUMN)
    );

    for map in [Map::Default, Map::Tenxer] {
        let listed: Vec<Command> = sections(map)
            .into_iter()
            .flat_map(|(_, cmds)| cmds)
            .collect();
        for cmd in registry() {
            assert!(
                listed.iter().filter(|c| **c == cmd).count() <= 1,
                "{map:?}:{cmd:?}"
            );
        }
        let mut names: Vec<String> = listed.iter().map(|c| title(*c)).collect();
        names.sort();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before);
    }
    assert!(registry().all(|c| name(c) != c.id()));
}

#[test]
fn capture_refusal_russian_layout_structural_aliases_and_reopen_lifecycle() {
    run(
        "capture_refusal_russian_layout_structural_aliases_and_reopen_lifecycle",
        |mut host| {
            host.runtime().update(|a: &mut crate::App, _| {
                shell::saved(a).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    s.keymap.set_bindings(
                        Map::Default,
                        FOCUS_NEXT,
                        vec![
                            Binding::plain(DesktopKey::Tab),
                            Binding::plain(DesktopKey::F7),
                        ],
                    );
                });
            });
            idle(&mut host);

            let rk = RowKeys::of(Map::Default, RENAME);
            open_keyboard(&mut host, "Rename");

            // Taken key (Ctrl+C) and structural aliases (Ctrl+[, F7) are refused while capture stays waiting; real Escape cancels only capture.
            click(&mut host, &rk.add);
            assert_eq!(focused(&host).as_deref(), Some(rk.capture.as_str()));
            press(&mut host, Key::Text("c".into()), ctrl());
            let copy = title(COPY);
            assert_eq!(
                view::all(&host.tree(), &|n| n["role"] == "label"
                    && view::text(n, "name").contains("Ctrl+C")
                    && view::text(n, "name").contains(&copy))
                .len(),
                1
            );
            press(&mut host, Key::Command('['), ctrl());
            press(&mut host, Key::Function(7), Mods::default());
            assert!(
                host.app().settings_dialog.keyboard.capture.is_some()
                    && focused(&host).as_deref() == Some(rk.capture.as_str())
            );
            assert_eq!(saved_rename(&host, Map::Default), None);
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.is_open()
                    && focused(&host).as_deref() == Some(rk.add.as_str())
            );

            // Russian layout records physical KeyE as Latin <Control>e and dispatches live; chip remove / Backspace / Reset work.
            click(&mut host, &rk.add);
            host.runtime().key_with(
                KeyEvent {
                    key: Key::Text("у".into()),
                    mods: ctrl(),
                },
                rune::PhysicalKeyCode::KeyE,
                Some('у'),
            );
            while host.turn() {}
            assert!(
                saved_rename(&host, Map::Default)
                    == Some(accels(&["F2", "<Control>r", "<Control>e"]))
                    && live_binds(&host, "<Control>e")
            );

            click(&mut host, "settings-keymap-default-rename-chip-0");
            assert!(
                saved_rename(&host, Map::Default) == Some(accels(&["<Control>r", "<Control>e"]))
                    && !live_binds(&host, "F2")
            );
            click(&mut host, &rk.add);
            press(&mut host, Key::Backspace, Mods::default());
            assert_eq!(saved_rename(&host, Map::Default), Some(accels(&[])));
            click(&mut host, "settings-keymap-default-rename-reset");
            assert!(saved_rename(&host, Map::Default).is_none() && live_binds(&host, "F2"));

            // Reopening preserves query & active table, but ends active capture.
            click(&mut host, "settings-keymap-maps-1");
            click(&mut host, &RowKeys::of(Map::Tenxer, RENAME).add);
            assert!(host.runtime().accessibility_action(
                "settings-close",
                rune::rune_a11y::Action::Click,
                None
            ));
            idle(&mut host);
            click(&mut host, "header-settings");
            let st = &host.app().settings_dialog.keyboard;
            assert_eq!(
                (st.query.text.as_str(), st.shown, st.capture.is_none()),
                ("Rename", Map::Tenxer, true)
            );
        },
    );
}

#[test]
fn reset_all_isolates_dialog_preserves_other_map_and_restores_focus() {
    hosted_with(
        MODULE,
        "columns",
        "[keymap.default]\nrename = [\"<Control>e\"]\n[keymap.tenxer]\nrename = [\"r\"]\n".into(),
        "reset_all_isolates_dialog_preserves_other_map_and_restores_focus",
        |mut host| {
            open_keyboard(&mut host, "Rename");

            // Dismissing via Escape & Cancel preserves overrides, isolates Settings a11y, and restores focus.
            for dismiss in [
                (|h: &mut Offscreen| press(h, Key::Escape, Mods::default())) as fn(&mut Offscreen),
                |h| click(h, "settings-keymap-reset-all-secondary"),
            ] {
                click(&mut host, super::RESET_ALL_KEY);
                let t = host.tree();
                assert!(
                    view::all(&t, &|n| n["key"]
                        .as_str()
                        .is_some_and(|k| k.starts_with("settings-nav-")))
                    .is_empty()
                );
                assert_eq!(
                    focused(&host).as_deref(),
                    Some(super::reset_all::CONFIRM_KEY)
                );
                dismiss(&mut host);
                assert!(
                    !host.app().settings_dialog.keyboard.confirm_open()
                        && focused(&host).as_deref() == Some(super::RESET_ALL_KEY)
                );
                assert_eq!(
                    saved_rename(&host, Map::Default),
                    Some(accels(&["<Control>e"]))
                );
            }

            // Confirming Reset on Tenxer preserves Default override and focuses Tenxer segment.
            click(&mut host, "settings-keymap-maps-1");
            click(&mut host, super::RESET_ALL_KEY);
            click(&mut host, super::reset_all::CONFIRM_KEY);
            assert!(
                saved_rename(&host, Map::Tenxer).is_none()
                    && saved_rename(&host, Map::Default) == Some(accels(&["<Control>e"]))
            );
            assert!(
                disabled(&host, super::RESET_ALL_KEY)
                    && focused(&host).as_deref() == Some("settings-keymap-maps-1")
            );

            // Confirming Reset on Default via Enter focuses Default segment and stays there.
            click(&mut host, "settings-keymap-maps-0");
            click(&mut host, super::RESET_ALL_KEY);
            press(&mut host, Key::Enter, Mods::default());
            assert!(
                saved_rename(&host, Map::Default).is_none()
                    && disabled(&host, super::RESET_ALL_KEY)
            );
            host.runtime().frame(0.1);
            idle(&mut host);
            assert_eq!(focused(&host).as_deref(), Some("settings-keymap-maps-0"));
        },
    );
}

#[test]
fn search_filters_keyboard_auto_switches_maps_and_refreshes_live() {
    run(
        "search_filters_keyboard_auto_switches_maps_and_refreshes_live",
        |mut host| {
            let dir = config_directory().join("actions/resize");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("action.toml"), "schema_version = 1\nid = \"resize\"\nname = \"Resize images\"\nenabled = true\nmenu = \"top\"\n[when]\nextensions = [\"png\"]\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{paths}\"]\n").unwrap();
            host.runtime().update(|a, _| {
                glib::MainContext::default()
                    .spawn_local(custom_actions::shared_registry(a).reload());
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .custom_actions
                    .catalog()
                    .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Resize images"))
            }));

            click(&mut host, "header-settings");
            set_search(&mut host, "pictures");
            assert_eq!(
                (
                    host.app().settings_dialog.page,
                    host.app().settings_dialog.keyboard.built
                ),
                (PageId::General, false)
            );
            click(&mut host, "settings-nav-keyboard");
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Tenxer);

            // 10xer-only & Default-only searches auto-switch maps; manual switch keeps switcher mounted.
            set_search(&mut host, "Sort chord");
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Tenxer);
            click(&mut host, "settings-keymap-maps-0");
            assert!(!named(&host.tree(), "No matching shortcuts").is_empty());
            assert!(
                host.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(super::MAPS_KEY))
            );

            click(&mut host, "settings-keymap-maps-1");
            set_search(&mut host, &title(FILTER_SLASH));
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);

            // Live keybind edit refreshes Settings search index immediately; in-page search filters active map only.
            set_search(&mut host, "Rename");
            click(&mut host, &RowKeys::of(Map::Default, RENAME).add);
            press(&mut host, Key::Text("e".into()), ctrl());
            set_search(&mut host, "Ctrl+E");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert!(!named(&host.tree(), "Add a key for “Rename”").is_empty());

            set_search(&mut host, "");
            click(&mut host, super::SEARCH_KEY);
            type_text(&mut host, &title(FIND));
            assert!(!named(&host.tree(), "No matching shortcuts").is_empty());
            click(&mut host, "settings-keymap-maps-1");
            assert!(named(&host.tree(), "No matching shortcuts").is_empty());
        },
    );
}

#[test]
fn inactive_chips_reflect_type_to_search_and_unbound_chords_and_observe_actions_live() {
    in_own_process(
        &format!(
            "{MODULE}::inactive_chips_reflect_type_to_search_and_unbound_chords_and_observe_actions_live"
        ),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            idle(&mut first);
            idle(&mut second);

            // Inactive chip visual state updates live when toggling type-to-search or unbinding 10xer chord trigger.
            let chip_colors = |h: &Offscreen, base: &str, idx: usize| {
                let (bk, lk) = (
                    format!("{base}-chip-{idx}-box"),
                    format!("{base}-chip-{idx}-label"),
                );
                let els = h.elements();
                let b = els
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(bk.as_str()))
                    .unwrap();
                let l = els
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(lk.as_str()))
                    .unwrap();
                (b.fill, l.text_color)
            };
            open_keyboard(&mut first, &title(UP));
            let up_base = RowKeys::of(Map::Default, UP).base;
            let (muted, base) = (
                first.app().look.kit.c.text_muted,
                first.app().look.kit.c.text_base,
            );
            assert_eq!(
                chip_colors(&first, &up_base, 1),
                (Color::TRANSPARENT, Some(muted))
            );
            click(&mut first, &format!("{up_base}-typing"));
            let (nf, ni) = chip_colors(&first, &up_base, 1);
            assert!(nf != Color::TRANSPARENT && ni == Some(base));

            first.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.keymap.set_bindings(Map::Tenxer, GO, Vec::new()))
            });
            idle(&mut first);
            click(&mut first, "settings-keymap-maps-1");
            click(&mut first, super::SEARCH_KEY);
            press(&mut first, Key::Command('a'), ctrl());
            press(&mut first, Key::Backspace, Mods::default());
            type_text(&mut first, &title(GO_HOME));
            assert_eq!(
                chip_colors(&first, &RowKeys::of(Map::Tenxer, GO_HOME).base, 0),
                (Color::TRANSPARENT, Some(muted))
            );

            // Window 2 Keyboard page observes shared custom action registry live on create and rename.
            open_keyboard(&mut second, "Custom action 1");
            assert!(
                second.app().settings_dialog.actions.is_observing()
                    && !named(&second.tree(), "No action").is_empty()
            );
            for (label, is_create) in [("Quick Resize", true), ("Batch Convert", false)] {
                let req = ActionWriteRequest {
                    definition: ActionDefinition::parse(&format!(
                        "schema_version = 1\nid = \"kb-sync\"\nname = \"{label}\"\nmenu = \"top\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{{paths}}\"]\n"
                    )).unwrap(),
                    script: None,
                };
                first.runtime().update(|a, _| {
                    let reg = custom_actions::shared_registry(a);
                    glib::MainContext::default().spawn_local(async move {
                        if is_create {
                            reg.create(req).await.unwrap();
                        } else {
                            reg.write(req).await.unwrap();
                        }
                    });
                });
                assert!(first.run_until(PATIENCE, |h| {
                    h.app()
                        .custom_actions
                        .catalog()
                        .is_some_and(|c| c.actions().iter().any(|a| a.name() == label))
                }));
                idle(&mut second);
                assert!(!named(&second.tree(), label).is_empty());
            }
            assert!(named(&second.tree(), "Quick Resize").is_empty());
        },
    );
}
