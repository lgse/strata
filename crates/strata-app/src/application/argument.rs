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
    app::{Browser, BrowserEvent},
    services::sanitize_failure_message,
};

use crate::{
    App,
    connect_server::recent,
    mount_prompts::operation::{BoundOperation, OperationOptions, question_kind_for},
    shell,
    slots::{Frame, Listener, Part, Place, Setup, TabKey, WeakLater},
};

mod view;
pub(crate) use view::connecting as connecting_card;
#[cfg(test)]
pub(crate) use view::{CANCEL_KEY, RETRY_KEY, STATUS_KEY};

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
pub(super) enum UnavailableTarget {
    Location(Location),
    Unresolvable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    Connecting {
        generation: u64,
    },
    Unavailable {
        generation: u64,
        target: UnavailableTarget,
    },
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
pub(crate) type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T>>>;

#[cfg(test)]
pub(crate) trait ProbeOps {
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
    active: Option<Rc<OpenRequest>>,
    status: Option<Status>,
    #[cfg(test)]
    probe: Option<Rc<dyn ProbeOps>>,
    #[cfg(test)]
    connecting_delay: Option<Duration>,
}

impl OpenArgument {
    fn clear_active_if(&mut self, request: &Rc<OpenRequest>) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(active, request))
        {
            self.active = None;
            return true;
        }
        false
    }

    fn clear_status_if_generation(&mut self, generation: u64) -> bool {
        if self
            .status
            .as_ref()
            .is_some_and(|status| status.generation() == generation)
        {
            self.status = None;
            return true;
        }
        false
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

    fn new(_: &Setup<'_>) -> Self {
        Self {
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
}

pub(crate) fn open(app: &mut App, location: Location) {
    open_in_tab(app, shell::tabs::shown_tab(app), location);
}

pub(crate) fn open_unavailable(app: &mut App, target: String) {
    let key = shell::tabs::shown_tab(app);
    let Some((browser, generation)) =
        shell::tabs::with_tab_open_argument(app, key, |browser, open_argument| {
            if let Some(previous) = open_argument.active.take() {
                previous.abort();
            }
            open_argument.status = None;
            let generation = browser.bump_navigation_generation();
            (Rc::clone(browser), generation)
        })
    else {
        return;
    };
    shell::tabs::set_awaited(app, key, None);
    show_unavailable(
        app,
        key,
        &browser,
        generation,
        UnavailableTarget::Unresolvable(target),
    );
    shell::window_later(app).then(|app, tx| {
        let _ = app.retitle(tx);
        true
    });
}

pub(crate) fn open_in_tab(app: &mut App, key: TabKey, location: Location) {
    let request = OpenRequest::new();
    let Some(started) = prepare_tab_open(app, key, &request) else {
        return;
    };
    await_location_if_blank(app, key, &started.browser, &location);
    install_cleanup(app, key, &started.browser, started.generation, &request);
    install_connecting_timer(app, key, started.delay, started.generation, &request);
    spawn_probe(app, started.into_spawn(key, location, request));
}

struct PreparedOpen {
    browser: Rc<Browser>,
    generation: u64,
    delay: Duration,
    #[cfg(test)]
    probe: Option<Rc<dyn ProbeOps>>,
}

impl PreparedOpen {
    fn into_spawn(self, key: TabKey, location: Location, request: Rc<OpenRequest>) -> SpawnOpen {
        SpawnOpen {
            key,
            generation: self.generation,
            location,
            request,
            #[cfg(test)]
            probe: self.probe,
        }
    }
}

struct SpawnOpen {
    key: TabKey,
    generation: u64,
    location: Location,
    request: Rc<OpenRequest>,
    #[cfg(test)]
    probe: Option<Rc<dyn ProbeOps>>,
}

fn prepare_tab_open(app: &mut App, key: TabKey, request: &Rc<OpenRequest>) -> Option<PreparedOpen> {
    #[cfg(test)]
    let fallback_probe = shell::open_argument_probe(app);
    #[cfg(test)]
    let fallback_delay = shell::open_argument_connecting_delay(app);

    shell::tabs::with_tab_open_argument(app, key, |browser, open_argument| {
        if let Some(previous) = open_argument.active.take() {
            previous.abort();
        }
        open_argument.status = None;
        let generation = browser.bump_navigation_generation();
        open_argument.active = Some(Rc::clone(request));
        #[cfg(test)]
        let delay = open_argument
            .connecting_delay
            .or(fallback_delay)
            .unwrap_or(CONNECTING_DELAY);
        #[cfg(not(test))]
        let delay = CONNECTING_DELAY;
        PreparedOpen {
            browser: Rc::clone(browser),
            generation,
            delay,
            #[cfg(test)]
            probe: open_argument.probe.clone().or(fallback_probe),
        }
    })
}

pub(crate) fn overlay(app: &App) -> Option<El> {
    let status = app.open_argument.status.as_ref()?;
    if status.generation() != app.browser.navigation_generation() {
        return None;
    }
    Some(match status {
        Status::Connecting { .. } => view::connecting(&app.look, cancel),
        Status::Unavailable { target, .. } => view::unavailable(&app.look, target),
    })
}

pub(crate) fn cancel(app: &mut App, tx: &mut Tx) {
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
    let Some(Status::Unavailable {
        target: UnavailableTarget::Location(location),
        ..
    }) = &app.open_argument.status
    else {
        return;
    };
    let location = location.clone();
    open(app, location);
    shell::settle(app, tx);
}

fn await_location_if_blank(app: &mut App, key: TabKey, browser: &Browser, location: &Location) {
    if browser.active_location().is_some() {
        return;
    }
    shell::tabs::set_awaited(app, key, Some(location.clone()));
    if key == shell::tabs::shown_tab(app) {
        shell::window_later(app).then(move |app, tx| {
            if shell::tabs::shown_tab(app) == key {
                app.retitle(tx)
            } else {
                false
            }
        });
    }
}

fn install_cleanup(
    app: &App,
    key: TabKey,
    browser: &Browser,
    generation: u64,
    request: &Rc<OpenRequest>,
) {
    let cleanup_request = Rc::clone(request);
    let cleanup_later = shell::window_later(app).downgrade();
    browser.set_navigation_cleanup(move || {
        cleanup_request.abort();
        if let Some(later) = cleanup_later.upgrade() {
            later.then(move |app: &mut App, _| {
                clear_if_request(app, key, &cleanup_request, generation)
            });
            crate::host::queues::wake_pending();
        }
    });
}

fn install_connecting_timer(
    app: &App,
    key: TabKey,
    delay: Duration,
    generation: u64,
    request: &Rc<OpenRequest>,
) {
    let timer_request = Rc::clone(request);
    let timer_later = shell::window_later(app).downgrade();
    let timer = glib::timeout_add_local_once(delay, move || {
        timer_request.timer.take();
        if !timer_request.active.get() {
            return;
        }
        if let Some(later) = timer_later.upgrade() {
            later.then(move |app: &mut App, _| {
                show_connecting(app, key, generation, &timer_request)
            });
            crate::host::queues::wake_pending();
        }
    });
    request.timer.replace(Some(timer));
}

fn spawn_probe(app: &App, spawn: SpawnOpen) {
    let file = gio_file_for_location(&spawn.location);
    let window_later = shell::window_later(app).downgrade();

    glib::MainContext::default().spawn_local(async move {
        let context = ProbeContext {
            file: &file,
            location: &spawn.location,
            request: &spawn.request,
            window_later: window_later.clone(),
            #[cfg(test)]
            probe: spawn.probe.as_ref(),
        };
        let outcome = query_kind(context).await;
        let Some(later) = window_later.upgrade() else {
            spawn.request.abort();
            return;
        };
        let finished = FinishedOpen {
            key: spawn.key,
            generation: spawn.generation,
            file,
            location: spawn.location,
            outcome,
        };
        later
            .then(move |app: &mut App, tx: &mut Tx| finish_open(app, tx, &spawn.request, finished));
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
    key: TabKey,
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
    let key = finished.key;
    let Some(browser) = claim_finished_open(app, key, request, finished.generation) else {
        return false;
    };
    let is_shown = key == shell::tabs::shown_tab(app);
    match finished.outcome {
        Ok(Kind::Folder) => {
            if is_shown {
                shell::publish(app);
            }
            browser.navigate_location(finished.location.clone(), true);
            if browser.active_location().is_none() {
                shell::tabs::set_awaited(app, key, Some(finished.location));
            }
            shell::settle(app, tx);
            true
        }
        Ok(Kind::Item) => {
            if is_shown {
                shell::publish(app);
            }
            match reveal_target_for_file(&finished.file) {
                Some((parent, item)) => {
                    browser.reveal_locations(parent.clone(), vec![item]);
                    if browser.active_location().is_none() {
                        shell::tabs::set_awaited(app, key, Some(parent));
                    }
                }
                None => {
                    browser.navigate_location(finished.location.clone(), true);
                    if browser.active_location().is_none() {
                        shell::tabs::set_awaited(app, key, Some(finished.location));
                    }
                }
            }
            shell::settle(app, tx);
            true
        }
        Err(error) => {
            tracing::warn!(
                location = %finished.location.diagnostic_path(),
                error = %sanitize_failure_message(&error.to_string()),
                "target location unavailable"
            );
            show_unavailable(
                app,
                key,
                &browser,
                finished.generation,
                UnavailableTarget::Location(finished.location),
            );
            is_shown
        }
    }
}

fn claim_finished_open(
    app: &mut App,
    key: TabKey,
    request: &Rc<OpenRequest>,
    generation: u64,
) -> Option<Rc<Browser>> {
    let Some(result) = shell::tabs::with_tab_open_argument(app, key, |browser, open_argument| {
        if !request.active.get() || browser.navigation_generation() != generation {
            request.abort();
            open_argument.clear_active_if(request);
            open_argument.clear_status_if_generation(generation);
            return None;
        }
        request.finish();
        open_argument.clear_active_if(request);
        open_argument.status = None;
        browser.finish_navigation_cleanup();
        Some(Rc::clone(browser))
    }) else {
        request.abort();
        return None;
    };
    result
}

fn show_connecting(app: &mut App, key: TabKey, generation: u64, request: &Rc<OpenRequest>) -> bool {
    let Some(updated) = shell::tabs::with_tab_open_argument(app, key, |browser, open_argument| {
        if !request.active.get() || browser.navigation_generation() != generation {
            return false;
        }
        open_argument.status = Some(Status::Connecting { generation });
        true
    }) else {
        request.abort();
        return false;
    };
    updated && key == shell::tabs::shown_tab(app)
}

fn show_unavailable(
    app: &mut App,
    key: TabKey,
    browser: &Browser,
    generation: u64,
    target: UnavailableTarget,
) {
    let _ = shell::tabs::with_tab_open_argument(app, key, |_, open_argument| {
        open_argument.status = Some(Status::Unavailable { generation, target });
    });
    let cleanup_later = shell::window_later(app).downgrade();
    browser.set_navigation_cleanup(move || {
        if let Some(later) = cleanup_later.upgrade() {
            later.then(move |app: &mut App, _| clear_if_generation(app, key, generation));
            crate::host::queues::wake_pending();
        }
    });
}

fn clear_if_request(
    app: &mut App,
    key: TabKey,
    request: &Rc<OpenRequest>,
    generation: u64,
) -> bool {
    let mut changed = false;
    let _ = shell::tabs::with_tab_open_argument(app, key, |_, open_argument| {
        changed |= open_argument.clear_active_if(request);
        changed |= open_argument.clear_status_if_generation(generation);
    });
    changed && key == shell::tabs::shown_tab(app)
}

fn clear_if_generation(app: &mut App, key: TabKey, generation: u64) -> bool {
    let mut changed = false;
    let _ = shell::tabs::with_tab_open_argument(app, key, |_, open_argument| {
        changed = open_argument.clear_status_if_generation(generation);
    });
    changed && key == shell::tabs::shown_tab(app)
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
                let kind = match file_type {
                    gio::FileType::Directory | gio::FileType::Mountable => Kind::Folder,
                    _ => Kind::Item,
                };
                if mounted {
                    record_server(context.location, &kind);
                }
                return Ok(kind);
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

fn record_server(location: &Location, kind: &Kind) {
    let folder = match kind {
        Kind::Folder => Some(location.clone()),
        Kind::Item => location.parent(),
    };
    if let Some(folder) = folder {
        recent::record(&folder, recent::Opened::Elsewhere);
    }
}

async fn mount_enclosing_volume(context: &ProbeContext<'_>) -> Result<(), glib::Error> {
    let bound = BoundOperation::new(
        context.window_later.clone(),
        OperationOptions {
            questions: question_kind_for(context.location),
            ..OperationOptions::default()
        },
    );
    bound.confirm_plaintext(context.location).await?;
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
pub(crate) fn set_window_probe(app: &mut App, probe: Option<Rc<dyn ProbeOps>>) {
    shell::set_open_argument_probe(app, probe);
}

#[cfg(test)]
pub(super) fn set_connecting_delay(app: &mut App, delay: Option<Duration>) {
    app.open_argument.connecting_delay = delay;
}

#[cfg(test)]
pub(crate) fn set_window_connecting_delay(app: &mut App, delay: Option<Duration>) {
    shell::set_open_argument_connecting_delay(app, delay);
}

#[cfg(test)]
pub(crate) fn active_cancellable_for(app: &mut App, key: TabKey) -> Option<gio::Cancellable> {
    shell::tabs::with_tab_open_argument(app, key, |_, open_argument| {
        open_argument
            .active
            .as_ref()
            .map(|request| request.cancellable.clone())
    })
    .flatten()
}

#[cfg(test)]
pub(super) fn active_cancellable(app: &App) -> Option<gio::Cancellable> {
    app.open_argument
        .active
        .as_ref()
        .map(|request| request.cancellable.clone())
}
