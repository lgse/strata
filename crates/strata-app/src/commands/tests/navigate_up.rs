// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{MODULE, act, focus_listing, press};
use crate::{
    host::offscreen::Offscreen,
    startup::{UiThread, load_settings},
    test_support::{PATIENCE, fixture, in_own_process},
};

const REST: Duration = Duration::from_millis(300);

#[test]
fn backspace_navigates_up_in_all_views_ignores_chrome_and_closes_deeper_column() {
    in_own_process(
        &format!(
            "{MODULE}::navigate_up::backspace_navigates_up_in_all_views_ignores_chrome_and_closes_deeper_column"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let (root, documents) = (
                Location::local(folder.path()),
                Location::local(folder.path().join("documents")),
            );
            let config = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();

            for mode in ["columns", "icons", "list"] {
                std::fs::write(&config, format!("browser_mode = \"{mode}\"\n")).unwrap();
                let mut h = Offscreen::new(ui, load_settings());
                h.app().open(documents.clone());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(documents.clone())
                        && h.app().browser().column_entry_counts(0).is_some()
                }));

                if mode == "columns" {
                    act(&mut h, |_, tx| tx.focus("header-search", true));
                    press(&mut h, Key::Backspace, Mods::default());
                    h.run_until(REST, |_| false);
                    assert_eq!(h.app().browser().active_location(), Some(documents.clone()));
                }

                focus_listing(&mut h);
                press(&mut h, Key::Backspace, Mods::default());
                assert!(
                    h.run_until(PATIENCE, |h| {
                        let b = h.app().browser();
                        let cur = b.active_depth().and_then(|d| b.cursor_entry(d));
                        b.active_location() == Some(root.clone())
                            && cur.is_some_and(|e| e.location == documents)
                    }),
                    "{mode}"
                );

                if mode == "columns" {
                    press(&mut h, Key::Right, Mods::default());
                    assert!(h.run_until(PATIENCE, |h| {
                        let b = h.app().browser();
                        b.active_depth() == Some(1) && b.location_at(1) == Some(documents.clone())
                    }));
                    press(&mut h, Key::Backspace, Mods::default());
                    h.run_until(REST, |_| false);
                    let b = h.app().browser();
                    assert_eq!((b.active_depth(), b.location_at(1)), (Some(0), None));
                    assert_eq!(
                        b.cursor_entry(0).map(|e| e.location),
                        Some(documents.clone())
                    );
                }
            }
        },
    );
}
