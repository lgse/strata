// SPDX-License-Identifier: MIT

//! What a process does before its interface thread asks for a first listing.

use std::path::Path;

use crate::{
    adapters::{mount_watch, private_volumes},
    util::ui_thread,
};

pub fn claim_ui_thread() {
    mount_watch::start();
    crate::sandbox::keep_outputs_in_memory(on_private_volume);
    ui_thread::mark();
}

pub fn claim_watched_ui_thread() {
    claim_ui_thread();
    ui_thread::stalls::start();
}

fn on_private_volume(path: &Path) -> bool {
    private_volumes::resolved_root_for(path).is_some()
}
