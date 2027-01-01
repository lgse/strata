// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_core::{i18n::tr, model::Location};
use strata_fs::{
    adapters::{gio_file_for_location, invalidate_mount_snapshot, location_for_file},
    services::{
        MountStrategy, log_mount_finished, log_mount_started,
        mount_error_is_authentication_failure, mount_failure_message, mount_result_is_ok,
    },
};

use crate::{
    App,
    connect_server::{self, recent},
    error_dialog::{self, Error},
    mount_prompts::operation::{
        BoundOperation, MountCredentials, MountOutcome, MountPromptDetails, OperationOptions,
        RetryDefaults, question_kind_for, show_retry_prompt,
    },
    shell,
};

#[cfg(test)]
pub(crate) type MountFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Location>, glib::Error>>>>;

#[cfg(test)]
pub(crate) type MountRunner =
    Rc<dyn Fn(Location, MountStrategy, gio::MountOperation) -> MountFuture>;

type AfterMount = Box<dyn FnOnce(&mut App, &mut Tx)>;

enum MountGoal {
    Navigate {
        generation: u64,
        connect_attempt: Option<(u64, gio::Cancellable)>,
    },
    Descend {
        parent_depth: usize,
        parent_location: Option<Location>,
    },
    RetryColumn {
        depth: usize,
        column_location: Location,
    },
    Run(AfterMount),
}

struct PendingMount {
    location: Location,
    strategy: MountStrategy,
    cancellable: gio::Cancellable,
    goal: MountGoal,
}

struct CompletedMount {
    target: Option<Location>,
    outcome: MountOutcome,
}

impl PendingMount {
    fn still_current(&self, app: &App) -> bool {
        if self.cancellable.is_cancelled() {
            return false;
        }
        match &self.goal {
            MountGoal::Navigate {
                connect_attempt: Some((id, _)),
                ..
            } => connect_server::is_waiting_for(app, *id),
            MountGoal::Navigate { generation, .. } => {
                app.browser.navigation_generation() == *generation
            }
            MountGoal::Descend {
                parent_depth,
                parent_location,
            } => app.browser.location_at(*parent_depth) == *parent_location,
            MountGoal::RetryColumn {
                depth,
                column_location,
            } => app.browser.location_at(*depth).as_ref() == Some(column_location),
            MountGoal::Run(_) => true,
        }
    }

    fn cancellable(&self) -> gio::Cancellable {
        self.cancellable.clone()
    }

    fn connect_attempt_id(&self) -> Option<u64> {
        match &self.goal {
            MountGoal::Navigate {
                connect_attempt: Some((id, _)),
                ..
            } => Some(*id),
            _ => None,
        }
    }
}

pub(super) fn mount_then_navigate(app: &mut App, location: Location, strategy: MountStrategy) {
    let credentials = super::take_pending_credentials(app, &location);
    let connect_attempt = connect_server::start_mount_attempt(app);
    let generation = app.browser.navigation_generation();
    let cancellable = match &connect_attempt {
        Some((_, cancellable)) => {
            super::track_active_mount(app, cancellable.clone(), None);
            cancellable.clone()
        }
        None => super::replace_active_mount(app, Some(generation)),
    };
    let mount = PendingMount {
        location,
        strategy,
        cancellable,
        goal: MountGoal::Navigate {
            generation,
            connect_attempt,
        },
    };
    start_mount(app, mount, credentials);
}

pub(super) fn mount_then_descend(
    app: &mut App,
    parent_depth: usize,
    location: Location,
    strategy: MountStrategy,
) {
    let cancellable = super::replace_active_mount(app, None);
    let mount = PendingMount {
        location,
        strategy,
        cancellable,
        goal: MountGoal::Descend {
            parent_depth,
            parent_location: app.browser.location_at(parent_depth),
        },
    };
    start_mount(app, mount, None);
}

pub(super) fn mount_then_retry_column(app: &mut App, depth: usize, location: Location) {
    let cancellable = super::replace_active_mount(app, None);
    let mount = PendingMount {
        location: location.clone(),
        strategy: MountStrategy::EnclosingVolume,
        cancellable,
        goal: MountGoal::RetryColumn {
            depth,
            column_location: location,
        },
    };
    start_mount(app, mount, None);
}

/// File operations on an unmounted location fail, so `then` runs only once it is mounted. A
/// failed mount is reported like a navigation's, and a dismissed prompt stays quiet.
pub(crate) fn mount_then(
    app: &mut App,
    location: Location,
    then: impl FnOnce(&mut App, &mut Tx) + 'static,
) {
    let cancellable = super::replace_active_mount(app, None);
    let mount = PendingMount {
        location,
        strategy: MountStrategy::EnclosingVolume,
        cancellable,
        goal: MountGoal::Run(Box::new(then)),
    };
    start_mount(app, mount, None);
}

struct MountTask {
    location: Location,
    strategy: MountStrategy,
    cancellable: gio::Cancellable,
    #[cfg(test)]
    runner: Option<MountRunner>,
}

fn start_mount(app: &mut App, mount: PendingMount, credentials: Option<MountCredentials>) {
    log_mount_started(&mount.location, mount.strategy);
    crate::remote_status::clear_intentional_disconnect(&mount.location);
    let activity = mount
        .connect_attempt_id()
        .is_none()
        .then(|| shell::begin_activity(app, tr("Connecting…")));
    let window_later = shell::window_later(app).downgrade();
    let tab_later = app.open_failed.later.downgrade();
    let bound = BoundOperation::new(
        window_later,
        OperationOptions {
            questions: question_kind_for(&mount.location),
            supplied: credentials,
            ..OperationOptions::default()
        },
    );
    let task = MountTask {
        location: mount.location.clone(),
        strategy: mount.strategy,
        cancellable: mount.cancellable(),
        #[cfg(test)]
        runner: app.open_failed.mount_runner.clone(),
    };
    glib::MainContext::default().spawn_local(async move {
        let (unit_result, target) = match run_mount(&task, &bound).await {
            Ok(target) => (Ok(()), target),
            Err(error) => (Err(error), None),
        };
        drop(activity);
        let outcome = bound.finish(unit_result);
        log_mount_finished(&task.location, &outcome.result);
        let completed = CompletedMount { target, outcome };
        if let Some(later) = tab_later.upgrade() {
            later.then(move |app: &mut App, tx: &mut Tx| {
                finish_mount(app, mount, completed, tx);
                true
            });
            crate::host::queues::wake_pending();
        }
    });
}

async fn run_mount(
    task: &MountTask,
    bound: &BoundOperation,
) -> Result<Option<Location>, glib::Error> {
    let mount = async {
        bound.confirm_plaintext(&task.location).await?;
        let operation = bound.operation();
        #[cfg(test)]
        if let Some(runner) = task.runner.as_ref() {
            return runner(task.location.clone(), task.strategy, operation.clone()).await;
        }
        mount_location_gio(&task.location, task.strategy, operation).await
    };
    gio::CancellableFuture::new(mount, task.cancellable.clone())
        .await
        .unwrap_or_else(|gio::Cancelled| {
            Err(glib::Error::new(
                gio::IOErrorEnum::Cancelled,
                "Mount cancelled",
            ))
        })
}

async fn mount_location_gio(
    location: &Location,
    strategy: MountStrategy,
    operation: &gio::MountOperation,
) -> Result<Option<Location>, glib::Error> {
    let file = gio_file_for_location(location);
    match strategy {
        MountStrategy::EnclosingVolume => file
            .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(operation))
            .await
            .map(|()| None),
        MountStrategy::Mountable => file
            .mount_mountable_future(gio::MountMountFlags::NONE, Some(operation))
            .await
            .map(|mounted| location_for_file(&mounted)),
    }
}

fn finish_mount(app: &mut App, mount: PendingMount, completed: CompletedMount, tx: &mut Tx) {
    if !mount.still_current(app) {
        super::clear_active_mount_if_same(app, &mount.cancellable);
        return;
    }
    if mount_result_is_ok(&completed.outcome.result) {
        super::clear_active_mount_if_same(app, &mount.cancellable);
        complete_mount_success(app, mount, completed.target, tx);
        return;
    }
    let Err(error) = completed.outcome.result else {
        return;
    };
    if mount_error_is_authentication_failure(&mount.location, &error) {
        prompt_mount_retry(
            app,
            mount,
            completed.outcome.attempted,
            completed.outcome.details,
        );
    } else {
        super::clear_active_mount_if_same(app, &mount.cancellable);
        report_mount_failure(app, &mount, &error, tx);
    }
}

fn complete_mount_success(
    app: &mut App,
    mount: PendingMount,
    resolved: Option<Location>,
    tx: &mut Tx,
) {
    invalidate_mount_snapshot();
    let target = resolved.unwrap_or_else(|| mount.location.clone());
    crate::remote_status::clear_error(&mount.location);
    crate::remote_status::clear_error(&target);
    // The dialog records its own address once the folder behind it opens.
    if mount.connect_attempt_id().is_none() {
        recent::record(&target, recent::Opened::Elsewhere);
    }
    match mount.goal {
        MountGoal::Navigate {
            connect_attempt, ..
        } => {
            let already_active = app
                .browser
                .active_location()
                .as_ref()
                .is_some_and(|active| super::same_location(active, &target));
            if let Some((id, _)) = connect_attempt {
                if already_active {
                    connect_server::complete_active_attempt(app, id, target.clone(), tx);
                } else {
                    connect_server::retarget_attempt(app, id, target.clone());
                }
            }
            if already_active {
                crate::location::clear_typed(app);
            }
            let tab = shell::tabs::shown_tab(app);
            let restored = shell::tabs::take_restored_remote(app, tab);
            shell::publish(app);
            app.browser.navigate_location(target.clone(), true);
            super::record_mounted_attempt(
                app,
                app.browser.navigation_generation(),
                &mount.location,
                &target,
            );
            if app.browser.active_location().is_none() {
                shell::tabs::set_awaited(app, tab, Some(target));
                if restored {
                    shell::tabs::mark_restored_remote(app, tab);
                }
            }
            shell::settle(app, tx);
        }
        MountGoal::Descend { parent_depth, .. } => {
            shell::publish(app);
            close_unmounted_child(&app.browser, parent_depth, &target);
            app.browser.descend(parent_depth, target.clone());
            super::record_mounted_attempt(
                app,
                app.browser.navigation_generation(),
                &mount.location,
                &target,
            );
            shell::settle(app, tx);
        }
        MountGoal::RetryColumn { depth, .. } => complete_retry_column(app, depth, &target, tx),
        MountGoal::Run(then) => then(app, tx),
    }
}

/// Columns view can open the share beside its folder before it is mounted, and `descend` leaves
/// an open child as it is. One still loading was asked for before the mount and can fail yet.
fn close_unmounted_child(
    browser: &Rc<strata_fs::app::Browser>,
    parent_depth: usize,
    target: &Location,
) {
    if !browser.is_open_child(parent_depth, target) {
        return;
    }
    let child = parent_depth + 1;
    let listed = browser
        .column_snapshot(child)
        .is_some_and(|column| !column.loading && column.error.is_none());
    if !listed {
        browser.close_column(child);
    }
}

fn recover_browser_columns(
    browser: &Rc<strata_fs::app::Browser>,
    root: &Location,
    target_depth: Option<usize>,
) -> (bool, bool) {
    let mut recovered_any = false;
    let mut recovered_target = false;
    for depth in 0.. {
        let Some(location) = browser.location_at(depth) else {
            break;
        };
        if location.is_within(root) && browser.recover_disconnected_column(depth) {
            recovered_any = true;
            recovered_target |= target_depth == Some(depth);
        }
    }
    (recovered_any, recovered_target)
}

fn complete_retry_column(app: &mut App, depth: usize, target: &Location, tx: &mut Tx) {
    shell::publish(app);
    let root = strata_fs::services::remote_mount_root(target).unwrap_or_else(|| target.clone());
    let (_, recovered_target) = recover_browser_columns(&app.browser, &root, Some(depth));
    let target_already_live = app
        .browser
        .column_snapshot(depth)
        .is_some_and(|snap| snap.loading || (snap.error.is_none() && !snap.disconnected));
    if !recovered_target && !target_already_live {
        app.browser.retry_column(depth);
    }
    let mut woke_sibling = false;
    for browser in shell::all_browsers() {
        if Rc::ptr_eq(&browser, &app.browser) {
            continue;
        }
        woke_sibling |= recover_browser_columns(&browser, &root, None).0;
    }
    if woke_sibling {
        crate::host::queues::wake_pending();
    }
    shell::settle(app, tx);
}

fn report_mount_failure(app: &mut App, mount: &PendingMount, error: &glib::Error, tx: &mut Tx) {
    if !strata_fs::services::mount_error_is_cancelled(error) {
        crate::remote_status::mark_error(&mount.location);
    }
    let tab = shell::tabs::shown_tab(app);
    let restored = matches!(mount.goal, MountGoal::Navigate { .. })
        && mount.connect_attempt_id().is_none()
        && shell::tabs::take_restored_remote(app, tab);
    if matches!(mount.goal, MountGoal::Navigate { .. }) {
        app.browser.cancel_deferred_reveal();
        crate::properties::clear_pending_reveal(app);
        crate::location::clear_typed(app);
        shell::tabs::clear_awaited_and_retitle(app, tab, tx);
    }
    let message = mount_failure_message(&mount.location, error)
        .map(|message| super::explained(&mount.location, message));
    let reported = mount
        .connect_attempt_id()
        .is_some_and(|id| connect_server::fail_attempt(app, id, message.clone(), tx));
    if !reported && let Some(message) = message {
        show_connect_error(app, message);
    }
    if restored && app.browser.active_location().is_none() {
        shell::tabs::session::fallback_restored_tab(app, tab, tx);
    }
}

fn prompt_mount_retry(
    app: &mut App,
    mount: PendingMount,
    attempted: Option<RetryDefaults>,
    details: Option<MountPromptDetails>,
) {
    let details = details.unwrap_or_else(|| MountPromptDetails::fallback(&mount.location));
    let cancellable = mount.cancellable();
    let tab_later = app.open_failed.later.downgrade();
    let shared = Rc::new(RefCell::new(Some(mount)));
    let submit_later = tab_later.clone();
    let submit_mount = Rc::clone(&shared);
    let prompt_id = show_retry_prompt(
        app,
        &details,
        attempted.as_ref(),
        move |credentials| {
            queue_retry_followup(&submit_later, &submit_mount, move |app, mount, _| {
                super::clear_active_mount_retry_prompt(app, &mount.cancellable);
                start_mount(app, mount, Some(credentials));
            });
        },
        move || {
            queue_retry_followup(&tab_later, &shared, move |app, mount, tx| {
                abandon_mount_retry(app, &mount, tx);
            });
        },
    );
    super::set_active_mount_retry_prompt(app, &cancellable, prompt_id);
}

fn queue_retry_followup(
    tab_later: &crate::slots::WeakLater<App>,
    shared: &RefCell<Option<PendingMount>>,
    action: impl FnOnce(&mut App, PendingMount, &mut Tx) + 'static,
) {
    let Some(mount) = shared.borrow_mut().take() else {
        return;
    };
    if let Some(later) = tab_later.upgrade() {
        later.then(move |app: &mut App, tx: &mut Tx| {
            if mount.still_current(app) {
                action(app, mount, tx);
            } else {
                super::clear_active_mount_if_same(app, &mount.cancellable);
            }
            true
        });
    }
}

fn abandon_mount_retry(app: &mut App, mount: &PendingMount, tx: &mut Tx) {
    super::clear_active_mount_if_same(app, &mount.cancellable);
    if !matches!(mount.goal, MountGoal::Navigate { .. }) {
        return;
    }
    let tab = shell::tabs::shown_tab(app);
    let restored =
        mount.connect_attempt_id().is_none() && shell::tabs::take_restored_remote(app, tab);
    app.browser.cancel_deferred_reveal();
    crate::properties::clear_pending_reveal(app);
    crate::location::clear_typed(app);
    shell::tabs::clear_awaited_and_retitle(app, tab, tx);
    let handled = mount
        .connect_attempt_id()
        .is_some_and(|id| connect_server::fail_attempt(app, id, None, tx));
    if restored && app.browser.active_location().is_none() {
        shell::tabs::session::fallback_restored_tab(app, tab, tx);
    }
    if !handled
        && !shell::modal_open(app)
        && let Some(view) = shell::view_focus(app)
    {
        tx.focus(view, true);
    }
}

fn show_connect_error(app: &mut App, message: String) {
    let title = app.open_failed.connect_failed.clone();
    error_dialog::show(app, Error::new(title, message));
}
