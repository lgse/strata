// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::mount` using Kani/CBMC.

use std::ffi::OsStr;

use rustix::fs::FileType;

use super::super::{
    Feasibility, PlaceEntry, PlaceError,
    mount::{Mount, Probed, can_set_aside_with, links_hold_with, probe_with, stages_folders_with},
    place_with,
};
use crate::adapters::local_operations::kani_model::{
    DIR_ROOT, KAdversary, KConfig, KExtraProfile, KHardLinks, KInitial, KInodeNumbers,
    KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KSlot, KState, KStepEvent, KaniFs,
    NoopObserver, SlotId, StepObserver,
};

struct ProbeStepObserver {
    preexisting: Option<(SlotId, u8)>,
}

impl StepObserver for ProbeStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        if let Some((slot_id, canon_id)) = self.preexisting {
            assert!(
                state.slot(slot_id).is_some_and(|s| s.canon_id == canon_id),
                "DATA LOSS: preexisting user entry in probe slot was altered or removed"
            );
        }
        if let Some(lost) = event.destroyed
            && lost.owner == KOwner::AdversaryArrival
        {
            let documented =
                event.is_unlink_toctou || (event.is_reserved_rename && state.allow_reserved_window);
            assert!(
                documented,
                "DATA LOSS: adversary entry in probe slot was destroyed outside documented window"
            );
        }
    }
}

#[derive(Clone, Copy)]
struct ProbeFlags {
    renames: bool,
    links: bool,
    folders: bool,
    cached_no_replace: bool,
}

fn no_adversary() -> KAdversary {
    KAdversary {
        fault_budget: 0,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: false,
        unlink_io_error: false,
    }
}

fn install_preexisting(fs: &KaniFs<ProbeStepObserver>, slot_id: SlotId, is_dir: bool) -> u8 {
    let mut state = fs.state.borrow_mut();
    let canon_id = state.next_canon;
    state.next_canon += 1;
    let reported_ino = state.next_ino;
    state.next_ino += 1;
    let birth = if fs.profile.birth_times {
        let b = state.next_birth;
        state.next_birth += 1;
        Some((b, 0))
    } else {
        None
    };
    let slot = KSlot {
        canon_id,
        reported_ino,
        kind: if is_dir {
            FileType::Directory
        } else {
            FileType::RegularFile
        },
        owner: KOwner::UserPreexistingTarget,
        mode: if is_dir { 0o700 } else { 0o600 },
        size: if is_dir { 0 } else { 20 },
        birth,
        nlink: 1,
        is_source_data: false,
        dir_non_empty: false,
    };
    state.set_slot(slot_id, Some(slot));
    canon_id
}

fn assert_no_probe_leaks(state: &KState, preexisting: Option<(SlotId, u8)>) {
    for slot_id in [SlotId::Probe0, SlotId::Probe1] {
        let expected_canon = preexisting.and_then(|(s, c)| (s == slot_id).then_some(c));
        match (state.slot(slot_id), expected_canon) {
            (None, None) => {}
            (Some(s), Some(c)) if s.canon_id == c => {}
            (Some(_), None) => panic!("PROBE LEAK: probe entry left behind after clean probe"),
            _ => panic!("DATA LOSS: preexisting user entry missing from probe slot"),
        }
    }
}

fn assert_probed_soundness(
    profile: KMountProfile,
    flags: ProbeFlags,
    refuse_rename_over_file: bool,
    probed: Probed,
) {
    let expect_no_replace = flags
        .renames
        .then_some(profile.no_replace == KNoReplace::Supported);
    assert_eq!(
        probed.no_replace, expect_no_replace,
        "SOUNDNESS: probed no_replace disagrees with mount profile"
    );

    let mount_links_ok = matches!(
        profile.hard_links,
        KHardLinks::Supported | KHardLinks::RefusedForSourceOnly
    );
    let expect_hard_links = flags.links.then_some(mount_links_ok);
    assert_eq!(
        probed.hard_links, expect_hard_links,
        "SOUNDNESS: probed hard_links disagrees with mount profile"
    );
    assert_eq!(
        probed.links_keep_numbers,
        flags.links && mount_links_ok,
        "SOUNDNESS: probed links_keep_numbers disagrees with mount profile"
    );

    let no_replace_refused = expect_no_replace == Some(false)
        || (!flags.renames
            && flags.cached_no_replace
            && profile.no_replace != KNoReplace::Supported);
    let expect_rename_over_file =
        (flags.links && !mount_links_ok && no_replace_refused).then_some(!refuse_rename_over_file);
    assert_eq!(
        probed.rename_over_file, expect_rename_over_file,
        "SOUNDNESS: probed rename_over_file disagrees with mount profile"
    );

    let expect_folders = if flags.folders {
        match profile.over_empty_dir {
            KOverEmptyDir::Supported => Some(true),
            KOverEmptyDir::NotEmpty => Some(false),
            KOverEmptyDir::Eperm => None,
        }
    } else {
        None
    };
    assert_eq!(
        probed.rename_over_empty_directory, expect_folders,
        "SOUNDNESS: probed rename_over_empty_directory disagrees with mount profile"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_safety_and_cleanup() {
    let profile: KMountProfile = kani::any();
    let renew_ino_on_rename: bool = kani::any();
    kani::assume(!renew_ino_on_rename || profile.inode_numbers != KInodeNumbers::Kept);
    let refuse_rename_over_file: bool = kani::any();
    let flags = ProbeFlags {
        renames: kani::any(),
        links: kani::any(),
        folders: kani::any(),
        cached_no_replace: kani::any(),
    };
    let preexisting_choice: u8 = kani::any();
    kani::assume(preexisting_choice < 3);
    let preexisting_is_dir: bool = kani::any();

    let preexisting_slot = match preexisting_choice {
        1 => Some(SlotId::Probe0),
        2 => Some(SlotId::Probe1),
        _ => None,
    };
    let expected_preexisting = preexisting_slot.map(|s| (s, 1u8));
    let extra = KExtraProfile {
        renew_ino_on_rename,
        real_probe: true,
        refuse_rename_over_file,
        ..KExtraProfile::default()
    };
    let fs = KaniFs::empty(
        KConfig {
            profile,
            extra,
            adversary: no_adversary(),
        },
        ProbeStepObserver {
            preexisting: expected_preexisting,
        },
    );
    if flags.cached_no_replace {
        fs.state.borrow_mut().caps.no_replace = Some(profile.no_replace == KNoReplace::Supported);
    }
    if let Some(slot_id) = preexisting_slot {
        let canon = install_preexisting(&fs, slot_id, preexisting_is_dir);
        assert_eq!(canon, 1);
    }

    let probed = probe_with(&fs, DIR_ROOT, flags.renames, flags.links, flags.folders)
        .expect("clean probe must succeed");

    assert_no_probe_leaks(&fs.state.borrow(), expected_preexisting);
    if preexisting_slot.is_none() {
        assert_probed_soundness(profile, flags, refuse_rename_over_file, probed);
    }
}

fn run_probe_adversary(flags: ProbeFlags, extra: KExtraProfile, adversary: KAdversary) {
    let profile: KMountProfile = kani::any();
    kani::assume(!extra.renew_ino_on_rename || profile.inode_numbers != KInodeNumbers::Kept);
    let preexisting_at_p0: bool = kani::any();
    let preexisting_is_dir: bool = kani::any();

    let expected_preexisting = preexisting_at_p0.then_some((SlotId::Probe0, 1u8));
    let fs = KaniFs::empty(
        KConfig {
            profile,
            extra,
            adversary,
        },
        ProbeStepObserver {
            preexisting: expected_preexisting,
        },
    );
    if flags.cached_no_replace {
        fs.state.borrow_mut().caps.no_replace = Some(profile.no_replace == KNoReplace::Supported);
    }
    if preexisting_at_p0 {
        let canon = install_preexisting(&fs, SlotId::Probe0, preexisting_is_dir);
        assert_eq!(canon, 1);
    }

    let _ = probe_with(&fs, DIR_ROOT, flags.renames, flags.links, flags.folders);

    if let Some((slot_id, canon_id)) = expected_preexisting {
        let state = fs.state.borrow();
        assert!(
            state.slot(slot_id).is_some_and(|s| s.canon_id == canon_id),
            "FINAL DATA LOSS: preexisting user entry missing after adversarial probe"
        );
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_file_race_safety() {
    let renew_ino_on_rename: bool = kani::any();
    let refuse_rename_over_file: bool = kani::any();
    let renames: bool = kani::any();
    let cached_no_replace: bool = kani::any();
    let extra = KExtraProfile {
        renew_ino_on_rename,
        real_probe: true,
        race_probe_mutation: true,
        refuse_rename_over_file,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        ..no_adversary()
    };
    let flags = ProbeFlags {
        renames,
        links: true,
        folders: false,
        cached_no_replace,
    };
    run_probe_adversary(flags, extra, adversary);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_folder_race_safety() {
    let renew_ino_on_rename: bool = kani::any();
    let extra = KExtraProfile {
        renew_ino_on_rename,
        real_probe: true,
        race_probe_mutation: true,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        ..no_adversary()
    };
    let flags = ProbeFlags {
        renames: false,
        links: false,
        folders: true,
        cached_no_replace: false,
    };
    run_probe_adversary(flags, extra, adversary);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_file_fault_safety() {
    let refuse_rename_over_file: bool = kani::any();
    let extra = KExtraProfile {
        real_probe: true,
        stat_io_error: true,
        refuse_rename_over_file,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        lost_reply: true,
        unlink_io_error: true,
        ..no_adversary()
    };
    let flags = ProbeFlags {
        renames: true,
        links: true,
        folders: false,
        cached_no_replace: false,
    };
    run_probe_adversary(flags, extra, adversary);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_folder_fault_safety() {
    let extra = KExtraProfile {
        real_probe: true,
        stat_io_error: true,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        lost_reply: true,
        unlink_io_error: true,
        ..no_adversary()
    };
    let flags = ProbeFlags {
        renames: false,
        links: false,
        folders: true,
        cached_no_replace: false,
    };
    run_probe_adversary(flags, extra, adversary);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_probe_stat_failure_cleanup() {
    let profile: KMountProfile = kani::any();
    let renames: bool = kani::any();
    let links: bool = kani::any();
    let folders: bool = kani::any();

    let extra = KExtraProfile {
        real_probe: true,
        stat_io_error: true,
        stat_io_error_non_final_only: true,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        ..no_adversary()
    };
    let fs = KaniFs::empty(
        KConfig {
            profile,
            extra,
            adversary,
        },
        ProbeStepObserver { preexisting: None },
    );

    let _ = probe_with(&fs, DIR_ROOT, renames, links, folders);

    let state = fs.state.borrow();
    assert_no_probe_leaks(&state, None);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_can_set_aside_soundness() {
    let profile: KMountProfile = kani::any();
    let is_directory: bool = kani::any();
    let refuse_rename_over_file: bool = kani::any();
    // `RefusedForSourceOnly` models per-file foreign-owner refusal (`protected_hardlinks`)
    // on a mount that supports hard links, whereas SFTP without `posix-rename` refuses
    // hard links (or breaks their identity) mount-wide.
    kani::assume(
        !(refuse_rename_over_file && profile.hard_links == KHardLinks::RefusedForSourceOnly),
    );

    let extra = KExtraProfile {
        real_probe: false,
        refuse_rename_over_file,
        ..KExtraProfile::default()
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        KConfig {
            profile,
            extra,
            adversary: no_adversary(),
        },
        KInitial {
            source_kind: if is_directory {
                FileType::Directory
            } else {
                FileType::RegularFile
            },
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        NoopObserver,
    );

    let feasibility = can_set_aside_with(&fs, to_dir, is_directory)
        .expect("can_set_aside_with must not fail on clean mount");

    if feasibility == Feasibility::Yes {
        let placed = place_with(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("s")),
            PlaceEntry::new(to_dir, OsStr::new("t")),
            Some(src_id),
        );
        assert!(
            !matches!(placed, Err(PlaceError::Unsupported)),
            "SOUNDNESS: can_set_aside returned Yes but place returned Unsupported"
        );
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_mount_helpers_soundness() {
    let profile: KMountProfile = kani::any();
    let refuse_rename_over_file: bool = kani::any();
    let extra = KExtraProfile {
        real_probe: false,
        refuse_rename_over_file,
        ..KExtraProfile::default()
    };
    let fs = KaniFs::empty(
        KConfig {
            profile,
            extra,
            adversary: no_adversary(),
        },
        NoopObserver,
    );

    let expected_links = matches!(
        profile.hard_links,
        KHardLinks::Supported | KHardLinks::RefusedForSourceOnly
    );
    assert_eq!(
        links_hold_with(&fs, DIR_ROOT),
        expected_links,
        "SOUNDNESS: links_hold_with disagrees with mount profile"
    );

    let mount = Mount::new(&fs, DIR_ROOT);
    let _ = mount.probe(true, true);
    let expected_stages = !profile.renames_folders_in_steps
        && (profile.no_replace == KNoReplace::Supported
            || profile.over_empty_dir != KOverEmptyDir::NotEmpty
            || !expected_links);
    assert_eq!(
        stages_folders_with(&fs, DIR_ROOT),
        expected_stages,
        "SOUNDNESS: stages_folders_with disagrees with mount profile"
    );
}
