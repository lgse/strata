// SPDX-License-Identifier: MIT

use super::{
    ArchiveFormat, RenameCause, RenamedItem, TransferReport, TypedPath, validate_basename,
};
use crate::{
    model::{EntryKind, Location},
    test_support::operations::entry,
};

#[test]
fn validates_basenames_and_typed_paths_including_parent_traversal() {
    for bad in [
        "", "  ", "\u{00a0}", ".", "..", "../e", "a/b", "/abs", "nul\0x",
    ] {
        assert!(validate_basename(bad).is_err(), "{bad:?}");
    }
    for ok in [
        "report.txt",
        ".config",
        "résumé",
        " padded ",
        "-draft",
        "a\\b",
    ] {
        assert!(validate_basename(ok).is_ok(), "{ok:?}");
    }

    for (text, is_dir, up, folders, name, folder) in [
        ("note.txt", false, 0, &[][..], "note.txt", false),
        ("docs/", false, 0, &[], "docs", true),
        ("a/b/c/", false, 0, &["a", "b"], "c", true),
        ("a/b", true, 0, &["a"], "b", true),
        ("../../a/b/", false, 2, &["a"], "b", true),
        ("./a/./b", false, 0, &["a"], "b", false),
        ("a/../../b", false, 1, &[], "b", false),
        ("a/b/../c", false, 0, &["a"], "c", false),
    ] {
        let p = TypedPath::parse(text, is_dir, true).expect(text);
        assert_eq!(p.folders, folders, "{text:?}");
        assert_eq!(
            (p.up, p.name.as_str(), p.folder),
            (up, name, folder),
            "{text:?}"
        );
    }

    for (text, msg) in [
        ("", "Enter a name"),
        ("/abs", "Enter a name"),
        ("a//b", "Enter a name"),
        ("a/ /b", "Enter a name"),
        ("..", "That name is reserved"),
        ("a/..", "That name is reserved"),
        ("./", "That name is reserved"),
        ("a/nul\0/b", "Names cannot contain NUL characters"),
    ] {
        assert_eq!(TypedPath::parse(text, false, true), Err(msg), "{text:?}");
    }

    let root = Location::local("/home/user");
    for (text, start, folders) in [
        ("x", Some("/home/user"), &[][..]),
        ("../x", Some("/home"), &[]),
        ("../../../x", None, &[]),
        ("../../home/user/x", Some("/home/user"), &[]),
        ("../user/sub/x", Some("/home/user"), &["sub"]),
        ("../users/x", Some("/home"), &["users"]),
    ] {
        let p = TypedPath::parse(text, false, false)
            .expect(text)
            .within(&root);
        assert_eq!(p.start(&root), start.map(Location::local), "{text:?}");
        assert_eq!(p.folders, folders, "{text:?}");
        assert_eq!(
            p.is_rename_of(false),
            start == Some("/home/user") && folders.is_empty()
        );
    }

    let refused = Err("An existing file can’t become a folder");
    assert_eq!(TypedPath::parse("docs/", false, false), refused);
    assert!(TypedPath::parse("docs/", true, false).is_ok_and(|p| p.is_rename_of(true)));
}

#[test]
fn archive_entry_detection_and_chained_rename_reporting() {
    let local = Location::local("/fixture/photos.zip");
    let remote = Location::uri("sftp://example.com/photos.zip");
    for (loc, kind, exp) in [
        (&local, EntryKind::File, Some(ArchiveFormat::Zip)),
        (
            &local,
            EntryKind::FileSymbolicLink,
            Some(ArchiveFormat::Zip),
        ),
        (&local, EntryKind::Directory, None),
        (&local, EntryKind::DirectorySymbolicLink, None),
        (&local, EntryKind::Other, None),
        (&remote, EntryKind::File, None),
    ] {
        let mut c = entry(loc.clone());
        c.kind = kind;
        assert_eq!(ArchiveFormat::for_entry(&c), exp);
    }

    let item = |req: &str, saved: &str, cause| RenamedItem {
        requested: Location::local(format!("/copy/{req}")),
        saved_as: Location::local(format!("/copy/{saved}")),
        cause,
    };
    let links = [
        item("a:b", "a_b", RenameCause::Invalid),
        item("a_b", "a_b (1)", RenameCause::Alias),
        item("a_b (1)", "a_b (2)", RenameCause::Taken),
    ];
    let other = item("c?d", "c_d", RenameCause::Invalid);
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let mut report = TransferReport {
            renamed: order.map(|i| links[i].clone()).to_vec(),
            ..TransferReport::default()
        };
        report.renamed.push(other.clone());
        report.follow_renames();
        assert_eq!(
            report.renamed,
            [item("a:b", "a_b (2)", RenameCause::Invalid), other.clone()]
        );
    }
}

#[test]
fn follow_renames_preserves_chain_invariants_across_cycles_and_orderings() {
    let item = |req: &str, saved: &str, cause| RenamedItem {
        requested: Location::local(format!("/copy/{req}")),
        saved_as: Location::local(format!("/copy/{saved}")),
        cause,
    };
    let follow = |renamed: Vec<RenamedItem>| {
        let net_flow = |items: &[RenamedItem]| {
            let mut flow = std::collections::HashMap::<Location, isize>::new();
            for chain in items {
                *flow.entry(chain.requested.clone()).or_default() += 1;
                *flow.entry(chain.saved_as.clone()).or_default() -= 1;
            }
            flow.retain(|_, delta| *delta != 0);
            flow
        };
        let expected_flow = net_flow(&renamed);
        let mut report = TransferReport {
            renamed,
            ..TransferReport::default()
        };
        report.follow_renames();
        let first = report.renamed.clone();
        assert_eq!(
            net_flow(&first),
            expected_flow,
            "net rename flow must be conserved"
        );
        // Fixed-point / idempotence and no remaining chainable or self-rename links.
        report.follow_renames();
        assert_eq!(report.renamed, first, "follow_renames must be idempotent");
        for chain in &first {
            assert_ne!(
                chain.requested, chain.saved_as,
                "self-rename left in output"
            );
        }
        for left in &first {
            for right in &first {
                assert_ne!(
                    left.saved_as, right.requested,
                    "unchained adjacent pair left in output: {left:?} -> {right:?}"
                );
            }
        }
        first
    };

    // Issue #3356 reproducer and all 24 permutations of [A->B, B->A, A->C, X->A].
    let cycle_chain = [
        item("a", "b", RenameCause::Taken),
        item("b", "a", RenameCause::Alias),
        item("a", "c", RenameCause::Invalid),
        item("x", "a", RenameCause::TooLong),
    ];
    let expected = [item("x", "c", RenameCause::TooLong)];
    let mut perm = [0, 1, 2, 3];
    loop {
        let input = perm.map(|i| cycle_chain[i].clone()).to_vec();
        assert_eq!(follow(input), expected, "permutation {perm:?}");
        if !next_permutation(&mut perm) {
            break;
        }
    }

    // Pure 2-cycle, 3-cycle, and self-rename cancel completely.
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Taken),
            item("b", "a", RenameCause::Alias),
        ]),
        []
    );
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Taken),
            item("b", "c", RenameCause::Alias),
            item("c", "a", RenameCause::Invalid),
        ]),
        []
    );
    assert_eq!(follow(vec![item("a", "a", RenameCause::Taken)]), []);

    // Longer 3-cycle followed by outgoing/incoming links on the cycle vertex.
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Taken),
            item("b", "c", RenameCause::Alias),
            item("c", "a", RenameCause::Invalid),
            item("a", "d", RenameCause::Taken),
            item("x", "a", RenameCause::TooLong),
        ]),
        [item("x", "d", RenameCause::TooLong)]
    );

    // Nested cycles cancel regardless of edge ordering.
    for order in [[0, 1, 2, 3], [1, 2, 0, 3], [0, 2, 1, 3], [2, 0, 1, 3]] {
        let nested = [
            item("a", "b", RenameCause::Taken),
            item("b", "c", RenameCause::Alias),
            item("c", "b", RenameCause::Invalid),
            item("b", "a", RenameCause::TooLong),
        ];
        assert_eq!(
            follow(order.map(|i| nested[i].clone()).to_vec()),
            [],
            "nested cycle order {order:?}"
        );
    }

    // Self-renames do not hijack the cause of adjacent real renames.
    assert_eq!(
        follow(vec![
            item("a", "a", RenameCause::Taken),
            item("a", "b", RenameCause::Invalid),
        ]),
        [item("a", "b", RenameCause::Invalid)]
    );
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Invalid),
            item("a", "a", RenameCause::Taken),
        ]),
        [item("a", "b", RenameCause::Invalid)]
    );
    assert_eq!(
        follow(vec![
            item("x", "a", RenameCause::TooLong),
            item("a", "a", RenameCause::Taken),
            item("a", "c", RenameCause::Invalid),
        ]),
        [item("x", "c", RenameCause::TooLong)]
    );

    // Duplicate endpoints survive adjacent cycle cancellation without losing chains or causes.
    assert_eq!(
        follow(vec![
            item("a", "c", RenameCause::Invalid),
            item("a", "b", RenameCause::Taken),
            item("b", "a", RenameCause::Alias),
        ]),
        [item("a", "c", RenameCause::Invalid)]
    );
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Taken),
            item("x", "b", RenameCause::TooLong),
            item("b", "a", RenameCause::Alias),
            item("b", "c", RenameCause::Invalid),
        ]),
        [item("x", "c", RenameCause::TooLong)]
    );
    assert_eq!(
        follow(vec![
            item("a", "b", RenameCause::Invalid),
            item("a", "b", RenameCause::Taken),
            item("b", "a", RenameCause::Alias),
        ]),
        [item("a", "b", RenameCause::Invalid)]
    );
}

fn next_permutation(slice: &mut [usize]) -> bool {
    let Some(i) = (0..slice.len().saturating_sub(1))
        .rev()
        .find(|&i| slice[i] < slice[i + 1])
    else {
        return false;
    };
    let j = (i + 1..slice.len())
        .rev()
        .find(|&j| slice[j] > slice[i])
        .expect("pivot guarantees larger suffix element");
    slice.swap(i, j);
    slice[i + 1..].reverse();
    true
}
