// SPDX-License-Identifier: MIT

mod connecting;
mod mounting;

use gio::prelude::CancellableExt;
use rune::Tx;
use strata_core::{i18n::tr, model::Location};
use strata_fs::{
    app::{Browser, BrowserEvent},
    services::{LocationValidationError, MountStrategy},
};
use strata_kit::icons::IconName;

use crate::{
    App,
    error_dialog::{self, Error, Offer},
    mount_prompts::{operation::MountCredentials, withdraw_prompt},
    shell,
    slots::{Frame, Later, Listener, Part, Place, Setup, WeakLater},
};

struct ActiveMount {
    cancellable: gio::Cancellable,
    retry_prompt: Option<(u64, WeakLater<App>)>,
    scope: MountScope,
}

/// What a mount was started for, and so when its result is no longer wanted.
enum MountScope {
    /// A navigation outside Connect to Server; an explicit descent supersedes it.
    Navigation(u64),
    /// Something opened from, or reloaded in, the column showing this location.
    Column {
        depth: usize,
        location: Option<Location>,
    },
    /// Its starter decides.
    Open,
}

impl MountScope {
    fn is_current(&self, browser: &Browser) -> bool {
        match self {
            Self::Navigation(generation) => browser.navigation_generation() == *generation,
            Self::Column { depth, location } => browser.location_at(*depth) == *location,
            Self::Open => true,
        }
    }
}

struct MountedAttempt {
    generation: u64,
    locations: Vec<Location>,
}

impl MountedAttempt {
    fn contains(&self, generation: u64, target: &Location) -> bool {
        self.generation == generation
            && self
                .locations
                .iter()
                .any(|location| same_location(location, target))
    }
}

/// The reports' texts, from the catalogs once, plus one-shot location credentials.
pub(crate) struct OpenFailed {
    from_listing: String,
    by_path: String,
    reveal_failed: String,
    administrator: String,
    connect_failed: String,
    later: Later<App>,
    pending_credentials: Option<(Location, MountCredentials)>,
    active_mount: Option<ActiveMount>,
    mounted_attempt: Option<MountedAttempt>,
    wait: connecting::Wait,
    #[cfg(test)]
    mount_runner: Option<mounting::MountRunner>,
}

impl Drop for OpenFailed {
    fn drop(&mut self) {
        let Some(active) = self.active_mount.take() else {
            return;
        };
        active.cancellable.cancel();
        if let Some((id, window_later)) = active.retry_prompt
            && let Some(strong) = window_later.upgrade()
        {
            strong.then(move |app: &mut App, _| {
                withdraw_prompt(app, id);
                true
            });
        }
    }
}

#[derive(Clone, Copy)]
enum Opened {
    FromListing { parent_depth: usize },
    ByPath,
}

struct Rejection {
    opened: Opened,
    generation: u64,
    location: Location,
    error: LocationValidationError,
    reported: Option<Option<Location>>,
}

pub(crate) fn same_location(a: &Location, b: &Location) -> bool {
    match (a.uri_value(), b.uri_value()) {
        (Some(a), Some(b)) => a.trim_end_matches('/') == b.trim_end_matches('/'),
        _ => a == b,
    }
}

pub(crate) fn set_pending_credentials(
    app: &mut App,
    target: Location,
    credentials: Option<MountCredentials>,
) {
    app.open_failed.pending_credentials = credentials.map(|creds| (target, creds));
}

pub(crate) fn clear_pending_credentials(app: &mut App) {
    app.open_failed.pending_credentials = None;
}

fn clear_pending_credentials_for(app: &mut App, location: &Location) {
    let parent = location.parent();
    let matches = app
        .open_failed
        .pending_credentials
        .as_ref()
        .is_some_and(|(stored, _)| {
            same_location(stored, location)
                || parent
                    .as_ref()
                    .is_some_and(|parent| same_location(stored, parent))
        });
    if matches {
        app.open_failed.pending_credentials = None;
    }
}

#[cfg(test)]
pub(crate) fn has_pending_credentials(app: &App) -> bool {
    app.open_failed.pending_credentials.is_some()
}

fn take_pending_credentials(app: &mut App, target: &Location) -> Option<MountCredentials> {
    let (stored, credentials) = app.open_failed.pending_credentials.take()?;
    same_location(&stored, target).then_some(credentials)
}

fn cancel_active_mount_inner(app: &mut App) -> bool {
    let Some(active) = app.open_failed.active_mount.take() else {
        return false;
    };
    active.cancellable.cancel();
    if let Some((id, _)) = active.retry_prompt {
        withdraw_prompt(app, id);
        return true;
    }
    false
}

pub(crate) fn cancel_active_mount(app: &mut App) -> bool {
    let had_active = app.open_failed.active_mount.is_some();
    let withdrew = cancel_active_mount_inner(app);
    let mut cleared_awaited = false;
    if had_active {
        crate::location::clear_typed(app);
        let key = shell::tabs::shown_tab(app);
        if shell::tabs::clear_awaited(app, key) {
            cleared_awaited = true;
            shell::window_later(app).then(move |app, tx| {
                if shell::tabs::shown_tab(app) == key {
                    app.retitle(tx)
                } else {
                    false
                }
            });
        }
    }
    withdrew || cleared_awaited
}

pub(crate) fn cancel_active_mount_if_same(app: &mut App, cancellable: &gio::Cancellable) {
    if app
        .open_failed
        .active_mount
        .as_ref()
        .is_some_and(|active| &active.cancellable == cancellable)
    {
        cancel_active_mount(app);
    }
}

fn cancel_stale_active_mount(app: &mut App, generation: u64) -> bool {
    let stale = app.open_failed.active_mount.as_ref().is_some_and(
        |active| matches!(active.scope, MountScope::Navigation(expected) if expected != generation),
    );
    stale && cancel_active_mount(app)
}

fn track_active_mount(app: &mut App, cancellable: gio::Cancellable, scope: MountScope) {
    cancel_active_mount_inner(app);
    app.open_failed.active_mount = Some(ActiveMount {
        cancellable,
        retry_prompt: None,
        scope,
    });
}

fn replace_active_mount(app: &mut App, scope: MountScope) -> gio::Cancellable {
    let cancellable = gio::Cancellable::new();
    track_active_mount(app, cancellable.clone(), scope);
    cancellable
}

fn active_mount_is_current(app: &App, cancellable: &gio::Cancellable) -> bool {
    app.open_failed.active_mount.as_ref().is_some_and(|active| {
        &active.cancellable == cancellable && active.scope.is_current(&app.browser)
    })
}

pub(super) fn clear_active_mount_if_same(app: &mut App, cancellable: &gio::Cancellable) {
    if app
        .open_failed
        .active_mount
        .as_ref()
        .is_some_and(|active| &active.cancellable == cancellable)
    {
        app.open_failed.active_mount = None;
    }
}

pub(super) fn set_active_mount_retry_prompt(
    app: &mut App,
    cancellable: &gio::Cancellable,
    prompt_id: u64,
) {
    let window_later = shell::window_later(app).downgrade();
    if let Some(active) = app.open_failed.active_mount.as_mut()
        && &active.cancellable == cancellable
    {
        active.retry_prompt = Some((prompt_id, window_later));
    }
}

pub(super) fn clear_active_mount_retry_prompt(app: &mut App, cancellable: &gio::Cancellable) {
    if let Some(active) = app.open_failed.active_mount.as_mut()
        && &active.cancellable == cancellable
    {
        active.retry_prompt = None;
    }
}

pub(super) fn record_mounted_attempt(
    app: &mut App,
    generation: u64,
    original: &Location,
    resolved: &Location,
) {
    let mut locations = vec![original.clone()];
    if !same_location(original, resolved) {
        locations.push(resolved.clone());
    }
    app.open_failed.mounted_attempt = Some(MountedAttempt {
        generation,
        locations,
    });
}

fn already_mounted(app: &App, generation: u64, target: &Location) -> bool {
    app.open_failed
        .mounted_attempt
        .as_ref()
        .is_some_and(|attempt| attempt.contains(generation, target))
}

#[cfg(test)]
pub(crate) fn set_mount_runner(app: &mut App, runner: Option<mounting::MountRunner>) {
    app.open_failed.mount_runner = runner;
}

pub(crate) use connecting::overlay as connecting_overlay;
#[cfg(test)]
pub(crate) use mounting::MountRunner;
pub(crate) use mounting::mount_then;

fn reported(
    browser: &Browser,
    location: &Location,
    error: &LocationValidationError,
) -> Option<Option<Location>> {
    match error {
        LocationValidationError::NotAuthorized
        | LocationValidationError::NotMounted(_)
        | LocationValidationError::Mountable(_) => None,
        LocationValidationError::Inaccessible => Some(browser.administrator_alternative(location)),
        _ => Some(None),
    }
}

/// `message`, with a way around network discovery when that is what failed.
pub(super) fn explained(location: &Location, message: String) -> String {
    if strata_fs::services::is_network_root(location) {
        crate::location::labels::with_address_hint(&message)
    } else {
        message
    }
}

fn report(app: &mut App, rejection: &Rejection, admin: Option<Location>) {
    let texts = &app.open_failed;
    let title = match rejection.opened {
        Opened::FromListing { .. } => &texts.from_listing,
        Opened::ByPath => &texts.by_path,
    };
    let message = explained(&rejection.location, rejection.error.message());
    let failure = Error::new(title.clone(), message);
    let failure = match admin {
        Some(administrator) => failure.offering(Offer::new(
            texts.administrator.clone(),
            IconName::Lock,
            move |app: &mut App| app.browser.navigate_location(administrator.clone(), true),
        )),
        None => failure,
    };
    error_dialog::show(app, failure);
}

pub(crate) fn report_disconnected(app: &mut App) {
    let title = app.open_failed.by_path.clone();
    let view = shell::view_focus(app);
    error_dialog::show(
        app,
        Error::new(title, tr("The location is not mounted")).returning_to(view),
    );
}

/// Whether a remount of the column's share was started.
pub(crate) fn retry_disconnected(app: &mut App, depth: usize) -> bool {
    if !app.browser.column_disconnected(depth) {
        return false;
    }
    let Some(location) = app.browser.location_at(depth) else {
        return false;
    };
    if !strata_fs::services::is_network_share(&location) {
        return false;
    }
    mounting::mount_then_retry_column(app, depth, location);
    true
}

pub(crate) fn typed_refused(app: &mut App, error: &LocationValidationError) {
    let title = app.open_failed.by_path.clone();
    let view = shell::view_focus(app);
    error_dialog::show(app, Error::new(title, error.message()).returning_to(view));
}

fn report_reveal_failed(app: &mut App, location: &Location) {
    clear_pending_credentials_for(app, location);
    let title = app.open_failed.reveal_failed.clone();
    let message = rust_i18n::t!(
        "%{path} is not available in the loaded folder.",
        path = location.display_path()
    )
    .into_owned();
    let view = shell::view_focus(app);
    error_dialog::show(app, Error::new(title, message).returning_to(view));
}

fn mount_target(error: &LocationValidationError) -> Option<(Location, MountStrategy)> {
    match error {
        LocationValidationError::NotMounted(location) => {
            Some((location.clone(), MountStrategy::EnclosingVolume))
        }
        LocationValidationError::Mountable(location) => {
            Some((location.clone(), MountStrategy::Mountable))
        }
        _ => None,
    }
}

fn start_mount(app: &mut App, opened: Opened, target: Location, strategy: MountStrategy) {
    match opened {
        Opened::FromListing { parent_depth } => {
            mounting::mount_then_descend(app, parent_depth, target, strategy);
        }
        Opened::ByPath => mounting::mount_then_navigate(app, target, strategy),
    }
}

fn try_mount_rejection(app: &mut App, rejection: &Rejection) -> Option<Option<Location>> {
    let Some((target, strategy)) = mount_target(&rejection.error) else {
        return rejection.reported.clone();
    };
    if already_mounted(app, rejection.generation, &target) {
        app.open_failed.mounted_attempt = None;
        return Some(None);
    }
    start_mount(app, rejection.opened, target, strategy);
    None
}

fn fail_by_path_rejection(app: &mut App, error: &LocationValidationError, tx: &mut Tx) -> bool {
    clear_pending_credentials(app);
    app.browser.cancel_deferred_reveal();
    crate::properties::clear_pending_reveal(app);
    crate::location::clear_typed(app);
    shell::tabs::clear_awaited_and_retitle(app, shell::tabs::shown_tab(app), tx);
    crate::connect_server::fail_pending(app, error)
}

fn handle_rejection(app: &mut App, rejection: Rejection, tx: &mut Tx) {
    let mount_requested = mount_target(&rejection.error).is_some();
    let reported = try_mount_rejection(app, &rejection);
    if mount_requested && reported.is_none() {
        return;
    }
    let tab = shell::tabs::shown_tab(app);
    let restored =
        matches!(rejection.opened, Opened::ByPath) && shell::tabs::take_restored_remote(app, tab);
    if matches!(rejection.opened, Opened::ByPath)
        && fail_by_path_rejection(app, &rejection.error, tx)
    {
        return;
    }
    if let Some(admin) = reported {
        report(app, &rejection, admin);
    }
    if restored && app.browser.active_location().is_none() {
        shell::tabs::session::fallback_restored_tab(app, tab, tx);
    }
}

/// Nothing is drawn: the report is the error dialog's.
fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<rune::El> {
    None
}

impl Part for OpenFailed {
    const PLACE: Place<App> = Place::Overlays(nothing);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            from_listing: tr("Unable to open directory"),
            by_path: tr("Unable to open location"),
            reveal_failed: tr("Unable to select file"),
            administrator: tr("Open as Administrator"),
            connect_failed: tr("Unable to connect"),
            later: setup.later.clone(),
            pending_credentials: None,
            active_mount: None,
            mounted_attempt: None,
            wait: connecting::Wait::default(),
            #[cfg(test)]
            mount_runner: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| match event {
            BrowserEvent::NavigationStarting { .. } => {
                let generation = browser.navigation_generation();
                heard.then(move |app: &mut App, _| cancel_stale_active_mount(app, generation));
            }
            BrowserEvent::Reset => {
                heard.then(|app: &mut App, _| {
                    clear_pending_credentials(app);
                    let withdrew = cancel_active_mount(app);
                    app.open_failed.mounted_attempt = None;
                    withdrew
                });
            }
            BrowserEvent::NavigationRejected {
                parent_depth,
                location,
                error,
            } => {
                let rejection = Rejection {
                    opened: Opened::FromListing {
                        parent_depth: *parent_depth,
                    },
                    generation: browser.navigation_generation(),
                    reported: reported(browser, location, error),
                    location: location.clone(),
                    error: error.clone(),
                };
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    handle_rejection(app, rejection, tx);
                    true
                });
            }
            BrowserEvent::LocationNavigationRejected { location, error } => {
                let rejection = Rejection {
                    opened: Opened::ByPath,
                    generation: browser.navigation_generation(),
                    reported: reported(browser, location, error),
                    location: location.clone(),
                    error: error.clone(),
                };
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    handle_rejection(app, rejection, tx);
                    true
                });
            }
            BrowserEvent::LocationRevealFailed { location } => {
                let location = location.clone();
                heard.then(move |app: &mut App, _| {
                    report_reveal_failed(app, &location);
                    true
                });
            }
            BrowserEvent::DisconnectedOperationRejected { .. } => {
                heard.then(move |app: &mut App, _| {
                    report_disconnected(app);
                    true
                });
            }
            _ => {}
        }))
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        connecting::poll(app, clock, tx)
    }
}

#[cfg(test)]
mod tests;
