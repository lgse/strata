// SPDX-License-Identifier: MIT

//! Bridges [`crate::plugins::ComposedSidebarSection`] snapshots into `strata-components`
//! [`CustomSection`] models, canonical navigation [`Location`] rows, and normalized origin
//! matching for Disconnect actions on mounted network shares.

use std::net::Ipv6Addr;
use std::str::FromStr;
use std::sync::Arc;

use strata_components::sidebar::{
    CustomBadge, CustomItem, CustomSection, ItemId, RowIcon, SidebarState,
};
use strata_core::model::{Location, lexically_normalized};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{
    SidebarActionKind, SidebarBadge, SidebarItem, validate_plugin_navigation_uri,
};

use super::places::{Navigation, Row};
use crate::App;
use crate::plugins::ComposedSidebarSection;
use crate::plugins::annotations::ui::{chip_fill, parse_hex_color, tone_fg};

#[cfg(test)]
pub(super) mod tests;

#[derive(Default)]
pub(super) struct PluginSections {
    composed: Arc<Vec<ComposedSidebarSection>>,
    rows: Vec<Row>,
}

impl PluginSections {
    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub(super) fn sync(
        &mut self,
        sections: Arc<Vec<ComposedSidebarSection>>,
        local_only: bool,
        state: &mut SidebarState,
    ) -> bool {
        let mut changed = *self.composed != *sections;
        self.composed = sections;

        let mut next_collapsed = std::collections::BTreeMap::new();
        for sec in self.composed.iter() {
            next_collapsed.insert(sec.key.clone(), sec.collapsed);
        }
        if state.contributed_collapsed != next_collapsed {
            state.contributed_collapsed = next_collapsed;
            changed = true;
        }

        let next_rows = build_navigable_rows(&self.composed, local_only);
        if self.rows != next_rows {
            self.rows = next_rows;
            changed = true;
        }
        changed
    }

    pub(super) fn build_custom_sections(
        &self,
        look: &Look,
        local_only: bool,
    ) -> Vec<CustomSection> {
        self.composed
            .iter()
            .map(|sec| build_section(sec, look, local_only))
            .collect()
    }

    pub(super) fn first_visible_heading_key(&self, local_only: bool) -> Option<String> {
        self.composed
            .iter()
            .find(|sec| is_section_visible(sec, local_only))
            .map(|sec| section_heading_key(&sec.key))
    }

    pub(super) fn shows_key(&self, key: &str, local_only: bool, state: &SidebarState) -> bool {
        for sec in self.composed.iter() {
            if !is_section_visible(sec, local_only) {
                continue;
            }
            if section_heading_key(&sec.key) == key {
                return true;
            }
            let collapsed = state
                .contributed_collapsed
                .get(&sec.key)
                .copied()
                .unwrap_or(sec.default_collapsed);
            for item in visible_items(sec, local_only) {
                let item_id = ItemId::Custom {
                    section: sec.key.clone(),
                    id: item.id.clone(),
                };
                if item_id.key(super::KEY) == key {
                    return !collapsed;
                }
            }
        }
        false
    }

    pub(super) fn find_section(&self, section_key: &str) -> Option<&ComposedSidebarSection> {
        self.composed.iter().find(|sec| sec.key == section_key)
    }

    /// Whether `item` is a plugin's row inside a collapsed section.
    pub(super) fn is_folded(&self, item: &ItemId) -> bool {
        match item {
            ItemId::Custom { section, .. } => {
                self.find_section(section).is_some_and(|sec| sec.collapsed)
            }
            _ => false,
        }
    }

    pub(super) fn find_item(
        &self,
        section_key: &str,
        item_id: &str,
        local_only: bool,
    ) -> Option<(&ComposedSidebarSection, &SidebarItem)> {
        let sec = self.find_section(section_key)?;
        let item = visible_items(sec, local_only).find(|item| item.id == item_id)?;
        Some((sec, item))
    }

    pub(super) fn is_section_visible_by_key(&self, section_key: &str, local_only: bool) -> bool {
        self.find_section(section_key)
            .is_some_and(|sec| is_section_visible(sec, local_only))
    }

    /// Whether a row of a `claim_mounted_shares` section stands in for the share mounted at `root`.
    /// A local mount point needs a `file://` item for that exact folder.
    /// Only a row the user can see and open does: a collapsed section or a disabled item would
    /// take the mount out of Devices and leave it nowhere.
    pub(super) fn claims_mount(&self, root: &Location, local_only: bool) -> bool {
        let mount_origin = root.uri_value().and_then(parse_network_origin);
        if mount_origin.is_none() && root.native_path().is_none() {
            return false;
        }
        let claims = |item: &SidebarItem| match &mount_origin {
            Some(mount_origin) => item.all_uris().any(|raw_uri| {
                parse_network_origin(raw_uri)
                    .is_some_and(|item_origin| uri_matches_mount(&item_origin, mount_origin))
            }),
            None => item
                .uri
                .as_deref()
                .and_then(|raw_uri| resolve_plugin_uri(raw_uri, local_only))
                .is_some_and(|location| location == *root),
        };
        self.composed.iter().any(|sec| {
            sec.claim_mounted_shares
                && !sec.collapsed
                && visible_items(sec, local_only).any(|item| !item.disabled && claims(item))
        })
    }

    /// Matches an active network location against a claiming section's non-disabled item when
    /// exact `same_location` did not match (for example when GVfs normalized `user@` or mounted
    /// an alternate `match_uris` address and the share was deduplicated out of `DEVICES`).
    pub(super) fn match_claimed_location(
        &self,
        active: &Location,
        local_only: bool,
    ) -> Option<ItemId> {
        let active_origin = parse_network_origin(active.uri_value()?)?;
        for sec in self.composed.iter() {
            if !sec.claim_mounted_shares {
                continue;
            }
            for item in visible_items(sec, local_only) {
                if item.disabled {
                    continue;
                }
                let matched = item.all_uris().any(|raw_uri| {
                    parse_network_origin(raw_uri).is_some_and(|item_origin| {
                        uri_matches_mount(&item_origin, &active_origin)
                            && (active_origin.path == "/" || active_origin.path == item_origin.path)
                    })
                });
                if matched {
                    return Some(ItemId::Custom {
                        section: sec.key.clone(),
                        id: item.id.clone(),
                    });
                }
            }
        }
        None
    }
}

pub(super) fn section_heading_key(section_key: &str) -> String {
    format!("{}-heading-custom-{section_key}", super::KEY)
}

/// Splits a composite section key (`"{plugin_id}:{section_id}"`) into `(plugin_id, section_id)`.
pub(super) fn split_section_key(section_key: &str) -> Option<(&str, &str)> {
    section_key.split_once(':')
}

fn is_section_visible(sec: &ComposedSidebarSection, local_only: bool) -> bool {
    if !sec.hide_when_empty {
        return true;
    }
    if sec.error_text.is_some() {
        return true;
    }
    visible_items(sec, local_only).next().is_some()
}

fn visible_items(
    sec: &ComposedSidebarSection,
    local_only: bool,
) -> impl Iterator<Item = &SidebarItem> {
    sec.items.iter().filter(move |item| {
        if !local_only {
            return true;
        }
        match item.uri.as_deref() {
            Some(uri) => resolve_plugin_uri(uri, true).is_some(),
            None => true,
        }
    })
}

fn build_navigable_rows(sections: &[ComposedSidebarSection], local_only: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for sec in sections {
        for item in visible_items(sec, local_only) {
            if item.disabled {
                continue;
            }
            let Some(raw_uri) = item.uri.as_deref() else {
                continue;
            };
            let Some(location) = resolve_plugin_uri(raw_uri, local_only) else {
                continue;
            };
            rows.push(Row {
                item: ItemId::Custom {
                    section: sec.key.clone(),
                    id: item.id.clone(),
                },
                location,
                navigation: Navigation::Validate,
            });
        }
    }
    rows
}

fn build_section(sec: &ComposedSidebarSection, look: &Look, local_only: bool) -> CustomSection {
    let items: Vec<CustomItem> = visible_items(sec, local_only)
        .map(|item| build_item(item, look))
        .collect();
    let mut section = CustomSection::new(sec.key.clone(), sec.title.clone())
        .items(items)
        .hide_when_empty(sec.hide_when_empty);
    if let Some(ref empty_text) = sec.empty_text {
        section = section.empty_text(empty_text.clone());
    }
    if let Some(ref error_text) = sec.error_text {
        section = section.error_text(error_text.clone());
    }
    section
}

fn build_item(item: &SidebarItem, look: &Look) -> CustomItem {
    let icon = match item.icon.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(name) => RowIcon::Named(name.to_owned()),
        None => RowIcon::Name(IconName::Network),
    };
    let mut row =
        CustomItem::new(item.id.clone(), item.label.clone(), icon).disabled(item.disabled);
    if let Some(ref subtitle) = item.subtitle {
        row = row.description(subtitle.clone());
    }
    if let Some(ref badge) = item.badge {
        row = row.badge(resolve_badge(badge, look));
    }
    row
}

fn resolve_badge(badge: &SidebarBadge, look: &Look) -> CustomBadge {
    let color = badge
        .color
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or_else(|| {
            if badge.dot && badge.text.is_none() {
                chip_fill(look, badge.tone)
            } else {
                tone_fg(look, badge.tone)
            }
        });
    let mut out = CustomBadge::new(color).with_dot(badge.dot);
    if let Some(ref text) = badge.text {
        out = out.text(text.clone());
    }
    out
}

#[must_use]
pub(super) fn resolve_action_icon(icon_name: Option<&str>, kind: &SidebarActionKind) -> IconName {
    if let Some(raw) = icon_name {
        let normalized = raw.trim().to_ascii_lowercase().replace('-', "_");
        if let Some(&found) = IconName::ALL
            .iter()
            .find(|candidate| candidate.id().eq_ignore_ascii_case(&normalized))
        {
            return found;
        }
    }
    match kind {
        SidebarActionKind::OpenUri { .. } => IconName::Network,
        SidebarActionKind::CopyText { .. } => IconName::Copy,
        SidebarActionKind::Refresh => IconName::Refresh,
        SidebarActionKind::Callback => IconName::Properties,
    }
}

/// Canonical host-side converter from a plugin-supplied navigation URI to a validated [`Location`].
///
/// Re-runs [`validate_plugin_navigation_uri`], converts `file://` URIs via
/// `glib::filename_from_uri` + [`lexically_normalized`], rejects non-`file://` URIs when
/// `local_only` is `true`, and validates network URIs through
/// [`strata_fs::services::validate_uri_credentials`].
#[must_use]
pub(crate) fn resolve_plugin_uri(raw: &str, local_only: bool) -> Option<Location> {
    validate_plugin_navigation_uri(raw).ok()?;
    if raw.starts_with("file://") {
        let (path, _hostname) = glib::filename_from_uri(raw).ok()?;
        return Some(Location::local(lexically_normalized(&path)));
    }
    if local_only {
        return None;
    }
    let validated = strata_fs::services::validate_uri_credentials(raw).ok()?;
    Some(Location::uri(validated))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NormalizedOrigin {
    scheme: String,
    user: Option<String>,
    host: String,
    port: u16,
    path: String,
}

fn default_port_for_scheme(scheme: &str) -> Option<u16> {
    match scheme {
        "sftp" => Some(22),
        "smb" => Some(445),
        "ftp" => Some(21),
        "ftps" => Some(990),
        "dav" => Some(80),
        "davs" => Some(443),
        _ => None,
    }
}

fn parse_network_origin(raw: &str) -> Option<NormalizedOrigin> {
    let (scheme_raw, after_scheme) = raw.split_once("://")?;
    let scheme = scheme_raw.to_ascii_lowercase();
    let default_port = default_port_for_scheme(&scheme)?;

    let (authority, raw_path) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, "/"),
    };
    if authority.is_empty() {
        return None;
    }

    let (user, hostport) = match authority.split_once('@') {
        Some((userinfo, hp)) => {
            let username = userinfo.split(':').next().unwrap_or(userinfo);
            let u = (!username.is_empty()).then(|| username.to_owned());
            (u, hp)
        }
        None => (None, authority),
    };

    let (host, port) = parse_host_and_port(hostport, default_port)?;
    let path = normalize_uri_path(raw_path);
    Some(NormalizedOrigin {
        scheme,
        user,
        host,
        port,
        path,
    })
}

fn parse_host_and_port(hostport: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(rest) = hostport.strip_prefix('[') {
        let (ipv6_str, tail) = rest.split_once(']')?;
        let parsed_ip = Ipv6Addr::from_str(ipv6_str).ok()?;
        let port = if tail.is_empty() {
            default_port
        } else {
            let port_str = tail.strip_prefix(':')?;
            port_str.parse::<u16>().ok().filter(|&p| p > 0)?
        };
        return Some((parsed_ip.to_string(), port));
    }

    let (host_raw, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|&v| v > 0)?),
        None => (hostport, default_port),
    };
    let host = host_raw.to_ascii_lowercase();
    let host = host.trim_end_matches('.').to_owned();
    if host.is_empty() {
        return None;
    }
    Some((host, port))
}

fn normalize_uri_path(raw_path: &str) -> String {
    let trimmed = raw_path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

fn uri_matches_mount(item: &NormalizedOrigin, mount: &NormalizedOrigin) -> bool {
    if item.scheme != mount.scheme || item.host != mount.host || item.port != mount.port {
        return false;
    }
    if let Some(ref item_user) = item.user
        && mount.user.as_deref() != Some(item_user.as_str())
    {
        return false;
    }
    mount.path == "/"
        || item.path == mount.path
        || item
            .path
            .strip_prefix(&mount.path)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Finds a mounted, disconnectable, non-pending network share in `app.sidebar.devices`
/// matching any of `item`'s URIs (`uri` and `match_uris`) by normalized
/// `(scheme, host, effective_port)` + user + mount root prefix.
pub(super) fn find_mounted_share_for_item(app: &App, item: &SidebarItem) -> Option<String> {
    let candidates = app.sidebar.devices.disconnectable_network_shares();
    item.all_uris()
        .find_map(|raw_uri| match_mounted_share_uri(raw_uri, &candidates))
}

pub(super) fn match_mounted_share_uri(
    raw_uri: &str,
    candidates: &[(String, Location)],
) -> Option<String> {
    let item_origin = parse_network_origin(raw_uri)?;
    for (id, root) in candidates {
        let Some(root_uri) = root.uri_value() else {
            continue;
        };
        let Some(mount_origin) = parse_network_origin(root_uri) else {
            continue;
        };
        if uri_matches_mount(&item_origin, &mount_origin) {
            return Some(id.clone());
        }
    }
    None
}
