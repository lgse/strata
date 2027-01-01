// SPDX-License-Identifier: MIT

//! The servers that connected most recently, for the **Connect to server** dialog.

use std::path::{Path, PathBuf};

use futures_channel::oneshot;
use serde::{Deserialize, Serialize};
use strata_core::{
    model::Location,
    storage::{self, atomic_write, writer},
    util::ui_thread,
};
use strata_fs::services::{is_network_share, remote_mount_root, sanitize_uri_credentials};

const STORE_VERSION: u32 = 1;
const FILE_NAME: &str = "recent-servers.toml";
const MAX_SERVERS: usize = 10;

#[derive(Deserialize, Serialize)]
struct StoredServers {
    #[serde(default)]
    version: u32,
    /// Most recently connected first.
    #[serde(default)]
    servers: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Opened {
    /// Typed or picked in the dialog: the address the list offers from then on.
    FromDialog,
    /// A pin, link or folder, often deep inside the server: a listed address is kept.
    Elsewhere,
}

fn store_path() -> PathBuf {
    storage::state_directory().join(FILE_NAME)
}

pub(super) fn load() -> oneshot::Receiver<Vec<Location>> {
    let path = store_path();
    writer::run(move || load_from(&path))
}

/// Remembers a location that connected, unless it is not on a server.
pub(crate) fn record(location: &Location, opened: Opened) {
    let Some(server) = without_password(location) else {
        return;
    };
    update(move |servers| promote(servers, server, opened));
}

pub(super) fn remove(server: Location) {
    update(move |servers| servers.retain(|listed| *listed != server));
}

pub(super) fn clear() {
    update(Vec::clear);
}

fn update(change: impl FnOnce(&mut Vec<Location>) + Send + 'static) {
    let path = store_path();
    drop(writer::run(move || update_at(&path, change)));
}

/// Reads the file again for each change, since other windows and processes write it too.
fn update_at(path: &Path, change: impl FnOnce(&mut Vec<Location>)) {
    let before = load_from(path);
    let mut servers = before.clone();
    change(&mut servers);
    if servers != before {
        save_to(path, &servers);
    }
}

fn promote(servers: &mut Vec<Location>, server: Location, opened: Opened) {
    let mount = mount_identity(&server);
    let listed = servers
        .iter()
        .position(|listed| mount_identity(listed) == mount)
        .map(|index| servers.remove(index));
    let server = match (opened, listed) {
        (Opened::Elsewhere, Some(listed)) => listed,
        _ => server,
    };
    servers.insert(0, server);
    servers.truncate(MAX_SERVERS);
}

/// Hosts and SMB share names ignore case, so one server is not listed twice.
fn mount_identity(server: &Location) -> Option<String> {
    let root = remote_mount_root(server)?;
    root.uri_value().map(str::to_ascii_lowercase)
}

fn without_password(location: &Location) -> Option<Location> {
    let (uri, _) = sanitize_uri_credentials(location.uri_value()?).ok()?;
    let server = Location::uri(uri);
    is_network_share(&server).then_some(server)
}

fn load_from(path: &Path) -> Vec<Location> {
    ui_thread::assert_off();
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            tracing::warn!(%error, "could not read the recent servers");
            return Vec::new();
        }
    };
    let stored: StoredServers = match toml::from_str(&contents) {
        Ok(stored) => stored,
        Err(_) => {
            tracing::warn!("could not parse the recent servers");
            return Vec::new();
        }
    };
    if stored.version != STORE_VERSION {
        return Vec::new();
    }
    stored
        .servers
        .into_iter()
        .filter_map(|uri| without_password(&Location::uri(uri)))
        .take(MAX_SERVERS)
        .collect()
}

fn save_to(path: &Path, servers: &[Location]) {
    let stored = StoredServers {
        version: STORE_VERSION,
        servers: servers
            .iter()
            .filter_map(|server| server.uri_value().map(str::to_owned))
            .collect(),
    };
    let result = toml::to_string_pretty(&stored)
        .map_err(std::io::Error::other)
        .and_then(|contents| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            atomic_write(path, contents.as_bytes())
        });
    if let Err(error) = result {
        tracing::warn!(%error, "could not save the recent servers");
    }
}

#[cfg(test)]
mod tests;
