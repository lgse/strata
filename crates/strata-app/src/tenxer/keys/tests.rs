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

fn select_named_in_column(host: &mut Offscreen, name: &str) {
    let total = host
        .app()
        .browser()
        .column_entry_counts(0)
        .expect("column counts")
        .total;
    let pos = (0..total)
        .find(|&p| {
            host.app()
                .browser()
                .entry_at(0, p)
                .is_some_and(|e| e.display_name == name)
        })
        .unwrap_or_else(|| panic!("missing entry {name:?}"));
    host.app().browser().select(0, pos);
    while host.turn() {}
}

fn commit_prompt_query(host: &mut Offscreen, trigger: &str, query: &str, expected_hit: &str) {
    tap(host, char_key(trigger), Mods::default());
    for ch in query.chars() {
        tap(host, char_key(&ch.to_string()), Mods::default());
    }
    tap(host, Key::Enter, Mods::default());
    let expected = expected_hit.to_owned();
    assert!(
        host.run_until(PATIENCE, |h| {
            crate::filter::targets::under_cursor(h.app())
                .is_some_and(|(_, entry)| entry.display_name == expected)
        }),
        "expected {trigger:?} query {query:?} to focus {expected_hit:?}"
    );
    while host.turn() {}
}

#[test]
fn columns_i_opens_miller_child_on_directories_and_search_hits_without_moving_focus() {
    hosted_after(
        MODULE,
        "columns_i_opens_miller_child_on_directories_and_search_hits_without_moving_focus",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            std::fs::write(
                file,
                "browser_mode = \"columns\"\ntenxer_mode = true\nsingle_click_previews = false\ncolumns_mirror_selection = false\n",
            )
            .expect("settings");
        },
        |mut host| {
            let root = tempfile::tempdir().expect("temp folder");
            let alpha = root.path().join("alpha_folder");
            let beta = root.path().join("beta_folder");
            let nested = beta.join("deep").join("nested_dir");
            let link = root.path().join("link_folder");
            std::fs::create_dir(&alpha).expect("alpha_folder");
            std::fs::create_dir_all(&nested).expect("nested_dir");
            std::fs::write(alpha.join("inside.txt"), "inside").expect("inside.txt");
            std::fs::write(nested.join("leaf.txt"), "leaf").expect("leaf.txt");
            std::fs::write(root.path().join("notes.txt"), "hello").expect("notes.txt");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&alpha, &link).expect("dir symlink");

            open_location(&mut host, root.path());
            focus_key(&mut host, crate::columns::VIEW);

            // `i` on a directory in Columns opens the next Miller column without moving focus.
            select_named_in_column(&mut host, "alpha_folder");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(1) == Some(Location::local(&alpha))
                        && h.app()
                            .browser()
                            .column_entry_counts(1)
                            .is_some_and(|c| c.total == 1)
                }),
                "i on a directory in Columns should open alpha_folder in column 1"
            );
            assert_eq!(host.app().columns.active_depth(), 0);
            assert_eq!(host.app().browser().active_depth(), Some(0));
            assert!(!crate::preview::is_open(host.app()));

            // `i` on a directory symlink opens it in column 1 without moving focus.
            #[cfg(unix)]
            {
                select_named_in_column(&mut host, "link_folder");
                tap(&mut host, char_key("i"), Mods::default());
                assert!(
                    host.run_until(PATIENCE, |h| {
                        h.app().browser().location_at(1) == Some(Location::local(&link))
                    }),
                    "i on a directory symlink in Columns should open it in column 1"
                );
                assert_eq!(host.app().columns.active_depth(), 0);
            }

            // Close column 1 before testing filter/search hits.
            host.app().browser().close_column(1);
            while host.turn() {}
            assert_eq!(host.app().browser().location_at(1), None);

            // `i` on an `f` directory hit opens column 1 and keeps filter hits showing.
            commit_prompt_query(&mut host, "f", "alpha_folder", "alpha_folder");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(1) == Some(Location::local(&alpha))
                }),
                "i on an f directory hit in Columns should open it in column 1"
            );
            assert_eq!(host.app().columns.active_depth(), 0);
            assert!(
                crate::filter::results_shown(host.app()),
                "opening a hit column should keep the f filter hits visible"
            );
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!crate::filter::results_shown(host.app()));

            // `i` on an `s` recursive directory hit opens it in column 1 and keeps search open.
            commit_prompt_query(&mut host, "s", "nested_dir", "nested_dir");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(1) == Some(Location::local(&nested))
                        && h.app()
                            .browser()
                            .column_entry_counts(1)
                            .is_some_and(|c| c.total == 1)
                }),
                "i on an s recursive directory hit in Columns should open it in column 1"
            );
            assert_eq!(host.app().columns.active_depth(), 0);
            assert!(
                crate::filter::search_active(host.app()),
                "opening a hit column should keep s search active"
            );
        },
    );
}

fn assert_i_non_previewable_and_toggle(mode: &'static str, view_key: &'static str, name: &str) {
    hosted_after(
        MODULE,
        name,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            let saved = format!(
                "browser_mode = \"{mode}\"\ntenxer_mode = true\nsingle_click_previews = false\ncolumns_mirror_selection = false\n"
            );
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let root = tempfile::tempdir().expect("temp folder");
            std::fs::write(root.path().join("notes.txt"), "previewable text\n").expect("notes");
            std::fs::write(root.path().join("package.deb"), b"!<arch>\n").expect("deb");
            #[cfg(unix)]
            std::os::unix::fs::symlink(
                root.path().join("missing_target"),
                root.path().join("broken_link"),
            )
            .expect("broken symlink");

            open_location(&mut host, root.path());
            focus_key(&mut host, view_key);

            // `i` on a non-previewable file flashes "Nothing to preview" without opening the drawer.
            select_named_in_column(&mut host, "package.deb");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                !crate::preview::is_open(host.app()) && !host.app().preview.is_enabled_for_test(),
                "{mode}: i on non-previewable file must not open or enable preview"
            );
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Nothing to preview"),
                "{mode}: i on non-previewable file must flash Nothing to preview"
            );
            assert_eq!(focused_key(&host).as_deref(), Some(view_key));

            // `i` on a broken symlink also flashes "Nothing to preview" without opening the drawer.
            #[cfg(unix)]
            {
                host.runtime().update(|app: &mut App, _| {
                    app.tenxer.flash.clear();
                });
                while host.turn() {}
                select_named_in_column(&mut host, "broken_link");
                tap(&mut host, char_key("i"), Mods::default());
                assert!(
                    !crate::preview::is_open(host.app())
                        && !host.app().preview.is_enabled_for_test(),
                    "{mode}: i on broken symlink must not open preview"
                );
                assert_eq!(
                    node_name(&host, "footer-flash").as_deref(),
                    Some("Nothing to preview")
                );
            }

            // `Space` in 10xer mode on a previewable file toggles selection and never opens preview.
            select_named_in_column(&mut host, "notes.txt");
            tap(&mut host, char_key(" "), Mods::default());
            assert!(
                !crate::preview::is_open(host.app()) && !host.app().preview.is_enabled_for_test(),
                "{mode}: Space in 10xer mode must not open preview"
            );

            // `i` on a previewable file opens preview while keeping focus in the listing.
            select_named_in_column(&mut host, "notes.txt");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| {
                    crate::preview::is_open(h.app())
                        && crate::preview::current_entry(h.app())
                            .is_some_and(|e| e.display_name == "notes.txt")
                }),
                "{mode}: i on previewable file should open preview"
            );
            assert_eq!(
                focused_key(&host).as_deref(),
                Some(view_key),
                "{mode}: i must leave focus in the listing"
            );

            // Moving to a non-previewable file while preview is already enabled and pressing `i`
            // closes preview cleanly without flashing "Nothing to preview".
            host.runtime().update(|app: &mut App, _| {
                app.tenxer.flash.clear();
            });
            while host.turn() {}
            select_named_in_column(&mut host, "package.deb");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                !crate::preview::is_open(host.app()) && !host.app().preview.is_enabled_for_test(),
                "{mode}: i on non-previewable file while preview is enabled should close preview"
            );
            assert_eq!(
                node_name(&host, "footer-flash"),
                None,
                "{mode}: closing an open preview on a non-previewable file must not flash"
            );

            // `i` on a non-previewable `f` filter hit also flashes "Nothing to preview".
            commit_prompt_query(&mut host, "f", "package", "package.deb");
            tap(&mut host, char_key("i"), Mods::default());
            assert!(
                !crate::preview::is_open(host.app()) && !host.app().preview.is_enabled_for_test(),
                "{mode}: i on non-previewable filter hit must not open preview"
            );
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Nothing to preview")
            );
        },
    );
}

#[test]
fn i_on_non_previewable_file_flashes_or_closes_in_columns() {
    assert_i_non_previewable_and_toggle(
        "columns",
        crate::columns::VIEW,
        "i_on_non_previewable_file_flashes_or_closes_in_columns",
    );
}

#[test]
fn i_on_non_previewable_file_flashes_or_closes_in_list() {
    assert_i_non_previewable_and_toggle(
        "list",
        crate::list::VIEW,
        "i_on_non_previewable_file_flashes_or_closes_in_list",
    );
}

#[test]
fn i_on_non_previewable_file_flashes_or_closes_in_icons() {
    assert_i_non_previewable_and_toggle(
        "icons",
        crate::icons::VIEW,
        "i_on_non_previewable_file_flashes_or_closes_in_icons",
    );
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn hit_cursor_name(host: &Offscreen) -> Option<String> {
    crate::filter::targets::under_cursor(host.app()).map(|(_, entry)| entry.display_name)
}

fn selected_hit_names(host: &Offscreen) -> Vec<String> {
    crate::filter::targets::selected(host.app())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn commit_prompt_hits(host: &mut Offscreen, trigger: &str, query: &str, expected_count: usize) {
    tap(host, char_key(trigger), Mods::default());
    for ch in query.chars() {
        tap(host, char_key(&ch.to_string()), Mods::default());
    }
    tap(host, Key::Enter, Mods::default());
    assert!(
        host.run_until(PATIENCE, |h| {
            crate::filter::targets::displayed_at(h.app(), 0)
                .is_some_and(|entries| entries.len() == expected_count)
                && hit_cursor_name(h).is_some()
        }),
        "expected {trigger:?} query {query:?} to show {expected_count} hits with a focused cursor"
    );
    while host.turn() {}
}

fn assert_swallowed_on_search_hits(
    host: &mut Offscreen,
    mode: &str,
    expected_cursor: &str,
    sidebar_before: Step,
    keys: &[(Key, Mods, &str)],
) {
    for (key, mods, label) in keys {
        tap(host, key.clone(), *mods);
        assert_eq!(
            hit_cursor_name(host).as_deref(),
            Some(expected_cursor),
            "{mode}: {label} over s search hits must not move the cursor"
        );
        assert!(
            selected_hit_names(host).is_empty(),
            "{mode}: {label} over s search hits must leave selection empty"
        );
        assert!(
            crate::filter::search_active(host.app()),
            "{mode}: {label} must keep s search active"
        );
        assert_eq!(
            host.app().sidebar.step(),
            sidebar_before,
            "{mode}: {label} must not toggle the sidebar"
        );
        assert!(
            !host.app().rename.state.is_open(),
            "{mode}: {label} must not open rename"
        );
    }
}

fn assert_filter_hits_page_and_invert(host: &mut Offscreen, mode: &str, expected_hits: usize) {
    commit_prompt_hits(host, "f", "txt", expected_hits);
    assert!(!crate::filter::search_active(host.app()));
    let first = hit_cursor_name(host).expect("first filter hit");

    for (down, up, label) in [
        (
            (Key::Command('d'), ctrl()),
            (Key::Command('u'), ctrl()),
            "Ctrl+D/Ctrl+U",
        ),
        (
            (Key::Command('f'), ctrl()),
            (Key::Command('b'), ctrl()),
            "Ctrl+F/Ctrl+B",
        ),
        (
            (Key::PageDown, Mods::default()),
            (Key::PageUp, Mods::default()),
            "PageDown/PageUp",
        ),
    ] {
        tap(host, down.0, down.1);
        let moved = hit_cursor_name(host).expect("paged filter hit");
        assert_ne!(
            moved, first,
            "{mode}: {label} down over f filter hits should page away from first hit"
        );
        tap(host, up.0, up.1);
        assert_eq!(
            hit_cursor_name(host).as_deref(),
            Some(first.as_str()),
            "{mode}: {label} up over f filter hits should page back"
        );
    }

    tap(host, Key::Command('r'), ctrl());
    assert_eq!(
        selected_hit_names(host).len(),
        expected_hits,
        "{mode}: Ctrl+R over f filter hits should invert selection"
    );
    tap(host, Key::Escape, Mods::default());
    assert!(!crate::filter::results_shown(host.app()));
}

fn assert_listing_pages_and_inverts(host: &mut Offscreen, mode: &str, total_entries: usize) {
    host.app().browser().select(0, 0);
    while host.turn() {}

    for (down, up, label) in [
        (
            (Key::Command('d'), ctrl()),
            (Key::Command('u'), ctrl()),
            "Ctrl+D/Ctrl+U",
        ),
        (
            (Key::Command('f'), ctrl()),
            (Key::Command('b'), ctrl()),
            "Ctrl+F/Ctrl+B",
        ),
        (
            (Key::PageDown, Mods::default()),
            (Key::PageUp, Mods::default()),
            "PageDown/PageUp",
        ),
    ] {
        tap(host, down.0, down.1);
        let moved = host.app().browser().focused_item().map(|(_, pos, _)| pos);
        assert!(
            moved.is_some_and(|pos| pos > 0),
            "{mode}: {label} down in listing should page past 0 (got {moved:?})"
        );
        tap(host, up.0, up.1);
        assert_eq!(
            host.app().browser().focused_item().map(|(_, pos, _)| pos),
            Some(0),
            "{mode}: {label} up in listing should page back to 0"
        );
    }

    tap(host, Key::Command('r'), ctrl());
    assert_eq!(
        host.app().browser().selected_positions(0).len(),
        total_entries - 1,
        "{mode}: Ctrl+R in normal listing should invert selection"
    );
}

fn assert_search_hits_swallow_paging_and_invert(
    mode: &'static str,
    view_key: &'static str,
    name: &str,
) {
    hosted_after(
        MODULE,
        name,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            let saved = format!(
                "browser_mode = \"{mode}\"\ntenxer_mode = true\nsingle_click_previews = false\n"
            );
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let root = tempfile::tempdir().expect("temp folder");
            let sub = root.path().join("sub");
            std::fs::create_dir(&sub).expect("sub dir");
            for i in 0..24 {
                std::fs::write(root.path().join(format!("doc-{i:02}.txt")), "top").expect("file");
            }
            for i in 0..4 {
                std::fs::write(sub.join(format!("deep-{i:02}.txt")), "deep").expect("nested");
            }

            open_location(&mut host, root.path());
            focus_key(&mut host, view_key);
            let sidebar_before = host.app().sidebar.step();

            // Over `s` recursive search hits, paging, Home/End, and Ctrl+R are swallowed.
            commit_prompt_hits(&mut host, "s", "txt", 28);
            assert!(crate::filter::search_active(host.app()));
            assert!(selected_hit_names(&host).is_empty());
            let first = hit_cursor_name(&host).expect("first search hit");

            assert_swallowed_on_search_hits(
                &mut host,
                mode,
                &first,
                sidebar_before,
                &[
                    (Key::End, Mods::default(), "End"),
                    (Key::PageDown, Mods::default(), "PageDown"),
                    (Key::Command('d'), ctrl(), "Ctrl+D"),
                    (Key::Command('f'), ctrl(), "Ctrl+F"),
                    (Key::Command('r'), ctrl(), "Ctrl+R"),
                ],
            );

            // `G` still jumps to the last hit, where upward paging, Home, and Ctrl+R are swallowed.
            tap(&mut host, char_key("G"), shift());
            let last = hit_cursor_name(&host).expect("last search hit");
            assert_ne!(last, first, "{mode}: G should jump to the last search hit");

            assert_swallowed_on_search_hits(
                &mut host,
                mode,
                &last,
                sidebar_before,
                &[
                    (Key::Home, Mods::default(), "Home"),
                    (Key::PageUp, Mods::default(), "PageUp"),
                    (Key::Command('u'), ctrl(), "Ctrl+U"),
                    (Key::Command('b'), ctrl(), "Ctrl+B"),
                    (Key::Command('r'), ctrl(), "Ctrl+R"),
                ],
            );

            // `g g` still jumps back to the first hit; Escape dismisses `s`.
            tap(&mut host, char_key("g"), Mods::default());
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(hit_cursor_name(&host).as_deref(), Some(first.as_str()));
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!crate::filter::search_active(host.app()));

            // Control cases: paging and Ctrl+R still work on `f` filter hits and normal listings.
            assert_filter_hits_page_and_invert(&mut host, mode, 24);
            assert_listing_pages_and_inverts(&mut host, mode, 25);
        },
    );
}

#[test]
fn search_hits_swallow_paging_and_invert_in_columns() {
    assert_search_hits_swallow_paging_and_invert(
        "columns",
        crate::columns::VIEW,
        "search_hits_swallow_paging_and_invert_in_columns",
    );
}

#[test]
fn search_hits_swallow_paging_and_invert_in_list() {
    assert_search_hits_swallow_paging_and_invert(
        "list",
        crate::list::VIEW,
        "search_hits_swallow_paging_and_invert_in_list",
    );
}

#[test]
fn search_hits_swallow_paging_and_invert_in_icons() {
    assert_search_hits_swallow_paging_and_invert(
        "icons",
        crate::icons::VIEW,
        "search_hits_swallow_paging_and_invert_in_icons",
    );
}

fn assert_tenxer_tab_round_trip(mode: &'static str, view_key: &'static str, name: &str) {
    hosted_after(
        MODULE,
        name,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            let saved = format!(
                "browser_mode = \"{mode}\"\ntenxer_mode = true\nsingle_click_previews = false\n"
            );
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let (_root, sub) = open_nested_folder(&mut host);
            let sub_location = Location::local(&sub);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "header-sidebar-toggle")));
            assert!(has_key(&host, "footer-shortcuts"));

            focus_key(&mut host, view_key);
            assert_eq!(focused_key(&host).as_deref(), Some(view_key));

            // One `Tab` from the file listing focuses the window header, never `footer-shortcuts`.
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(
                focused_key(&host).as_deref(),
                Some("header-sidebar-toggle"),
                "{mode}: first Tab from listing must land in group#header, not footer-shortcuts"
            );
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );

            // `h` from that focused header control returns to the listing without moving up or stepping.
            tap(&mut host, char_key("h"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(view_key));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );
            assert_eq!(host.app().sidebar.step(), Step::Full);

            // `Tab` then `j` returns to the listing without stepping the cursor down.
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));
            tap(&mut host, char_key("j"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(view_key));
            assert_eq!(
                host.app().browser().focused_item().map(|(_, pos, _)| pos),
                Some(0)
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub_location.clone())
            );
            assert_eq!(host.app().sidebar.step(), Step::Full);

            // `Shift+Tab` from the file listing stays on the file listing.
            tap(&mut host, Key::Tab, shift());
            assert_eq!(
                focused_key(&host).as_deref(),
                Some(view_key),
                "{mode}: Shift+Tab from listing must keep focus in the listing"
            );

            // `Tab` from the header or from `footer-shortcuts` returns directly to the listing.
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(view_key));

            focus_key(&mut host, "footer-shortcuts");
            assert_eq!(focused_key(&host).as_deref(), Some("footer-shortcuts"));
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(
                focused_key(&host).as_deref(),
                Some(view_key),
                "{mode}: Tab from footer-shortcuts must return to the listing"
            );

            // `F1` still opens and closes the shortcut reference cleanly.
            tap(&mut host, Key::Function(1), Mods::default());
            assert!(host.app().shortcuts.reference.is_open());
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().shortcuts.reference.is_open());
        },
    );
}

#[test]
fn tab_from_listing_focuses_header_not_footer_in_columns() {
    assert_tenxer_tab_round_trip(
        "columns",
        crate::columns::VIEW,
        "tab_from_listing_focuses_header_not_footer_in_columns",
    );
}

#[test]
fn tab_from_listing_focuses_header_not_footer_in_list() {
    assert_tenxer_tab_round_trip(
        "list",
        crate::list::VIEW,
        "tab_from_listing_focuses_header_not_footer_in_list",
    );
}

#[test]
fn tab_from_listing_focuses_header_not_footer_in_icons() {
    assert_tenxer_tab_round_trip(
        "icons",
        crate::icons::VIEW,
        "tab_from_listing_focuses_header_not_footer_in_icons",
    );
}

#[test]
fn tab_with_open_preview_focuses_header_from_listing_and_stays_inside_focused_preview() {
    hosted_after(
        MODULE,
        "tab_with_open_preview_focuses_header_from_listing_and_stays_inside_focused_preview",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("config folder")).expect("config dir");
            std::fs::write(
                file,
                "browser_mode = \"columns\"\ntenxer_mode = true\nsingle_click_previews = false\n",
            )
            .expect("settings");
        },
        |mut host| {
            let (_root, _sub) = open_nested_folder(&mut host);
            focus_key(&mut host, crate::columns::VIEW);

            // Open preview without leaving the listing (`i`).
            tap(&mut host, char_key("i"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| crate::preview::is_open(h.app())));
            assert_eq!(focused_key(&host).as_deref(), Some(crate::columns::VIEW));

            // Pressing `Tab` from the listing with preview open still focuses `header-sidebar-toggle`.
            tap(&mut host, Key::Tab, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("header-sidebar-toggle"));

            // Return to listing, enter preview via `l`, and confirm `Tab` moves inside preview rather
            // than snapping back to the listing, while `Shift+Tab` returns to the listing.
            tap(&mut host, char_key("h"), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(crate::columns::VIEW));
            tap(&mut host, char_key("l"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                focused_key(h)
                    .as_deref()
                    .is_some_and(|key| key.starts_with("preview"))
            }));
            tap(&mut host, Key::Tab, Mods::default());
            assert!(
                focused_key(&host)
                    .as_deref()
                    .is_some_and(|key| key != crate::columns::VIEW),
                "Tab inside focused preview must not jump straight back to the listing"
            );
            focus_key(&mut host, "preview-code");
            tap(&mut host, Key::Tab, shift());
            assert!(host.run_until(PATIENCE, |h| {
                focused_key(h).as_deref() == Some(crate::columns::VIEW)
            }));
            assert!(crate::preview::is_open(host.app()));
        },
    );
}

#[test]
fn ctrl_shift_k_is_blocked_while_non_menu_popover_is_open() {
    hosted(
        MODULE,
        "ctrl_shift_k_is_blocked_while_non_menu_popover_is_open",
        |mut host| {
            enable_tenxer(&mut host);
            let (_root, _sub) = open_nested_folder(&mut host);
            assert!(host.run_until(PATIENCE, |h| has_key(h, "header-appearance")));

            let ctrl_shift = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };

            // Open the non-menu Appearance popover (`Holds::Popover`).
            focus_key(&mut host, "header-appearance");
            tap(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| has_key(h, "appearance-columns")),
                "appearance popover opened"
            );
            let mut holds = None;
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                holds = crate::commands::Situation::of(app, tx).holds();
            });
            assert_eq!(holds, Some(crate::commands::Holds::Popover));

            // Ctrl+Shift+K over a non-menu popover must not open Jump to Folder in 10xer mode.
            tap(&mut host, Key::Command('k'), ctrl_shift);
            assert!(
                !host.app().palette.state().is_open(),
                "Ctrl+Shift+K must stay blocked over a popover in 10xer mode"
            );
            assert!(has_key(&host, "appearance-columns"));

            // Also blocked over a popover in Default mode.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = false);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}
            tap(&mut host, Key::Command('k'), ctrl_shift);
            assert!(
                !host.app().palette.state().is_open(),
                "Ctrl+Shift+K must stay blocked over a popover in Default mode"
            );

            // Closing the popover restores Ctrl+Shift+K in Default mode.
            tap(&mut host, Key::Escape, Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| !has_key(h, "appearance-columns")),
                "Escape closed appearance popover"
            );
            tap(&mut host, Key::Command('k'), ctrl_shift);
            assert!(
                host.app().palette.state().is_open(),
                "Ctrl+Shift+K opens Jump to Folder once the popover closes"
            );
        },
    );
}
