// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `deferred_close` (`Wait`, `closing`,
//! and `retry_folder_rename_with`) using Kani/CBMC.

use std::{
    cell::Cell,
    ffi::{OsStr, OsString},
    time::{Duration, UNIX_EPOCH},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::{
    FIRST_PAUSE, LIMIT, LONGEST_PAUSE, Pause, RetryHooks, Wait, WaitCancelled, closing,
    retry_folder_rename_with,
};
use crate::{
    adapters::{
        local_operations::{
            fs_ops::EntryStat,
            native_fs::LocalFileIdentity,
            placement::{PlaceEntry, PlacementFs},
        },
        volume::{MountCapabilities, SillyNames},
    },
    model::hidden_names::HiddenName,
    services::IdentityTraits,
};

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum FolderKind {
    Dir,
    File,
    Missing,
}

struct RenameFs {
    caps: MountCapabilities,
    folder_kind: FolderKind,
}

impl PlacementFs for RenameFs {
    type Dir<'a> = u8;
    type OwnedDir = u8;
    type CreatedFile = u8;
    type MountId = u8;

    fn borrow_dir(owned: &u8) -> u8 {
        *owned
    }

    fn rename(
        &self,
        _from: PlaceEntry<'_, u8>,
        _to: PlaceEntry<'_, u8>,
        _flags: RenameFlags,
    ) -> Result<(), Errno> {
        unreachable!("retry_folder_rename_with delegates rename to its closure")
    }

    fn link(&self, _from: PlaceEntry<'_, u8>, _to: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn unlink(&self, _at: PlaceEntry<'_, u8>, _flags: AtFlags) -> Result<(), Errno> {
        unreachable!()
    }

    fn mkdir(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<(), Errno> {
        unreachable!()
    }

    fn symlink(&self, _target: &OsStr, _at: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn readlink(&self, _at: PlaceEntry<'_, u8>) -> Result<OsString, Errno> {
        unreachable!()
    }

    fn stat(&self, _at: PlaceEntry<'_, u8>, _force_sync: bool) -> Result<EntryStat, Errno> {
        let kind = match self.folder_kind {
            FolderKind::Dir => FileType::Directory,
            FolderKind::File => FileType::RegularFile,
            FolderKind::Missing => return Err(Errno::NOENT),
        };
        Ok(EntryStat {
            identity: LocalFileIdentity {
                device: 1,
                inode: 42,
                kind,
                birth: None,
                handle: None,
            },
            kind,
            mode: 0o700,
            nlink: 1,
            size: 0,
            blocks: 0,
            atime: (100, 0),
            mtime: (100, 0),
            ctime: (100, 0),
            uid: 1000,
            gid: 1000,
        })
    }

    fn stat_dir(&self, _dir: u8) -> Result<EntryStat, Errno> {
        unreachable!()
    }

    fn stat_file(&self, _file: &u8) -> Result<EntryStat, Errno> {
        unreachable!()
    }

    fn open_parent(&self, _dir: u8) -> Result<u8, Errno> {
        unreachable!()
    }

    fn create_exclusive(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<u8, Errno> {
        unreachable!()
    }

    fn dir_is_empty(&self, _dir: PlaceEntry<'_, u8>) -> Result<bool, Errno> {
        unreachable!()
    }

    fn dir_contains_name(&self, _dir: u8, _name: &OsStr) -> Result<bool, Errno> {
        unreachable!()
    }

    fn fresh_hidden_name(&self, _hidden: HiddenName, _attempt: usize) -> OsString {
        unreachable!()
    }

    fn mount_id(&self, _dir: u8) -> u8 {
        1
    }

    fn mount_capabilities(&self, _key: u8) -> MountCapabilities {
        self.caps
    }

    fn known_mount(&self, _dir: u8, _key: u8) -> MountCapabilities {
        self.caps
    }

    fn identity_at(&self, _dir: u8) -> IdentityTraits {
        self.caps.identity
    }

    fn learn_mount_capability(&self, _key: u8, _learn: &mut dyn FnMut(&mut MountCapabilities)) {}
}

#[kani::proof]
#[kani::unwind(6)]
fn kani_verify_wait_pause_single_step_bounds() {
    let closetimeo_secs: u64 = kani::any();
    let closed = closing(Duration::from_secs(closetimeo_secs));
    assert!(closed <= LIMIT, "closing() must cap at LIMIT");
    assert_eq!(
        closing(Duration::MAX),
        LIMIT,
        "closing(Duration::MAX) must saturate cleanly at LIMIT"
    );

    let budget_ms: u64 = kani::any();
    kani::assume(budget_ms <= 20_000);
    let elapsed_ms: u64 = kani::any();
    kani::assume(elapsed_ms <= 20_000);
    let prior_slept_ms: u64 = kani::any();
    kani::assume(prior_slept_ms <= 20_000);
    let has_elapsed: bool = kani::any();
    let prior_steps: u8 = kani::any();
    kani::assume(prior_steps <= 4);
    let stopped_before: bool = kani::any();
    let stopped_after: bool = kani::any();

    let mut wait = Wait::since(UNIX_EPOCH, Duration::from_millis(budget_ms));
    let cap = Duration::from_millis(budget_ms).min(LIMIT);
    assert_eq!(wait.budget, cap, "Wait::since must cap budget at LIMIT");

    // Advance backoff and slept state to cover small backwards clock steps (`elapsed < wait.slept`).
    let expected_pause = match prior_steps {
        0 => FIRST_PAUSE,
        1 => Duration::from_millis(20),
        2 => Duration::from_millis(40),
        _ => LONGEST_PAUSE,
    };
    let prior_slept = Duration::from_millis(prior_slept_ms).min(cap);
    wait.pause = expected_pause;
    wait.slept = prior_slept;

    let slept_now = Cell::new(None);
    let stopped = || {
        if slept_now.get().is_some() {
            stopped_after
        } else {
            stopped_before
        }
    };
    let elapsed = has_elapsed.then(|| Duration::from_millis(elapsed_ms));
    let outcome = wait.pause_with(elapsed, &stopped, |d| {
        assert!(
            slept_now.get().is_none(),
            "pause_with must sleep at most once"
        );
        slept_now.set(Some(d));
    });

    if stopped_before {
        assert_eq!(
            outcome,
            Pause::Cancelled,
            "CANCEL CHECK: already-cancelled Wait::pause must return Cancelled"
        );
        assert!(
            slept_now.get().is_none(),
            "CANCEL SLEEP: already-cancelled Wait::pause must not sleep before checking stopped()"
        );
        return;
    }

    let effective_spent = elapsed.map_or(prior_slept, |s| s.max(prior_slept));
    let remaining = cap.saturating_sub(effective_spent);
    if remaining.is_zero() {
        assert_eq!(outcome, Pause::Spent);
        assert!(slept_now.get().is_none());
    } else {
        let d = slept_now
            .get()
            .expect("must sleep when remaining budget > 0 and not stopped");
        assert!(
            d >= Duration::from_nanos(1),
            "sleep duration must be positive"
        );
        assert!(
            d <= LONGEST_PAUSE.min(remaining),
            "sleep duration must stay within min(LONGEST_PAUSE, remaining)"
        );
        assert!(
            effective_spent.saturating_add(d) <= cap,
            "effective_spent + slept must never exceed capped budget"
        );
        assert_eq!(
            wait.slept,
            prior_slept.saturating_add(d),
            "slept accumulator must advance by step"
        );
        let expected_next = (expected_pause * 2).min(LONGEST_PAUSE);
        assert_eq!(
            wait.pause, expected_next,
            "backoff must double up to LONGEST_PAUSE"
        );
        assert_eq!(
            outcome,
            if stopped_after {
                Pause::Cancelled
            } else {
                Pause::Retry
            }
        );
    }
}

#[kani::proof]
#[kani::unwind(9)]
fn kani_verify_wait_pause_loop_and_backwards_clock() {
    let budget_ms: u64 = kani::any();
    kani::assume(budget_ms <= 120);
    let backwards_clock: bool = kani::any();
    let jump_step: u8 = kani::any();
    kani::assume(jump_step < 4);

    let budget = Duration::from_millis(budget_ms);
    let mut wait = Wait::since(UNIX_EPOCH, budget);
    let mut elapsed = Duration::ZERO;
    let mut total_slept = Duration::ZERO;
    let mut steps: u8 = 0;

    let final_pause = loop {
        assert!(
            steps < 7,
            "Wait::pause loop must terminate within bounded steps"
        );
        let reported = if backwards_clock && steps >= jump_step {
            None
        } else {
            Some(elapsed)
        };
        let mut step_sleep = Duration::ZERO;
        let outcome = wait.pause_with(reported, &|| false, |d| {
            assert!(d > Duration::ZERO && d <= LONGEST_PAUSE);
            step_sleep = d;
        });
        total_slept += step_sleep;
        elapsed += step_sleep;
        assert!(
            total_slept <= budget,
            "total slept must never exceed wait budget"
        );
        match outcome {
            Pause::Retry => {
                assert!(step_sleep > Duration::ZERO);
                steps += 1;
            }
            Pause::Spent => break outcome,
            Pause::Cancelled => unreachable!("stopped() is always false"),
        }
    };

    assert_eq!(final_pause, Pause::Spent);
    assert!(
        total_slept >= budget,
        "BACKWARDS CLOCK: Wait::pause aborted with Spent before exhausting budget"
    );
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_verify_retry_folder_rename_gating_and_termination() {
    let initial_ok: bool = kani::any();
    let initial_refused: bool = kani::any();
    let has_deferred_close: bool = kani::any();
    let unlisted_silly: bool = kani::any();
    let folder_kind: FolderKind = kani::any();
    let cancel_at: u8 = kani::any();
    kani::assume(cancel_at <= 5);
    let succeed_at: u8 = kani::any();
    kani::assume(succeed_at >= 1 && succeed_at <= 5);

    let mut caps = MountCapabilities::default();
    if has_deferred_close {
        caps.deferred_close = Some(Duration::from_millis(10));
    }
    if unlisted_silly {
        caps.silly_names = Some(SillyNames::Unlisted);
    }

    let fs = RenameFs { caps, folder_kind };
    let attempts = Cell::new(0u8);
    let sleeps = Cell::new(0u8);
    let elapsed_ms = Cell::new(0u64);
    let cancelled_seen = Cell::new(false);

    let cancelled = || {
        let is_cancelled = cancel_at <= sleeps.get();
        if is_cancelled {
            cancelled_seen.set(true);
        }
        is_cancelled
    };
    let mut start_wait = |_budget| Wait::since(UNIX_EPOCH, Duration::from_millis(80));
    let mut pause_wait = |wait: &mut Wait, stop: &dyn Fn() -> bool| {
        let elapsed = Duration::from_millis(elapsed_ms.get());
        wait.pause_with(Some(elapsed), stop, |d| {
            sleeps.set(sleeps.get() + 1);
            elapsed_ms.set(elapsed_ms.get() + d.as_millis() as u64);
        })
    };
    let refused = |err: &u8| *err == 1;
    let mut hooks = RetryHooks {
        start_wait: &mut start_wait,
        pause_wait: &mut pause_wait,
        cancelled: &cancelled,
        refused: &refused,
    };

    let result = retry_folder_rename_with(
        &fs,
        PlaceEntry::new(0, OsStr::new("folder")),
        &mut hooks,
        || {
            assert!(
                !cancelled_seen.get(),
                "retry_folder_rename must not call rename() after cancellation"
            );
            let n = attempts.get();
            attempts.set(n + 1);
            if n == 0 {
                if initial_ok {
                    Ok(10u8)
                } else if initial_refused {
                    Err(1u8)
                } else {
                    Err(2u8)
                }
            } else if n >= succeed_at {
                Ok(20u8)
            } else {
                Err(1u8)
            }
        },
    );

    let should_retry = !initial_ok
        && initial_refused
        && has_deferred_close
        && !unlisted_silly
        && folder_kind == FolderKind::Dir;

    if !should_retry {
        assert_eq!(attempts.get(), 1, "must not retry when gating rejects");
        assert_eq!(sleeps.get(), 0, "must not sleep when gating rejects");
        let expected = if initial_ok {
            Ok(Ok(10u8))
        } else if initial_refused {
            Ok(Err(1u8))
        } else {
            Ok(Err(2u8))
        };
        assert_eq!(result, expected);
        return;
    }

    assert!(attempts.get() <= 5, "retries must be bounded");
    if cancel_at == 0 {
        assert_eq!(
            result,
            Err(WaitCancelled),
            "already-cancelled retry_folder_rename must return WaitCancelled"
        );
        assert_eq!(
            sleeps.get(),
            0,
            "already-cancelled retry_folder_rename must not sleep"
        );
        assert_eq!(attempts.get(), 1);
    } else if cancel_at > 4 && succeed_at > 4 {
        assert_eq!(
            result,
            Ok(Err(1u8)),
            "budget exhaustion (Pause::Spent) must return the last refused error"
        );
        assert_eq!(
            sleeps.get(),
            4,
            "80ms budget executes 4 sleeps (10+20+40+10)"
        );
    }
}
