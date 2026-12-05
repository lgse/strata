// SPDX-License-Identifier: MIT

//! Shared bounded symbolic filesystem model for Kani/CBMC proofs under
//! `local_operations`.
//!
//! Uses flat, zero-allocation scalar slots so CBMC can symbolically verify
//! production filesystem protocols across mount quirk combinations, item kinds,
//! and adversarial fault schedules without heap or map overhead.

mod fs;
mod profile;
mod state;

pub(super) use fs::KaniFs;
#[allow(unused_imports)]
pub(super) use profile::{
    KAdversary, KConfig, KExchange, KExtraProfile, KHardLinks, KInitial, KInodeNumbers, KKind,
    KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KStepEvent, NoopObserver, StepObserver,
};
#[allow(unused_imports)]
pub(super) use state::{
    DIR_CHILD, DIR_OPENED_FROM, DIR_OPENED_PARKED, DIR_OPENED_TO, DIR_ORIGINALS_0, DIR_ORIGINALS_1,
    DIR_ROOT, DIR_SOURCE, KSlot, KState, SlotId,
};
