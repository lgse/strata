// SPDX-License-Identifier: MIT

use rustix::fs::FileType;

use super::{Attributes, Evidence, IdentityTraits, InodeNumbers, ItemIdentity};

fn tr(numbers: InodeNumbers, folder_births: bool, made_up_births: bool) -> IdentityTraits {
    IdentityTraits {
        numbers,
        folder_births,
        made_up_births,
    }
}

const FOLDER: Evidence = Evidence {
    device: 7,
    inode: 10,
    kind: FileType::Directory,
    birth: Some((100, 0)),
    handle: None,
    attributes: None,
};
const ATTRS: Attributes = Attributes {
    size: 5,
    mtime: (90, 0),
    ctime: Some((95, 0)),
};
const FILE: Evidence = Evidence {
    kind: FileType::RegularFile,
    attributes: Some(ATTRS),
    ..FOLDER
};

fn renum(e: Evidence) -> Evidence {
    Evidence { inode: 11, ..e }
}
fn reborn(e: Evidence) -> Evidence {
    Evidence {
        birth: Some((200, 0)),
        ..e
    }
}
fn no_b(e: Evidence) -> Evidence {
    Evidence { birth: None, ..e }
}
fn hdl(e: Evidence, h: u64) -> Evidence {
    Evidence {
        handle: Some(h),
        ..e
    }
}
fn chg(e: Evidence) -> Evidence {
    Evidence {
        attributes: e.attributes.map(|a| Attributes {
            ctime: Some((120, 0)),
            ..a
        }),
        ..e
    }
}

#[test]
fn an_item_is_known_again_only_by_what_its_mount_proves() {
    let kept = tr(InodeNumbers::Kept, true, false);
    let ren = tr(InodeNumbers::Renewed, true, false);
    let exfat = tr(InodeNumbers::Renewed, false, false);
    let unk = tr(InodeNumbers::Unknown, true, false);
    let smb = tr(InodeNumbers::Renewed, true, true);
    let smb_srv = tr(InodeNumbers::Kept, true, true);
    let resized = Evidence {
        attributes: Some(Attributes { size: 6, ..ATTRS }),
        ..renum(FILE)
    };
    let zero_b = Evidence {
        birth: Some((0, 0)),
        ..FOLDER
    };

    let eq = |t1, e1, e2, t2, same: bool, unch: bool| {
        let (a, b) = (
            ItemIdentity {
                evidence: e1,
                traits: t1,
            },
            ItemIdentity {
                evidence: e2,
                traits: t2,
            },
        );
        assert_eq!(
            (a.same(&b), b.same(&a), a.unchanged(&b)),
            (same, same, unch)
        );
    };

    eq(kept, FOLDER, FOLDER, kept, true, true);
    eq(kept, FOLDER, reborn(FOLDER), kept, false, false);
    eq(kept, FOLDER, renum(FOLDER), kept, false, false);
    eq(ren, FOLDER, renum(FOLDER), ren, true, true);
    eq(ren, FOLDER, reborn(renum(FOLDER)), ren, false, false);
    eq(ren, no_b(FILE), no_b(renum(FILE)), ren, true, true);
    eq(ren, no_b(FILE), no_b(resized), ren, false, false);
    eq(ren, no_b(FOLDER), no_b(renum(FOLDER)), ren, false, false);
    eq(ren, zero_b, renum(zero_b), ren, false, false);
    eq(ren, no_b(FOLDER), FOLDER, ren, false, true);
    eq(ren, zero_b, FOLDER, ren, false, true);
    eq(ren, no_b(FOLDER), no_b(FOLDER), ren, false, true);
    eq(exfat, FOLDER, renum(FOLDER), exfat, false, false);
    eq(exfat, FILE, renum(FILE), exfat, true, true);
    eq(exfat, FILE, resized, exfat, false, false);
    eq(unk, FOLDER, renum(FOLDER), unk, false, false);
    eq(unk, no_b(FOLDER), no_b(FOLDER), unk, true, true);
    eq(kept, FOLDER, renum(FOLDER), ren, true, true);
    eq(ren, FILE, chg(renum(FILE)), ren, true, true);
    eq(smb, FILE, renum(FILE), smb, true, true);
    eq(smb, FILE, chg(FILE), smb, false, false);
    eq(smb_srv, FILE, renum(FILE), smb_srv, false, false);
    eq(smb_srv, FILE, chg(renum(FILE)), smb, false, false);
    eq(
        kept,
        hdl(no_b(FILE), 1),
        hdl(no_b(FILE), 2),
        kept,
        false,
        false,
    );
    eq(
        kept,
        hdl(no_b(FILE), 1),
        hdl(no_b(FILE), 1),
        kept,
        true,
        true,
    );
    eq(kept, hdl(no_b(FILE), 1), no_b(FILE), kept, true, true);
    eq(
        kept,
        FOLDER,
        Evidence {
            device: 8,
            ..FOLDER
        },
        kept,
        false,
        false,
    );
    eq(
        ren,
        FILE,
        Evidence {
            kind: FileType::Symlink,
            ..FILE
        },
        ren,
        false,
        false,
    );
}

#[test]
fn shelf_requires_object_evidence_on_volumes_that_renumber_entries() {
    use crate::services::{ExpectedSource, Proof, SourceIdentity};
    let file = |evidence| ExpectedSource {
        key: crate::model::Location::local("/volume/report"),
        folder: false,
        link: false,
        identity: SourceIdentity::Native(ItemIdentity {
            traits: tr(InodeNumbers::Renewed, true, false),
            evidence,
        }),
    };
    let weak = file(no_b(FILE));
    assert!(!weak.verified());
    assert_eq!(weak.proof(&file(renum(no_b(FILE)))), Proof::Unproven);
    // On vfat a different file can occupy the same creation-time tick.
    let replacement = Evidence {
        attributes: Some(Attributes { size: 23, ..ATTRS }),
        ..renum(FILE)
    };
    let staged = file(FILE);
    assert_eq!(staged.proof(&file(replacement)), Proof::Unproven);
    assert_eq!(staged.proof(&file(renum(FILE))), Proof::Unproven);
    assert_eq!(staged.proof(&file(reborn(FILE))), Proof::Different);
    assert!(!staged.verified());
    let held = file(hdl(FILE, 1));
    assert_eq!(held.proof(&file(hdl(renum(chg(FILE)), 1))), Proof::Same);
    assert_eq!(held.proof(&file(hdl(FILE, 2))), Proof::Different);
}
