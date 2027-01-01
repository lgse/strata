// SPDX-License-Identifier: MIT

//! Dedicated sidebar plugin subsystem (`strata-luau-sidebar` worker and composed section store).

mod service;
pub(crate) mod store;
pub(crate) mod worker;

#[cfg(test)]
mod tests;

pub(super) use service::dispatch_sidebar_event;
pub(crate) use store::{ComposedSidebarSection, SidebarPluginStore};
pub(crate) use worker::{
    SidebarCancel, SidebarCmd, SidebarEvent, SidebarInit, spawn_sidebar_worker,
};
