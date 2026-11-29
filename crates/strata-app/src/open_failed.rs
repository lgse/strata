// SPDX-License-Identifier: MIT

mod mounting;

use strata_core::{i18n::tr, model::Location};
use strata_fs::{
    app::{Browser, BrowserEvent},
    services::{LocationValidationError, MountStrategy},
};
use strata_kit::icons::IconName;

use crate::{
    App,
    error_dialog::{self, Error, Offer},
    mount_prompts::operation::MountCredentials,
    shell,
    slots::{Frame, Later, Listener, Part, Place, Setup},
};

/// The reports' texts, from the catalogs once, plus one-shot location credentials.
pub(crate) struct OpenFailed {
    from_listing: String,
    by_path: String,
    administrator: String,
    connect_failed: String,
    later: Later<App>,
    pending_credentials: Option<(Location, MountCredentials)>,
    #[cfg(test)]
    mount_runner: Option<mounting::MountRunner>,
}

#[derive(Clone, Copy)]
enum Opened {
    FromListing { parent_depth: usize },
    ByPath,
}

fn same_location(a: &Location, b: &Location) -> bool {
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

fn take_pending_credentials(app: &mut App, target: &Location) -> Option<MountCredentials> {
    let (stored, credentials) = app.open_failed.pending_credentials.take()?;
    same_location(&stored, target).then_some(credentials)
}

#[cfg(test)]
pub(crate) fn set_mount_runner(app: &mut App, runner: Option<mounting::MountRunner>) {
    app.open_failed.mount_runner = runner;
}

#[cfg(test)]
pub(crate) use mounting::MountRunner;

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

fn report(app: &mut App, opened: Opened, error: &LocationValidationError, admin: Option<Location>) {
    let texts = &app.open_failed;
    let title = match opened {
        Opened::FromListing { .. } => &texts.from_listing,
        Opened::ByPath => &texts.by_path,
    };
    let failure = Error::new(title.clone(), error.message());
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

pub(crate) fn typed_refused(app: &mut App, error: &LocationValidationError) {
    let title = app.open_failed.by_path.clone();
    let view = shell::view_focus(app);
    error_dialog::show(app, Error::new(title, error.message()).returning_to(view));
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

fn handle_rejection(
    app: &mut App,
    opened: Opened,
    error: &LocationValidationError,
    reported: Option<Option<Location>>,
) {
    if let Some((target, strategy)) = mount_target(error) {
        start_mount(app, opened, target, strategy);
        return;
    }
    if matches!(opened, Opened::ByPath) {
        clear_pending_credentials(app);
        app.browser.cancel_deferred_reveal();
        if crate::connect_server::fail_pending(app, error) {
            return;
        }
    }
    if let Some(admin) = reported {
        report(app, opened, error, admin);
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
            administrator: tr("Open as Administrator"),
            connect_failed: tr("Unable to connect"),
            later: setup.later.clone(),
            pending_credentials: None,
            #[cfg(test)]
            mount_runner: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| match event {
            BrowserEvent::Reset => {
                heard.then(|app: &mut App, _| {
                    clear_pending_credentials(app);
                    false
                });
            }
            BrowserEvent::NavigationRejected {
                parent_depth,
                location,
                error,
            } => {
                let opened = Opened::FromListing {
                    parent_depth: *parent_depth,
                };
                let reported = reported(browser, location, error);
                let error = error.clone();
                heard.then(move |app: &mut App, _| {
                    handle_rejection(app, opened, &error, reported);
                    true
                });
            }
            BrowserEvent::LocationNavigationRejected { location, error } => {
                let reported = reported(browser, location, error);
                let error = error.clone();
                heard.then(move |app: &mut App, _| {
                    handle_rejection(app, Opened::ByPath, &error, reported);
                    true
                });
            }
            _ => {}
        }))
    }
}

#[cfg(test)]
mod tests;
