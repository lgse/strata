// SPDX-License-Identifier: MIT

use std::path::Path;

use super::report_keymap_conflicts;
use crate::{
    keys::{
        Binding, Key, Map, Xkb,
        bindings::{COPY, REFRESH, RENAME, TERMINAL},
        conflicts::{self, Policy, Severity},
        install,
    },
    settings::{KeymapOverrides, resolve_keymap},
};

#[test]
fn edits_resolve_conflicts_and_log_through_xkb() {
    crate::test_support::in_own_process(
        "settings::keymap_edits::tests::edits_resolve_conflicts_and_log_through_xkb",
        || {
            assert!(install(&Xkb, conflicts::never_fires));

            let mut ov: KeymapOverrides =
                toml::from_str("[default]\nfuture_cmd = [\"<Control>q\"]\n").expect("ok");
            ov.set_bindings(
                Map::Default,
                RENAME,
                vec![
                    Binding::ctrl(Key::E),
                    Binding::ctrl(Key::e),
                    Binding::plain(Key::F2),
                ],
            );
            ov.set_bindings(Map::Default, REFRESH, Vec::new());
            ov.set_bindings(Map::Tenxer, RENAME, vec![Binding::shift(Key::r)]);

            let resolved = resolve_keymap(&ov, None);
            assert_eq!(
                resolved.bindings(Map::Default, RENAME),
                [Binding::ctrl(Key::e), Binding::plain(Key::F2)]
            );
            assert_eq!(resolved.bindings(Map::Default, REFRESH), []);
            assert_eq!(
                resolved.bindings(Map::Tenxer, RENAME),
                [Binding::shift(Key::r)]
            );

            ov.set_bindings(Map::Default, RENAME, RENAME.defaults(Map::Default).to_vec());
            assert!(!ov.default.contains_key(RENAME.id()));
            ov.reset_binding(Map::Tenxer, RENAME);
            assert!(ov.tenxer.is_empty());
            ov.reset_map(Map::Default);
            assert!(
                !ov.default.contains_key(REFRESH.id()) && ov.default.contains_key("future_cmd")
            );

            let mut cov = KeymapOverrides::default();
            cov.set_bindings(
                Map::Default,
                RENAME,
                vec![Binding::plain(Key::F2), Binding::ctrl(Key::c)],
            );
            let keymap = resolve_keymap(&cov, None);
            let policy = Policy {
                type_to_search: true,
            };
            assert!(
                conflicts::check(&keymap, Map::Default, RENAME, Binding::ctrl(Key::c), policy)
                    .iter()
                    .any(|f| f.severity == Severity::Error
                        && f.kind == conflicts::Kind::Duplicate(COPY))
            );
            assert!(
                TERMINAL.defaults(Map::Default) == [Binding::ctrl_alt(Key::t)]
                    && TERMINAL.defaults(Map::Tenxer).is_empty()
            );
            assert!(
                conflicts::check(
                    &keymap,
                    Map::Tenxer,
                    TERMINAL,
                    Binding::ctrl_alt(Key::t),
                    policy
                )
                .iter()
                .any(|f| f.severity == Severity::Error && f.kind == conflicts::Kind::NoPath)
            );

            let logged = strata_test_support::capture_logs(|| {
                report_keymap_conflicts(&keymap, Path::new("/settings/settings.toml"), policy)
            });
            let line = strata_test_support::captured_event(
                &logged,
                "keymap entry has a key that never fires there or stops another key working",
            );
            assert!(
                line.contains("/settings/settings.toml")
                    && line.contains("rename")
                    && line.contains("<Control>c"),
                "{line}"
            );
        },
    );
}
