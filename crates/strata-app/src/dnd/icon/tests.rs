// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::{icons::catppuccin, theme::Library};

use super::*;
use crate::entry_icon;

fn entry(name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(PathBuf::from("/tmp").join(name)),
        thumbnail_path: None,
        display_name: name.to_owned(),
        native_name: name.into(),
        kind: EntryKind::File,
        is_hidden: name.starts_with('.'),
        listable: MetadataValue::Unknown,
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
fn drag_preview_icon_comes_from_entry_icon() {
    let library = Library::new(Vec::new());
    let theme = library.resolve(Some("catppuccin-mocha"));
    let mut look = theme.look();
    look.icons = catppuccin::for_background(theme.dark_background());

    let expected = entry_icon::catppuccin::NIX;
    let spec = PreviewSpec::from_entries(&look, &[entry("flake.nix")]);
    assert!(std::ptr::eq(
        spec.icon,
        look.icon_named(expected).expect(expected)
    ));
}
