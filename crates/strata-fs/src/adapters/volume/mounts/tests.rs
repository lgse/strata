// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path, time::Duration};

use super::{
    FAT32_MAX_FILE_SIZE, MountKey, MountTable, MountType, holds_symlinks, is_remote_fs_type,
    max_file_size, unescape,
};
use crate::{
    adapters::volume::names::{
        NameEncoding, NameLimit, NameProfile, NameRules, PrivateUse, Reserved, Strip,
    },
    services::{IdentityTraits, InodeNumbers},
};

const SAMPLE: &str = "\
22 1 0:20 / / rw,relatime shared:1 - ext4 /dev/sda2 rw
40 22 0:36 / /mnt/nfs rw,relatime shared:22 - nfs4 server:/export rw,vers=4.2
41 40 8:17 / /mnt/nfs/local rw,relatime shared:23 - ext4 /dev/sdb1 rw
52 22 0:45 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
60 22 0:50 / /mnt/my\\040share rw - cifs //server/share rw
malformed line without separator
";

#[test]
fn mount_table_parses_paths_escapes_bytes_keys_and_nesting() {
    let t = MountTable::parse(SAMPLE);
    for (path, fs, mp, is_rem) in [
        ("/home/user/file", "ext4", "/", false),
        ("/mnt/nfs/docs", "nfs4", "/mnt/nfs", true),
        ("/mnt/nfs/local/file", "ext4", "/mnt/nfs/local", false),
        ("/mnt/nfsdata", "ext4", "/", false),
        ("/mnt/my share/file", "cifs", "/mnt/my share", true),
        (
            "/run/user/1000/gvfs/smb-share/file",
            "fuse.gvfsd-fuse",
            "/run/user/1000/gvfs",
            true,
        ),
    ] {
        let p = Path::new(path);
        assert_eq!(t.fs_type_for(p), Some(fs), "{path}");
        assert_eq!(t.mount_point_for(p), Some(Path::new(mp)), "{path}");
        assert_eq!(
            t.fs_type_for(p).is_some_and(is_remote_fs_type),
            is_rem,
            "{path}"
        );
    }
    assert_eq!(
        t.mount_of(41).map(|(m, _)| m.fs_type.as_str()),
        Some("ext4")
    );
    assert_eq!(t.mount_of(99), None);

    let share = t.mount_for(Path::new("/mnt/my share/file")).expect("share");
    assert_eq!(
        share,
        MountKey {
            mount_id: 60,
            device: (0, 50),
            mount_point: "/mnt/my share".into(),
            fs_type: "cifs".into(),
        }
    );
    let remounted = MountTable::parse(SAMPLE.replace("60 22 0:50", "61 22 0:50"));
    assert_ne!(
        remounted.mount_for(Path::new("/mnt/my share/file")),
        Some(share)
    );
    assert!(
        t.is_mount_point(Path::new("/mnt/my share"))
            && !t.is_mount_point(Path::new("/mnt/nfs/docs"))
    );
    assert_eq!(
        t.trash_scan_mounts().collect::<Vec<_>>(),
        vec![Path::new("/"), Path::new("/mnt/nfs/local")]
    );
    assert!(
        MountTable::parse("1 0 0:1 / /mnt/nfs rw - nfs4 s:/e rw\n")
            .fs_type_for(Path::new("rel"))
            .is_none()
    );

    assert_eq!(unescape("a\\040b\\134c"), "a b\\c");
    assert_eq!(unescape("not\\9octal"), "not\\9octal");
    let raw = MountTable::parse(b"1 0 8:1 / / rw - ext4 /dev/root rw\n2 1 0:2 / /mnt/\xff\\040disk rw - fuse.test src-\xfe rw\n3 1 0:3 / /bad rw - \xff x rw\n");
    let mp = Path::new(OsStr::from_bytes(b"/mnt/\xff disk"));
    assert_eq!(raw.mount_point_for(&mp.join("report")), Some(mp));
    let binds = MountTable::parse(
        "41 22 0:61 /mtp:host=Pixel/Internal\\040storage /home/u/phone rw - fuse.gvfsd-fuse gvfsd-fuse rw\n",
    );
    let (_, site) = binds.mount_of(41).expect("mount");
    assert_eq!(site.point, Path::new("/home/u/phone"));
    assert_eq!(site.root, Path::new("/mtp:host=Pixel/Internal storage"));
}

#[test]
fn mount_classification_inodes_handles_smb_timeouts_and_name_profiles() {
    let table = MountTable::parse(
        "\
70 22 0:60 / /m/cifs rw - cifs //s/a rw,vers=3.1.1,cache=strict,serverino,mapposix,actimeo=1
71 22 0:61 / /m/cifs-nc rw - cifs //s/b rw,vers=3.1.1,nocase,nounix,mapposix,actimeo=1,closetimeo=0,acregmax=5
72 22 0:62 / /m/sshfs rw - fuse.sshfs host:/ rw
73 22 0:63 / /m/ext4 rw - ext4 /dev/sdc1 rw
74 22 0:64 / /m/smb-px rw - smb3 //s/e rw,vers=3.1.1,posix,serverino,closetimeo=5,actimeo=0
75 22 8:33 / /m/vfat rw - vfat /dev/sdc2 rw,codepage=437,iocharset=ascii,utf8
76 22 8:34 / /m/exfat rw - exfat /dev/sdc3 rw,iocharset=utf8
77 22 8:35 / /m/msdos rw - msdos /dev/sdc4 rw
78 22 0:65 / /m/ntfs3-wn rw - ntfs3 /dev/sdc5 rw,windows_names,iocharset=utf8
79 22 0:66 / /m/jfs rw - jfs /dev/sdc6 rw
80 22 0:67 / /m/nfs4 rw - nfs4 s:/m rw,vers=4.2
81 22 8:42 / /m/fuseblk rw - fuseblk /dev/sdd3 rw
82 22 8:43 / /m/vfat-u8 rw - vfat /dev/sdb1 rw,iocharset=utf8
83 22 8:44 / /m/vfat-asc rw - vfat /dev/sdb2 rw,iocharset=ascii
84 22 0:68 / /m/smb-mc rw - smb3 //s/g rw,nounix,mapchars
85 22 0:69 / /m/hfs rw - hfsplus /dev/sdb5 rw,nls=utf8
86 22 0:70 / /m/fuse rw - fuse.example ex rw
87 22 0:71 / /m/ntfs3 rw - ntfs3 /dev/sdb6 rw,iocharset=utf8
",
    );

    // Identity traits, file-handle policy, and SMB deferred close / attribute cache.
    for (id, numbers, folder_births, server_numbers) in [
        (70, InodeNumbers::Renewed, true, true),
        (71, InodeNumbers::Renewed, true, false),
        (73, InodeNumbers::Kept, true, false),
        (76, InodeNumbers::Renewed, false, false),
        (79, InodeNumbers::Unknown, true, false),
        (80, InodeNumbers::Kept, true, false),
    ] {
        let m = table.mount_of(id).expect("m").0;
        let expected = IdentityTraits {
            numbers,
            folder_births,
            made_up_births: matches!(id, 70 | 71),
        };
        assert_eq!(m.identity(), expected, "{id}");
        assert_eq!(m.server_numbers(), server_numbers, "{id}");
    }
    for (id, birth, wanted) in [
        (Some(80), None, true),
        (Some(80), Some((0, 0)), true),
        (Some(80), Some((1_700_000_000, 5)), false),
        (Some(73), None, true),
        (Some(72), None, false),
        (Some(81), None, false),
        (None, None, false),
    ] {
        assert_eq!(table.wants_file_handle(id, birth), wanted);
    }
    let s = Duration::from_secs;
    for (id, def, cache) in [
        (70, Some(s(1)), Some(s(1))),
        (71, Some(Duration::ZERO), Some(s(5))),
        (74, Some(s(5)), None),
        (80, None, None),
    ] {
        let m = table.mount_of(id).expect("m").0;
        assert_eq!(m.deferred_close(), def, "{id}");
        assert_eq!(m.attribute_cache(), cache, "{id}");
    }

    // Remote share, outside_writers, and stepwise folder rename classification.
    let shares = MountTable::parse(format!(
        "{SAMPLE}70 22 8:33 / /media/USB rw - fuseblk /dev/sdc1 rw\n71 22 0:60 / /pool rw - fuse.mergerfs d rw\n"
    ));
    assert!(!shares.is_remote_share(Path::new("/media/USB/p")));
    assert!(!shares.is_remote_share(Path::new("/pool/m")));
    assert!(shares.is_remote_share(Path::new("/mnt/nfs/d")));
    for (fs, rem, out, steps, network) in [
        ("nfs4", true, true, false, true),
        ("cifs", true, true, false, true),
        ("fuse.sshfs", true, true, false, true),
        ("fuse.gvfsd-fuse", true, true, true, false),
        ("fuse.rclone", true, true, true, true),
        ("fuse.portal", true, true, true, false),
        ("9p", true, true, false, false),
        ("fuseblk", true, false, false, false),
        ("fusectl", true, true, false, false),
        ("ext4", false, false, false, false),
        ("vfat", false, false, false, false),
    ] {
        let m = MountType {
            fs_type: fs.into(),
            super_options: String::new(),
        };
        assert_eq!(is_remote_fs_type(fs), rem, "{fs}");
        assert_eq!(m.outside_writers(), out, "{fs}");
        assert_eq!(m.renames_folders_in_steps(), steps, "{fs}");
        assert_eq!(m.is_network_share(), network, "{fs}");
    }

    // Name profiles, symlink support, & FAT32 max file size across driver families.
    let posix = |bytes, learns| NameProfile {
        rules: NameRules::Posix,
        strip: Strip::None,
        reserved: Reserved::None,
        encoding: NameEncoding::AnyBytes,
        mapped: None,
        limit: NameLimit {
            bytes,
            ..NameLimit::default()
        },
        folds: false,
        learns,
    };
    let win = |reserved, encoding, learns| NameProfile {
        rules: NameRules::Windows,
        strip: Strip::Trailing,
        reserved,
        encoding,
        mapped: None,
        limit: NameLimit {
            units: Some(255),
            ..NameLimit::default()
        },
        folds: false,
        learns,
    };
    let fat = |enc| NameProfile {
        folds: true,
        ..win(Reserved::Bare, enc, false)
    };
    let smb = |enc, mapped| NameProfile {
        mapped,
        limit: NameLimit {
            bytes: Some(255),
            units: Some(255),
            folder_bytes: Some(213),
        },
        folds: true,
        ..win(Reserved::Full, enc, false)
    };
    let smb_px = NameProfile {
        encoding: NameEncoding::Utf8,
        limit: NameLimit {
            bytes: Some(255),
            folder_bytes: Some(213),
            ..NameLimit::default()
        },
        ..posix(Some(255), false)
    };
    let hfs = NameProfile {
        encoding: NameEncoding::Utf8,
        limit: NameLimit {
            units: Some(255),
            ..NameLimit::default()
        },
        ..posix(None, false)
    };
    let f32 = Some(FAT32_MAX_FILE_SIZE);
    let check = |id, dev, nmax, prof, links, max_sz| {
        let m = table.mount_of(id).expect("m").0;
        assert_eq!(m.name_profile(dev, nmax), prof, "{id}");
        assert_eq!(holds_symlinks(&m.fs_type, dev), links, "{id}");
        assert_eq!(max_file_size(&m.fs_type, dev), max_sz, "{id}");
    };
    use NameEncoding::{Ascii, Utf8, Utf8Bmp};
    use PrivateUse::{Sfm, Sfu};
    use Reserved::{Bare, Full};
    check(73, None, 255, posix(Some(255), false), None, None);
    check(73, None, 0, posix(None, false), None, None);
    check(75, None, 1530, fat(Utf8), Some(false), f32);
    check(82, None, 1530, fat(Utf8Bmp), Some(false), f32);
    check(83, None, 1530, fat(Ascii), Some(false), f32);
    check(77, None, 12, fat(Utf8), Some(false), f32);
    check(76, None, 1530, fat(Utf8), Some(false), None);
    check(81, Some("vfat"), 255, fat(Utf8), Some(false), f32);
    check(81, Some("ntfs"), 255, win(Full, Utf8, false), None, None);
    check(81, None, 255, win(Bare, Utf8, true), None, None);
    check(87, None, 255, win(Bare, Utf8, false), None, None);
    check(78, None, 255, win(Full, Utf8, false), None, None);
    check(70, None, 255, smb(Utf8, Some(Sfm)), None, None);
    check(71, None, 255, smb(Utf8Bmp, Some(Sfm)), None, None);
    check(84, None, 255, smb(Utf8, Some(Sfu)), None, None);
    check(74, None, 255, smb_px, None, None);
    check(72, None, 255, posix(Some(255), true), None, None);
    check(85, None, 255, hfs, None, None);
    check(86, None, 10, posix(Some(64), true), None, None);
    check(86, None, 10_000, posix(Some(4095), true), None, None);
}

#[test]
fn local_block_mounts_filters_virtual_remote_loops_and_deduplicates_subvolumes() {
    let table = MountTable::parse(
        "\
10 1 0:28 /@ / rw - btrfs /dev/mapper/root rw,subvol=/@
11 10 0:29 /@home /home rw - btrfs /dev/mapper/root rw,subvol=/@home
12 10 0:30 /@pkg /var/cache/pacman/pkg rw - btrfs /dev/mapper/root rw,subvol=/@pkg
13 10 259:1 / /boot rw - vfat /dev/nvme0n1p1 rw
14 10 259:1 /sub /mnt/boot-bind rw - vfat /dev/nvme0n1p1 rw
15 10 254:2 / /mnt/data rw - ext4 /dev/mapper/vg-data rw
16 10 8:17 / /media/usb rw - fuseblk /dev/sdb1 rw
17 10 0:40 / /tmp rw - tmpfs tmpfs rw
18 10 0:41 / /proc rw - proc proc rw
19 10 0:42 / /mnt/nfs rw - nfs4 nas:/export rw
20 10 0:43 / /mnt/smb rw - cifs //nas/share rw
21 10 0:44 / /mnt/ssh rw - fuse.sshfs host:/path rw
22 10 0:45 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
23 10 7:0 / /snap/core/1 ro - squashfs /dev/loop0 ro
24 10 253:0 / /mnt/zram rw - ext4 /dev/zram0 rw
25 10 259:5 / /var/lib/docker/overlay2 rw - ext4 /dev/nvme0n1p5 rw
26 10 259:6 / /mnt/overmounted rw - ext4 /dev/nvme0n1p6 rw
27 10 0:46 / /mnt/overmounted rw - tmpfs tmpfs rw
28 10 0:47 / /mnt/auto rw - autofs systemd-1 rw
29 10 0:48 / /mnt/pool rw - fuse.mergerfs /a:/b rw
",
    );
    let found: Vec<(String, String)> = table
        .local_block_mounts()
        .into_iter()
        .map(|m| {
            (
                m.mount_point.to_string_lossy().into_owned(),
                m.source.to_string_lossy().into_owned(),
            )
        })
        .collect();
    assert_eq!(
        found,
        vec![
            ("/".into(), "/dev/mapper/root".into()),
            ("/boot".into(), "/dev/nvme0n1p1".into()),
            ("/mnt/data".into(), "/dev/mapper/vg-data".into()),
            ("/media/usb".into(), "/dev/sdb1".into()),
        ]
    );
    for (path, safe) in [
        ("/", true),
        ("/boot", true),
        ("/mnt/data", true),
        ("/media/usb", true),
        ("/tmp", false),
        ("/proc", false),
        ("/mnt/nfs", false),
        ("/mnt/smb", false),
        ("/mnt/ssh", false),
        ("/mnt/auto", false),
        ("/mnt/pool", false),
        ("/run/user/1000/gvfs", false),
    ] {
        assert_eq!(
            table.is_safe_local_usage_mount(Path::new(path)),
            safe,
            "{path}"
        );
    }
    assert_eq!(
        table.block_device_at(Path::new("/mnt/data")),
        Some(((254, 2), Path::new("/dev/mapper/vg-data")))
    );
}

#[test]
fn deviceless_mounts_are_shares_and_fuse_at_their_own_mount_point() {
    let table = MountTable::parse(
        "\
10 1 8:1 / / rw - ext4 /dev/sda1 rw
11 10 0:40 / /home/a/Drive rw - fuse.rclone remote: rw
12 10 0:41 / /home/a/Vault rw - fuse.gocryptfs /home/a/.vault rw
13 10 0:42 / /home/a/Unnamed rw - fuse /dev/fuse rw
14 10 0:43 / /mnt/nfs rw - nfs4 nas:/export rw
15 10 0:44 / /mnt/smb rw - cifs //nas/share rw
16 10 8:17 / /media/usb rw - fuseblk /dev/sdb1 rw
17 10 0:45 / /media/mac rw - fuse.apfs /dev/sdc2 ro
18 10 0:46 / /tmp rw - tmpfs tmpfs rw
19 10 0:47 / /mnt/covered rw - fuse.rclone remote: rw
20 19 8:33 / /mnt/covered rw - ext4 /dev/sdd1 rw
",
    );
    for (path, deviceless) in [
        ("/home/a/Drive", true),
        ("/home/a/Vault", true),
        ("/home/a/Unnamed", true),
        ("/mnt/nfs", true),
        ("/mnt/smb", true),
        ("/home/a/Drive/Team", false),
        ("/", false),
        ("/media/usb", false),
        ("/media/mac", false),
        ("/tmp", false),
        ("/mnt/covered", false),
    ] {
        assert_eq!(
            table.is_deviceless_mount(Path::new(path)),
            deviceless,
            "{path}"
        );
    }
}

#[test]
fn native_network_mounts_list_nfs_and_cifs_shares_once_from_the_table_alone() {
    let table = MountTable::parse(
        "\
22 1 0:20 / / rw - ext4 /dev/sda2 rw
40 22 0:36 / /mnt/nfs rw - nfs4 server:/export rw
41 22 0:36 / /srv/bind rw - nfs4 server:/export rw
42 22 0:37 / /mnt/old rw - nfs nas:/old rw
43 22 0:38 / /mnt/old rw - cifs //nas/new rw
44 22 0:50 / /mnt/my\\040share rw - cifs //server/my\\040share rw
45 40 0:51 / /mnt/nfs/inner rw - nfs4 server:/inner rw
46 22 0:52 / /mnt/ssh rw - fuse.sshfs me@host:/ rw
47 22 0:45 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
48 22 8:17 / /mnt/usb rw - vfat /dev/sdb1 rw
49 22 0:53 / /mnt/auto rw - autofs systemd-1 rw
50 22 0:54 / /var/lib/docker/volumes/media/_data rw - nfs4 server:/media rw
51 22 0:55 / /var/lib/kubelet/pods/1/volumes/nfs rw - nfs4 server:/pod rw
",
    );
    let mounts: Vec<_> = table
        .native_network_mounts()
        .into_iter()
        .map(|mount| (mount.mount_point, mount.source, mount.fs_type))
        .collect();
    let expected = [
        ("/mnt/nfs", "server:/export", "nfs4"),
        ("/mnt/old", "//nas/new", "cifs"),
        ("/mnt/my share", "//server/my share", "cifs"),
        ("/mnt/nfs/inner", "server:/inner", "nfs4"),
    ]
    .map(|(point, source, fs)| (point.into(), source.into(), fs.to_owned()));
    assert_eq!(mounts, expected);
}
