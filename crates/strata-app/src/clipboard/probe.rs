// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_platform::clipboard::{
    Data, Files, Limits, ReadError, Selection,
    files::{GNOME_COPIED_FILES, URI_LIST},
};

use super::{Clipboard, paths};
use crate::App;

/// Bounded read used only to check whether an external file offer is non-empty.
const OFFER_PROBE_LIMITS: Limits = Limits {
    max_bytes: 64 << 10,
    idle: Duration::from_secs(2),
};

pub(super) const OFFER_PROBE_MIMES: [&str; 2] = [GNOME_COPIED_FILES, URI_LIST];

#[derive(Default)]
pub(super) struct OfferProbe {
    pub(super) read_revision: u64,
    offer_serial: u64,
    pub(super) pending_read: Option<u64>,
    pub(super) needs_probe: bool,
    pub(super) uri_list_fallback: bool,
}

impl OfferProbe {
    pub(super) fn bump_revision(&mut self) -> u64 {
        self.needs_probe = false;
        self.uri_list_fallback = false;
        self.read_revision = self.read_revision.wrapping_add(1);
        self.read_revision
    }

    pub(super) fn note_offer_change(&mut self) {
        self.offer_serial = self.offer_serial.wrapping_add(1);
    }

    pub(super) fn note_external_offer(&mut self, mimes: &[String]) -> bool {
        self.note_offer_change();
        self.uri_list_fallback = offers_both_file_targets(mimes);
        Files::offered(mimes)
    }

    pub(super) fn apply_result(&mut self, revision: u64) -> bool {
        if self.pending_read == Some(revision) {
            self.pending_read = None;
        }
        self.read_revision == revision
    }

    fn begin(&mut self, revision: u64) -> bool {
        if self.pending_read.is_some() {
            self.needs_probe = true;
            return false;
        }
        self.pending_read = Some(revision);
        self.needs_probe = false;
        true
    }

    fn cancel_pending(&mut self) {
        self.pending_read = None;
    }

    fn take_deferred_revision(&mut self) -> Option<u64> {
        self.needs_probe.then_some(self.read_revision)
    }

    fn clear_uri_list_fallback(&mut self) {
        self.uri_list_fallback = false;
    }

    #[cfg(any(test, feature = "qa"))]
    pub(super) fn offer_serial(&self) -> u64 {
        self.offer_serial
    }

    #[cfg(any(test, feature = "qa"))]
    pub(super) fn settled_since(&self, before: u64) -> bool {
        self.offer_serial > before
            && self.pending_read != Some(self.read_revision)
            && !self.needs_probe
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProbeDecision {
    Apply(bool),
    RetryUriList,
}

fn offers_both_file_targets(mimes: &[String]) -> bool {
    let has_gnome = mimes.iter().any(|mime| mime == GNOME_COPIED_FILES);
    let has_uri_list = mimes.iter().any(|mime| mime == URI_LIST);
    has_gnome && has_uri_list
}

fn decode_probe_files(data: &Data) -> Option<Files> {
    match data.mime.as_str() {
        GNOME_COPIED_FILES => Files::decode(Some(&data.bytes), None, None),
        URI_LIST => Files::decode(None, Some(&data.bytes), None),
        _ => None,
    }
}

fn decoded_has_locations(data: &Data) -> bool {
    decode_probe_files(data).is_some_and(|files| !paths::locations_from_files(&files).is_empty())
}

pub(super) fn decide(
    result: Result<Data, ReadError>,
    can_fallback_uri_list: bool,
) -> ProbeDecision {
    match result {
        Ok(data) if decoded_has_locations(&data) => ProbeDecision::Apply(true),
        Ok(data) if data.mime == GNOME_COPIED_FILES && can_fallback_uri_list => {
            ProbeDecision::RetryUriList
        }
        Ok(_) => ProbeDecision::Apply(false),
        // An offer larger than the probe cap still carries file URIs; paste reads with full limits.
        Err(ReadError::TooLarge) => ProbeDecision::Apply(true),
        Err(_) if can_fallback_uri_list => ProbeDecision::RetryUriList,
        Err(_) => ProbeDecision::Apply(false),
    }
}

fn can_retry_uri_list(clipboard: &Clipboard) -> bool {
    clipboard.probe.uri_list_fallback
        && clipboard
            .handle
            .offered(Selection::Clipboard)
            .is_none_or(|offer| offer.mimes.iter().any(|mime| mime == URI_LIST))
}

pub(super) fn start(clipboard: &mut Clipboard, revision: u64, mimes: &[&str]) {
    if !clipboard.probe.begin(revision) {
        return;
    }
    if clipboard
        .handle
        .read(
            Selection::Clipboard,
            mimes,
            OFFER_PROBE_LIMITS,
            move |app, result, _| finish(app, revision, result),
        )
        .is_err()
    {
        clipboard.probe.cancel_pending();
    }
}

pub(super) fn finish(app: &mut App, revision: u64, result: Result<Data, ReadError>) {
    if !app.clipboard.probe.apply_result(revision) {
        if let Some(latest) = app.clipboard.probe.take_deferred_revision() {
            start(&mut app.clipboard, latest, &OFFER_PROBE_MIMES);
        }
        return;
    }
    let can_fallback = can_retry_uri_list(&app.clipboard);
    match decide(result, can_fallback) {
        ProbeDecision::Apply(has_files) => app.clipboard.has_files = has_files,
        ProbeDecision::RetryUriList => {
            app.clipboard.probe.clear_uri_list_fallback();
            start(&mut app.clipboard, revision, &[URI_LIST]);
        }
    }
}
