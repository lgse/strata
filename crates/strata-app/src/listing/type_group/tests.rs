// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::entry_type;

use super::TypeGroup;

#[test]
fn a_rows_type_is_entry_types_for_every_kind() {
    let folder = Location::local("/folder");
    for (kind, name) in [
        (EntryKind::Directory, "docs"),
        (EntryKind::File, "photo.png"),
        (EntryKind::File, "notes.txt"),
        (EntryKind::File, "unknown.zzzqx"),
        (EntryKind::SymbolicLink, "stale"),
        (EntryKind::Other, "socket"),
        (EntryKind::DirectorySymbolicLink, "shortcut"),
        (EntryKind::FileSymbolicLink, "link.png"),
    ] {
        let whole = FileEntry {
            location: Location::local(Path::new("/folder").join(name)),
            thumbnail_path: Some(Path::new("/thumbnails/one.png").into()),
            native_name: name.into(),
            display_name: name.to_owned(),
            kind,
            size: MetadataValue::Known(1024),
            modified_unix_seconds: MetadataValue::Known(1),
            created_unix_seconds: MetadataValue::Known(1),
            recent_unix_seconds: MetadataValue::Unknown,
            recent_uri: None,
            mode: MetadataValue::Known(0o644),
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Known(true),
            is_hidden: false,
        };
        assert_eq!(
            &*TypeGroup::of_row(&folder, kind, name).description(),
            entry_type(&whole).description(),
            "{kind:?} {name}"
        );
    }
}
