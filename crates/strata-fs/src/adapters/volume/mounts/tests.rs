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
        t.remote_share_mounts().collect::<Vec<_>>(),
        vec![
            Path::new("/mnt/nfs"),
            Path::new("/run/user/1000/gvfs"),
            Path::new("/mnt/my share"),
        ]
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
    for (fs, rem, out, steps) in [
        ("nfs4", true, true, false),
        ("cifs", true, true, false),
        ("fuse.sshfs", true, true, false),
        ("fuse.gvfsd-fuse", true, true, true),
        ("fuse.rclone", true, true, true),
        ("9p", true, true, false),
        ("fuseblk", true, false, false),
        ("fusectl", true, true, false),
        ("ext4", false, false, false),
        ("vfat", false, false, false),
    ] {
        let m = MountType {
            fs_type: fs.into(),
            super_options: String::new(),
        };
        assert_eq!(is_remote_fs_type(fs), rem, "{fs}");
        assert_eq!(m.outside_writers(), out, "{fs}");
        assert_eq!(m.renames_folders_in_steps(), steps, "{fs}");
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
