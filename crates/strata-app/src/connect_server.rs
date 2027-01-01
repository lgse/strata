// SPDX-License-Identifier: MIT

pub(crate) mod recent;
mod recent_list;
mod view;

use std::path::PathBuf;
use std::time::Duration;

use gio::prelude::*;
use rune::{El, TextEdit, Tx};
use strata_core::model::Location;
use strata_fs::{
    adapters::{bookmarks, gio_file_for_location, location_for_file},
    app::BrowserEvent,
    services::{LocationValidationError, is_network_root},
};

use crate::{
    App,
    commands::{Action, Call, Holds, Outcome},
    mount_prompts::operation::credentials_from_location_input,
    open_failed, shell, sidebar,
    slots::{Frame, Later, Listener, Part, Place, Setup},
};

/// Minimum duration an asynchronous failure stays in **Connecting…** (`network_location.rs`).
pub(crate) const MIN_CONNECTING: Duration = Duration::from_secs(1);

enum Pending {
    Waiting {
        id: u64,
        target: Location,
        pin: bool,
        started_at: Option<f64>,
        cancellable: gio::Cancellable,
        mounting: bool,
    },
    Failed {
        message: String,
        started_at: Option<f64>,
    },
}

pub(super) struct Form {
    pub(super) generation: u64,
    pub(super) address: TextEdit,
    pub(super) pin: bool,
    pub(super) connecting: bool,
    pub(super) error: Option<String>,
    pub(super) attempt: u64,
    /// The list as it was while the dialog was open, so it keeps still as the dialog closes.
    pub(super) recent: Vec<Location>,
    pending: Option<Pending>,
}

impl Form {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            address: TextEdit::new(""),
            pin: false,
            connecting: false,
            error: None,
            attempt: 0,
            recent: recent::known().to_vec(),
            pending: None,
        }
    }

    pub(super) fn blocks_backdrop(&self) -> bool {
        self.connecting || !self.address.text.trim().is_empty()
    }

    fn clear_address(&mut self) {
        self.address = TextEdit::new("");
    }
}

pub(crate) struct ConnectServer {
    opened: u64,
    next_attempt: u64,
    open: bool,
    form: Option<Form>,
}

impl ConnectServer {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

impl Part for ConnectServer {
    const PLACE: Place<App> = Place::Dialogs(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            opened: 0,
            next_attempt: 0,
            open: false,
            form: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| match event {
            BrowserEvent::ColumnAdded { depth: 0, location } => {
                if is_network_root(location) {
                    recent::refresh();
                }
                let location = location.clone();
                let revealed = browser.preview_revealed_location();
                heard.then(move |app, tx| settle_column(app, &location, revealed.as_ref(), tx));
            }
            BrowserEvent::SelectionSetChanged {
                depth,
                take_focus: true,
                ..
            }
            | BrowserEvent::ColumnRefreshing { depth } => {
                if let Some(revealed) = browser.preview_revealed_location()
                    && let Some(column) = browser.location_at(*depth)
                {
                    heard.then(move |app, tx| settle_reveal(app, &column, &revealed, tx));
                }
            }
            _ => {}
        }))
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        poll_pending(app, clock, tx)
    }

    fn keyboard(app: &App) -> Option<Holds> {
        let state = &app.connect_server;
        let form = state.form.as_ref().filter(|_| state.open)?;
        Some(Holds::Modal {
            field: form.address.focused && !form.connecting,
        })
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("connect-to-server", connect_to_server)];
}

fn poll_pending(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(form) = app
        .connect_server
        .form
        .as_mut()
        .filter(|_| app.connect_server.open)
    else {
        return false;
    };
    match &mut form.pending {
        Some(Pending::Waiting { started_at, .. }) => {
            started_at.get_or_insert(clock);
            false
        }
        Some(Pending::Failed { started_at, .. }) => {
            let since = *started_at.get_or_insert(clock);
            let left = MIN_CONNECTING.as_secs_f64() - (clock - since);
            if left > 1e-6 {
                tx.wake_after(Duration::from_secs_f64(left));
                return false;
            }
            let Some(Pending::Failed { message, .. }) = form.pending.take() else {
                return false;
            };
            form.connecting = false;
            form.error = Some(message);
            form.attempt += 1;
            focus_address(form, tx);
            true
        }
        None => false,
    }
}

pub(crate) fn cancel_waiting(app: &mut App) {
    let cancellable = app
        .connect_server
        .form
        .as_mut()
        .and_then(|form| match form.pending.take() {
            Some(Pending::Waiting { cancellable, .. }) => Some(cancellable),
            other => {
                form.pending = other;
                None
            }
        });
    if let Some(cancellable) = cancellable {
        cancellable.cancel();
        open_failed::cancel_active_mount_if_same(app, &cancellable);
        open_failed::clear_pending_credentials(app);
        app.browser.bump_navigation_generation();
    }
}

fn connect_to_server(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    cancel_waiting(app);
    let state = &mut app.connect_server;
    state.opened += 1;
    state.form = Some(Form::new(state.opened));
    state.open = true;
    recent::refresh();
    Outcome::Ran
}

fn idle_form(app: &mut App) -> Option<&mut Form> {
    let state = &mut app.connect_server;
    let open = state.open;
    state.form.as_mut().filter(|form| open && !form.connecting)
}

fn focus_address(form: &mut Form, tx: &mut Tx) {
    form.address.focused = true;
    tx.focus_when_shown(view::address_key(form.generation), false);
}

pub(crate) fn start_mount_attempt(app: &mut App) -> Option<(u64, gio::Cancellable)> {
    let form = app
        .connect_server
        .form
        .as_mut()
        .filter(|_| app.connect_server.open)?;
    let Some(Pending::Waiting {
        id,
        cancellable,
        mounting,
        ..
    }) = form.pending.as_mut()
    else {
        return None;
    };
    *mounting = true;
    Some((*id, cancellable.clone()))
}

pub(crate) fn is_waiting_for(app: &App, attempt_id: u64) -> bool {
    app.connect_server
        .form
        .as_ref()
        .filter(|_| app.connect_server.open)
        .is_some_and(
            |form| matches!(form.pending, Some(Pending::Waiting { id, .. }) if id == attempt_id),
        )
}

pub(crate) fn retarget_attempt(app: &mut App, attempt_id: u64, location: Location) {
    let Some(form) = app
        .connect_server
        .form
        .as_mut()
        .filter(|_| app.connect_server.open)
    else {
        return;
    };
    if let Some(Pending::Waiting {
        id,
        target,
        mounting,
        ..
    }) = form.pending.as_mut()
        && *id == attempt_id
    {
        *target = location;
        *mounting = false;
    }
}

pub(crate) fn complete_active_attempt(
    app: &mut App,
    attempt_id: u64,
    location: Location,
    tx: &mut Tx,
) -> bool {
    let pin = app
        .connect_server
        .form
        .as_mut()
        .filter(|_| app.connect_server.open)
        .and_then(|form| match form.pending.take() {
            Some(Pending::Waiting { id, pin, .. }) if id == attempt_id => Some(pin),
            other => {
                form.pending = other;
                None
            }
        });
    let Some(pin) = pin else {
        return false;
    };
    open_failed::clear_pending_credentials(app);
    complete_open(app, location, pin, tx);
    true
}

pub(crate) fn fail_attempt(
    app: &mut App,
    attempt_id: u64,
    message: Option<String>,
    tx: &mut Tx,
) -> bool {
    let state = &mut app.connect_server;
    if !state.open {
        return false;
    }
    let Some(form) = state.form.as_mut() else {
        return false;
    };
    let started_at = match form.pending.take() {
        Some(Pending::Waiting { id, started_at, .. }) if id == attempt_id => started_at,
        other => {
            form.pending = other;
            return false;
        }
    };
    if let Some(message) = message {
        form.pending = Some(Pending::Failed {
            message,
            started_at,
        });
    } else {
        form.connecting = false;
        form.error = None;
        focus_address(form, tx);
    }
    true
}

pub(crate) fn fail_pending(app: &mut App, error: &LocationValidationError) -> bool {
    let state = &mut app.connect_server;
    if !state.open {
        return false;
    }
    let Some(form) = state.form.as_mut() else {
        return false;
    };
    let Some(Pending::Waiting {
        started_at,
        cancellable,
        ..
    }) = form.pending.take()
    else {
        return false;
    };
    form.pending = Some(Pending::Failed {
        message: error.message(),
        started_at,
    });
    cancellable.cancel();
    open_failed::cancel_active_mount_if_same(app, &cancellable);
    true
}

fn is_parent_reveal(target: &Location, column: &Location, revealed: &Location) -> bool {
    open_failed::same_location(target, revealed)
        && target
            .parent()
            .is_some_and(|parent| open_failed::same_location(&parent, column))
}

fn target_reached(target: &Location, column: &Location, revealed: Option<&Location>) -> bool {
    open_failed::same_location(target, column)
        || revealed.is_some_and(|file| is_parent_reveal(target, column, file))
}

fn settle_matching(
    app: &mut App,
    column: &Location,
    matches: impl FnOnce(&Location) -> bool,
    tx: &mut Tx,
) -> bool {
    let reached = app
        .connect_server
        .form
        .as_ref()
        .filter(|_| app.connect_server.open)
        .and_then(|form| match &form.pending {
            Some(Pending::Waiting {
                target,
                pin,
                mounting: false,
                ..
            }) if matches(target) => Some(*pin),
            _ => None,
        });
    let Some(pin) = reached else {
        return false;
    };
    open_failed::clear_pending_credentials(app);
    complete_open(app, column.clone(), pin, tx);
    true
}

fn settle_column(
    app: &mut App,
    column: &Location,
    revealed: Option<&Location>,
    tx: &mut Tx,
) -> bool {
    settle_matching(
        app,
        column,
        |target| target_reached(target, column, revealed),
        tx,
    )
}

fn settle_reveal(app: &mut App, column: &Location, revealed: &Location, tx: &mut Tx) -> bool {
    settle_matching(
        app,
        column,
        |target| is_parent_reveal(target, column, revealed),
        tx,
    )
}

fn complete_open(app: &mut App, location: Location, pin: bool, tx: &mut Tx) {
    recent::record(&location, recent::Opened::FromDialog);
    if pin {
        pin_location(shell::window_later(app), location);
    }
    let view = shell::view_focus(app).map(str::to_owned);
    app.connect_server.open = false;
    if let Some(form) = app.connect_server.form.as_mut() {
        form.connecting = false;
        form.pending = None;
        form.clear_address();
    }
    if let Some(view) = view {
        tx.focus(view, true);
    }
}

pub(super) fn clear_error(app: &mut App) {
    if let Some(form) = app.connect_server.form.as_mut() {
        form.error = None;
    }
}

pub(super) fn toggle_pin(app: &mut App) {
    if let Some(form) = app.connect_server.form.as_mut()
        && !form.connecting
    {
        form.pin = !form.pin;
    }
}

pub(super) fn cancel(app: &mut App) {
    cancel_waiting(app);
    app.connect_server.open = false;
    if let Some(form) = app.connect_server.form.as_mut() {
        form.connecting = false;
        form.pending = None;
        form.clear_address();
    }
}

pub(super) fn submit(app: &mut App, tx: &mut Tx) {
    if !app.connect_server.open {
        return;
    }
    let Some((generation, input, pin)) = app.connect_server.form.as_mut().and_then(|form| {
        if form.connecting {
            return None;
        }
        form.error = None;
        Some((
            form.generation,
            form.address.text.trim().to_owned(),
            form.pin,
        ))
    }) else {
        return;
    };
    open_failed::cancel_active_mount(app);
    app.browser.bump_navigation_generation();
    shell::publish(app);
    let previous = app.browser.active_location();
    let browser = app.browser.clone();
    let result = credentials_from_location_input(&input).and_then(|(clean, credentials)| {
        if credentials.is_some()
            && let Some(form) = app.connect_server.form.as_mut()
        {
            form.address = TextEdit::new(&clean);
        }
        browser
            .navigate_input_located(&clean, None)
            .map(|target| (target, credentials))
    });
    match result {
        Ok((target, credentials)) => {
            finish_submit_ok(
                app,
                SubmitTarget {
                    previous,
                    target,
                    credentials,
                    pin,
                },
                tx,
            );
        }
        Err(error) => finish_submit_err(app, generation, &error, tx),
    }
}

struct SubmitTarget {
    previous: Option<Location>,
    target: Location,
    credentials: Option<crate::mount_prompts::operation::MountCredentials>,
    pin: bool,
}

fn finish_submit_ok(app: &mut App, submit: SubmitTarget, tx: &mut Tx) {
    if submit
        .previous
        .as_ref()
        .is_some_and(|active| open_failed::same_location(active, &submit.target))
    {
        open_failed::clear_pending_credentials(app);
        complete_open(app, submit.target, submit.pin, tx);
        return;
    }
    open_failed::set_pending_credentials(app, submit.target.clone(), submit.credentials);
    app.connect_server.next_attempt += 1;
    let id = app.connect_server.next_attempt;
    if let Some(form) = app.connect_server.form.as_mut() {
        form.connecting = true;
        form.pending = Some(Pending::Waiting {
            id,
            target: submit.target,
            pin: submit.pin,
            started_at: None,
            cancellable: gio::Cancellable::new(),
            mounting: false,
        });
    }
}

fn finish_submit_err(app: &mut App, generation: u64, error: &LocationValidationError, tx: &mut Tx) {
    open_failed::clear_pending_credentials(app);
    if let Some(form) = app.connect_server.form.as_mut() {
        form.connecting = false;
        form.error = Some(error.message());
        form.attempt += 1;
        form.address.focused = true;
    }
    tx.focus_when_shown(view::address_key(generation), false);
}

fn pin_label(location: &Location) -> String {
    let name = location.display_name();
    if name.is_empty() {
        location.display_path()
    } else {
        name
    }
}

fn normalized_location(location: Location) -> Location {
    location_for_file(&gio_file_for_location(&location)).unwrap_or(location)
}

fn is_standard_place(location: &Location) -> bool {
    let Some(path) = location.native_path() else {
        return false;
    };
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    if path == home {
        return true;
    }
    [
        glib::UserDirectory::Desktop,
        glib::UserDirectory::Documents,
        glib::UserDirectory::Downloads,
        glib::UserDirectory::Music,
        glib::UserDirectory::Pictures,
        glib::UserDirectory::Videos,
    ]
    .into_iter()
    .filter_map(glib::user_special_dir)
    .any(|standard| standard == path)
}

fn pin_location(later: Later<App>, location: Location) {
    let location = normalized_location(location);
    if is_standard_place(&location) {
        return;
    }
    let label = pin_label(&location);
    let edit = move |contents: &[u8]| {
        let mut places = bookmarks::parse_pinned_places(contents);
        if places.iter().any(|(pinned, _)| *pinned == location) {
            return None;
        }
        places.push((location.clone(), label.clone()));
        Some(bookmarks::serialize_pinned_places(&places).into_bytes())
    };
    sidebar::update_bookmarks_or_report(later, edit);
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.connect_server;
    if let Some(form) = &state.form {
        view::build_dialog(app, form, state.open, frame.layer);
    }
    None
}

#[cfg(test)]
mod tests;
