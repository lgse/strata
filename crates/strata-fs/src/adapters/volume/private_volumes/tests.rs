// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::*;
use crate::test_support::isolated_test;

const HOME_LUKS: &str = "CRYPT-LUKS2-11111111111111111111111111111111-root";
const VAULT_LUKS: &str = "CRYPT-LUKS2-22222222222222222222222222222222-vault";

/// A `/sys/dev/block` of `(device, dm uuid, devices below)`.
fn sysfs(devices: &[(&str, Option<&str>, &[&str])]) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("sysfs");
    for (device, uuid, below) in devices {
        let node = root.path().join(device);
        std::fs::create_dir_all(node.join("slaves")).expect("node");
        if let Some(uuid) = uuid {
            std::fs::create_dir_all(node.join("dm")).expect("dm");
            std::fs::write(node.join("dm/uuid"), format!("{uuid}\n")).expect("uuid");
        }
        for lower in *below {
            symlink(root.path().join(lower), node.join("slaves").join(lower)).expect("slave");
        }
    }
    root
}

fn detected(mountinfo: &str, devices: &[(&str, Option<&str>, &[&str])]) -> Vec<PathBuf> {
    let sysfs = sysfs(devices);
    detect(
        &MountTable::parse(mountinfo),
        sysfs.path(),
        Path::new("/home/me"),
        &|node| (node == Path::new("/dev/mapper/pool")).then_some((253, 7)),
    )
}

#[test]
fn only_volumes_encrypted_apart_from_the_home_directory_are_detected() {
    let plain_home = "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n";
    let luks_home = "22 1 253:0 / / rw - ext4 /dev/mapper/root rw\n";
    let devices: &[(&str, Option<&str>, &[&str])] = &[
        ("8:2", None, &[]),
        ("8:17", None, &[]),
        ("253:0", Some(HOME_LUKS), &["8:2"]),
        ("253:3", Some(VAULT_LUKS), &["8:17"]),
        // Logical volumes on the home directory's container, and on the vault's.
        ("253:4", Some("LVM-homedata"), &["253:0"]),
        ("253:5", Some("LVM-vaultdata"), &["253:3"]),
        (
            "253:6",
            Some("CRYPT-VERITY-33333333333333333333333333333333-usr"),
            &["8:17"],
        ),
        ("253:7", Some(VAULT_LUKS), &["8:17"]),
    ];
    for (name, mounts, expected) in [
        (
            "a LUKS drive beside an unencrypted home",
            format!(
                "{plain_home}30 22 253:3 / /run/media/me/vault rw - ext4 /dev/mapper/vault rw\n"
            ),
            vec!["/run/media/me/vault"],
        ),
        (
            "a second LUKS container beside an encrypted home",
            format!("{luks_home}30 22 253:3 / /mnt/vault rw - ext4 /dev/mapper/vault rw\n"),
            vec!["/mnt/vault"],
        ),
        (
            "a logical volume on another container, but not one on the home directory's",
            format!(
                "{luks_home}30 22 253:4 / /data rw - xfs /dev/mapper/homedata rw\n\
                 31 22 253:5 / /srv/vault rw - xfs /dev/mapper/vaultdata rw\n"
            ),
            vec!["/srv/vault"],
        ),
        (
            "Btrfs, whose mount shows an anonymous device",
            format!("{plain_home}30 22 0:40 /@ /mnt/pool rw - btrfs /dev/mapper/pool rw\n"),
            vec!["/mnt/pool"],
        ),
        (
            "not the root filesystem's container beside a separately encrypted home",
            format!("{luks_home}30 22 253:3 / /home rw - ext4 /dev/mapper/vault rw\n"),
            vec![],
        ),
        (
            "several, in the same order whatever order the table is walked in",
            format!(
                "{plain_home}30 22 253:3 / /run/media/me/vault rw - ext4 /dev/mapper/vault rw\n\
                 31 22 0:40 /@ /mnt/pool rw - btrfs /dev/mapper/pool rw\n\
                 32 22 253:5 / /srv/vault rw - xfs /dev/mapper/vaultdata rw\n"
            ),
            vec!["/mnt/pool", "/run/media/me/vault", "/srv/vault"],
        ),
        (
            "neither a verity mapping nor a plain partition nor a network share",
            format!(
                "{plain_home}30 22 253:6 / /usr ro - erofs /dev/mapper/usr ro\n\
                 31 22 8:17 / /mnt/usb rw - ext4 /dev/sdb1 rw\n\
                 32 22 0:50 / /mnt/share rw - cifs //server/share rw\n"
            ),
            vec![],
        ),
        (
            "not a volume another mount covers",
            format!(
                "{plain_home}30 22 253:3 / /mnt/vault rw - ext4 /dev/mapper/vault rw\n\
                 31 22 8:17 / /mnt/vault rw - ext4 /dev/sdb1 rw\n"
            ),
            vec![],
        ),
    ] {
        let expected: Vec<PathBuf> = expected.into_iter().map(PathBuf::from).collect();
        assert_eq!(detected(&mounts, devices), expected, "{name}");
    }
}

#[test]
fn encrypting_overlays_are_volumes_unless_they_hold_the_home_directory() {
    let plain_home = "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n";
    let devices: &[(&str, Option<&str>, &[&str])] = &[
        ("8:2", None, &[]),
        ("8:17", None, &[]),
        ("253:3", Some(VAULT_LUKS), &["8:17"]),
    ];
    for (name, mounts, expected) in [
        (
            "each encrypting overlay, at its mount point",
            "40 22 0:60 / /home/me/Vault rw - fuse.gocryptfs /home/me/.vault rw\n\
             41 22 0:61 / /mnt/cry rw - fuse.cryfs cryfs@/srv/cry rw\n\
             42 22 0:62 / /mnt/secure rw - fuse.securefs securefs rw\n\
             43 22 0:63 / /home/me/Enc rw - fuse.encfs encfs rw\n\
             44 22 0:64 / /home/me/Private rw - ecryptfs /home/me/.Private rw\n"
                .to_owned(),
            vec![
                "/home/me/Enc",
                "/home/me/Private",
                "/home/me/Vault",
                "/mnt/cry",
                "/mnt/secure",
            ],
        ),
        (
            "a mount point with an escaped name",
            "40 22 0:60 / /home/me/My\\040Vault rw - fuse.gocryptfs /home/me/.v rw\n".to_owned(),
            vec!["/home/me/My Vault"],
        ),
        (
            "neither an eCryptfs home nor an eCryptfs /home holding it",
            "40 22 0:60 / /home rw - ecryptfs /.home rw\n\
             41 40 0:61 / /home/me rw - ecryptfs /home/.ecryptfs/me/.Private rw\n"
                .to_owned(),
            vec![],
        ),
        (
            "not a FUSE filesystem that encrypts nothing",
            "40 22 0:60 / /mnt/ssh rw - fuse.sshfs me@host: rw\n\
             41 22 0:61 / /mnt/pool rw - fuse.mergerfs pool rw\n\
             42 22 0:62 / /mnt/plain rw - fuse plain rw\n"
                .to_owned(),
            vec![],
        ),
        (
            "not an overlay an ordinary mount covers",
            "40 22 0:60 / /mnt/vault rw - fuse.gocryptfs /srv/.vault rw\n\
             41 22 8:17 / /mnt/vault rw - ext4 /dev/sdb1 rw\n"
                .to_owned(),
            vec![],
        ),
        (
            "a vault inside a LUKS drive, and the drive",
            "30 22 253:3 / /mnt/drive rw - ext4 /dev/mapper/vault rw\n\
             40 30 0:60 / /mnt/drive/vault rw - fuse.gocryptfs /mnt/drive/.vault rw\n"
                .to_owned(),
            vec!["/mnt/drive", "/mnt/drive/vault"],
        ),
        (
            "not a LUKS /home under an eCryptfs home, which is the home directory's own",
            "30 22 253:3 / /home rw - ext4 /dev/mapper/vault rw\n\
             40 30 0:60 / /home/me rw - ecryptfs /home/.ecryptfs/me/.Private rw\n"
                .to_owned(),
            vec![],
        ),
    ] {
        let expected: Vec<PathBuf> = expected.into_iter().map(PathBuf::from).collect();
        assert_eq!(
            detected(&format!("{plain_home}{mounts}"), devices),
            expected,
            "{name}"
        );
    }
}

fn mode_of(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_volumes_store_is_this_users_own_private_folder() {
    let volume = tempfile::tempdir().expect("volume");
    let folder = volume
        .path()
        .join(format!(".strata-{}", rustix::process::geteuid().as_raw()));
    let declared = declare_for_test(volume.path());

    assert!(Store::open(volume.path(), false).is_none() && !folder.exists());
    let store = Store::open(volume.path(), true).expect("created");
    std::fs::write(store.path().join("kept"), b"x").expect("write through the store");
    drop(store);
    assert!(folder.join("kept").is_file());
    assert_eq!(mode_of(&folder), 0o700);

    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("loosen");
    assert!(Store::open(volume.path(), false).is_some());
    assert_eq!(
        mode_of(&folder),
        0o700,
        "a loosened folder is made private again"
    );

    // A link planted in its place could lead back to the system disk.
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    std::fs::remove_dir_all(&folder).expect("remove");
    symlink(elsewhere.path(), &folder).expect("plant");
    assert!(Store::open(volume.path(), true).is_none());
    std::fs::remove_file(&folder).expect("unplant");

    std::fs::set_permissions(volume.path(), std::fs::Permissions::from_mode(0o555))
        .expect("read-only");
    assert!(
        Store::open(volume.path(), true).is_none(),
        "a volume that cannot be written has no store"
    );
    std::fs::set_permissions(volume.path(), std::fs::Permissions::from_mode(0o755))
        .expect("writable");

    drop(declared);
    assert!(Store::open(volume.path(), true).is_none() && !folder.exists());
}

#[test]
fn a_path_belongs_to_the_innermost_volume_it_is_inside() {
    let outer = tempfile::tempdir().expect("outer");
    let inner = outer.path().join("inner");
    let beside = outer.path().with_extension("beside");
    std::fs::create_dir_all(&inner).expect("inner");
    std::fs::write(inner.join("c"), b"").expect("file");
    let link = tempfile::tempdir().expect("ordinary folder");
    symlink(&inner, link.path().join("shortcut")).expect("link");
    let _outer = declare_for_test(outer.path());
    let _inner = declare_for_test(&inner);

    assert_eq!(
        root_for(&outer.path().join("a/b")).as_deref(),
        Some(outer.path())
    );
    assert_eq!(root_for(&inner.join("c")).as_deref(), Some(inner.as_path()));
    assert_eq!(
        root_for(&beside),
        None,
        "a name that only starts the same is outside"
    );
    let through_link = link.path().join("shortcut/c");
    assert_eq!(root_for(&through_link), None);
    assert_eq!(
        resolved_root_for(&through_link),
        std::fs::canonicalize(&inner).ok()
    );
}

#[test]
fn the_preference_takes_every_volume_away_and_gives_it_back() {
    isolated_test(
        "adapters::volume::private_volumes::tests::the_preference_takes_every_volume_away_and_gives_it_back",
        || {
            let volume = tempfile::tempdir().expect("volume");
            let _declared = declare_for_test(volume.path());
            let inside = volume.path().join("file");
            let changes = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&changes);
            let subscription = subscribe(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            assert_eq!(root_for(&inside).as_deref(), Some(volume.path()));

            set_enabled(false);
            assert!(root_for(&inside).is_none() && roots().is_empty());
            assert!(Store::open(volume.path(), true).is_none());
            set_enabled(false);
            assert_eq!(changes.load(Ordering::SeqCst), 1, "told once per change");

            set_enabled(true);
            assert_eq!(roots(), [volume.path().to_path_buf()]);
            assert_eq!(changes.load(Ordering::SeqCst), 2);

            drop(subscription);
            set_enabled(false);
            assert_eq!(changes.load(Ordering::SeqCst), 2);
        },
    );
}

#[test]
fn a_vault_inside_an_encrypted_drive_is_a_volume_of_its_own() {
    isolated_test(
        "adapters::volume::private_volumes::tests::a_vault_inside_an_encrypted_drive_is_a_volume_of_its_own",
        || {
            let drive = tempfile::tempdir().expect("drive");
            let vault = drive.path().join("vault");
            let share = drive.path().join("share");
            for folder in [&vault, &share] {
                std::fs::create_dir_all(folder).expect("mount point");
            }
            let mountinfo = format!(
                "22 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
                 30 22 253:3 / {drive} rw - ext4 /dev/mapper/vault rw\n\
                 40 30 0:60 / {vault} rw - fuse.gocryptfs {drive}/.vault rw\n\
                 41 30 0:61 / {share} rw - fuse.sshfs me@host: rw\n",
                drive = drive.path().display(),
                vault = vault.display(),
                share = share.display(),
            );
            let roots = detected(
                &mountinfo,
                &[("8:17", None, &[]), ("253:3", Some(VAULT_LUKS), &["8:17"])],
            );
            assert_eq!(roots, [drive.path().to_path_buf(), vault.clone()]);
            crate::adapters::volume::set_mountinfo_for_isolated_test(Some(mountinfo));
            let _declared: Vec<DeclaredVolume> =
                roots.iter().map(|root| declare_for_test(root)).collect();

            assert_eq!(root_for(&vault.join("note")), Some(vault.clone()));
            assert_eq!(
                root_for(&drive.path().join("photo")).as_deref(),
                Some(drive.path())
            );
            assert_eq!(
                root_for(&share.join("file")),
                None,
                "a share mounted on the drive is not on it"
            );
            crate::adapters::volume::set_mountinfo_for_isolated_test(None);
        },
    );
}
