// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::Key;
use serde_json::Value;
use strata_components::sidebar::Step;
use strata_core::model::Location;

use super::{MODULE, chooser_request, ctrl};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::ChooserKind,
    shell, sidebar,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{all, idle, press, text},
    },
};

const TOGGLE: &str = "header-sidebar-toggle";

struct SavedSidebarCase {
    name: &'static str,
    saved_expanded: bool,
    saved_compact: bool,
    browser_step: Step,
    browser_tooltip: &'static str,
}

fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

fn seed_pin_bookmark(folder: &std::path::Path, label: &str) {
    let bookmarks = strata_fs::adapters::bookmarks::pinned_places_path();
    std::fs::create_dir_all(bookmarks.parent().expect("gtk-3.0")).expect("bookmarks dir");
    let uri = gio::prelude::FileExt::uri(&gio::File::for_path(folder));
    std::fs::write(bookmarks, format!("{uri} {label}\n")).expect("write bookmarks");
}

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn has_mounted_element(host: &mut Offscreen, key: &str) -> bool {
    host.runtime()
        .elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn read_saved_sidebar_flags() -> (bool, bool) {
    let saved = std::fs::read_to_string(settings_file()).unwrap_or_default();
    let table: toml::Table = toml::from_str(&saved).unwrap_or_default();
    let flag = |key: &str, default: bool| {
        table
            .get(key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(default)
    };
    (
        flag("sidebar_expanded", true),
        flag("sidebar_compact", false),
    )
}

fn assert_chooser_starts_full(chooser: &mut Offscreen) {
    assert_eq!(
        chooser.app().sidebar.step(),
        Step::Full,
        "wide chooser must start in Step::Full"
    );
    let tree = chooser.tree();
    let pinned = keyed(&tree, "sidebar-heading-pinned").expect("PINNED heading in chooser");
    assert_eq!(text(pinned, "role"), "button");
    assert_eq!(text(pinned, "name"), "PINNED");
    assert!(
        has_mounted_element(chooser, "sidebar-grip"),
        "full sidebar resize grip is mounted (not icon rail)"
    );
    let toggle = keyed(&tree, TOGGLE).expect("chooser sidebar toggle");
    assert_eq!(text(toggle, "description"), "Compact sidebar (Ctrl+B)");
}

fn assert_chooser_steps_without_saving(
    chooser: &mut Offscreen,
    browser: &mut Offscreen,
    case: &SavedSidebarCase,
) {
    let expected_saved = (case.saved_expanded, case.saved_compact);
    for expected_step in [Step::Rail, Step::Hidden, Step::Full] {
        press(chooser, Key::Command('b'), ctrl());
        assert_eq!(
            chooser.app().sidebar.step(),
            expected_step,
            "Ctrl+B advances chooser sidebar to {expected_step:?}"
        );
        idle(browser);
        let prefs = shell::preferences(chooser.app());
        assert_eq!(
            (prefs.sidebar_expanded, prefs.sidebar_compact),
            expected_saved,
            "chooser Ctrl+B must not overwrite in-memory browser sidebar preferences"
        );
        assert_eq!(
            read_saved_sidebar_flags(),
            expected_saved,
            "chooser Ctrl+B must not overwrite settings.toml"
        );
        assert_eq!(
            browser.app().sidebar.step(),
            case.browser_step,
            "browser window keeps its saved sidebar step"
        );
    }
}

fn verify_saved_sidebar_isolation(case: SavedSidebarCase) {
    in_own_process(&format!("{MODULE}::sidebar::{}", case.name), &[], || {
        let config = settings_file();
        std::fs::create_dir_all(config.parent().expect("config dir")).expect("dir");
        std::fs::write(
            &config,
            format!(
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n\
                 sidebar_expanded = {}\nsidebar_compact = {}\n",
                case.saved_expanded, case.saved_compact
            ),
        )
        .expect("settings");

        let folder = fixture();
        let pinned_dir = folder.path().join("pinned");
        std::fs::create_dir_all(&pinned_dir).expect("pinned folder");
        seed_pin_bookmark(&pinned_dir, "Pinned");

        let ui = UiThread::claim().expect("UI thread");
        let browser_app = App::new(&ui, startup::load_settings());
        let browser_face = sidebar::toggle_face(&browser_app);
        assert_eq!(
            browser_face.tooltip.as_deref(),
            Some(case.browser_tooltip),
            "browser toggle reflects saved step before first poll"
        );
        assert_eq!(
            browser_face.checked,
            Some(case.browser_step != Step::Hidden)
        );

        let request = chooser_request(
            folder.path().to_path_buf(),
            ChooserKind::Open {
                directory: false,
                multiple: false,
            },
            Vec::new(),
        );
        let chooser_app = App::new_chooser(
            &ui,
            shell::share_settings(&browser_app),
            (
                request,
                ChooserFileSource::new(None),
                None,
                Box::new(|_| {}),
            ),
        );
        let chooser_face = sidebar::toggle_face(&chooser_app);
        assert_eq!(
            chooser_face.tooltip.as_deref(),
            Some("Compact sidebar (Ctrl+B)"),
            "chooser toggle reports Step::Full before first poll"
        );
        assert_eq!(chooser_face.checked, Some(true));

        let mut browser = Offscreen::from_app(ui, browser_app, (1200.0, 800.0));
        let mut chooser = Offscreen::from_app(ui, chooser_app, (1200.0, 800.0));
        browser.app().open(Location::local(folder.path()));
        chooser.app().open(Location::local(folder.path()));

        assert!(
            browser.run_until(PATIENCE, |h| h.app().sidebar.is_started()),
            "browser sidebar started"
        );
        assert!(
            chooser.run_until(PATIENCE, |h| {
                h.app().sidebar.is_started()
                    && h.app().browser().column_entry_counts(0).is_some()
                    && keyed(&h.tree(), "sidebar-heading-pinned").is_some()
            }),
            "chooser sidebar and listing started"
        );
        idle(&mut browser);
        idle(&mut chooser);

        assert_eq!(
            browser.app().sidebar.step(),
            case.browser_step,
            "normal browser window restores its saved sidebar step"
        );
        assert!(
            !has_mounted_element(&mut browser, "sidebar-grip"),
            "browser in {:?} does not mount full resize grip",
            case.browser_step
        );
        assert_chooser_starts_full(&mut chooser);
        assert_chooser_steps_without_saving(&mut chooser, &mut browser, &case);
    });
}

#[test]
fn wide_chooser_starts_full_when_browser_saved_compact_rail() {
    verify_saved_sidebar_isolation(SavedSidebarCase {
        name: "wide_chooser_starts_full_when_browser_saved_compact_rail",
        saved_expanded: true,
        saved_compact: true,
        browser_step: Step::Rail,
        browser_tooltip: "Hide sidebar (Ctrl+B)",
    });
}

#[test]
fn wide_chooser_starts_full_when_browser_saved_hidden_sidebar() {
    verify_saved_sidebar_isolation(SavedSidebarCase {
        name: "wide_chooser_starts_full_when_browser_saved_hidden_sidebar",
        saved_expanded: false,
        saved_compact: false,
        browser_step: Step::Hidden,
        browser_tooltip: "Show sidebar (Ctrl+B)",
    });
}
