// SPDX-License-Identifier: MIT

//! Safety invariants verified at every step and at termination of `placement::place`.
//!
//! Each invariant corresponds to a guarantee in `docs/filesystem-compatibility.md`.

use std::{collections::BTreeSet, ffi::OsStr};

use rustix::fs::FileType;

use super::model::{FsSnapshot, StepOutcome};
use crate::adapters::local_operations::placement::{PlaceError, Placed};

/// Ground-truth facts about the initial filesystem state before `place` ran.
#[derive(Clone, Debug)]
pub(super) struct InitialFacts {
    pub from_name: String,
    pub to_name: String,
    pub source_tag: u64,
    pub source_kind: FileType,
    pub source_symlink_target: Option<String>,
    pub preexisting_target_tag: Option<u64>,
    pub into_itself: bool,
    pub allow_reserved_name_window: bool,
    /// When `true`, `place` was called with `expected = Some(source_identity)`.
    pub expected_known: bool,
}

/// Summary of every violation or documented residual-window hit observed in a run.
#[derive(Clone, Debug, Default)]
pub(super) struct RunAudit {
    pub violations: Vec<String>,
    pub documented_reserved_window_hits: usize,
    pub documented_unlink_toctou_hits: usize,
}

impl RunAudit {
    pub(super) fn check_step(
        &mut self,
        initial: &InitialFacts,
        before: &FsSnapshot,
        after: &FsSnapshot,
        step: &StepOutcome,
    ) {
        self.check_source_conservation(initial, after, &step.label);
        self.check_preexisting_target(initial, after, &step.label);
        self.check_concurrent_arrivals(initial, before, after, step);
        self.check_probe_isolation(initial, before, after, step);
    }

    pub(super) fn check_postcondition(
        &mut self,
        initial: &InitialFacts,
        final_state: &FsSnapshot,
        result: Result<Placed, PlaceError>,
        adversary_moved_source: bool,
        adversary_touched_to_after_commit: bool,
    ) {
        self.check_source_conservation(initial, final_state, "final");
        self.check_preexisting_target(initial, final_state, "final");

        if initial.preexisting_target_tag.is_some() && result.is_ok() {
            self.violations.push(format!(
                "preexisting target existed at `{}` but place returned {result:?}",
                initial.to_name
            ));
        }

        if initial.into_itself && result.is_ok() {
            self.violations.push(format!(
                "moving directory into itself succeeded with {result:?}"
            ));
        }

        if let Ok(placed) = result {
            self.check_ok_postcondition(
                initial,
                final_state,
                placed,
                adversary_moved_source,
                adversary_touched_to_after_commit,
            );
        }
    }

    fn check_source_conservation(&mut self, initial: &InitialFacts, snap: &FsSnapshot, at: &str) {
        if snap.source_moved_by_adversary {
            return;
        }
        let conserved = if initial.source_kind == FileType::Symlink {
            snap.has_tag(initial.source_tag)
                || initial
                    .source_symlink_target
                    .as_deref()
                    .is_some_and(|target| snap.has_symlink_to(target))
        } else {
            snap.has_tag(initial.source_tag)
        };
        if !conserved {
            self.violations.push(format!(
                "DATA LOSS [{at}]: source tag {} ({:?}) disappeared from filesystem",
                initial.source_tag, initial.source_kind
            ));
        }
    }

    fn check_preexisting_target(&mut self, initial: &InitialFacts, snap: &FsSnapshot, at: &str) {
        let Some(target_tag) = initial.preexisting_target_tag else {
            return;
        };
        if !snap.entry_has_tag(&initial.to_name, target_tag) {
            self.violations.push(format!(
                "DATA LOSS [{at}]: preexisting target tag {target_tag} at `{}` was altered or removed",
                initial.to_name
            ));
        }
    }

    fn check_concurrent_arrivals(
        &mut self,
        initial: &InitialFacts,
        before: &FsSnapshot,
        after: &FsSnapshot,
        step: &StepOutcome,
    ) {
        let before_tags: BTreeSet<u64> = before.arrival_tags();
        let after_tags: BTreeSet<u64> = after.arrival_tags();
        for lost_tag in before_tags.difference(&after_tags) {
            if step.is_adversary_action {
                continue;
            }
            if step.is_documented_reserved_rename && initial.allow_reserved_name_window {
                self.documented_reserved_window_hits += 1;
                continue;
            }
            if step.is_documented_unlink_toctou {
                self.documented_unlink_toctou_hits += 1;
                continue;
            }
            self.violations.push(format!(
                "DATA LOSS [{}]: concurrent arrival tag {lost_tag} was overwritten/unlinked by Strata",
                step.label
            ));
        }
    }

    fn check_probe_isolation(
        &mut self,
        initial: &InitialFacts,
        before: &FsSnapshot,
        after: &FsSnapshot,
        step: &StepOutcome,
    ) {
        if !step.is_probe_op {
            return;
        }
        let from_before = before.entry_tag(&initial.from_name);
        let from_after = after.entry_tag(&initial.from_name);
        let to_before = before.entry_tag(&initial.to_name);
        let to_after = after.entry_tag(&initial.to_name);
        if from_before != from_after || to_before != to_after {
            self.violations.push(format!(
                "PROBE INTERFERENCE [{}]: probe mutated `{}` or `{}`",
                step.label, initial.from_name, initial.to_name
            ));
        }
    }

    fn check_ok_postcondition(
        &mut self,
        initial: &InitialFacts,
        final_state: &FsSnapshot,
        placed: Placed,
        adversary_moved_source: bool,
        adversary_touched_to_after_commit: bool,
    ) {
        if adversary_touched_to_after_commit {
            return;
        }
        let to_has_source = if placed == Placed::RecreatedSymlink {
            initial
                .source_symlink_target
                .as_deref()
                .is_some_and(|target| final_state.entry_is_symlink_to(&initial.to_name, target))
        } else {
            final_state.entry_has_tag(&initial.to_name, initial.source_tag)
        };
        if !to_has_source && !(adversary_moved_source && !initial.expected_known) {
            self.violations.push(format!(
                "POSTCONDITION [Ok({placed:?})]: `{}` does not hold source tag {} (final entry={:?})",
                initial.to_name,
                initial.source_tag,
                final_state.entry_summary(&initial.to_name),
            ));
        }
        if !adversary_moved_source
            && final_state.entry_has_tag(&initial.from_name, initial.source_tag)
            && !same_name_no_op(initial)
        {
            self.violations.push(format!(
                "POSTCONDITION [Ok({placed:?})]: source tag {} still remains at `{}`",
                initial.source_tag, initial.from_name
            ));
        }
    }
}

fn same_name_no_op(initial: &InitialFacts) -> bool {
    OsStr::new(&initial.from_name) == OsStr::new(&initial.to_name)
}
