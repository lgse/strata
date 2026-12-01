// SPDX-License-Identifier: MIT

use std::ffi::OsString;

use super::*;
use crate::model::{Location, MetadataValue};

fn test_entry(name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::local(format!("/tmp/{name}")),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind,
        size: MetadataValue::Known(100),
        modified_unix_seconds: MetadataValue::Known(1000),
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Known(0o644),
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        recent_uri: None,
    }
}

#[test]
fn entry_types_mime_descriptions_compound_globs_and_interned_cache() {
    for (name, kind, expected, desc) in [
        ("docs", EntryKind::Directory, EntryType::Folder, "Folder"),
        (
            "docs_l",
            EntryKind::DirectorySymbolicLink,
            EntryType::Folder,
            "Folder",
        ),
        (
            "broken",
            EntryKind::SymbolicLink,
            EntryType::BrokenLink,
            "Broken link",
        ),
        ("socket", EntryKind::Other, EntryType::Other, "Other"),
        ("blob.qqq", EntryKind::File, EntryType::Other, "Other"),
    ] {
        let et = entry_type(&test_entry(name, kind));
        assert_eq!((&et, et.description()), (&expected, desc));
    }

    let json_ty = gio::content_type_guess(Some(Path::new("package.json")), None::<&[u8]>).0;
    let json_desc = gio::content_type_get_description(&json_ty);
    assert_eq!(
        entry_type(&test_entry("package.json", EntryKind::File)),
        EntryType::Known(json_desc.into())
    );
    assert_eq!(mime_description_for_name("archive.xyzunknown"), "Other");
    assert_eq!(
        mime_description_for_name("GOPR0001.GPR"),
        gio::content_type_get_description("image/x-dcraw").as_str()
    );

    let names = [
        "file.gz",
        "file.tar.gz",
        "Makefile.am",
        "README.txt",
        "CMakeLists.txt",
        "Thumbs.db",
        "alpha.c",
        "beta.C",
        "backup.jpg~",
        "IMG.2026.01.JPG",
    ];
    for reverse in [false, true] {
        TYPE_CACHE.with_borrow_mut(TypeCache::clear);
        let mut list = names;
        if reverse {
            list.reverse();
        }
        for n in list {
            assert_eq!(
                mime_description_for_name(n),
                guess_mime_description(n),
                "{n}"
            );
        }
    }

    TYPE_CACHE.with_borrow_mut(TypeCache::clear);
    let first = mime_description_rc("IMG_00001.jpg");
    let second = mime_description_rc("IMG_99999.JPG");
    assert!(Rc::ptr_eq(&first, &second));
    TYPE_CACHE.with_borrow(|c| assert!(c.ext_lower.len() == 1 && c.by_name.is_empty()));
}
