// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    fs,
    rc::Rc,
    time::{Duration, Instant},
};

use super::*;
use crate::{model::Location, services::VolumeRelation, test_support::PrivateContext};

fn resolve_on_private_context(
    query: &DropVolumeQuery,
    deadline: Duration,
) -> (Option<DropVolumeLookup>, bool) {
    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| {
        let res = Rc::new(RefCell::new(None));
        let sink = res.clone();
        let vols = lookup_drop_volumes(query, move |l| {
            *sink.borrow_mut() = Some(l);
        });
        let pending = matches!(vols, DropVolumes::Pending(_));
        let started = Instant::now();
        while res.borrow().is_none() && started.elapsed() < deadline {
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(vols);
        (res.take(), pending)
    })
    .expect("ctx")
}

#[test]
fn drop_volume_resolution_symlinks_aliases_and_pending_lifecycle() {
    use crate::services::{
        CrossVolumeDropStrategy, DropActionInput, DropCommit, DropOverride, drop_commit,
    };

    // Query deduplication & mount-point source parent preservation.
    let root = tempfile::tempdir().expect("dir");
    let q = DropVolumeQuery::new(
        &Location::local(root.path().join("dest")),
        &[
            Location::local(root.path().join("a/1")),
            Location::local(root.path().join("a/2")),
            Location::local(root.path().join("b/3")),
        ],
    );
    assert_eq!(
        q.source_parents,
        vec![
            Location::local(root.path().join("a")),
            Location::local(root.path().join("b"))
        ]
    );

    let mounts = MountTable::parse(
        "1 0 0:1 / / rw - ext4 /dev/root rw\n2 1 8:17 / /media/USB rw - vfat /dev/sdb1 rw\n",
    );
    assert_eq!(
        DropVolumeQuery::with_mounts(
            &Location::local("/home"),
            &[Location::local("/media/USB")],
            &mounts
        )
        .source_parents,
        vec![Location::local("/media/USB")]
    );

    // Same-volume local, file:// URI, missing, unreachable remote, and ancestor walk.
    let (left, right) = (root.path().join("left"), root.path().join("right"));
    fs::create_dir(&left).expect("d");
    fs::create_dir(&right).expect("d");
    let file = right.join("file");
    fs::write(&file, b"x").expect("f");
    let (local, pending) = resolve_on_private_context(
        &DropVolumeQuery::new(&Location::local(&left), &[Location::local(&file)]),
        Duration::from_secs(5),
    );
    assert!(pending && local.expect("l").relation == VolumeRelation::Same);

    let file_uri = Location::uri(gio::File::for_path(&file).uri().to_string());
    let (mixed, _) = resolve_on_private_context(
        &DropVolumeQuery::new(
            &Location::local(root.path()),
            std::slice::from_ref(&file_uri),
        ),
        Duration::from_secs(5),
    );
    assert_eq!(mixed.expect("m").relation, VolumeRelation::Same);

    let (missing, _) = resolve_on_private_context(
        &DropVolumeQuery::new(
            &Location::local(root.path().join("missing")),
            &[Location::local(&file)],
        ),
        Duration::from_secs(5),
    );
    assert_eq!(missing.expect("m").relation, VolumeRelation::Unknown);
    let (remote, _) = resolve_on_private_context(
        &DropVolumeQuery::new(
            &Location::uri("sftp://strata-volume-test.invalid/nowhere"),
            &[Location::local("/tmp")],
        ),
        REMOTE_QUERY_TIMEOUT + Duration::from_secs(3),
    );
    assert_eq!(remote.expect("r").relation, VolumeRelation::Unknown);
    assert_eq!(
        restore_volume_relation(
            &Location::local(root.path().join("src")),
            &Location::local(root.path().join("new/dir/f.txt"))
        ),
        VolumeRelation::Same
    );

    // Cross-device symlinks (dest symlink -> Different; source symlink stays on parent -> Same).
    if let Some((home, stick)) = crate::test_support::distinct_device_dirs("volume_xdev") {
        let (src_f, stick_f, dest_d) = (
            home.path().join("f"),
            stick.path().join("f"),
            home.path().join("d"),
        );
        fs::write(&src_f, b"x").expect("w");
        fs::write(&stick_f, b"x").expect("w");
        fs::create_dir(&dest_d).expect("d");
        let (usb_link, file_link) = (home.path().join("usb"), home.path().join("link"));
        std::os::unix::fs::symlink(stick.path(), &usb_link).expect("s");
        std::os::unix::fs::symlink(&stick_f, &file_link).expect("s");
        assert_eq!(
            resolve_on_private_context(
                &DropVolumeQuery::new(&Location::local(&usb_link), &[Location::local(&src_f)]),
                Duration::from_secs(5)
            )
            .0
            .expect("d")
            .relation,
            VolumeRelation::Different
        );
        assert_eq!(
            resolve_on_private_context(
                &DropVolumeQuery::new(&Location::local(&dest_d), &[Location::local(&file_link)]),
                Duration::from_secs(5)
            )
            .0
            .expect("s")
            .relation,
            VolumeRelation::Same
        );
        assert_eq!(
            restore_volume_relation(
                &Location::local(&src_f),
                &Location::local(usb_link.join("p"))
            ),
            VolumeRelation::Different
        );
        assert_eq!(
            restore_volume_relation(
                &Location::local(&file_link),
                &Location::local(home.path().join("p"))
            ),
            VolumeRelation::Same
        );
    }

    // Network mount alias preserves identity & drop_commit policy.
    let (nas, alias) = (root.path().join("nas"), root.path().join("alias"));
    fs::create_dir_all(nas.join("a")).expect("d");
    fs::create_dir(nas.join("b")).expect("d");
    fs::write(nas.join("a/file"), b"x").expect("f");
    std::os::unix::fs::symlink(&nas, &alias).expect("s");
    let mp = nas
        .to_str()
        .expect("u")
        .replace('\\', "\\134")
        .replace(' ', "\\040");
    let nmounts = MountTable::parse(format!(
        "1 0 0:1 / / rw - ext4 /dev/root rw\n2 1 0:2 / {mp} rw - nfs4 fixture rw\n"
    ));
    let al = resolve_on_private_context(
        &DropVolumeQuery::with_mounts(
            &Location::local(alias.join("b")),
            &[Location::local(nas.join("a/file"))],
            &nmounts,
        ),
        Duration::from_secs(5),
    )
    .0
    .expect("a");
    assert_eq!(al.relation, VolumeRelation::Same);
    assert_eq!(
        drop_commit(DropActionInput {
            can_copy: true,
            can_move: true,
            volume: al.relation,
            override_with: DropOverride::None,
            strategy: CrossVolumeDropStrategy::Ask
        }),
        DropCommit::Move
    );

    // Reentrant drop inside callback, cancelled lookup suppression, & timeout partial completion.
    let ctx = PrivateContext::new();
    let dir_uri = Location::uri(gio::File::for_path(root.path()).uri().to_string());
    ctx.with_thread_default(|| {
        let slot: Rc<RefCell<Option<DropVolumes>>> = Rc::default();
        let rel = Rc::new(RefCell::new(None));
        let (s, r) = (slot.clone(), rel.clone());
        *slot.borrow_mut() = Some(lookup_drop_volumes(
            &DropVolumeQuery::new(&dir_uri, &[file_uri]),
            move |l| {
                s.borrow_mut().take();
                *r.borrow_mut() = Some(l.relation);
            },
        ));
        let t = Instant::now();
        while rel.borrow().is_none() && t.elapsed() < Duration::from_secs(5) {
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(rel.take(), Some(VolumeRelation::Same));

        let p2 = PendingVolumeLookup::start(&[&Location::local(root.path())], Box::new(|_| {}));
        let st = p2.state.clone();
        drop(p2);
        let t = Instant::now();
        while Rc::strong_count(&st) > 1 && t.elapsed() < REMOTE_QUERY_TIMEOUT / 2 {
            ctx.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(Rc::strong_count(&st), 1);
    })
    .expect("ctx");

    let reported = Rc::new(RefCell::new(Vec::new()));
    let sink = reported.clone();
    let state = Rc::new(RefCell::new(PendingState {
        identities: vec![None, None],
        remaining: 2,
        on_ready: Some(Box::new(move |l| sink.borrow_mut().push(l))),
        waiting: vec![],
        timer: None,
    }));
    let dest = VolumeIdentity {
        filesystem_id: "l1".into(),
        backend: "sftp".into(),
    };
    PendingState::resolve(&state, 0, Some(dest.clone()));
    PendingState::finish(&state);
    PendingState::resolve(&state, 1, Some(dest));
    assert!(
        reported.borrow().len() == 1 && reported.borrow()[0].relation == VolumeRelation::Unknown
    );
}

#[test]
fn navigation_lookups_read_the_mount_table_the_watcher_published() {
    crate::test_support::isolated_test(
        "adapters::volume::tests::navigation_lookups_read_the_mount_table_the_watcher_published",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let share = root.path().join("share");
            let check = || {
                with_mount_snapshot(|s| {
                    (
                        s.table.is_remote_share(&share.join("f")),
                        s.table.has_mount_inside(root.path()),
                    )
                })
            };
            mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n900 1 0:90 / {} rw - nfs4 s:/e rw\n",
                share.display()
            ))));
            assert_eq!(check(), (true, true));
            mount_watch::publish_for_isolated_test(Some(MountTable::parse(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n",
            )));
            assert_eq!(check(), (false, false));
        },
    );
}
