// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::aside` using Kani/CBMC.

use std::{cell::Cell, ffi::OsStr};

use rustix::{
    fs::{FileType, RenameFlags},
    io::Errno,
};

use super::super::{
    PlaceEntry, PlaceError, PlacementFs, RenameFailure, SetAsideOf, SetAsideRef, put_back_with,
    set_aside_with, with_owner_write_with,
};
use crate::adapters::local_operations::kani_model::{
    DIR_ORIGINALS_0, DIR_ORIGINALS_1, DIR_ROOT, KAdversary, KConfig, KExtraProfile, KHardLinks,
    KInitial, KInodeNumbers, KKind, KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KState,
    KStepEvent, KaniFs, StepObserver,
};

struct AsideStepObserver {
    expected_canon: u8,
    check_arrivals: bool,
}

impl StepObserver for AsideStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        assert!(
            state.source_conserved(),
            "DATA LOSS: source item disappeared during aside operation"
        );
        if let Some(canon) = event.chmod_canon {
            assert_eq!(
                canon, self.expected_canon,
                "WRONG CHMOD: chmod_dir called on non-expected directory"
            );
        }
        if !self.check_arrivals {
            return;
        }
        if let Some(target_canon) = state.preexisting_target_canon {
            assert!(
                state.to.is_some_and(|s| s.canon_id == target_canon),
                "DATA LOSS: preexisting arrival at entry was altered or removed"
            );
        }
        if let Some(lost) = event.destroyed
            && lost.owner == KOwner::AdversaryArrival
        {
            let documented =
                (event.is_reserved_rename && state.allow_reserved_window) || event.is_unlink_toctou;
            assert!(
                documented,
                "DATA LOSS: concurrent arrival overwritten outside documented window"
            );
        }
    }
}

fn aside_profile(inode_numbers: KInodeNumbers) -> KMountProfile {
    KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers,
        birth_times: kani::any(),
        reuse_freed_ino: kani::any(),
        renames_folders_in_steps: false,
    }
}

fn is_originals_0_name(name: &OsStr) -> bool {
    let b = name.as_encoded_bytes();
    b.len() == 2 && b[0] == b'o' && b[1] == b'0'
}

fn matches_stranded_path(path: &OsStr, dir_digit: u8) -> bool {
    let b = path.as_encoded_bytes();
    b.len() == 4 && b[0] == b'o' && b[1] == dir_digit && b[2] == b'/' && b[3] == b's'
}

/// A same-size, same-mtime symlink swapped before `readlink` on a birthless
/// `Renewed` mount has no stat metadata distinguishing it from the original.
fn pre_readlink_indistinguishable_symlink(
    state: &KState,
    profile: KMountProfile,
    kind: FileType,
) -> bool {
    kind == FileType::Symlink
        && profile.inode_numbers == KInodeNumbers::Renewed
        && !profile.birth_times
        && state.source_moved_by_adversary
        && !state.source_readlink_captured
}

struct SetAsideExpect {
    profile: KMountProfile,
    kind: FileType,
    locked_dir: bool,
    remove_originals_fails: bool,
}

fn check_set_aside_ok(state: &KState, aside: &SetAsideOf<u8>, expect: SetAsideExpect) {
    let ok_parked = state.parked.is_some_and(|s| s.is_source_data)
        || pre_readlink_indistinguishable_symlink(state, expect.profile, expect.kind);
    assert!(
        ok_parked,
        "REPLACEMENT GUARD: set_aside moved adversary replacement aside as if unchanged"
    );
    assert!(
        state.from.is_none(),
        "POSTCONDITION: source still at entry after Ok"
    );
    let expected_dir = if is_originals_0_name(&aside.originals.name) {
        assert!(state.originals_0.is_some());
        DIR_ORIGINALS_0
    } else {
        assert!(state.originals_1.is_some());
        DIR_ORIGINALS_1
    };
    assert_eq!(state.parked_in, expected_dir);
    if expect.locked_dir {
        assert_eq!(
            state.parked.expect("parked").mode,
            0o500,
            "MODE LOST: locked directory mode not restored after set_aside"
        );
    }
}

fn check_set_aside_result(
    fs: &KaniFs<AsideStepObserver>,
    result: &Result<SetAsideOf<u8>, RenameFailure>,
    expect: SetAsideExpect,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: source item disappeared"
    );
    if !state.source_moved_by_adversary && state.faults_remaining == 1 {
        assert!(
            result.is_ok(),
            "SPURIOUS FAILURE: set_aside failed with no adversary faults or races"
        );
    }
    match result {
        Ok(aside) => check_set_aside_ok(&state, aside, expect),
        Err(RenameFailure::Place(_)) => {
            assert!(
                !state.parked.is_some_and(|s| s.is_source_data),
                "HONEST STRANDING: Place error returned while original is stranded in originals"
            );
            if !expect.remove_originals_fails {
                assert!(
                    state.originals_0.is_none() && state.originals_1.is_none(),
                    "LEAK: empty originals directory left behind on Place error"
                );
            }
        }
        Err(RenameFailure::Stranded { temporary, error }) => {
            assert_eq!(*error, PlaceError::Unconfirmed);
            let dir_digit = if state.parked_in == DIR_ORIGINALS_0 {
                assert!(
                    state.originals_0.is_some(),
                    "STRANDED: originals_0 removed while reporting Stranded"
                );
                b'0'
            } else {
                assert!(
                    state.originals_1.is_some(),
                    "STRANDED: originals_1 removed while reporting Stranded"
                );
                b'1'
            };
            assert!(
                matches_stranded_path(temporary.as_os_str(), dir_digit),
                "STRANDED: temporary path does not match originals location"
            );
        }
    }
}

fn check_put_back_result(
    fs: &KaniFs<AsideStepObserver>,
    result: Result<(), PlaceError>,
    profile: KMountProfile,
    kind: FileType,
    has_arrival: bool,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: original disappeared during put_back"
    );
    if has_arrival {
        assert!(
            result.is_err(),
            "ARRIVAL OVERWRITTEN: put_back returned Ok despite preexisting arrival"
        );
    }
    if profile.no_replace == KNoReplace::Supported
        && !has_arrival
        && !state.source_moved_by_adversary
        && state.faults_remaining == 1
    {
        assert!(
            result.is_ok(),
            "SPURIOUS FAILURE: put_back failed with NOREPLACE and no adversary faults or arrivals"
        );
    }
    if result.is_ok() {
        let to_ok = state.to.is_some_and(|s| s.is_source_data)
            || pre_readlink_indistinguishable_symlink(&state, profile, kind);
        assert!(
            to_ok,
            "POSTCONDITION: put_back returned Ok without original at entry"
        );
        assert!(
            state.parked.is_none(),
            "POSTCONDITION: aside_entry still occupied after put_back Ok"
        );
    }
}

fn run_put_back_case(profile: KMountProfile, kind: FileType, race_parked_swap: bool) {
    let has_arrival: bool = kani::any();
    let arrival_kind = has_arrival.then(|| {
        if kani::any() {
            FileType::Directory
        } else {
            FileType::RegularFile
        }
    });
    let extra = KExtraProfile {
        made_up_births: profile.inode_numbers == KInodeNumbers::Renewed && kani::any(),
        renew_ino_on_rename: profile.inode_numbers == KInodeNumbers::Renewed && kani::any(),
        remove_originals_fails: kani::any(),
        race_parked_swap,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: !has_arrival && !race_parked_swap,
        race_placeholder_mutation: profile.no_replace != KNoReplace::Supported
            && !has_arrival
            && !race_parked_swap,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: false,
    };
    let (fs, src_stat, src_canon) = KaniFs::with_parked(
        KConfig {
            profile,
            extra,
            adversary,
        },
        KInitial {
            source_kind: kind,
            preexisting_target: arrival_kind,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        AsideStepObserver {
            expected_canon: 2,
            check_arrivals: true,
        },
    );
    assert_eq!(src_canon, 2);
    let aside = SetAsideRef {
        originals_name: OsStr::new("o0"),
        originals_dir: DIR_ORIGINALS_0,
        name: OsStr::new("t"),
        identity: src_stat.identity,
        attributes: src_stat.kept_attributes(),
    };
    let result = put_back_with(&fs, DIR_ROOT, aside, OsStr::new("t"));
    check_put_back_result(&fs, result, profile, kind, has_arrival);
}

fn check_owner_write_result(
    fs: &KaniFs<AsideStepObserver>,
    result: Result<(), PlaceError>,
    attempts: u8,
    second_outcome: u8,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "DATA LOSS: directory disappeared during with_owner_write"
    );
    if state.source_moved_by_adversary && attempts == 1 {
        assert_eq!(
            result,
            Err(PlaceError::Io(Errno::ACCESS)),
            "SWAPPED DIR: with_owner_write proceeded after directory was swapped"
        );
        if let Some(rep) = state.from {
            assert_eq!(
                rep.mode, 0o500,
                "SWAPPED DIR: adversary replacement directory had its mode altered"
            );
        }
        return;
    }
    if let Some(slot) = state.from.filter(|s| s.is_source_data) {
        assert_eq!(
            slot.mode, 0o500,
            "MODE NOT RESTORED: directory at entry still writable after with_owner_write"
        );
    }
    if let Some(slot) = state.to.filter(|s| s.is_source_data) {
        assert_eq!(
            slot.mode, 0o500,
            "MODE NOT RESTORED: moved directory still writable after with_owner_write"
        );
    }
    match second_outcome {
        0 | 1 => {
            assert!(result.is_ok());
        }
        2 => {
            assert_eq!(result, Err(PlaceError::Io(Errno::IO)));
        }
        _ => {
            assert_eq!(result, Err(PlaceError::Changed));
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_set_aside_conservation_and_stranding() {
    let inode_numbers: KInodeNumbers = kani::any();
    let profile = aside_profile(inode_numbers);
    let kind: KKind = kani::any();
    let locked_dir = kind == KKind::Dir && kani::any();
    let remove_originals_fails: bool = kani::any();
    let extra = KExtraProfile {
        made_up_births: inode_numbers == KInodeNumbers::Renewed && kani::any(),
        renew_ino_on_rename: inode_numbers == KInodeNumbers::Renewed && kani::any(),
        readonly_dir_refuses_move: locked_dir && kani::any(),
        remove_originals_fails,
        stat_io_error: true,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: false,
    };
    let file_type = kind.to_file_type();
    let (fs, dir, _, src_id) = KaniFs::new(
        KConfig {
            profile,
            extra,
            adversary,
        },
        KInitial {
            source_kind: file_type,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: locked_dir.then_some(0o500),
        },
        AsideStepObserver {
            expected_canon: 1,
            check_arrivals: false,
        },
    );
    let expected_attrs = KState::stat_slot(fs.state.borrow().from.expect("from")).kept_attributes();
    let result = set_aside_with(
        &fs,
        PlaceEntry::new(dir, OsStr::new("s")),
        (src_id, expected_attrs),
    );
    check_set_aside_result(
        &fs,
        &result,
        SetAsideExpect {
            profile,
            kind: file_type,
            locked_dir,
            remove_originals_fails,
        },
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_back_preserves_arrivals() {
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: kani::any(),
        birth_times: kani::any(),
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    run_put_back_case(profile, FileType::RegularFile, false);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_back_rejects_mutated_aside() {
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: kani::any(),
        birth_times: kani::any(),
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    let kind: KKind = kani::any();
    run_put_back_case(profile, kind.to_file_type(), true);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_with_owner_write_restores_mode() {
    let inode_numbers: KInodeNumbers = kani::any();
    let profile = aside_profile(inode_numbers);
    let extra = KExtraProfile {
        made_up_births: inode_numbers == KInodeNumbers::Renewed && kani::any(),
        renew_ino_on_rename: inode_numbers == KInodeNumbers::Renewed && kani::any(),
        readonly_dir_refuses_move: true,
        ..KExtraProfile::default()
    };
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: true,
        lost_reply: false,
        unlink_io_error: false,
    };
    let (fs, dir, _, src_id) = KaniFs::new(
        KConfig {
            profile,
            extra,
            adversary,
        },
        KInitial {
            source_kind: FileType::Directory,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: Some(0o500),
        },
        AsideStepObserver {
            expected_canon: 1,
            check_arrivals: false,
        },
    );
    let second_outcome: u8 = kani::any();
    kani::assume(second_outcome < 4);
    let attempt = Cell::new(0u8);
    let entry = PlaceEntry::new(dir, OsStr::new("s"));
    let result: Result<(), PlaceError> = with_owner_write_with(&fs, entry, (src_id, None), || {
        let n = attempt.get();
        attempt.set(n + 1);
        if n == 0 {
            return Err(PlaceError::Io(Errno::ACCESS));
        }
        match second_outcome {
            0 => Ok(()),
            1 => fs
                .rename(
                    entry,
                    PlaceEntry::new(DIR_ROOT, OsStr::new("t")),
                    RenameFlags::empty(),
                )
                .map_err(PlaceError::Io),
            2 => Err(PlaceError::Io(Errno::IO)),
            _ => Err(PlaceError::Changed),
        }
    });
    check_owner_write_result(&fs, result, attempt.get(), second_outcome);
}
