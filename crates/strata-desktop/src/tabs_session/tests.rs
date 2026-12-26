// SPDX-License-Identifier: MIT

use std::fs;

use super::*;
use crate::{model::Location, test_support::in_own_process};

#[test]
fn round_trip_filtering_active_adjustment_and_rejection() {
    let dir = tempfile::tempdir().expect("ok");
    let path = dir.path().join("tabs.toml");
    let (first, second, gone) = (
        dir.path().join("first"),
        dir.path().join("second"),
        dir.path().join("gone"),
    );
    fs::create_dir_all(&first).expect("ok");
    fs::create_dir_all(&second).expect("ok");
    let write_stored = |version, active, tabs: &[(&str, &str)]| {
        let s = StoredSession {
            version,
            active,
            tabs: tabs.iter().map(|&(k, v)| StoredTab::from(k, v)).collect(),
        };
        fs::write(&path, toml::to_string(&s).expect("ok")).expect("ok");
    };

    fs::write(
        &path,
        session_contents(
            &[
                Location::local(&gone),
                Location::local(&first),
                Location::local("relative/path"),
            ],
            99,
        )
        .expect("ok"),
    )
    .expect("ok");
    let r = load_from(&path).expect("ok");
    assert_eq!(
        (r.tabs, r.active),
        (vec![Location::local(&gone), Location::local(&first)], 1)
    );

    let smb = Location::uri("smb://server/share");
    fs::write(
        &path,
        session_contents(
            &[
                Location::uri("smb://user:secret@server/share"),
                Location::uri("trash:///deleted"),
                smb.clone(),
            ],
            2,
        )
        .expect("ok"),
    )
    .expect("ok");
    let raw = fs::read_to_string(&path).expect("ok");
    assert!(!raw.contains("secret") && !raw.contains("deleted"));
    let r = load_from(&path).expect("ok");
    assert_eq!((r.tabs, r.active), (vec![smb], 0));

    write_stored(
        SESSION_VERSION,
        3,
        &[
            (KIND_URI, "trash:///"),
            (KIND_URI, "recent:///"),
            (KIND_URI, "smb://fileserver/share"),
            (KIND_URI, "smb://user@fileserver/share"),
            (KIND_URI, "smb://DOMAIN;alice@fileserver/share"),
            (KIND_URI, "smb://user:secret@fileserver/share"),
            (KIND_URI, "smb://DOMAIN;alice:secret@fileserver/share"),
            (KIND_URI, "trash:///some-deleted-file"),
            (KIND_URI, "recent:///some-recent-file"),
            (KIND_URI, "gphoto2://camera"),
            (KIND_URI, "admin:///run/media/user/drive/backups"),
            (KIND_URI, "https://example.com/share"),
            ("bookmark", "whatever"),
        ],
    );
    let r = load_from(&path).expect("ok");
    assert_eq!(
        (r.tabs, r.active),
        (
            vec![
                Location::uri("trash:///"),
                Location::uri("recent:///"),
                Location::uri("smb://fileserver/share"),
                Location::uri("smb://user@fileserver/share"),
                Location::uri("smb://DOMAIN;alice@fileserver/share"),
            ],
            3
        )
    );

    let (f_s, s_s) = (
        first.to_string_lossy().into_owned(),
        second.to_string_lossy().into_owned(),
    );
    write_stored(
        SESSION_VERSION,
        2,
        &[
            (KIND_PATH, "definitely/not/here"),
            (KIND_PATH, &f_s),
            (KIND_PATH, &s_s),
        ],
    );
    let r = load_from(&path).expect("ok");
    assert_eq!(r.tabs[r.active], Location::local(&second));

    assert!(load_from(&dir.path().join("absent.toml")).is_none());
    fs::write(&path, "active = [not a number]").expect("ok");
    assert!(load_from(&path).is_none());
    for (ver, tabs) in [
        (SESSION_VERSION + 1, &[(KIND_URI, "trash:///")][..]),
        (SESSION_VERSION, &[(KIND_PATH, "definitely/not/here")][..]),
        (SESSION_VERSION, &[][..]),
    ] {
        write_stored(ver, 0, tabs);
        assert!(load_from(&path).is_none());
    }
}

#[test]
fn tabs_on_a_private_volume_stay_out_of_the_saved_session_while_the_switch_is_on() {
    in_own_process(
        "tabs_session::tests::tabs_on_a_private_volume_stay_out_of_the_saved_session_while_the_switch_is_on",
        || {
            let dir = tempfile::tempdir().expect("ok");
            let volume = tempfile::tempdir().expect("ok");
            let _declared = private_volumes::declare_for_test(volume.path());
            let path = dir.path().join("tabs.toml");
            let saved = |tabs: &[Location], active| {
                fs::write(&path, session_contents(tabs, active).expect("ok")).expect("ok");
                let raw = fs::read_to_string(&path).expect("ok");
                let restored = load_from(&path).map(|r| (r.tabs, r.active));
                (restored, raw.contains(&*volume.path().to_string_lossy()))
            };
            let (a, b) = (
                Location::local(dir.path().join("a")),
                Location::local(dir.path().join("b")),
            );
            let (x, y) = (
                Location::local(volume.path().join("x")),
                Location::local(volume.path().join("y")),
            );

            let cases = [
                (
                    vec![x.clone(), a.clone(), y.clone(), b.clone()],
                    3,
                    Some((vec![a.clone(), b.clone()], 1)),
                ),
                (
                    vec![a.clone(), x.clone(), b.clone()],
                    1,
                    Some((vec![a.clone(), b.clone()], 0)),
                ),
                (vec![x.clone(), a.clone()], 0, Some((vec![a.clone()], 0))),
                (vec![x.clone(), y.clone()], 1, None),
            ];
            for (tabs, active, expected) in cases {
                assert_eq!(saved(&tabs, active), (expected, false), "{tabs:?} {active}");
            }

            private_volumes::set_enabled(false);
            assert_eq!(
                saved(&[x.clone(), a.clone()], 0),
                (Some((vec![x, a], 0)), true)
            );
        },
    );
}
