// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use crate::{
    host::offscreen::Offscreen,
    icons,
    listing::Load,
    test_support::{
        PATIENCE,
        view::{Shape, browser_holds, field, hosted_in, idle, open, press, wheel},
    },
};

const MODULE: &str = "icons::tests";

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn tall_folder(count: usize) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("tall folder");
    for index in 1..=count {
        std::fs::write(folder.path().join(format!("entry-{index:03}.txt")), "x")
            .expect("entry file");
    }
    folder
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn scroll_offset(host: &Offscreen) -> f32 {
    host.app().icons.single.pane.collection().scroll_offset()
}

fn wait_reload(host: &mut Offscreen, copied_before: u64, expected_len: usize) {
    let reloaded = host.run_until(PATIENCE, |host| {
        let pane = &host.app().icons.single.pane;
        host.app().rows_copied() > copied_before
            && pane.load() == Some(&Load::Listed)
            && pane.source().len() == expected_len
    });
    assert!(
        reloaded,
        "Icons F5 reload finished with {expected_len} entries"
    );
    idle(host);
}

#[test]
fn f5_preserves_mid_scroll_and_end_scroll_offsets() {
    hosted_in(
        MODULE,
        "icons",
        "f5_preserves_mid_scroll_and_end_scroll_offsets",
        |mut host| {
            let folder = tall_folder(140);
            open(&mut host, ICONS, folder.path());

            press(&mut host, Key::Home, Mods::default());
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-001.txt".to_owned()],
                    Some("entry-001.txt".to_owned())
                ),
                "entry-001.txt selected before wheel scroll"
            );

            wheel(&mut host, -40.0, 5);
            let before = scroll_offset(&host);
            assert!(
                before >= 100.0,
                "expected mid-scroll offset >= 100.0 before F5, got {before}"
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 140);

            let after = scroll_offset(&host);
            assert!(
                (after - before).abs() < 1.0,
                "Icons F5 must preserve mid-scroll offset ({before} -> {after})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-001.txt".to_owned()],
                    Some("entry-001.txt".to_owned())
                ),
                "selection and cursor stay on entry-001.txt after F5"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(icons::VIEW),
                "keyboard focus stays on the grid after F5"
            );

            // End scrolls to the bottom; F5 must preserve the bottom offset and keyboard mode.
            press(&mut host, Key::End, Mods::default());
            let bottom = scroll_offset(&host);
            assert!(
                bottom > before,
                "End scrolled past mid-scroll offset ({before} -> {bottom})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-140.txt".to_owned()],
                    Some("entry-140.txt".to_owned())
                )
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 140);

            let after_end = scroll_offset(&host);
            assert!(
                (after_end - bottom).abs() < 1.0,
                "Icons End -> F5 must preserve bottom scroll offset ({bottom} -> {after_end})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-140.txt".to_owned()],
                    Some("entry-140.txt".to_owned())
                )
            );
            assert!(
                host.app().icons.single.pane.collection().keyboard_mode(),
                "Icons End -> F5 keeps keyboard cursor mode"
            );
        },
    );
}

#[test]
fn f5_with_ctrl_f_focused_preserves_scroll_offset_and_filter_focus() {
    hosted_in(
        MODULE,
        "icons",
        "f5_with_ctrl_f_focused_preserves_scroll_offset_and_filter_focus",
        |mut host| {
            let folder = tall_folder(140);
            open(&mut host, ICONS, folder.path());

            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            let filter_focused = host.run_until(PATIENCE, |host| {
                field(host).is_some_and(|(_, focused)| focused)
            });
            assert!(filter_focused, "Ctrl+F focused the pane filter field");
            let filter_key = focused_key(&mut host);
            assert!(
                filter_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("filter-")),
                "expected filter field focus, got {filter_key:?}"
            );

            wheel(&mut host, -40.0, 5);
            let before = scroll_offset(&host);
            assert!(before >= 100.0, "scrolled with Ctrl+F focused: {before}");

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 140);

            let after = scroll_offset(&host);
            assert!(
                (after - before).abs() < 1.0,
                "Icons F5 with Ctrl+F focused must preserve scroll offset ({before} -> {after})"
            );
            assert_eq!(
                focused_key(&mut host),
                filter_key,
                "Icons F5 must preserve focus on the Ctrl+F filter field"
            );
        },
    );
}
