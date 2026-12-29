// SPDX-License-Identifier: MIT

use std::{collections::VecDeque, rc::Rc};

use rune::Tx;
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::i18n::tr;
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::Holds,
    conflict_dialog, drop_dialog, shell,
    slots::{Frame, Later, Part, Place, Scope, Setup, TabKey},
};

/// What an offered action does once the dialog has closed.
type Run = Rc<dyn Fn(&mut App)>;

/// What a button action does once the dialog has closed, with the press's `Tx`.
type RunTx = Rc<dyn Fn(&mut App, &mut Tx)>;

/// An action offered beside Close: its label, its icon, and what it does.
#[derive(Clone)]
pub(crate) struct Offer {
    label: String,
    icon: IconName,
    run: Run,
}

impl Offer {
    pub(crate) fn new(
        label: impl Into<String>,
        icon: IconName,
        run: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon,
            run: Rc::new(run),
        }
    }
}

/// A footer action on a failed-deletion dialog: its label and what it does after closing.
#[derive(Clone)]
pub(crate) struct ErrorAction {
    label: String,
    accessible_label: Option<String>,
    tone: Tone,
    run: RunTx,
}

impl ErrorAction {
    pub(crate) fn new(label: impl Into<String>, run: impl Fn(&mut App, &mut Tx) + 'static) -> Self {
        Self {
            label: label.into(),
            accessible_label: None,
            tone: Tone::Accent,
            run: Rc::new(run),
        }
    }

    pub(crate) fn dangerous(mut self) -> Self {
        self.tone = Tone::Danger;
        self
    }

    pub(crate) fn accessible_label(mut self, label: impl Into<String>) -> Self {
        self.accessible_label = Some(label.into());
        self
    }
}

#[derive(Clone)]
enum Buttons {
    Close,
    Offer(Offer),
    DeleteFailure {
        retry: Option<ErrorAction>,
        reveal: Option<ErrorAction>,
        admin: Option<ErrorAction>,
    },
}

/// One message dialog to show.
#[derive(Clone)]
pub(crate) struct Error {
    title: String,
    summary: Option<String>,
    message: String,
    icon: IconName,
    icon_tone: Tone,
    buttons: Buttons,
    /// Where the keyboard goes when the dialog closes, when not where it was as it opened.
    returns_to: Option<&'static str>,
    /// Tab whose operation owns this prompt, if closing that tab should dismiss it.
    origin_tab: Option<TabKey>,
}

impl Error {
    pub(crate) fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            summary: None,
            message: message.into(),
            icon: IconName::Close,
            icon_tone: Tone::Danger,
            buttons: Buttons::Close,
            returns_to: None,
            origin_tab: None,
        }
    }

    pub(crate) fn partial_failure(message: impl Into<String>) -> Self {
        Self {
            title: tr("Completed with errors"),
            summary: Some(tr("Some items could not be processed")),
            message: message.into(),
            icon: IconName::Close,
            icon_tone: Tone::Danger,
            buttons: Buttons::Close,
            returns_to: None,
            origin_tab: None,
        }
    }

    /// A failed-deletion outcome with optional permanent-delete retry and blocker reveal actions.
    pub(crate) fn delete_failure(
        detail: impl Into<String>,
        retry: Option<ErrorAction>,
        reveal: Option<ErrorAction>,
    ) -> Self {
        let mut error = Self::partial_failure(detail);
        if retry.is_some() || reveal.is_some() {
            error.buttons = Buttons::DeleteFailure {
                retry,
                reveal,
                admin: None,
            };
        }
        error
    }

    pub(crate) fn with_admin_retry(mut self, admin: Option<ErrorAction>) -> Self {
        let Some(action) = admin else {
            return self;
        };
        match &mut self.buttons {
            Buttons::DeleteFailure { admin, .. } => *admin = Some(action),
            Buttons::Close => {
                self.buttons = Buttons::DeleteFailure {
                    retry: None,
                    reveal: None,
                    admin: Some(action),
                };
            }
            Buttons::Offer(_) => {}
        }
        self
    }

    pub(crate) fn information(
        title: impl Into<String>,
        summary: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            summary: Some(summary.into()),
            message: message.into(),
            icon: IconName::Info,
            icon_tone: Tone::Accent,
            buttons: Buttons::Close,
            returns_to: None,
            origin_tab: None,
        }
    }

    /// The same error, offering `offer` beside Close.
    pub(crate) fn offering(mut self, offer: Offer) -> Self {
        self.buttons = Buttons::Offer(offer);
        self
    }

    pub(crate) fn returning_to(mut self, key: Option<&'static str>) -> Self {
        self.returns_to = key;
        self
    }

    pub(crate) fn for_tab(mut self, tab: TabKey) -> Self {
        self.origin_tab = Some(tab);
        self
    }
}

/// The dialog's own texts, from the catalogs once.
struct Labels {
    summary: String,
    close: String,
    done: String,
    close_dialog: String,
}

pub(crate) struct ErrorDialog {
    later: Later<App>,
    labels: Labels,
    /// The error shown; kept after the dialog closes, for its closing motion.
    shown: Option<Error>,
    queued: VecDeque<Error>,
    open: bool,
}

pub(crate) fn show_operation_active(app: &mut App) {
    show(
        app,
        Error::new(
            tr("Another operation is active"),
            tr("Wait for the running operation to finish, then try again."),
        ),
    );
}

/// Shows `error` over the window, queueing behind any error already open.
pub(crate) fn show(app: &mut App, error: Error) {
    let dialog = &mut app.error_dialog;
    if dialog.open || !dialog.queued.is_empty() {
        dialog.queued.push_back(error);
        if !dialog.open {
            schedule_advance(app);
        }
        return;
    }
    dialog.shown = Some(error);
    dialog.open = true;
}

fn open_next(app: &mut App, tx: &mut Tx) -> bool {
    let dialog = &mut app.error_dialog;
    if dialog.open {
        return false;
    }
    let Some(next) = dialog.queued.pop_front() else {
        return false;
    };
    dialog.shown = Some(next);
    dialog.open = true;
    tx.focus_when_shown("error-primary", true);
    true
}

fn schedule_advance(app: &mut App) {
    if app.error_dialog.queued.is_empty() {
        return;
    }
    let later = app.error_dialog.later.clone();
    later.then(open_next);
}

/// Drops queued or open error dialogs bound to a closing tab.
pub(crate) fn on_tab_closed(app: &mut App, tab: TabKey) {
    app.error_dialog
        .queued
        .retain(|error| error.origin_tab != Some(tab));
    if app.error_dialog.open
        && app
            .error_dialog
            .shown
            .as_ref()
            .is_some_and(|error| error.origin_tab == Some(tab))
    {
        close(app);
    }
}

fn dismiss(app: &mut App) -> bool {
    std::mem::replace(&mut app.error_dialog.open, false)
}

fn close(app: &mut App) {
    if dismiss(app) {
        schedule_advance(app);
    }
}

/// The offered action: the dialog closes, then the action runs between `publish` and `settle`.
fn act(app: &mut App, tx: &mut Tx) {
    if !dismiss(app) {
        return;
    }
    let run = app
        .error_dialog
        .shown
        .as_ref()
        .and_then(|error| match &error.buttons {
            Buttons::Offer(offer) => Some(offer.run.clone()),
            Buttons::Close | Buttons::DeleteFailure { .. } => None,
        });
    if let Some(run) = run {
        shell::publish(app);
        run(app);
        shell::settle(app, tx);
    }
    schedule_advance(app);
}

fn act_delete_retry(app: &mut App, tx: &mut Tx) {
    run_delete_action(app, tx, |retry, _, _| retry.as_ref());
}

fn act_delete_reveal(app: &mut App, tx: &mut Tx) {
    run_delete_action(app, tx, |_, reveal, _| reveal.as_ref());
}

fn act_delete_admin(app: &mut App, tx: &mut Tx) {
    run_delete_action(app, tx, |_, _, admin| admin.as_ref());
}

type PickAction = for<'a> fn(
    &'a Option<ErrorAction>,
    &'a Option<ErrorAction>,
    &'a Option<ErrorAction>,
) -> Option<&'a ErrorAction>;

fn run_delete_action(app: &mut App, tx: &mut Tx, pick: PickAction) {
    if !dismiss(app) {
        return;
    }
    let run = app
        .error_dialog
        .shown
        .as_ref()
        .and_then(|error| match &error.buttons {
            Buttons::DeleteFailure {
                retry,
                reveal,
                admin,
            } => pick(retry, reveal, admin).map(|a| a.run.clone()),
            Buttons::Close | Buttons::Offer(_) => None,
        });
    if let Some(run) = run {
        shell::publish(app);
        run(app, tx);
        shell::settle(app, tx);
    }
    schedule_advance(app);
}

fn apply_buttons(built: StrataDialog<App>, error: &Error, labels: &Labels) -> StrataDialog<App> {
    match &error.buttons {
        Buttons::Close => built
            .icon(error.icon)
            .icon_tone(error.icon_tone)
            .primary(labels.close.clone(), close),
        Buttons::Offer(offer) => built
            .icon(offer.icon)
            .tone(Tone::Accent)
            .secondary(labels.close.clone(), close)
            .primary_tx(offer.label.clone(), act),
        Buttons::DeleteFailure {
            retry,
            reveal,
            admin,
        } => {
            let built = built.icon(error.icon).icon_tone(error.icon_tone);
            let built = match admin {
                Some(admin) => {
                    let built = built.action_tx("admin", admin.label.clone(), act_delete_admin);
                    match &admin.accessible_label {
                        Some(a11y) => built.action_accessible_label("admin", a11y.clone()),
                        None => built,
                    }
                }
                None => built,
            };
            apply_delete_failure_buttons(built, retry, reveal, labels)
        }
    }
}

fn apply_delete_failure_buttons(
    built: StrataDialog<App>,
    retry: &Option<ErrorAction>,
    reveal: &Option<ErrorAction>,
    labels: &Labels,
) -> StrataDialog<App> {
    match (retry, reveal) {
        (Some(retry), Some(reveal)) => {
            let built = built
                .action_tx("reveal", reveal.label.clone(), act_delete_reveal)
                .secondary(labels.done.clone(), close)
                .tone(retry.tone)
                .primary_tx(retry.label.clone(), act_delete_retry);
            match &reveal.accessible_label {
                Some(a11y) => built.action_accessible_label("reveal", a11y.clone()),
                None => built,
            }
        }
        (Some(retry), None) => built
            .secondary(labels.done.clone(), close)
            .tone(retry.tone)
            .primary_tx(retry.label.clone(), act_delete_retry),
        (None, Some(reveal)) => {
            let built = built
                .secondary_tx(reveal.label.clone(), act_delete_reveal)
                .primary(labels.close.clone(), close);
            match &reveal.accessible_label {
                Some(a11y) => built.secondary_accessible_label(a11y.clone()),
                None => built,
            }
        }
        (None, None) => built.primary(labels.close.clone(), close),
    }
}

fn dialog(app: &App, frame: &mut Frame<'_, App>) -> Option<rune::El> {
    let dialog = &app.error_dialog;
    let error = dialog.shown.as_ref()?;
    let labels = &dialog.labels;
    let subtitle = error
        .summary
        .clone()
        .unwrap_or_else(|| labels.summary.clone());
    let stacked = crate::trash::empty::dialog_open(app)
        || conflict_dialog::is_open(app)
        || app.settings_dialog.dialog_open()
        || drop_dialog::is_open(app)
        || crate::drive_dialogs::is_open(app);
    let built = StrataDialog::new("error", error.title.clone(), close)
        .open(dialog.open)
        .stacked(stacked)
        .subtitle(subtitle)
        .message(error.message.clone())
        .initial_focus(Focus::Primary)
        .close_label(labels.close_dialog.clone())
        .width(MESSAGE_WIDTH);
    let built = match error.returns_to {
        Some(key) => built.return_focus(key),
        None => built,
    };
    apply_buttons(built, error, labels).build(&app.look, frame.layer);
    None
}

#[cfg(test)]
pub(crate) fn run_action_for_test(action: &ErrorAction, app: &mut App, tx: &mut Tx) {
    (action.run)(app, tx);
}

#[cfg(test)]
pub(crate) fn shown_details(app: &App) -> Option<(IconName, Tone, &str, Option<&str>, &str)> {
    let dialog = &app.error_dialog;
    if !dialog.open {
        return None;
    }
    let error = dialog.shown.as_ref()?;
    Some((
        error.icon,
        error.icon_tone,
        error.title.as_str(),
        error.summary.as_deref(),
        error.message.as_str(),
    ))
}

impl Part for ErrorDialog {
    const PLACE: Place<App> = Place::Dialogs(dialog);
    const SCOPE: Scope = Scope::Window;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            labels: Labels {
                summary: tr("The operation could not be completed"),
                close: tr("Close"),
                done: tr("Done"),
                close_dialog: tr("Close dialog"),
            },
            shown: None,
            queued: VecDeque::new(),
            open: false,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.error_dialog
            .open
            .then_some(Holds::Modal { field: false })
    }
}

#[cfg(test)]
mod tests;
