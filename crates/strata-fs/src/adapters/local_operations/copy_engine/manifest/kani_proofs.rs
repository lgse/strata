// SPDX-License-Identifier: MIT

//! Symbolic bounded verification proofs for pure predicates in
//! `adapters::local_operations::copy_engine::manifest` (`Unlinked::since`,
//! `SourceSnapshot::holds`, `Ownership::unchanged` / `Ownership::holds` identity
//! logic, and `unsettled`).

use std::time::{Duration, UNIX_EPOCH};

use rustix::fs::FileType;

use super::{
    COARSE_CLOCK, CoarseTimes, EntryStat, Family, IdentityTraits, InodeNumbers, LocalFileIdentity,
    SourceSnapshot, State, counts_links, entry_holds_identity, entry_unchanged, unlinked_since,
    unsettled_for,
};

fn any_file_type() -> FileType {
    match kani::any::<u8>() % 8 {
        0 => FileType::RegularFile,
        1 => FileType::Directory,
        2 => FileType::Symlink,
        3 => FileType::Fifo,
        4 => FileType::Socket,
        5 => FileType::CharacterDevice,
        6 => FileType::BlockDevice,
        _ => FileType::Unknown,
    }
}

fn any_inode_numbers() -> InodeNumbers {
    match kani::any::<u8>() % 3 {
        0 => InodeNumbers::Kept,
        1 => InodeNumbers::Renewed,
        _ => InodeNumbers::Unknown,
    }
}

fn any_traits() -> IdentityTraits {
    IdentityTraits {
        numbers: any_inode_numbers(),
        folder_births: kani::any(),
        made_up_births: kani::any(),
    }
}

fn any_opt_time() -> Option<(i64, u32)> {
    match kani::any::<u8>() % 3 {
        0 => None,
        1 => Some((0, 0)),
        _ => Some((kani::any(), kani::any())),
    }
}

fn any_identity() -> LocalFileIdentity {
    LocalFileIdentity {
        device: kani::any(),
        inode: kani::any(),
        kind: any_file_type(),
        birth: any_opt_time(),
        handle: if kani::any() { Some(kani::any()) } else { None },
    }
}

fn any_entry_stat() -> EntryStat {
    let identity = any_identity();
    EntryStat {
        identity,
        kind: identity.kind,
        mode: kani::any(),
        nlink: kani::any(),
        size: kani::any(),
        blocks: kani::any(),
        atime: (kani::any(), kani::any()),
        mtime: (kani::any(), kani::any()),
        ctime: (kani::any(), kani::any()),
        uid: kani::any(),
        gid: kani::any(),
    }
}

fn any_family() -> Family {
    match kani::any::<u8>() % 15 {
        0 => Family::Ext,
        1 => Family::Xfs,
        2 => Family::Btrfs,
        3 => Family::F2fs,
        4 => Family::Tmpfs,
        5 => Family::Bcachefs,
        6 => Family::Zfs,
        7 => Family::Overlay,
        8 => Family::Fat,
        9 => Family::Ntfs3,
        10 => Family::Nfs,
        11 => Family::Nfs4,
        12 => Family::Smb,
        13 => Family::Fuse,
        _ => Family::Other,
    }
}

#[kani::proof]
fn kani_verify_manifest_ownership_unchanged_and_holds() {
    let recorded_stat = any_entry_stat();
    let current_stat = any_entry_stat();
    let traits = any_traits();
    let has_recorded_state: bool = kani::any();
    let state = has_recorded_state.then(|| State::of(&recorded_stat));

    // 1. On a Renewed mount with real births (e.g. vfat), a regular file or folder
    //    whose inode was renewed on rename while keeping device, kind, birth, handle,
    //    size, and mtime must still pass Ownership::unchanged and Ownership::holds.
    if traits.numbers == InodeNumbers::Renewed
        && traits.folder_births
        && !traits.made_up_births
        && matches!(
            recorded_stat.kind,
            FileType::RegularFile | FileType::Directory
        )
        && recorded_stat.identity.birth.is_some_and(|b| b != (0, 0))
        && current_stat.identity.device == recorded_stat.identity.device
        && current_stat.identity.kind == recorded_stat.identity.kind
        && current_stat.identity.birth == recorded_stat.identity.birth
        && recorded_stat
            .identity
            .handle
            .zip(current_stat.identity.handle)
            .is_none_or(|(l, r)| l == r)
        && current_stat.size == recorded_stat.size
        && current_stat.mtime == recorded_stat.mtime
        && (recorded_stat.kind != FileType::RegularFile || has_recorded_state)
    {
        assert!(entry_holds_identity(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
        assert!(entry_unchanged(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
    }

    // 2. Conservative rejection: differing device, kind, present handle, or
    //    (for RegularFile) missing state / differing size or mtime must fail.
    let handles_differ = matches!(
        (recorded_stat.identity.handle, current_stat.identity.handle),
        (Some(l), Some(r)) if l != r
    );
    if recorded_stat.identity.device != current_stat.identity.device
        || recorded_stat.identity.kind != current_stat.identity.kind
        || handles_differ
    {
        assert!(!entry_unchanged(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
        assert!(!entry_holds_identity(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
    }
    if current_stat.kind == FileType::RegularFile
        && (!has_recorded_state
            || current_stat.size != recorded_stat.size
            || current_stat.mtime != recorded_stat.mtime)
    {
        assert!(!entry_unchanged(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
    }

    // 3. No wildcard match on !folder_births (exFAT): an unrelated directory
    //    with a different inode must fail both Ownership::holds and Ownership::unchanged.
    if recorded_stat.kind == FileType::Directory
        && !traits.folder_births
        && current_stat.identity.inode != recorded_stat.identity.inode
    {
        assert!(!entry_holds_identity(
            Some(recorded_stat.identity),
            None,
            &current_stat,
            traits
        ));
        assert!(!entry_unchanged(
            Some(recorded_stat.identity),
            None,
            &current_stat,
            traits
        ));
    }

    // 4. Without a birth time (e.g. sshfs), renumbering must fail both predicates.
    if recorded_stat.identity.birth.is_none_or(|b| b == (0, 0))
        && current_stat.identity.inode != recorded_stat.identity.inode
    {
        assert!(!entry_holds_identity(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
        assert!(!entry_unchanged(
            Some(recorded_stat.identity),
            state,
            &current_stat,
            traits
        ));
    }
}

#[kani::proof]
fn kani_verify_manifest_source_snapshot_holds_scalars() {
    let snap_stat = any_entry_stat();
    let current = any_entry_stat();
    let traits = any_traits();
    let snap = SourceSnapshot::of(&snap_stat, None);

    let len: usize = kani::any::<usize>() % 3;
    let buf: [u64; 2] = [kani::any(), kani::any()];
    let left = if kani::any() {
        Some((kani::any(), kani::any()))
    } else {
        None
    };
    let since = unlinked_since(&buf[..len], left, snap.nlink);

    // Must never panic on any scalar inputs (including nlink near u64::MAX).
    let holds = snap.holds(&current, traits, since);

    let handles_differ = matches!(
        (snap.identity.handle, current.identity.handle),
        (Some(l), Some(r)) if l != r
    );
    if current.size != snap.size
        || current.mtime != snap.mtime
        || current.identity.device != snap.identity.device
        || current.identity.kind != snap.identity.kind
        || handles_differ
    {
        assert!(!holds);
    }

    if holds && counts_links(traits) {
        assert_eq!(current.nlink.checked_add(since.0), Some(snap.nlink));
        if since.0 == 0 {
            assert_eq!(current.ctime, snap.ctime);
        } else if traits.numbers == InodeNumbers::Renewed {
            assert_eq!(since.1, Some(current.ctime));
        } else if let Some(expected_left) = since.1 {
            assert_eq!(current.ctime, expected_left);
        }
    }
}

#[kani::proof]
fn kani_verify_manifest_source_snapshot_hardlink_interleavings() {
    // Model a regular file starting with nlink in 1..=4, undergoing up to 2
    // Strata unlinks interleaved with an arbitrary external action
    // (none / link / unlink / chmod / write).
    let traits = any_traits();
    let mut nlink: u64 = 1 + (kani::any::<u64>() % 4);
    let mut size: u64 = kani::any();
    let mtime: (i64, u32) = (1000, 0);
    let mut tick: i64 = 2000;
    let mut ctime: (i64, u32) = (tick, 0);

    let base_id = LocalFileIdentity {
        device: 1,
        inode: 10,
        kind: FileType::RegularFile,
        birth: Some((500, 0)),
        handle: None,
    };

    let make_stat = |nlink: u64, size: u64, mtime: (i64, u32), ctime: (i64, u32)| EntryStat {
        identity: base_id,
        kind: FileType::RegularFile,
        mode: 0o644,
        nlink,
        size,
        blocks: 0,
        atime: mtime,
        mtime,
        ctime,
        uid: 0,
        gid: 0,
    };

    // Up to 2 Strata unlinks before snapshot, or after snapshot.
    let mut counts = [0u64; 2];
    let mut count_len: usize = 0;
    let mut left: Option<(i64, u32)> = None;

    // Optional Strata unlink BEFORE snapshot (e.g. another link unlinked first).
    let unlink_before: bool = kani::any();
    if unlink_before && nlink > 1 {
        let observed = nlink;
        nlink -= 1;
        tick += 1;
        ctime = (tick, 0);
        counts[count_len] = observed;
        count_len += 1;
        left = Some(ctime);
    }

    // Take snapshot of the target hardlink name.
    let snap_stat = make_stat(nlink, size, mtime, ctime);
    let snap = SourceSnapshot::of(&snap_stat, None);

    // Optional Strata unlink AFTER snapshot.
    let unlink_after: bool = kani::any();
    let mut strata_unlinks_after: u64 = 0;
    if unlink_after && nlink > 1 && count_len < 2 {
        let observed = nlink;
        nlink -= 1;
        tick += 1;
        ctime = (tick, 0);
        counts[count_len] = observed;
        count_len += 1;
        strata_unlinks_after += 1;
        left = Some(ctime);
    }

    // Adversarial external action AFTER snapshot and Strata unlinks:
    // 0 = none, 1 = external link, 2 = external unlink, 3 = external chmod,
    // 4 = external write (same size/mtime, bumps ctime),
    // 5 = external write (changes size),
    // 6 = external link + unlink (restores nlink, bumps ctime).
    let ext: u8 = kani::any::<u8>() % 7;
    match ext {
        0 => {}
        1 => {
            nlink += 1;
            tick += 1;
            ctime = (tick, 0);
        }
        2 => {
            kani::assume(nlink > 1);
            nlink -= 1;
            tick += 1;
            ctime = (tick, 0);
        }
        3 | 4 | 6 => {
            tick += 1;
            ctime = (tick, 0);
        }
        _ => {
            size = size.wrapping_add(1);
            tick += 1;
            ctime = (tick, 0);
        }
    }

    let current = make_stat(nlink, size, mtime, ctime);
    let since = unlinked_since(&counts[..count_len], left, snap.nlink);
    let holds = snap.holds(&current, traits, since);

    if ext == 0 {
        // Pure Strata unlinks with no external interference must succeed.
        assert_eq!(since.0, strata_unlinks_after);
        assert!(holds);
    } else if counts_links(traits) {
        // Under link-counting mounts (Kept, Unknown, or SMB made_up_births),
        // EVERY external link/unlink/chmod/write must be rejected!
        assert!(!holds);
    } else if ext == 5 || snap.nlink == 1 {
        // On non-link-counting Renewed mounts, size change or ctime change on
        // a single-link file must always be rejected.
        assert!(!holds);
    }
}

#[kani::proof]
fn kani_verify_manifest_unsettled_clock_skew_and_window() {
    let seconds: i64 = kani::any();
    let nanoseconds: u32 = kani::any();
    let family = any_family();
    let kernel: (u32, u32, u32) = (kani::any(), kani::any(), kani::any());

    let coarse_times = if kani::any() {
        let secs: u64 = kani::any();
        let nanos: u32 = kani::any();
        kani::assume(nanos < 1_000_000_000);
        Some(CoarseTimes {
            window: Duration::new(secs, nanos),
            stamped_here: kani::any(),
        })
    } else {
        None
    };

    let started = if kani::any() {
        let secs: u64 = kani::any();
        let nanos: u32 = kani::any();
        kani::assume(nanos < 1_000_000_000);
        UNIX_EPOCH
            .checked_add(Duration::new(secs, nanos))
            .unwrap_or(UNIX_EPOCH)
    } else {
        let secs: u64 = kani::any();
        let nanos: u32 = kani::any();
        kani::assume(nanos < 1_000_000_000);
        UNIX_EPOCH
            .checked_sub(Duration::new(secs, nanos))
            .unwrap_or(UNIX_EPOCH)
    };

    // Must never panic under arbitrary clock skew, pre-epoch times, or large windows.
    let result = unsettled_for(
        (seconds, nanoseconds),
        coarse_times,
        family,
        kernel,
        started,
    );
    if let Some(u) = result {
        assert_eq!(u.read, started);
        assert!(u.read < u.settled);
        if let Some(ahead) = u.ahead {
            assert!(started < ahead);
        }
    }

    // Window soundness on realistic timestamps: if a coarse window applies and
    // started is strictly inside [modified, modified + window + COARSE_CLOCK),
    // unsettled_for must flag it as unsettled.
    if let Some(coarse) = coarse_times
        && coarse.window <= Duration::from_secs(2)
        && seconds >= 0
        && seconds <= 4_000_000_000
        && nanoseconds < 1_000_000_000
    {
        let modified = UNIX_EPOCH + Duration::new(seconds as u64, nanoseconds);
        let window_end = modified + coarse.window + COARSE_CLOCK;
        if started >= modified && started < window_end {
            assert!(result.is_some());
        } else if started >= window_end {
            assert!(result.is_none());
        }
    }
}
