// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_components::columns::ColumnsIntent;

use super::{
    MODULE, PATIENCE, find, fixture, open, press, save_settings, seen, settings_file, wait,
};
use crate::{
    host::offscreen::Offscreen,
    startup::{self, UiThread},
    test_support::in_own_process,
};

fn read_toml(key: &str) -> Option<toml::Value> {
    std::fs::read_to_string(settings_file())
        .ok()?
        .parse::<toml::Table>()
        .ok()?
        .get(key)
        .cloned()
}

#[test]
fn settings_persistence_salvage_unreadable_guard_and_railed_autofit() {
    in_own_process(
        &format!(
            "{MODULE}::saved::settings_persistence_salvage_unreadable_guard_and_railed_autofit"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let folder = fixture();

            // 1) show_hidden writes delta only, preserves unknown/concurrent keys, clamps width >= 300.
            save_settings(
                "mode = \"theme\"\ntheme = \"azure-glow\"\ngroup_by_type = true\nfrom_a_later_strata = \"kept\"\n",
            );
            let mut host = Offscreen::new(ui, startup::load_settings());
            open(&mut host, folder.path());
            for shown in [true, false] {
                press(&mut host, "ctrl+period");
                assert!(host.run_until(PATIENCE, |_| read_toml("show_hidden")
                    == Some(toml::Value::Boolean(shown))));
                assert_eq!(seen(&host).panes[0].names().contains(&".hidden.txt"), shown);
            }
            let table: toml::Table = std::fs::read_to_string(settings_file())
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(
                table.get("group_by_type"),
                Some(&toml::Value::Boolean(true))
            );
            assert_eq!(
                table
                    .get("from_a_later_strata")
                    .and_then(toml::Value::as_str),
                Some("kept")
            );
            assert_eq!(table.get("sort_key"), None);

            press(&mut host, "ctrl+period");
            assert!(host.run_until(PATIENCE, |_| read_toml("show_hidden")
                == Some(toml::Value::Boolean(true))));
            host.run_until(Duration::from_millis(300), |_| false);
            let ours = std::fs::read_to_string(settings_file()).unwrap();
            std::fs::write(
                settings_file(),
                ours.replace("show_hidden = true", "show_hidden = false"),
            )
            .unwrap();
            host.runtime()
                .update(|a, _| crate::shell::saved(a).change(|s| s.folder_peeking = true));
            assert!(host.run_until(PATIENCE, |_| read_toml("folder_peeking")
                == Some(toml::Value::Boolean(true))));
            assert_eq!(read_toml("show_hidden"), Some(toml::Value::Boolean(false)));

            for (w, kept) in [(437.6, 438_i64), (120.0, 300)] {
                host.runtime()
                    .update(|a, tx| crate::columns::intents::heard(a, ColumnsIntent::Width(w), tx));
                assert!(
                    host.run_until(PATIENCE, |_| read_toml("browser_column_width")
                        == Some(toml::Value::Integer(kept)))
                );
            }
            drop(host);

            // 2) Unreadable settings shows dialog and is never overwritten.
            const BROKEN: &str = "show_hidden = [unclosed\n";
            save_settings(BROKEN);
            let mut host = Offscreen::new(ui, startup::load_settings());
            open(&mut host, folder.path());
            press(&mut host, "ctrl+period");
            assert!(host.run_until(PATIENCE, |h| {
                find(&h.tree(), &|n| n["role"] == "dialog")
                    .iter()
                    .any(|d| d["name"] == "Settings file can't be read")
            }));
            press(&mut host, "Escape");
            wait(&mut host, "hidden", |s| {
                s.panes[0].names().contains(&".hidden.txt")
            });
            host.run_until(Duration::from_millis(300), |_| false);
            assert_eq!(std::fs::read_to_string(settings_file()).unwrap(), BROKEN);
            drop(host);

            // 3) Salvaged partial file persists defaults filled in during load.
            save_settings("group_by_type = true\nfrom_a_later_strata = \"kept\"\n");
            let mut host = Offscreen::new(ui, startup::load_settings());
            open(&mut host, folder.path());
            press(&mut host, "ctrl+period");
            assert!(host.run_until(PATIENCE, |_| read_toml("show_hidden")
                == Some(toml::Value::Boolean(true))));
            let salvaged: toml::Table = std::fs::read_to_string(settings_file())
                .unwrap()
                .parse()
                .unwrap();
            assert!(
                ["mode", "theme", "sort_key"]
                    .iter()
                    .all(|k| salvaged.contains_key(*k))
            );
            drop(host);

            // 4) Autofit beside railed sidebar respects full sidebar width.
            save_settings(
                "mode = \"theme\"\ntheme = \"azure-glow\"\nsidebar_expanded = true\nsidebar_compact = true\n",
            );
            let mut host = Offscreen::new(ui, startup::load_settings());
            let wide = fixture();
            std::fs::write(wide.path().join("x".repeat(200)), "").expect("long");
            let root = super::folder_name(wide.path());
            open(&mut host, wide.path());
            let held = crate::shell::sidebar_held_back(host.app());
            assert!(held > 0.0);
            let split = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(strata_components::preview_drawer::SPLIT_KEY))
                .expect("split")
                .visible;
            let std_w = strata_components::columns::width::drawn(
                strata_components::columns::width::STANDARD,
                strata_components::columns::width::scale(&host.app().look),
            );
            let reserved = strata_components::preview_drawer::columns_reserved_width(
                &strata_components::preview_drawer::DrawerRules::STRATA,
                std_w,
                None,
            );
            let area = split[2] - reserved - held;
            let tree = host.tree();
            let b = &find(&tree, &|n| {
                n["description"] == "Columns view" && n["name"] == root
            })[0]["bounds"];
            #[expect(clippy::cast_possible_truncation, reason = "window points")]
            let edge = (
                (b[0].as_f64().unwrap() + b[2].as_f64().unwrap() - 3.0) as f32,
                (b[1].as_f64().unwrap() + b[3].as_f64().unwrap() / 2.0) as f32,
            );
            for _ in 0..2 {
                host.runtime().pointer_move(edge.0, edge.1);
                host.runtime().pointer_down(edge.0, edge.1);
                host.turn();
                host.runtime().pointer_up(edge.0, edge.1);
                host.turn();
            }
            assert!(host.run_until(PATIENCE, |_| read_toml("browser_column_width").is_some()));
            #[expect(clippy::cast_possible_truncation, reason = "whole points")]
            let want = area.round() as i64;
            assert_eq!(
                read_toml("browser_column_width"),
                Some(toml::Value::Integer(want))
            );
        },
    );
}
