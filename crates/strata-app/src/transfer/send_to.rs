// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::Tx;
use strata_components::progress_dock::Notice;
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::settings::is_valid_send_to_relative_path;
use strata_fs::adapters::probes;

use super::{TransferRequest, begin_transfer_request};
use crate::{
    App,
    error_dialog::{self, Error},
    removable,
};

pub(super) const SEND_TO_SUCCESS_SECONDS: f64 = 2.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SendToTransferContext {
    pub(crate) device_name: String,
}

#[derive(Clone, Debug)]
pub(super) struct PendingSendToCompletion {
    pub(super) device_name: String,
    pub(super) item_count: usize,
}

#[derive(Clone, Debug)]
pub(super) struct FinishedSendToCompletion {
    pub(super) completion: PendingSendToCompletion,
    pub(super) progress_shown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RememberedRecent {
    pub(super) device_id: String,
    pub(super) inside: PathBuf,
    pub(super) remove: PathBuf,
}

#[derive(Clone)]
pub(super) struct SendToRoot {
    pub(super) device_id: String,
    pub(super) root: PathBuf,
    pub(super) relative: Option<PathBuf>,
}

fn unavailable_text(has_relative: bool) -> String {
    tr(if has_relative {
        "The removable device or folder is no longer available."
    } else {
        "The removable device is no longer available."
    })
}

fn canonical_existing_directory(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    canonical.is_dir().then_some(canonical)
}

fn canonical_directory_within(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let root = canonical_existing_directory(root)?;
    let candidate = canonical_existing_directory(candidate)?;
    candidate.strip_prefix(root).ok()?;
    Some(candidate)
}

impl SendToRoot {
    fn unavailable(&self) -> String {
        unavailable_text(self.relative.is_some())
    }

    pub(super) async fn destination(self) -> Result<(Location, Option<RememberedRecent>), String> {
        let unavailable = self.unavailable();
        let Ok(Some(current_root)) = probes::writable_folder(&self.root).await else {
            return Err(unavailable);
        };
        let Some(relative) = self.relative else {
            return Ok((Location::local(current_root), None));
        };
        let Some((destination, inside, relative)) =
            resolve_within_root(current_root, relative).await
        else {
            return Err(unavailable);
        };
        Ok((
            Location::local(destination),
            Some(RememberedRecent {
                device_id: self.device_id,
                inside,
                remove: relative,
            }),
        ))
    }
}

/// The canonical destination and its path inside the root, when it is still a valid one.
async fn resolve_within_root(
    current_root: PathBuf,
    relative: PathBuf,
) -> Option<(PathBuf, PathBuf, PathBuf)> {
    gio::spawn_blocking(move || {
        let destination = canonical_directory_within(&current_root, &current_root.join(&relative))?;
        let inside = destination.strip_prefix(&current_root).ok()?.to_owned();
        is_valid_send_to_relative_path(&inside).then_some((destination, inside, relative))
    })
    .await
    .ok()
    .flatten()
}

pub(crate) fn send_to_display_name(id: &str, root: &Path) -> String {
    removable::removable_destinations()
        .into_iter()
        .find(|destination| destination.id == id)
        .map(|destination| destination.name)
        .or_else(|| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

pub(super) fn send_to_success_text(device_name: &str, item_count: usize) -> String {
    if item_count == 1 {
        rust_i18n::t!("Copied to %{device_name}", device_name = device_name).into_owned()
    } else {
        rust_i18n::t!(
            "%{items} copied to %{device_name}",
            items = count("items", item_count),
            device_name = device_name
        )
        .into_owned()
    }
}

/// Shows transient success feedback for a fast Send-to whose transfer finished
/// before the normal progress UI became visible.
pub(super) fn show_success(app: &mut App, device_name: &str, item_count: usize, tx: &mut Tx) {
    let notice = Notice::new(send_to_success_text(device_name, item_count))
        .shown_for(SEND_TO_SUCCESS_SECONDS);
    super::show_notice(app, notice, tx);
}

pub(crate) fn send_to_removable_device(app: &mut App, id: String, sources: Vec<Location>) {
    send_to_removable_device_with_resolver(
        app,
        &id,
        sources,
        removable::removable_destination_root,
    );
}

pub(crate) fn send_to_removable_device_with_resolver(
    app: &mut App,
    id: &str,
    sources: Vec<Location>,
    resolve: impl FnOnce(&str) -> Option<PathBuf>,
) {
    let device = resolve(id).map(|root| SendToRoot {
        device_id: id.to_owned(),
        root,
        relative: None,
    });
    send_to_resolved_device(app, device, false, sources);
}

pub(crate) fn send_to_recent_destination(
    app: &mut App,
    id: String,
    relative: PathBuf,
    sources: Vec<Location>,
) {
    send_to_recent_destination_with_resolver(
        app,
        &id,
        &relative,
        sources,
        removable::removable_destination_root,
    );
}

pub(crate) fn send_to_recent_destination_with_resolver(
    app: &mut App,
    id: &str,
    relative: &Path,
    sources: Vec<Location>,
    resolve: impl FnOnce(&str) -> Option<PathBuf>,
) {
    let device = resolve(id)
        .filter(|_| is_valid_send_to_relative_path(relative))
        .map(|root| SendToRoot {
            device_id: id.to_owned(),
            root,
            relative: Some(relative.to_owned()),
        });
    send_to_resolved_device(app, device, true, sources);
}

fn send_to_resolved_device(
    app: &mut App,
    device: Option<SendToRoot>,
    has_relative: bool,
    sources: Vec<Location>,
) {
    let Some(device) = device else {
        error_dialog::show(
            app,
            Error::new(
                tr("Destination unavailable"),
                unavailable_text(has_relative),
            ),
        );
        return;
    };
    let destination = Location::local(match &device.relative {
        Some(relative) => device.root.join(relative),
        None => device.root.clone(),
    });
    let device_name = send_to_display_name(&device.device_id, &device.root);
    let request = TransferRequest::new(destination, sources, false)
        .revealing(false)
        .sending_to(SendToTransferContext { device_name })
        .validating_send_to(device);
    begin_transfer_request(app, request);
}

pub(crate) fn send_to(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    send_to: SendToTransferContext,
) {
    let request = TransferRequest::new(destination, sources, false)
        .revealing(false)
        .sending_to(send_to);
    begin_transfer_request(app, request);
}
