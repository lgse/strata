// SPDX-License-Identifier: MIT

use strata_desktop::{
    keys::{
        self, Backend, Context, Key, KeyPress, KeyPressParts, Keys, Map, Modifiers, Typed,
        bindings::COPY, conflicts, label_in_map, rewrite,
    },
    services::{Channel, InstallSource},
    settings::Preferences,
};

use super::UiThread;
use crate::test_support::{hosted, in_own_process};

struct Foreign;

impl Backend for Foreign {
    fn key_name(&self, _: Key) -> Option<String> {
        None
    }
    fn key_from_name(&self, _: &str) -> Option<Key> {
        None
    }
    fn key_to_unicode(&self, _: Key) -> Option<char> {
        None
    }
    fn key_from_unicode(&self, _: char) -> Key {
        Key::VoidSymbol
    }
    fn key_to_lower(&self, key: Key) -> Key {
        key
    }
    fn key_to_upper(&self, key: Key) -> Key {
        key
    }
    fn accelerator_parse(&self, _: &str) -> Option<(Key, Modifiers)> {
        None
    }
    fn accelerator_name(&self, _: Key, _: Modifiers) -> String {
        String::new()
    }
}

fn check_window(_: crate::host::offscreen::Offscreen) {
    let press = KeyPress::from_parts(KeyPressParts {
        key: Key::c,
        modifiers: Modifiers::CONTROL_MASK,
        held: Modifiers::CONTROL_MASK,
        typed: Typed::Character('c'),
        digit: None,
        fallback: false,
    });
    assert!(rewrite(press, Context { typing: false }).is(COPY));
    assert_eq!(
        label_in_map("en", &Keys::One(COPY.shown()), Map::Default),
        "Ctrl+C"
    );
    assert_eq!(
        Key::from_name("AudioPlay").unwrap().name().as_deref(),
        Some("AudioPlay")
    );
    assert_eq!(Key::from_char('ψ').name().as_deref(), Some("Greek_psi"));
    assert_eq!(Key::Cyrillic_ES.to_lower(), Key::Cyrillic_es);
    assert_eq!(Key::from_name("guillemetleft"), None);

    // UiThread::claim already initialized InstallSource::detect.
    assert!(
        std::panic::catch_unwind(|| InstallSource::seed_for_test("manager = \"pacman\"\n"))
            .is_err()
    );
    let _ = Preferences::default().release_channel();
}

#[test]
fn window_matches_labels_and_resolves_vendor_keys_and_warms_install_source() {
    hosted(
        "startup::tests",
        "window_matches_labels_and_resolves_vendor_keys_and_warms_install_source",
        check_window,
    );
}

#[test]
fn the_ui_thread_is_not_claimed_over_another_key_library() {
    in_own_process(
        "startup::tests::the_ui_thread_is_not_claimed_over_another_key_library",
        &[],
        || {
            assert!(keys::install(&Foreign, conflicts::never_fires));
            assert!(UiThread::claim().err().unwrap().contains("key library"));
        },
    );
}

#[test]
fn claiming_the_ui_thread_keeps_a_preseeded_install_source() {
    in_own_process(
        "startup::tests::claiming_the_ui_thread_keeps_a_preseeded_install_source",
        &[],
        || {
            InstallSource::seed_for_test("manager = \"pacman\"\nchannel = \"nightly\"\n");
            let _ui = UiThread::claim().unwrap();
            assert_eq!(Preferences::default().release_channel(), Channel::Nightly);
        },
    );
}
