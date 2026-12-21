// SPDX-License-Identifier: MIT

use strata_fs::adapters::{MountTable, mount_watch};

use super::*;
use crate::test_support::in_own_process;

#[test]
fn search_roots_and_local_device_roots_dedup_and_filter_mounts() {
    let root_cases: [(&str, &[&str], &[&str]); 5] = [
        (
            "/home/me",
            &["/run/media/me/USB", "/mnt/Backup"],
            &["/home/me", "/mnt/Backup", "/run/media/me/USB"],
        ),
        ("/home/me", &[], &["/home/me"]),
        (
            "/home/me",
            &[
                "/home/me",
                "/home/me/USB",
                "/home/me/USB",
                "/home/me/USB/nested",
            ],
            &["/home/me", "/home/me/USB", "/home/me/USB/nested"],
        ),
        (
            "/home/me",
            &[
                "/",
                "/home",
                "/boot",
                "/proc",
                "/sys",
                "relative",
                "/run/user/1000/gvfs",
            ],
            &["/home/me"],
        ),
        (
            "/mnt/Storage/Home",
            &["/mnt/Storage"],
            &["/mnt/Storage/Home", "/mnt/Storage"],
        ),
    ];
    for (home, mounts, want) in root_cases {
        assert_eq!(
            search_roots(Path::new(home), mounts.iter().map(PathBuf::from)),
            want.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }

    const USB: &str = "/run/media/me/USB";
    let native = |p: &str| MountRoot {
        native: true,
        path: Some(PathBuf::from(p)),
    };
    let own = MountListing {
        shadowed: false,
        volume_listed: false,
    };
    let gvfs = MountRoot {
        native: false,
        path: Some(PathBuf::from(
            "/run/user/1000/gvfs/smb-share:server=nas,share=media",
        )),
    };
    let pathless = MountRoot {
        native: true,
        path: None,
    };
    type DevCase = (
        Vec<MountRoot>,
        Vec<(MountRoot, MountListing)>,
        &'static [&'static str],
    );
    let dev_cases: [DevCase; 7] = [
        (vec![native(USB)], vec![], &[USB]),
        (vec![], vec![(native("/mnt/nfs"), own)], &["/mnt/nfs"]),
        (vec![pathless.clone()], vec![], &[]),
        (vec![], vec![(pathless, own)], &[]),
        (vec![], vec![(gvfs, own)], &[]),
        (
            vec![],
            vec![(
                native("/media/shadowed"),
                MountListing {
                    shadowed: true,
                    volume_listed: false,
                },
            )],
            &[],
        ),
        (
            vec![native(USB)],
            vec![(
                native(USB),
                MountListing {
                    shadowed: false,
                    volume_listed: true,
                },
            )],
            &[USB],
        ),
    ];
    for (vols, others, want) in dev_cases {
        assert_eq!(
            local_device_roots(vols, others),
            want.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }
}

#[test]
fn global_search_adds_network_mounts_but_not_other_mount_table_entries() {
    in_own_process(
        "palette::roots::tests::global_search_adds_network_mounts_but_not_other_mount_table_entries",
        &[],
        || {
            mount_watch::publish_for_isolated_test(Some(MountTable::parse(
                br"25 1 0:31 /@ / rw - btrfs /dev/sda1 rw,subvol=/@
26 1 0:31 /@pkg /var/cache/strata-fixture/pkg rw - btrfs /dev/sda1 rw,subvol=/@pkg
27 1 8:4 / /mnt/strata-fixture-archive ro - fuseblk /dev/sdc1 ro
28 1 0:92 / /mnt/strata-fixture-nfs rw - nfs4 nas:/export rw
29 1 0:93 / /mnt/strata-fixture-smb rw - cifs //nas/share rw
30 1 0:94 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
31 1 0:95 / /run/user/1000/doc rw - fuse.portal portal rw
",
            )));
            let home = crate::launch::home_directory();
            let drive_roots = search_roots(&home, device_mount_roots());
            let roots = global_search_roots();
            for searched in ["/mnt/strata-fixture-nfs", "/mnt/strata-fixture-smb"] {
                assert!(roots.contains(&PathBuf::from(searched)), "{searched}");
            }
            for hidden in [
                "/var/cache/strata-fixture/pkg",
                "/mnt/strata-fixture-archive",
                "/run/user/1000/gvfs",
                "/run/user/1000/doc",
            ] {
                let hidden = PathBuf::from(hidden);
                assert!(
                    !roots.contains(&hidden) && !drive_roots.contains(&hidden),
                    "{}",
                    hidden.display()
                );
            }
        },
    );
}

#[test]
fn remote_root_is_the_open_network_share_and_no_other_view() {
    let remote = Location::uri("smb://alice:secret@nas/Shared");
    assert_eq!(
        remote_root(Some(&remote)),
        Some(PathBuf::from("smb://alice:secret@nas/Shared")),
        "the root passes the URI through unchanged"
    );
    assert_eq!(remote_root(Some(&Location::local("/home/alice"))), None);
    for view in [
        "trash:///",
        "network:///",
        "recent:///",
        "admin:///etc",
        "mtp://[usb:001,005]/",
    ] {
        assert_eq!(remote_root(Some(&Location::uri(view))), None, "{view}");
    }
    assert_eq!(remote_root(None), None);
}
