// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;

fn context_for(home_trash: &Path, uid: u32, mount_point: &Path) -> RestoreContext {
    RestoreContext {
        home_trash_root: home_trash.to_path_buf(),
        uid,
        mounts: MountTable::parse(format!(
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n22 1 8:2 / {} rw - ext4 /dev/sdb1 rw\n",
            mount_point.display()
        )),
    }
}

fn make_trash(path: PathBuf) -> PathBuf {
    fs::create_dir_all(path.join("files")).expect("files");
    fs::create_dir_all(path.join("info")).expect("info");
    path
}

#[test]
fn trash_paths_follow_the_freedesktop_layouts() {
    for (encoded, decoded) in [
        ("/home/user/My%20File.txt", Some("/home/user/My File.txt")),
        (
            "Documents/%2e%2e/%2e%2e/etc/passwd",
            Some("Documents/../../etc/passwd"),
        ),
        ("", None),
        ("   ", None),
        ("%00", None),
    ] {
        assert_eq!(
            decode_trashinfo_path(encoded),
            decoded.map(PathBuf::from),
            "{encoded:?}"
        );
    }

    for (root, topdir, tree) in [
        (
            "/media/usb/.Trash-1000",
            "/media/usb",
            "/media/usb/.Trash-1000",
        ),
        ("/media/usb/.Trash/1000", "/media/usb", "/media/usb/.Trash"),
        (
            "/home/user/.local/share/Trash",
            "/home/user/.local/share",
            "/home/user/.local/share/Trash",
        ),
    ] {
        let root = Path::new(root);
        assert_eq!(topdir_for_trash_root(root), Some(Path::new(topdir)));
        assert_eq!(trash_tree_root(root), Path::new(tree));
    }

    for (path, root, info) in [
        (
            "/media/usb/.Trash-1000/files/report.txt",
            Some("/media/usb/.Trash-1000"),
            Some("/media/usb/.Trash-1000/info/report.txt.trashinfo"),
        ),
        ("/media/usb/.Trash-1000/info/report.txt", None, None),
        ("/media/usb/Documents/report.txt", None, None),
    ] {
        let path = Path::new(path);
        let root = root.map(PathBuf::from);
        assert_eq!(trash_root_from_files_path(path), root, "{path:?}");
        let item = trash_item_from_files_path(path)
            .map(|item| (item.trash_root, item.source_path, item.trash_info));
        let expected = root.map(|root| (root, path.to_path_buf(), info.map(PathBuf::from)));
        assert_eq!(item, expected, "{path:?}");
    }

    for (path, normalized) in [
        ("/media/usb/./docs/a.txt", Some("/media/usb/docs/a.txt")),
        ("/media/usb/../../etc/passwd", None),
        ("/media/usb/docs/../../../etc/passwd", None),
        ("media/usb/docs/a.txt", None),
    ] {
        assert_eq!(
            lexically_normalize(Path::new(path)),
            normalized.map(PathBuf::from),
            "{path}"
        );
    }
}

#[test]
fn valid_plans_and_escape_or_mount_rejections() {
    // Valid plans for per-user volume trash and home trash.
    let fixture = tempfile::tempdir().expect("fixture");
    let mount = fixture.path().canonicalize().expect("canon");
    let uid = 1000;
    fs::create_dir_all(mount.join("Documents")).expect("docs");
    let vol = make_trash(mount.join(format!(".Trash-{uid}")));
    let shared = make_trash(mount.join(".Trash").join(uid.to_string()));
    let ctx = context_for(&mount.join("home-trash"), uid, &mount);
    let src = vol.join("files/report.txt");
    fs::write(&src, b"ok").expect("w");
    let shared_src = shared.join("files/payload");
    fs::write(&shared_src, b"bad").expect("w");
    for (source, root, orig) in [
        (&src, &vol, PathBuf::from("Documents/report.txt")),
        (&src, &vol, mount.join("Documents/report.txt")),
        (&shared_src, &shared, PathBuf::from("Documents/report.txt")),
    ] {
        let plan = plan_restore_from_known_paths(source, &orig, root, None, &ctx).expect("plan");
        assert!(
            plan.destination == mount.join("Documents/report.txt") && plan.allowed_root == mount,
            "{root:?}, {orig:?}: {plan:?}"
        );
    }
    let xdg = mount.join("xdg-data");
    let home_trash = make_trash(xdg.join("Trash"));
    fs::write(home_trash.join("files/r.txt"), b"ok").expect("w");
    fs::create_dir_all(xdg.join("Documents")).expect("d");
    let plan = plan_restore_from_known_paths(
        &home_trash.join("files/r.txt"),
        Path::new("Documents/r.txt"),
        &home_trash,
        None,
        &context_for(&home_trash, uid, &mount),
    )
    .expect("home");
    assert_eq!(plan.destination, xdg.join("Documents/r.txt"));

    // Security rejections: escapes, traversal, %2e%2e, sibling prefix, missing/non-dir/symlink parent, trash target, empty mounts, nested bind/btrfs mounts.
    fs::write(mount.join("not-a-folder"), b"f").expect("f");
    fs::create_dir_all(mount.join("pictures")).expect("p");
    symlink(mount.join("pictures"), mount.join("Documents/nested")).expect("s");
    let check_rej = |s: &Path, r: &Path, orig: PathBuf, needle: &str| {
        let err =
            plan_restore_from_known_paths(s, &orig, r, None, &ctx).expect_err(&format!("{orig:?}"));
        assert!(
            err.message().contains(needle),
            "{orig:?}: {}",
            err.message()
        );
    };
    for (orig, needle) in [
        (
            PathBuf::from("/home/victim/.config/p.desktop"),
            "outside the trash volume",
        ),
        (PathBuf::from("../../home/victim/.ssh/authorized_keys"), ""),
        (
            decode_trashinfo_path("%2e%2e/%2e%2e/etc/passwd").expect("d"),
            "",
        ),
        (mount.join("Documents/../../../etc/passwd"), "invalid"),
        (
            PathBuf::from(format!("{}-evil/payload", mount.display())),
            "",
        ),
        (
            mount.join("gone/nested/r.txt"),
            "parent folder no longer exists",
        ),
        (
            mount.join("not-a-folder/r.txt"),
            "parent folder no longer exists",
        ),
        (PathBuf::from("Documents/nested/inner.txt"), "symlink"),
    ] {
        check_rej(&src, &vol, orig, needle);
    }
    check_rej(
        &shared_src,
        &shared,
        mount.join(".Trash/2000/files/r.txt"),
        "inside the trash directory",
    );
    assert!(!mount.join("pictures/inner.txt").exists());

    let empty_ctx = RestoreContext {
        home_trash_root: mount.join("home-trash"),
        uid,
        mounts: MountTable::parse(""),
    };
    assert!(
        plan_restore_from_known_paths(&src, Path::new("Documents/r.txt"), &vol, None, &empty_ctx)
            .expect_err("e")
            .message()
            .contains("mount table is unavailable")
    );

    let nested = mount.join("nested");
    fs::create_dir(&nested).expect("d");
    let dest = nested.join("report");
    for (fs_type, home_root) in [("ext4", mount.join("home-trash")), ("btrfs", vol.clone())] {
        let nctx = RestoreContext {
            home_trash_root: home_root,
            uid,
            mounts: MountTable::parse(format!(
                "1 0 8:1 / / rw - {fs_type} /dev/root rw\n2 1 8:1 / {} rw - {fs_type} /dev/root rw\n3 2 8:1 /orig {} rw - {fs_type} /dev/root rw\n",
                mount.display(),
                nested.display()
            )),
        };
        assert!(
            plan_restore_from_known_paths(&src, &dest, &vol, None, &nctx)
                .expect_err("n")
                .message()
                .contains("bind mount or subvolume boundary")
        );
    }
}

fn assert_shared_trash_discovery(
    mount: &Path,
    uid: u32,
    orig: &Path,
    ctx: &RestoreContext,
) -> std::io::Result<()> {
    let shared_vol = make_trash(mount.join(".Trash").join(uid.to_string()));
    fs::write(shared_vol.join("files/report.txt"), b"shared")?;
    fs::write(
        shared_vol.join("info/report.txt.trashinfo"),
        "[Trash Info]\nPath=Documents/report.txt\nDeletionDate=2026-01-01T00:00:00\n",
    )?;
    let shared_hit = find_trash_item_by_orig_path(&shared_vol, orig, TrashItemLookup::default())
        .expect("shared trash relative path");
    assert_eq!(shared_hit.source_path, shared_vol.join("files/report.txt"));
    assert_eq!(shared_hit.trash_root, shared_vol);
    assert!(
        find_trash_item_by_orig_path(
            &shared_vol,
            Path::new("/elsewhere/Documents/report.txt"),
            TrashItemLookup::default(),
        )
        .is_none()
    );
    fs::set_permissions(mount.join(".Trash"), fs::Permissions::from_mode(0o1777))?;
    let shared_named = format!(
        "trash:///{}",
        glib::Uri::escape_string(
            &shared_vol
                .join("files/report.txt")
                .to_string_lossy()
                .replace('/', "\\"),
            None,
            false,
        )
    );
    let shared_gvfs = discover_trash_item(
        &Location::uri(shared_named),
        TrashDiscoveryHint {
            orig_path: Some(orig),
            ..TrashDiscoveryHint::default()
        },
        ctx,
    )
    .expect("gvfs-named shared trash item from relative trashinfo");
    assert_eq!(shared_gvfs.source_path, shared_vol.join("files/report.txt"));
    Ok(())
}

#[test]
fn cross_device_discovery_ownership_and_batch_concurrency() -> std::io::Result<()> {
    // Cross-device volume/home restores & symlink escapes rejected.
    if let Some((home, stick)) = crate::test_support::distinct_device_dirs("trash_restore_xdev") {
        let uid = rustix::process::getuid().as_raw();
        let stick_trash = make_trash(stick.path().join(format!(".Trash-{uid}")));
        let stick_src = stick_trash.join("files/payload");
        fs::write(&stick_src, b"bad")?;
        symlink(home.path(), stick.path().join("link"))?;
        fs::create_dir_all(home.path().join(".config"))?;
        let synth = context_for(&home.path().join("home-trash"), uid, stick.path());
        assert!(
            plan_restore_from_known_paths(
                &stick_src,
                Path::new("link/.config/p"),
                &stick_trash,
                None,
                &synth
            )
            .expect_err("l")
            .message()
            .contains("outside the trash volume")
        );
        let real = RestoreContext {
            home_trash_root: home.path().join("Trash"),
            uid,
            mounts: MountTable::current(),
        };
        assert!(
            plan_restore_from_known_paths(
                &stick_src,
                &home.path().join(".config/p"),
                &stick_trash,
                None,
                &real
            )
            .expect_err("x")
            .message()
            .contains("outside the trash volume")
        );
        let home_trash = make_trash(home.path().join("Trash"));
        let home_src = home_trash.join("files/p");
        fs::write(&home_src, b"ok")?;
        let err = plan_restore_from_known_paths(
            &home_src,
            &stick.path().join("p"),
            &home_trash,
            None,
            &real,
        )
        .expect_err("hx");
        assert!(
            err.message().contains("outside the trash volume")
                && !err.message().contains("bind mount")
        );
    }

    // Discovery prefers orig_path match over a basename collision and resolves relative .trashinfo paths.
    let fixture = tempfile::tempdir()?;
    let mount = fixture.path().canonicalize()?;
    let uid = rustix::process::getuid().as_raw();
    let home_trash = make_trash(mount.join("home-trash"));
    fs::write(home_trash.join("files/report.txt"), b"home")?;
    fs::write(
        home_trash.join("info/report.txt.trashinfo"),
        "[Trash Info]\nPath=/elsewhere/report.txt\nDeletionDate=2026-01-01T00:00:00\n",
    )?;
    let vol = make_trash(mount.join(format!(".Trash-{uid}")));
    fs::write(vol.join("files/report.txt"), b"v")?;
    fs::write(
        vol.join("info/report.txt.trashinfo"),
        "[Trash Info]\nPath=Documents/report.txt\nDeletionDate=2026-01-01T00:00:00\n",
    )?;
    let orig = mount.join("Documents/report.txt");
    let ctx = context_for(&home_trash, uid, &mount);
    let discovered = discover_trash_item(
        &Location::uri("trash:///report.txt"),
        TrashDiscoveryHint {
            orig_path: Some(&orig),
            ..TrashDiscoveryHint::default()
        },
        &ctx,
    )
    .expect("orig-path hit over home basename collision");
    assert_eq!(discovered.source_path, vol.join("files/report.txt"));
    assert_eq!(
        discovered.trash_info.as_deref(),
        Some(vol.join("info/report.txt.trashinfo").as_path())
    );

    // Relative .trashinfo discovery in per-user volume trash, GVfs-escaped URI, and shared .Trash/<uid>.
    let found = find_trash_item_by_orig_path(&vol, &orig, TrashItemLookup::default())
        .expect("per-user relative path");
    assert_eq!(found.source_path, vol.join("files/report.txt"));
    assert_eq!(found.trash_root, vol);
    assert!(
        find_trash_item_by_orig_path(
            &vol,
            Path::new("/elsewhere/Documents/report.txt"),
            TrashItemLookup::default(),
        )
        .is_none()
    );
    let gvfs_escaped = format!(
        "trash:///{}",
        glib::Uri::escape_string(
            &format!("{}/.Trash-{uid}/files/report.txt", mount.display()).replace('/', "\\"),
            None,
            false,
        )
    );
    let gvfs_hit = discover_trash_item(
        &Location::uri(gvfs_escaped),
        TrashDiscoveryHint {
            orig_path: Some(&orig),
            ..TrashDiscoveryHint::default()
        },
        &ctx,
    )
    .expect("gvfs-named volume item from relative trashinfo");
    assert_eq!(gvfs_hit.source_path, vol.join("files/report.txt"));
    assert_eq!(
        gvfs_hit.trash_info.as_deref(),
        Some(vol.join("info/report.txt.trashinfo").as_path())
    );
    assert_shared_trash_discovery(&mount, uid, &orig, &ctx)?;

    let rd = tempfile::tempdir()?;
    let home = rd.path().join("home-trash");
    let shared = rd.path().join(".Trash");
    let per_user = rd.path().join(format!(".Trash-{uid}"));
    fs::create_dir_all(shared.join(uid.to_string()))?;
    fs::create_dir(&per_user)?;
    let roots = |u| {
        candidate_trash_roots(
            &context_for(&home, u, rd.path()),
            Some(&rd.path().join("r")),
        )
    };
    let mut exp_both = vec![home.clone(), per_user.clone(), shared.join(uid.to_string())];
    exp_both.sort();
    assert!(!roots(uid).contains(&shared.join(uid.to_string())));
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777))?;
    assert!(roots(uid) == exp_both && roots(uid + 1) == vec![home.clone()]);
    let elsewhere = rd.path().join("elsewhere");
    fs::create_dir(&elsewhere)?;
    fs::remove_dir(&per_user)?;
    symlink(&elsewhere, &per_user)?;
    fs::rename(&shared, rd.path().join("moved"))?;
    symlink(rd.path().join("moved"), &shared)?;
    assert_eq!(roots(uid), vec![home]);

    // resolve_batch bounds concurrency, preserves order, and cancels cleanly on drop.
    struct Lookup(usize, Rc<Vec<Cell<bool>>>, Rc<Cell<usize>>);
    impl Future for Lookup {
        type Output = usize;
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<usize> {
            if self.1[self.0].get() {
                Poll::Ready(self.0)
            } else {
                Poll::Pending
            }
        }
    }
    impl Drop for Lookup {
        fn drop(&mut self) {
            self.2.set(self.2.get() - 1);
        }
    }

    let mut cx = Context::from_waker(Waker::noop());
    let count = MAX_RESTORE_LOOKUPS * 2 + 2;
    let ready = Rc::new((0..count).map(|_| Cell::new(false)).collect::<Vec<_>>());
    let (active, started) = (Rc::new(Cell::new(0)), Cell::new(0));
    let mut batch = Box::pin(resolve_batch((0..count).collect(), |i| {
        active.set(active.get() + 1);
        assert!(active.get() <= MAX_RESTORE_LOOKUPS);
        started.set(started.get() + 1);
        Lookup(i, ready.clone(), active.clone())
    }));
    assert!(batch.as_mut().poll(&mut cx).is_pending() && started.get() == MAX_RESTORE_LOOKUPS);
    ready[MAX_RESTORE_LOOKUPS - 1].set(true);
    assert!(batch.as_mut().poll(&mut cx).is_pending() && started.get() == MAX_RESTORE_LOOKUPS + 1);
    for d in ready.iter() {
        d.set(true);
    }
    assert!(batch.as_mut().poll(&mut cx) == Poll::Ready((0..count).collect()) && active.get() == 0);

    let cancel_ready = Rc::new((0..count).map(|_| Cell::new(false)).collect::<Vec<_>>());
    let mut batch2 = Box::pin(resolve_batch((0..count).collect(), |i| {
        active.set(active.get() + 1);
        Lookup(i, cancel_ready.clone(), active.clone())
    }));
    assert!(batch2.as_mut().poll(&mut cx).is_pending());
    drop(batch2);
    assert_eq!(active.get(), 0);
    Ok(())
}

fn write_trash_item(
    trash_root: &Path,
    name: &str,
    orig_path: &str,
    deletion_date: &str,
    body: &[u8],
) -> std::io::Result<()> {
    fs::write(trash_root.join("files").join(name), body)?;
    fs::write(
        trash_root.join("info").join(format!("{name}.trashinfo")),
        format!("[Trash Info]\nPath={orig_path}\nDeletionDate={deletion_date}\n"),
    )
}

fn gvfs_volume_trash_uri(file_path: &Path) -> Location {
    let encoded = glib::filename_to_uri(file_path, None).expect("file uri");
    let raw_path = encoded.strip_prefix("file://").expect("file scheme");
    let escaped = raw_path
        .replace('`', "``")
        .replace('\\', "`\\")
        .replace('/', "\\");
    Location::uri(format!(
        "trash:///{}",
        glib::Uri::escape_string(&escaped, None, false)
    ))
}

#[test]
fn fallback_discovery_disambiguates_same_orig_path_by_basename_and_deletion_date()
-> std::io::Result<()> {
    let fixture = tempfile::tempdir()?;
    let mount = fixture.path().canonicalize()?;
    let uid = rustix::process::getuid().as_raw();
    let home_trash = make_trash(mount.join("home-trash"));
    let orig = mount.join("Documents/report.txt");
    let orig_str = orig.display().to_string();
    let ctx = context_for(&home_trash, uid, &mount);

    write_trash_item(
        &home_trash,
        "report.txt",
        &orig_str,
        "2026-01-01T10:00:00",
        b"first",
    )?;
    write_trash_item(
        &home_trash,
        "report.2.txt",
        &orig_str,
        "2026-01-01T11:00:00",
        b"second",
    )?;
    write_trash_item(
        &home_trash,
        "report copy.txt",
        &orig_str,
        "2026-01-01T11:00:00",
        b"third",
    )?;
    write_trash_item(
        &home_trash,
        "\\report.txt",
        &orig_str,
        "2026-01-01T11:00:00",
        b"fourth",
    )?;

    // Each trash:/// URI resolves to its own physical file and .trashinfo even when orig_path matches.
    for (uri, expected_name, date) in [
        ("trash:///report.txt", "report.txt", None),
        ("trash:///report.2.txt", "report.2.txt", None),
        (
            "trash:///report.2.txt",
            "report.2.txt",
            Some("2026-01-01T11:00:00"),
        ),
        (
            "trash:///report%20copy.txt",
            "report copy.txt",
            Some("2026-01-01T11:00:00"),
        ),
        (
            "trash:///%60%5Creport.txt",
            "\\report.txt",
            Some("2026-01-01T11:00:00"),
        ),
    ] {
        let hit = discover_trash_item(
            &Location::uri(uri),
            TrashDiscoveryHint {
                orig_path: Some(&orig),
                deletion_date: date,
                ..TrashDiscoveryHint::default()
            },
            &ctx,
        )
        .expect(uri);
        assert_eq!(
            hit.source_path,
            home_trash.join("files").join(expected_name),
            "{uri}"
        );
        assert_eq!(
            hit.trash_info.as_deref(),
            Some(
                home_trash
                    .join("info")
                    .join(format!("{expected_name}.trashinfo"))
                    .as_path()
            ),
            "{uri}"
        );
    }

    // Missing basename or conflicting DeletionDate must not resolve to a sibling entry.
    for (uri, date) in [
        ("trash:///report.3.txt", None),
        ("trash:///report.2.txt", Some("2026-01-01T10:00:00")),
        ("trash:///report.txt", Some("2026-01-01T12:00:00")),
    ] {
        assert!(
            discover_trash_item(
                &Location::uri(uri),
                TrashDiscoveryHint {
                    orig_path: Some(&orig),
                    deletion_date: date,
                    ..TrashDiscoveryHint::default()
                },
                &ctx,
            )
            .is_err(),
            "{uri} @ {date:?}"
        );
    }

    // Without a basename filter, find_trash_item_by_orig_path uses DeletionDate and rejects ties.
    assert!(
        find_trash_item_by_orig_path(&home_trash, &orig, TrashItemLookup::default()).is_none(),
        "ambiguous orig_path without basename or DeletionDate must not guess"
    );
    assert_eq!(
        find_trash_item_by_orig_path(
            &home_trash,
            &orig,
            TrashItemLookup {
                expected_name: None,
                deletion_date: Some("2026-01-01T10:00:00"),
            },
        )
        .map(|hit| hit.source_path),
        Some(home_trash.join("files/report.txt"))
    );
    assert!(
        find_trash_item_by_orig_path(
            &home_trash,
            &orig,
            TrashItemLookup {
                expected_name: None,
                deletion_date: Some("2026-01-01T11:00:00"),
            },
        )
        .is_none(),
        "two entries sharing orig_path and DeletionDate must tie when basename is omitted"
    );
    assert!(
        find_trash_item_by_orig_path(
            &home_trash,
            &orig,
            TrashItemLookup {
                expected_name: None,
                deletion_date: Some("2026-01-01T12:00:00"),
            },
        )
        .is_none()
    );
    Ok(())
}

#[test]
fn fallback_discovery_handles_cross_root_dates_gvfs_volume_uris_and_mismatched_metadata()
-> std::io::Result<()> {
    let fixture = tempfile::tempdir()?;
    let mount = fixture.path().canonicalize()?;
    let uid = rustix::process::getuid().as_raw();
    let home_trash = make_trash(mount.join("home-trash"));
    let vol_trash = make_trash(mount.join(format!(".Trash-{uid}")));
    let shared_trash = make_trash(mount.join(".Trash").join(uid.to_string()));
    fs::set_permissions(mount.join(".Trash"), fs::Permissions::from_mode(0o1777))?;
    let orig = mount.join("Documents/report.txt");
    let orig_str = orig.display().to_string();
    let ctx = context_for(&home_trash, uid, &mount);

    write_trash_item(
        &home_trash,
        "report.txt",
        &orig_str,
        "2026-01-01T10:00:00",
        b"home",
    )?;
    write_trash_item(
        &vol_trash,
        "report.txt",
        "Documents/report.txt",
        "2026-01-01T11:00:00",
        b"vol-1",
    )?;
    write_trash_item(
        &vol_trash,
        "report.2.txt",
        "Documents/report.txt",
        "2026-01-01T11:00:00",
        b"vol-2",
    )?;
    write_trash_item(
        &vol_trash,
        "report copy.txt",
        "Documents/report.txt",
        "2026-01-01T11:00:00",
        b"vol-3",
    )?;
    write_trash_item(
        &shared_trash,
        "report.txt",
        "Documents/report.txt",
        "2026-01-01T11:00:00",
        b"shared-1",
    )?;
    write_trash_item(
        &shared_trash,
        "report.2.txt",
        "Documents/report.txt",
        "2026-01-01T11:00:00",
        b"shared-2",
    )?;

    // DeletionDate disambiguates a plain trash:/// URI across trash roots, while ties are rejected.
    let home_hit = discover_trash_item(
        &Location::uri("trash:///report.txt"),
        TrashDiscoveryHint {
            orig_path: Some(&orig),
            deletion_date: Some("2026-01-01T10:00:00"),
            ..TrashDiscoveryHint::default()
        },
        &ctx,
    )
    .expect("unique home date");
    assert_eq!(home_hit.source_path, home_trash.join("files/report.txt"));

    for date in [
        None,
        Some("2026-01-01T11:00:00"),
        Some("2026-01-01T12:00:00"),
    ] {
        assert!(
            discover_trash_item(
                &Location::uri("trash:///report.txt"),
                TrashDiscoveryHint {
                    orig_path: Some(&orig),
                    deletion_date: date,
                    ..TrashDiscoveryHint::default()
                },
                &ctx,
            )
            .is_err(),
            "ambiguous or unmatched date {date:?} across roots must fail"
        );
    }

    // GVfs volume-trash URIs distinguish both trash root and basename even with identical dates.
    for target in [
        vol_trash.join("files/report.txt"),
        vol_trash.join("files/report.2.txt"),
        vol_trash.join("files/report copy.txt"),
        shared_trash.join("files/report.txt"),
        shared_trash.join("files/report.2.txt"),
    ] {
        let hit = discover_trash_item(
            &gvfs_volume_trash_uri(&target),
            TrashDiscoveryHint {
                orig_path: Some(&orig),
                deletion_date: Some("2026-01-01T11:00:00"),
                ..TrashDiscoveryHint::default()
            },
            &ctx,
        )
        .expect("volume gvfs uri");
        assert_eq!(hit.source_path, target);
    }

    // Untrusted or malformed \-prefixed GVfs volume URIs must never fall back to home_trash.
    for bad_uri in [
        "trash:///%5Celsewhere%5Cfiles%5Creport.txt",
        "trash:///%5C..%5C..%5Cfiles%5Creport.txt",
        "trash:///%5C%5Cfiles%5Creport.txt",
    ] {
        assert!(
            discover_trash_item(
                &Location::uri(bad_uri),
                TrashDiscoveryHint {
                    orig_path: Some(&orig),
                    deletion_date: Some("2026-01-01T10:00:00"),
                    ..TrashDiscoveryHint::default()
                },
                &ctx,
            )
            .is_err(),
            "{bad_uri} must fail instead of falling back to home_trash"
        );
    }

    // A basename match whose .trashinfo contradicts orig_path must not be returned via fallback,
    // and malformed/untrusted volume URIs still fail even when home_trash is the sole candidate.
    let single_home = make_trash(mount.join("single-home"));
    let single_ctx = context_for(&single_home, uid, &mount);
    write_trash_item(
        &single_home,
        "report.txt",
        &orig_str,
        "2026-01-01T10:00:00",
        b"sole-home",
    )?;
    for bad_uri in [
        "trash:///%5Celsewhere%5Cfiles%5Creport.txt",
        "trash:///%5C..%5C..%5Cfiles%5Creport.txt",
        "trash:///%5C%5Cfiles%5Creport.txt",
    ] {
        assert!(
            discover_trash_item(
                &Location::uri(bad_uri),
                TrashDiscoveryHint {
                    orig_path: Some(&orig),
                    ..TrashDiscoveryHint::default()
                },
                &single_ctx,
            )
            .is_err(),
            "{bad_uri} must fail even when home_trash uniquely matches orig_path"
        );
    }
    write_trash_item(
        &single_home,
        "other.txt",
        "/elsewhere/other.txt",
        "2026-01-01T09:00:00",
        b"other",
    )?;
    assert!(
        discover_trash_item(
            &Location::uri("trash:///other.txt"),
            TrashDiscoveryHint {
                orig_path: Some(&mount.join("Documents/other.txt")),
                ..TrashDiscoveryHint::default()
            },
            &single_ctx,
        )
        .is_err()
    );
    Ok(())
}
