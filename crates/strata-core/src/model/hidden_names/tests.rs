// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt};

use super::*;

const UUID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

#[test]
fn leftovers_are_named_by_prefix_and_suffix() {
    for (name, class) in [
        (HiddenName::Probe, Leftover::Probe),
        (HiddenName::Copy, Leftover::IncompleteCopy),
        (HiddenName::Extraction, Leftover::IncompleteCopy),
        (HiddenName::Replacement, Leftover::MaybeOriginal),
        (HiddenName::Compression, Leftover::MaybeOriginal),
        (HiddenName::Replaced, Leftover::Original),
        (HiddenName::Rename, Leftover::Original),
        (HiddenName::Merge, Leftover::MergeOriginals),
        (HiddenName::Originals, Leftover::Originals),
    ] {
        let fresh = name.fresh();
        assert_eq!(
            (classify(&fresh), foreign_leftover(&fresh)),
            (Some(class), None)
        );
    }
    let check = |s: &str, c, f| {
        let os = OsString::from(s.replace("<uuid>", UUID));
        assert_eq!((classify(&os), foreign_leftover(&os)), (c, f), "{s}");
    };
    for (s, c, f) in [
        (
            ".strata-symlink-<uuid>",
            Some(Leftover::IncompleteCopy),
            None,
        ),
        (
            ".strata-replacement-aB3xY9",
            Some(Leftover::MaybeOriginal),
            None,
        ),
        (
            ".strata-compression-Qw12eR",
            Some(Leftover::IncompleteCopy),
            None,
        ),
        (
            ".strata-copy-0F8FAD5B-D9CB-469F-A165-70867728950E",
            Some(Leftover::IncompleteCopy),
            None,
        ),
        (
            ".nfs000000000000005e000000de",
            None,
            Some(ForeignLeftover::Nfs),
        ),
        (
            ".fuse_hidden0000005f00000001",
            None,
            Some(ForeignLeftover::Fuse),
        ),
        (".__smbfile_sillye6", None, Some(ForeignLeftover::Smb)),
        (
            "notes.txt.ntfs-3g-0000000001",
            None,
            Some(ForeignLeftover::Ntfs3gRenameOver),
        ),
    ] {
        check(s, c, f);
    }
    for bad in [
        ".strata-copy-notes",
        ".strata-x-<uuid>",
        ".strata-copy-<uuid>.txt",
        ".strata-replaced-aB3xY9",
        ".strata-write-123-4.tmp",
        ".Strata-copy-<uuid>",
        ".nfs000000000000005E000000DE",
        ".fuse_hidden0000005f0000001",
        ".__smbfile_sillyxyz",
        "notes.ntfs-3g-000000000a",
        ".ntfs-3g-0000000001",
    ] {
        check(bad, None, None);
    }
    let mut cut = format!(".strata-copy-{UUID}").into_bytes();
    cut[20] = 0xff;
    let raw = OsString::from_vec(cut);
    assert_eq!((classify(&raw), foreign_leftover(&raw)), (None, None));
}
