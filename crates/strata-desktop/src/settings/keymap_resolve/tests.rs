// SPDX-License-Identifier: MIT

use std::path::Path;

use super::resolve_keymap;
use crate::{
    keys::{
        Binding, Command, Key, Map, Xkb,
        bindings::{COPY, MOVE_TO_TRASH, RENAME},
        install,
    },
    settings::KeymapOverrides,
};

fn every_binding_fires(_: Map, _: Command, _: Binding, _: bool) -> bool {
    false
}

const SAVED: &str = r#"
[default]
rename = ["<Control>e", "F2"]
move_to_trash = []
copy = ["<Control><Frobnicate>c"]
go.home = ["<Alt>Home"]
no_such_command = ["<Control>q"]
select_all = "<Control>a"
cut = ["X"]

[tenxer]
rename = ["<Shift>r"]
"#;

#[test]
fn resolve_and_log_invalid_entries_through_xkb() {
    crate::test_support::in_own_process(
        "settings::keymap_resolve::tests::resolve_and_log_invalid_entries_through_xkb",
        || {
            assert!(install(&Xkb, every_binding_fires));
            let saved: KeymapOverrides = toml::from_str(SAVED).expect("keymap overrides");

            let silent = strata_test_support::capture_logs(|| {
                let keymap = resolve_keymap(&saved, None);
                assert_eq!(
                    keymap.bindings(Map::Default, RENAME),
                    [Binding::ctrl(Key::e), Binding::plain(Key::F2)]
                );
                assert_eq!(
                    keymap.bindings(Map::Tenxer, RENAME),
                    [Binding::shift(Key::r)]
                );
                assert_eq!(keymap.bindings(Map::Default, MOVE_TO_TRASH), []);
                assert_eq!(
                    keymap.bindings(Map::Default, COPY),
                    COPY.defaults(Map::Default)
                );
                assert!(!keymap.overrides(Map::Tenxer, MOVE_TO_TRASH));
            });
            assert_eq!(silent, "");

            let logged = strata_test_support::capture_logs(|| {
                resolve_keymap(&saved, Some(Path::new("/settings/settings.toml")));
            });
            let warnings = [
                "keymap entry has an accelerator Strata cannot read",
                "keymap entry is a table",
                "keymap entry names no command",
                "keymap entry is not a list of accelerators",
                "keymap accelerator names an uppercase letter without <Shift>",
            ];
            for warning in warnings {
                let line = strata_test_support::captured_event(&logged, warning);
                assert!(line.contains("/settings/settings.toml"), "{line}");
            }
            assert_eq!(logged.lines().count(), warnings.len(), "{logged}");
        },
    );
}
