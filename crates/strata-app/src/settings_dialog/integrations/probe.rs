// SPDX-License-Identifier: MIT

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use rune::{Pixels, Tx};
use strata_core::i18n::tr;
use strata_desktop::services::{
    extras::integrations as installed_extras,
    integration_catalog::{self, Entry, Installation, RequirementResult, Status},
    package_manager::PackageManager,
};

use super::{
    CatalogRow, ExtraRow, IntegrationsState, ManualRow, MutationFocus, MutationOutcomeFocus,
    PendingFocus, REFRESH_KEY, confirm_key, enabled_key, install_key, installed, reload_providers,
    remove_key, update_key,
};
use crate::{
    App,
    settings_dialog::{PageId, extras},
    slots::WeakLater,
};

struct DecodedIcon {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl DecodedIcon {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
        let (width, height) = rgba.dimensions();
        Some(Self {
            width,
            height,
            rgba: rgba.into_raw(),
        })
    }

    fn into_pixels(self) -> Pixels {
        let pixels = Pixels::new();
        pixels.set(self.width, self.height, self.rgba);
        pixels
    }
}

struct ScannedCatalogRow {
    entry: Entry,
    status: Status,
    enabled: bool,
    icon: Option<DecodedIcon>,
    extra: Option<ExtraRow>,
}

struct ScannedManualRow {
    installation: Installation,
    icon: Option<DecodedIcon>,
}

struct ScanPayload {
    rows: Vec<ScannedCatalogRow>,
    manual: Vec<ScannedManualRow>,
    manager: Option<PackageManager>,
}

pub(super) fn start_scan(app: &mut App) -> u64 {
    let state = &mut app.settings_dialog.integrations;
    let generation = state.next_scan_generation();
    let active_scan = Arc::clone(&state.active_scan);
    let weak = state.later.downgrade();
    let catalog_loader = Arc::clone(&state.source.catalog);
    let detect_manager = Arc::clone(&state.source.detect_manager);
    let root = state.source.root.clone();

    glib::MainContext::default().spawn_local(async move {
        let scanned = gio::spawn_blocking(move || {
            scan_blocking(&*catalog_loader, &*detect_manager, root.as_deref())
        })
        .await;
        if active_scan.load(Ordering::Acquire) != generation {
            return;
        }
        let Ok(payload) = scanned else {
            return;
        };
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app, tx| apply_scan(app, generation, payload, tx));
    });
    extras::refresh_installed(app);
    generation
}

fn scan_blocking(
    catalog_loader: &dyn Fn() -> Vec<Entry>,
    detect_manager: &dyn Fn() -> Option<PackageManager>,
    root: Option<&std::path::Path>,
) -> ScanPayload {
    let entries = catalog_loader();
    let mut rows: Vec<ScannedCatalogRow> = entries
        .into_iter()
        .map(|entry| {
            let status = root.map_or(Status::NotInstalled, |dir| {
                integration_catalog::status(&entry, dir)
            });
            let enabled = root.is_none_or(|dir| integration_catalog::enabled(dir, &entry.id));
            let icon = entry.icon_bytes().and_then(DecodedIcon::decode);
            ScannedCatalogRow {
                entry,
                status,
                enabled,
                icon,
                extra: None,
            }
        })
        .collect();
    rows.extend(root.map_or_else(Vec::new, |dir| scan_extras(dir, &rows)));
    let manual: Vec<ScannedManualRow> = root
        .map(|dir| {
            let catalog: Vec<Entry> = rows.iter().map(|row| row.entry.clone()).collect();
            integration_catalog::manual_installations(dir, &catalog)
        })
        .unwrap_or_default()
        .into_iter()
        .map(|installation| {
            let icon = installation.icon.as_deref().and_then(DecodedIcon::decode);
            ScannedManualRow { installation, icon }
        })
        .collect();
    let manager = detect_manager();
    ScanPayload {
        rows,
        manual,
        manager,
    }
}

/// The integrations installed from the community list. One that Strata now bundles is updated
/// from the bundled copy instead.
fn scan_extras(root: &std::path::Path, bundled: &[ScannedCatalogRow]) -> Vec<ScannedCatalogRow> {
    installed_extras::installed(root)
        .into_iter()
        .filter(|found| !bundled.iter().any(|row| row.entry.id == found.entry.id))
        .map(|found| ScannedCatalogRow {
            status: Status::Installed {
                update: false,
                modified: found.modified,
            },
            enabled: integration_catalog::enabled(root, &found.entry.id),
            icon: found.entry.icon_bytes().and_then(DecodedIcon::decode),
            entry: found.entry,
            extra: Some(ExtraRow {
                fingerprint: found.fingerprint,
                has_previous: found.has_previous,
            }),
        })
        .collect()
}

fn apply_scan(app: &mut App, generation: u64, payload: ScanPayload, tx: &mut Tx) -> bool {
    if !app.settings_dialog.is_open() {
        return false;
    }
    let state = &mut app.settings_dialog.integrations;
    if state.scan_generation != generation {
        return false;
    }
    state.manager = payload.manager;
    state.rows = payload
        .rows
        .into_iter()
        .map(|row| CatalogRow {
            entry: row.entry,
            status: row.status,
            enabled: row.enabled,
            logo: row.icon.map(DecodedIcon::into_pixels),
            extra: row.extra,
        })
        .collect();
    state.manual = payload
        .manual
        .into_iter()
        .map(|row| ManualRow {
            installation: row.installation,
            logo: row.icon.map(DecodedIcon::into_pixels),
        })
        .collect();
    state.loaded = true;
    if state.category.is_some_and(|selected| {
        let mut bundled = state.rows.iter().filter(|row| row.extra.is_none());
        bundled.all(|row| row.entry.category != selected)
    }) {
        state.category = None;
    }
    let unchecked: Vec<Entry> = state
        .rows
        .iter()
        .filter(|row| !state.requirements.contains_key(&row.entry.id))
        .map(|row| row.entry.clone())
        .collect();
    if !unchecked.is_empty() {
        let handle = ScanHandle {
            weak: state.later.downgrade(),
            active_scan: Arc::clone(&state.active_scan),
            generation,
        };
        let checker = Arc::clone(&state.source.check);
        spawn_requirement_check(handle, checker, unchecked);
    }
    restore_focus_after_scan(app, generation, tx);
    true
}

struct ScanHandle {
    weak: WeakLater<App>,
    active_scan: Arc<AtomicU64>,
    generation: u64,
}

fn spawn_requirement_check(handle: ScanHandle, checker: super::Checker, entries: Vec<Entry>) {
    glib::MainContext::default().spawn_local(async move {
        let active_scan = handle.active_scan;
        let generation = handle.generation;
        let results = gio::spawn_blocking(move || {
            let mut checked = Vec::with_capacity(entries.len());
            for entry in entries {
                if active_scan.load(Ordering::Acquire) != generation {
                    return Vec::new();
                }
                let reqs = checker(&entry);
                checked.push((entry.id, reqs));
            }
            checked
        })
        .await;
        let Ok(results) = results else {
            return;
        };
        if results.is_empty() {
            return;
        }
        let Some(later) = handle.weak.upgrade() else {
            return;
        };
        later.then(move |app, _| apply_requirements(app, generation, results));
    });
}

fn apply_requirements(
    app: &mut App,
    generation: u64,
    results: Vec<(String, Vec<RequirementResult>)>,
) -> bool {
    if !app.settings_dialog.is_open() {
        return false;
    }
    let state = &mut app.settings_dialog.integrations;
    if state.scan_generation != generation {
        return false;
    }
    state.requirements.extend(results);
    true
}

struct MutationResult {
    id: String,
    token: u64,
    outcome: Option<Result<(), String>>,
}

pub(super) fn run_mutation(
    app: &mut App,
    id: String,
    focus: Option<MutationFocus>,
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    let state = &mut app.settings_dialog.integrations;
    let token = state.next_mutation_token();
    state.busy.insert(id.clone(), token);
    state.row_messages.remove(&id);
    state.confirmations.remove(&id);
    if let Some(focus) = focus {
        state.pending_focus = Some(PendingFocus {
            token,
            target: focus.target,
            ring: focus.ring,
            await_scan: None,
        });
    }
    let weak = state.later.downgrade();

    glib::MainContext::default().spawn_local(async move {
        let outcome = gio::spawn_blocking(work).await.ok();
        let Some(later) = weak.upgrade() else {
            return;
        };
        let result = MutationResult { id, token, outcome };
        later.then(move |app, tx| finish_mutation(app, result, tx));
    });
}

fn finish_mutation(app: &mut App, result: MutationResult, tx: &mut Tx) -> bool {
    let MutationResult { id, token, outcome } = result;
    let owned = app.settings_dialog.integrations.busy.get(&id).copied() == Some(token);
    if owned {
        app.settings_dialog.integrations.busy.remove(&id);
    }
    let show_in_page =
        app.settings_dialog.is_open() && app.settings_dialog.page == PageId::Integrations;
    if matches!(outcome, Some(Ok(()))) {
        let reloaded = reload_providers(app);
        if show_in_page {
            let scan_gen = start_scan(app);
            if let Some(pending) = app.settings_dialog.integrations.pending_focus.as_mut()
                && pending.token == token
            {
                pending.await_scan = Some(scan_gen);
            }
        } else {
            extras::refresh_installed(app);
            clear_pending_for_token(app, token);
        }
        return owned || show_in_page || reloaded;
    }
    if !app.settings_dialog.is_open() || !owned {
        clear_pending_for_token(app, token);
        return false;
    }
    let message = match outcome {
        Some(Err(error)) => {
            rust_i18n::t!("The change failed: %{error}", error = error).into_owned()
        }
        _ => tr("The change failed."),
    };
    app.settings_dialog
        .integrations
        .row_messages
        .insert(id, message);
    restore_focus_after_error(app, token, tx);
    true
}

fn clear_pending_for_token(app: &mut App, token: u64) {
    let _ = app
        .settings_dialog
        .integrations
        .pending_focus
        .take_if(|pending| pending.token == token);
}

fn should_restore_focus(app: &App, id: &str, tx: &Tx) -> bool {
    if !app.settings_dialog.is_open() || app.settings_dialog.page != PageId::Integrations {
        return false;
    }
    let Some(focused) = tx.focused() else {
        return true;
    };
    focused == PageId::Integrations.nav_key()
        || focused == enabled_key(id)
        || focused == install_key(id)
        || focused == update_key(id)
        || focused == remove_key(id)
        || focused == confirm_key(id)
}

fn restore_focus_after_error(app: &mut App, token: u64, tx: &mut Tx) {
    let Some(pending) = app
        .settings_dialog
        .integrations
        .pending_focus
        .take_if(|pending| pending.token == token)
    else {
        return;
    };
    if should_restore_focus(app, pending.target.id(), tx) {
        tx.focus_when_shown(pending.target.error_key(), pending.ring);
    }
}

fn restore_focus_after_scan(app: &mut App, generation: u64, tx: &mut Tx) {
    let Some(pending) = app
        .settings_dialog
        .integrations
        .pending_focus
        .take_if(|pending| {
            pending
                .await_scan
                .is_some_and(|needed| needed <= generation)
        })
    else {
        return;
    };
    if !should_restore_focus(app, pending.target.id(), tx) {
        return;
    }
    let key = resolve_post_scan_focus(&app.settings_dialog.integrations, &pending.target);
    tx.focus_when_shown(key, pending.ring);
}

fn resolve_post_scan_focus(state: &IntegrationsState, target: &MutationOutcomeFocus) -> String {
    match target {
        MutationOutcomeFocus::RowEnabled { id, .. } => {
            if is_installed_unlocked(state, id) {
                enabled_key(id)
            } else {
                visible_install_key(state, id).unwrap_or_else(|| REFRESH_KEY.to_owned())
            }
        }
        MutationOutcomeFocus::AfterRemove { id, index } => {
            nearest_unlocked_installed(state, index.unwrap_or(0))
                .or_else(|| visible_install_key(state, id))
                .unwrap_or_else(|| REFRESH_KEY.to_owned())
        }
    }
}

fn is_installed_unlocked(state: &IntegrationsState, id: &str) -> bool {
    if state.busy.contains_key(id) || state.confirmations.contains_key(id) {
        return false;
    }
    state
        .rows
        .iter()
        .any(|row| row.entry.id == id && row.status != Status::NotInstalled)
        || state.manual.iter().any(|row| row.installation.id == id)
}

fn nearest_unlocked_installed(state: &IntegrationsState, preferred: usize) -> Option<String> {
    let ordered = installed::ordered_ids(state);
    let unlocked =
        |id: &String| !state.busy.contains_key(id) && !state.confirmations.contains_key(id);
    let start = preferred.min(ordered.len());
    ordered[start..]
        .iter()
        .find(|id| unlocked(id))
        .or_else(|| ordered[..start].iter().rev().find(|id| unlocked(id)))
        .map(|id| enabled_key(id))
}

fn visible_install_key(state: &IntegrationsState, id: &str) -> Option<String> {
    if state.busy.contains_key(id) {
        return None;
    }
    let visible = state.rows.iter().any(|row| {
        row.entry.id == id
            && row.status == Status::NotInstalled
            && row.entry.supported
            && state.category.is_none_or(|cat| row.entry.category == cat)
    });
    visible.then(|| install_key(id))
}
