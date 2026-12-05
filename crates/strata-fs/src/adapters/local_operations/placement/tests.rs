// SPDX-License-Identifier: MIT

//! Exhaustive formal-verification prototype for `placement::place`.
//!
//! Runs the production [`place_with`] implementation directly against an
//! in-memory adversarial filesystem ([`model::ModelFs`]), exploring every
//! reachable interleaving of mount quirks, concurrent races, lost replies, and
//! I/O failures within the configured fault budget.

mod explorer;
mod invariants;
mod model;

use std::ffi::OsStr;

use rustix::fs::FileType;

use self::{
    explorer::Explorer,
    model::{
        AdversaryConfig, HardLinkSupport, ModelFs, MountProfile, NoReplaceSupport,
        OverEmptyDirSupport, Scenario,
    },
};
use super::{PlaceEntry, PlaceError, Placed, place_with, publish_staged_with};
use crate::services::InodeNumbers;

#[derive(Clone, Copy)]
struct NamedProfile {
    name: &'static str,
    profile: MountProfile,
    to_name: &'static str,
}

fn canonical_profiles() -> Vec<NamedProfile> {
    vec![
        NamedProfile {
            name: "ext4-noreplace",
            profile: MountProfile::default(),
            to_name: "target",
        },
        NamedProfile {
            name: "nfs-einval-links-reuse-no-birth",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Einval,
                hard_links: HardLinkSupport::Supported,
                over_empty_dir: OverEmptyDirSupport::Supported,
                inode_numbers: InodeNumbers::Kept,
                birth_times: false,
                reuse_freed_ino: true,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "zfs-enosys-links",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Supported,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "protected-hardlinks",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::RefusedForSourceOnly,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "sshfs-broken-link-id-renewed",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::BrokenIdentity,
                over_empty_dir: OverEmptyDirSupport::NotEmpty,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                reuse_freed_ino: true,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "vboxsf-no-links-no-over-dir",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Unsupported,
                over_empty_dir: OverEmptyDirSupport::NotEmpty,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "rclone-remote-fuse",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Unsupported,
                over_empty_dir: OverEmptyDirSupport::RemoteFuseMerge,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                renames_folders_in_steps: true,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "sftp-eopnotsupp-eperm-over-dir",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Eopnotsupp,
                hard_links: HardLinkSupport::Unsupported,
                over_empty_dir: OverEmptyDirSupport::Eperm,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                ..MountProfile::default()
            },
            to_name: "target",
        },
        NamedProfile {
            name: "ntfs3g-long-name",
            profile: MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Supported,
                over_empty_dir: OverEmptyDirSupport::Supported,
                inode_numbers: InodeNumbers::Kept,
                birth_times: false,
                reuse_freed_ino: true,
                cuts_long_names_renamed_over: true,
                ..MountProfile::default()
            },
            to_name: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        },
    ]
}

#[derive(Default)]
struct CheckStats {
    runs: usize,
    ok_runs: usize,
    err_runs: usize,
    reserved_window_hits: usize,
    unlink_toctou_hits: usize,
    first_violation: Option<String>,
}

#[expect(clippy::too_many_arguments, reason = "test matrix runner")]
fn run_scenario(
    label: &str,
    profile: MountProfile,
    adversary: AdversaryConfig,
    source_kind: FileType,
    preexisting_target: Option<FileType>,
    into_itself: bool,
    to_name: &str,
    expected_known: bool,
) -> CheckStats {
    let mut explorer = Explorer::new();
    let mut stats = CheckStats::default();

    explorer.run_all(|decisions| {
        let (fs, from_dir, to_dir, source_id) = ModelFs::new(
            decisions,
            Scenario {
                profile,
                adversary,
                source_kind,
                preexisting_target,
                into_itself,
                to_name,
                expected_known,
            },
        );
        let expected = expected_known.then_some(source_id);
        let result: Result<Placed, PlaceError> = place_with(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("source")),
            PlaceEntry::new(to_dir, OsStr::new(to_name)),
            expected,
        );
        let (audit, trace, final_snap) = fs.finish(result);
        if result.is_ok() {
            stats.ok_runs += 1;
        } else {
            stats.err_runs += 1;
        }
        stats.reserved_window_hits += audit.documented_reserved_window_hits;
        stats.unlink_toctou_hits += audit.documented_unlink_toctou_hits;
        if !audit.violations.is_empty() && stats.first_violation.is_none() {
            stats.first_violation = Some(format!(
                "INVARIANT VIOLATION in `{label}` (kind={source_kind:?}, expected_known={expected_known}, result={result:?}):\n\
                 Violations:\n  - {}\n\
                 Trace:\n  {}\n\
                 Final snapshot: {final_snap:?}",
                audit.violations.join("\n  - "),
                trace.join("\n  "),
            ));
        }
    });

    stats.runs = explorer.runs();
    assert!(stats.runs > 0, "{label} must execute at least one trace");
    stats
}

#[expect(clippy::too_many_arguments, reason = "test matrix runner")]
fn check_scenario(
    label: &str,
    profile: MountProfile,
    adversary: AdversaryConfig,
    source_kind: FileType,
    preexisting_target: Option<FileType>,
    into_itself: bool,
    to_name: &str,
    expected_known: bool,
) -> CheckStats {
    let stats = run_scenario(
        label,
        profile,
        adversary,
        source_kind,
        preexisting_target,
        into_itself,
        to_name,
        expected_known,
    );
    if let Some(violation) = &stats.first_violation {
        panic!("{violation}");
    }
    stats
}

#[test]
fn verify_all_mount_profiles_single_fault() {
    let adversary = AdversaryConfig {
        fault_budget: 1,
        race_target_arrival: true,
        race_dir_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };

    let mut total_runs = 0;
    let mut violations = Vec::new();
    for named in canonical_profiles() {
        for kind in [
            FileType::RegularFile,
            FileType::Directory,
            FileType::Symlink,
        ] {
            for expected_known in [true, false] {
                let stats = run_scenario(
                    named.name,
                    named.profile,
                    adversary,
                    kind,
                    None,
                    false,
                    named.to_name,
                    expected_known,
                );
                total_runs += stats.runs;
                if let Some(v) = stats.first_violation {
                    violations.push(v);
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "Found {} failing scenario(s) across {total_runs} runs:\n\n{}",
        violations.len(),
        violations.join("\n\n===\n\n")
    );
    assert!(
        total_runs > 200,
        "expected broad state-space coverage, got {total_runs}"
    );
}

#[test]
fn verify_atomic_rungs_have_zero_arrival_loss_window() {
    let adversary = AdversaryConfig {
        fault_budget: 1,
        race_target_arrival: true,
        race_dir_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: true,
    };

    // Rung 1: RENAME_NOREPLACE supported for all kinds.
    for kind in [
        FileType::RegularFile,
        FileType::Directory,
        FileType::Symlink,
    ] {
        let stats = check_scenario(
            "atomic-rung1",
            MountProfile::default(),
            adversary,
            kind,
            None,
            false,
            "target",
            true,
        );
        assert_eq!(
            stats.reserved_window_hits, 0,
            "rung 1 must never hit reserved-name window"
        );
        assert_eq!(
            stats.unlink_toctou_hits, 0,
            "rung 1 must never hit unlink TOCTOU window"
        );
    }

    // Rung 2 & 3: NFS/ZFS with working hard links and rename over empty dir.
    let nfs = MountProfile {
        no_replace: NoReplaceSupport::Enosys,
        hard_links: HardLinkSupport::Supported,
        over_empty_dir: OverEmptyDirSupport::Supported,
        inode_numbers: InodeNumbers::Kept,
        birth_times: true,
        ..MountProfile::default()
    };
    for kind in [
        FileType::RegularFile,
        FileType::Directory,
        FileType::Symlink,
    ] {
        let stats = check_scenario(
            "atomic-rung2-rung3",
            nfs,
            adversary,
            kind,
            None,
            false,
            "target",
            true,
        );
        assert_eq!(
            stats.reserved_window_hits, 0,
            "rungs 2 and 3 must never overwrite concurrent arrivals for {kind:?}"
        );
    }
}

#[test]
fn verify_preexisting_target_never_clobbered() {
    let adversary = AdversaryConfig {
        fault_budget: 1,
        race_target_arrival: false,
        race_dir_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };

    for named in canonical_profiles() {
        for source_kind in [
            FileType::RegularFile,
            FileType::Directory,
            FileType::Symlink,
        ] {
            for target_kind in [FileType::RegularFile, FileType::Directory] {
                let stats = check_scenario(
                    &format!("preexisting-{}-{target_kind:?}", named.name),
                    named.profile,
                    adversary,
                    source_kind,
                    Some(target_kind),
                    false,
                    named.to_name,
                    true,
                );
                assert_eq!(
                    stats.ok_runs, 0,
                    "must never succeed over preexisting target"
                );
            }
        }
    }
}

#[test]
fn verify_directory_into_itself_all_mounts() {
    let adversary = AdversaryConfig {
        fault_budget: 1,
        race_target_arrival: true,
        race_dir_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: false,
    };

    for named in canonical_profiles() {
        let stats = check_scenario(
            &format!("into-itself-{}", named.name),
            named.profile,
            adversary,
            FileType::Directory,
            None,
            true,
            named.to_name,
            true,
        );
        assert_eq!(stats.ok_runs, 0, "must never move directory into itself");
    }
}

#[test]
fn verify_compound_double_faults_on_fallback_mounts() {
    let adversary = AdversaryConfig {
        fault_budget: 2,
        race_target_arrival: true,
        race_dir_arrival: false,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };

    let tricky = [
        (
            "nfs-double-fault",
            MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Supported,
                over_empty_dir: OverEmptyDirSupport::Supported,
                inode_numbers: InodeNumbers::Kept,
                birth_times: false,
                reuse_freed_ino: true,
                ..MountProfile::default()
            },
        ),
        (
            "protected-hardlinks-double-fault",
            MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::RefusedForSourceOnly,
                inode_numbers: InodeNumbers::Kept,
                birth_times: true,
                ..MountProfile::default()
            },
        ),
        (
            "sshfs-double-fault",
            MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::BrokenIdentity,
                over_empty_dir: OverEmptyDirSupport::NotEmpty,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                reuse_freed_ino: true,
                ..MountProfile::default()
            },
        ),
        (
            "vboxsf-double-fault",
            MountProfile {
                no_replace: NoReplaceSupport::Enosys,
                hard_links: HardLinkSupport::Unsupported,
                over_empty_dir: OverEmptyDirSupport::NotEmpty,
                inode_numbers: InodeNumbers::Renewed,
                birth_times: false,
                ..MountProfile::default()
            },
        ),
    ];

    let mut total_runs = 0;
    let mut violations = Vec::new();
    for (name, profile) in tricky {
        for kind in [
            FileType::RegularFile,
            FileType::Directory,
            FileType::Symlink,
        ] {
            let stats = run_scenario(name, profile, adversary, kind, None, false, "target", true);
            total_runs += stats.runs;
            if let Some(v) = stats.first_violation {
                violations.push(v);
            }
        }
    }
    assert!(
        violations.is_empty(),
        "Found {} failing compound scenario(s) across {total_runs} runs:\n\n{}",
        violations.len(),
        violations.join("\n\n===\n\n")
    );
    assert!(
        total_runs > 500,
        "expected compound exploration, got {total_runs}"
    );
}

#[test]
fn verify_hardlinked_source_entry_not_dropped_on_lost_unlink_reply() {
    let profile = MountProfile {
        no_replace: NoReplaceSupport::Enosys,
        hard_links: HardLinkSupport::Supported,
        inode_numbers: InodeNumbers::Kept,
        birth_times: true,
        ..MountProfile::default()
    };
    let adversary = AdversaryConfig {
        fault_budget: 1,
        lost_reply: true,
        unlink_io_error: true,
        ..AdversaryConfig::default()
    };

    let mut explorer = Explorer::new();
    let mut dropped_trace = None;
    explorer.run_all(|decisions| {
        let (fs, from_dir, to_dir, source_id) = ModelFs::new(
            decisions,
            Scenario {
                profile,
                adversary,
                source_kind: FileType::RegularFile,
                preexisting_target: None,
                into_itself: false,
                to_name: "target",
                expected_known: true,
            },
        );
        fs.add_extra_source_hardlink();
        let result = place_with(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("source")),
            PlaceEntry::new(to_dir, OsStr::new("target")),
            Some(source_id),
        );
        let (_audit, trace, snap) = fs.finish(result);
        // The file still exists at `other-hardlink`, but moving `source` -> `target`
        // should never leave NEITHER `source` NOR `target` present!
        let has_from = snap.entry_tag("source").is_some();
        let has_to = snap.entry_tag("target").is_some();
        if !has_from && !has_to && dropped_trace.is_none() {
            dropped_trace = Some((result, trace, snap));
        }
    });
    if let Some((result, trace, snap)) = dropped_trace {
        panic!(
            "HARDLINKED SOURCE ENTRY DROPPED (neither `source` nor `target` remains; result={result:?}):\n\
             Trace:\n  {}\n\
             Final snapshot: {snap:?}",
            trace.join("\n  "),
        );
    }
}

#[test]
fn verify_publish_staged_preserves_invariants() {
    // `publish_staged` publishes Strata's own private staged copy and intentionally
    // skips `verified(...)` on a fast-path `RENAME_NOREPLACE`, so `race_source_swap`
    // is outside its threat model; target races and lost replies are in scope.
    let adversary = AdversaryConfig {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: true,
        ..AdversaryConfig::default()
    };

    for named in canonical_profiles() {
        for kind in [FileType::RegularFile, FileType::Directory] {
            let mut explorer = Explorer::new();
            explorer.run_all(|decisions| {
                let (fs, from_dir, to_dir, source_id) = ModelFs::new(
                    decisions,
                    Scenario {
                        profile: named.profile,
                        adversary,
                        source_kind: kind,
                        preexisting_target: None,
                        into_itself: false,
                        to_name: named.to_name,
                        expected_known: true,
                    },
                );
                let result = publish_staged_with(
                    &fs,
                    PlaceEntry::new(from_dir, OsStr::new("source")),
                    PlaceEntry::new(to_dir, OsStr::new(named.to_name)),
                    source_id,
                );
                let (audit, trace, snap) = fs.finish(result);
                if !audit.violations.is_empty() {
                    panic!(
                        "INVARIANT VIOLATION in publish_staged `{}` ({kind:?}, result={result:?}):\n  - {}\nTrace:\n  {}\nFinal: {snap:?}",
                        named.name,
                        audit.violations.join("\n  - "),
                        trace.join("\n  "),
                    );
                }
            });
        }
    }
}
