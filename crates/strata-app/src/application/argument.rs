// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gio::prelude::*;
use rune::{El, Tx};
use strata_core::model::Location;
use strata_fs::{
    adapters::{gio_file_for_location, invalidate_mount_snapshot, reveal_target_for_file},
    app::BrowserEvent,
    services::sanitize_failure_message,
};

use crate::{
    App,
    mount_prompts::operation::{BoundOperation, OperationOptions},
    shell,
    slots::{Frame, Later, Listener, Part, Place, Setup, WeakLater},
};

mod view;

#[cfg(test)]
mod tests;

pub(crate) const CONNECTING_DELAY: Duration = Duration::from_secs(1);

/// What an argument is, as far as opening it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// It opens: a folder, or a location that mounts as one.
    Folder,
    /// It shows selected in its folder: a file, or a symbolic link, dangling or not, to one.
    Item,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    Connecting { generation: u64 },
    Unavailable { generation: u64, location: Location },
}

impl Status {
    const fn generation(&self) -> u64 {
        match self {
            Self::Connecting { generation } | Self::Unavailable { generation, .. } => *generation,
        }
    }
}

struct OpenRequest {
    cancellable: gio::Cancellable,
    operation: RefCell<Option<gio::MountOperation>>,
    timer: RefCell<Option<glib::SourceId>>,
    active: Cell<bool>,
}

impl OpenRequest {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            cancellable: gio::Cancellable::new(),
            operation: RefCell::new(None),
            timer: RefCell::new(None),
            active: Cell::new(true),
        })
    }

    fn set_operation(&self, operation: Option<gio::MountOperation>) {
        if !self.active.get() {
            if let Some(op) = operation {
                op.reply(gio::MountOperationResult::Aborted);
            }
            return;
        }
        *self.operation.borrow_mut() = operation;
    }

    fn finish(&self) {
        self.active.set(false);
        self.operation.borrow_mut().take();
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }

    fn abort(&self) {
        let was_active = self.active.replace(false);
        let operation = self.operation.borrow_mut().take();
        if was_active {
            self.cancellable.cancel();
            if let Some(op) = operation {
                op.reply(gio::MountOperationResult::Aborted);
            }
        }
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

#[cfg(test)]
pub(super) type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T>>>;

#[cfg(test)]
pub(super) trait ProbeOps {
    fn query_type(&self, file: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>>;
    fn is_symlink(&self, file: &gio::File) -> BoxFuture<bool>;
    fn mount_enclosing_volume(
        &self,
        file: &gio::File,
        operation: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>>;
}

/// Per-tab state for opening a location argument asynchronously with connecting and retry overlays.
pub(crate) struct OpenArgument {
    later: Later<App>,
    active: Option<Rc<OpenRequest>>,
    status: Option<Status>,
    #[cfg(test)]
    probe: Option<Rc<dyn ProbeOps>>,
    #[cfg(test)]
    connecting_delay: Option<Duration>,
}

impl OpenArgument {
    fn connecting_delay(&self) -> Duration {
        #[cfg(test)]
        if let Some(delay) = self.connecting_delay {
            return delay;
        }
        CONNECTING_DELAY
    }
}

impl Drop for OpenArgument {
    fn drop(&mut self) {
        if let Some(request) = self.active.take() {
            request.abort();
        }
    }
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for OpenArgument {
    const PLACE: Place<App> = Place::Overlays(nothing);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            active: None,
            status: None,
            #[cfg(test)]
            probe: None,
            #[cfg(test)]
            connecting_delay: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| {
            if matches!(event, BrowserEvent::Reset) {
                heard.then(|app: &mut App, _| clear_stale_status(app));
            }
        }))
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        abort_active(app);
    }
}

pub(crate) fn open(app: &mut App, location: Location) {
    let generation = app.browser.bump_navigation_generation();
    app.open_argument.active = None;
    app.open_argument.status = None;
    await_location_if_blank(app, &location);

    let request = OpenRequest::new();
    app.open_argument.active = Some(Rc::clone(&request));
    install_cleanup(app, generation, &request);
    install_connecting_timer(app, generation, &request);
    spawn_probe(app, generation, location, request);
}

pub(crate) fn overlay(app: &App) -> Option<El> {
    let status = app.open_argument.status.as_ref()?;
    if status.generation() != app.browser.navigation_generation() {
        return None;
    }
    Some(match status {
        Status::Connecting { .. } => view::connecting(&app.look),
        Status::Unavailable { location, .. } => view::unavailable(&app.look, location),
    })
}

pub(super) fn cancel(app: &mut App, tx: &mut Tx) {
    if let Some(request) = app.open_argument.active.take() {
        request.abort();
    }
    app.open_argument.status = None;
    shell::tabs::set_awaited(app, shell::tabs::shown_tab(app), None);
    app.browser.finish_navigation_cleanup();
    app.browser.bump_navigation_generation();
    shell::publish(app);
    app.browser
        .navigate_location(Location::local(crate::launch::home_directory()), true);
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
    shell::settle(app, tx);
}

pub(super) fn retry(app: &mut App, tx: &mut Tx) {
    let Some(Status::Unavailable { location, .. }) = app.open_argument.status.take() else {
        return;
    };
    open(app, location);
    shell::settle(app, tx);
}

fn await_location_if_blank(app: &mut App, location: &Location) {
    if app.browser.active_location().is_some() {
        return;
    }
    shell::tabs::set_awaited(app, shell::tabs::shown_tab(app), Some(location.clone()));
    app.open_argument.later.then(|app, tx| {
        app.retitle(tx);
        true
    });
}

fn install_cleanup(app: &App, generation: u64, request: &Rc<OpenRequest>) {
    let cleanup_request = Rc::clone(request);
    let cleanup_later = app.open_argument.later.downgrade();
    app.browser.set_navigation_cleanup(move || {
        cleanup_request.abort();
        if let Some(later) = cleanup_later.upgrade() {
            later.then(move |app: &mut App, _| clear_if_request(app, &cleanup_request, generation));
            crate::host::queues::wake_pending();
        }
    });
}

fn install_connecting_timer(app: &App, generation: u64, request: &Rc<OpenRequest>) {
    let delay = app.open_argument.connecting_delay();
    let timer_request = Rc::clone(request);
    let timer_later = app.open_argument.later.downgrade();
    let timer = glib::timeout_add_local_once(delay, move || {
        timer_request.timer.take();
        if !timer_request.active.get() {
            return;
        }
        if let Some(later) = timer_later.upgrade() {
            later.then(move |app: &mut App, _| show_connecting(app, generation, &timer_request));
            crate::host::queues::wake_pending();
        }
    });
    request.timer.replace(Some(timer));
}

fn spawn_probe(app: &App, generation: u64, location: Location, request: Rc<OpenRequest>) {
    let file = gio_file_for_location(&location);
    let tab_later = app.open_argument.later.downgrade();
    let window_later = shell::window_later(app).downgrade();
    #[cfg(test)]
    let probe = app.open_argument.probe.clone();

    glib::MainContext::default().spawn_local(async move {
        let context = ProbeContext {
            file: &file,
            location: &location,
            request: &request,
            window_later,
            #[cfg(test)]
            probe: probe.as_ref(),
        };
        let outcome = query_kind(context).await;
        let Some(later) = tab_later.upgrade() else {
            request.abort();
            return;
        };
        let finished = FinishedOpen {
            generation,
            file,
            location,
            outcome,
        };
        later.then(move |app: &mut App, tx: &mut Tx| finish_open(app, tx, &request, finished));
        crate::host::queues::wake_pending();
    });
}

struct ProbeContext<'a> {
    file: &'a gio::File,
    location: &'a Location,
    request: &'a OpenRequest,
    window_later: WeakLater<App>,
    #[cfg(test)]
    probe: Option<&'a Rc<dyn ProbeOps>>,
}

struct FinishedOpen {
    generation: u64,
    file: gio::File,
    location: Location,
    outcome: Result<Kind, glib::Error>,
}

fn finish_open(
    app: &mut App,
    tx: &mut Tx,
    request: &Rc<OpenRequest>,
    finished: FinishedOpen,
) -> bool {
    if !request.active.get() || app.browser.navigation_generation() != finished.generation {
        request.abort();
        clear_if_request(app, request, finished.generation);
        return false;
    }
    request.finish();
    if app
        .open_argument
        .active
        .as_ref()
        .is_some_and(|active| Rc::ptr_eq(active, request))
    {
        app.open_argument.active = None;
    }
    app.open_argument.status = None;
    app.browser.finish_navigation_cleanup();
    match finished.outcome {
        Ok(Kind::Folder) => {
            shell::publish(app);
            app.browser.navigate_location(finished.location, true);
            shell::settle(app, tx);
        }
        Ok(Kind::Item) => {
            shell::publish(app);
            match reveal_target_for_file(&finished.file) {
                Some((parent, item)) => {
                    app.browser.reveal_locations(parent, vec![item]);
                }
                None => app.browser.navigate_location(finished.location, true),
            }
            shell::settle(app, tx);
        }
        Err(error) => {
            tracing::warn!(
                location = %finished.location.diagnostic_path(),
                error = %sanitize_failure_message(&error.to_string()),
                "target location unavailable"
            );
            show_unavailable(app, finished.generation, finished.location);
        }
    }
    true
}

fn show_connecting(app: &mut App, generation: u64, request: &Rc<OpenRequest>) -> bool {
    if !request.active.get() || app.browser.navigation_generation() != generation {
        return false;
    }
    app.open_argument.status = Some(Status::Connecting { generation });
    true
}

fn show_unavailable(app: &mut App, generation: u64, location: Location) {
    app.open_argument.status = Some(Status::Unavailable {
        generation,
        location,
    });
    let cleanup_later = app.open_argument.later.downgrade();
    app.browser.set_navigation_cleanup(move || {
        if let Some(later) = cleanup_later.upgrade() {
            later.then(move |app: &mut App, _| clear_if_generation(app, generation));
            crate::host::queues::wake_pending();
        }
    });
}

fn abort_active(app: &mut App) {
    let Some(request) = app.open_argument.active.take() else {
        return;
    };
    request.abort();
    app.browser.finish_navigation_cleanup();
    app.browser.bump_navigation_generation();
    if matches!(app.open_argument.status, Some(Status::Connecting { .. })) {
        app.open_argument.status = None;
    }
}

fn clear_if_request(app: &mut App, request: &Rc<OpenRequest>, generation: u64) -> bool {
    let mut changed = false;
    if app
        .open_argument
        .active
        .as_ref()
        .is_some_and(|active| Rc::ptr_eq(active, request))
    {
        app.open_argument.active = None;
        changed = true;
    }
    changed |= clear_if_generation(app, generation);
    changed
}

fn clear_if_generation(app: &mut App, generation: u64) -> bool {
    if app
        .open_argument
        .status
        .as_ref()
        .is_some_and(|status| status.generation() == generation)
    {
        app.open_argument.status = None;
        return true;
    }
    false
}

fn clear_stale_status(app: &mut App) -> bool {
    let current = app.browser.navigation_generation();
    if app
        .open_argument
        .status
        .as_ref()
        .is_some_and(|status| status.generation() != current)
    {
        app.open_argument.status = None;
        return true;
    }
    false
}

/// Classifies a target location, mounting its enclosing volume once on `NotMounted` and
/// preserving broken native symlinks as revealable items.
async fn query_kind(context: ProbeContext<'_>) -> Result<Kind, glib::Error> {
    let cancellable = context.request.cancellable.clone();
    match gio::CancellableFuture::new(query_kind_inner(context), cancellable).await {
        Ok(result) => result,
        Err(gio::Cancelled) => {
            crate::host::queues::wake_pending();
            Err(glib::Error::new(
                gio::IOErrorEnum::Cancelled,
                "Operation was cancelled",
            ))
        }
    }
}

async fn query_kind_inner(context: ProbeContext<'_>) -> Result<Kind, glib::Error> {
    let mut mounted = false;
    loop {
        match query_type(&context).await {
            Ok(file_type) => {
                return Ok(match file_type {
                    gio::FileType::Directory | gio::FileType::Mountable => Kind::Folder,
                    _ => Kind::Item,
                });
            }
            Err(error) if !mounted && error.matches(gio::IOErrorEnum::NotMounted) => {
                mounted = true;
                mount_enclosing_volume(&context).await?;
            }
            Err(error) => {
                return if is_symlink(&context).await {
                    Ok(Kind::Item)
                } else {
                    Err(error)
                };
            }
        }
    }
}

async fn mount_enclosing_volume(context: &ProbeContext<'_>) -> Result<(), glib::Error> {
    let bound = BoundOperation::new(
        context.window_later.clone(),
        OperationOptions {
            host_key: context.location.backend_name() == "sftp",
            ..OperationOptions::default()
        },
    );
    context
        .request
        .set_operation(Some(bound.operation().clone()));
    let result = run_mount(context, bound.operation()).await;
    context.request.set_operation(None);
    let outcome = bound.finish(result);
    crate::host::queues::wake_pending();
    match outcome.result {
        Ok(()) => {
            invalidate_mount_snapshot();
            Ok(())
        }
        Err(error) if error.matches(gio::IOErrorEnum::AlreadyMounted) => {
            invalidate_mount_snapshot();
            Ok(())
        }
        Err(error) => Err(error),
    }
}

async fn query_type(context: &ProbeContext<'_>) -> Result<gio::FileType, glib::Error> {
    #[cfg(test)]
    if let Some(probe) = context.probe {
        return probe.query_type(context.file).await;
    }
    context
        .file
        .query_info_future(
            "standard::type",
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::DEFAULT,
        )
        .await
        .map(|info| info.file_type())
}

async fn is_symlink(context: &ProbeContext<'_>) -> bool {
    #[cfg(test)]
    if let Some(probe) = context.probe {
        return probe.is_symlink(context.file).await;
    }
    context
        .file
        .query_info_future(
            "standard::is-symlink",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
        .ok()
        .is_some_and(|info| info.is_symlink())
}

async fn run_mount(
    context: &ProbeContext<'_>,
    operation: &gio::MountOperation,
) -> Result<(), glib::Error> {
    #[cfg(test)]
    if let Some(probe) = context.probe {
        return probe.mount_enclosing_volume(context.file, operation).await;
    }
    context
        .file
        .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(operation))
        .await
}

#[cfg(test)]
pub(super) fn set_probe(app: &mut App, probe: Option<Rc<dyn ProbeOps>>) {
    app.open_argument.probe = probe;
}

#[cfg(test)]
pub(super) fn set_connecting_delay(app: &mut App, delay: Option<Duration>) {
    app.open_argument.connecting_delay = delay;
}

#[cfg(test)]
pub(super) fn active_cancellable(app: &App) -> Option<gio::Cancellable> {
    app.open_argument
        .active
        .as_ref()
        .map(|request| request.cancellable.clone())
}
