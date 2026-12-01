// SPDX-License-Identifier: MIT

use std::{error::Error, fs, os::fd::AsFd, path::Path};

use super::{
    super::{
        fs_ops::fs,
        open_local_parent_directory,
        tests::fs_quirks::{FsQuirks, Preset, Quirks},
    },
    MountProfile, Profiles, folder_name_limit, learn_mount_type,
};
use crate::{
    adapters::volume::{
        FAT32_MAX_FILE_SIZE, Family, FuseFormat, MountCapabilities, MountNames, NameEncoding,
        NameLimit, NameProfile, NameRules, Reserved, StrictRule, Strictness, Strip,
        gvfs_bridge_profile, gvfs_profile, learn_mount_capability, mount_capabilities,
    },
    test_support::PrivateContext,
};

fn profile_of(profiles: &Profiles, folder: &Path) -> Result<MountProfile, Box<dyn Error>> {
    Ok(profiles.of(fs(), open_local_parent_directory(folder)?.as_fd()))
}

fn windows(reserved: Reserved, learns: bool) -> NameProfile {
    NameProfile {
        rules: NameRules::Windows,
        strip: Strip::Trailing,
        reserved,
        encoding: NameEncoding::Utf8,
        mapped: None,
        limit: NameLimit {
            units: Some(255),
            ..NameLimit::default()
        },
        folds: false,
        learns,
    }
}

fn gvfs_bridge() -> Quirks {
    Quirks {
        mount_type: Some(("fuse.gvfsd-fuse", "rw,user_id=1000,group_id=1000")),
        ..Quirks::default()
    }
}

#[test]
fn mount_profiles_windows_disks_gvfs_bridges_and_operation_isolation() -> Result<(), Box<dyn Error>>
{
    // Driver profiles, fuse format, and windows_disk() classification.
    let fat = NameProfile {
        folds: true,
        ..windows(Reserved::Bare, false)
    };
    let zfs = || Quirks {
        mount_type: Some(("zfs", "rw,xattr")),
        name_max: Some(1023),
        ..Quirks::default()
    };
    for (quirks, family, max_sz, fuse_fmt, is_win_disk) in [
        (
            Quirks::vfat as Preset,
            Family::Fat,
            Some(FAT32_MAX_FILE_SIZE),
            None,
            true,
        ),
        (
            Quirks::exfat_fuse,
            Family::Fuse,
            None,
            Some(FuseFormat::Exfat),
            true,
        ),
        (Quirks::ntfs3, Family::Ntfs3, None, None, true),
        (Quirks::cifs, Family::Smb, None, None, false),
        (zfs, Family::Zfs, None, None, false),
        (Quirks::sshfs, Family::Fuse, None, None, false),
    ] {
        let r = tempfile::tempdir()?;
        let _s = FsQuirks::install(r.path(), quirks());
        let p = profile_of(&Profiles::default(), r.path())?;
        assert_eq!(
            (p.family, p.max_file_size, p.fuse_format, p.windows_disk()),
            (family, max_sz, fuse_fmt, is_win_disk)
        );
        if matches!(family, Family::Fat) {
            assert_eq!(p.names, fat);
        }
    }

    // GVfs bridge subpaths, bind-mount root rules, URI limits, & PasteDestination same-fs skipping.
    let root = tempfile::tempdir()?;
    let _b = FsQuirks::install(root.path(), gvfs_bridge());
    let phone = root.path().join("mtp:host=Pixel_8");
    let share = root.path().join("smb-share:server=nas.local,share=media");
    let nested = phone.join("Internal storage/smb-share:server=x,share=y");
    let unnamed = root.path().join("plain");
    for d in [&share, &nested, &unnamed] {
        fs::create_dir_all(d)?;
    }
    let profiles = Profiles::default();
    for (folder, exp) in [
        (phone.join("Internal storage"), gvfs_profile("mtp")),
        (nested, gvfs_profile("mtp")),
        (share, gvfs_profile("smb")),
        (unnamed, gvfs_bridge_profile(None)),
    ] {
        assert_eq!(profile_of(&profiles, &folder)?.names, exp);
    }

    let bind = tempfile::tempdir()?;
    let _p = FsQuirks::install(
        bind.path(),
        Quirks {
            mount_root: Some("/mtp:host=Pixel_8/Internal storage"),
            ..gvfs_bridge()
        },
    );
    assert_eq!(
        profile_of(&Profiles::default(), bind.path())?.names,
        gvfs_profile("mtp")
    );
    assert_eq!(
        PrivateContext::new().block_on(folder_name_limit(&gio::File::for_uri(
            "smb://nas.local/media/films"
        ))),
        gvfs_profile("smb").limit
    );

    let smb_fs = || Some(glib::GString::from("smb-share:server=nas,share=media"));
    let dest = super::PasteDestination {
        profile: MountProfile::gvfs("smb"),
        crossing: vec![None, None, None, Some(true)],
        filesystem: smb_fs(),
    };
    assert_eq!(
        dest.fixing(&[
            smb_fs(),
            Some(glib::GString::from("mtp:host=x")),
            None,
            smb_fs()
        ]),
        [false, true, true, true]
    );

    // Operation pins initial profile; re-learning mount type preserves learned capabilities; post-change learning stays scoped.
    let r = tempfile::tempdir()?;
    let scope = FsQuirks::install(r.path(), Quirks::ntfs3());
    let op = Profiles::default();
    let before = profile_of(&op, r.path())?;
    let remounted = windows(Reserved::Full, false);
    learn_mount_capability(scope.key(), |c| {
        c.names = Some(MountNames::Profile(remounted))
    });
    assert_eq!(
        (
            profile_of(&op, r.path())?,
            profile_of(&Profiles::default(), r.path())?.names
        ),
        (before, remounted)
    );

    let r2 = tempfile::tempdir()?;
    let s2 = FsQuirks::install(r2.path(), Quirks::sshfs());
    let fd = open_local_parent_directory(r2.path())?;
    learn_mount_type(fs(), fd.as_fd(), s2.key());
    learn_mount_capability(s2.key(), |c| c.symlinks = Some(false));
    let learned = mount_capabilities(s2.key());
    assert_eq!(learn_mount_type(fs(), fd.as_fd(), s2.key()), learned);

    let op2 = Profiles::default();
    let (key, seen) = op2.mount(fs(), fd.as_fd());
    let site = op2.site(key, seen.names, fd.as_fd());
    learn_mount_capability(key, |c| *c = MountCapabilities::default());
    let chars = Strictness::of([StrictRule::Characters]);
    op2.learn(&site, chars);
    op2.refuse_links(&site);
    assert_eq!(
        (op2.taught(&site).strictness, op2.holds_links(&site)),
        (chars, false)
    );
    assert_eq!(
        (
            mount_capabilities(site.key()).strictness,
            mount_capabilities(site.key()).symlinks
        ),
        (Strictness::default(), None)
    );
    Ok(())
}
