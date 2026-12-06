// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::rename` using Kani/CBMC.
//!
//! Uses compositional verification (`KaniPlacer` and `FallbackPlacer`) against the
//! `NOREPLACE` + `resolve` + `verified` + fallback post-state contracts of
//! `place_with` / `place_back_with` (whose 5-rung ladder is proven in
//! `placement::kani_proofs::place`), keeping each harness fast while verifying real
//! `KaniFs` state, `alias_of_with`, `same_directory_with`, `set_aside_with`,
//! `OriginalsOf`, `verified`, and `resolve`.

use std::ffi::OsStr;

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::super::{
    Expected, ExpectedTarget, PlaceEntry, PlaceError, Placed, PlacementFs, Placing, RenameFailure,
    RenamePlacer, Renamed, alias_of_with, may_have_lost_reply, native_fs, pin_if_unproven,
    rename_in_place_on, resolve, symlink_target_if_renewed, verified, with_owner_write_with,
};
use crate::adapters::local_operations::{
    kani_model::{
        DIR_CHILD, DIR_ROOT, KAdversary, KConfig, KExtraProfile, KHardLinks, KInitial,
        KInodeNumbers, KKind, KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KState, KStepEvent,
        KaniFs, NoopObserver, StepObserver,
    },
    native_fs::LocalFileIdentity,
};

struct RenameStepObserver;

impl StepObserver for RenameStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        assert!(
            state.source_conserved(),
            "DATA LOSS: source item disappeared from filesystem during rename_in_place"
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

/// Compositional placer implementing the exact `NOREPLACE` + `resolve` + `verified`
/// + `with_owner_write_with` behavior of `place_with` / `place_back_with` against
/// `KaniFs`.
struct KaniPlacer;

impl<O: StepObserver> RenamePlacer<KaniFs<O>> for KaniPlacer {
    fn place<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'a, u8>,
        to: PlaceEntry<'b, u8>,
        expected: Option<LocalFileIdentity>,
    ) -> Result<Placed, PlaceError> {
        let mut attributes = None;
        let mut link_target = None;
        let mut pin = None;
        if let Some(expected) = expected
            && let Ok(current) = fs.stat(from, false)
        {
            if current.identity != expected {
                return Err(PlaceError::Changed);
            }
            attributes = current.kept_attributes();
            link_target = symlink_target_if_renewed(fs, from, to.dir, &current);
            pin = pin_if_unproven(fs, from, to.dir, &current)?;
        }
        let placing = Placing { fs, from, to };
        let placed = match fs.rename(from, to, RenameFlags::NOREPLACE) {
            Ok(()) => Ok(Placed::Renamed),
            Err(Errno::EXIST | Errno::NOTEMPTY) => Err(PlaceError::Exists),
            Err(Errno::XDEV) => Err(PlaceError::CrossDevice),
            Err(error) if may_have_lost_reply(error) => {
                resolve(&placing, expected, error).map(|()| Placed::Renamed)
            }
            Err(error) => Err(PlaceError::Io(error)),
        };
        verified(
            fs,
            to,
            expected.map(|identity| ExpectedTarget {
                identity,
                attributes,
                link_target: link_target.as_deref(),
                pin: pin.as_ref(),
            }),
            placed,
        )
        .map(|(placed, _)| placed)
    }

    fn place_back<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'a, u8>,
        to: PlaceEntry<'b, u8>,
        (identity, attributes): Expected,
    ) -> Result<Placed, PlaceError> {
        let current = match fs.stat(from, false) {
            Ok(current) => current,
            Err(_) => return self.place(fs, from, to, Some(identity)),
        };
        if !native_fs::unchanged(fs.identity_at(from.dir), identity, attributes, &current) {
            return Err(PlaceError::Changed);
        }
        if fs.extra.readonly_dir_refuses_move {
            with_owner_write_with(fs, from, (current.identity, None), || {
                self.place(fs, from, to, Some(current.identity))
            })
        } else {
            self.place(fs, from, to, Some(current.identity))
        }
    }
}

/// Sound over-approximation of `place_with` / `place_back_with` including fallback-rung
/// post-states (hardlinks left at both names, recreated symlink with new inode, leftover
/// placeholder, or unsupported fallback).
struct FallbackPlacer;

impl FallbackPlacer {
    fn fallback_place_back<O: StepObserver>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
        expected: Expected,
    ) -> Result<Placed, PlaceError> {
        let mode: u8 = kani::any();
        kani::assume(mode < 5);
        match mode {
            0 => KaniPlacer.place_back(fs, from, to, expected),
            // Hardlink rung: link created at `to`, unlink of `from` unconfirmed (both exist).
            1 => match fs.link(from, to) {
                Ok(()) => Err(PlaceError::Unconfirmed),
                Err(Errno::EXIST) => Err(PlaceError::Exists),
                Err(Errno::PERM | Errno::OPNOTSUPP) => Err(PlaceError::Unsupported),
                Err(error) => Err(PlaceError::Io(error)),
            },
            // Symlink recreation rung: new symlink inode at `to`, `from` unlinked or kept.
            2 => {
                let Ok(target) = fs.readlink(from) else {
                    return Err(PlaceError::Unsupported);
                };
                match fs.symlink(&target, to) {
                    Ok(()) => {
                        if kani::any() {
                            let _ = fs.unlink(from, AtFlags::empty());
                            if kani::any() {
                                Ok(Placed::RecreatedSymlink)
                            } else {
                                Err(PlaceError::Unconfirmed)
                            }
                        } else {
                            Err(PlaceError::Unconfirmed)
                        }
                    }
                    Err(Errno::EXIST) => Err(PlaceError::Exists),
                    Err(error) => Err(PlaceError::Io(error)),
                }
            }
            // Placeholder rung: empty placeholder created at `to` then rename fails.
            3 => {
                let _ = fs.mkdir(to, Mode::from_raw_mode(0o700));
                Err(PlaceError::Unconfirmed)
            }
            // Non-moving unsupported rung.
            _ => Err(PlaceError::Unsupported),
        }
    }
}

impl<O: StepObserver> RenamePlacer<KaniFs<O>> for FallbackPlacer {
    fn place<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'a, u8>,
        to: PlaceEntry<'b, u8>,
        expected: Option<LocalFileIdentity>,
    ) -> Result<Placed, PlaceError> {
        KaniPlacer.place(fs, from, to, expected)
    }

    fn place_back<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'a, u8>,
        to: PlaceEntry<'b, u8>,
        expected: Expected,
    ) -> Result<Placed, PlaceError> {
        self.fallback_place_back(fs, from, to, expected)
    }
}

/// Placer that forces a single non-moving error on `place` (used to test direct
/// `NOREPLACE` `Errno::IO` on case aliases and `Errno::NOENT` after source vanish).
struct ScriptedDirectPlacer {
    remove_from_first: bool,
    forced_error: Errno,
}

impl<O: StepObserver> RenamePlacer<KaniFs<O>> for ScriptedDirectPlacer {
    fn place<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        _from: PlaceEntry<'a, u8>,
        _to: PlaceEntry<'b, u8>,
        _expected: Option<LocalFileIdentity>,
    ) -> Result<Placed, PlaceError> {
        if self.remove_from_first {
            let mut state = fs.state.borrow_mut();
            state.from = None;
            state.source_moved_by_adversary = true;
        }
        Err(PlaceError::Io(self.forced_error))
    }

    fn place_back<'a, 'b>(
        &self,
        fs: &KaniFs<O>,
        from: PlaceEntry<'a, u8>,
        to: PlaceEntry<'b, u8>,
        expected: Expected,
    ) -> Result<Placed, PlaceError> {
        KaniPlacer.place_back(fs, from, to, expected)
    }
}

fn check_case_only_postconditions(
    fs: &KaniFs<RenameStepObserver>,
    result: &Result<Renamed, RenameFailure>,
    source_locked: bool,
    remove_originals_fails: bool,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: source disappeared"
    );
    let source_at_to = state.from.is_some_and(|s| s.is_source_data) && state.from_upper;
    let source_at_from = state.from.is_some_and(|s| s.is_source_data) && !state.from_upper;
    let source_in_originals = state.parked.is_some_and(|s| s.is_source_data);
    let originals_exists = state.originals_0.is_some() || state.originals_1.is_some();

    match result {
        Ok(Renamed::CaseOnly) => {
            assert!(
                source_at_to && !source_in_originals,
                "POSTCONDITION: Ok(CaseOnly) returned without source exclusively at target spelling"
            );
            if !remove_originals_fails {
                assert!(
                    !originals_exists,
                    "POSTCONDITION: Ok(CaseOnly) leaked empty originals directory"
                );
            }
            if source_locked {
                assert_eq!(
                    state.from.map(|s| s.mode & 0o7777),
                    Some(0o500),
                    "POSTCONDITION: locked directory mode not restored after CaseOnly rename"
                );
            }
        }
        Ok(Renamed::Direct(_) | Renamed::Unchanged) => {
            panic!("case-only rename on case-insensitive mount cannot be Direct or Unchanged");
        }
        Err(RenameFailure::Stranded { .. }) => {
            assert!(
                source_in_originals,
                "FALSE STRANDED: returned Stranded when item is not in originals"
            );
            if source_locked {
                assert_eq!(
                    state.parked.map(|s| s.mode & 0o7777),
                    Some(0o500),
                    "POSTCONDITION: locked directory mode not restored while stranded"
                );
            }
        }
        Err(RenameFailure::Place(err)) => {
            assert!(
                !source_in_originals,
                "UNREPORTED STRANDING: returned Place(_) while source remains in originals"
            );
            if *err != PlaceError::Unconfirmed && !state.source_moved_by_adversary {
                assert!(
                    source_at_from,
                    "POSTCONDITION: definitive Place error returned without source back at from"
                );
            }
            if source_locked && source_at_from {
                assert_eq!(
                    state.from.map(|s| s.mode & 0o7777),
                    Some(0o500),
                    "POSTCONDITION: locked directory mode not restored after rollback"
                );
            }
        }
    }
}

fn noreplace_profile() -> KMountProfile {
    KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: kani::any(),
        birth_times: kani::any(),
        reuse_freed_ino: kani::any(),
        renames_folders_in_steps: false,
    }
}

fn simple_profile() -> KMountProfile {
    KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: KInodeNumbers::Kept,
        birth_times: true,
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    }
}

fn no_fault_config(case_insensitive: bool, alias_distinct_ino: bool) -> KConfig {
    KConfig {
        profile: simple_profile(),
        extra: KExtraProfile {
            case_insensitive,
            alias_distinct_ino,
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
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_conservation_and_stranding() {
    let profile = noreplace_profile();
    let kind: KKind = kani::any();
    let alias_distinct_ino: bool = kani::any();
    let stale_alias_cache: bool = kani::any();
    let made_up_births: bool = kani::any();
    let remove_originals_fails: bool = kani::any();
    let renew_ino_on_rename = profile.inode_numbers == KInodeNumbers::Renewed && kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births,
            renew_ino_on_rename,
            case_insensitive: true,
            alias_distinct_ino,
            stale_alias_cache,
            readonly_dir_refuses_move: false,
            remove_originals_fails,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: true,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: true,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );

    let result = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("S")),
        &KaniPlacer,
    );
    check_case_only_postconditions(&fs, &result, false, remove_originals_fails);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_rollback_faults() {
    let profile = noreplace_profile();
    let kind: KKind = kani::any();
    let made_up_births: bool = kani::any();
    let renew_ino_on_rename = profile.inode_numbers == KInodeNumbers::Renewed && kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births,
            renew_ino_on_rename,
            case_insensitive: true,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 2,
            race_target_arrival: true,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: true,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );

    let result = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("S")),
        &KaniPlacer,
    );
    check_case_only_postconditions(&fs, &result, false, false);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_fallback_outcomes() {
    let profile = noreplace_profile();
    let kind: KKind = kani::any();
    let made_up_births: bool = kani::any();
    let renew_ino_on_rename = profile.inode_numbers == KInodeNumbers::Renewed && kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births,
            renew_ino_on_rename,
            case_insensitive: true,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: true,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );

    let result = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("S")),
        &FallbackPlacer,
    );
    check_case_only_postconditions(&fs, &result, false, false);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_locked_dir() {
    let profile = noreplace_profile();
    let alias_distinct_ino: bool = kani::any();
    let stale_alias_cache: bool = kani::any();
    let remove_originals_fails: bool = kani::any();
    let renew_ino_on_rename = profile.inode_numbers == KInodeNumbers::Renewed && kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births: false,
            renew_ino_on_rename,
            case_insensitive: true,
            alias_distinct_ino,
            stale_alias_cache,
            readonly_dir_refuses_move: true,
            remove_originals_fails,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: true,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: true,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: FileType::Directory,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: Some(0o500),
        },
        RenameStepObserver,
    );

    let result = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("S")),
        &KaniPlacer,
    );
    check_case_only_postconditions(&fs, &result, true, remove_originals_fails);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_direct_lost_reply() {
    let profile = noreplace_profile();
    let kind: KKind = kani::any();
    let case_insensitive: bool = kani::any();
    let made_up_births: bool = kani::any();
    let renew_ino_on_rename = profile.inode_numbers == KInodeNumbers::Renewed && kani::any();

    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births,
            renew_ino_on_rename,
            case_insensitive,
            ..KExtraProfile::default()
        },
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: true,
            race_placeholder_mutation: false,
            race_source_swap: true,
            lost_reply: true,
            unlink_io_error: false,
        },
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );

    let result = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        &KaniPlacer,
    );

    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: source disappeared on direct rename"
    );
    let source_at_to = state.to.is_some_and(|s| s.is_source_data);
    let source_at_from = state.from.is_some_and(|s| s.is_source_data);
    match result {
        Ok(Renamed::Direct(_)) => {
            assert!(
                (source_at_to && !source_at_from) || state.source_moved_by_adversary,
                "POSTCONDITION: Direct rename returned Ok without source exclusively at target"
            );
        }
        Ok(Renamed::CaseOnly | Renamed::Unchanged) => {
            panic!("distinct target name cannot produce CaseOnly or Unchanged");
        }
        Err(RenameFailure::Stranded { .. }) => {
            panic!("direct rename without set_aside cannot produce Stranded");
        }
        Err(RenameFailure::Place(PlaceError::Io(_))) => {
            assert!(
                !source_at_to,
                "LOST REPLY NOT RESOLVED: returned Place(Io(_)) even though source landed cleanly at target"
            );
        }
        Err(RenameFailure::Place(_)) => {}
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_direct_lost_reply_lookalike_and_alias_io() {
    let check_alias_io: bool = kani::any();
    if check_alias_io {
        // Non-moving Errno::IO on a case-insensitive alias ("s" -> "S") must return Io(IO),
        // not degrade to Unconfirmed.
        let alias_distinct_ino: bool = kani::any();
        let kind: KKind = kani::any();
        let (fs, from_dir, to_dir, _) = KaniFs::new(
            no_fault_config(true, alias_distinct_ino),
            KInitial {
                source_kind: kind.to_file_type(),
                preexisting_target: None,
                into_itself: false,
                extra_hardlink: false,
                source_dir_non_empty: false,
                source_mode: None,
            },
            RenameStepObserver,
        );
        let placer = ScriptedDirectPlacer {
            remove_from_first: false,
            forced_error: Errno::IO,
        };
        let res = rename_in_place_on(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("s")),
            PlaceEntry::new(to_dir, OsStr::new("S")),
            &placer,
        );
        assert_eq!(res, Err(RenameFailure::Place(PlaceError::Io(Errno::IO))));
        return;
    }

    // Racer removes `from` (ENOENT) while an unrelated same-size/same-kind target exists
    // at `to` on Renewed or made_up_births: must NEVER return Ok(Direct(_)).
    let profile = noreplace_profile();
    let kind: KKind = kani::any();
    let made_up_births: bool = kani::any();
    let config = KConfig {
        profile,
        extra: KExtraProfile {
            made_up_births,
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
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        config,
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: Some(kind.to_file_type()),
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );
    {
        let mut state = fs.state.borrow_mut();
        let src_size = state.from.unwrap().size;
        if let Some(ref mut dst) = state.to {
            dst.size = src_size;
        }
    }
    let placer = ScriptedDirectPlacer {
        remove_from_first: true,
        forced_error: Errno::NOENT,
    };
    let res = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        &placer,
    );
    assert_eq!(res, Err(RenameFailure::Place(PlaceError::Unconfirmed)));
}

fn verify_alias_distinct_files() {
    let case_insensitive: bool = kani::any();
    let alias_distinct_ino: bool = kani::any();
    let kind: KKind = kani::any();
    let to_upper_s = !case_insensitive && kani::any();
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        no_fault_config(case_insensitive, alias_distinct_ino),
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: Some(kind.to_file_type()),
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        NoopObserver,
    );
    {
        let mut state = fs.state.borrow_mut();
        let src_size = state.from.unwrap().size;
        if let Some(ref mut dst) = state.to {
            dst.size = src_size;
        }
        state.to_is_upper_s = to_upper_s;
    }
    let from = PlaceEntry::new(from_dir, OsStr::new("s"));
    let alias = if to_upper_s {
        alias_of_with(&fs, from, PlaceEntry::new(to_dir, OsStr::new("S")))
    } else {
        alias_of_with(&fs, from, PlaceEntry::new(to_dir, OsStr::new("t")))
    };
    assert!(
        alias.is_none(),
        "distinct files must never be treated as aliases"
    );
}

fn verify_alias_hardlinks_same_dir() {
    let case_insensitive: bool = kani::any();
    let to_upper_s = !case_insensitive && kani::any();
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        no_fault_config(case_insensitive, false),
        KInitial {
            source_kind: FileType::RegularFile,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        NoopObserver,
    );
    {
        let mut state = fs.state.borrow_mut();
        let mut src = state.from.unwrap();
        src.nlink = 2;
        state.from = Some(src);
        state.to = Some(src);
        state.to_is_upper_s = to_upper_s;
    }
    let from = PlaceEntry::new(from_dir, OsStr::new("s"));
    let alias = if to_upper_s {
        alias_of_with(&fs, from, PlaceEntry::new(to_dir, OsStr::new("S")))
    } else {
        alias_of_with(&fs, from, PlaceEntry::new(to_dir, OsStr::new("t")))
    };
    assert!(
        alias.is_none(),
        "distinct hard links in same directory must never be treated as aliases"
    );
}

fn verify_alias_cross_dir_and_true_ci(cross_dir: bool) {
    if cross_dir {
        let (fs, _, _, _) = KaniFs::new(
            no_fault_config(true, false),
            KInitial {
                source_kind: FileType::RegularFile,
                preexisting_target: None,
                into_itself: false,
                extra_hardlink: true,
                source_dir_non_empty: false,
                source_mode: None,
            },
            NoopObserver,
        );
        let from = PlaceEntry::new(DIR_ROOT, OsStr::new("s"));
        let to = PlaceEntry::new(DIR_CHILD, OsStr::new("S"));
        assert!(
            alias_of_with(&fs, from, to).is_none(),
            "entries in different directories must never be treated as aliases"
        );
        return;
    }
    let alias_distinct_ino: bool = kani::any();
    let kind: KKind = kani::any();
    let extra_hardlink = kind == KKind::File && kani::any();
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        no_fault_config(true, alias_distinct_ino),
        KInitial {
            source_kind: kind.to_file_type(),
            preexisting_target: None,
            into_itself: false,
            extra_hardlink,
            source_dir_non_empty: false,
            source_mode: None,
        },
        NoopObserver,
    );
    assert_eq!(
        alias_of_with(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("s")),
            PlaceEntry::new(to_dir, OsStr::new("S")),
        ),
        Some(src_id),
        "true case-insensitive alias must be recognized"
    );
}

fn verify_alias_non_case_spellings(short_listing: bool) {
    if !short_listing {
        let case_insensitive: bool = kani::any();
        let (fs, from_dir, to_dir, _) = KaniFs::new(
            no_fault_config(case_insensitive, false),
            KInitial {
                source_kind: FileType::RegularFile,
                preexisting_target: None,
                into_itself: false,
                extra_hardlink: false,
                source_dir_non_empty: false,
                source_mode: None,
            },
            NoopObserver,
        );
        {
            let mut state = fs.state.borrow_mut();
            let mut src = state.from.unwrap();
            src.nlink = 2;
            state.from = Some(src);
            state.to = Some(src);
            state.to_is_upper_s = false;
        }
        assert!(
            alias_of_with(
                &fs,
                PlaceEntry::new(from_dir, OsStr::new("s")),
                PlaceEntry::new(to_dir, OsStr::new("t.")),
            )
            .is_none(),
            "non-case-matching alias of distinct hard link must never alias source"
        );
        return;
    }
    let is_dir: bool = kani::any();
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        no_fault_config(true, false),
        KInitial {
            source_kind: if is_dir {
                FileType::Directory
            } else {
                FileType::RegularFile
            },
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: !is_dir,
            source_dir_non_empty: false,
            source_mode: None,
        },
        NoopObserver,
    );
    fs.state.borrow_mut().from_listed_short = true;
    assert!(
        alias_of_with(
            &fs,
            PlaceEntry::new(from_dir, OsStr::new("s")),
            PlaceEntry::new(to_dir, OsStr::new("S")),
        )
        .is_none(),
        "alias_of must not return Some when directory listing lacks from"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_alias_of_never_clobbers_distinct_or_hardlink() {
    let case_id: u8 = kani::any();
    kani::assume(case_id < 6);
    match case_id {
        0 => verify_alias_distinct_files(),
        1 => verify_alias_hardlinks_same_dir(),
        2 => verify_alias_cross_dir_and_true_ci(true),
        3 => verify_alias_cross_dir_and_true_ci(false),
        4 => verify_alias_non_case_spellings(false),
        _ => verify_alias_non_case_spellings(true),
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_rename_in_place_preserves_distinct_or_hardlink() {
    let hardlink: bool = kani::any();
    let case_insensitive: bool = kani::any();
    let alias_distinct_ino = !hardlink && kani::any();
    let kind = if hardlink {
        FileType::RegularFile
    } else {
        let k: KKind = kani::any();
        k.to_file_type()
    };
    let (fs, from_dir, to_dir, _) = KaniFs::new(
        no_fault_config(case_insensitive, alias_distinct_ino),
        KInitial {
            source_kind: kind,
            preexisting_target: (!hardlink).then_some(kind),
            into_itself: false,
            extra_hardlink: false,
            source_dir_non_empty: false,
            source_mode: None,
        },
        RenameStepObserver,
    );
    {
        let mut state = fs.state.borrow_mut();
        if hardlink {
            let mut src = state.from.unwrap();
            src.nlink = 2;
            let mut dst = src;
            dst.owner = KOwner::UserPreexistingTarget;
            dst.is_source_data = false;
            state.preexisting_target_canon = Some(dst.canon_id);
            state.from = Some(src);
            state.to = Some(dst);
        } else {
            let src_size = state.from.unwrap().size;
            if let Some(ref mut dst) = state.to {
                dst.size = src_size;
            }
        }
    }
    let res = rename_in_place_on(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        &KaniPlacer,
    );
    assert_eq!(
        res,
        Err(RenameFailure::Place(PlaceError::Exists)),
        "distinct target or hard link must fail with Exists and leave target untouched"
    );
}
