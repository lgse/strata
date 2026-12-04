// SPDX-License-Identifier: MIT

use rune::Key;
use strata_components::sidebar::Step;
use strata_core::model::Location;

use super::{MODULE, ctrl, open_req};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    shell, sidebar,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        view::{all, idle, press, text},
    },
};

fn saved_sidebar_flags() -> (bool, bool) {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    let t: toml::Table =
        toml::from_str(&std::fs::read_to_string(cfg).unwrap_or_default()).unwrap_or_default();
    let b = |k: &str, d: bool| t.get(k).and_then(toml::Value::as_bool).unwrap_or(d);
    (b("sidebar_expanded", true), b("sidebar_compact", false))
}

#[test]
fn wide_chooser_starts_full_and_steps_without_saving_when_browser_saved_rail_or_hidden() {
    in_own_process(
        &format!(
            "{MODULE}::sidebar::wide_chooser_starts_full_and_steps_without_saving_when_browser_saved_rail_or_hidden"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let pinned_dir = folder.path().join("pinned");
            std::fs::create_dir_all(&pinned_dir).unwrap();
            let bookmarks = strata_fs::adapters::bookmarks::pinned_places_path();
            std::fs::create_dir_all(bookmarks.parent().unwrap()).unwrap();
            let uri = gio::prelude::FileExt::uri(&gio::File::for_path(&pinned_dir));
            std::fs::write(bookmarks, format!("{uri} Pinned\n")).unwrap();
            let config = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();

            for (expanded, compact, browser_step, browser_tip) in [
                (true, true, Step::Rail, "Hide sidebar (Ctrl+B)"),
                (false, false, Step::Hidden, "Show sidebar (Ctrl+B)"),
            ] {
                std::fs::write(&config, format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\nsidebar_expanded = {expanded}\nsidebar_compact = {compact}\n")).unwrap();
                let browser_app = App::new(&ui, startup::load_settings());
                let bf = sidebar::toggle_face(&browser_app);
                assert_eq!(
                    (bf.tooltip.as_deref(), bf.checked),
                    (Some(browser_tip), Some(browser_step != Step::Hidden))
                );

                let chooser_app = App::new_chooser(
                    &ui,
                    shell::share_settings(&browser_app),
                    (
                        open_req(folder.path(), false, false),
                        ChooserFileSource::new(None),
                        None,
                        Box::new(|_| {}),
                    ),
                );
                let cf = sidebar::toggle_face(&chooser_app);
                assert_eq!(
                    (cf.tooltip.as_deref(), cf.checked),
                    (Some("Compact sidebar (Ctrl+B)"), Some(true))
                );

                let (mut browser, mut chooser) = (
                    Offscreen::from_app(ui, browser_app, (1200.0, 800.0)),
                    Offscreen::from_app(ui, chooser_app, (1200.0, 800.0)),
                );
                browser.app().open(Location::local(folder.path()));
                chooser.app().open(Location::local(folder.path()));
                assert!(browser.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
                assert!(chooser.run_until(PATIENCE, |h| {
                    h.app().sidebar.is_started()
                        && h.app().browser().column_entry_counts(0).is_some()
                        && !all(&h.tree(), &|n| n["key"] == "sidebar-heading-pinned").is_empty()
                }));
                idle(&mut browser);
                idle(&mut chooser);
                assert_eq!(
                    (browser.app().sidebar.step(), chooser.app().sidebar.step()),
                    (browser_step, Step::Full)
                );
                assert_eq!(
                    text(
                        all(&chooser.tree(), &|n| n["key"] == "header-sidebar-toggle")[0],
                        "description"
                    ),
                    "Compact sidebar (Ctrl+B)"
                );

                for step in [Step::Rail, Step::Hidden, Step::Full] {
                    press(&mut chooser, Key::Command('b'), ctrl());
                    assert_eq!(chooser.app().sidebar.step(), step);
                    idle(&mut browser);
                    let p = shell::preferences(chooser.app());
                    assert_eq!((p.sidebar_expanded, p.sidebar_compact), (expanded, compact));
                    assert_eq!(
                        (saved_sidebar_flags(), browser.app().sidebar.step()),
                        ((expanded, compact), browser_step)
                    );
                }
            }
        },
    );
}
