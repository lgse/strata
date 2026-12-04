// SPDX-License-Identifier: MIT

//! Strata-only device display labels: validation, resolution, and live preference persistence.

use strata_core::i18n::tr;
use strata_desktop::settings::Preferences;

use crate::{App, shell, sidebar};

pub(crate) const MAX_LEN: usize = 255;

pub(crate) fn validation_error(label: &str) -> Option<String> {
    if label.chars().count() > MAX_LEN {
        Some(tr("Strata labels hold at most 255 characters."))
    } else if label.chars().any(char::is_control) {
        Some(tr("Labels cannot contain control characters."))
    } else {
        None
    }
}

pub(crate) fn is_shown_label(label: &str) -> bool {
    !label.trim().is_empty() && validation_error(label).is_none()
}

pub(crate) fn device_label(preferences: &Preferences, device_id: &str) -> Option<String> {
    preferences
        .device_labels
        .get(device_id)
        .filter(|label| is_shown_label(label))
        .cloned()
}

pub(crate) fn display_name(
    preferences: &Preferences,
    id: Option<&str>,
    system_name: &str,
) -> String {
    id.and_then(|id| device_label(preferences, id))
        .unwrap_or_else(|| system_name.to_owned())
}

/// Saves or clears a Strata-only display label in `Preferences::device_labels`,
/// refreshing the current window's sidebar and notifying sibling windows.
pub(crate) fn set_device_label(app: &mut App, device_id: &str, raw_label: &str) -> bool {
    let label = raw_label.trim();
    if device_id.is_empty() || validation_error(label).is_some() {
        return false;
    }
    let id = device_id.to_owned();
    let label = label.to_owned();
    shell::saved(app).change(move |preferences| {
        if label.is_empty() {
            preferences.device_labels.remove(&id);
        } else {
            preferences.device_labels.insert(id, label);
        }
    });
    sidebar::redress_devices(app);
    true
}

#[cfg(test)]
mod tests;
