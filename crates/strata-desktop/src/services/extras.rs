// SPDX-License-Identifier: MIT

//! Community plugins and integrations from <https://github.com/lgse/strata-extras>.
//!
//! That repository publishes an [`Index`] of its entries with each release. Installing one
//! downloads its files at the commit the index names, and refuses them unless every file has
//! the hash the index gives. [`plugins`] and [`integrations`] install the files, and keep the
//! version an update replaces so it can be restored.
//!
//! Nobody who has not opened Browse contacts the repository: [`updates::check`] does so only
//! once an entry from it is installed.

mod cache;
mod download;
mod index;
pub mod integrations;
pub mod moved;
pub mod plugins;
pub mod updates;
mod version;

pub use cache::IndexCache;
pub use download::{ExtrasError, ExtrasSource};
pub use index::{Entry, Index, IntegrationInfo, Kind, PluginInfo, Removed};
pub use version::EntryVersion;
