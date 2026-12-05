// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::place` using Kani/CBMC.

use std::ffi::OsStr;

use rustix::fs::FileType;

use super::super::{PlaceEntry, PlaceError, Placed, place_with};
use crate::adapters::local_operations::kani_model::{
    KAdversary, KConfig, KExtraProfile, KInitial, KKind, KMountProfile, KOwner, KState, KStepEvent,
    KaniFs, StepObserver,
};

struct PlaceStepObserver;

impl StepObserver for PlaceStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        assert!(
            state.source_conserved(),
            "DATA LOSS: source item disappeared from filesystem"
        );
        if let Some(target_canon) = state.preexisting_target_canon {
            assert!(
                state.to.is_some_and(|s| s.canon_id == target_canon),
                "DATA LOSS: preexisting target was altered or removed"
            );
        }
        if let Some(lost) = event.destroyed
            && lost.owner == KOwner::AdversaryArrival
        {
            let documented =
                (event.is_reserved_rename && state.allow_reserved_window) || event.is_unlink_toctou;
            assert!(
                documented,
                "DATA LOSS: concurrent arrival overwritten/unlinked outside documented window"
            );
        }
    }
}

fn check_final_postconditions(
    fs: &KaniFs<PlaceStepObserver>,
    result: Result<Placed, PlaceError>,
    expected_known: bool,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: source disappeared"
    );
    if state.preexisting_target_canon.is_some() {
        assert!(
            result.is_err(),
            "preexisting target existed but place returned Ok"
        );
    }
    if let Ok(placed) = result {
        let to_ok = match state.to {
            Some(slot) if placed == Placed::RecreatedSymlink => {
                slot.kind == FileType::Symlink && slot.is_source_data
            }
            Some(slot) => slot.is_source_data,
            None => false,
        };
        assert!(
            to_ok || (state.source_moved_by_adversary && !expected_known),
            "POSTCONDITION: Ok returned without source at target"
        );
        if !state.source_moved_by_adversary {
            assert!(
                !state.from.is_some_and(|s| s.is_source_data),
                "POSTCONDITION: source still remains at from"
            );
        }
    }
}

fn config(profile: KMountProfile, adversary: KAdversary) -> KConfig {
    KConfig {
        profile,
        extra: KExtraProfile::default(),
        adversary,
    }
}

fn full_adversary() -> KAdversary {
    KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_symlink_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, full_adversary()),
        KInitial {
            source_kind: FileType::Symlink,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_hardlinked_source_placement() {
    let profile: KMountProfile = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, adversary),
        KInitial {
            source_kind: FileType::RegularFile,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: true,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    check_final_postconditions(&fs, result, true);
    let state = fs.state.borrow();
    assert!(
        state.from.is_some() || state.to.is_some(),
        "HARDLINKED SOURCE DROPPED: neither source nor target remains"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_file_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, full_adversary()),
        KInitial {
            source_kind: FileType::RegularFile,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_directory_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, full_adversary()),
        KInitial {
            source_kind: FileType::Directory,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_preexisting_target_preserved() {
    let profile: KMountProfile = kani::any();
    let src_kind: KKind = kani::any();
    let target_is_dir: bool = kani::any();
    let target_kind = if target_is_dir {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, adversary),
        KInitial {
            source_kind: src_kind.to_file_type(),
            preexisting_target: Some(target_kind),
            into_itself: false,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    check_final_postconditions(&fs, result, true);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_directory_into_itself() {
    let profile: KMountProfile = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: false,
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        config(profile, adversary),
        KInitial {
            source_kind: FileType::Directory,
            preexisting_target: None,
            into_itself: true,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        },
        PlaceStepObserver,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    assert!(result.is_err(), "moving directory into itself must fail");
    check_final_postconditions(&fs, result, true);
}
