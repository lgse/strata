// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods, Tx};
use strata_components::sidebar::Step;
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    tenxer::tests::{char_key, has_key, node_name, tap},
    test_support::{
        PATIENCE, hosted, hosted_after,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::keys::tests";

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| el.focused && !el.exiting)
        .and_then(|el| el.key)
}

fn focus_key(host: &mut Offscreen, key: &'static str) {
    host.runtime().update(move |_: &mut App, tx: &mut Tx| {
        tx.focus(key, true);
    });
    while host.turn() {}
}

fn enable_tenxer(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = true;
            settings.single_click_previews = false;
        });
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while host.turn() {}
}

fn open_nested_folder(host: &mut Offscreen) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().expect("temp folder");
    let sub = root.path().join("sub");
    std::fs::create_dir(&sub).expect("sub folder");
    for name in ["alpha.txt", "beta.txt", "gamma.txt"] {
        std::fs::write(sub.join(name), name).expect("entry");
    }
    open_location(host, &sub);
    (root, sub)
}

fn open_location(host: &mut Offscreen, path: &Path) {
    let target = Location::local(path);
    host.app().open(target.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(target.clone())
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|counts| counts.total > 0)
    }));
    while host.turn() {}
    host.app().browser().select(0, 0);
    while host.turn() {}
}

fn sidebar_menu_items(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        text(node, "key").starts_with("sidebar-menu-item-")
    })
    .into_iter()
    .map(|node| text(node, "name"))
    .collect()
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn top_bar_tenxer_header_keys_return_focus_activate_and_swallow_shift_and_delete() {
    hosted(
        MODULE,
        "top_bar_tenxer_header_keys_return_focus_activate_and_swallow_shift_and_delete",
        |mut host| {
            enable_tenxer(&mut host);
            let (_root, sub) = open_nested_folder(&mut host);
            let sub_location = Location::local(&sub);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "header-sidebar-toggle")));

            // `j` from a top-bar button returns focus to the listing without stepping the cursor.
            focus_key(&mut host, "header-sidebar-toggle");
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));
            tap(&mut host, char_key("j"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::columns::VIEW));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );
            assert_eq!(host.app().sidebar.step(), Step::Full);

            // `h` from a top-bar button returns focus to the listing without navigating up.
            focus_key(&mut host, "header-sidebar-toggle");
            tap(&mut host, char_key("h"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::columns::VIEW));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );
            assert_eq!(host.app().sidebar.step(), Step::Full);

            // `Shift+A` and default `Delete` are swallowed in the header.
            focus_key(&mut host, "header-sidebar-toggle");
            tap(&mut host, char_key("A"), shift());
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));
            tap(&mut host, Key::Delete, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));
            assert!(
                sub.join("alpha.txt").exists(),
                "Delete in header must not trash selection"
            );

            // `Shift+Tab` is not swallowed and still moves focus.
            tap(&mut host, Key::Tab, shift());
            assert_ne!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));

            // `Space` and `Enter` activate the focused header button.
            focus_key(&mut host, "header-sidebar-toggle");
            tap(&mut host, char_key(" "), Mods::default());
            assert_eq!(host.app().sidebar.step(), Step::Rail);
            focus_key(&mut host, "header-sidebar-toggle");
            tap(&mut host, Key::Enter, Mods::default());
            assert_eq!(host.app().sidebar.step(), Step::Hidden);

            // `Ctrl+L` from a header button yields to location editing, and text typing stays in the field.
            focus_key(&mut host, "header-appearance");
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            tap(&mut host, Key::Command('l'), ctrl);
            assert!(host.app().location.is_editing());
            tap(&mut host, char_key("h"), Mods::default());
            tap(&mut host, char_key("j"), Mods::default());
            assert!(host.app().location.is_editing());
            assert_ne!(focused_key(&host).as_deref(), Some(crate::columns::VIEW));
        },
    );
}

#[test]
fn location_and_tab_strip_controls_return_focus_activate_and_swallow_delete() {
    hosted_after(
        MODULE,
        "location_and_tab_strip_controls_return_focus_activate_and_swallow_delete",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            std::fs::write(file, "browser_mode = \"list\"\ntenxer_mode = true\n")
                .expect("settings");
        },
        |mut host| {
            let (_root, sub) = open_nested_folder(&mut host);
            let sub_location = Location::local(&sub);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "location-copy")));

            // `j` and `h` from a Location Bar button return focus to List without moving cursor or navigating up.
            focus_key(&mut host, "location-copy");
            assert_eq!(focused_key(&host).as_deref(), Some("location-copy"));
            tap(&mut host, char_key("j"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::list::VIEW));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );

            focus_key(&mut host, "location-copy");
            tap(&mut host, char_key("h"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::list::VIEW));
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );

            // `Shift+A` and `Delete` are swallowed on Location Bar controls.
            focus_key(&mut host, "location-copy");
            tap(&mut host, char_key("A"), shift());
            assert_eq!(focused_key(&host).as_deref(), Some("location-copy"));
            tap(&mut host, Key::Delete, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("location-copy"));
            assert!(
                sub.join("alpha.txt").exists(),
                "Delete on a location control must not trash selection"
            );

            // `Enter` activates the focused Location Bar button.
            tap(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                node_name(h, "location-copy").as_deref() == Some("Path copied")
            }));

            // Open a second tab so the tab strip mounts, then verify `j` and `Delete` on `tabs-new`.
            focus_key(&mut host, crate::list::VIEW);
            tap(&mut host, char_key("t"), Mods::default());
            tap(&mut host, char_key("n"), Mods::default());
            assert_eq!(shell::tabs::tabs(host.app()).len(), 2);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "tabs-new")));
            open_location(&mut host, &sub);

            focus_key(&mut host, "tabs-new");
            assert_eq!(focused_key(&host).as_deref(), Some("tabs-new"));
            tap(&mut host, Key::Delete, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("tabs-new"));
            assert!(
                sub.join("alpha.txt").exists(),
                "Delete on a tab strip control must not trash selection"
            );
            tap(&mut host, char_key("j"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::list::VIEW));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
        },
    );
}

#[test]
fn sidebar_context_menu_opens_on_shift_f10_menu_and_cancels_armed_chord() {
    hosted(
        MODULE,
        "sidebar_context_menu_opens_on_shift_f10_menu_and_cancels_armed_chord",
        |mut host| {
            enable_tenxer(&mut host);
            let (_root, _sub) = open_nested_folder(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            // `Shift+F10` on a sidebar place opens its context menu in 10xer mode.
            focus_key(&mut host, "sidebar-place-home");
            tap(&mut host, Key::Function(10), shift());
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-menu-menu")));
            assert_eq!(
                sidebar_menu_items(&host),
                ["Open in New Tab", "Unpin", "Customize…", "Properties"]
            );
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "sidebar-menu-menu"));

            // Dedicated `Menu` key also opens the sidebar context menu.
            focus_key(&mut host, "sidebar-place-home");
            tap(&mut host, Key::ContextMenu, Mods::default());
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-menu-menu")));
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "sidebar-menu-menu"));

            // An armed chord is cancelled quietly when `Shift+F10` opens the sidebar context menu.
            focus_key(&mut host, crate::columns::VIEW);
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            focus_key(&mut host, "sidebar-place-home");
            tap(&mut host, Key::Function(10), shift());
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-menu-menu")));
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(node_name(&host, "footer-flash"), None);
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!has_key(&host, "sidebar-menu-menu"));

            // `Shift+A` stays swallowed in the sidebar, while `Shift+Tab` moves focus.
            focus_key(&mut host, "sidebar-place-home");
            tap(&mut host, char_key("A"), shift());
            assert_eq!(focused_key(&host).as_deref(), Some("sidebar-place-home"));
            tap(&mut host, Key::Tab, shift());
            assert_ne!(focused_key(&host).as_deref(), Some("sidebar-place-home"));
        },
    );
}

#[test]
fn sidebar_context_menu_honors_remapped_tenxer_context_menu_key() {
    hosted_after(
        MODULE,
        "sidebar_context_menu_honors_remapped_tenxer_context_menu_key",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            let saved = "tenxer_mode = true\n\n[keymap.tenxer]\ncontext_menu = [\"<Alt>m\"]\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let (_root, _sub) = open_nested_folder(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            // Default `Shift+F10` and `Menu` do not open the menu once remapped away.
            focus_key(&mut host, "sidebar-place-home");
            tap(&mut host, Key::Function(10), shift());
            assert!(!has_key(&host, "sidebar-menu-menu"));
            tap(&mut host, Key::ContextMenu, Mods::default());
            assert!(!has_key(&host, "sidebar-menu-menu"));

            // Remapped `Alt+M` opens the sidebar context menu.
            tap(
                &mut host,
                char_key("m"),
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |h| has_key(h, "sidebar-menu-menu")));
            assert_eq!(
                sidebar_menu_items(&host),
                ["Open in New Tab", "Unpin", "Customize…", "Properties"]
            );
        },
    );
}

fn open_sibling_chooser(
    ui: crate::startup::UiThread,
    first: &Offscreen,
    folder: &Path,
) -> Offscreen {
    use crate::{
        chooser::source::ChooserFileSource,
        portal::{ChooserKind, ChooserRequest},
    };
    let request = ChooserRequest {
        token: "tenxer-sync-chooser".into(),
        kind: ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: false,
        parent: None,
        initial_directory: folder.to_path_buf(),
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
        parent_size_hint: None,
    };
    let app = App::new_chooser(
        &ui,
        shell::share_settings(first.app()),
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(|_| {}),
        ),
    );
    let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
    open_location(&mut host, folder);
    host
}

fn shortcuts_row_keys(host: &Offscreen, action: &str) -> Option<String> {
    crate::shortcuts::row_keys(host.app(), action)
}

fn assert_sibling_tenxer_dispatch(
    first: &mut Offscreen,
    second: &mut Offscreen,
    chooser: &mut Offscreen,
) {
    use strata_desktop::keys::{Active, Map};

    let toggle = Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    };
    tap(first, Key::Command('m'), toggle);
    assert!(second.run_until(PATIENCE, |h| shell::preferences(h.app()).tenxer_mode));
    assert!(chooser.run_until(PATIENCE, |h| shell::preferences(h.app()).tenxer_mode));

    focus_key(second, crate::columns::VIEW);
    tap(second, char_key("g"), Mods::default());
    assert_eq!(
        node_name(second, "footer-chord-pill").as_deref(),
        Some("g-")
    );
    assert_eq!(Map::active(), Map::Tenxer);
    assert!(!shell::live_keys(second.app()).type_to_search_active());
    tap(second, Key::Escape, Mods::default());

    focus_key(chooser, crate::columns::VIEW);
    tap(chooser, char_key("y"), Mods::default());
    assert_eq!(
        node_name(chooser, "footer-flash").as_deref(),
        Some("Not available in the file chooser")
    );

    // Exiting 10xer restores default type-to-search in Window B, then disabling type_to_search
    // in Window A stops plain letters from opening the filter in Window B.
    tap(first, Key::Command('m'), toggle);
    assert!(second.run_until(PATIENCE, |h| !shell::preferences(h.app()).tenxer_mode));
    assert!(chooser.run_until(PATIENCE, |h| !shell::preferences(h.app()).tenxer_mode));

    focus_key(second, crate::columns::VIEW);
    tap(second, char_key("a"), Mods::default());
    assert!(!has_key(second, "footer-chord-pill"));
    assert_eq!(Map::active(), Map::Default);
    assert!(crate::filter::is_open(second.app()));

    tap(second, Key::Escape, Mods::default());
    assert!(!crate::filter::is_open(second.app()));
    first.runtime().update(|app, _| {
        shell::saved(app).change(|saved| saved.type_to_search = false);
    });
    assert!(second.run_until(PATIENCE, |h| !shell::preferences(h.app()).type_to_search));
    focus_key(second, crate::columns::VIEW);
    tap(second, char_key("a"), Mods::default());
    assert!(!crate::filter::is_open(second.app()));
}

#[test]
fn multi_window_tenxer_and_type_to_search_sync_updates_sibling_shortcuts_and_dispatch() {
    crate::test_support::in_own_process(
        &format!(
            "{MODULE}::multi_window_tenxer_and_type_to_search_sync_updates_sibling_shortcuts_and_dispatch"
        ),
        &[],
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            std::fs::write(
                file,
                "tenxer_mode = false\ntype_to_search = true\n\n[keymap.default]\nrename = [\"F2\", \"o\"]\n",
            )
            .expect("settings");

            let ui = crate::startup::UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, crate::startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let (_root, sub) = open_nested_folder(&mut first);
            open_location(&mut second, &sub);
            let mut chooser = open_sibling_chooser(ui, &first, &sub);

            // Open Shortcuts Reference in Window B while type_to_search hides plain `o`.
            focus_key(&mut second, crate::columns::VIEW);
            tap(&mut second, Key::Function(1), Mods::default());
            assert!(second.app().shortcuts.reference.is_open());
            assert_eq!(shortcuts_row_keys(&second, "Rename").as_deref(), Some("F2"));

            // Turning off type_to_search in Window A immediately updates Window B's Shortcuts.
            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.type_to_search = false);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shortcuts_row_keys(h, "Rename").as_deref() == Some("F2 / o")
                }),
                "Window B Shortcuts Reference should show plain o once type_to_search turns off"
            );

            // Re-enabling type_to_search hides plain `o` again in Window B.
            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.type_to_search = true);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shortcuts_row_keys(h, "Rename").as_deref() == Some("F2")
                }),
                "Window B Shortcuts Reference should hide plain O once type_to_search turns on"
            );
            tap(&mut second, Key::Escape, Mods::default());
            assert!(!second.app().shortcuts.reference.is_open());

            assert_sibling_tenxer_dispatch(&mut first, &mut second, &mut chooser);
        },
    );
}
