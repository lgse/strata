// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{MODULE, act, focus_listing, listed, press, wait_location};
use crate::{
    host::offscreen::Offscreen,
    test_support::{hosted, hosted_after},
};

const CTRL: Mods = Mods {
    ctrl: true,
    cmd: true,
    shift: false,
    alt: false,
    logo: false,
};

const CTRL_SHIFT: Mods = Mods {
    ctrl: true,
    cmd: true,
    shift: true,
    alt: false,
    logo: false,
};

const ALT: Mods = Mods {
    ctrl: false,
    cmd: false,
    shift: false,
    alt: true,
    logo: false,
};

const ALT_SHIFT: Mods = Mods {
    ctrl: false,
    cmd: false,
    shift: true,
    alt: true,
    logo: false,
};

fn write_settings(contents: &str) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
    std::fs::write(file, contents).expect("settings");
}

fn open_root_and_sub(host: &mut Offscreen) -> (tempfile::TempDir, Location, Location) {
    let folder = listed(host);
    let root = Location::local(folder.path());
    let sub = Location::local(folder.path().join("documents"));
    host.app().browser().navigate(sub.clone());
    wait_location(host, &sub, "navigated into documents");
    focus_listing(host);
    (folder, root, sub)
}

#[test]
fn rebound_navigation_jumps_respect_shift_and_allow_shifted_commands() {
    hosted_after(
        MODULE,
        "nav_jumps::rebound_navigation_jumps_respect_shift_and_allow_shifted_commands",
        || {
            write_settings(concat!(
                "[keymap.default]\n",
                "parent_folder = [\"<Control>e\"]\n",
                "history_back = [\"<Control>g\"]\n",
                "history_forward = [\"<Control>j\"]\n",
                "home_folder = [\"<Control>o\"]\n",
                "settings = [\"<Control><Shift>e\"]\n",
            ));
        },
        |mut host| {
            let (_folder, root, sub) = open_root_and_sub(&mut host);
            let home = Location::local(crate::launch::home_directory());

            // Ctrl+Shift+E must not fire parent_folder; it reaches settings bound to Ctrl+Shift+E.
            press(&mut host, Key::Command('e'), CTRL_SHIFT);
            assert!(
                host.app().settings_dialog.is_open(),
                "Ctrl+Shift+E should run settings bound to <Control><Shift>e"
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub.clone()),
                "Ctrl+Shift+E must not trigger rebound parent_folder"
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());

            // Exact Ctrl+E fires parent_folder.
            press(&mut host, Key::Command('e'), CTRL);
            wait_location(&mut host, &root, "Ctrl+E navigates to parent folder");

            // Navigate back into sub so history_back / history_forward / home_folder can be exercised.
            host.app().browser().navigate(sub.clone());
            wait_location(&mut host, &sub, "navigated back into documents");
            focus_listing(&mut host);

            press(&mut host, Key::Command('g'), CTRL_SHIFT);
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub.clone()),
                "Ctrl+Shift+G must not trigger rebound history_back"
            );
            press(&mut host, Key::Command('g'), CTRL);
            wait_location(&mut host, &root, "Ctrl+G navigates back to root");

            press(&mut host, Key::Command('j'), CTRL_SHIFT);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root.clone()),
                "Ctrl+Shift+J must not trigger rebound history_forward"
            );
            press(&mut host, Key::Command('j'), CTRL);
            wait_location(&mut host, &sub, "Ctrl+J navigates forward to sub");

            press(&mut host, Key::Command('o'), CTRL_SHIFT);
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub),
                "Ctrl+Shift+O must not trigger rebound home_folder"
            );
            press(&mut host, Key::Command('o'), CTRL);
            wait_location(&mut host, &home, "Ctrl+O navigates to home folder");
        },
    );
}

#[test]
fn custom_chord_alongside_default_keeps_shift_tolerance_only_on_default() {
    hosted_after(
        MODULE,
        "nav_jumps::custom_chord_alongside_default_keeps_shift_tolerance_only_on_default",
        || {
            write_settings(concat!(
                "[keymap.default]\n",
                "parent_folder = [\"<Alt>Up\", \"<Control>e\"]\n",
                "history_back = [\"<Alt>Left\", \"<Control>g\"]\n",
                "settings = [\"<Control><Shift>e\"]\n",
            ));
        },
        |mut host| {
            let (_folder, root, sub) = open_root_and_sub(&mut host);

            // The added custom chord requires exact modifiers.
            press(&mut host, Key::Command('e'), CTRL_SHIFT);
            assert!(
                host.app().settings_dialog.is_open(),
                "Ctrl+Shift+E should reach settings when parent_folder adds <Control>e"
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub.clone()),
                "Ctrl+Shift+E must not trigger custom <Control>e on parent_folder"
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());

            press(&mut host, Key::Command('e'), CTRL);
            wait_location(&mut host, &root, "Ctrl+E navigates to parent folder");

            // Added <Control>g on history_back also requires exact modifiers, while shipped
            // default <Alt>Left still tolerates Shift.
            host.app().browser().navigate(sub.clone());
            wait_location(&mut host, &sub, "re-entered documents");
            focus_listing(&mut host);

            press(&mut host, Key::Command('g'), CTRL_SHIFT);
            assert_eq!(
                host.app().browser().active_location(),
                Some(sub.clone()),
                "Ctrl+Shift+G must not trigger custom <Control>g on history_back"
            );
            press(&mut host, Key::Left, ALT_SHIFT);
            wait_location(
                &mut host,
                &root,
                "Alt+Shift+Left still triggers shipped default Alt+Left",
            );

            // Away from the listing's Shift+Up selection extension, shipped default Alt+Up
            // still tolerates Shift while custom Ctrl+E does not.
            host.app().browser().navigate(sub.clone());
            wait_location(&mut host, &sub, "re-entered documents for Alt+Shift+Up");
            act(&mut host, |_, tx| tx.focus("header-sidebar-toggle", true));

            press(&mut host, Key::Up, ALT_SHIFT);
            wait_location(
                &mut host,
                &root,
                "Alt+Shift+Up still triggers shipped default Alt+Up from chrome",
            );
        },
    );
}

#[test]
fn default_navigation_jumps_continue_to_tolerate_shift() {
    hosted(
        MODULE,
        "nav_jumps::default_navigation_jumps_continue_to_tolerate_shift",
        |mut host| {
            let (_folder, root, sub) = open_root_and_sub(&mut host);
            let home = Location::local(crate::launch::home_directory());

            press(&mut host, Key::Left, ALT_SHIFT);
            wait_location(&mut host, &root, "Alt+Shift+Left navigates back");

            press(&mut host, Key::Right, ALT_SHIFT);
            wait_location(&mut host, &sub, "Alt+Shift+Right navigates forward");

            press(&mut host, Key::Up, ALT);
            wait_location(&mut host, &root, "Alt+Up navigates to parent");

            host.app().browser().navigate(sub.clone());
            wait_location(&mut host, &sub, "re-entered sub");

            // Outside the listing's Shift+Up extend-selection binding, Alt+Shift+Up also works.
            act(&mut host, |_, tx| tx.focus("header-sidebar-toggle", true));
            press(&mut host, Key::Up, ALT_SHIFT);
            wait_location(
                &mut host,
                &root,
                "Alt+Shift+Up navigates to parent from chrome",
            );

            focus_listing(&mut host);
            press(&mut host, Key::Home, ALT_SHIFT);
            wait_location(&mut host, &home, "Alt+Shift+Home navigates to home");
        },
    );
}
