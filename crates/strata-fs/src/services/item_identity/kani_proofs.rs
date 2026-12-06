// SPDX-License-Identifier: MIT

//! Symbolic bounded verification proofs for `services::item_identity`
//! (`Attributes::matches`, `Evidence::compare`, `ItemIdentity::{proof, same, unchanged}`).

use rustix::fs::FileType;

use super::{Attributes, Evidence, IdentityTraits, InodeNumbers, ItemIdentity, Proof};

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

fn any_evidence() -> Evidence {
    Evidence {
        device: kani::any(),
        inode: kani::any(),
        kind: any_file_type(),
        birth: any_opt_time(),
        handle: if kani::any() { Some(kani::any()) } else { None },
        attributes: if kani::any() {
            Some(any_attributes())
        } else {
            None
        },
    }
}

fn any_identity() -> ItemIdentity {
    ItemIdentity {
        evidence: any_evidence(),
        traits: any_traits(),
    }
}

fn normalize_birth(evidence: Evidence) -> Evidence {
    Evidence {
        birth: evidence.birth.filter(|&birth| birth != (0, 0)),
        ..evidence
    }
}

#[kani::proof]
fn kani_verify_item_identity_symmetry_and_reflexivity() {
    let a = any_identity();
    let b = any_identity();

    assert_eq!(a.proof(&b), b.proof(&a));
    assert_eq!(a.same(&b), b.same(&a));
    assert_eq!(a.unchanged(&b), b.unchanged(&a));

    assert_ne!(a.proof(&a), Proof::Different);
    assert!(a.unchanged(&a));

    assert_eq!(a.same(&b), a.proof(&b) == Proof::Same);
    if a.proof(&b) == Proof::Same {
        assert!(a.unchanged(&b));
    }
    if a.proof(&b) == Proof::Different {
        assert!(!a.unchanged(&b));
    }
}

#[kani::proof]
fn kani_verify_item_identity_conservative_monotonicity() {
    let a = any_identity();
    let b = any_identity();
    let traits = any_traits();

    let handles_differ = matches!(
        (a.evidence.handle, b.evidence.handle),
        (Some(left), Some(right)) if left != right
    );
    if a.evidence.device != b.evidence.device
        || a.evidence.kind != b.evidence.kind
        || handles_differ
    {
        assert_eq!(a.evidence.compare(traits, &b.evidence), Proof::Different);
        assert_eq!(a.proof(&b), Proof::Different);
        assert!(!a.same(&b));
        assert!(!a.unchanged(&b));
    }

    // Trait combination is commutative and conservative:
    // Renewed overrides Kept, made_up_births ORs, folder_births ANDs.
    let swapped_a = ItemIdentity {
        traits: b.traits,
        ..a
    };
    let swapped_b = ItemIdentity {
        traits: a.traits,
        ..b
    };
    assert_eq!(a.proof(&b), swapped_a.proof(&swapped_b));

    let combined = IdentityTraits {
        numbers: match (a.traits.numbers, b.traits.numbers) {
            (InodeNumbers::Kept, InodeNumbers::Kept) => InodeNumbers::Kept,
            (InodeNumbers::Renewed, _) | (_, InodeNumbers::Renewed) => InodeNumbers::Renewed,
            _ => InodeNumbers::Unknown,
        },
        folder_births: a.traits.folder_births && b.traits.folder_births,
        made_up_births: a.traits.made_up_births || b.traits.made_up_births,
    };
    assert_eq!(a.proof(&b), a.evidence.compare(combined, &b.evidence));
}

#[kani::proof]
fn kani_verify_item_identity_zero_birth_normalization() {
    let a = any_identity();
    let b = any_identity();
    let traits = any_traits();

    let norm_a = ItemIdentity {
        evidence: normalize_birth(a.evidence),
        ..a
    };
    let norm_b = ItemIdentity {
        evidence: normalize_birth(b.evidence),
        ..b
    };

    assert_eq!(
        a.evidence.compare(traits, &b.evidence),
        norm_a.evidence.compare(traits, &norm_b.evidence)
    );
    assert_eq!(a.proof(&b), norm_a.proof(&norm_b));
    assert_eq!(a.same(&b), norm_a.same(&norm_b));
    assert_eq!(a.unchanged(&b), norm_a.unchanged(&norm_b));
}

#[kani::proof]
fn kani_verify_item_identity_renewed_made_up_births_replacement() {
    let mut a = any_identity();
    let mut b = any_identity();

    kani::assume(a.evidence.kind != FileType::Directory);
    kani::assume(b.evidence.kind == a.evidence.kind);
    let ra = any_attributes();
    let ca = any_attributes();
    a.evidence.attributes = Some(ra);
    b.evidence.attributes = Some(ca);

    // At least one side observes Renewed inodes and at least one side has made_up_births.
    kani::assume(
        a.traits.numbers == InodeNumbers::Renewed || b.traits.numbers == InodeNumbers::Renewed,
    );
    kani::assume(a.traits.made_up_births || b.traits.made_up_births);

    let ctime_differ = matches!((ra.ctime, ca.ctime), (Some(l), Some(r)) if l != r);
    if ra.size != ca.size || ra.mtime != ca.mtime || ctime_differ {
        assert_eq!(a.proof(&b), Proof::Different);
        assert!(!a.same(&b));
        assert!(!a.unchanged(&b));
    }
}
