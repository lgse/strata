// SPDX-License-Identifier: MIT

//! The chips that say what a plugin on the disk is and what it may do.

use rune::{El, row};
use strata_core::i18n::tr;
use strata_kit::look::Look;
use strata_plugin_ir::{
    Capability, PluginDescriptor, PluginHealth, PluginKind, PluginSource, ProcessScope,
};

use super::fields::{BadgeTone, badge_pill};
use crate::plugins::PluginText;

/// Turning a user plugin on allows what its manifest asks for, so a closed row shows that
/// beside the switch. An open row lists it in its drawer.
pub(super) fn switch_grants(look: &Look, desc: &PluginDescriptor, expanded: bool) -> Vec<El> {
    let mut chips = Vec::new();
    if desc.source == PluginSource::User && !desc.enabled && !expanded {
        push_capability_chips(look, desc, &mut chips);
        push_process_chips(look, desc, &mut chips);
        push_unix_http_chips(look, desc, &mut chips);
    }
    chips
}

pub(super) fn plugin_chips_row(look: &Look, desc: &PluginDescriptor) -> El {
    let api = rust_i18n::t!("API v%{version}", version = desc.manifest.api_version);
    let mut chips = vec![
        badge_pill(look, api.into_owned(), BadgeTone::Muted),
        health_badge(look, &desc.health),
    ];
    push_kind_chips(look, desc, &mut chips);
    push_preview_chips(look, desc, &mut chips);
    push_annotation_chips(look, desc, &mut chips);
    push_sidebar_chips(look, desc, &mut chips);
    push_capability_chips(look, desc, &mut chips);
    push_process_chips(look, desc, &mut chips);
    push_unix_http_chips(look, desc, &mut chips);
    row()
        .gap(4.0)
        .pt(2.0)
        .flex_wrap()
        .items_center()
        .children(chips)
}

fn push_kind_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    if desc.manifest.has_kind(PluginKind::Preview) {
        chips.push(badge_pill(look, tr("Preview"), BadgeTone::Muted));
    }
    if desc.manifest.has_kind(PluginKind::Annotations) {
        chips.push(badge_pill(look, tr("Annotations"), BadgeTone::Muted));
    }
    if desc.manifest.has_kind(PluginKind::Sidebar) {
        chips.push(badge_pill(look, tr("Sidebar"), BadgeTone::Muted));
    }
    if desc.manifest.has_kind(PluginKind::Search) {
        chips.push(badge_pill(look, tr("Search"), BadgeTone::Muted));
    }
}

fn push_preview_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(matcher) = &desc.manifest.preview else {
        return;
    };
    for ext in &matcher.extensions {
        let trimmed = ext.trim().trim_start_matches('.');
        if !trimmed.is_empty() {
            chips.push(badge_pill(look, format!(".{trimmed}"), BadgeTone::Muted));
        }
    }
    for mime in &matcher.mime_types {
        let trimmed = mime.trim();
        if !trimmed.is_empty() {
            chips.push(badge_pill(look, trimmed.to_owned(), BadgeTone::Muted));
        }
    }
    for glob in &matcher.filename_globs {
        if !glob.is_empty() {
            chips.push(badge_pill(look, glob.clone(), BadgeTone::Muted));
        }
    }
}

fn push_annotation_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(annotations) = &desc.manifest.annotations else {
        return;
    };
    for col in &annotations.columns {
        let title = PluginText::of(desc).title(&col.title);
        if !title.is_empty() {
            chips.push(badge_pill(look, title, BadgeTone::Muted));
        }
    }
}

fn push_sidebar_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(sidebar) = &desc.manifest.sidebar else {
        return;
    };
    for section in &sidebar.sections {
        let title = PluginText::of(desc).title(&section.title);
        if !title.is_empty() {
            chips.push(badge_pill(look, title, BadgeTone::Muted));
        }
    }
}

fn push_capability_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    for cap in &desc.manifest.capabilities {
        let (label, tone) = capability_chip(*cap);
        chips.push(badge_pill(look, label, tone));
    }
}

fn push_process_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(policy) = &desc.manifest.process else {
        return;
    };
    let programs: Vec<&str> = policy
        .allowed_programs
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|prog| !prog.is_empty())
        .collect();
    if !programs.is_empty() {
        chips.push(badge_pill(look, programs.join(", "), BadgeTone::Warning));
    }
    let scope_label = match policy.scope {
        ProcessScope::ActiveFile => None,
        ProcessScope::Directory => Some("directory"),
        ProcessScope::AncestorRoot => Some("ancestor_root"),
    };
    if let Some(scope) = scope_label {
        chips.push(badge_pill(look, scope.to_owned(), BadgeTone::Muted));
    }
}

fn push_unix_http_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(policy) = &desc.manifest.unix_http else {
        return;
    };
    // The whole path: a file name alone does not say whose socket it is.
    let mut sockets: Vec<&str> = Vec::new();
    for socket in policy.allowed_sockets.iter().map(|socket| socket.trim()) {
        if !socket.is_empty() && !sockets.contains(&socket) {
            sockets.push(socket);
        }
    }
    chips.extend(
        sockets
            .into_iter()
            .map(|socket| badge_pill(look, socket.to_owned(), BadgeTone::Warning)),
    );
    let paths: Vec<&str> = policy
        .allowed_paths
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .collect();
    if !paths.is_empty() {
        chips.push(badge_pill(look, paths.join(", "), BadgeTone::Muted));
    }
}

fn capability_chip(cap: Capability) -> (String, BadgeTone) {
    match cap {
        Capability::Clipboard => (tr("plugin_capability.clipboard"), BadgeTone::Muted),
        Capability::Fs => (tr("plugin_capability.fs"), BadgeTone::Muted),
        Capability::Timer => (tr("plugin_capability.timer"), BadgeTone::Muted),
        Capability::Process => (tr("plugin_capability.process"), BadgeTone::Warning),
        Capability::UnixHttp => (tr("plugin_capability.unix_http"), BadgeTone::Warning),
    }
}

fn health_badge(look: &Look, health: &PluginHealth) -> El {
    match health {
        PluginHealth::Active => badge_pill(look, tr("Active"), BadgeTone::Success),
        PluginHealth::Disabled => badge_pill(look, tr("Disabled"), BadgeTone::Muted),
        PluginHealth::Error { .. } => badge_pill(look, tr("Error"), BadgeTone::Danger),
    }
}
