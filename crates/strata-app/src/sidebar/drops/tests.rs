// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Mods;
use strata_components::{
    contract::dnd::{DropActions, DropData, DropItem, DropOffer, Dropped, URI_LIST, file_uri},
    sidebar::{Gap, PinVerdict, Section},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::{
    ForeignPinCache, PinHover, known_pin_folders, pin_drop, pin_hover, valid_pin_locations,
};
use crate::{
    dnd,
    host::offscreen::Offscreen,
    sidebar::tests::{bm_file, home, new_chooser, pin_line, seed_pins, wait_key},
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, hosted_after, in_own_process},
};

const MODULE: &str = "sidebar::drops::tests";

fn foreign_drop(uris: &[String], serial: u64) -> Dropped {
    let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY)
        .serial(serial)
        .uris(uris.to_vec());
    let data = DropData::new(vec![DropItem::new(
        URI_LIST,
        dnd::adapter::encode_uri_list(uris),
    )]);
    Dropped::new(offer, data, Mods::default())
}
fn local_drop() -> Dropped {
    Dropped::new(
        DropOffer::new(vec![URI_LIST.into()], DropActions::COPY).local(true),
        DropData::default(),
        Mods::default(),
    )
}
fn dir_entry(name: &str, location: Location) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        display_name: name.into(),
        native_name: name.into(),
        kind: EntryKind::Directory,
        is_hidden: false,
        listable: MetadataValue::Known(true),
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        size: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
    }
}
fn hover_pins(host: &mut Offscreen, serial: u64, uris: Option<Vec<String>>) {
    host.runtime().update(move |a, tx| {
        pin_hover(
            a,
            PinHover {
                serial,
                uris,
                local: false,
            },
            tx,
        )
    });
}
fn drop_pins(host: &mut Offscreen, index: usize, dropped: Dropped) {
    drop_under(host, (Section::Pinned, index), dropped);
}
fn drop_under(host: &mut Offscreen, (section, index): (Section, usize), dropped: Dropped) {
    let gap = Gap {
        section,
        index,
        before: index.checked_sub(1).map(|i| i.to_string()),
        after: None,
    };
    host.runtime()
        .update(move |a, tx| pin_drop(a, gap, dropped, tx));
}

#[test]
fn chooser_and_browser_pin_drops_enforce_local_only_boundary() {
    for (loc, br, ch) in [
        (Location::local("/home/user/folder"), true, true),
        (Location::uri("sftp://host/share"), true, false),
        (Location::uri("admin:///etc"), true, false),
        (Location::uri("trash:///folder"), false, false),
        (Location::uri("HTTPS://example.com/folder"), false, false),
    ] {
        assert_eq!(
            (
                dnd::can_pin_location(&loc, false),
                dnd::can_pin_location(&loc, true)
            ),
            (br, ch)
        );
    }
    let mixed = vec![
        "file:///home/user/folder".into(),
        "sftp://host/share".into(),
    ];
    assert!(
        valid_pin_locations(&mixed, true).is_none() && valid_pin_locations(&mixed, false).is_some()
    );

    in_own_process(
        &format!("{MODULE}::chooser_and_browser_pin_drops_enforce_local_only_boundary"),
        &[],
        || {
            for d in ["work", "notes", "local-dir", "peeked", "superseded"] {
                std::fs::create_dir_all(home().join(d)).unwrap();
            }
            seed_pins(&pin_line(&home().join("work"), "Work"));
            let folder = fixture();
            let mut host = new_chooser(
                UiThread::claim().unwrap(),
                startup::load_settings(),
                folder.path(),
                (1200.0, 800.0),
                Box::new(|_| {}),
            );
            wait_key(
                &mut host,
                &crate::sidebar::pin_key(&Location::local(home().join("work"))),
            );

            let orig = std::fs::read_to_string(bm_file()).unwrap();
            let peek_uri = file_uri(&home().join("peeked"));

            // Two-phase external remote & mixed drags refuse without probing or writing bookmarks.
            for (serial, uris) in [
                (10, vec!["sftp://host/share".into()]),
                (11, vec![peek_uri.clone(), "smb://host/share".into()]),
            ] {
                hover_pins(&mut host, serial, None);
                assert_eq!(
                    (
                        host.app().sidebar.state.pin_check.foreign,
                        &host.app().sidebar.foreign_pins
                    ),
                    (Some((serial, PinVerdict::Checking)), &ForeignPinCache::Idle)
                );
                hover_pins(&mut host, serial, Some(uris.clone()));
                assert_eq!(
                    (
                        host.app().sidebar.state.pin_check.foreign,
                        &host.app().sidebar.foreign_pins
                    ),
                    (
                        Some((serial, PinVerdict::Refused)),
                        &ForeignPinCache::Ready(serial, None)
                    )
                );
                drop_pins(&mut host, 1, foreign_drop(&uris, serial));
                host.run_until(Duration::from_millis(30), |_| false);
                assert_eq!(std::fs::read_to_string(bm_file()).unwrap(), orig);
            }
            // Defense-in-depth on stale cache.
            host.runtime().update(|a, _| {
                a.sidebar.foreign_pins = ForeignPinCache::Ready(
                    40,
                    Some(vec![(Location::uri("sftp://host/share"), "s".into())]),
                )
            });
            assert_eq!(
                known_pin_folders(host.app(), &foreign_drop(&["sftp://host/share".into()], 40)),
                Some(None)
            );

            // Internal remote/mixed drags refuse; local internal drag pins.
            let local_e = dir_entry("local-dir", Location::local(home().join("local-dir")));
            let remote_e = dir_entry("share", Location::uri("sftp://host/share"));
            for es in [vec![remote_e.clone()], vec![local_e.clone(), remote_e]] {
                host.runtime()
                    .update(move |a, _| dnd::install_entries_drag_for_test(a, &es));
                assert!(
                    host.app().sidebar.state.pin_check.local == PinVerdict::Refused
                        && dnd::local_pin_folders(host.app()).is_none()
                );
                drop_pins(&mut host, 1, local_drop());
                host.run_until(Duration::from_millis(30), |_| false);
                assert_eq!(std::fs::read_to_string(bm_file()).unwrap(), orig);
            }
            host.runtime()
                .update(move |a, _| dnd::install_entries_drag_for_test(a, &[local_e]));
            assert_eq!(
                host.app().sidebar.state.pin_check.local,
                PinVerdict::Folders
            );
            drop_pins(&mut host, 1, local_drop());
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(bm_file()).is_ok_and(|s| s.contains("/local-dir "))
            }));

            // Two-phase local hover + drop, uncached direct drop, and superseded probe race.
            hover_pins(&mut host, 70, Some(vec![peek_uri.clone()]));
            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.state.pin_check.foreign
                    == Some((70, PinVerdict::Folders)))
            );
            drop_pins(&mut host, 1, foreign_drop(&[peek_uri], 70));
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(bm_file()).is_ok_and(|s| s.contains("/peeked "))
            }));

            drop_pins(
                &mut host,
                2,
                foreign_drop(&[file_uri(&home().join("notes"))], 71),
            );
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(bm_file()).is_ok_and(|s| s.contains("/notes "))
            }));

            hover_pins(
                &mut host,
                80,
                Some(vec![file_uri(&home().join("superseded"))]),
            );
            hover_pins(&mut host, 81, Some(vec!["sftp://host/share".into()]));
            host.run_until(Duration::from_millis(120), |_| false);
            assert_eq!(
                host.app().sidebar.state.pin_check.foreign,
                Some((81, PinVerdict::Refused))
            );
        },
    );
}

#[test]
fn browser_mode_still_allows_remote_folders_to_probe_and_pin() {
    hosted_after(
        MODULE,
        "browser_mode_still_allows_remote_folders_to_probe_and_pin",
        || {
            std::fs::create_dir_all(home().join("work")).unwrap();
            seed_pins(&pin_line(&home().join("work"), "Work"));
        },
        |mut host| {
            wait_key(
                &mut host,
                &crate::sidebar::pin_key(&Location::local(home().join("work"))),
            );
            hover_pins(&mut host, 20, Some(vec!["sftp://host/share".into()]));
            assert_eq!(
                (
                    host.app().sidebar.state.pin_check.foreign,
                    &host.app().sidebar.foreign_pins
                ),
                (
                    Some((20, PinVerdict::Checking)),
                    &ForeignPinCache::Probing(20)
                )
            );
            let remote = dir_entry("share", Location::uri("sftp://host/share"));
            host.runtime()
                .update(move |a, _| dnd::install_entries_drag_for_test(a, &[remote]));
            assert_eq!(
                host.app().sidebar.state.pin_check.local,
                PinVerdict::Folders
            );
            drop_pins(&mut host, 1, local_drop());
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(bm_file())
                    .is_ok_and(|s| s.contains("sftp://host/share share"))
            }));
        },
    );
}

#[test]
fn a_folder_dropped_under_a_saved_section_is_pinned_there() {
    hosted_after(
        MODULE,
        "a_folder_dropped_under_a_saved_section_is_pinned_there",
        || {
            for d in ["work", "notes", "fresh"] {
                std::fs::create_dir_all(home().join(d)).unwrap();
            }
            seed_pins(&format!(
                "{}{}",
                pin_line(&home().join("work"), "Work"),
                pin_line(&home().join("notes"), "Notes")
            ));
            let settings = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
            let saved = format!(
                "[[sidebar_sections]]\nid = 3\nname = \"Projects\"\npins = [\"{}\"]\n",
                file_uri(&home().join("work"))
            );
            std::fs::write(settings, saved).unwrap();
        },
        |mut host| {
            let pin = |name: &str| Location::local(home().join(name));
            let shown = |host: &Offscreen| crate::sidebar::visible_pins(host.app());
            // The saved section lists its pin from the start, after PINNED's.
            wait_key(&mut host, "sidebar-heading-custom-3");
            assert_eq!(shown(&host), [pin("notes"), pin("work")]);

            // A new folder dropped at the section's top is pinned there.
            let fresh = foreign_drop(&[file_uri(&home().join("fresh"))], 5);
            drop_under(&mut host, (Section::Custom(3), 0), fresh);
            assert!(
                host.run_until(PATIENCE, |h| shown(h)
                    == [pin("notes"), pin("fresh"), pin("work")]),
                "{:?}",
                shown(&host)
            );

            // A folder pinned already moves under the section, leaving PINNED empty.
            let notes = foreign_drop(&[file_uri(&home().join("notes"))], 6);
            drop_under(&mut host, (Section::Custom(3), 2), notes);
            assert!(
                host.run_until(PATIENCE, |h| shown(h)
                    == [pin("fresh"), pin("work"), pin("notes")]),
                "{:?}",
                shown(&host)
            );
        },
    );
}
