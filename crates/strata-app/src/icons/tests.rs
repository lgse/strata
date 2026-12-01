// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use crate::{
    icons,
    listing::Load,
    test_support::{
        PATIENCE,
        view::{Shape, browser_holds, hosted_in, idle, open, press, wheel},
    },
};

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

#[test]
fn f5_preserves_grid_scroll_selection_and_focus() {
    hosted_in(
        "icons::tests",
        "icons",
        "f5_preserves_grid_scroll_selection_and_focus",
        |mut host| {
            let folder = tempfile::tempdir().expect("tall");
            for i in 1..=140 {
                std::fs::write(folder.path().join(format!("entry-{i:03}.txt")), "x").expect("w");
            }
            open(&mut host, ICONS, folder.path());
            press(&mut host, Key::Home, Mods::default());
            wheel(&mut host, -40.0, 5);
            let mid = host.app().icons.single.pane.collection().scroll_offset();
            assert!(mid >= 100.0);

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                let p = &h.app().icons.single.pane;
                h.app().rows_copied() > copied
                    && p.load() == Some(&Load::Listed)
                    && p.source().len() == 140
            }));
            idle(&mut host);
            let mut foc = None;
            host.runtime()
                .update(|_, tx| foc = tx.focused().map(str::to_owned));
            assert!(
                (host.app().icons.single.pane.collection().scroll_offset() - mid).abs() < 1.0
                    && browser_holds(&host)
                        == (vec!["entry-001.txt".into()], Some("entry-001.txt".into()))
                    && foc.as_deref() == Some(icons::VIEW)
            );
        },
    );
}
