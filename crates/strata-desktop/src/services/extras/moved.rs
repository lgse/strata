// SPDX-License-Identifier: MIT

//! Entries that Strata 1.5.0 and older bundled and that are now in the extras repository, with
//! the ids they had.

/// The id and English name of each plugin.
pub const PLUGINS: [(&str, &str); 2] = [
    ("strata.farbfeld-preview", "Farbfeld Image Preview"),
    ("strata.tailscale-sftp", "Tailscale SFTP"),
];

const INTEGRATIONS: [&str; 2] = ["kdeconnect", "localsend"];

/// Whether a copy of `id` that Strata installed from its bundled catalog is now updated from
/// the extras repository.
pub(super) fn is_integration(id: &str) -> bool {
    INTEGRATIONS.contains(&id)
}
