// SPDX-License-Identifier: MIT

//! Dedicated sidebar plugin subsystem (`strata-luau-sidebar` worker and composed section store).

pub(crate) mod store;
pub(crate) mod worker;

#[cfg(test)]
mod tests;

pub(crate) use store::{ComposedSidebarSection, SidebarPluginStore};
pub(crate) use worker::{
    SidebarCancel, SidebarCmd, SidebarEvent, SidebarInit, build_sidebar_manager,
    spawn_sidebar_worker, sync_bridge_unix_http_policies,
};
