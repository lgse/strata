// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_desktop::services::package_manager::PackageManager;
use strata_fs::adapters::MountTable;

use super::*;
use crate::missing_tools::install_command;

#[test]
fn mounted_usage_does_not_require_directory_read_permission() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("mounted usage fixture");
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o111))
        .expect("search-only directory");
    let usage = usage_for_path(root.path());
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
        .expect("restore fixture permissions");
    let (total, available) = usage.expect("filesystem usage without directory enumeration");
    assert!(total > 0);
    assert!(available <= total);
}

#[test]
fn formatting_resolves_only_the_selected_volume_and_updates_partition_discovery() {
    for fs in FilesystemType::ALL {
        for quick in [true, false] {
            let mut methods = Vec::new();
            format_device(
                Path::new("/dev/test-partition"),
                fs,
                "Backup",
                quick,
                |path, interface, method, parameters| {
                    methods.push(method.to_owned());
                    match method {
                        "ResolveDevice" => {
                            assert_eq!(interface, "org.freedesktop.UDisks2.Manager");
                            assert_eq!(parameters.type_().as_str(), "(a{sv}a{sv})");
                            let spec = parameters.child_value(0);
                            let spec = glib::VariantDict::new(Some(&spec));
                            assert_eq!(
                                spec.lookup::<String>("path")
                                    .expect("device path variant")
                                    .as_deref(),
                                Some("/dev/test-partition")
                            );
                            Ok((vec![
                                glib::variant::ObjectPath::try_from(
                                    "/org/freedesktop/UDisks2/block_devices/test_partition",
                                )
                                .expect("valid UDisks object path"),
                            ],)
                                .to_variant())
                        }
                        "Format" => {
                            assert_eq!(
                                path,
                                "/org/freedesktop/UDisks2/block_devices/test_partition"
                            );
                            assert_eq!(interface, "org.freedesktop.UDisks2.Block");
                            assert_eq!(parameters.type_().as_str(), "(sa{sv})");
                            let kind = parameters
                                .child_value(0)
                                .get::<String>()
                                .expect("filesystem type");
                            let options = parameters.child_value(1);
                            assert_eq!(
                                kind,
                                match fs {
                                    FilesystemType::Fat32 => "vfat",
                                    FilesystemType::Ntfs => "ntfs",
                                    FilesystemType::Exfat => "exfat",
                                }
                            );
                            let options = glib::VariantDict::new(Some(&options));
                            assert_eq!(
                                options
                                    .lookup::<bool>("update-partition-type")
                                    .expect("partition-update option"),
                                Some(true)
                            );
                            assert_eq!(
                                options
                                    .lookup::<String>("label")
                                    .expect("label option")
                                    .as_deref(),
                                Some("Backup")
                            );
                            assert_eq!(
                                options
                                    .lookup::<String>("erase")
                                    .expect("erase option")
                                    .as_deref(),
                                if quick { None } else { Some("zero") }
                            );
                            assert_eq!(
                                options
                                    .lookup::<Vec<String>>("mkfs-args")
                                    .expect("mkfs arguments"),
                                if fs == FilesystemType::Fat32 {
                                    Some(vec!["-F".into(), "32".into()])
                                } else {
                                    None
                                }
                            );
                            Ok(().to_variant())
                        }
                        _ => panic!("unexpected storage operation"),
                    }
                },
            )
            .expect("format fixture succeeds");
            assert_eq!(methods, ["ResolveDevice", "Format"]);
        }
    }
}

#[test]
fn missing_or_ambiguous_device_never_formats() {
    for paths in [vec![], vec!["/one", "/two"]] {
        let result = format_device(
            Path::new("/dev/missing"),
            FilesystemType::Exfat,
            "",
            true,
            |_, _, method, _| {
                assert_eq!(method, "ResolveDevice");
                Ok((paths
                    .iter()
                    .map(|path| {
                        glib::variant::ObjectPath::try_from(*path).expect("fixture object path")
                    })
                    .collect::<Vec<_>>(),)
                    .to_variant())
            },
        );
        assert!(matches!(result, Err(DriveOpError::DeviceNotFound)));
    }
}

#[test]
fn format_failure_is_not_reported_as_success_or_retried() {
    let mut calls = 0;
    let result = format_device(
        Path::new("/dev/test"),
        FilesystemType::Exfat,
        "",
        true,
        |_, _, method, _| {
            calls += 1;
            if method == "ResolveDevice" {
                Ok((vec![
                    glib::variant::ObjectPath::try_from("/test").expect("fixture object path"),
                ],)
                    .to_variant())
            } else {
                Err(DriveOpError::CommandFailed("format failed".into()))
            }
        },
    );
    assert_eq!(calls, 2);
    assert!(
        matches!(result, Err(DriveOpError::CommandFailed(message)) if message == "format failed")
    );
}

#[test]
fn dismissed_authorization_is_cancelled_and_other_dbus_errors_preserve_detail() {
    assert!(matches!(
        DriveOpError::from(gio::DBusError::new_for_dbus_error(
            "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed",
            "Not authorized",
        )),
        DriveOpError::Cancelled
    ));
    assert!(matches!(
        DriveOpError::from(glib::Error::new(gio::IOErrorEnum::Cancelled, "cancelled")),
        DriveOpError::Cancelled
    ));
    assert!(matches!(
        DriveOpError::from(gio::DBusError::new_for_dbus_error(
            "org.freedesktop.UDisks2.Error.Failed",
            "Device /dev/sdb1 is busy",
        )),
        DriveOpError::CommandFailed(message) if message.contains("Device /dev/sdb1 is busy")
    ));
}

#[test]
fn tool_path_finds_shell_and_rejects_missing_tools() {
    assert!(tool_path("sh").is_some());
    assert!(tool_path("strata-definitely-missing-tool").is_none());
}

#[test]
fn labels_fit_in_the_units_each_backend_counts() {
    let emoji = |count| "😀".repeat(count);
    for (fs, label, fits) in [
        (FilesystemType::Exfat, "日本語のラベル".to_owned(), true),
        (FilesystemType::Exfat, emoji(5), true),
        (FilesystemType::Exfat, emoji(6), false),
        (FilesystemType::Fat32, "ARCH_202609".to_owned(), true),
        (FilesystemType::Fat32, "ÉTIQUETTE12".to_owned(), false),
        (FilesystemType::Ntfs, emoji(16), true),
        (FilesystemType::Ntfs, emoji(17), false),
    ] {
        assert_eq!(fs.label_fits(&label), fits, "{} {label}", fs.label());
        assert_eq!(
            fs.label_error(&label).is_none(),
            fits,
            "label_error matches label_fits for {} {label}",
            fs.label()
        );
    }
}

#[test]
fn label_characters_follow_the_filesystem_rules() {
    for character in "*?.,;:/\\|+=<>[]\"".chars() {
        let label = format!("A{character}B");
        assert!(
            FilesystemType::Fat32
                .label_character_error(&label)
                .is_some(),
            "{label}"
        );
    }
    for character in "*?:/\\|<>\"".chars() {
        let label = format!("A{character}B");
        assert!(
            FilesystemType::Exfat
                .label_character_error(&label)
                .is_some(),
            "{label}"
        );
    }
    for filesystem in FilesystemType::ALL {
        assert!(filesystem.label_character_error("BACKUP").is_none());
        assert!(filesystem.label_character_error("A\u{0001}B").is_some());
        assert!(filesystem.label_character_error("A\0B").is_some());
    }
    assert!(
        FilesystemType::Exfat
            .label_character_error("BACKUP.2026")
            .is_none()
    );
    assert!(
        FilesystemType::Ntfs
            .label_character_error("BACKUP.2026")
            .is_none()
    );
}

#[test]
fn lsblk_and_fstab_parsers_normalize_known_and_placeholder_types() {
    for (raw, expected) in [
        ("vfat\n", Some("FAT32")),
        ("fat", Some("FAT32")),
        ("msdos", Some("FAT32")),
        ("ntfs\n", Some("NTFS")),
        ("exfat", Some("exFAT")),
        ("ext4\n", Some("ext4")),
        ("btrfs", Some("btrfs")),
        ("xfs\n", Some("xfs")),
        ("   \n", None),
    ] {
        assert_eq!(parse_lsblk_fstype(raw).as_deref(), expected, "{raw:?}");
    }
    assert_eq!(fstab_display_name("auto"), None);
    assert_eq!(fstab_display_name("none"), None);
    assert_eq!(fstab_display_name("vfat").as_deref(), Some("FAT32"));
    assert_eq!(fstab_display_name("ntfs").as_deref(), Some("NTFS"));
    assert_eq!(fstab_display_name("exfat").as_deref(), Some("exFAT"));

    assert_eq!(
        parse_lsblk_size_bytes("32000000000\n"),
        Some(32_000_000_000)
    );
    assert_eq!(parse_lsblk_size_bytes("  4096  extra\n"), Some(4096));
    assert_eq!(parse_lsblk_size_bytes("not-a-number"), None);
}

#[test]
fn mount_table_helpers_resolve_block_devices_and_mount_points() {
    let mountinfo = "\
10 1 8:1 / /media/usb rw,relatime - vfat /dev/sdb1 rw
11 1 0:42 / /mnt/share rw,relatime - cifs //nas/public rw
";
    let table = MountTable::parse(mountinfo);
    assert_eq!(
        block_device_from_mount_table(&table, Path::new("/media/usb/photos")).as_deref(),
        Some(Path::new("/dev/sdb1"))
    );
    assert_eq!(
        block_device_from_mount_table(&table, Path::new("/mnt/share/doc")),
        None
    );
    assert_eq!(
        mounted_path_from_table(&table, Path::new("/dev/sdb1")).as_deref(),
        Some(Path::new("/media/usb"))
    );
    assert_eq!(
        mounted_path_from_table(&table, Path::new("/dev/sdc1")),
        None
    );
}

#[test]
fn required_drive_tools_generate_distro_specific_install_commands() {
    let all: Vec<_> = FilesystemType::ALL
        .into_iter()
        .map(FilesystemType::required_tool)
        .collect();
    assert_eq!(
        install_command(Some(PackageManager::Pacman), &all).as_deref(),
        Some("sudo pacman -S --needed dosfstools ntfsprogs exfatprogs")
    );
    assert_eq!(
        install_command(Some(PackageManager::Apt), &all).as_deref(),
        Some("sudo apt install dosfstools ntfs-3g exfatprogs")
    );
    assert_eq!(
        install_command(Some(PackageManager::Dnf), &all).as_deref(),
        Some("sudo dnf install dosfstools ntfsprogs exfatprogs")
    );
    assert_eq!(
        install_command(Some(PackageManager::Zypper), &all).as_deref(),
        Some("sudo zypper install dosfstools ntfs-3g exfatprogs")
    );
    assert_eq!(install_command(None, &all), None);
}

#[test]
fn ineligible_without_removable_drive() {
    assert!(!is_eligible(None));
}
