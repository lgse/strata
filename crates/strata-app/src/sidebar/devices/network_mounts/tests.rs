// SPDX-License-Identifier: MIT

use strata_fs::adapters::MountTable;

use super::{fstab_hides, rows};
use crate::sidebar::devices::listing::Source;

const TABLE: &str = "\
1 0 8:1 / / rw - ext4 /dev/root rw
2 1 0:90 / /mnt/nas/media rw - nfs4 nas:/media rw
3 1 0:91 / /mnt/my\\040docs rw - cifs //nas/my\\040docs rw
4 1 8:17 / /mnt/usb rw - vfat /dev/sdb1 rw
5 1 0:92 / /mnt/ssh rw - fuse.sshfs me@host:/ rw
";

#[test]
fn only_nfs_and_cifs_mounts_become_network_rows_that_open_in_place() {
    let listed = rows(&MountTable::parse(TABLE), &[]);
    let shown: Vec<_> = listed
        .iter()
        .map(|(_, seen)| {
            (
                seen.name.as_str(),
                seen.root.as_ref().and_then(|root| root.native_path()),
                seen.network,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("my docs", Some("/mnt/my docs".as_ref()), true),
            ("media", Some("/mnt/nas/media".as_ref()), true),
        ]
    );
    for (_, seen) in &listed {
        assert!(matches!(seen.source, Source::NativeNetwork));
        assert!(seen.release.is_none() && !seen.can_disconnect && !seen.can_mount);
    }
}

#[test]
fn a_share_the_monitor_already_lists_gets_no_second_row() {
    let table = MountTable::parse(TABLE);
    let reported = rows(&table, &[]);
    assert_eq!(reported.len(), 2);
    assert!(rows(&table, &reported[..1]).len() == 1);
    assert!(rows(&table, &reported).is_empty());
}

#[test]
fn a_mount_that_went_away_leaves_no_row() {
    let gone = MountTable::parse("1 0 8:1 / / rw - ext4 /dev/root rw\n");
    assert!(rows(&gone, &[]).is_empty());
}

#[test]
fn fstab_hides_a_share_only_with_the_gvfs_hide_option() {
    for (options, expected) in [
        (None, false),
        (Some("rw,x-gvfs-show"), false),
        (Some("defaults,_netdev,x-gvfs-hide"), true),
        (Some("x-gvfs-hide"), true),
        (Some("x-gvfs-hidden"), false),
    ] {
        assert_eq!(fstab_hides(options), expected, "{options:?}");
    }
}
