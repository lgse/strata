// SPDX-License-Identifier: MIT

use std::{path::Path, sync::OnceLock};

/// Whether this process runs inside a Flatpak sandbox.
pub fn is_sandboxed() -> bool {
    static SANDBOXED: OnceLock<bool> = OnceLock::new();
    *SANDBOXED.get_or_init(|| Path::new("/.flatpak-info").exists())
}
