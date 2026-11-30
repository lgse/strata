// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rune::Mods;
use strata_components::{
    contract::dnd::{DropActions, DropData, DropItem, DropOffer, Dropped, URI_LIST, file_uri},
    sidebar::{Gap, PinVerdict},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::adapters::bookmarks;

use super::{PinHover, known_pin_folders, pin_drop, pin_hover, valid_pin_locations};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    dnd,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted_after, in_own_process,
        view::{all, idle},
    },
};

const MODULE: &str = "sidebar::drops::tests";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("the test's home"))
}

fn bookmarks_file() -> PathBuf {
    bookmarks::pinned_places_path()
}

fn seed_pin(path: &Path, name: &str) {
    std::fs::create_dir_all(path).expect("pinned folder");
    let file = bookmarks_file();
    std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("bookmarks dir");
    std::fs::write(file, format!("file://{} {name}\n", path.display())).expect("bookmarks file");
}

fn wait_for_key(host: &mut Offscreen, key: &str) {
    let reached = host.run_until(PATIENCE, |host| {
        !all(&host.tree(), &|node| node["key"] == key).is_empty()
    });
    assert!(reached, "waited for sidebar element {key}");
}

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

fn pin_gap(index: usize) -> Gap {
    Gap {
        index,
        before: index.checked_sub(1).map(|i| i.to_string()),
        after: None,
    }
}

fn directory_entry(name: &str, location: Location) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        display_name: name.to_owned(),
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

fn run_chooser(name: &str, prepare: impl FnOnce(), body: impl FnOnce(Offscreen)) {
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let config_file = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
        std::fs::write(
            config_file,
            "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n",
        )
        .expect("settings");
        prepare();
        let settings = startup::load_settings();
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let initial = folder.path().to_path_buf();
        let request = ChooserRequest {
            token: "sidebar-drops-chooser-test".into(),
            title: "Choose".into(),
            accept_label: "Accept".into(),
            modal: true,
            parent: None,
            parent_size_hint: None,
            initial_directory: initial.clone(),
            kind: ChooserKind::Open {
                multiple: false,
                directory: false,
            },
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        };
        let app = App::new_chooser(
            &ui,
            settings,
            (
                request,
                ChooserFileSource::new(None),
                None,
                Box::new(|_| {}),
            ),
        );
        let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
        host.app().open(Location::local(&initial));
        let listed = host.run_until(PATIENCE, |host| {
            host.app().browser().column_entry_counts(0).is_some()
        });
        assert!(listed, "initial chooser listing");
        idle(&mut host);
        body(host);
    });
}

#[test]
fn pin_location_filter_enforces_local_only_boundary_and_rejects_mixed_remote_selections() {
    for (location, browser, chooser) in [
        (Location::local("/home/user/folder"), true, true),
        (Location::uri("sftp://host/share"), true, false),
        (Location::uri("smb://host/share"), true, false),
        (Location::uri("admin:///etc"), true, false),
        (Location::uri("trash:///folder"), false, false),
        (Location::uri("recent:///"), false, false),
        (Location::uri("http://example.com/"), false, false),
        (Location::uri("HTTPS://example.com/folder"), false, false),
    ] {
        assert_eq!(
            dnd::can_pin_location(&location, false),
            browser,
            "browser mode: {location:?}"
        );
        assert_eq!(
            dnd::can_pin_location(&location, true),
            chooser,
            "chooser mode: {location:?}"
        );
    }

    let local = "file:///home/user/folder".to_owned();
    let sftp = "sftp://host/share".to_owned();
    let smb = "smb://host/share".to_owned();
    let admin = "admin:///etc".to_owned();

    assert!(valid_pin_locations(std::slice::from_ref(&local), true).is_some());
    assert!(valid_pin_locations(std::slice::from_ref(&local), false).is_some());

    for remote in [&sftp, &smb, &admin] {
        assert!(
            valid_pin_locations(std::slice::from_ref(remote), true).is_none(),
            "chooser must reject remote URI {remote} before probing"
        );
        assert!(
            valid_pin_locations(std::slice::from_ref(remote), false).is_some(),
            "browser mode must allow remote URI {remote} to probe"
        );
    }

    let mixed = vec![local, sftp];
    assert!(
        valid_pin_locations(&mixed, true).is_none(),
        "chooser must reject mixed local+remote drop without partial pinning"
    );
    assert!(
        valid_pin_locations(&mixed, false).is_some(),
        "browser mode must allow mixed local+remote drop to probe"
    );
}

#[test]
fn chooser_external_remote_and_mixed_drags_refuse_pin_gaps_without_probing_while_local_folders_pin()
{
    run_chooser(
        "chooser_external_remote_and_mixed_drags_refuse_pin_gaps_without_probing_while_local_folders_pin",
        || {
            seed_pin(&home().join("work"), "Work");
            std::fs::create_dir_all(home().join("projects")).expect("local folder to pin");
            std::fs::create_dir_all(home().join("notes")).expect("second local folder to pin");
        },
        |mut host| {
            assert!(host.app().browser().is_chooser_mode());
            wait_for_key(&mut host, "sidebar-pin-0");
            let original_bookmarks =
                std::fs::read_to_string(bookmarks_file()).expect("seeded bookmarks");

            let local_dir = home().join("projects");
            let local_uri = file_uri(&local_dir);
            let refused_cases = [
                ("sftp", 10, vec!["sftp://host/share".to_owned()]),
                ("smb", 11, vec!["smb://host/share".to_owned()]),
                ("admin", 12, vec!["admin:///etc".to_owned()]),
                (
                    "mixed local+remote",
                    13,
                    vec![local_uri.clone(), "sftp://host/share".to_owned()],
                ),
            ];

            for (label, serial, uris) in refused_cases {
                let hover_uris = uris.clone();
                host.runtime().update(move |app, tx| {
                    pin_hover(
                        app,
                        PinHover {
                            serial,
                            uris: Some(hover_uris),
                            local: false,
                        },
                        tx,
                    );
                });
                // Check synchronously before pumping GLib: an async probe would be Checking with no cache.
                assert_eq!(
                    host.app().sidebar.state.pin_check.foreign,
                    Some((serial, PinVerdict::Refused)),
                    "chooser must refuse external {label} drag immediately (never Checking)"
                );
                assert_eq!(
                    host.app().sidebar.foreign_pins,
                    Some((serial, None)),
                    "chooser must record refused {label} cache without spawning folder_names"
                );
                assert!(
                    !host
                        .app()
                        .sidebar
                        .state
                        .pin_check
                        .shows(PinVerdict::Refused),
                    "refused {label} drag must not open a PINNED gap"
                );

                // Both a cached drop (same serial) and an uncached direct drop (validate_and_pin) write nothing.
                for drop_serial in [serial, serial + 100] {
                    let dropped = foreign_drop(&uris, drop_serial);
                    host.runtime().update(move |app, tx| {
                        pin_drop(app, pin_gap(1), dropped, tx);
                    });
                    host.run_until(Duration::from_millis(80), |_| false);
                    assert_eq!(
                        std::fs::read_to_string(bookmarks_file()).expect("bookmarks readable"),
                        original_bookmarks,
                        "chooser must not write bookmarks for refused {label} drop (serial={drop_serial})"
                    );
                }
            }

            // Defense-in-depth: known_pin_folders refuses a cached remote folder in chooser mode.
            let stale_serial = 40;
            host.runtime().update(move |app, _| {
                app.sidebar.foreign_pins = Some((
                    stale_serial,
                    Some(vec![(
                        Location::uri("sftp://host/share"),
                        "share".to_owned(),
                    )]),
                ));
            });
            let stale_drop = foreign_drop(&["sftp://host/share".to_owned()], stale_serial);
            assert_eq!(known_pin_folders(host.app(), &stale_drop), Some(None));

            // A local folder still validates on hover and pins cleanly on drop in chooser mode.
            let local_serial = 50;
            let hover_local = vec![local_uri.clone()];
            host.runtime().update(move |app, tx| {
                pin_hover(
                    app,
                    PinHover {
                        serial: local_serial,
                        uris: Some(hover_local),
                        local: false,
                    },
                    tx,
                );
            });
            assert_eq!(
                host.app().sidebar.state.pin_check.foreign,
                Some((local_serial, PinVerdict::Checking)),
                "local folder hover in chooser mode starts folder_names probe"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().sidebar.state.pin_check.foreign
                        == Some((local_serial, PinVerdict::Folders))
                }),
                "local folder hover in chooser mode settles to PinVerdict::Folders"
            );
            let dropped = foreign_drop(std::slice::from_ref(&local_uri), local_serial);
            host.runtime().update(move |app, tx| {
                pin_drop(app, pin_gap(1), dropped, tx);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    std::fs::read_to_string(bookmarks_file())
                        .is_ok_and(|saved| saved.contains("/projects "))
                }),
                "local folder drag-to-pin must write bookmark in chooser mode"
            );

            // An uncached local folder drop (validate_and_pin) also pins cleanly in chooser mode.
            let notes_uri = file_uri(&home().join("notes"));
            let direct_local = foreign_drop(std::slice::from_ref(&notes_uri), 51);
            host.runtime().update(move |app, tx| {
                pin_drop(app, pin_gap(2), direct_local, tx);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    std::fs::read_to_string(bookmarks_file())
                        .is_ok_and(|saved| saved.contains("/notes "))
                }),
                "direct local folder drop must validate and write bookmark in chooser mode"
            );
        },
    );
}

#[test]
fn chooser_internal_drag_rejects_remote_and_mixed_folders_while_accepting_local_folders() {
    run_chooser(
        "chooser_internal_drag_rejects_remote_and_mixed_folders_while_accepting_local_folders",
        || {
            seed_pin(&home().join("work"), "Work");
            std::fs::create_dir_all(home().join("local-dir")).expect("local dir");
        },
        |mut host| {
            assert!(host.app().browser().is_chooser_mode());
            wait_for_key(&mut host, "sidebar-pin-0");
            let original_bookmarks =
                std::fs::read_to_string(bookmarks_file()).expect("seeded bookmarks");

            let local_dir = home().join("local-dir");
            let local_entry = directory_entry("local-dir", Location::local(&local_dir));
            let remote_entry = directory_entry("share", Location::uri("sftp://host/share"));

            for (label, entries) in [
                ("remote folder", vec![remote_entry.clone()]),
                (
                    "mixed local+remote folders",
                    vec![local_entry.clone(), remote_entry],
                ),
            ] {
                host.runtime().update(move |app, _| {
                    dnd::install_entries_drag_for_test(app, &entries);
                });
                assert_eq!(
                    host.app().sidebar.state.pin_check.local,
                    PinVerdict::Refused,
                    "chooser internal drag of {label} must set PinVerdict::Refused"
                );
                assert!(
                    dnd::local_pin_folders(host.app()).is_none(),
                    "chooser internal drag of {label} must not expose local_pin_folders"
                );
                let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY).local(true);
                let dropped = Dropped::new(offer, DropData::default(), Mods::default());
                host.runtime().update(move |app, tx| {
                    pin_drop(app, pin_gap(1), dropped, tx);
                });
                host.run_until(Duration::from_millis(80), |_| false);
                assert_eq!(
                    std::fs::read_to_string(bookmarks_file()).expect("bookmarks readable"),
                    original_bookmarks,
                    "chooser internal drag of {label} must not write bookmarks"
                );
            }

            // Internal drag of a local folder in chooser mode is accepted and pins cleanly.
            let local_only_entries = vec![local_entry];
            host.runtime().update(move |app, _| {
                dnd::install_entries_drag_for_test(app, &local_only_entries);
            });
            assert_eq!(
                host.app().sidebar.state.pin_check.local,
                PinVerdict::Folders,
                "chooser internal drag of local folder must set PinVerdict::Folders"
            );
            assert!(dnd::local_pin_folders(host.app()).is_some());
            let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY).local(true);
            let dropped = Dropped::new(offer, DropData::default(), Mods::default());
            host.runtime().update(move |app, tx| {
                pin_drop(app, pin_gap(1), dropped, tx);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    std::fs::read_to_string(bookmarks_file())
                        .is_ok_and(|saved| saved.contains("/local-dir "))
                }),
                "chooser internal drag of local folder must pin on drop"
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
            seed_pin(&home().join("work"), "Work");
        },
        |mut host| {
            assert!(!host.app().browser().is_chooser_mode());
            wait_for_key(&mut host, "sidebar-pin-0");

            for (serial, uri) in [(20, "sftp://host/share"), (21, "smb://host/share")] {
                let uris = vec![uri.to_owned()];
                host.runtime().update(move |app, tx| {
                    pin_hover(
                        app,
                        PinHover {
                            serial,
                            uris: Some(uris),
                            local: false,
                        },
                        tx,
                    );
                });
                assert_eq!(
                    host.app().sidebar.state.pin_check.foreign,
                    Some((serial, PinVerdict::Checking)),
                    "browser mode must let external {uri} drag proceed to folder_names probe"
                );
                assert_eq!(
                    host.app().sidebar.foreign_pins,
                    None,
                    "browser mode must not pre-refuse external {uri} drag"
                );
            }

            let remote_entry = directory_entry("share", Location::uri("sftp://host/share"));
            host.runtime().update(move |app, _| {
                dnd::install_entries_drag_for_test(app, &[remote_entry]);
            });
            assert_eq!(
                host.app().sidebar.state.pin_check.local,
                PinVerdict::Folders,
                "browser mode internal drag of remote folder must set PinVerdict::Folders"
            );
            assert_eq!(
                dnd::local_pin_folders(host.app()),
                Some([(Location::uri("sftp://host/share"), "share".to_owned())].as_slice())
            );
            let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY).local(true);
            let dropped = Dropped::new(offer, DropData::default(), Mods::default());
            host.runtime().update(move |app, tx| {
                pin_drop(app, pin_gap(1), dropped, tx);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    std::fs::read_to_string(bookmarks_file())
                        .is_ok_and(|saved| saved.contains("sftp://host/share share"))
                }),
                "browser mode must still pin remote folders on drop"
            );
        },
    );
}
