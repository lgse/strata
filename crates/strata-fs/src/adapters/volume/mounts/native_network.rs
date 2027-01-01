// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::PathBuf};

use super::{
    MountTable,
    local_block::{is_ignored_system_subpath, mount_point_order},
};

/// A network share the kernel mounts itself, as opposed to one GVfs mounts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeNetworkMount {
    pub mount_point: PathBuf,
    /// `server:/export` or `//server/share`, as mountinfo names it.
    pub source: PathBuf,
    pub fs_type: String,
}

impl MountTable {
    /// The NFS and CIFS shares mounted now, read from the table alone: nothing touches a share.
    /// A mount hidden under a later one at the same point is left out, and a bind mount of a
    /// share collapses to its shallowest mount point.
    pub fn native_network_mounts(&self) -> Vec<NativeNetworkMount> {
        let mut best_by_share: HashMap<_, NativeNetworkMount> = HashMap::new();
        for entry in self.active_by_point().into_values() {
            if !matches!(
                entry.mount_type.fs_type.as_str(),
                "nfs" | "nfs4" | "cifs" | "smb3"
            ) {
                continue;
            }
            let point = &entry.site.point;
            if is_ignored_system_subpath(point) {
                continue;
            }
            let mount = NativeNetworkMount {
                mount_point: point.clone(),
                source: entry.source.clone().unwrap_or_default(),
                fs_type: entry.mount_type.fs_type.clone(),
            };
            let share = (entry.device, &entry.site.root);
            match best_by_share.get(&share) {
                Some(best) if mount_point_order(&best.mount_point, point).is_le() => {}
                _ => _ = best_by_share.insert(share, mount),
            }
        }
        let mut mounts: Vec<_> = best_by_share.into_values().collect();
        mounts.sort_by(|left, right| mount_point_order(&left.mount_point, &right.mount_point));
        mounts
    }
}
