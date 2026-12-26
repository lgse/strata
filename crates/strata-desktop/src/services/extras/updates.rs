// SPDX-License-Identifier: MIT

//! Which installed entries have an update, and installing the ones that need no decision.

use std::path::PathBuf;

use super::{ExtrasError, ExtrasSource, Index, IndexCache, integrations, plugins};

/// Where entries are installed.
#[derive(Clone, Debug)]
pub struct Places {
    pub plugins: PathBuf,
    pub providers: Option<PathBuf>,
}

/// A newer version of an installed entry that this Strata can run and that the user did not
/// go back from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub plugin: bool,
    pub id: String,
    /// Tells this update from a later one of the same entry.
    pub release: String,
    /// Installing it would replace files the user edited.
    pub modified: bool,
    /// It asks for permissions the installed version does not have.
    pub asks_more: bool,
}

impl Update {
    /// Whether installing it needs the user to decide about edits or permissions.
    pub fn needs_decision(&self) -> bool {
        self.modified || self.asks_more
    }
}

/// What [`check`] found.
#[derive(Clone, Debug)]
pub struct Check {
    pub index: Index,
    /// The updates still to install.
    pub updates: Vec<Update>,
    /// Whether plugins were updated.
    pub installed: bool,
}

impl Places {
    fn is_empty(&self) -> bool {
        let integrations = |root: &PathBuf| integrations::installed(root).is_empty();
        plugins::installed_ids(&self.plugins).is_empty()
            && self.providers.as_ref().is_none_or(integrations)
    }

    pub fn updates(&self, index: &Index) -> Vec<Update> {
        let plugins = plugins::installed_ids(&self.plugins)
            .into_iter()
            .filter_map(|id| plugins::update_of(&self.plugins, index.plugin(&id)?));
        let integrations = self
            .providers
            .iter()
            .flat_map(|root| integrations::installed(root))
            .filter_map(|found| {
                let entry = index.integration(&found.entry.id)?;
                let release = entry.fingerprint();
                let offered = entry.supported
                    && release != found.fingerprint
                    && found.skipped.as_ref() != Some(&release);
                offered.then_some(Update {
                    plugin: false,
                    id: found.entry.id,
                    release,
                    modified: found.modified,
                    asks_more: false,
                })
            });
        plugins.chain(integrations).collect()
    }
}

/// Downloads the index and compares the installed entries with it. `None`, without contacting
/// the repository, if nothing is installed from it. With `install_plugins`, also installs the
/// plugin updates that need no decision; an integration always waits for the user, because it
/// is not sandboxed. Blocks on the network.
pub fn check(
    places: &Places,
    (source, cache): (&ExtrasSource, &IndexCache),
    install_plugins: bool,
) -> Option<Result<Check, ExtrasError>> {
    if places.is_empty() {
        return None;
    }
    let index = match cache.refresh(source) {
        Ok(index) => index,
        Err(error) => return Some(Err(error)),
    };
    let mut updates = places.updates(&index);
    let found = updates.len();
    if install_plugins {
        updates.retain(|update| !install_unattended(places, (source, &index), update));
    }
    Some(Ok(Check {
        installed: updates.len() < found,
        index,
        updates,
    }))
}

fn install_unattended(
    places: &Places,
    (source, index): (&ExtrasSource, &Index),
    update: &Update,
) -> bool {
    if !update.plugin || update.needs_decision() {
        return false;
    }
    let Some(entry) = index.plugin(&update.id) else {
        return false;
    };
    let installed = source
        .fetch_files(index, entry)
        .map_err(plugins::PluginInstallError::Entry)
        .and_then(|files| {
            plugins::install_unattended(&places.plugins, entry, &index.commit, &files)
        });
    match installed {
        Ok(installed) => installed,
        Err(error) => {
            tracing::warn!(id = update.id, ?error, "unable to update a plugin");
            false
        }
    }
}

#[cfg(test)]
mod tests;
