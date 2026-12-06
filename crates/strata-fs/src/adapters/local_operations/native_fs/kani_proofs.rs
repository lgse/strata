// SPDX-License-Identifier: MIT

//! Symbolic bounded verification proofs for `adapters::local_operations::native_fs`
//! (`LocalFileIdentity::eq`, `Recorded::of`, `beside_birth`, `removable`, `compare`,
//! `unchanged`, `birth_reset_folder`).

use rustix::fs::FileType;

use super::{
    Attributes, EntryStat, IdentityTraits, InodeNumbers, LocalFileIdentity, Proof, Recorded,
    beside_birth, birth_reset_folder, compare, removable, unchanged,
};

fn any_file_type() -> FileType {
    match kani::any::<u8>() % 8 {
        0 => FileType::RegularFile,
        1 => FileType::Directory,
        2 => FileType::Symlink,
        3 => FileType::Fifo,
        4 => FileType::Socket,
        5 => FileType::CharacterDevice,
        6 => FileType::BlockDevice,
        _ => FileType::Unknown,
    }
}

fn any_inode_numbers() -> InodeNumbers {
    match kani::any::<u8>() % 3 {
        0 => InodeNumbers::Kept,
        1 => InodeNumbers::Renewed,
        _ => InodeNumbers::Unknown,
    }
}

fn any_traits() -> IdentityTraits {
    IdentityTraits {
        numbers: any_inode_numbers(),
        folder_births: kani::any(),
        made_up_births: kani::any(),
    }
}

fn any_opt_time() -> Option<(i64, u32)> {
    match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some((0, 0)),
        _ => Some((kani::any(), kani::any())),
    }
}

fn any_identity() -> LocalFileIdentity {
    LocalFileIdentity {
        device: kani::any(),
        inode: kani::any(),
        kind: any_file_type(),
        birth: any_opt_time(),
        handle: if kani::any() { Some(kani::any()) } else { None },
    }
}

fn any_attributes() -> Attributes {
    Attributes {
        size: kani::any(),
        mtime: (kani::any(), kani::any()),
        ctime: if kani::any() {
            Some((kani::any(), kani::any()))
        } else {
            None
        },
    }
}

fn any_entry_stat() -> EntryStat {
    let identity = any_identity();
    EntryStat {
        identity,
        kind: identity.kind,
        mode: kani::any(),
        nlink: kani::any(),
        size: kani::any(),
        blocks: kani::any(),
        atime: (kani::any(), kani::any()),
        mtime: (kani::any(), kani::any()),
        ctime: (kani::any(), kani::any()),
        uid: kani::any(),
        gid: kani::any(),
    }
}

fn normalize_identity(identity: LocalFileIdentity) -> LocalFileIdentity {
    LocalFileIdentity {
        birth: identity.birth.filter(|&birth| birth != (0, 0)),
        ..identity
    }
}

fn normalize_stat(stat: EntryStat) -> EntryStat {
    EntryStat {
        identity: normalize_identity(stat.identity),
        ..stat
    }
}

#[kani::proof]
fn kani_verify_native_fs_monotonicity_and_zero_birth() {
    let recorded = Recorded {
        identity: any_identity(),
        attributes: if kani::any() {
            Some(any_attributes())
        } else {
            None
        },
    };
    let current = any_entry_stat();
    let traits = any_traits();
    let folder_reset: bool = kani::any();

    let handles_differ = matches!(
        (recorded.identity.handle, current.identity.handle),
        (Some(left), Some(right)) if left != right
    );
    if recorded.identity.device != current.identity.device
        || recorded.identity.kind != current.identity.kind
        || handles_differ
    {
        assert_eq!(
            compare(traits, recorded.identity, recorded.attributes, &current),
            Proof::Different
        );
        assert!(!unchanged(
            traits,
            recorded.identity,
            recorded.attributes,
            &current
        ));
        assert!(!removable(recorded, &current, || traits, folder_reset));
    }

    // (0, 0) birth must be treated identically to None across every predicate.
    let norm_rec = Recorded {
        identity: normalize_identity(recorded.identity),
        attributes: recorded.attributes,
    };
    let norm_cur = normalize_stat(current);

    assert_eq!(
        recorded.identity == current.identity,
        norm_rec.identity == norm_cur.identity
    );
    assert_eq!(
        beside_birth(recorded.identity, recorded.attributes),
        beside_birth(norm_rec.identity, norm_rec.attributes)
    );
    assert_eq!(
        birth_reset_folder(traits, recorded.identity, &current),
        birth_reset_folder(traits, norm_rec.identity, &norm_cur)
    );
    assert_eq!(
        unchanged(traits, recorded.identity, recorded.attributes, &current),
        unchanged(traits, norm_rec.identity, norm_rec.attributes, &norm_cur)
    );
    assert_eq!(
        removable(recorded, &current, || traits, folder_reset),
        removable(norm_rec, &norm_cur, || traits, folder_reset)
    );
}

#[kani::proof]
fn kani_verify_native_fs_made_up_births_replacement_rejected() {
    let recorded_stat = any_entry_stat();
    kani::assume(matches!(
        recorded_stat.kind,
        FileType::RegularFile | FileType::Symlink
    ));

    // CIFS without serverino: inode numbers are renewed and births are made up,
    // while a replaced entry retains the cached (device, inode, birth, handle).
    let traits = IdentityTraits {
        numbers: InodeNumbers::Renewed,
        folder_births: kani::any(),
        made_up_births: true,
    };
    let folder_reset: bool = kani::any();

    let mut current_stat = any_entry_stat();
    current_stat.identity = recorded_stat.identity;
    current_stat.kind = recorded_stat.kind;

    let mutated = current_stat.size != recorded_stat.size
        || current_stat.mtime != recorded_stat.mtime
        || current_stat.ctime != recorded_stat.ctime;
    kani::assume(mutated);

    let recorded = Recorded::of(&recorded_stat);
    assert!(!removable(recorded, &current_stat, || traits, folder_reset));
}

#[kani::proof]
fn kani_verify_native_fs_birth_reset_folder_no_wildcard() {
    let traits = any_traits();
    let recorded_id = any_identity();
    let current = any_entry_stat();

    if birth_reset_folder(traits, recorded_id, &current) {
        assert!(!traits.folder_births);
        assert_eq!(recorded_id.kind, FileType::Directory);
        assert_eq!(current.identity.kind, FileType::Directory);
        assert_eq!(current.identity.device, recorded_id.device);
        assert_eq!(current.identity.inode, recorded_id.inode);
        assert!(
            recorded_id
                .handle
                .zip(current.identity.handle)
                .is_none_or(|(left, right)| left == right)
        );
        assert!(recorded_id.birth.is_some_and(|birth| birth != (0, 0)));
        assert!(current.identity.birth.is_some_and(|birth| birth != (0, 0)));
    }

    // A folder on a !folder_births mount (e.g. exFAT) whose inode changed must
    // never be considered removable, even with folder_reset = true.
    let recorded = Recorded {
        identity: recorded_id,
        attributes: None,
    };
    if recorded_id.kind == FileType::Directory
        && !traits.folder_births
        && current.identity.inode != recorded_id.inode
    {
        assert!(!removable(recorded, &current, || traits, true));
    }

    // Conversely, a genuine birth-reset folder (same device, kind, inode, compatible
    // handle, non-zero births on !folder_births) is recognized as removable when
    // folder_reset = true.
    if !traits.folder_births
        && recorded_id.kind == FileType::Directory
        && current.identity.kind == FileType::Directory
        && current.identity.device == recorded_id.device
        && current.identity.inode == recorded_id.inode
        && recorded_id
            .handle
            .zip(current.identity.handle)
            .is_none_or(|(left, right)| left == right)
        && recorded_id.birth.is_some_and(|birth| birth != (0, 0))
        && current.identity.birth.is_some_and(|birth| birth != (0, 0))
    {
        assert!(birth_reset_folder(traits, recorded_id, &current));
        assert!(removable(recorded, &current, || traits, true));
    }
}
