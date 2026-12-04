// SPDX-License-Identifier: MIT

use super::{
    CrossVolumeDropStrategy, DropActionInput, DropCommit, DropOverride, TransferKind,
    VolumeIdentity, VolumeRelation, drop_commit, transferable_drop_sources, volume_relation,
};
use crate::model::Location;

fn id(fs: &str, backend: &str) -> VolumeIdentity {
    VolumeIdentity {
        filesystem_id: fs.into(),
        backend: backend.into(),
    }
}

#[test]
fn volume_relation_drop_commit_and_strategy_parsing() {
    let (d1, d2) = (id("dev:1", "file"), id("dev:2", "file"));
    assert_eq!(volume_relation(Some(&d1), &[]), VolumeRelation::Unknown);
    assert_eq!(
        volume_relation(None, &[Some(d1.clone())]),
        VolumeRelation::Unknown
    );
    assert_eq!(
        volume_relation(Some(&d1), &[Some(d1.clone()), None]),
        VolumeRelation::Unknown
    );
    assert_eq!(
        volume_relation(Some(&d1), &[Some(d1.clone())]),
        VolumeRelation::Same
    );
    assert_eq!(
        volume_relation(Some(&d1), &[Some(d1.clone()), Some(d2)]),
        VolumeRelation::Different
    );
    assert_eq!(
        volume_relation(Some(&id("same", "file")), &[Some(id("same", "trash"))]),
        VolumeRelation::Different
    );

    use CrossVolumeDropStrategy::{Ask, Copy, Move};
    use DropOverride::{ForceCopy, ForceMove, None as NoOverride};
    use VolumeRelation::{Different, Same, Unknown};
    let ask = |volume| DropCommit::Ask {
        default: TransferKind::Copy,
        volume,
    };
    for ((can_copy, can_move), volume, override_with, strategy, expected) in [
        ((true, true), Same, NoOverride, Copy, DropCommit::Move),
        ((true, true), Different, NoOverride, Ask, ask(Different)),
        ((true, true), Unknown, NoOverride, Ask, ask(Unknown)),
        ((true, true), Different, NoOverride, Copy, DropCommit::Copy),
        ((true, true), Different, NoOverride, Move, DropCommit::Move),
        ((true, true), Different, ForceCopy, Move, DropCommit::Copy),
        ((true, true), Different, ForceMove, Copy, DropCommit::Move),
        ((true, true), Same, ForceCopy, Move, DropCommit::Copy),
        ((true, false), Different, ForceMove, Ask, DropCommit::Copy),
        ((false, true), Different, ForceCopy, Ask, DropCommit::Move),
        (
            (false, false),
            Same,
            NoOverride,
            Copy,
            DropCommit::Forbidden,
        ),
    ] {
        let got = drop_commit(DropActionInput {
            can_copy,
            can_move,
            volume,
            override_with,
            strategy,
        });
        assert_eq!(
            (got, got.transfer_kind()),
            (expected, expected.transfer_kind())
        );
    }

    for (raw, exp) in [
        ("always-copy", Copy),
        ("always-move", Move),
        ("always-ask", Ask),
        ("unknown", Ask),
    ] {
        assert_eq!(CrossVolumeDropStrategy::parse(raw), exp);
    }
}

#[test]
fn transferable_drop_sources_filters_self_same_parent_and_descendants() {
    let src = Location::local("/fixture/source");
    for dest in ["/fixture", "/fixture/source", "/fixture/source/nested"] {
        assert!(
            transferable_drop_sources(&Location::local(dest), std::slice::from_ref(&src))
                .is_empty()
        );
    }
    assert_eq!(
        transferable_drop_sources(&Location::local("/elsewhere"), std::slice::from_ref(&src)),
        vec![src]
    );
    assert!(transferable_drop_sources(&Location::local("/fixture"), &[]).is_empty());

    let dest = Location::local("/fixture/a/nested");
    let (first, second) = (
        Location::local("/fixture/b/first"),
        Location::local("/fixture/c/second"),
    );
    let mixed = [
        Location::local("/fixture/a/nested/here"),
        Location::local("/fixture/a"),
        first.clone(),
        dest.clone(),
        Location::uri("file:///fixture/a/nested/also"),
        second.clone(),
    ];
    assert_eq!(
        transferable_drop_sources(&dest, &mixed),
        vec![first, second]
    );
}
