// SPDX-License-Identifier: MIT

//! Public updater types shared between the online updater and the offline stubs.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use super::{DocumentBlock, release_channel::BuildKind};

pub(super) const RELEASES_URL: &str = "https://github.com/lgse/strata/releases";

impl BuildKind {
    /// The build kind's name in the app language, for display.
    pub fn localized_label(self) -> String {
        crate::i18n::tr(match self {
            BuildKind::Stable => "Stable",
            BuildKind::Nightly => "build_kind.nightly",
            BuildKind::Alpha => "Alpha",
            BuildKind::Beta => "Beta",
            BuildKind::Rc => "Release candidate",
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseMetadata {
    /// The full, prerelease-bearing version for display, e.g. `0.5.0-rc.1`.
    pub version: String,
    pub url: String,
    pub notes: String,
    pub note_blocks: Vec<DocumentBlock>,
    pub kind: BuildKind,
    /// The exact tag as published on GitHub, e.g. `v0.5.0-rc.1`.
    pub tag: String,
    pub published_at: Option<String>,
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one result per background check, not stored in bulk"
)]
pub enum UpdateCheck {
    UpToDate,
    Available {
        release: ReleaseMetadata,
        install: InstallRequest,
    },
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseChoice {
    pub release: ReleaseMetadata,
    pub install: InstallRequest,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReleaseNotes {
    Found(ReleaseMetadata),
    Unavailable { url: String },
    Failed { message: String, url: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateMethod {
    InPlace,
    Aur,
    Omarchy,
    Pacman,
    /// A package Strata cannot update or start an update for: it only reports a release.
    Notify,
}

impl UpdateMethod {
    pub fn is_package_managed(self) -> bool {
        self != Self::InPlace
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateInstall {
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    Verifying,
    Installing,
    /// Cancellation is no longer possible.
    Finalizing,
    Installed,
    Cancelled,
    Failed(String),
}

const INSTALL_OPEN: u8 = 0;
const INSTALL_CANCELLED: u8 = 1;
const INSTALL_COMMITTED: u8 = 2;

/// Cancellation and commitment to replacement are mutually exclusive.
#[derive(Clone, Debug, Default)]
pub struct InstallCancel(Arc<AtomicU8>);

impl InstallCancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns false if replacement is already committed and cannot stop.
    pub fn cancel(&self) -> bool {
        self.settle(INSTALL_CANCELLED)
    }

    /// Returns false if cancellation won the race; the binary must not be replaced.
    pub fn try_commit(&self) -> bool {
        self.settle(INSTALL_COMMITTED)
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) == INSTALL_CANCELLED
    }

    fn settle(&self, state: u8) -> bool {
        match self
            .0
            .compare_exchange(INSTALL_OPEN, state, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => true,
            Err(current) => current == state,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallRequest {
    pub tag: String,
    pub asset_name: String,
    pub advertised_url: String,
}

pub fn rollback_path(exe_dir: &Path) -> PathBuf {
    exe_dir.join(".strata-update-rollback")
}
