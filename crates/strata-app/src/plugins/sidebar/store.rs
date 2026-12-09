// SPDX-License-Identifier: MIT

//! UI-thread composed store for sidebar plugin sections and snapshots.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use strata_core::i18n::tr;
use strata_desktop::settings::plugins::PluginsConfig;
use strata_plugin_ir::{
    Capability, MAX_SIDEBAR_SECTIONS_GLOBAL, PluginDescriptor, PluginHealth, PluginKind,
    PluginSource, SidebarItem, SidebarSectionUpdate, SidebarSnapshot,
};

/// Single composed sidebar plugin section ready for UI rendering and context menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComposedSidebarSection {
    /// Composite key `"{plugin_id}:{section_id}"` used as `CustomSection::id`.
    pub(crate) key: String,
    pub(crate) plugin_id: String,
    pub(crate) section_id: String,
    pub(crate) title: String,
    pub(crate) priority: i32,
    pub(crate) default_collapsed: bool,
    pub(crate) collapsed: bool,
    pub(crate) hide_when_empty: bool,
    pub(crate) claim_mounted_shares: bool,
    pub(crate) has_clipboard_cap: bool,
    pub(crate) items: Vec<SidebarItem>,
    pub(crate) empty_text: Option<String>,
    pub(crate) error_text: Option<String>,
}

/// Stores the latest [`SidebarSnapshot`] per plugin and maintains the deterministically
/// ordered, globally capped (`MAX_SIDEBAR_SECTIONS_GLOBAL`) list of composed sections.
#[derive(Default)]
pub(crate) struct SidebarPluginStore {
    snapshots: HashMap<String, SidebarSnapshot>,
    composed: Arc<Vec<ComposedSidebarSection>>,
    rev: u64,
}

impl SidebarPluginStore {
    pub(crate) fn rev(&self) -> u64 {
        self.rev
    }

    pub(crate) fn sections(&self) -> Arc<Vec<ComposedSidebarSection>> {
        Arc::clone(&self.composed)
    }

    pub(crate) fn upsert_snapshot(&mut self, plugin_id: String, snapshot: SidebarSnapshot) {
        self.snapshots.insert(plugin_id, snapshot);
    }

    pub(crate) fn remove_plugin(&mut self, plugin_id: &str) {
        self.snapshots.remove(plugin_id);
    }

    pub(crate) fn clear_snapshots(&mut self) {
        self.snapshots.clear();
    }

    /// Recomputes the composed sections list from `descriptors`, `config`, and cached snapshots.
    ///
    /// Returns `true` and bumps [`Self::rev`] when the composed output changed.
    pub(crate) fn recompose(
        &mut self,
        descriptors: &[PluginDescriptor],
        config: &PluginsConfig,
        globally_enabled: bool,
    ) -> bool {
        if !globally_enabled {
            return self.set_composed(Vec::new());
        }

        let active_ids: HashSet<&str> = descriptors
            .iter()
            .filter(|d| is_active_sidebar_plugin(d, config))
            .map(|d| d.manifest.id.as_str())
            .collect();
        self.snapshots
            .retain(|id, _| active_ids.contains(id.as_str()));

        let mut out = Vec::new();
        for desc in descriptors {
            if !is_active_sidebar_plugin(desc, config) {
                continue;
            }
            let Some(sidebar_manifest) = desc.manifest.sidebar.as_ref() else {
                continue;
            };
            let snapshot = self.snapshots.get(&desc.manifest.id);
            let has_clipboard_cap = desc.manifest.has_capability(Capability::Clipboard);

            for section in &sidebar_manifest.sections {
                let update = snapshot.and_then(|snap| find_section_update(snap, &section.id));
                let title = match desc.source {
                    PluginSource::Bundled => tr(&section.title),
                    PluginSource::User => section.title.clone(),
                };
                let collapsed = config.sidebar_section_collapsed(
                    &desc.manifest.id,
                    &section.id,
                    section.default_collapsed,
                );
                let (items, empty_text, error_text) = match update {
                    Some(u) => (u.items.clone(), u.empty_text.clone(), u.error_text.clone()),
                    None => (Vec::new(), None, None),
                };
                out.push(ComposedSidebarSection {
                    key: format!("{}:{}", desc.manifest.id, section.id),
                    plugin_id: desc.manifest.id.clone(),
                    section_id: section.id.clone(),
                    title,
                    priority: sidebar_manifest.priority,
                    default_collapsed: section.default_collapsed,
                    collapsed,
                    hide_when_empty: section.hide_when_empty,
                    claim_mounted_shares: section.claim_mounted_shares,
                    has_clipboard_cap,
                    items,
                    empty_text,
                    error_text,
                });
            }
        }

        out.sort_by(|a, b| {
            (
                Reverse(a.priority),
                a.plugin_id.as_str(),
                a.section_id.as_str(),
            )
                .cmp(&(
                    Reverse(b.priority),
                    b.plugin_id.as_str(),
                    b.section_id.as_str(),
                ))
        });
        out.truncate(MAX_SIDEBAR_SECTIONS_GLOBAL);

        self.set_composed(out)
    }

    fn set_composed(&mut self, next: Vec<ComposedSidebarSection>) -> bool {
        if *self.composed == next {
            return false;
        }
        self.composed = Arc::new(next);
        self.rev = self.rev.wrapping_add(1).max(1);
        true
    }
}

fn is_active_sidebar_plugin(desc: &PluginDescriptor, config: &PluginsConfig) -> bool {
    if !desc.manifest.has_kind(PluginKind::Sidebar) || !matches!(desc.health, PluginHealth::Active)
    {
        return false;
    }
    let is_bundled = matches!(desc.source, PluginSource::Bundled);
    config.effective_enabled(&desc.manifest.id, is_bundled, desc.manifest.default_enabled)
}

fn find_section_update<'a>(
    snapshot: &'a SidebarSnapshot,
    section_id: &str,
) -> Option<&'a SidebarSectionUpdate> {
    snapshot.sections.iter().find(|s| s.id == section_id)
}
