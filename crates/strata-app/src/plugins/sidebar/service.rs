// SPDX-License-Identifier: MIT

//! The UI-thread side of sidebar plugins: the composed sections, their actions, and what the
//! sidebar worker reports.

use std::rc::Weak;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::Tx;
use strata_plugin_ir::{Capability, PluginHealth, PluginKind, SidebarRefreshTrigger};

use super::{ComposedSidebarSection, SidebarCmd, SidebarEvent};
use crate::App;
use crate::plugins::{PluginService, SERVICES, descriptors};
use crate::slots::WeakLater;

impl PluginService {
    pub(in crate::plugins) fn bump_sidebar_epoch(&self) -> u64 {
        let next = self.sidebar_epoch.get().wrapping_add(1).max(1);
        self.sidebar_epoch.set(next);
        next
    }

    pub(in crate::plugins) fn recompose_sidebar(&self) -> bool {
        let descriptors = self.descriptors();
        let cfg = self.config.borrow();
        let enabled = self.globally_enabled();
        let mut store = self.sidebar_store.borrow_mut();
        let changed = store.recompose(&descriptors, &cfg, enabled);
        if changed {
            self.global_sidebar_rev
                .store(store.rev(), Ordering::Release);
        }
        changed
    }

    pub(in crate::plugins) fn notify_sidebar_updated(&self) {
        self.for_each_live_window(|later| {
            later.then(|app: &mut App, tx: &mut Tx| {
                crate::sidebar::sync_plugin_sections(app, Some(tx))
            });
        });
    }

    pub(crate) fn global_sidebar_rev(&self) -> u64 {
        self.global_sidebar_rev.load(Ordering::Acquire)
    }

    pub(crate) fn composed_sidebar_sections(&self) -> Arc<Vec<ComposedSidebarSection>> {
        if !self.globally_enabled() {
            return Arc::new(Vec::new());
        }
        self.sidebar_store.borrow().sections()
    }

    pub(crate) fn set_sidebar_section_collapsed(
        &self,
        plugin_id: &str,
        section_id: &str,
        collapsed: bool,
    ) {
        {
            let mut cfg = self.config.borrow_mut();
            cfg.set_sidebar_section_collapsed(plugin_id, section_id.to_owned(), collapsed);
        }
        self.bump_ui_config_revision();
        self.save_config_async();
        if self.recompose_sidebar() {
            self.notify_sidebar_updated();
            crate::host::queues::wake_pending();
        }
    }

    pub(crate) fn refresh_sidebar_plugin(&self, plugin_id: &str, trigger: SidebarRefreshTrigger) {
        if !self.globally_enabled() {
            return;
        }
        let _ = self.sidebar_tx.send(SidebarCmd::RefreshPlugin {
            plugin_id: plugin_id.to_owned(),
            trigger,
            epoch: self.sidebar_epoch.get(),
        });
    }

    pub(crate) fn invoke_sidebar_action(
        &self,
        plugin_id: &str,
        section_id: &str,
        item_id: &str,
        action_id: &str,
        window_id: u64,
    ) {
        if !self.globally_enabled() {
            return;
        }
        let _ = self.sidebar_tx.send(SidebarCmd::InvokeAction {
            plugin_id: plugin_id.to_owned(),
            section_id: section_id.to_owned(),
            item_id: item_id.to_owned(),
            action_id: action_id.to_owned(),
            window_id,
            action_epoch: self.sidebar_epoch.get(),
        });
    }

    fn handle_sidebar_event(&self, event: SidebarEvent) {
        match event {
            SidebarEvent::SnapshotUpdated {
                plugin_id,
                snapshot,
                epoch,
            } => {
                if epoch != self.sidebar_epoch.get() || !self.globally_enabled() {
                    return;
                }
                if !self.is_sidebar_plugin_effectively_enabled(&plugin_id) {
                    return;
                }
                self.sidebar_store
                    .borrow_mut()
                    .upsert_snapshot(plugin_id, snapshot);
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
            }
            SidebarEvent::PluginCleared { plugin_id, epoch } => {
                if epoch != self.sidebar_epoch.get() {
                    return;
                }
                self.sidebar_store.borrow_mut().remove_plugin(&plugin_id);
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
            }
            SidebarEvent::ActionCompleted {
                plugin_id,
                action_epoch,
                window_id,
                open_uri,
                copy_text,
            } => {
                self.handle_sidebar_action_completed(
                    &plugin_id,
                    action_epoch,
                    window_id,
                    open_uri,
                    copy_text,
                );
            }
            SidebarEvent::Change(change) => {
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
                self.listeners.notify(|cb| cb(change.clone()));
            }
            SidebarEvent::Wake => {
                if self.recompose_sidebar() {
                    self.notify_sidebar_updated();
                }
                self.redraw_windows();
            }
        }
        crate::host::queues::wake_pending();
    }

    fn is_sidebar_plugin_effectively_enabled(&self, plugin_id: &str) -> bool {
        let descriptors = self.descriptors();
        let Some(desc) = descriptors.iter().find(|d| d.manifest.id == plugin_id) else {
            return false;
        };
        if !desc.manifest.has_kind(PluginKind::Sidebar)
            || !matches!(desc.health, PluginHealth::Active)
        {
            return false;
        }
        descriptors::enabled_in(&self.config.borrow(), desc)
    }

    fn handle_sidebar_action_completed(
        &self,
        plugin_id: &str,
        action_epoch: u64,
        window_id: u64,
        open_uri: Option<String>,
        copy_text: Option<String>,
    ) {
        if action_epoch != self.sidebar_epoch.get() || !self.globally_enabled() {
            return;
        }
        let descriptors = self.descriptors();
        let Some(desc) = descriptors.iter().find(|d| d.manifest.id == plugin_id) else {
            return;
        };
        let enabled = descriptors::enabled_in(&self.config.borrow(), desc);
        if !enabled || !matches!(desc.health, PluginHealth::Active) {
            return;
        }
        let target_later = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|_, w| w.is_live());
            windows.get(&window_id).and_then(WeakLater::upgrade)
        };
        let Some(later) = target_later else {
            return;
        };
        let allowed_copy =
            copy_text.filter(|_| desc.manifest.has_capability(Capability::Clipboard));
        #[cfg(test)]
        let allowed_copy = if let (Some(text), Some(sink)) =
            (allowed_copy.as_ref(), self.test_clipboard.borrow().as_ref())
        {
            sink(text.clone());
            None
        } else {
            allowed_copy
        };
        if allowed_copy.is_none() && open_uri.is_none() {
            return;
        }
        later.then(move |app: &mut App, tx: &mut Tx| {
            if let Some(text) = allowed_copy {
                app.clipboard.write_text(&text);
            }
            if let Some(raw_uri) = open_uri
                && let Some(loc) =
                    crate::sidebar::resolve_plugin_uri(&raw_uri, app.browser.is_chooser_mode())
            {
                app.browser.navigate_location(loc, false);
                crate::shell::settle(app, tx);
                return true;
            }
            false
        });
    }
}

pub(in crate::plugins) fn dispatch_sidebar_event(service_id: u64, event: SidebarEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_sidebar_event(event);
    }
}
