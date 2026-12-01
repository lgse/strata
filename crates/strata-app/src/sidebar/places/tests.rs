// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use gio::prelude::SettingsExt;
use glib::UserDirectory;
use strata_components::sidebar::{ItemId, RowIcon};
use strata_core::model::{FolderColor, FolderColorValue, Location};
use strata_desktop::settings::Preferences;
use strata_kit::icons::IconName;

use super::{Environment, Navigation, RecentTrackingWatch, listed, pin_id, resolve_place_order};
use crate::slots::color_of;

fn order(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn a_saved_order_keeps_its_places_and_gains_the_missing_ones_after_their_neighbours() {
    let cases: [(&[&str], &[&str]); 3] = [
        // An order saved before Music existed gains it after Downloads.
        (
            &[
                "home",
                "trash",
                "network",
                "recent",
                "desktop",
                "documents",
                "downloads",
                "pictures",
                "videos",
            ],
            &[
                "home",
                "trash",
                "network",
                "recent",
                "desktop",
                "documents",
                "downloads",
                "music",
                "pictures",
                "videos",
            ],
        ),
        // A moved place stays moved; unknown and repeated ids are dropped.
        (
            &["trash", "home", "trash", "gone", "network"],
            &[
                "trash",
                "home",
                "network",
                "recent",
                "desktop",
                "documents",
                "downloads",
                "music",
                "pictures",
                "videos",
            ],
        ),
        // A place with no earlier neighbour saved goes first.
        (
            &["videos"],
            &[
                "home",
                "trash",
                "network",
                "recent",
                "desktop",
                "documents",
                "downloads",
                "music",
                "pictures",
                "videos",
            ],
        ),
    ];
    for (saved, expected) in cases {
        assert_eq!(resolve_place_order(&order(saved)), expected, "{saved:?}");
    }
}

/// A home at `/home/user`, with Documents and a Desktop that is the home folder.
fn environment(recent: bool) -> Environment {
    fn special(directory: UserDirectory) -> Option<PathBuf> {
        match directory {
            UserDirectory::Desktop => Some(PathBuf::from("/home/user")),
            UserDirectory::Documents => Some(PathBuf::from("/home/user/Documents")),
            _ => None,
        }
    }
    Environment {
        home: PathBuf::from("/home/user"),
        special,
        recent,
        local_only: false,
    }
}

fn list(
    settings: &Preferences,
    pins: &[(Location, String)],
    environment: &Environment,
) -> super::Listed {
    crate::startup::install_key_library().expect("key library");
    listed(settings, pins, environment)
}

fn place_ids(settings: &Preferences, environment: &Environment) -> Vec<String> {
    list(settings, &[], environment)
        .places
        .iter()
        .map(|place| place.id.clone())
        .collect()
}

#[test]
fn places_show_as_the_settings_and_the_users_folders_allow() {
    let settings = Preferences::default();
    assert_eq!(
        place_ids(&settings, &environment(false)),
        ["home", "trash", "network", "documents"],
        "no Recent without its backend, no Desktop that is the home folder, no folder unset"
    );
    assert_eq!(
        place_ids(&settings, &environment(true)),
        ["home", "trash", "network", "recent", "documents"]
    );
    let hidden = Preferences {
        sidebar_show_trash: false,
        sidebar_show_documents: false,
        sidebar_show_recent: false,
        sidebar_order: order(&["network", "home"]),
        ..Preferences::default()
    };
    assert_eq!(place_ids(&hidden, &environment(true)), ["network", "home"]);
}

#[test]
fn every_row_opens_its_location_the_way_gtk_does() {
    let listed = list(&Preferences::default(), &[], &environment(true));
    let rows: Vec<(&str, String, Navigation)> = listed
        .rows
        .iter()
        .map(|row| (row.item.id(), row.location.display_path(), row.navigation))
        .collect();
    let home = Location::local("/home/user").display_path();
    let documents = Location::local("/home/user/Documents").display_path();
    let network = Location::uri("network:///").display_path();
    let trash = Location::uri("trash:///").display_path();
    let recent = Location::uri("recent:///").display_path();
    assert_eq!(
        rows,
        [
            ("home", home, Navigation::Validate),
            ("trash", trash, Navigation::Direct),
            ("network", network, Navigation::Validate),
            ("recent", recent, Navigation::Direct),
            ("documents", documents, Navigation::Direct),
        ]
    );
    let described: Vec<Option<&str>> = listed
        .places
        .iter()
        .map(|place| place.description.as_deref())
        .collect();
    assert_eq!(described[1], Some("trash:///"));
    assert_eq!(described[3], Some("recent:///"));
}

#[test]
fn pins_leave_out_the_standard_folders_and_take_drops_only_when_local() {
    let pins = [
        (Location::local("/home/user"), "Home again".to_owned()),
        (Location::local("/srv/work"), "Work".to_owned()),
        (Location::uri("sftp://host/share"), "Share".to_owned()),
        (Location::local("/home/user/Documents"), "Docs".to_owned()),
    ];
    let listed = list(&Preferences::default(), &pins, &environment(false));
    let work_loc = Location::local("/srv/work");
    let share_loc = Location::uri("sftp://host/share");
    let work_id = pin_id(&work_loc);
    let share_id = pin_id(&share_loc);
    let shown: Vec<(&str, &str, bool)> = listed
        .pins
        .iter()
        .map(|pin| (pin.id.as_str(), pin.label.as_str(), pin.accepts_drops))
        .collect();
    assert_eq!(
        shown,
        [
            (work_id.as_str(), "Work", true),
            (share_id.as_str(), "Share", false),
        ]
    );
    let work = listed
        .rows
        .iter()
        .find(|row| row.item == ItemId::Pin(work_id.clone()))
        .expect("the pin's row");
    assert_eq!(work.location, Location::local(Path::new("/srv/work")));
    assert_eq!(work.navigation, Navigation::Validate);
    assert_eq!(
        listed.pins[0].description.as_deref(),
        Some(Location::local("/srv/work").display_path().as_str())
    );
}

#[test]
fn pin_ids_are_stable_across_reorders_and_disambiguate_duplicates() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let docs = Location::local("/srv/documents");
    let archive = Location::local("/srv/archive");
    let remote = Location::uri("sftp://user:secret@host/share");
    let non_utf8_a = Location::local(Path::new(OsStr::from_bytes(b"/srv/pin-\xff")));
    let non_utf8_b = Location::local(Path::new(OsStr::from_bytes(b"/srv/pin-\xfe")));

    let before = list(
        &Preferences::default(),
        &[
            (docs.clone(), "documents".to_owned()),
            (archive.clone(), "archive".to_owned()),
        ],
        &environment(false),
    );
    let after = list(
        &Preferences::default(),
        &[
            (Location::local("/home/user"), "Home".to_owned()),
            (archive.clone(), "archive".to_owned()),
            (remote.clone(), "Share".to_owned()),
            (docs.clone(), "documents".to_owned()),
        ],
        &environment(false),
    );
    assert_eq!(
        after.pins[0].id, before.pins[1].id,
        "moving archive earlier must preserve its pin ID"
    );
    assert_eq!(
        after.pins[2].id, before.pins[0].id,
        "displacing documents later must preserve its pin ID"
    );
    assert_ne!(
        pin_id(&non_utf8_a),
        pin_id(&non_utf8_b),
        "distinct non-UTF-8 paths must produce distinct pin IDs"
    );
    assert!(
        !after.pins[1].id.contains("secret")
            && after.pins[1].id.bytes().all(|b| b.is_ascii_hexdigit()),
        "URI pin IDs must stay compact hex without leaking credentials: {:?}",
        after.pins[1].id
    );

    let duplicated = list(
        &Preferences::default(),
        &[
            (archive.clone(), "archive".to_owned()),
            (archive.clone(), "archive copy".to_owned()),
            (archive, "archive third".to_owned()),
        ],
        &environment(false),
    );
    let ids: Vec<&str> = duplicated.pins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert_ne!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
    assert_ne!(ids[1], ids[2]);
}

#[test]
fn places_and_local_pins_resolve_saved_tints_and_glyphs_while_uri_rows_stay_plain() {
    let mut settings = Preferences::default();
    let red = FolderColorValue::Preset(FolderColor::Red);
    let custom = FolderColorValue::Custom("#34d399".to_owned());
    settings.set_item_colors(&[PathBuf::from("/home/user")], Some(&red));
    settings.set_item_icon(Path::new("/home/user"), Some("strata-terminal"));
    settings.set_item_icon(Path::new("/home/user/Documents"), Some("emoji:📚"));
    settings.set_item_colors(&[PathBuf::from("/srv/work")], Some(&custom));
    settings.set_item_icon(Path::new("/srv/work"), Some("emoji:🚀"));
    settings
        .custom_icons
        .insert("trash:///".to_owned(), "strata-key".to_owned());

    let pins = [
        (Location::local("/srv/work"), "Work".to_owned()),
        (Location::uri("sftp://host/share"), "Share".to_owned()),
    ];
    let listed = list(&settings, &pins, &environment(true));

    let home = listed.places.iter().find(|p| p.id == "home").unwrap();
    assert_eq!(home.tint, color_of(&red));
    assert_eq!(home.icon, RowIcon::Catalog("strata-terminal".to_owned()));

    let docs = listed.places.iter().find(|p| p.id == "documents").unwrap();
    assert_eq!(docs.tint, None);
    assert_eq!(docs.icon, RowIcon::Emoji("📚".to_owned()));

    for (id, expected) in [
        ("trash", IconName::Trash),
        ("network", IconName::Network),
        ("recent", IconName::Recent),
    ] {
        let row = listed.places.iter().find(|p| p.id == id).unwrap();
        assert_eq!(row.tint, None, "{id}");
        assert_eq!(row.icon, RowIcon::Name(expected), "{id}");
    }

    assert_eq!(listed.pins[0].tint, color_of(&custom));
    assert_eq!(listed.pins[0].icon, RowIcon::Emoji("🚀".to_owned()));
    assert_eq!(listed.pins[1].tint, None);
    assert_eq!(listed.pins[1].icon, RowIcon::Name(IconName::Folder));
}

#[test]
fn places_and_visible_pins_carry_go_chord_keycaps_in_display_order() {
    let mut pins = vec![(Location::local("/home/user"), "Dup Home".to_owned())];
    for i in 1..=10 {
        pins.push((Location::local(format!("/srv/pin-{i}")), format!("Pin {i}")));
    }
    let env = Environment {
        home: PathBuf::from("/home/user"),
        special: |dir| match dir {
            UserDirectory::Desktop => Some(PathBuf::from("/home/user/Desktop")),
            UserDirectory::Documents => Some(PathBuf::from("/home/user/Documents")),
            UserDirectory::Downloads => Some(PathBuf::from("/home/user/Downloads")),
            _ => None,
        },
        recent: true,
        local_only: false,
    };
    let listed = list(&Preferences::default(), &pins, &env);
    let place_caps: Vec<(&str, Option<&str>)> = listed
        .places
        .iter()
        .map(|p| (p.id.as_str(), p.keycap.as_deref()))
        .collect();
    assert_eq!(
        place_caps,
        [
            ("home", Some("h")),
            ("trash", Some("t")),
            ("network", Some("n")),
            ("recent", Some("r")),
            ("desktop", None),
            ("documents", Some("k")),
            ("downloads", Some("d")),
        ]
    );
    let pin_caps: Vec<Option<&str>> = listed.pins.iter().map(|p| p.keycap.as_deref()).collect();
    assert_eq!(
        pin_caps,
        [
            Some("1"),
            Some("2"),
            Some("3"),
            Some("4"),
            Some("5"),
            Some("6"),
            Some("7"),
            Some("8"),
            Some("9"),
            None,
        ]
    );
}

fn compiled_schema_source(xml: &str) -> (tempfile::TempDir, gio::SettingsSchemaSource) {
    let dir = tempfile::tempdir().expect("temp schema dir");
    std::fs::write(dir.path().join("test.gschema.xml"), xml).expect("write schema xml");
    let status = std::process::Command::new("glib-compile-schemas")
        .arg(dir.path())
        .status()
        .expect("run glib-compile-schemas");
    assert!(status.success(), "glib-compile-schemas succeeded");
    let source = gio::SettingsSchemaSource::from_directory(dir.path(), None, false)
        .expect("load compiled schema source");
    (dir, source)
}

#[test]
fn recent_tracking_watch_handles_missing_schema_key_reads_and_disconnects_on_drop() {
    use std::{cell::Cell, rc::Rc};

    // Missing schema source returns None cleanly without panicking.
    assert!(RecentTrackingWatch::start_in(None, None, || {}).is_none());

    // Schema present without the remember-recent-files key returns None cleanly.
    let (_empty_dir, empty_source) = compiled_schema_source(
        r#"<schemalist>
             <schema id="org.gnome.desktop.privacy" path="/org/gnome/desktop/privacy/">
               <key name="unrelated-key" type="b"><default>false</default></key>
             </schema>
           </schemalist>"#,
    );
    let backend = gio::memory_settings_backend_new();
    assert!(RecentTrackingWatch::start_in(Some(&empty_source), Some(&backend), || {}).is_none());

    // Schema with remember-recent-files tracks live updates and stops firing after Drop.
    let (_privacy_dir, privacy_source) = compiled_schema_source(
        r#"<schemalist>
             <schema id="org.gnome.desktop.privacy" path="/org/gnome/desktop/privacy/">
               <key name="remember-recent-files" type="b"><default>true</default></key>
             </schema>
           </schemalist>"#,
    );
    let memory = gio::memory_settings_backend_new();
    let schema = privacy_source
        .lookup("org.gnome.desktop.privacy", true)
        .expect("privacy schema");
    let writer = gio::Settings::new_full(&schema, Some(&memory), None);
    let notifications = Rc::new(Cell::new(0usize));
    let seen = Rc::clone(&notifications);
    let watch = RecentTrackingWatch::start_in(Some(&privacy_source), Some(&memory), move || {
        seen.set(seen.get() + 1);
    })
    .expect("privacy watch started");

    assert!(watch.is_enabled());
    writer
        .set_boolean("remember-recent-files", false)
        .expect("disable remember-recent-files");
    assert!(!watch.is_enabled());
    assert_eq!(notifications.get(), 1);

    drop(watch);
    writer
        .set_boolean("remember-recent-files", true)
        .expect("re-enable remember-recent-files after drop");
    assert_eq!(
        notifications.get(),
        1,
        "dropping RecentTrackingWatch must disconnect its signal handler"
    );
}

#[test]
fn toggling_remember_recent_files_live_hides_and_restores_recent_in_sidebar() {
    use crate::test_support::{PATIENCE, hosted};

    hosted(
        "sidebar::places::tests",
        "toggling_remember_recent_files_live_hides_and_restores_recent_in_sidebar",
        |mut host| {
            let (_privacy_dir, privacy_source) = compiled_schema_source(
                r#"<schemalist>
                     <schema id="org.gnome.desktop.privacy" path="/org/gnome/desktop/privacy/">
                       <key name="remember-recent-files" type="b"><default>true</default></key>
                     </schema>
                   </schemalist>"#,
            );
            let memory = gio::memory_settings_backend_new();
            let schema = privacy_source
                .lookup("org.gnome.desktop.privacy", true)
                .expect("privacy schema");
            let writer = gio::Settings::new_full(&schema, Some(&memory), None);

            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.is_started()),
                "sidebar starts"
            );
            let has_recent = |h: &crate::host::offscreen::Offscreen| {
                h.app()
                    .sidebar
                    .listed
                    .places
                    .iter()
                    .any(|place| place.id == "recent")
            };

            host.runtime().update(|app, _| {
                app.sidebar
                    .watch_recent_tracking_in(&privacy_source, &memory, true);
                crate::sidebar::relist_if_started(app);
            });
            while host.turn() {}
            assert!(
                has_recent(&host),
                "Recent place is shown while tracking and backend are enabled"
            );

            // Disabling remember-recent-files fires the live watcher and hides Recent.
            writer
                .set_boolean("remember-recent-files", false)
                .expect("disable remember-recent-files");
            assert!(
                host.run_until(PATIENCE, |h| !has_recent(h)),
                "disabling remember-recent-files hides Recent live"
            );

            // Re-enabling remember-recent-files fires the live watcher and restores Recent.
            writer
                .set_boolean("remember-recent-files", true)
                .expect("re-enable remember-recent-files");
            assert!(
                host.run_until(PATIENCE, |h| has_recent(h)),
                "re-enabling remember-recent-files restores Recent live"
            );
        },
    );
}
