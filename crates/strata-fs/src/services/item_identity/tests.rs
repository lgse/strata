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
fn an_item_edited_in_place_could_still_be_itself_but_a_replacement_could_not() {
    let kept = tr(InodeNumbers::Kept, true, false);
    let ren = tr(InodeNumbers::Renewed, true, false);
    let smb = tr(InodeNumbers::Renewed, true, true);
    let edited = |e: Evidence| Evidence {
        attributes: Some(Attributes {
            size: 6,
            mtime: (91, 0),
            ..ATTRS
        }),
        ..e
    };
    let link = Evidence {
        kind: FileType::Symlink,
        ..no_b(FILE)
    };
    for (traits, recorded, now, could_be) in [
        (kept, FILE, edited(FILE), true),
        (kept, FILE, renum(FILE), false),
        (kept, FILE, reborn(FILE), false),
        (ren, no_b(FILE), no_b(renum(FILE)), true),
        (ren, no_b(FILE), edited(no_b(FILE)), true),
        (ren, no_b(FILE), edited(no_b(renum(FILE))), false),
        (ren, no_b(FOLDER), no_b(renum(FOLDER)), true),
        (ren, no_b(FILE), link, false),
        (smb, no_b(FILE), edited(no_b(FILE)), false),
    ] {
        let (recorded, now) = (
            ItemIdentity {
                evidence: recorded,
                traits,
            },
            ItemIdentity {
                evidence: now,
                traits,
            },
        );
        assert_eq!(recorded.could_be(&now), could_be, "{traits:?} {now:?}");
    }
}
