// SPDX-License-Identifier: MIT

use std::sync::mpsc::{self, Receiver};

use super::update_types::{RELEASES_URL, UpdateMethod};
pub use super::update_types::{ReleaseChoice, ReleaseMetadata, ReleaseNotes, UpdateCheck};
use super::{
    network_error::NetworkError,
    release_channel::{Channel, Version},
};

pub fn test_connection() -> Result<(), NetworkError> {
    Err(NetworkError::Reason {
        message: "Online features are disabled in this build.".to_owned(),
    })
}

pub fn check_for_updates(
    _channel: Channel,
    _installed: Version,
    _update_method: UpdateMethod,
    _force: bool,
) -> Receiver<UpdateCheck> {
    let (sender, receiver) = mpsc::channel();
    let _sent = sender.send(UpdateCheck::UpToDate);
    receiver
}

pub fn fetch_releases(_channel: Channel) -> Receiver<Result<Vec<ReleaseChoice>, String>> {
    let (sender, receiver) = mpsc::channel();
    let _sent = sender.send(Ok(Vec::new()));
    receiver
}

pub fn resolve_release_commit(release: ReleaseMetadata) -> Receiver<ReleaseMetadata> {
    let (sender, receiver) = mpsc::channel();
    let _sent = sender.send(release);
    receiver
}

pub fn fetch_release_notes(tag: &'static str) -> Receiver<ReleaseNotes> {
    let (sender, receiver) = mpsc::channel();
    let _sent = sender.send(ReleaseNotes::Unavailable {
        url: format!("{RELEASES_URL}/tag/{tag}"),
    });
    receiver
}
