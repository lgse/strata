// SPDX-License-Identifier: MIT

use strata_core::{
    i18n::{file_size, tr},
    model::{EntryKind, FileEntry, Location, MetadataValue},
    util::{DateFormat, set_date_format},
};
use strata_fs::services::{EntryType, entry_type};

use super::{
    created_cell, dimensions_cell, duration, duration_cell, entry_tooltip, entry_tooltip_text,
    icons_line, mode_cell, modified_cell, permissions, size_cell, type_cell,
};
use crate::listing::Facts;

#[test]
fn a_duration_reads_as_a_clock() {
    for (seconds, expected) in [
        (0, "0:00"),
        (3, "0:03"),
        (59, "0:59"),
        (60, "1:00"),
        (3_599, "59:59"),
        (3_600, "1:00:00"),
        (3_661, "1:01:01"),
        (36_000, "10:00:00"),
    ] {
        assert_eq!(duration(seconds), expected, "{seconds} s");
    }
}

#[test]
fn the_icons_line_shows_the_first_fact_known() {
    let everything = Facts {
        size: Some(1_500),
        child_count: Some(3),
        duration_seconds: Some(2),
        dimensions: Some((320, 180)),
        ..Facts::default()
    };
    let cases = [
        (
            "an empty folder",
            true,
            Facts {
                child_count: Some(0),
                ..Facts::default()
            },
            Some("No items"),
        ),
        (
            "a folder of one",
            true,
            Facts {
                child_count: Some(1),
                ..Facts::default()
            },
            Some("1 item"),
        ),
        ("a folder of three", true, everything, Some("3 items")),
        (
            "a folder not yet counted",
            true,
            Facts {
                size: Some(4_096),
                ..Facts::default()
            },
            None,
        ),
        ("a video", false, everything, Some("0:02")),
        (
            "an image",
            false,
            Facts {
                duration_seconds: None,
                ..everything
            },
            Some("320×180"),
        ),
        (
            "a file",
            false,
            Facts {
                size: Some(1_500),
                ..Facts::default()
            },
            Some("1.5 kB"),
        ),
        ("a file not yet read", false, Facts::default(), None),
    ];
    for (name, folder, facts, expected) in cases {
        assert_eq!(icons_line(folder, &facts).as_deref(), expected, "{name}");
    }
}

#[test]
fn permissions_read_as_the_list_views_mode_column_shows_them() {
    for (mode, expected) in [
        (0o040_755, "drwxr-xr-x  755"),
        (0o100_644, "-rw-r--r--  644"),
        (0o100_600, "-rw-------  600"),
        (0o100_777, "-rwxrwxrwx  777"),
    ] {
        assert_eq!(permissions(mode), expected, "{mode:o}");
    }
}

#[test]
fn the_size_and_mode_cells_show_what_the_browser_knows() {
    let file = Facts {
        size: Some(1_500),
        mode: Some(0o100_644),
        ..Facts::default()
    };
    let empty_folder = Facts {
        child_count: Some(0),
        ..Facts::default()
    };
    let size = file_size(1_500);
    let cases: [(&str, bool, &Facts, &str, &str); 4] = [
        ("a file", false, &file, &size, "-rw-r--r--  644"),
        ("an empty folder", true, &empty_folder, "No items", ""),
        (
            "a folder whose count is unknown",
            true,
            &Facts::default(),
            "",
            "",
        ),
        (
            "a file the browser knows nothing of",
            false,
            &Facts::default(),
            "",
            "",
        ),
    ];
    for (case, folder, facts, size, mode) in cases {
        assert_eq!(size_cell(folder, facts), size, "{case}: size");
        assert_eq!(mode_cell(facts), mode, "{case}: mode");
    }
}

#[test]
fn the_modified_cell_shows_the_date_in_the_saved_format() {
    assert_eq!(modified_cell(&Facts::default()), "—");
    assert_eq!(created_cell(&Facts::default()), "");
    set_date_format(DateFormat::Iso8601);
    // 2001-09-09 01:46:40 UTC.
    let known = Facts {
        modified: Some(1_000_000_000),
        created: Some(1_000_000_000),
        ..Facts::default()
    };
    let shown = modified_cell(&known);
    assert!(
        shown.starts_with("2001-09-0") && shown.len() == 16 && shown.as_bytes()[10] == b' ',
        "{shown}"
    );
    assert_eq!(created_cell(&known), shown);
}

#[test]
fn the_optional_media_cells_format_files_and_leave_folders_or_unknowns_blank() {
    let media = Facts {
        duration_seconds: Some(3_661),
        dimensions: Some((1_920, 1_080)),
        ..Facts::default()
    };
    let cases = [
        (
            "file with media facts",
            false,
            media,
            "1:01:01",
            "1920×1080",
        ),
        ("folder with media facts", true, media, "", ""),
        ("file without media facts", false, Facts::default(), "", ""),
    ];
    for (case, folder, facts, expected_duration, expected_dimensions) in cases {
        assert_eq!(
            duration_cell(folder, &facts),
            expected_duration,
            "{case}: duration"
        );
        assert_eq!(
            dimensions_cell(folder, &facts),
            expected_dimensions,
            "{case}: dimensions"
        );
    }
}

#[test]
fn the_type_cell_names_a_kind_from_the_catalogs_and_a_file_by_its_mime_type() {
    let folder = Location::local("/root");
    for (kind, name, expected) in [
        (EntryKind::Directory, "docs", EntryType::Folder),
        (EntryKind::SymbolicLink, "gone", EntryType::BrokenLink),
        (EntryKind::Other, "socket", EntryType::Other),
    ] {
        assert_eq!(
            type_cell(&folder, kind, name),
            tr(expected.description()),
            "{name}"
        );
    }
    let EntryType::Known(description) = entry_type(&file(&folder, "notes.txt")) else {
        panic!("the MIME table knows a text file");
    };
    assert_eq!(
        type_cell(&folder, EntryKind::File, "notes.txt"),
        description
    );
}

#[test]
fn entry_tooltip_text_shows_truncated_names_and_dates() {
    for (name, truncated, date, expected) in [
        (
            "a.txt",
            true,
            Some("12 Nov 2026"),
            Some("a.txt\n12 Nov 2026"),
        ),
        (
            "a.txt",
            false,
            Some("12 Nov 2026"),
            Some("a.txt\n12 Nov 2026"),
        ),
        ("a.txt", true, None, Some("a.txt")),
        ("a.txt", true, Some(""), Some("a.txt")),
        ("a.txt", false, None, None),
        ("a.txt", false, Some(""), None),
        ("", true, Some("12 Nov 2026"), None),
        ("", true, None, None),
    ] {
        assert_eq!(
            entry_tooltip_text(name, truncated, date).as_deref(),
            expected,
            "name={name:?} truncated={truncated} date={date:?}"
        );
    }
}

#[test]
fn entry_tooltip_evaluates_truncation_lazily_and_follows_date_format() {
    set_date_format(DateFormat::Iso8601);
    let known = Facts {
        modified: Some(1_000_000_000),
        ..Facts::default()
    };
    let expected_iso = format!("report.pdf\n{}", modified_cell(&known));
    assert_eq!(
        entry_tooltip("report.pdf", Some(&known), true, || {
            panic!("truncation must not be checked when a modified date is shown")
        }),
        Some(expected_iso.clone())
    );
    assert_eq!(
        entry_tooltip("report.pdf", Some(&known), false, || false),
        None
    );
    assert_eq!(
        entry_tooltip("report.pdf", Some(&known), false, || true),
        Some("report.pdf".to_owned())
    );
    assert_eq!(entry_tooltip("report.pdf", None, true, || false), None);
    assert_eq!(
        entry_tooltip("report.pdf", None, true, || true),
        Some("report.pdf".to_owned())
    );

    set_date_format(DateFormat::Long);
    let expected_long = format!("report.pdf\n{}", modified_cell(&known));
    assert_ne!(expected_long, expected_iso);
    assert_eq!(
        entry_tooltip("report.pdf", Some(&known), true, || false),
        Some(expected_long)
    );
}

#[test]
fn entry_tooltip_text_makes_long_unbroken_names_wrappable_and_keeps_metadata_clean() {
    let long_unbroken = "zzzz_extremely_long_240_char_filename_with_many_segments_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_END.txt";
    let with_date =
        entry_tooltip_text(long_unbroken, true, Some("2026-11-12 09:00")).expect("tooltip");
    let (name_line, date_line) = with_date.split_once('\n').expect("two lines");
    assert!(
        name_line.contains('\u{200B}'),
        "long unbroken name should carry soft break opportunities"
    );
    assert_eq!(
        name_line.replace('\u{200B}', ""),
        long_unbroken,
        "stripping soft breaks must recover the exact filename including _END.txt"
    );
    assert_eq!(date_line, "2026-11-12 09:00");

    // Multi-byte Unicode / emoji names never panic and keep their characters intact.
    let unicode_long = format!("{}_END.txt", "héllo_🚀_世界".repeat(12));
    let unicode_tip = entry_tooltip_text(&unicode_long, true, None).expect("unicode tooltip");
    assert!(unicode_tip.contains('\u{200B}'));
    assert_eq!(unicode_tip.replace('\u{200B}', ""), unicode_long);
}

/// A file named `name` in `folder`, as a listing reads it, with nothing else known.
fn file(folder: &Location, name: &str) -> FileEntry {
    let path = folder.native_path().expect("a local folder").join(name);
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}
