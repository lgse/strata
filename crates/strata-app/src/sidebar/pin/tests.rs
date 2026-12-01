// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::Duration,
};

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::{collection::element::row_key, contract::Rect};
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    menus::{self, Request},
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted, hosted_after, in_own_process, send_key,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "sidebar::pin::tests";
const SETTLE: Duration = Duration::from_millis(200);

fn bookmarks_file() -> PathBuf {
    bookmarks::pinned_places_path()
}

fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn sidebar_pin_names(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        node["role"] == "button" && text(node, "key").starts_with("sidebar-pin-")
    })
    .iter()
    .map(|row| text(row, "name"))
    .collect()
}

fn wait_for_listing(host: &mut Offscreen, folder: &Path) {
    let wanted = Location::local(folder);
    host.app().open(wanted.clone());
    let reached = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location() == Some(wanted.clone())
            && host.app().browser().column_entry_counts(0).is_some()
    });
    assert!(reached, "waited for listing of {}", folder.display());
    let sidebar_ready = host.run_until(PATIENCE, |host| {
        keyed(&host.tree(), "sidebar-place-home").is_some()
    });
    assert!(sidebar_ready, "waited for sidebar to start");
    idle(host);
}

fn focus_view(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("shown view").to_owned();
        tx.focus(view, true);
    });
    idle(host);
}

fn focus_entry_by_name(host: &mut Offscreen, name: &str) {
    assert!(
        host.app()
            .browser()
            .select_entries_by_name_at(0, &[name.to_owned()]),
        "selected {name}"
    );
    focus_view(host);
}

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    idle(host);
    let elements = host.runtime().elements();
    let [x, y, w, h] = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} not mounted"))
        .visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click_key(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn right_click_key(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
}

fn open_entry_menu(host: &mut Offscreen, folder: &Path, name: &str) {
    let id = shell::id_of(host.app(), &Location::local(folder.join(name)));
    let request = Request {
        depth: 0,
        entry: Some(id),
        anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
    };
    host.runtime()
        .update(move |app: &mut App, tx: &mut Tx| menus::open(app, request, tx));
    idle(host);
}

fn pin_menu_item_enabled(host: &Offscreen) -> Option<bool> {
    let model = host.app().menu.state.model()?;
    model
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .find(|item| item.label == "Pin to sidebar")
        .map(|item| item.enabled)
}

fn read_bookmarks_text() -> String {
    std::fs::read_to_string(bookmarks_file()).unwrap_or_default()
}

fn write_settings(contents: &str) {
    let file = settings_file();
    std::fs::create_dir_all(file.parent().expect("config folder")).expect("create config folder");
    std::fs::write(file, contents).expect("write settings");
}

#[test]
fn context_menu_pin_adds_sidebar_pin_disables_row_and_re_enables_after_unpin() {
    hosted(
        MODULE,
        "context_menu_pin_adds_sidebar_pin_disables_row_and_re_enables_after_unpin",
        |mut host| {
            let folder = fixture();
            wait_for_listing(&mut host, folder.path());

            let archive_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("archive")));
            right_click_key(&mut host, &row_key(archive_id));
            assert!(host.app().menu.state.is_open(), "context menu opened");
            assert_eq!(pin_menu_item_enabled(&host), Some(true));

            click_key(&mut host, "menu-item-pin");
            let pinned = host.run_until(PATIENCE, |host| {
                sidebar_pin_names(host) == ["archive"] && read_bookmarks_text().contains("archive")
            });
            assert!(
                pinned,
                "clicking Pin to sidebar must pin archive; sidebar={:?} file={:?}",
                sidebar_pin_names(&host),
                read_bookmarks_text()
            );

            // Reopening the context menu on the already-pinned folder disables Pin to sidebar.
            open_entry_menu(&mut host, folder.path(), "archive");
            assert_eq!(pin_menu_item_enabled(&host), Some(false));
            press(&mut host, Key::Escape, Mods::default());

            // Unpinning from the sidebar context menu removes the pin and re-enables Pin to sidebar.
            let archive_key =
                crate::sidebar::pin_key(&Location::local(folder.path().join("archive")));
            right_click_key(&mut host, &archive_key);
            click_key(&mut host, "sidebar-menu-item-unpin");
            let unpinned = host.run_until(PATIENCE, |host| {
                sidebar_pin_names(host).is_empty() && !read_bookmarks_text().contains("archive")
            });
            assert!(unpinned, "sidebar Unpin must remove archive");

            open_entry_menu(&mut host, folder.path(), "archive");
            assert_eq!(pin_menu_item_enabled(&host), Some(true));
        },
    );
}

#[test]
fn default_p_shortcut_pins_focused_folder_and_ignores_ineligible_targets_and_type_to_search() {
    hosted_after(
        MODULE,
        "default_p_shortcut_pins_focused_folder_and_ignores_ineligible_targets_and_type_to_search",
        || {
            write_settings("type_to_search = false\n");
        },
        |mut host| {
            let folder = fixture();
            wait_for_listing(&mut host, folder.path());

            // Files are ignored.
            focus_entry_by_name(&mut host, "readme.md");
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert!(sidebar_pin_names(&host).is_empty(), "file must not pin");

            // Shift+p is ignored.
            focus_entry_by_name(&mut host, "archive");
            press(
                &mut host,
                Key::Text("P".into()),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            host.run_until(SETTLE, |_| false);
            assert!(sidebar_pin_names(&host).is_empty(), "Shift+p must not pin");

            // Plain p on an unpinned folder pins it to bookmarks and sidebar.
            press(&mut host, Key::Text("p".into()), Mods::default());
            let pinned = host.run_until(PATIENCE, |host| {
                sidebar_pin_names(host) == ["archive"] && read_bookmarks_text().contains("archive")
            });
            assert!(pinned, "pressing p must pin focused folder");

            // Pressing p again on the already-pinned folder does not duplicate it.
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert_eq!(sidebar_pin_names(&host), ["archive"]);
            assert_eq!(
                bookmarks::parse_pinned_places(read_bookmarks_text().as_bytes()).len(),
                1
            );

            // Standard places (Home) and Trash are ignored.
            let home = Location::local(PathBuf::from(std::env::var_os("HOME").expect("HOME")));
            let trash = Location::uri("trash:///archive");
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                commands::run(app, "pin", On::Place(home), tx);
                commands::run(app, "pin", On::Place(trash), tx);
            });
            host.run_until(SETTLE, |_| false);
            assert_eq!(sidebar_pin_names(&host), ["archive"]);

            // Plain p while sidebar has focus (outside the file list) is ignored.
            focus_entry_by_name(&mut host, "documents");
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("sidebar-place-home", true));
            idle(&mut host);
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert_eq!(
                sidebar_pin_names(&host),
                ["archive"],
                "plain p outside the file list must not pin"
            );

            // Enabling Type to search routes plain p to filtering instead of pinning.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|settings| settings.type_to_search = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            idle(&mut host);
            focus_entry_by_name(&mut host, "pictures");
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert_eq!(
                sidebar_pin_names(&host),
                ["archive"],
                "Type to search on must prevent plain p from pinning"
            );
            assert!(
                crate::filter::is_open(host.app()),
                "plain p with Type to search on must open the filter"
            );
        },
    );
}

#[test]
fn pin_merges_existing_bookmarks_propagates_across_windows_and_respects_chooser_gating() {
    in_own_process(
        &format!(
            "{MODULE}::pin_merges_existing_bookmarks_propagates_across_windows_and_respects_chooser_gating"
        ),
        &[],
        || {
            write_settings("type_to_search = false\n");
            let file = bookmarks_file();
            std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("create gtk-3.0");
            std::fs::write(&file, "file:///srv/existing Existing\n").expect("seed bookmarks");

            let folder = fixture();
            let ui = UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let request = ChooserRequest {
                token: "pin-chooser-test".into(),
                kind: ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                title: "Open".into(),
                accept_label: "Open".into(),
                modal: false,
                parent: None,
                initial_directory: folder.path().to_path_buf(),
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
                parent_size_hint: None,
            };
            let chooser_app = App::new_chooser(
                &ui,
                shell::share_settings(first.app()),
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, chooser_app, (1200.0, 800.0));

            wait_for_listing(&mut first, folder.path());
            wait_for_listing(&mut second, folder.path());
            wait_for_listing(&mut chooser, folder.path());

            // In the chooser, context menu omits Pin to sidebar and p / pin command are declined.
            open_entry_menu(&mut chooser, folder.path(), "archive");
            assert_eq!(pin_menu_item_enabled(&chooser), None);
            press(&mut chooser, Key::Escape, Mods::default());

            focus_entry_by_name(&mut chooser, "archive");
            press(&mut chooser, Key::Text("p".into()), Mods::default());
            let mut direct_outcome = None;
            chooser.runtime().update(|app: &mut App, tx: &mut Tx| {
                direct_outcome = Some(commands::run(app, "pin", On::Focus, tx));
            });
            assert_eq!(direct_outcome, Some(Outcome::Declined));
            chooser.run_until(SETTLE, |_| false);
            assert_eq!(sidebar_pin_names(&first), ["Existing"]);

            // Pinning in the first browser window preserves Existing and updates the second window.
            focus_entry_by_name(&mut first, "archive");
            press(&mut first, Key::Text("p".into()), Mods::default());
            let propagated = first.run_until(PATIENCE, |host| {
                sidebar_pin_names(host) == ["Existing", "archive"]
            });
            assert!(propagated, "first window shows Existing and archive");
            let second_updated = second.run_until(PATIENCE, |host| {
                sidebar_pin_names(host) == ["Existing", "archive"]
            });
            assert!(
                second_updated,
                "second window receives the pin update: {:?}",
                sidebar_pin_names(&second)
            );
        },
    );
}

#[test]
fn pin_shows_error_dialog_when_bookmarks_file_cannot_be_saved() {
    hosted_after(
        MODULE,
        "pin_shows_error_dialog_when_bookmarks_file_cannot_be_saved",
        || {
            write_settings("type_to_search = false\n");
            let file = bookmarks_file();
            std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("create gtk-3.0");
            symlink("/nonexistent/strata-missing-bookmarks-target", &file)
                .expect("dangling symlink");
        },
        |mut host| {
            let folder = fixture();
            wait_for_listing(&mut host, folder.path());
            focus_entry_by_name(&mut host, "archive");

            press(&mut host, Key::Text("p".into()), Mods::default());

            let dialog_shown = host.run_until(PATIENCE, |host| {
                let tree = host.tree();
                !all(&tree, &|node| {
                    text(node, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            });
            assert!(
                dialog_shown,
                "failed bookmark save must show Unable to update pinned folders dialog"
            );
            assert!(
                sidebar_pin_names(&host).is_empty(),
                "sidebar pins must stay unchanged on save error"
            );
        },
    );
}

#[test]
fn tenxer_mode_keeps_plain_p_unbound_and_runs_rebound_tenxer_pin_shortcut() {
    hosted_after(
        MODULE,
        "tenxer_mode_keeps_plain_p_unbound_and_runs_rebound_tenxer_pin_shortcut",
        || {
            write_settings("tenxer_mode = true\n[keymap.tenxer]\npin = [\"<Alt>p\"]\n");
        },
        |mut host| {
            let folder = fixture();
            wait_for_listing(&mut host, folder.path());
            focus_entry_by_name(&mut host, "archive");

            // Plain p in 10xer mode is Paste, never pin.
            press(&mut host, Key::Text("p".into()), Mods::default());
            host.run_until(SETTLE, |_| false);
            assert!(
                sidebar_pin_names(&host).is_empty(),
                "plain p in 10xer mode must not pin"
            );

            // Rebound Alt+p in [keymap.tenxer] pins via Stage::DirectCommands.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("p".into()),
                    mods: Mods {
                        alt: true,
                        ..Mods::default()
                    },
                },
            );
            let pinned = host.run_until(PATIENCE, |host| sidebar_pin_names(host) == ["archive"]);
            assert!(pinned, "rebound tenxer pin shortcut must pin archive");
        },
    );
}
