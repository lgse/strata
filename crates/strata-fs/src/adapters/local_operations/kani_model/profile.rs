// SPDX-License-Identifier: MIT

//! Mount quirk profiles, adversary configuration, and step-observer interface
//! for the shared Kani filesystem model.

use rustix::fs::FileType;

use super::state::{KSlot, KState};
use crate::services::InodeNumbers;

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
pub(in crate::adapters::local_operations) enum KNoReplace {
    Supported,
    Enosys,
    Eopnotsupp,
    Einval,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
pub(in crate::adapters::local_operations) enum KHardLinks {
    Supported,
    Unsupported,
    RefusedForSourceOnly,
    BrokenIdentity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
pub(in crate::adapters::local_operations) enum KOverEmptyDir {
    Supported,
    NotEmpty,
    Eperm,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
pub(in crate::adapters::local_operations) enum KInodeNumbers {
    Kept,
    Renewed,
    Unknown,
}

impl KInodeNumbers {
    pub(in crate::adapters::local_operations) fn into_numbers(self) -> InodeNumbers {
        match self {
            Self::Kept => InodeNumbers::Kept,
            Self::Renewed => InodeNumbers::Renewed,
            Self::Unknown => InodeNumbers::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
pub(in crate::adapters::local_operations) enum KKind {
    File,
    Dir,
    Symlink,
}

impl KKind {
    pub(in crate::adapters::local_operations) fn to_file_type(self) -> FileType {
        match self {
            Self::File => FileType::RegularFile,
            Self::Dir => FileType::Directory,
            Self::Symlink => FileType::Symlink,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
pub(in crate::adapters::local_operations) enum KOwner {
    UserSource,
    UserPreexistingTarget,
    AdversaryArrival,
    AdversaryReplacedSource,
    StrataPlaceholder,
    StrataOriginals,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
#[allow(dead_code)]
pub(in crate::adapters::local_operations) enum KExchange {
    Supported,
    Unsupported,
    Denied,
}

#[derive(Clone, Copy, Debug, kani::Arbitrary)]
pub(in crate::adapters::local_operations) struct KMountProfile {
    pub no_replace: KNoReplace,
    pub hard_links: KHardLinks,
    pub over_empty_dir: KOverEmptyDir,
    pub inode_numbers: KInodeNumbers,
    pub birth_times: bool,
    pub reuse_freed_ino: bool,
    pub renames_folders_in_steps: bool,
}

/// Opt-in mount quirks beyond the core [`KMountProfile`].
///
/// Defaults are deterministic and off so existing `placement::place` harnesses
/// do not grow their symbolic state space.
#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KExtraProfile {
    pub made_up_births: bool,
    pub renew_ino_on_rename: bool,
    pub exchange: KExchange,
    pub exchange_fs_allowed: bool,
    pub case_insensitive: bool,
    pub alias_distinct_ino: bool,
    pub stale_alias_cache: bool,
    pub real_probe: bool,
    pub readonly_dir_refuses_move: bool,
    pub remove_originals_fails: bool,
    pub stat_io_error: bool,
    pub stat_io_error_non_final_only: bool,
    pub race_probe_mutation: bool,
    pub refuse_rename_over_file: bool,
    pub race_parked_swap: bool,
    pub race_from_arrival: bool,
    pub stale_to_cache: bool,
}

impl Default for KExtraProfile {
    fn default() -> Self {
        Self {
            made_up_births: false,
            renew_ino_on_rename: false,
            exchange: KExchange::Supported,
            exchange_fs_allowed: false,
            case_insensitive: false,
            alias_distinct_ino: false,
            stale_alias_cache: false,
            real_probe: false,
            readonly_dir_refuses_move: false,
            remove_originals_fails: false,
            stat_io_error: false,
            stat_io_error_non_final_only: false,
            race_probe_mutation: false,
            refuse_rename_over_file: false,
            race_parked_swap: false,
            race_from_arrival: false,
            stale_to_cache: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KAdversary {
    pub fault_budget: u8,
    pub race_target_arrival: bool,
    pub race_placeholder_mutation: bool,
    pub race_source_swap: bool,
    pub lost_reply: bool,
    pub unlink_io_error: bool,
}

/// Combined mount and adversary configuration for [`super::KaniFs`].
#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KConfig {
    pub profile: KMountProfile,
    pub extra: KExtraProfile,
    pub adversary: KAdversary,
}

/// Initial filesystem layout for [`super::KaniFs::new`].
#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KInitial {
    pub source_kind: FileType,
    pub preexisting_target: Option<FileType>,
    pub into_itself: bool,
    pub extra_hardlink: bool,
    pub source_mode: Option<u32>,
    pub source_dir_non_empty: bool,
}

impl Default for KInitial {
    fn default() -> Self {
        Self {
            source_kind: FileType::RegularFile,
            preexisting_target: None,
            into_itself: false,
            extra_hardlink: false,
            source_mode: None,
            source_dir_non_empty: false,
        }
    }
}

/// Step metadata delivered to a [`StepObserver`] after every mutating syscall.
#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KStepEvent {
    pub destroyed: Option<KSlot>,
    pub is_reserved_rename: bool,
    pub is_unlink_toctou: bool,
    pub chmod_canon: Option<u8>,
}

impl KStepEvent {
    pub(super) const fn none() -> Self {
        Self {
            destroyed: None,
            is_reserved_rename: false,
            is_unlink_toctou: false,
            chmod_canon: None,
        }
    }
}

/// Per-step invariant checker plugged into [`super::KaniFs`].
pub(in crate::adapters::local_operations) trait StepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent);
}

#[derive(Clone, Copy, Debug, Default)]
#[allow(dead_code)]
pub(in crate::adapters::local_operations) struct NoopObserver;

impl StepObserver for NoopObserver {
    fn on_step(&self, _state: &KState, _event: KStepEvent) {}
}
