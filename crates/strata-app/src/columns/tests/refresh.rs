// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::{hosted, idle, open};
use crate::{
    host::offscreen::Offscreen,
    listing::Load,
    test_support::{
        PATIENCE,
        view::{browser_holds, press, wheel},
    },
};

fn tall_folder(count: usize) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("tall folder");
    for index in 1..=count {
        std::fs::write(folder.path().join(format!("entry-{index:02}.txt")), "x")
            .expect("entry file");
    }
    folder
}

fn root_scroll(host: &mut Offscreen) -> f32 {
    host.app_mut()
        .columns
        .leading_marquee_parts()
        .map_or(0.0, |(_, collection, _)| collection.scroll_offset())
}

#[test]
fn f5_preserves_mid_scroll_offset_in_columns() {
    hosted(
        "refresh::f5_preserves_mid_scroll_offset_in_columns",
        |mut host| {
            let folder = tall_folder(70);
            open(&mut host, folder.path());

            press(&mut host, Key::Home, Mods::default());
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-01.txt".to_owned()],
                    Some("entry-01.txt".to_owned())
                )
            );

            wheel(&mut host, -40.0, 5);
            let before = root_scroll(&mut host);
            assert!(
                before >= 100.0,
                "expected Columns mid-scroll >= 100.0 before F5, got {before}"
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            let reloaded = host.run_until(PATIENCE, |host| {
                host.app().rows_copied() > copied
                    && host.app().columns.load(0) == Some(&Load::Listed)
                    && host.app().columns.rows_shown(0) == 70
            });
            assert!(reloaded, "Columns F5 reload finished");
            idle(&mut host);

            let after = root_scroll(&mut host);
            assert!(
                (after - before).abs() < 1.0,
                "Columns F5 must preserve mid-scroll offset ({before} -> {after})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-01.txt".to_owned()],
                    Some("entry-01.txt".to_owned())
                )
            );
        },
    );
}
