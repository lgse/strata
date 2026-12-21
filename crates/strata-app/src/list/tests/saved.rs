// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_components::list_table::{
    ColumnId, ColumnLayout, ColumnWidths, LayoutChange, LayoutWhy,
};
use strata_desktop::settings::{ListColumnId, Preferences};

use super::{LIST, MODULE, mixed};
use crate::{
    host::offscreen::Offscreen,
    list::columns,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, in_own_process,
        view::{idle, open, wheel},
    },
};

fn cfg_path() -> std::path::PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

fn settle_virtual(host: &mut Offscreen) {
    host.step_virtual(0.3);
    idle(host);
}

fn saved_text() -> String {
    std::fs::read_to_string(cfg_path()).expect("settings")
}

#[test]
fn list_columns_persistence_optional_round_trip_and_reset() {
    in_own_process(
        &format!("{MODULE}::saved::list_columns_persistence_optional_round_trip_and_reset"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let id = ColumnId::new;
            std::fs::create_dir_all(cfg_path().parent().expect("dir")).expect("mkdir");
            std::fs::write(
                cfg_path(),
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n",
            )
            .expect("settings");

            // 1) Untouched window writes nothing; layout/width edits persist and round-trip.
            let mut host = Offscreen::new(ui, startup::load_settings());
            let before = saved_text();
            let folder = mixed();
            open(&mut host, LIST, folder.path());
            settle_virtual(&mut host);
            host.runtime().set_viewport((640.0, 360.0), 1.0);
            settle_virtual(&mut host);
            wheel(&mut host, -60.0, 3);
            host.run_until(Duration::from_millis(300), |_| false);
            assert_eq!(saved_text(), before);

            let defaults = [
                "name",
                "mode",
                "size",
                "type",
                "modified",
                "duration",
                "dimensions",
                "created",
            ]
            .map(id);
            let layout = ColumnLayout::normalize(
                &defaults,
                Some(&id("name")),
                ["size", "name", "type"],
                ["mode", "name", "dimensions", "created"],
            );
            let widths = ColumnWidths::new()
                .with(&id("size"), 120.4)
                .with(&id("duration"), 130.2)
                .with(&id("name"), 240.0);
            host.runtime().update(|a, _| {
                columns::keep_layout(
                    a,
                    LayoutChange {
                        layout,
                        why: LayoutWhy::Reorder,
                    },
                );
                columns::keep_widths(a, widths);
            });
            assert!(host.run_until(PATIENCE, |_| {
                let t = saved_text();
                t.contains("list_hidden_columns")
                    && t.contains("list_shown_columns")
                    && t.contains("size = 120")
            }));
            let read: Preferences = toml::from_str(&saved_text()).expect("prefs");
            assert_eq!(
                (columns::layout(&read), columns::widths(&read)),
                (
                    host.app().list.layout.clone(),
                    host.app().list.widths.clone()
                )
            );
            assert_eq!(
                (&read.list_hidden_columns[..], &read.list_shown_columns[..]),
                (&[ListColumnId::Mode][..], &[ListColumnId::Duration][..])
            );
            assert!(
                !host.app().list.layout.is_visible(&id("mode"))
                    && host.app().list.layout.is_visible(&id("duration"))
                    && !host.app().list.layout.is_visible(&id("dimensions"))
            );
            assert_eq!(
                (
                    host.app().list.widths.get(&id("size")),
                    host.app().list.widths.get(&id("duration"))
                ),
                (Some(120.0), Some(130.0))
            );
            drop(host);

            // 2) Saved optional columns load intact and Reset clears opt-ins & hidden lists.
            std::fs::write(
                cfg_path(),
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n\
                 list_column_order = [\"name\", \"duration\", \"mode\", \"size\", \"type\", \"created\", \"modified\", \"dimensions\"]\n\
                 list_hidden_columns = [\"mode\"]\n\
                 list_shown_columns = [\"duration\", \"created\"]\n\
                 [browser_list_columns]\n\
                 mode = 90\nsize = 100\ntype = 120\nmodified = 150\nduration = 130\ncreated = 140\ndimensions = 125\n",
            )
            .expect("settings");
            let mut host = Offscreen::new(ui, startup::load_settings());
            open(&mut host, LIST, folder.path());
            let l = &host.app().list;
            assert!(
                l.layout.is_visible(&id("duration"))
                    && l.layout.is_visible(&id("created"))
                    && !l.layout.is_visible(&id("dimensions"))
                    && !l.layout.is_visible(&id("mode"))
                    && l.widths.get(&id("duration")) == Some(130.0)
                    && l.widths.get(&id("created")) == Some(140.0)
                    && l.widths.get(&id("dimensions")) == Some(125.0)
            );
            host.runtime().update(|a, _| {
                let layout = ColumnLayout::new(a.list.layout.order().iter().cloned());
                columns::keep_layout(
                    a,
                    LayoutChange {
                        layout,
                        why: LayoutWhy::Reset,
                    },
                );
            });
            assert!(host.run_until(PATIENCE, |_| {
                let t = saved_text();
                !t.contains("list_hidden_columns")
                    && !t.contains("list_shown_columns")
                    && !t.contains("list_column_order")
            }));
            let l = &host.app().list;
            assert!(
                l.layout.is_visible(&id("mode"))
                    && !l.layout.is_visible(&id("duration"))
                    && !l.layout.is_visible(&id("dimensions"))
                    && !l.layout.is_visible(&id("created"))
            );
        },
    );
}
