// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::{
    icons::{catppuccin, lucide},
    look::Look,
    theme::Library,
};

use super::*;

fn file_entry(name: &str, kind: EntryKind, listable: MetadataValue<bool>) -> FileEntry {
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

fn dark_look(brand_icons: bool) -> Look {
    let library = Library::new(Vec::new());
    let theme = library.resolve(Some("catppuccin-mocha"));
    let mut look = theme.look();
    look.icons = if brand_icons {
        catppuccin::for_background(theme.dark_background())
    } else {
        lucide::SET
    };
    look
}

#[test]
fn entry_icon_selection_resolves_file_types_and_folder_states() {
    let look = dark_look(true);

    let nix = file_entry("flake.nix", EntryKind::File, MetadataValue::Unknown);
    let spec = PreviewSpec::from_entries(&look, &[nix]);
    assert!(
        std::ptr::eq(
            spec.icon,
            look.icon_named(crate::entry_icon::catppuccin::NIX)
                .expect("nix icon")
        ),
        "drag preview for .nix file must resolve the NixOS Catppuccin icon"
    );

    let folder = file_entry("projects", EntryKind::Directory, MetadataValue::Known(true));
    let spec = PreviewSpec::from_entries(&look, &[folder]);
    assert!(std::ptr::eq(
        spec.icon,
        look.icon_named(crate::entry_icon::FOLDER)
            .expect("folder icon")
    ));

    let locked = file_entry("secret", EntryKind::Directory, MetadataValue::Known(false));
    let spec = PreviewSpec::from_entries(&look, &[locked]);
    assert!(std::ptr::eq(
        spec.icon,
        look.icon_named(crate::entry_icon::FOLDER_LOCK)
            .expect("locked folder icon")
    ));

    let broken = file_entry("dangling", EntryKind::SymbolicLink, MetadataValue::Unknown);
    let spec = PreviewSpec::from_entries(&look, &[broken]);
    assert!(std::ptr::eq(
        spec.icon,
        look.icon_named(crate::entry_icon::X).expect("broken icon")
    ));
}
