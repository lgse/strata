// SPDX-License-Identifier: MIT

use rune::{Color, Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::storage::config_directory;
use strata_desktop::keys::{
    Active, Binding, Command, Map,
    bindings::{
        ACTIONS_FOLDER, COPY, DUPLICATE, FILTER_SLASH, FIND, GO, GO_HOME, RENAME,
        SCROLL_PREVIEW_DOWN, SEARCH_SUBFOLDERS, SORT_BY_NAME, TENXER_MODE, TERMINAL, UP, YANK,
    },
    registry,
};

use super::{
    super::{
        PageId,
        tests::{click, click_at, has_state, press},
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
        PATIENCE, hosted, in_own_process, send_key,
        view::{self, hosted_with, idle},
    },
};

const MODULE: &str = "settings_dialog::keyboard::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn type_text(host: &mut Offscreen, typed: &str) {
    for character in typed.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            },
        );
    }
    idle(host);
}

/// Opens Settings on the Keyboard page with `query` in the keybind search.
fn open_keyboard(host: &mut Offscreen, query: &str) {
    click(host, "header-settings");
    click(host, "settings-nav-keyboard");
    click(host, super::SEARCH_KEY);
    type_text(host, query);
}

fn focused(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    let nodes = view::all(&tree, &|node| has_state(node, "focused"));
    nodes
        .first()
        .and_then(|node| node["key"].as_str().map(str::to_owned))
}

fn named<'a>(tree: &'a Value, name: &str) -> Vec<&'a Value> {
    view::all(tree, &|node| view::text(node, "name") == name)
}

fn saved_rename(host: &Offscreen, map: Map) -> Option<toml::Value> {
    let keymap = &shell::preferences(host.app()).keymap;
    let entries = match map {
        Map::Default => &keymap.default,
        Map::Tenxer => &keymap.tenxer,
    };
    entries.get(RENAME.id()).cloned()
}

fn accelerators(list: &[&str]) -> toml::Value {
    toml::Value::Array(
        list.iter()
            .map(|a| toml::Value::String((*a).to_owned()))
            .collect(),
    )
}

fn live_binds(host: &Offscreen, binding: Binding) -> bool {
    shell::live_keys(host.app())
        .keymap()
        .bindings(Map::Default, RENAME)
        .contains(&binding)
}

fn parsed(accelerator: &str) -> Binding {
    Binding::parse(accelerator).expect("accelerator")
}

fn rename_keys() -> RowKeys {
    RowKeys::of(Map::Default, RENAME)
}

#[test]
fn a_taken_key_is_refused_with_its_owner_and_the_capture_keeps_waiting() {
    hosted(
        MODULE,
        "a_taken_key_is_refused_with_its_owner_and_the_capture_keeps_waiting",
        |mut host| {
            open_keyboard(&mut host, "Rename");
            click(&mut host, &rename_keys().add);
            assert_eq!(
                focused(&host).as_deref(),
                Some(rename_keys().capture.as_str())
            );

            press(&mut host, Key::Text("c".into()), ctrl());
            let tree = host.tree();
            let copy = title(COPY);
            let refusals = view::all(&tree, &|node| {
                node["role"] == "label"
                    && view::text(node, "name").contains("Ctrl+C")
                    && view::text(node, "name").contains(&copy)
            });
            assert_eq!(refusals.len(), 1, "one refusal naming Ctrl+C and Copy");
            let capture = named(&tree, "Press the new key for “Rename”");
            assert_eq!(capture.len(), 1);
            assert!(view::text(capture[0], "description").contains(&copy));
            assert_eq!(
                focused(&host).as_deref(),
                Some(rename_keys().capture.as_str())
            );
            assert_eq!(saved_rename(&host, Map::Default), None);

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.is_open(),
                "Escape ends only the capture"
            );
            assert_eq!(focused(&host).as_deref(), Some(rename_keys().add.as_str()));
            assert_eq!(saved_rename(&host, Map::Default), None);
        },
    );
}

#[test]
fn captured_and_removed_keys_save_and_dispatch_at_once() {
    hosted(
        MODULE,
        "captured_and_removed_keys_save_and_dispatch_at_once",
        |mut host| {
            open_keyboard(&mut host, "Rename");
            click(&mut host, &rename_keys().add);
            press(&mut host, Key::Text("e".into()), ctrl());
            assert_eq!(
                saved_rename(&host, Map::Default),
                Some(accelerators(&["F2", "<Control>r", "<Control>e"]))
            );
            assert!(live_binds(&host, parsed("<Control>e")));
            assert_eq!(focused(&host).as_deref(), Some(rename_keys().add.as_str()));

            let tree = host.tree();
            assert_eq!(named(&tree, "Remove Ctrl+E from “Rename”").len(), 1);
            click(
                &mut host,
                &format!("{}-chip-0", "settings-keymap-default-rename"),
            );
            assert_eq!(
                saved_rename(&host, Map::Default),
                Some(accelerators(&["<Control>r", "<Control>e"]))
            );
            assert!(!live_binds(&host, parsed("F2")));

            click(&mut host, &rename_keys().add);
            press(&mut host, Key::Backspace, Mods::default());
            assert_eq!(saved_rename(&host, Map::Default), Some(accelerators(&[])));
            assert!(!named(&host.tree(), "Not bound").is_empty());

            click(&mut host, "settings-keymap-default-rename-reset");
            assert_eq!(saved_rename(&host, Map::Default), None);
            assert!(live_binds(&host, parsed("F2")));
        },
    );
}

#[test]
fn a_russian_layout_records_the_latin_key_at_its_place() {
    hosted(
        MODULE,
        "a_russian_layout_records_the_latin_key_at_its_place",
        |mut host| {
            open_keyboard(&mut host, "Rename");
            click(&mut host, &rename_keys().add);
            // Physical E types Cyrillic 'у' unshifted on `ru`.
            host.runtime().key_with(
                KeyEvent {
                    key: Key::Text("у".into()),
                    mods: ctrl(),
                },
                rune::PhysicalKeyCode::KeyE,
                Some('у'),
            );
            while host.turn() {}
            assert_eq!(
                saved_rename(&host, Map::Default),
                Some(accelerators(&["F2", "<Control>r", "<Control>e"]))
            );
        },
    );
}

#[test]
fn each_table_edits_its_own_map_and_reset_all_asks_first() {
    hosted_with(
        MODULE,
        "columns",
        "[keymap.default]\nrename = [\"<Control>e\"]\n[keymap.tenxer]\nrename = [\"r\"]\n"
            .to_owned(),
        "each_table_edits_its_own_map_and_reset_all_asks_first",
        |mut host| {
            open_keyboard(&mut host, "Rename");
            click(&mut host, "settings-keymap-maps-1");
            assert!(!named(&host.tree(), "Remove r from “Rename”").is_empty());
            assert!(named(&host.tree(), "Remove Ctrl+E from “Rename”").is_empty());

            click(&mut host, super::RESET_ALL_KEY);
            assert!(!named(&host.tree(), "Reset all keybinds?").is_empty());
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.is_open());
            assert!(named(&host.tree(), "Reset all keybinds?").is_empty());
            assert_eq!(focused(&host).as_deref(), Some(super::RESET_ALL_KEY));
            assert_eq!(saved_rename(&host, Map::Tenxer), Some(accelerators(&["r"])));

            click(&mut host, super::RESET_ALL_KEY);
            click(&mut host, super::reset_all::CONFIRM_KEY);
            assert_eq!(saved_rename(&host, Map::Tenxer), None);
            assert_eq!(
                saved_rename(&host, Map::Default),
                Some(accelerators(&["<Control>e"])),
                "the other table keeps its override"
            );
        },
    );
}

#[test]
fn the_keybind_search_filters_the_shown_table_only() {
    hosted(
        MODULE,
        "the_keybind_search_filters_the_shown_table_only",
        |mut host| {
            let find = title(FIND);
            open_keyboard(&mut host, &find);
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);
            assert!(!named(&host.tree(), "No matching shortcuts").is_empty());

            click(&mut host, "settings-keymap-maps-1");
            let tree = host.tree();
            assert!(named(&tree, "No matching shortcuts").is_empty());
            assert!(!named(&tree, &format!("Add a key for “{find}”")).is_empty());
        },
    );
}

#[test]
fn tables_list_only_what_their_map_can_run() {
    crate::startup::install_key_library().expect("the key library");
    let has = |map: Map, command: Command| {
        sections(map)
            .iter()
            .any(|(_, commands)| commands.contains(&command))
    };
    let default = sections(Map::Default);
    assert!(default.iter().all(|(title, _)| *title != "10xer mode"));
    assert!(!has(Map::Default, FIND), "a 10xer verb");
    assert!(!has(Map::Default, YANK), "a 10xer verb");
    assert!(!has(Map::Default, GO_HOME), "a chord step");
    assert!(
        !has(Map::Default, ACTIONS_FOLDER),
        "an Action step only the 10xer panel runs"
    );
    assert!(has(Map::Default, SORT_BY_NAME) && has(Map::Default, SEARCH_SUBFOLDERS));
    assert!(!has(Map::Tenxer, FILTER_SLASH), "a default-map key");
    assert!(has(Map::Default, TERMINAL));
    assert!(
        !has(Map::Tenxer, TERMINAL),
        "10xer mode replaces Ctrl+Alt+T with ; t"
    );
    assert!(
        has(Map::Tenxer, FIND) && has(Map::Tenxer, GO_HOME) && has(Map::Tenxer, ACTIONS_FOLDER)
    );
    assert!(has(Map::Tenxer, DUPLICATE));
    // The 10xer table files its rows under the 10xer reference's headings.
    let under = |map: Map, title: &str, command: Command| {
        sections(map)
            .iter()
            .any(|(heading, commands)| *heading == title && commands.contains(&command))
    };
    assert!(under(Map::Tenxer, "Places", GO_HOME));
    assert!(under(Map::Tenxer, "Preview", SCROLL_PREVIEW_DOWN));
    assert!(under(Map::Tenxer, "10xer mode", TENXER_MODE));
}

#[test]
fn every_row_is_listed_once_and_has_its_own_name() {
    crate::startup::install_key_library().expect("the key library");
    for map in [Map::Default, Map::Tenxer] {
        let listed: Vec<Command> = sections(map)
            .into_iter()
            .flat_map(|(_, commands)| commands)
            .collect();
        for command in registry() {
            let times = listed.iter().filter(|c| **c == command).count();
            assert!(times <= 1, "{map:?} lists {command:?} {times} times");
        }
        let mut names: Vec<String> = listed.iter().map(|c| title(*c)).collect();
        names.sort();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "{map:?} has two rows of one name");
    }
}

#[test]
fn every_command_has_a_row_name() {
    let unnamed: Vec<&str> = registry()
        .filter(|command| name(*command) == command.id())
        .map(Command::id)
        .collect();
    assert!(unnamed.is_empty(), "{unnamed:?}");
}

#[test]
fn the_page_reopens_as_it_was_left_but_a_capture_ends() {
    hosted(
        MODULE,
        "the_page_reopens_as_it_was_left_but_a_capture_ends",
        |mut host| {
            open_keyboard(&mut host, "Rename");
            click(&mut host, "settings-keymap-maps-1");
            click(&mut host, &RowKeys::of(Map::Tenxer, RENAME).add);
            assert!(host.app().settings_dialog.keyboard.capture.is_some());

            assert!(host.runtime().accessibility_action(
                "settings-close",
                rune::accesskit::Action::Click,
                None
            ));
            idle(&mut host);
            assert!(!host.app().settings_dialog.is_open());
            click(&mut host, "header-settings");
            let state = &host.app().settings_dialog.keyboard;
            let kept = (
                state.query.text.as_str(),
                state.shown,
                state.capture.is_none(),
            );
            assert_eq!(
                kept,
                ("Rename", Map::Tenxer, true),
                "query, table, no capture"
            );
            assert!(!named(&host.tree(), "Add a key for “Rename”").is_empty());
            assert!(named(&host.tree(), "Add a key for “Copy”").is_empty());
        },
    );
}

fn set_settings_search(host: &mut Offscreen, query: &str) {
    click(host, "settings-search-field");
    press(host, Key::Command('a'), ctrl());
    press(host, Key::Backspace, Mods::default());
    if !query.is_empty() {
        type_text(host, query);
    }
    host.runtime().frame(0.05);
    idle(host);
}

fn has_strike_rect(host: &mut Offscreen, label_key: &str) -> bool {
    let label = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(label_key))
        .unwrap_or_else(|| panic!("missing element {label_key}"));
    let [lx, ly, lw, lh] = label.rect;
    host.runtime().instances.iter().any(|inst| {
        let is_rect = inst.params[1] == 0.0;
        let [rx, ry, rw, rh] = inst.rect;
        is_rect
            && rw > 0.0
            && rh > 0.0
            && rh <= 3.0
            && rx >= lx - 1.0
            && rx + rw <= lx + lw + 1.0
            && ry >= ly
            && ry + rh <= ly + lh
    })
}

fn chip_state(host: &mut Offscreen, base: &str, index: usize) -> (Color, Option<Color>, bool) {
    let box_key = format!("{base}-chip-{index}-box");
    let label_key = format!("{base}-chip-{index}-label");
    let elements = host.elements();
    let chip_box = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(box_key.as_str()))
        .unwrap_or_else(|| panic!("missing {box_key}"));
    let chip_label = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(label_key.as_str()))
        .unwrap_or_else(|| panic!("missing {label_key}"));
    let fill = chip_box.fill;
    let text_color = chip_label.text_color;
    (fill, text_color, has_strike_rect(host, &label_key))
}

#[test]
fn settings_wide_search_filters_keyboard_switches_tables_and_refreshes_live() {
    hosted(
        MODULE,
        "settings_wide_search_filters_keyboard_switches_tables_and_refreshes_live",
        |mut host| {
            let action_dir = config_directory().join("actions/resize");
            std::fs::create_dir_all(&action_dir).expect("action dir");
            std::fs::write(
                action_dir.join("action.toml"),
                "schema_version = 1\nid = \"resize\"\nname = \"Resize images\"\nenabled = true\nmenu = \"top\"\n\n[when]\nextensions = [\"png\"]\n\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{paths}\"]\n",
            )
            .expect("action manifest");
            host.runtime().update(|app, _| {
                let registry = custom_actions::shared_registry(app);
                glib::MainContext::default().spawn_local(registry.reload());
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .custom_actions
                        .catalog()
                        .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Resize images"))
                }),
                "custom action loaded into catalog"
            );

            click(&mut host, "header-settings");

            for q in ["Rename", "F2", "Ctrl+R"] {
                set_settings_search(&mut host, q);
                assert_eq!(host.app().settings_dialog.page, PageId::Keyboard, "{q}");
                assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);
                let tree = host.tree();
                assert!(!named(&tree, "Add a key for “Rename”").is_empty(), "{q}");
                assert!(named(&tree, "Add a key for “Copy”").is_empty(), "{q}");
            }

            // 10xer-only command switches to the 10xer table automatically.
            set_settings_search(&mut host, "Sort chord");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Tenxer);
            assert!(!named(&host.tree(), "Add a key for “Sort chord”").is_empty());
            assert!(named(&host.tree(), "Add a key for “Copy”").is_empty());

            // Manual toggle back to Default is respected and keeps the map switcher visible.
            click(&mut host, "settings-keymap-maps-0");
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);
            assert!(!named(&host.tree(), "No matching shortcuts").is_empty());
            assert!(
                host.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some(super::MAPS_KEY))
            );

            // Switch back to 10xer, then search a Default-only shortcut -> auto-switches to Default.
            click(&mut host, "settings-keymap-maps-1");
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Tenxer);
            set_settings_search(&mut host, &title(FILTER_SLASH));
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);
            assert!(
                !named(
                    &host.tree(),
                    &format!("Add a key for “{}”", title(FILTER_SLASH))
                )
                .is_empty()
            );

            // Installed custom action name opens Actions and still lists its Keyboard slot row.
            set_settings_search(&mut host, "Resize images");
            assert_eq!(host.app().settings_dialog.page, PageId::Actions);
            click(&mut host, "settings-nav-keyboard");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert!(!named(&host.tree(), "Resize images").is_empty());
            assert!(named(&host.tree(), "Add a key for “Copy”").is_empty());

            // "keybindings" keeps General as best page while listing all Keyboard rows on Keyboard.
            set_settings_search(&mut host, "keybindings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);
            click(&mut host, "settings-nav-keyboard");
            let tree = host.tree();
            assert!(!named(&tree, "Add a key for “Rename”").is_empty());
            assert!(!named(&tree, "Add a key for “Copy”").is_empty());

            // Live keybind edits refresh the Settings search index immediately.
            set_settings_search(&mut host, "Rename");
            click(&mut host, &rename_keys().add);
            press(&mut host, Key::Text("e".into()), ctrl());
            set_settings_search(&mut host, "Ctrl+E");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert!(!named(&host.tree(), "Add a key for “Rename”").is_empty());
            assert!(named(&host.tree(), "Add a key for “Copy”").is_empty());
        },
    );
}

#[test]
fn inactive_keybind_chips_render_with_strikethrough_and_clear_when_active() {
    hosted(
        MODULE,
        "inactive_keybind_chips_render_with_strikethrough_and_clear_when_active",
        |mut host| {
            open_keyboard(&mut host, &title(UP));
            let up_base = RowKeys::of(Map::Default, UP).base;
            let muted_ink = host.app().look.kit.c.text_muted;
            let base_ink = host.app().look.kit.c.text_base;

            let (active_fill, active_ink, active_strike) = chip_state(&mut host, &up_base, 0);
            let (inactive_fill, inactive_ink, inactive_strike) = chip_state(&mut host, &up_base, 1);
            assert_ne!(active_fill, Color::TRANSPARENT, "active chip has fill");
            assert_eq!(active_ink, Some(base_ink));
            assert!(!active_strike, "active chip has no strikethrough");

            assert_eq!(
                inactive_fill,
                Color::TRANSPARENT,
                "inactive chip has transparent fill"
            );
            assert_eq!(inactive_ink, Some(muted_ink));
            assert!(inactive_strike, "inactive chip paints strikethrough");

            // Turning off type-to-search makes the k chip active and clears strikethrough live.
            click(&mut host, &format!("{up_base}-typing"));
            let (now_fill, now_ink, now_strike) = chip_state(&mut host, &up_base, 1);
            assert_ne!(now_fill, Color::TRANSPARENT);
            assert_eq!(now_ink, Some(base_ink));
            assert!(!now_strike, "active chip no longer paints strikethrough");

            // In 10xer mode, unbinding a chord trigger marks its step chip inactive with strike.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.keymap.set_bindings(Map::Tenxer, GO, Vec::new()));
            });
            idle(&mut host);
            click(&mut host, "settings-keymap-maps-1");
            click(&mut host, super::SEARCH_KEY);
            press(&mut host, Key::Command('a'), ctrl());
            press(&mut host, Key::Backspace, Mods::default());
            type_text(&mut host, &title(GO_HOME));
            let go_home_base = RowKeys::of(Map::Tenxer, GO_HOME).base;
            let (step_fill, step_ink, step_strike) = chip_state(&mut host, &go_home_base, 0);
            assert_eq!(step_fill, Color::TRANSPARENT);
            assert_eq!(step_ink, Some(muted_ink));
            assert!(
                step_strike,
                "unreachable chord step paints strikethrough on its chip"
            );
        },
    );
}

#[test]
fn navigating_to_keyboard_after_searching_on_general_switches_to_tenxer() {
    hosted(
        MODULE,
        "navigating_to_keyboard_after_searching_on_general_switches_to_tenxer",
        |mut host| {
            click(&mut host, "header-settings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);
            assert!(!host.app().settings_dialog.keyboard.built);

            // "pictures" stays on General across every keystroke, while on Keyboard only 10xer's GO_PICTURES matches.
            set_settings_search(&mut host, "pictures");
            assert_eq!(host.app().settings_dialog.page, PageId::General);
            assert!(!host.app().settings_dialog.keyboard.built);

            click(&mut host, "settings-nav-keyboard");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Tenxer);
            assert!(!named(&host.tree(), "Add a key for “Pictures”").is_empty());
        },
    );
}

#[test]
fn navigating_to_keyboard_after_searching_on_general_switches_to_default() {
    hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\n".to_owned(),
        "navigating_to_keyboard_after_searching_on_general_switches_to_default",
        |mut host| {
            click(&mut host, "header-settings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);
            assert!(!host.app().settings_dialog.keyboard.built);

            // "type to search" lands on General, while on Keyboard only Default's FILTER_SLASH matches.
            set_settings_search(&mut host, "type to search");
            assert_eq!(host.app().settings_dialog.page, PageId::General);
            assert!(!host.app().settings_dialog.keyboard.built);

            click(&mut host, "settings-nav-keyboard");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert_eq!(host.app().settings_dialog.keyboard.shown, Map::Default);
            assert!(
                !named(
                    &host.tree(),
                    &format!("Add a key for “{}”", title(FILTER_SLASH))
                )
                .is_empty()
            );
        },
    );
}

#[test]
fn capture_mode_does_not_rewrite_structural_aliases() {
    hosted(
        MODULE,
        "capture_mode_does_not_rewrite_structural_aliases",
        |mut host| {
            use strata_desktop::keys::{
                Key as DesktopKey,
                bindings::{ESCAPE, FOCUS_NEXT},
            };

            host.runtime().update(|app: &mut crate::App, _| {
                shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    settings.keymap.set_bindings(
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

            open_keyboard(&mut host, "Rename");
            click(&mut host, &rename_keys().add);
            assert_eq!(
                focused(&host).as_deref(),
                Some(rename_keys().capture.as_str()),
                "capture button holds focus"
            );

            // Pressing Ctrl+[ (bound to Escape) must NOT cancel capture as Escape;
            // it must be evaluated as a real key (refused because Escape owns it) while capture stays open.
            press(&mut host, Key::Command('['), ctrl());
            assert!(
                host.app().settings_dialog.keyboard.capture.is_some(),
                "Ctrl+[ during capture must not be rewritten into Escape to cancel capture"
            );
            assert!(
                !super::capture::refusals(host.app(), Map::Default, RENAME).is_empty(),
                "Ctrl+[ was checked against the conflict table instead of cancelling"
            );

            // Pressing F7 (bound to focus_next) must NOT tab away; it must also be evaluated as F7.
            press(&mut host, Key::Function(7), Mods::default());
            assert_eq!(
                focused(&host).as_deref(),
                Some(rename_keys().capture.as_str()),
                "F7 during capture must not be rewritten into Tab"
            );
            assert!(
                host.app().settings_dialog.keyboard.capture.is_some(),
                "F7 stays in capture as a conflict rather than navigating focus"
            );

            // Real Escape still cancels capture cleanly.
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.keyboard.capture.is_none(),
                "real Escape cancels capture"
            );
            assert!(
                host.app().settings_dialog.is_open(),
                "cancelling capture keeps Settings open"
            );
        },
    );
}

fn assert_reset_all_dialog_isolated(host: &Offscreen) {
    let tree = host.tree();
    assert!(
        host.elements().iter().any(
            |e| !e.exiting && e.key.as_deref() == Some(strata_components::dialog::BACKDROP_KEY)
        ),
        "full-window modal backdrop must be mounted while Reset all keybinds? is open"
    );
    assert!(
        view::all(&tree, &|n| {
            n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("settings-nav-"))
        })
        .is_empty(),
        "background Settings nav buttons must not leak into AccessKit"
    );
    assert!(
        view::all(&tree, &|n| n["key"] == super::RESET_ALL_KEY).is_empty(),
        "background Reset all trigger button must not leak into AccessKit"
    );
    assert!(
        !named(&tree, "Reset all keybinds?").is_empty(),
        "Reset all keybinds? dialog must be present"
    );
    assert_eq!(
        focused(host).as_deref(),
        Some(super::reset_all::CONFIRM_KEY),
        "Reset primary button should start focused"
    );
}

#[test]
fn reset_all_confirmation_isolates_settings_a11y_and_handles_dismiss_and_return() {
    hosted_with(
        MODULE,
        "columns",
        "[keymap.default]\nrename = [\"<Control>e\"]\n".to_owned(),
        "reset_all_confirmation_isolates_settings_a11y_and_handles_dismiss_and_return",
        |mut host| {
            open_keyboard(&mut host, "Rename");

            for dismiss_action in [
                |h: &mut Offscreen| press(h, Key::Escape, Mods::default()),
                |h: &mut Offscreen| click(h, "settings-keymap-reset-all-secondary"),
                |h: &mut Offscreen| click(h, "settings-keymap-reset-all-close"),
                |h: &mut Offscreen| click_at(h, 5.0, 5.0),
            ] {
                click(&mut host, super::RESET_ALL_KEY);
                assert_reset_all_dialog_isolated(&host);
                dismiss_action(&mut host);
                assert!(!host.app().settings_dialog.keyboard.confirm_open());
                assert!(host.app().settings_dialog.is_open());
                assert_eq!(
                    focused(&host).as_deref(),
                    Some(super::RESET_ALL_KEY),
                    "dismissing Reset all keybinds? restores focus to Reset all"
                );
                assert_eq!(
                    saved_rename(&host, Map::Default),
                    Some(accelerators(&["<Control>e"]))
                );
            }

            // Re-open and confirm with Return on the initially focused Reset button.
            click(&mut host, super::RESET_ALL_KEY);
            assert_reset_all_dialog_isolated(&host);
            press(&mut host, Key::Enter, Mods::default());
            assert!(!host.app().settings_dialog.keyboard.confirm_open());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(saved_rename(&host, Map::Default), None);
            assert_eq!(
                focused(&host).as_deref(),
                Some("settings-keymap-maps-0"),
                "confirming Reset all with Enter moves focus to the active Default segment"
            );
            host.runtime().frame(0.1);
            idle(&mut host);
            assert_eq!(
                focused(&host).as_deref(),
                Some("settings-keymap-maps-0"),
                "focus stays on the active Default segment across subsequent frames"
            );
        },
    );
}

fn is_disabled(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    let nodes = view::all(&tree, &|node| node["key"] == key);
    let node = nodes
        .first()
        .unwrap_or_else(|| panic!("missing node {key}"));
    has_state(node, "disabled")
}

fn verify_reset_all_focus_cycle(host: &mut Offscreen, map: Map, segment_key: &str) {
    if host.app().settings_dialog.keyboard.shown != map {
        click(host, segment_key);
        assert_eq!(host.app().settings_dialog.keyboard.shown, map);
    }
    assert!(
        is_disabled(host, super::RESET_ALL_KEY),
        "Reset all starts disabled with no overrides in {map:?}"
    );

    let chip = format!("{}-chip-0", RowKeys::of(map, UP).base);
    click(host, &chip);
    assert!(
        !is_disabled(host, super::RESET_ALL_KEY),
        "removing a shortcut enables Reset all in {map:?}"
    );

    for (label, dismiss) in [
        (
            "Cancel",
            (|h: &mut Offscreen| click(h, "settings-keymap-reset-all-secondary"))
                as fn(&mut Offscreen),
        ),
        ("Escape", |h: &mut Offscreen| {
            press(h, Key::Escape, Mods::default());
        }),
    ] {
        click(host, super::RESET_ALL_KEY);
        assert_reset_all_dialog_isolated(host);
        dismiss(host);
        assert!(!host.app().settings_dialog.keyboard.confirm_open());
        assert!(!is_disabled(host, super::RESET_ALL_KEY));
        assert_eq!(
            focused(host).as_deref(),
            Some(super::RESET_ALL_KEY),
            "{label} returns focus to Reset all in {map:?}"
        );
    }

    click(host, super::RESET_ALL_KEY);
    assert_reset_all_dialog_isolated(host);
    click(host, super::reset_all::CONFIRM_KEY);
    assert!(!host.app().settings_dialog.keyboard.confirm_open());
    assert!(host.app().settings_dialog.is_open());
    assert!(
        is_disabled(host, super::RESET_ALL_KEY),
        "confirming Reset disables Reset all in {map:?}"
    );
    assert_eq!(
        focused(host).as_deref(),
        Some(segment_key),
        "confirming Reset focuses the active {map:?} switcher segment"
    );

    for _ in 0..5 {
        host.runtime().frame(0.05);
        idle(host);
    }
    assert_eq!(
        focused(host).as_deref(),
        Some(segment_key),
        "focus remains on {segment_key} across subsequent frames in {map:?}"
    );
}

#[test]
fn reset_all_confirm_focuses_active_map_segment_and_cancel_returns_to_reset_all() {
    hosted(
        MODULE,
        "reset_all_confirm_focuses_active_map_segment_and_cancel_returns_to_reset_all",
        |mut host| {
            open_keyboard(&mut host, &title(UP));
            verify_reset_all_focus_cycle(&mut host, Map::Default, "settings-keymap-maps-0");
            verify_reset_all_focus_cycle(&mut host, Map::Tenxer, "settings-keymap-maps-1");
        },
    );
}

#[test]
fn keyboard_page_observes_shared_action_registry_live_across_windows() {
    use strata_core::model::ActionDefinition;
    use strata_fs::services::ActionWriteRequest;

    in_own_process(
        &format!("{MODULE}::keyboard_page_observes_shared_action_registry_live_across_windows"),
        &[],
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            idle(&mut first);
            idle(&mut second);

            // Window 2 opens Settings -> Keyboard directly without visiting Settings -> Actions.
            open_keyboard(&mut second, "Custom action 1");
            assert!(
                second.app().settings_dialog.actions.is_observing(),
                "opening Settings -> Keyboard observes the shared action registry"
            );
            assert!(
                !named(&second.tree(), "No action").is_empty(),
                "slot 1 starts empty on Keyboard"
            );

            let request = |name: &str| {
                ActionWriteRequest {
                definition: ActionDefinition::parse(&format!(
                    "schema_version = 1\nid = \"kb-sync\"\nname = \"{name}\"\nmenu = \"top\"\n\
                     [when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{{paths}}\"]\n"
                ))
                .expect("valid manifest"),
                script: None,
            }
            };

            let create = request("Quick Resize");
            first.runtime().update(|app, _| {
                let registry = custom_actions::shared_registry(app);
                glib::MainContext::default().spawn_local(async move {
                    registry.create(create).await.expect("create action");
                });
            });
            assert!(
                first.run_until(PATIENCE, |h| {
                    h.app()
                        .custom_actions
                        .catalog()
                        .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Quick Resize"))
                }),
                "window 1 adopts created action"
            );
            idle(&mut second);
            assert!(
                !named(&second.tree(), "Quick Resize").is_empty(),
                "window 2 Keyboard slot 1 updates live on create"
            );

            // Filtering Keyboard by the renamed action name reflects live updates immediately.
            let rename = request("Batch Convert");
            first.runtime().update(|app, _| {
                let registry = custom_actions::shared_registry(app);
                glib::MainContext::default().spawn_local(async move {
                    registry.write(rename).await.expect("rename action");
                });
            });
            assert!(
                first.run_until(PATIENCE, |h| {
                    h.app()
                        .custom_actions
                        .catalog()
                        .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Batch Convert"))
                }),
                "window 1 adopts renamed action"
            );
            idle(&mut second);
            assert!(
                !named(&second.tree(), "Batch Convert").is_empty()
                    && named(&second.tree(), "Quick Resize").is_empty(),
                "window 2 Keyboard slot 1 updates live on rename"
            );
        },
    );
}
