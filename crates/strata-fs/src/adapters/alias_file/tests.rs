// SPDX-License-Identifier: MIT

use std::fs;

use super::*;

const DATA_START: u32 = 0x30;

/// Builds a `book` alias file with a single TOC holding the target path and volume path.
fn bookmark_bytes(volume_path: &str, components: &[&str]) -> Vec<u8> {
    let mut data = vec![0; 4];
    let mut push = |kind: u32, payload: &[u8]| {
        let offset = data.len() as u32;
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(&kind.to_le_bytes());
        data.extend_from_slice(payload);
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
        offset
    };

    let volume_offset = push(0x0101, volume_path.as_bytes());
    let component_offsets: Vec<u32> = components
        .iter()
        .map(|component| push(0x0101, component.as_bytes()))
        .collect();
    let array_payload: Vec<u8> = component_offsets
        .iter()
        .flat_map(|offset| offset.to_le_bytes())
        .collect();
    let array_offset = push(0x0601, &array_payload);

    let toc_offset = data.len() as u32;
    let entries = [(PATH_KEY, array_offset), (VOLUME_PATH_KEY, volume_offset)];
    data.extend_from_slice(&(12 + (entries.len() as u32) * 12).to_le_bytes());
    data.extend_from_slice(&TOC_MAGIC.to_le_bytes());
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (key, value) in entries {
        data.extend_from_slice(&key.to_le_bytes());
        data.extend_from_slice(&value.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    data[..4].copy_from_slice(&toc_offset.to_le_bytes());

    let mut bytes = vec![0; DATA_START as usize];
    bytes[..MAGIC.len()].copy_from_slice(MAGIC);
    bytes[16..20].copy_from_slice(&DATA_START.to_le_bytes());
    bytes[20..24].copy_from_slice(&DATA_START.to_le_bytes());
    bytes[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    bytes
}

fn find_item(bytes: &[u8], kind: u32) -> usize {
    bytes
        .windows(8)
        .position(|window| {
            window[4..]
                .try_into()
                .is_ok_and(|value| u32::from_le_bytes(value) == kind)
        })
        .expect("test bookmark has the item")
}

fn find_toc_magic(bytes: &[u8]) -> usize {
    bytes
        .windows(4)
        .position(|window| window == TOC_MAGIC.to_le_bytes().as_slice())
        .expect("TOC magic")
}

#[test]
fn parse_bookmark_reads_path_components_and_volume_path() {
    let bytes = bookmark_bytes("/Volumes/Share", &["real", "dir"]);
    assert_eq!(
        parse_bookmark(&bytes),
        Some(Bookmark {
            volume_path: "/Volumes/Share".into(),
            components: vec!["real".into(), "dir".into()],
        })
    );
}

#[test]
fn parse_bookmark_rejects_truncated_and_bad_magic_input() {
    let bytes = bookmark_bytes("/Volumes/Share", &["real", "dir"]);
    assert!(parse_bookmark(&bytes).is_some());
    for length in 0..bytes.len() {
        assert_eq!(
            parse_bookmark(&bytes[..length]),
            None,
            "truncated to {length}"
        );
    }
    for magic in [
        b"bookkeeping note",
        b"book\0\0\0\0mar\0\0\0\0\0",
        b"BOOK\0\0\0\0MARK\0\0\0\0",
        b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    ] {
        let mut bad = bytes.clone();
        bad[..MAGIC.len()].copy_from_slice(magic);
        assert_eq!(parse_bookmark(&bad), None);
    }
    let mut mismatched_duplicate = bytes;
    mismatched_duplicate[20..24].copy_from_slice(&(DATA_START + 4).to_le_bytes());
    assert_eq!(parse_bookmark(&mismatched_duplicate), None);
}

#[test]
fn parse_bookmark_rejects_out_of_bounds_offsets() {
    let bytes = bookmark_bytes("/Volumes/Share", &["real", "dir"]);

    let mut first_toc = bytes.clone();
    first_toc[DATA_START as usize..DATA_START as usize + 4]
        .copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    assert_eq!(parse_bookmark(&first_toc), None);

    let mut huge_section = bytes.clone();
    huge_section[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_bookmark(&huge_section), None);

    let toc_magic = find_toc_magic(&bytes);
    for value_offset in [toc_magic + 20, toc_magic + 32] {
        let mut bad = bytes.clone();
        bad[value_offset..value_offset + 4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        assert_eq!(parse_bookmark(&bad), None);
    }

    let array = find_item(&bytes, 0x0601);
    let mut bad_offset = bytes.clone();
    bad_offset[array + 8..array + 12].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    assert_eq!(parse_bookmark(&bad_offset), None);

    let string = find_item(&bytes, 0x0101);
    let mut bad_string = bytes;
    bad_string[string..string + 4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    assert_eq!(parse_bookmark(&bad_string), None);
}

#[test]
fn parse_bookmark_rejects_hostile_sizes_and_counts() {
    let bytes = bookmark_bytes("/Volumes/Share", &["real", "dir"]);

    let array = find_item(&bytes, 0x0601);
    let mut huge_length = bytes.clone();
    huge_length[array..array + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_bookmark(&huge_length), None);

    let toc_magic = find_toc_magic(&bytes);
    let mut huge_count = bytes.clone();
    huge_count[toc_magic + 12..toc_magic + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_bookmark(&huge_count), None);

    let mut huge_size = bytes.clone();
    huge_size[toc_magic - 4..toc_magic].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_bookmark(&huge_size), None);

    let mut self_referencing_toc = bytes;
    let next_offset = toc_magic - 4 + 12;
    let current_toc_offset = (toc_magic - 4) as u32 - DATA_START;
    self_referencing_toc[next_offset..next_offset + 4]
        .copy_from_slice(&current_toc_offset.to_le_bytes());
    assert_eq!(parse_bookmark(&self_referencing_toc), None);
}

#[test]
fn resolve_alias_maps_volume_target_onto_local_share() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let share = tmp.path().join("Share");
    fs::create_dir_all(share.join("real/dir")).expect("create target");
    fs::create_dir_all(share.join("links")).expect("create alias folder");
    let alias = share.join("links/x");
    fs::write(&alias, bookmark_bytes("/Volumes/Share", &["real", "dir"])).expect("write alias");

    assert_eq!(
        resolve_alias(&alias),
        AliasTarget::Folder(share.join("real/dir"))
    );

    fs::write(
        &alias,
        bookmark_bytes("/Volumes/Share", &["Volumes", "Share", "real", "dir"]),
    )
    .expect("write full-path alias");
    assert_eq!(
        resolve_alias(&alias),
        AliasTarget::Folder(share.join("real/dir"))
    );

    fs::write(
        &alias,
        bookmark_bytes("/Volumes/Share", &["real", "missing"]),
    )
    .expect("write missing-target alias");
    assert_eq!(resolve_alias(&alias), AliasTarget::Broken);

    fs::write(&alias, b"not a bookmark").expect("write plain file");
    assert_eq!(resolve_alias(&alias), AliasTarget::NotAlias);
}

#[test]
fn resolve_alias_prefers_the_outermost_folder_matching_the_volume_name() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("Share");
    let nested = root.join("real/Share");
    fs::create_dir_all(root.join("real/dir")).expect("create target");
    fs::create_dir_all(nested.join("links")).expect("create alias folder");
    let alias = nested.join("links/x");
    fs::write(&alias, bookmark_bytes("/Volumes/Share", &["real", "dir"])).expect("write alias");

    assert_eq!(
        resolve_alias(&alias),
        AliasTarget::Folder(root.join("real/dir"))
    );
}

#[test]
fn smb_share_name_extracts_the_decoded_share_field() {
    for (name, expected) in [
        ("smb-share:server=nas,share=Projects", Some("Projects")),
        ("smb-share:share=Projects,server=nas", Some("Projects")),
        (
            "smb-share:server=nas,user=me,domain=corp,share=Projects",
            Some("Projects"),
        ),
        (
            "smb-share:share=Team%20Share,server=nas",
            Some("Team Share"),
        ),
        ("smb-share:server=nas,user=me", None),
        ("smb-share:share=", Some("")),
        ("afp-volume:server=nas,share=Projects", None),
        ("smb-share", None),
        ("Projects", None),
    ] {
        assert_eq!(smb_share_name(name).as_deref(), expected, "{name}");
    }
}

#[test]
fn resolve_alias_maps_gvfs_smb_share_onto_the_share_folder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let share = tmp.path().join("gvfs/smb-share:server=nas,share=Projects");
    fs::create_dir_all(share.join("real/dir")).expect("create target");
    fs::create_dir_all(share.join("links")).expect("create alias folder");
    let alias = share.join("links/x");
    fs::write(
        &alias,
        bookmark_bytes("/Volumes/Projects", &["real", "dir"]),
    )
    .expect("write alias");

    assert_eq!(
        resolve_alias(&alias),
        AliasTarget::Folder(share.join("real/dir"))
    );
}

#[test]
fn resolve_alias_rejects_files_that_only_start_with_book() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let notes = tmp.path().join("notes");
    fs::write(&notes, b"bookkeeping notes").expect("write notes");
    assert_eq!(resolve_alias(&notes), AliasTarget::NotAlias);

    let mut short_magic = bookmark_bytes("/Volumes/Share", &["real"]);
    short_magic.truncate(8);
    fs::write(&notes, short_magic).expect("write truncated alias");
    assert_eq!(resolve_alias(&notes), AliasTarget::NotAlias);
}

#[test]
fn resolve_alias_ignores_large_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let large = tempfile::NamedTempFile::new_in(tmp.path()).expect("large file");
    fs::write(large.path(), vec![b'b'; MAX_ALIAS_BYTES as usize]).expect("write large");
    assert_eq!(resolve_alias(large.path()), AliasTarget::NotAlias);
}
