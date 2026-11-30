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

fn wait_until(context: &PrivateContext, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

#[test]
fn removable_mount_policy_excludes_shadowed_non_native_and_fixed_storage() {
    let eligible = RemovableMountFacts {
        shadowed: false,
        native_root: true,
        removable: true,
    };
    assert!(removable_mount_is_eligible(eligible));
    for (reason, facts) in [
        (
            "shadowed mount",
            RemovableMountFacts {
                shadowed: true,
                ..eligible
            },
        ),
        (
            "non-native root",
            RemovableMountFacts {
                native_root: false,
                ..eligible
            },
        ),
        (
            "fixed storage",
            RemovableMountFacts {
                removable: false,
                ..eligible
            },
        ),
    ] {
        assert!(
            !removable_mount_is_eligible(facts),
            "{reason} must not be offered"
        );
    }
}

#[test]
fn send_to_identity_uses_namespaced_volume_drive_unix_and_root_fallbacks() {
    assert_eq!(
        send_to_device_identity(
            Some(" volume-id "),
            Some("drive-id"),
            Some("/dev/sdb1"),
            Some("/dev/sdb"),
            Some("file:///run/media/me/USB"),
        )
        .as_deref(),
        Some("volume:volume-id")
    );
    assert_eq!(
        send_to_device_identity(
            Some("  "),
            Some("drive-id"),
            Some("/dev/sdb1"),
            Some("/dev/sdb"),
            Some("file:///usb"),
        )
        .as_deref(),
        Some("drive:drive-id")
    );
    assert_eq!(
        send_to_device_identity(
            None,
            None,
            Some("/dev/sdb1"),
            Some("/dev/sdb"),
            Some("file:///usb"),
        )
        .as_deref(),
        Some("unix:/dev/sdb1")
    );
    assert_eq!(
        send_to_device_identity(
            None,
            None,
            Some("  \t"),
            Some("/dev/sdb"),
            Some("file:///usb"),
        )
        .as_deref(),
        Some("unix:/dev/sdb")
    );
    assert_eq!(
        send_to_device_identity(None, None, Some(""), None, Some("file:///usb")).as_deref(),
        Some("root:file:///usb")
    );
    assert_eq!(
        send_to_device_identity(Some("  "), Some(""), None, None, Some(" ")),
        None
    );
}

#[test]
fn duplicate_identities_are_excluded_and_names_sort_case_insensitively() {
    let destination = |id: &str, name: &str| RemovableDestination {
        id: id.to_owned(),
        name: name.to_owned(),
        root: PathBuf::from(format!("/mnt/{id}")),
    };
    let mut unique = without_ambiguous_destinations(vec![
        destination("duplicate", "Kingston"),
        destination("duplicate", "Other"),
        destination("z", "sanDisk"),
        destination("a", "SanDisk"),
        destination("b", "Alpha"),
    ]);
    sort_removable_destinations(&mut unique);
    assert_eq!(
        unique
            .iter()
            .map(|d| (d.name.as_str(), d.id.as_str()))
            .collect::<Vec<_>>(),
        [("Alpha", "b"), ("SanDisk", "a"), ("sanDisk", "z")]
    );
}

#[test]
fn cache_filters_read_only_and_duplicate_uuid_drives_and_notifies_watchers() {
    let context = PrivateContext::new();
    context
        .with_thread_default(|| {
            clear_removable_for_test();
            let temp = tempfile::tempdir().expect("temp dir");
            let writable_z = temp.path().join("z-drive");
            let writable_a = temp.path().join("a-drive");
            let readonly = temp.path().join("readonly");
            let dup_1 = temp.path().join("dup-1");
            let dup_2 = temp.path().join("dup-2");
            for dir in [&writable_z, &writable_a, &readonly, &dup_1, &dup_2] {
                fs::create_dir(dir).expect("create dir");
            }
            fs::set_permissions(&readonly, fs::Permissions::from_mode(0o555))
                .expect("set read-only");

            let notifications = Rc::new(Cell::new(0usize));
            let seen = Rc::clone(&notifications);
            let _watch = watch_removable_destinations(move || {
                seen.set(seen.get() + 1);
            });
            let _guard = offer_removable_destinations_for_test(vec![
                RemovableDestination {
                    id: "volume:z".into(),
                    name: "zeta".into(),
                    root: writable_z.clone(),
                },
                RemovableDestination {
                    id: "volume:a".into(),
                    name: "Alpha".into(),
                    root: writable_a.clone(),
                },
                RemovableDestination {
                    id: "volume:ro".into(),
                    name: "ReadOnly".into(),
                    root: readonly.clone(),
                },
                RemovableDestination {
                    id: "volume:dup".into(),
                    name: "Clone 1".into(),
                    root: dup_1,
                },
                RemovableDestination {
                    id: "volume:dup".into(),
                    name: "Clone 2".into(),
                    root: dup_2,
                },
            ]);

            assert!(
                wait_until(&context, || {
                    removable_destinations()
                        .iter()
                        .map(|d| d.id.as_str())
                        .collect::<Vec<_>>()
                        == ["volume:a", "volume:z"]
                }),
                "writable unique drives sorted case-insensitively: {:?}",
                removable_destinations()
            );
            assert!(notifications.get() >= 1, "watcher notified on discovery");
            assert_eq!(
                removable_destination_root("volume:a").as_deref(),
                Some(writable_a.as_path())
            );
            assert_eq!(removable_destination_root("volume:ro"), None);
            assert_eq!(removable_destination_root("volume:dup"), None);

            // Restore write permission so TempDir cleans up cleanly.
            let _ = fs::set_permissions(&readonly, fs::Permissions::from_mode(0o755));
        })
        .expect("thread default");
}

#[test]
fn recent_folders_validate_within_mount_dedup_aliases_and_cap_at_three() {
    let context = PrivateContext::new();
    context
        .with_thread_default(|| {
            clear_removable_for_test();
            let temp = tempfile::tempdir().expect("temp dir");
            let drive = temp.path().join("usb");
            let outside = temp.path().join("outside");
            for dir in [
                drive.join("Photos"),
                drive.join("Docs"),
                drive.join("Backups"),
                drive.join("Extra"),
                outside.clone(),
            ] {
                fs::create_dir_all(dir).expect("create dir");
            }
            fs::write(drive.join("file.txt"), "not a dir").expect("write file");
            symlink(drive.join("Photos"), drive.join("PhotosAlias")).expect("alias symlink");
            symlink(&outside, drive.join("Escape")).expect("escape symlink");

            let destination = RemovableDestination {
                id: "volume:usb".into(),
                name: "USB".into(),
                root: drive.clone(),
            };
            let remembered = vec![
                PathBuf::from("Photos"),
                PathBuf::from("PhotosAlias"),
                PathBuf::from("Missing"),
                PathBuf::from("file.txt"),
                PathBuf::from("Escape"),
                PathBuf::from("../outside"),
                PathBuf::from("Docs"),
                PathBuf::from("Backups"),
                PathBuf::from("Extra"),
            ];

            let notifications = Rc::new(Cell::new(0usize));
            let seen = Rc::clone(&notifications);
            let _watch = watch_removable_destinations(move || {
                seen.set(seen.get() + 1);
            });

            // Initially uncached, triggers async validation.
            assert!(send_to_recent_folders(&destination, remembered.clone()).is_empty());
            assert!(
                wait_until(&context, || notifications.get() >= 1),
                "recent folder probe notifies watchers"
            );

            let validated = send_to_recent_folders(&destination, remembered);
            assert_eq!(
                validated,
                [
                    PathBuf::from("Photos"),
                    PathBuf::from("Docs"),
                    PathBuf::from("Backups"),
                ],
                "only up to 3 valid unique in-mount folders are listed"
            );
        })
        .expect("thread default");
}
