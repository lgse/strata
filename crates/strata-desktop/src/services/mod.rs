// SPDX-License-Identifier: MIT

pub mod extras;
mod install_source;
pub mod integration_catalog;
pub mod package_manager;
mod release_channel;
pub mod templates;
#[cfg(feature = "online")]
pub mod update_check;
#[cfg(not(feature = "online"))]
#[path = "update_check_stub.rs"]
pub mod update_check;
#[cfg(feature = "online")]
mod update_install;
#[cfg(not(feature = "online"))]
#[path = "update_install_stub.rs"]
mod update_install;
mod update_types;

pub(crate) use strata_fs::services::*;

pub use install_source::{InstallSource, ManagedInstall, Provider};
pub use install_source::{ensure_self_managed, installed_executable};
pub use release_channel::{BuildKind, Channel, Version};
pub use update_check::{
    ReleaseChoice, ReleaseMetadata, ReleaseNotes, UpdateCheck, check_for_updates,
    fetch_release_notes, fetch_releases, resolve_release_commit,
};
pub use update_install::{
    InstallCancel, InstallRequest, UpdateInstall, UpdateMethod, install_update, rollback_path,
    update_method,
};
