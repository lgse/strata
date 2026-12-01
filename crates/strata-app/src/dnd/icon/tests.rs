// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::{icons::catppuccin, theme::Library};

use super::*;
use crate::entry_icon;

fn entry(name: &str, kind: EntryKind, listable: MetadataValue<bool>) -> FileEntry {
    FileEntry {
        location: Location::local(PathBuf::from("/tmp").join(name)),
        thumbnail_path: None,
        display_name: name.to_owned(),
        native_name: name.into(),
        kind,
        is_hidden: name.starts_with('.'),
        listable,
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

#[test]
fn entry_icon_selection_resolves_file_types_and_folder_states() {
    let library = Library::new(Vec::new());
    let theme = library.resolve(Some("catppuccin-mocha"));
    let mut look = theme.look();
    look.icons = catppuccin::for_background(theme.dark_background());

    for (name, kind, listable, expected) in [
        (
            "flake.nix",
            EntryKind::File,
            MetadataValue::Unknown,
            entry_icon::catppuccin::NIX,
        ),
        (
            "projects",
            EntryKind::Directory,
            MetadataValue::Known(true),
            entry_icon::FOLDER,
        ),
        (
            "secret",
            EntryKind::Directory,
            MetadataValue::Known(false),
            entry_icon::FOLDER_LOCK,
        ),
        (
            "dangling",
            EntryKind::SymbolicLink,
            MetadataValue::Unknown,
            entry_icon::X,
        ),
    ] {
        let spec = PreviewSpec::from_entries(&look, &[entry(name, kind, listable)]);
        assert!(
            std::ptr::eq(spec.icon, look.icon_named(expected).expect(expected)),
            "{name} -> {expected}"
        );
    }
}
