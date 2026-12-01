// SPDX-License-Identifier: MIT

#[cfg(test)]
pub(super) mod tests;

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    future::Future,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll, Waker},
};

use gio::prelude::*;
use glib::variant::{Handle, ObjectPath, ToVariant};
use strata_core::i18n::tr;
use strata_fs::services::{UNEXPECTED_SYSTEM_ERROR, gio_error_message, io_error_message};

use crate::{
    App,
    error_dialog::{self, Error},
    shell,
    slots::Later,
};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const OPEN_URI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const CALL_TIMEOUT_MSEC: i32 = 15_000;
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PortalOutcome {
    Opened,
    Cancelled,
    Failed(String),
}

enum PortalTarget {
    Local(gio::UnixFDList, i32),
    Uri(String),
}

/// Opens each file through `org.freedesktop.portal.OpenURI` one after another so
/// desktop choosers do not stack; cancelling or failing stops the remaining batch.
pub(super) async fn open_files(files: Vec<gio::File>, always_ask: bool, later: Later<App>) {
    let connection = match gio::bus_get_future(gio::BusType::Session).await {
        Ok(connection) => connection,
        Err(error) => {
            if !error.matches(gio::IOErrorEnum::Cancelled) {
                report_error(&later, gio_error_message(&error));
            }
            return;
        }
    };
    open_files_on(&connection, files, always_ask, later).await;
}

async fn open_files_on(
    connection: &gio::DBusConnection,
    files: Vec<gio::File>,
    always_ask: bool,
    later: Later<App>,
) {
    for file in files {
        match open_on_connection(connection, &file, always_ask).await {
            PortalOutcome::Opened => continue,
            PortalOutcome::Cancelled => return,
            PortalOutcome::Failed(message) => {
                report_error(&later, message);
                return;
            }
        }
    }
}

fn report_error(later: &Later<App>, message: String) {
    later.then(move |app, tx| {
        error_dialog::show(app, Error::new(tr("Unable to open file"), message));
        shell::settle(app, tx);
        true
    });
}

pub(super) async fn open_on_connection(
    connection: &gio::DBusConnection,
    file: &gio::File,
    always_ask: bool,
) -> PortalOutcome {
    let target = match prepare_target(file).await {
        Ok(target) => target,
        Err(outcome) => return outcome,
    };

    let token = next_handle_token();
    let slot = Arc::new(Mutex::new(ResponseSlot::default()));
    let _closed = watch_connection_closed(connection, Arc::clone(&slot));
    // Subscribe before invoking the portal without pinning a predicted object
    // path so a fast Response cannot be dropped on a non-predicted legacy path
    // between the method return arriving and the main loop resuming.
    let subscription = subscribe_response(connection, Arc::clone(&slot));

    let request_path = match call_open_portal(connection, target, &token, always_ask).await {
        Ok(path) => path,
        Err(outcome) => {
            drop(subscription);
            return outcome;
        }
    };

    bind_request_path(&slot, request_path);

    let outcome = ResponseFuture { slot }.await;
    drop(subscription);
    outcome
}

async fn prepare_target(file: &gio::File) -> Result<PortalTarget, PortalOutcome> {
    if file.is_native()
        && let Some(path) = file.path()
    {
        let opened = open_local_file(path).await?;
        let fd_list = gio::UnixFDList::new();
        let index = fd_list
            .append(&opened)
            .map_err(|error| dbus_call_outcome(&error))?;
        return Ok(PortalTarget::Local(fd_list, index));
    }
    Ok(PortalTarget::Uri(file.uri().to_string()))
}

async fn open_local_file(path: PathBuf) -> Result<File, PortalOutcome> {
    // `O_NONBLOCK` prevents `open(2)` on a writerless FIFO from blocking a GLib worker thread forever.
    match gio::spawn_blocking(move || {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
    })
    .await
    {
        Ok(Ok(file)) => Ok(file),
        Ok(Err(error)) => Err(PortalOutcome::Failed(io_error_message(&error))),
        Err(_) => Err(PortalOutcome::Failed(tr(UNEXPECTED_SYSTEM_ERROR))),
    }
}

async fn call_open_portal(
    connection: &gio::DBusConnection,
    target: PortalTarget,
    token: &str,
    always_ask: bool,
) -> Result<String, PortalOutcome> {
    let options = open_options(token, always_ask);
    let reply = match target {
        PortalTarget::Local(fd_list, fd_index) => {
            let params = ("", Handle(fd_index), options).to_variant();
            connection
                .call_with_unix_fd_list_future(
                    Some(PORTAL_BUS),
                    PORTAL_PATH,
                    OPEN_URI_IFACE,
                    "OpenFile",
                    Some(&params),
                    None,
                    gio::DBusCallFlags::NONE,
                    CALL_TIMEOUT_MSEC,
                    Some(&fd_list),
                )
                .await
                .map(|(variant, _)| variant)
        }
        PortalTarget::Uri(uri) => {
            let params = ("", uri.as_str(), options).to_variant();
            connection
                .call_future(
                    Some(PORTAL_BUS),
                    PORTAL_PATH,
                    OPEN_URI_IFACE,
                    "OpenURI",
                    Some(&params),
                    None,
                    gio::DBusCallFlags::NONE,
                    CALL_TIMEOUT_MSEC,
                )
                .await
        }
    };
    let variant = reply.map_err(|error| dbus_call_outcome(&error))?;
    variant
        .get::<(ObjectPath,)>()
        .map(|(path,)| path.as_str().to_owned())
        .ok_or_else(|| PortalOutcome::Failed(tr(UNEXPECTED_SYSTEM_ERROR)))
}

fn open_options(token: &str, always_ask: bool) -> HashMap<&'static str, glib::Variant> {
    HashMap::from([
        ("handle_token", token.to_variant()),
        ("ask", always_ask.to_variant()),
    ])
}

fn next_handle_token() -> String {
    format!(
        "strata_open_{}_{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    )
}

fn dbus_call_outcome(error: &glib::Error) -> PortalOutcome {
    if error.matches(gio::IOErrorEnum::Cancelled) {
        PortalOutcome::Cancelled
    } else {
        PortalOutcome::Failed(gio_error_message(error))
    }
}

fn subscribe_response(
    connection: &gio::DBusConnection,
    slot: Arc<Mutex<ResponseSlot>>,
) -> gio::SignalSubscription {
    connection.subscribe_to_signal(
        Some(PORTAL_BUS),
        Some(REQUEST_IFACE),
        Some("Response"),
        None,
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            record_response(
                &slot,
                signal.object_path,
                parse_open_response(signal.parameters),
            );
        },
    )
}

fn watch_connection_closed(
    connection: &gio::DBusConnection,
    slot: Arc<Mutex<ResponseSlot>>,
) -> ClosedGuard<'_> {
    let closed_slot = Arc::clone(&slot);
    let handler = connection.connect_closed(move |_, _, error| {
        let message = error.map_or_else(|| tr(UNEXPECTED_SYSTEM_ERROR), gio_error_message);
        resolve_slot(&closed_slot, PortalOutcome::Failed(message));
    });
    if connection.is_closed() {
        resolve_slot(&slot, PortalOutcome::Failed(tr(UNEXPECTED_SYSTEM_ERROR)));
    }
    ClosedGuard {
        connection,
        handler: Some(handler),
    }
}

fn parse_open_response(parameters: &glib::Variant) -> PortalOutcome {
    let Some((code, _results)) = parameters.get::<(u32, HashMap<String, glib::Variant>)>() else {
        return PortalOutcome::Failed(tr(UNEXPECTED_SYSTEM_ERROR));
    };
    match code {
        RESPONSE_SUCCESS => PortalOutcome::Opened,
        RESPONSE_CANCELLED => PortalOutcome::Cancelled,
        _ => PortalOutcome::Failed(tr(UNEXPECTED_SYSTEM_ERROR)),
    }
}

fn record_response(slot: &Mutex<ResponseSlot>, path: &str, outcome: PortalOutcome) {
    let mut guard = slot.lock().unwrap_or_else(|error| error.into_inner());
    match guard.request_path.as_deref() {
        Some(expected) if expected == path => resolve_locked(&mut guard, outcome),
        Some(_) => {}
        None => {
            guard.buffered.entry(path.to_owned()).or_insert(outcome);
        }
    }
}

fn bind_request_path(slot: &Mutex<ResponseSlot>, path: String) {
    let mut guard = slot.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(outcome) = guard.buffered.remove(&path) {
        guard.result = Some(outcome);
    }
    guard.buffered.clear();
    guard.request_path = Some(path);
}

fn resolve_slot(slot: &Mutex<ResponseSlot>, outcome: PortalOutcome) {
    let mut guard = slot.lock().unwrap_or_else(|error| error.into_inner());
    resolve_locked(&mut guard, outcome);
}

fn resolve_locked(guard: &mut ResponseSlot, outcome: PortalOutcome) {
    if guard.result.is_none() {
        guard.result = Some(outcome);
        if let Some(waker) = guard.waker.take() {
            waker.wake();
        }
    }
}

struct ClosedGuard<'a> {
    connection: &'a gio::DBusConnection,
    handler: Option<glib::SignalHandlerId>,
}

impl Drop for ClosedGuard<'_> {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.connection.disconnect(handler);
        }
    }
}

#[derive(Default)]
struct ResponseSlot {
    request_path: Option<String>,
    buffered: HashMap<String, PortalOutcome>,
    result: Option<PortalOutcome>,
    waker: Option<Waker>,
}

struct ResponseFuture {
    slot: Arc<Mutex<ResponseSlot>>,
}

impl Future for ResponseFuture {
    type Output = PortalOutcome;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut guard = self.slot.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(outcome) = guard.result.take() {
            Poll::Ready(outcome)
        } else {
            guard.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}
