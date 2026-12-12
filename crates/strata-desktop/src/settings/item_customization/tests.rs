// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rustix::fs::FileType;
use strata_core::model::{FolderColor, FolderColorValue};

use super::{TrashedCustomizations, custom_emoji, is_icon_choice};
use crate::{
    services::{Evidence, IdentityTraits, InodeNumbers, ItemIdentity},
    settings::{Preferences, trashed::TrashedValues},
};

fn dir_id(inode: u64) -> ItemIdentity {
    ItemIdentity {
        evidence: Evidence {
            device: 1,
            inode,
            kind: FileType::Directory,
            birth: Some((inode as i64, 0)),
            handle: None,
            attributes: None,
        },
        traits: IdentityTraits {
            numbers: InodeNumbers::Kept,
            ..IdentityTraits::default()
        },
    }
}

fn seed(prefs: &mut Preferences, path: &str, color: FolderColor, icon: Option<&str>) {
    let p = PathBuf::from(path);
    prefs.set_item_colors(
        std::slice::from_ref(&p),
        Some(&FolderColorValue::Preset(color)),
    );
    prefs.set_item_icon(&p, icon);
}

#[test]
fn validation_relocation_merge_remote_forget_and_trash_restore() {
    let p = Path::new;
    let mut prefs = Preferences::default();
    for (icon, kept) in [
        ("strata-file-code", true),
        ("emoji:🚀", true),
        ("emoji:", false),
        ("folder-from-system-theme", false),
    ] {
        prefs.set_item_icon(p("/home/user/Projects"), Some(icon));
        assert_eq!(
            prefs.item_icon(p("/home/user/Projects")).is_some(),
            kept,
            "{icon}"
        );
    }
    prefs
        .custom_icons
        .insert("/home/user/Projects".into(), "strata-gone".into());
    assert!(
        prefs.item_icon(p("/home/user/Projects")).is_none() && !is_icon_choice("strata-folder")
    );
    assert_eq!(
        (
            custom_emoji("emoji:👨‍👩‍👧‍👦"),
            custom_emoji("emoji:\n"),
            custom_emoji(&format!("emoji:{}", "x".repeat(65)))
        ),
        (Some("👨‍👩‍👧‍👦"), None, None)
    );

    let paths = [PathBuf::from("/a"), PathBuf::from("/b")];
    let red = FolderColorValue::Preset(FolderColor::Red);
    prefs.set_item_colors(&paths, Some(&red));
    prefs.set_item_icon(&paths[0], Some("strata-pin"));
    assert!(
        prefs.folder_colors.get("/b").map(String::as_str) == Some("red")
            && prefs.is_item_customized(&paths[0])
    );
    prefs.clear_item_customization(&paths[0]);
    assert!(!prefs.is_item_customized(&paths[0]) && prefs.item_color(&paths[1]) == Some(red));
    prefs.set_item_colors(
        &paths[1..],
        Some(&FolderColorValue::Custom("#34D399".into())),
    );
    assert_eq!(
        prefs.folder_colors.get("/b").map(String::as_str),
        Some("#34d399")
    );
    prefs.set_item_colors(&paths[1..], None);
    assert_eq!(prefs.item_color(&paths[1]), None);

    // Relocation overwrites destination subtree, skips sibling prefix, merges when asked, forgets on remote.
    let mut prefs = Preferences::default();
    seed(
        &mut prefs,
        "/w/docs",
        FolderColor::Red,
        Some("strata-file-code"),
    );
    seed(&mut prefs, "/w/docs/inner", FolderColor::Blue, None);
    seed(&mut prefs, "/w/docs2", FolderColor::Green, None);
    seed(
        &mut prefs,
        "/w/dest/docs",
        FolderColor::Yellow,
        Some("strata-pin"),
    );
    seed(&mut prefs, "/w/dest/docs/old", FolderColor::Orange, None);

    assert!(prefs.relocate_item_customizations(p("/w/docs"), Some(p("/w/dest/docs")), false));
    assert!(
        !prefs.is_item_customized(p("/w/docs")) && !prefs.is_item_customized(p("/w/dest/docs/old"))
    );
    assert_eq!(
        (
            prefs.item_color(p("/w/dest/docs")),
            prefs.item_icon(p("/w/dest/docs")),
            prefs.item_color(p("/w/dest/docs/inner")),
            prefs.item_color(p("/w/docs2"))
        ),
        (
            Some(FolderColorValue::Preset(FolderColor::Red)),
            Some("strata-file-code"),
            Some(FolderColorValue::Preset(FolderColor::Blue)),
            Some(FolderColorValue::Preset(FolderColor::Green))
        )
    );

    seed(
        &mut prefs,
        "/w/incoming",
        FolderColor::Purple,
        Some("emoji:🚀"),
    );
    seed(&mut prefs, "/w/incoming/child", FolderColor::Gray, None);
    assert!(prefs.relocate_item_customizations(p("/w/incoming"), Some(p("/w/dest/docs")), true));
    assert_eq!(
        (
            prefs.item_icon(p("/w/dest/docs")),
            prefs.item_color(p("/w/dest/docs/child"))
        ),
        (
            Some("strata-file-code"),
            Some(FolderColorValue::Preset(FolderColor::Gray))
        )
    );
    assert!(
        prefs.relocate_item_customizations(p("/w/dest/docs"), None, false)
            && !prefs.is_item_customized(p("/w/dest/docs/child"))
    );

    // Trash restores only matching identity; permanent delete drops immediately.
    let mut trashed = TrashedValues::<TrashedCustomizations>::default();
    seed(&mut prefs, "/w/notes", FolderColor::Red, Some("emoji:🎵"));
    seed(&mut prefs, "/w/notes/sub", FolderColor::Blue, None);
    seed(
        &mut prefs,
        "/w/gone",
        FolderColor::Green,
        Some("strata-pin"),
    );
    let notes_id = dir_id(10);
    assert!(prefs.forget_item_customizations(p("/w/notes"), Some(notes_id), &mut trashed));
    assert!(!prefs.restore_item_customizations(p("/w/notes"), dir_id(99), &mut trashed));
    assert!(prefs.restore_item_customizations(p("/w/notes"), notes_id, &mut trashed));
    assert_eq!(
        (
            prefs.item_icon(p("/w/notes")),
            prefs.item_color(p("/w/notes/sub"))
        ),
        (
            Some("emoji:🎵"),
            Some(FolderColorValue::Preset(FolderColor::Blue))
        )
    );
    assert!(
        prefs.forget_item_customizations(p("/w/gone"), None, &mut trashed)
            && !prefs.restore_item_customizations(p("/w/gone"), dir_id(20), &mut trashed)
    );
}

#[test]
fn replacement_clears_stale_destination_customizations() {
    let (from, to) = (Path::new("/root/a"), Path::new("/root/b"));
    let mut prefs = Preferences::default();
    seed(&mut prefs, "/root/b", FolderColor::Red, Some("strata-pin"));
    seed(&mut prefs, "/root/b/sub", FolderColor::Blue, None);
    assert!(!prefs.relocate_item_customizations(to, Some(to), false));
    assert!(!prefs.relocate_item_customizations(from, Some(to), true));
    assert!(prefs.relocate_item_customizations(from, Some(to), false));
    assert!(!prefs.is_item_customized(to) && !prefs.is_item_customized(&to.join("sub")));

    seed(&mut prefs, "/root/b", FolderColor::Green, None);
    prefs.set_item_icon(from, Some("strata-pin"));
    assert!(prefs.relocate_item_customizations(from, Some(to), false));
    assert_eq!(prefs.item_color(to), None);
    assert_eq!(prefs.item_icon(to), Some("strata-pin"));

    // A later move of a new, plain item along the same route is a real replacement.
    assert!(prefs.relocate_item_customizations(from, Some(to), false));
    assert!(!prefs.is_item_customized(to));
}
