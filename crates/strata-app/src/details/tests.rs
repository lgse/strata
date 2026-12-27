// SPDX-License-Identifier: MIT

use strata_core::{
    i18n::{file_size, tr},
    model::{EntryKind, Location},
    util::{DateFormat, set_date_format},
};
use strata_fs::services::EntryType;

use super::{
    created_cell, dimensions_cell, duration, duration_cell, entry_tooltip, entry_tooltip_text,
    icons_line, mode_cell, modified_cell, permissions, size_cell, type_cell,
};
use crate::listing::Facts;

#[test]
fn cells_icons_line_and_tooltips() {
    assert_eq!(
        (duration(0), duration(60), duration(3_661)),
        ("0:00".into(), "1:00".into(), "1:01:01".into())
    );
    assert_eq!(
        (permissions(0o040_755), permissions(0o100_644)),
        ("drwxr-xr-x  755".into(), "-rw-r--r--  644".into())
    );

    let all = Facts {
        size: Some(1_500),
        child_count: Some(3),
        duration_seconds: Some(2),
        dimensions: Some((320, 180)),
        ..Facts::default()
    };
    let empty_dir = Facts {
        child_count: Some(0),
        ..Facts::default()
    };
    let sized = Facts {
        size: Some(1_500),
        ..Facts::default()
    };
    for (folder, f, exp) in [
        (true, empty_dir, Some("No items")),
        (true, all, Some("3 items")),
        (true, sized, None),
        (false, all, Some("0:02")),
        (
            false,
            Facts {
                duration_seconds: None,
                ..all
            },
            Some("320×180"),
        ),
        (false, sized, Some("1.5 kB")),
    ] {
        assert_eq!(icons_line(folder, &f).as_deref(), exp);
    }

    let file = Facts {
        size: Some(1_500),
        mode: Some(0o100_644),
        duration_seconds: Some(3_661),
        dimensions: Some((1_920, 1_080)),
        ..Facts::default()
    };
    assert_eq!(
        (
            size_cell(false, &file),
            mode_cell(&file),
            duration_cell(false, &file),
            dimensions_cell(false, &file)
        ),
        (
            file_size(1_500),
            "-rw-r--r--  644".into(),
            "1:01:01".into(),
            "1920×1080".into()
        )
    );
    assert_eq!(
        (
            duration_cell(true, &file),
            dimensions_cell(true, &file),
            size_cell(true, &empty_dir)
        ),
        (String::new(), String::new(), "No items".into())
    );

    let folder = Location::local("/root");
    assert_eq!(
        type_cell(&folder, EntryKind::Directory, "docs"),
        tr(EntryType::Folder.description())
    );
    assert_eq!(
        type_cell(&folder, EntryKind::SymbolicLink, "gone"),
        tr(EntryType::BrokenLink.description())
    );
    assert!(!type_cell(&folder, EntryKind::File, "notes.txt").is_empty());

    assert_eq!(
        (
            modified_cell(&Facts::default()),
            created_cell(&Facts::default())
        ),
        ("—".into(), String::new())
    );
    set_date_format(DateFormat::Iso8601);
    let known = Facts {
        modified: Some(1_000_000_000),
        created: Some(1_000_000_000),
        ..Facts::default()
    };
    let iso = modified_cell(&known);
    assert!(iso.starts_with("2001-09-0") && created_cell(&known) == iso);

    // Lazy truncation skips closure when date shown, follows DateFormat updates, soft-wraps long names.
    assert_eq!(entry_tooltip_text("a.txt", false, None), None);
    assert_eq!(entry_tooltip_text("", true, Some("12 Nov")), None);
    assert_eq!(
        entry_tooltip("r.pdf", Some(&known), true, || panic!("lazy")),
        Some(format!("r.pdf\n{iso}"))
    );
    assert_eq!(
        entry_tooltip("r.pdf", Some(&known), false, || true),
        Some("r.pdf".into())
    );
    set_date_format(DateFormat::Custom("%m/%Y".into()));
    assert_eq!(modified_cell(&known), "09/2001");
    assert_eq!(created_cell(&known), "09/2001");
    set_date_format(DateFormat::Long);
    let long = modified_cell(&known);
    assert!(
        long != iso
            && entry_tooltip("r.pdf", Some(&known), true, || false)
                == Some(format!("r.pdf\n{long}"))
    );

    let unicode = format!("{}_END.txt", "héllo_🚀_世界".repeat(12));
    let tip = entry_tooltip_text(&unicode, true, Some("2026-11-12")).unwrap();
    let (name_line, date_line) = tip.split_once('\n').unwrap();
    assert!(
        name_line.contains('\u{200B}')
            && name_line.replace('\u{200B}', "") == unicode
            && date_line == "2026-11-12"
    );
}
