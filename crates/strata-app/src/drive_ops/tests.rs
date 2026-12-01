// SPDX-License-Identifier: MIT

use std::{os::unix::fs::PermissionsExt, path::Path};

use glib::variant::ObjectPath;
use strata_fs::adapters::MountTable;

use super::*;

fn obj(p: &str) -> ObjectPath {
    ObjectPath::try_from(p).unwrap()
}

#[test]
fn format_device_and_error_classification() {
    for (fs, kind, quick) in [
        (FilesystemType::Fat32, "vfat", true),
        (FilesystemType::Ntfs, "ntfs", false),
        (FilesystemType::Exfat, "exfat", true),
    ] {
        let mut methods = Vec::new();
        let mock = |path: &str, iface: &str, method: &str, params: &glib::Variant| {
            methods.push(method.to_owned());
            if method == "ResolveDevice" {
                let spec = glib::VariantDict::new(Some(&params.child_value(0)));
                assert_eq!(
                    spec.lookup::<String>("path").unwrap().as_deref(),
                    Some("/dev/p")
                );
                return Ok((vec![obj("/org/freedesktop/UDisks2/block_devices/p")],).to_variant());
            }
            assert_eq!(
                (path, iface),
                (
                    "/org/freedesktop/UDisks2/block_devices/p",
                    "org.freedesktop.UDisks2.Block"
                )
            );
            assert_eq!(params.child_value(0).get::<String>().unwrap(), kind);
            let opts = glib::VariantDict::new(Some(&params.child_value(1)));
            assert_eq!(
                opts.lookup::<bool>("update-partition-type").unwrap(),
                Some(true)
            );
            assert_eq!(
                opts.lookup::<String>("label").unwrap().as_deref(),
                Some("Backup")
            );
            assert_eq!(
                opts.lookup::<String>("erase").unwrap().as_deref(),
                (!quick).then_some("zero")
            );
            assert_eq!(
                opts.lookup::<Vec<String>>("mkfs-args").unwrap(),
                (fs == FilesystemType::Fat32).then(|| vec!["-F".into(), "32".into()])
            );
            Ok(().to_variant())
        };
        format_device(Path::new("/dev/p"), fs, "Backup", quick, mock).unwrap();
        assert_eq!(methods, ["ResolveDevice", "Format"]);
    }

    for paths in [vec![], vec!["/a", "/b"]] {
        let res = format_device(
            Path::new("/dev/x"),
            FilesystemType::Exfat,
            "",
            true,
            |_, _, _, _| Ok((paths.iter().map(|p| obj(p)).collect::<Vec<_>>(),).to_variant()),
        );
        assert!(matches!(res, Err(DriveOpError::DeviceNotFound)));
    }
    let err = format_device(
        Path::new("/dev/x"),
        FilesystemType::Exfat,
        "",
        true,
        |_, _, m, _| {
            if m == "ResolveDevice" {
                Ok((vec![obj("/p")],).to_variant())
            } else {
                Err(DriveOpError::CommandFailed("boom".into()))
            }
        },
    );
    assert!(matches!(err, Err(DriveOpError::CommandFailed(m)) if m == "boom"));

    let cancelled = gio::DBusError::new_for_dbus_error(
        "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed",
        "",
    );
    assert!(matches!(
        DriveOpError::from(cancelled),
        DriveOpError::Cancelled
    ));
    assert!(matches!(
        DriveOpError::from(glib::Error::new(gio::IOErrorEnum::Cancelled, "")),
        DriveOpError::Cancelled
    ));
    let failed = gio::DBusError::new_for_dbus_error("org.freedesktop.UDisks2.Error.Failed", "busy");
    assert!(
        matches!(DriveOpError::from(failed), DriveOpError::CommandFailed(m) if m.contains("busy"))
    );
}

#[test]
fn labels_parsers_mounts_usage_and_tools() {
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o111)).unwrap();
    let usage = usage_for_path(root.path());
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let (total, avail) = usage.unwrap();
    assert!(total > 0 && avail <= total);

    for (fs, label, fits) in [
        (FilesystemType::Exfat, "😀".repeat(5), true),
        (FilesystemType::Exfat, "😀".repeat(6), false),
        (FilesystemType::Fat32, "ARCH_202609".into(), true),
        (FilesystemType::Fat32, "ÉTIQUETTE12".into(), false),
        (FilesystemType::Ntfs, "😀".repeat(16), true),
        (FilesystemType::Ntfs, "😀".repeat(17), false),
    ] {
        assert_eq!(
            (fs.label_fits(&label), fs.label_error(&label).is_none()),
            (fits, fits)
        );
    }
    assert!("*?.,;:/\\|+=<>[]\"".chars().all(|c| {
        FilesystemType::Fat32
            .label_character_error(&format!("A{c}B"))
            .is_some()
    }));
    assert!("*?:/\\|<>\"".chars().all(|c| {
        FilesystemType::Exfat
            .label_character_error(&format!("A{c}B"))
            .is_some()
    }));
    assert!(
        FilesystemType::ALL
            .iter()
            .all(|fs| fs.label_character_error("BACKUP").is_none()
                && fs.label_character_error("A\0B").is_some())
    );
    assert!(
        FilesystemType::Exfat
            .label_character_error("BACKUP.2026")
            .is_none()
    );

    for (raw, exp) in [
        ("vfat\n", Some("FAT32")),
        ("ntfs\n", Some("NTFS")),
        ("exfat", Some("exFAT")),
        (" \n", None),
    ] {
        assert_eq!(parse_lsblk_fstype(raw).as_deref(), exp);
    }
    assert_eq!(
        (
            fstab_display_name("auto"),
            fstab_display_name("vfat").as_deref()
        ),
        (None, Some("FAT32"))
    );
    assert_eq!(
        (
            parse_lsblk_size_bytes("  4096 extra\n"),
            parse_lsblk_size_bytes("bad")
        ),
        (Some(4096), None)
    );

    let table = MountTable::parse(
        "10 1 8:1 / /media/usb rw - vfat /dev/sdb1 rw\n11 1 0:42 / /mnt/s rw - cifs //nas/p rw\n",
    );
    assert_eq!(
        block_device_from_mount_table(&table, Path::new("/media/usb/a")).as_deref(),
        Some(Path::new("/dev/sdb1"))
    );
    assert_eq!(
        block_device_from_mount_table(&table, Path::new("/mnt/s/a")),
        None
    );
    assert_eq!(
        mounted_path_from_table(&table, Path::new("/dev/sdb1")).as_deref(),
        Some(Path::new("/media/usb"))
    );
    assert!(
        tool_path("sh").is_some()
            && tool_path("strata-missing-tool").is_none()
            && !is_eligible(None)
    );
}
