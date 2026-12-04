// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::{MODULE, focus_listing, listed, press};
use crate::{
    host::offscreen::Offscreen,
    startup::{UiThread, load_settings},
    test_support::{PATIENCE, in_own_process},
};

fn selected(host: &Offscreen) -> Vec<String> {
    let b = host.app().browser();
    let d = b.active_depth().unwrap_or_default();
    let pos = b.selected_positions(d);
    b.with_column_entries(d, |es| {
        pos.iter()
            .filter_map(|p| es.get(*p))
            .map(|e| e.display_name.clone())
            .collect()
    })
    .unwrap_or_default()
}

#[test]
fn views_keep_the_shift_anchor_across_a_refresh() {
    in_own_process(
        &format!("{MODULE}::refresh_anchor::views_keep_the_shift_anchor_across_a_refresh"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let config = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };

            for (mode, next, prev) in [
                ("columns", Key::Down, Key::Up),
                ("icons", Key::Right, Key::Left),
                ("list", Key::Down, Key::Up),
            ] {
                std::fs::write(&config, format!("browser_mode = \"{mode}\"\n")).unwrap();
                let mut host = Offscreen::new(ui, load_settings());
                let _folder = listed(&mut host);
                focus_listing(&mut host);

                press(&mut host, Key::Home, Mods::default());
                press(&mut host, next.clone(), Mods::default());
                press(&mut host, prev, shift);
                assert_eq!(selected(&host), ["archive", "documents"], "{mode}");

                let copied = host.app().rows_copied();
                press(&mut host, Key::Function(5), Mods::default());
                assert!(host.run_until(PATIENCE, |h| h.app().rows_copied() > copied));
                while host.turn() {}

                press(&mut host, next, shift);
                assert_eq!(selected(&host), ["documents"], "{mode}");
            }
        },
    );
}
