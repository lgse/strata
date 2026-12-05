// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::exchange` using Kani/CBMC.

use std::ffi::OsStr;

use rustix::fs::FileType;

use super::super::{
    Displacement, ExchangedOf, PlaceEntry, PlaceError, displacement_without_trash_with,
    exchange_allowed_with, exchange_through_with,
};
use crate::adapters::local_operations::kani_model::{
    DIR_ORIGINALS_0, DIR_ORIGINALS_1, DIR_ROOT, KAdversary, KConfig, KExchange, KExtraProfile,
    KHardLinks, KInitial, KInodeNumbers, KKind, KMountProfile, KNoReplace, KOverEmptyDir, KOwner,
    KState, KStepEvent, KaniFs, NoopObserver, StepObserver,
};

struct ExchangeStepObserver;

impl StepObserver for ExchangeStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        let target_canon = state
            .preexisting_target_canon
            .expect("exchange harness always starts with a preexisting target");
        let orig_at_target = state.to.is_some_and(|s| s.canon_id == target_canon);
        let orig_at_parked = state.parked.is_some_and(|s| s.canon_id == target_canon);
        assert!(
            orig_at_target || orig_at_parked,
            "DATA LOSS: user original disappeared during exchange_through"
        );
        if orig_at_parked {
            assert!(
                parked_originals_dir_present(state),
                "DATA LOSS: parked original's .strata-originals-* directory vanished"
            );
        }
        if let Some(lost) = event.destroyed {
            assert!(
                lost.owner != KOwner::UserPreexistingTarget,
                "DATA LOSS: user original was destroyed"
            );
            if lost.owner == KOwner::AdversaryArrival {
                let documented = (event.is_reserved_rename && state.allow_reserved_window)
                    || event.is_unlink_toctou;
                assert!(
                    documented,
                    "DATA LOSS: concurrent arrival overwritten/unlinked outside documented window"
                );
            }
        }
    }
}

fn parked_originals_dir_present(state: &KState) -> bool {
    (state.parked_in == DIR_ORIGINALS_0 && state.originals_0.is_some())
        || (state.parked_in == DIR_ORIGINALS_1 && state.originals_1.is_some())
}

/// Symbolic mount profile for exchange harnesses.
///
/// Uses `birth_times: false` (strictly harder for identity disambiguation) and
/// ties `inode_numbers` to `renew_ino_on_rename` so CBMC explores every
/// distinct exchange/rollback path without re-expanding `place::*`'s full rung
/// matrix.
fn exchange_mount_profile(renew_ino_on_rename: bool) -> KMountProfile {
    KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: if renew_ino_on_rename {
            KInodeNumbers::Renewed
        } else {
            KInodeNumbers::Kept
        },
        birth_times: false,
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    }
}

fn assert_swapped_postcondition(state: &KState, originals_handle: u8, orig_at_parked: bool) {
    assert!(
        state.to.is_some_and(|s| s.is_source_data),
        "POSTCONDITION: Swapped returned without staged copy at target"
    );
    assert!(
        orig_at_parked,
        "POSTCONDITION: Swapped returned without user original parked in originals"
    );
    assert!(
        state.from.is_none(),
        "POSTCONDITION: Swapped left stage entry behind"
    );
    assert_eq!(
        originals_handle, state.parked_in,
        "POSTCONDITION: returned Originals handle does not match parked directory"
    );
    assert!(
        parked_originals_dir_present(state),
        "POSTCONDITION: Swapped returned with missing originals directory"
    );
}

fn assert_refused_postcondition(state: &KState, orig_at_target: bool) {
    assert!(
        orig_at_target,
        "POSTCONDITION: Refused returned without user original at target"
    );
    assert!(
        state.from.is_some_and(|s| s.is_source_data),
        "POSTCONDITION: Refused returned without staged copy restored to stage"
    );
    assert!(
        state.parked.is_none(),
        "POSTCONDITION: Refused left an item inside .strata-originals-*"
    );
    assert!(
        state.originals_0.is_none() && state.originals_1.is_none(),
        "POSTCONDITION: Refused left empty .strata-originals-* directory behind"
    );
}

fn check_exchange_postconditions(
    fs: &KaniFs<ExchangeStepObserver>,
    result: Result<ExchangedOf<u8>, PlaceError>,
    renew_ino_on_rename: bool,
) {
    let state = fs.state.borrow();
    let target_canon = state
        .preexisting_target_canon
        .expect("exchange harness always starts with a preexisting target");
    let orig_at_target = state.to.is_some_and(|s| s.canon_id == target_canon);
    let orig_at_parked = state.parked.is_some_and(|s| s.canon_id == target_canon);
    assert!(
        orig_at_target || orig_at_parked,
        "FINAL DATA LOSS: user original disappeared"
    );
    match result {
        Ok(ExchangedOf::Swapped(originals)) => {
            assert_swapped_postcondition(&state, originals.handle, orig_at_parked);
        }
        Ok(ExchangedOf::Refused) => assert_refused_postcondition(&state, orig_at_target),
        Err(error) => {
            assert!(
                !state.parked.is_some_and(|s| s.is_source_data),
                "MISCLASSIFIED LEFTOVER: staged copy stranded inside .strata-originals-*"
            );
            if !(renew_ino_on_rename && error == PlaceError::Unconfirmed) {
                assert!(
                    orig_at_target && !orig_at_parked,
                    "UNTRACKED SWAP: exchange committed on disk but returned Err"
                );
                assert!(
                    state.parked.is_none(),
                    "LEFTOVER: Err left unexpected entry inside .strata-originals-*"
                );
            }
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_exchange_through_conservation_and_rollback() {
    let exchange: KExchange = kani::any();
    let source_kind = kani::any::<KKind>().to_file_type();
    let target_kind = if kani::any() {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    let readonly_dir_refuses_move: bool = kani::any();
    let stage_readonly: bool = kani::any();
    let exchange_fs_allowed: bool = kani::any();
    let source_dir_non_empty = source_kind == FileType::Directory && kani::any();
    let config = KConfig {
        profile: exchange_mount_profile(false),
        extra: KExtraProfile {
            exchange,
            exchange_fs_allowed,
            readonly_dir_refuses_move,
            race_from_arrival: true,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: true,
        },
    };
    let (fs, from_dir, to_dir, stage_id) = KaniFs::new(
        config,
        KInitial {
            source_kind,
            preexisting_target: Some(target_kind),
            source_mode: (source_kind == FileType::Directory && stage_readonly).then_some(0o500),
            source_dir_non_empty,
            ..KInitial::default()
        },
        ExchangeStepObserver,
    );
    let result = exchange_through_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        (stage_id, None),
    );
    let was_refused = matches!(result, Ok(ExchangedOf::Refused));
    check_exchange_postconditions(&fs, result, false);

    let move_aside_denied =
        readonly_dir_refuses_move && source_kind == FileType::Directory && stage_readonly;
    if exchange == KExchange::Unsupported && was_refused && !move_aside_denied {
        assert!(
            !exchange_allowed_with(&fs, DIR_ROOT),
            "unsupported exchange must cache exchange = Some(false)"
        );
    }
    if exchange == KExchange::Denied && exchange_fs_allowed {
        assert!(
            exchange_allowed_with(&fs, DIR_ROOT),
            "EPERM refusal must not poison mount exchange capability"
        );
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_exchange_lost_reply() {
    let renew_ino_on_rename: bool = kani::any();
    let exchange: KExchange = kani::any();
    let stage_is_dir: bool = kani::any();
    let source_kind = if stage_is_dir {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    let target_kind = if kani::any() {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    let source_dir_non_empty = stage_is_dir && kani::any();
    let config = KConfig {
        profile: exchange_mount_profile(renew_ino_on_rename),
        extra: KExtraProfile {
            exchange,
            renew_ino_on_rename,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: true,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, stage_id) = KaniFs::new(
        config,
        KInitial {
            source_kind,
            preexisting_target: Some(target_kind),
            source_dir_non_empty,
            ..KInitial::default()
        },
        ExchangeStepObserver,
    );
    let result = exchange_through_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        (stage_id, None),
    );
    check_exchange_postconditions(&fs, result, renew_ino_on_rename);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_displacement_without_trash() {
    let profile: KMountProfile = kani::any();
    let exchange_fs_allowed: bool = kani::any();
    let cached_exchange: Option<bool> = kani::any();
    let directory: bool = kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            exchange_fs_allowed,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 0,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: false,
        },
    };
    let fs = KaniFs::empty(config, NoopObserver);
    fs.state.borrow_mut().caps.exchange = cached_exchange;

    let allowed = exchange_allowed_with(&fs, DIR_ROOT);
    assert_eq!(
        allowed,
        exchange_fs_allowed && cached_exchange != Some(false)
    );

    let result = displacement_without_trash_with(&fs, DIR_ROOT, directory);
    if allowed {
        assert_eq!(result, Ok(Some(Displacement::Exchange)));
    } else {
        assert_ne!(result, Ok(Some(Displacement::Exchange)));
    }
}
