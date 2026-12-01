// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use strata_test_support::PrivateContext;

use super::{
    RemovableDestination, RemovableMountFacts, clear_removable_for_test,
    offer_removable_destinations_for_test, removable_destination_root, removable_destinations,
    removable_mount_is_eligible, send_to_device_identity, send_to_recent_folders,
    sort_removable_destinations, watch_removable_destinations, without_ambiguous_destinations,
};

fn wait_until(ctx: &PrivateContext, cond: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() {
        if Instant::now() >= deadline {
            return false;
        }
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn dest(id: &str, name: &str, root: PathBuf) -> RemovableDestination {
    RemovableDestination {
        id: id.into(),
        name: name.into(),
        root,
    }
}

#[test]
fn mount_policy_identity_dedup_sorting_cache_and_recent_folders() {
    let ok = RemovableMountFacts {
        shadowed: false,
        native_root: true,
        removable: true,
    };
    assert!(removable_mount_is_eligible(ok));
    assert!(!removable_mount_is_eligible(RemovableMountFacts {
        shadowed: true,
        ..ok
    }));
    assert!(!removable_mount_is_eligible(RemovableMountFacts {
        native_root: false,
        ..ok
    }));
    assert!(!removable_mount_is_eligible(RemovableMountFacts {
        removable: false,
        ..ok
    }));

    for (v, d, u1, u2, r, exp) in [
        (
            Some(" v "),
            Some("d"),
            Some("/dev/sdb1"),
            Some("/dev/sdb"),
            Some("file:///u"),
            Some("volume:v"),
        ),
        (
            Some(" "),
            Some("d"),
            Some("/dev/sdb1"),
            None,
            None,
            Some("drive:d"),
        ),
        (
            None,
            None,
            Some("/dev/sdb1"),
            Some("/dev/sdb"),
            None,
            Some("unix:/dev/sdb1"),
        ),
        (
            None,
            None,
            Some(""),
            None,
            Some("file:///u"),
            Some("root:file:///u"),
        ),
        (Some(" "), Some(""), None, None, Some(" "), None),
    ] {
        assert_eq!(send_to_device_identity(v, d, u1, u2, r).as_deref(), exp);
    }

    let mut uniq = without_ambiguous_destinations(vec![
        dest("dup", "K", "/m/1".into()),
        dest("dup", "O", "/m/2".into()),
        dest("z", "sanDisk", "/m/z".into()),
        dest("a", "SanDisk", "/m/a".into()),
        dest("b", "Alpha", "/m/b".into()),
    ]);
    sort_removable_destinations(&mut uniq);
    assert_eq!(
        uniq.iter()
            .map(|d| (d.name.as_str(), d.id.as_str()))
            .collect::<Vec<_>>(),
        [("Alpha", "b"), ("SanDisk", "a"), ("sanDisk", "z")]
    );

    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| check_cache_and_recent(&ctx))
        .unwrap();
}

fn check_cache_and_recent(ctx: &PrivateContext) {
    clear_removable_for_test();
    let temp = tempfile::tempdir().unwrap();
    let p = |s: &str| temp.path().join(s);
    let (wz, wa, ro, d1, d2) = (p("z"), p("a"), p("ro"), p("d1"), p("d2"));
    for d in [&wz, &wa, &ro, &d1, &d2] {
        fs::create_dir(d).unwrap();
    }
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let hits = Rc::new(Cell::new(0usize));
    let seen = Rc::clone(&hits);
    let _watch = watch_removable_destinations(move || seen.set(seen.get() + 1));
    let _guard = offer_removable_destinations_for_test(vec![
        dest("volume:z", "zeta", wz),
        dest("volume:a", "Alpha", wa.clone()),
        dest("volume:ro", "RO", ro.clone()),
        dest("volume:dup", "C1", d1),
        dest("volume:dup", "C2", d2),
    ]);
    assert!(wait_until(ctx, || removable_destinations()
        .iter()
        .map(|d| d.id.as_str())
        .collect::<Vec<_>>()
        == ["volume:a", "volume:z"]));
    assert!(
        hits.get() >= 1 && removable_destination_root("volume:a").as_deref() == Some(wa.as_path())
    );
    assert!(
        removable_destination_root("volume:ro").is_none()
            && removable_destination_root("volume:dup").is_none()
    );
    let _ = fs::set_permissions(&ro, fs::Permissions::from_mode(0o755));

    // Recent folders stay within mount, reject escape symlinks/traversal/files, dedup aliases, cap at 3.
    let (drive, outside) = (p("usb"), p("outside"));
    for d in ["Photos", "Docs", "Backups", "Extra"] {
        fs::create_dir_all(drive.join(d)).unwrap();
    }
    fs::create_dir_all(&outside).unwrap();
    fs::write(drive.join("file.txt"), "x").unwrap();
    symlink(drive.join("Photos"), drive.join("PhotosAlias")).unwrap();
    symlink(&outside, drive.join("Escape")).unwrap();
    let usb = dest("volume:usb", "USB", drive);
    let remembered: Vec<_> = [
        "Photos",
        "PhotosAlias",
        "Missing",
        "file.txt",
        "Escape",
        "../outside",
        "Docs",
        "Backups",
        "Extra",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    let before = hits.get();
    assert!(send_to_recent_folders(&usb, remembered.clone()).is_empty());
    assert!(wait_until(ctx, || hits.get() > before));
    assert_eq!(
        send_to_recent_folders(&usb, remembered),
        [
            PathBuf::from("Photos"),
            PathBuf::from("Docs"),
            PathBuf::from("Backups")
        ]
    );
}
