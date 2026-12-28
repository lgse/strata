// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
};

use gio::prelude::SettingsExt;
use glib::UserDirectory;
use strata_components::sidebar::{ItemId, Pin, RowIcon, Section};
use strata_core::model::{FolderColor, FolderColorValue, Location};
use strata_desktop::settings::{Preferences, SidebarSection};
use strata_kit::icons::IconName;

use super::{Environment, Navigation, RecentTrackingWatch, listed, pin_id, resolve_place_order};
use crate::{
    slots::color_of,
    test_support::{PATIENCE, hosted},
};

fn env(recent: bool, all_special: bool) -> Environment {
    fn minimal(d: UserDirectory) -> Option<PathBuf> {
        match d {
            UserDirectory::Desktop => Some(PathBuf::from("/home/user")),
            UserDirectory::Documents => Some(PathBuf::from("/home/user/Documents")),
            _ => None,
        }
    }
    fn full(d: UserDirectory) -> Option<PathBuf> {
        match d {
            UserDirectory::Desktop => Some(PathBuf::from("/home/user/Desktop")),
            UserDirectory::Documents => Some(PathBuf::from("/home/user/Documents")),
            UserDirectory::Downloads => Some(PathBuf::from("/home/user/Downloads")),
            _ => None,
        }
    }
    Environment {
        home: PathBuf::from("/home/user"),
        special: if all_special { full } else { minimal },
        recent,
        chooser: false,
        local_only: false,
    }
}

fn list(s: &Preferences, pins: &[(Location, String)], e: &Environment) -> super::Listed {
    crate::startup::install_key_library().expect("key library");
    listed(s, pins, e)
}

#[test]
fn places_and_pins_order_visibility_navigation_tints_keycaps_and_stable_ids() {
    let sv = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        resolve_place_order(&sv(&["trash", "home", "trash", "gone", "network"]))[..4],
        ["trash", "home", "network", "recent"]
    );
    let pids = |s: &Preferences, e: &Environment| {
        list(s, &[], e)
            .places
            .into_iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pids(&Preferences::default(), &env(false, false)),
        ["home", "trash", "network", "documents"]
    );
    assert_eq!(
        pids(&Preferences::default(), &env(true, false)),
        ["home", "trash", "network", "recent", "documents"]
    );
    let hidden = Preferences {
        sidebar_show_trash: false,
        sidebar_show_documents: false,
        sidebar_show_recent: false,
        sidebar_order: sv(&["network", "home"]),
        ..Preferences::default()
    };
    assert_eq!(pids(&hidden, &env(true, false)), ["network", "home"]);

    let mut s = Preferences::default();
    let (red, custom) = (
        FolderColorValue::Preset(FolderColor::Red),
        FolderColorValue::Custom("#34d399".into()),
    );
    s.set_item_colors(&[PathBuf::from("/home/user")], Some(&red));
    s.set_item_icon(Path::new("/home/user"), Some("strata-terminal"));
    s.set_item_colors(&[PathBuf::from("/srv/work")], Some(&custom));
    s.set_item_icon(Path::new("/srv/work"), Some("emoji:🚀"));
    s.custom_icons
        .insert("trash:///".into(), "strata-key".into());

    let mut pins = vec![
        (Location::local("/home/user"), "Dup".into()),
        (Location::local("/srv/work"), "Work".into()),
        (
            Location::uri("sftp://user:secret@host/share"),
            "Share".into(),
        ),
    ];
    for i in 3..=10 {
        pins.push((Location::local(format!("/srv/pin-{i}")), format!("P{i}")));
    }
    let out = list(&s, &pins, &env(true, true));
    let navs: Vec<_> = out
        .rows
        .iter()
        .take(4)
        .map(|r| (r.item.id(), r.navigation))
        .collect();
    assert_eq!(
        navs,
        [
            ("home", Navigation::Validate),
            ("trash", Navigation::Direct),
            ("network", Navigation::Validate),
            ("recent", Navigation::Direct)
        ]
    );
    let place = |id: &str| out.places.iter().find(|p| p.id == id).unwrap();
    assert_eq!(
        (place("home").tint, &place("home").icon),
        (color_of(&red), &RowIcon::Catalog("strata-terminal".into()))
    );
    assert_eq!(
        (place("trash").tint, &place("trash").icon),
        (None, &RowIcon::Name(IconName::Trash))
    );
    assert_eq!(
        (
            out.pins[0].tint,
            &out.pins[0].icon,
            out.pins[0].accepts_drops
        ),
        (color_of(&custom), &RowIcon::Emoji("🚀".into()), true)
    );
    assert_eq!(out.pins[0].description.as_deref(), Some("/srv/work"));
    assert_eq!(
        out.pins[1].description.as_deref(),
        Some("sftp://host/share")
    );
    assert!(
        !out.pins[1].accepts_drops
            && !out.pins[1].id.contains("secret")
            && out.pins[1].id.bytes().all(|b| b.is_ascii_hexdigit())
    );
    assert_eq!(
        out.places
            .iter()
            .map(|p| p.keycap.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("h"),
            Some("t"),
            Some("n"),
            Some("r"),
            None,
            Some("k"),
            Some("d")
        ]
    );
    assert_eq!(
        out.pins
            .iter()
            .map(|p| p.keycap.as_deref())
            .collect::<Vec<_>>(),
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
            None
        ]
    );
    assert_eq!(
        out.rows
            .iter()
            .find(|r| r.item == ItemId::Pin(pin_id(&Location::local("/srv/work"))))
            .unwrap()
            .navigation,
        Navigation::Validate
    );

    let (a, d) = (Location::local("/srv/a"), Location::local("/srv/d"));
    let before = list(
        &Preferences::default(),
        &[(d.clone(), "d".into()), (a.clone(), "a".into())],
        &env(false, false),
    );
    let after = list(
        &Preferences::default(),
        &[(a.clone(), "a".into()), (d, "d".into())],
        &env(false, false),
    );
    assert_eq!(
        (&after.pins[0].id, &after.pins[1].id),
        (&before.pins[1].id, &before.pins[0].id)
    );
    assert_ne!(
        pin_id(&Location::local(Path::new(OsStr::from_bytes(b"/srv/\xff")))),
        pin_id(&Location::local(Path::new(OsStr::from_bytes(b"/srv/\xfe"))))
    );
    let dup = list(
        &Preferences::default(),
        &[
            (a.clone(), "1".into()),
            (a.clone(), "2".into()),
            (a, "3".into()),
        ],
        &env(false, false),
    );
    assert!(
        dup.pins[0].id != dup.pins[1].id
            && dup.pins[0].id != dup.pins[2].id
            && dup.pins[1].id != dup.pins[2].id
    );
}

#[test]
fn pin_prefers_a_local_path_without_changing_its_destination() {
    for (uri, expected) in [
        ("file:///mnt/My%20Share", "/mnt/My Share"),
        ("smb://D;alice@nas/work", "smb://D;alice@nas/work"),
        (
            "sftp://bob@nas/work?token=secret#part",
            "sftp://bob@nas/work",
        ),
    ] {
        let location = Location::uri(uri);
        let pins = [(location.clone(), "Work".into())];
        let out = list(&Preferences::default(), &pins, &env(false, false));
        assert_eq!(out.pins[0].description.as_deref(), Some(expected));
        assert_eq!(out.pin_locations(), [location]);
    }
}

#[test]
fn disconnected_pin_keeps_its_alias_and_redacted_path_across_mount_changes() {
    let _reset = crate::remote_status::ResetGuard::new();
    let uri = "sftp://bob@nas/work?token=secret#part";
    let location = Location::uri(uri);
    let prefs = Preferences {
        pin_aliases: [(uri.into(), "Studio".into())].into(),
        ..Preferences::default()
    };
    let pins = [(location.clone(), "Work".into())];
    crate::remote_status::mark_error(&location);
    let mut out = list(&prefs, &pins, &env(false, false));
    assert_eq!(out.pins[0].label, "Studio");
    assert!(out.pins[0].error);
    let expected = rust_i18n::t!(
        "%{location} — Disconnected",
        location = "sftp://bob@nas/work"
    );
    assert_eq!(out.pins[0].description.as_deref(), Some(expected.as_ref()));

    crate::remote_status::clear_error(&location);
    out.refresh_pin_paths();
    assert!(!out.pins[0].error);
    assert_eq!(
        out.pins[0].description.as_deref(),
        Some("sftp://bob@nas/work")
    );
}

fn compiled_schema(xml: &str) -> (tempfile::TempDir, gio::SettingsSchemaSource) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("test.gschema.xml"), xml).unwrap();
    assert!(
        std::process::Command::new("glib-compile-schemas")
            .arg(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let src = gio::SettingsSchemaSource::from_directory(dir.path(), None, false).unwrap();
    (dir, src)
}

#[test]
fn recent_tracking_watch_schema_disconnect_and_live_sidebar_toggle() {
    assert!(RecentTrackingWatch::start_in(None, None, || {}).is_none());
    let (_d1, empty_src) = compiled_schema(
        r#"<schemalist><schema id="org.gnome.desktop.privacy" path="/org/gnome/desktop/privacy/"><key name="other" type="b"><default>false</default></key></schema></schemalist>"#,
    );
    let mem = gio::memory_settings_backend_new();
    assert!(RecentTrackingWatch::start_in(Some(&empty_src), Some(&mem), || {}).is_none());

    let xml = r#"<schemalist><schema id="org.gnome.desktop.privacy" path="/org/gnome/desktop/privacy/"><key name="remember-recent-files" type="b"><default>true</default></key></schema></schemalist>"#;
    let (_d2, src) = compiled_schema(xml);
    let writer = gio::Settings::new_full(
        &src.lookup("org.gnome.desktop.privacy", true).unwrap(),
        Some(&mem),
        None,
    );
    let hits = Rc::new(Cell::new(0usize));
    let h = Rc::clone(&hits);
    let watch =
        RecentTrackingWatch::start_in(Some(&src), Some(&mem), move || h.set(h.get() + 1)).unwrap();
    assert!(watch.is_enabled());
    writer.set_boolean("remember-recent-files", false).unwrap();
    assert!(!watch.is_enabled() && hits.get() == 1);
    drop(watch);
    writer.set_boolean("remember-recent-files", true).unwrap();
    assert_eq!(hits.get(), 1);

    hosted(
        "sidebar::places::tests",
        "recent_tracking_watch_schema_disconnect_and_live_sidebar_toggle",
        |mut host| {
            let (_d, src) = compiled_schema(xml);
            let mem = gio::memory_settings_backend_new();
            let writer = gio::Settings::new_full(
                &src.lookup("org.gnome.desktop.privacy", true).unwrap(),
                Some(&mem),
                None,
            );
            assert!(host.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
            let has = |h: &crate::host::offscreen::Offscreen| {
                h.app()
                    .sidebar
                    .listed
                    .places
                    .iter()
                    .any(|p| p.id == "recent")
            };
            host.runtime().update(|a, _| {
                a.sidebar.watch_recent_tracking_in(&src, &mem, true);
                crate::sidebar::relist_if_started(a);
            });
            while host.turn() {}
            assert!(has(&host));
            writer.set_boolean("remember-recent-files", false).unwrap();
            assert!(host.run_until(PATIENCE, |h| !has(h)));
            writer.set_boolean("remember-recent-files", true).unwrap();
            assert!(host.run_until(PATIENCE, has));
        },
    );
}

#[test]
fn pins_group_under_saved_sections_and_number_in_draw_order() {
    let [a, b, c, d] = [
        Location::local("/srv/a"),
        Location::uri("sftp://host/b"),
        Location::local("/srv/c"),
        Location::local("/srv/d"),
    ];
    let pins: Vec<(Location, String)> = [&a, &b, &c, &d]
        .into_iter()
        .zip(["A", "B", "C", "D"])
        .map(|(location, name)| (location.clone(), name.to_owned()))
        .collect();
    let saved = Preferences {
        pin_aliases: [
            ("file:///srv/a".into(), "Backups".into()),
            ("sftp://host/b".into(), "Backups".into()),
            ("file:///srv/c".into(), "invalid\nname".into()),
        ]
        .into(),
        sidebar_sections: vec![
            SidebarSection {
                id: 2,
                name: "Work".into(),
                // Saved out of bookmark order, with a folder no longer pinned.
                pins: vec![
                    "file:///srv/d".into(),
                    "sftp://host/b".into(),
                    "file:///srv/gone".into(),
                ],
                ..SidebarSection::default()
            },
            SidebarSection {
                id: 5,
                name: "Later".into(),
                ..SidebarSection::default()
            },
        ],
        ..Preferences::default()
    };
    let out = list(&saved, &pins, &env(false, false));
    let shown = |pins: &[Pin]| {
        pins.iter()
            .map(|p| (p.label.clone(), p.keycap.clone().unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let pair = |label: &str, keycap: &str| (label.to_owned(), keycap.to_owned());

    // PINNED keeps the pins outside every section. A section lists its pins in bookmark
    // order, numbered on from PINNED's, and an empty one is still listed.
    assert_eq!(shown(&out.pins), [pair("Backups", "1"), pair("C", "2")]);
    let sections: Vec<_> = out
        .sections
        .iter()
        .map(|s| (s.id, s.label.as_str(), s.name.as_str(), shown(&s.pins)))
        .collect();
    assert_eq!(
        sections,
        [
            (
                2,
                "WORK",
                "Work",
                vec![pair("Backups", "3"), pair("D", "4")]
            ),
            (5, "LATER", "Later", Vec::new()),
        ]
    );
    assert_eq!(
        out.pin_locations(),
        [a.clone(), c.clone(), b.clone(), d.clone()]
    );
    assert_eq!(out.locations_in(Section::Pinned), [a, c]);
    assert_eq!(out.locations_in(Section::Custom(2)), [b, d]);
    assert_eq!(
        out.section_of(&out.sections[0].pins[1].item()),
        Some(Section::Custom(2))
    );
}
