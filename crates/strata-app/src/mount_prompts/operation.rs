// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
};

use gio::prelude::*;
use rune::Tx;
use strata_components::mount_prompts::{
    Choice, MountRequest, MountResponse, PasswordRequest, QuestionKind, QuestionRequest, Remember,
    Secret, looks_like_rejection,
};
use strata_core::{
    i18n::{list, tr},
    model::Location,
};
use strata_fs::{
    app::typed_location_uri,
    services::{
        LocationValidationError, UriCredentials, plaintext_endpoint_to_confirm,
        sanitize_failure_message, sanitize_uri_credentials, trust_question_result,
    },
};

use super::{PromptTicket, next_id, open_prompt, withdraw_prompt};
use crate::{App, slots::WeakLater};

mod processes;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MountCredentials {
    pub(crate) anonymous: bool,
    pub(crate) username: String,
    pub(crate) domain: String,
    pub(crate) password: String,
    pub(crate) save: gio::PasswordSave,
}

impl fmt::Debug for MountCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MountCredentials")
            .field("anonymous", &self.anonymous)
            .field("username", &self.username)
            .field("domain", &self.domain)
            .field(
                "password",
                &(!self.password.is_empty()).then_some("<redacted>"),
            )
            .field("save", &self.save)
            .finish()
    }
}

impl Drop for MountCredentials {
    fn drop(&mut self) {
        wipe_string(&mut self.password);
    }
}

fn wipe_string(secret: &mut String) {
    let len = secret.len();
    secret.clear();
    for _ in 0..len {
        secret.push('\0');
    }
    std::hint::black_box(secret.as_bytes());
    secret.clear();
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetryDefaults {
    pub(crate) username: String,
    pub(crate) domain: String,
}

impl RetryDefaults {
    pub(crate) fn from_credentials(credentials: &MountCredentials) -> Self {
        Self {
            username: credentials.username.clone(),
            domain: credentials.domain.clone(),
        }
    }

    pub(crate) fn fallback_for(details: &MountPromptDetails) -> Self {
        let mut username = glib::user_name().to_string_lossy().into_owned();
        if !details.default_user.is_empty() {
            username.clone_from(&details.default_user);
        }
        let mut domain = if details.flags.contains(gio::AskPasswordFlags::NEED_DOMAIN) {
            "WORKGROUP".to_owned()
        } else {
            String::new()
        };
        if !details.default_domain.is_empty() {
            domain.clone_from(&details.default_domain);
        }
        Self { username, domain }
    }
}

impl MountCredentials {
    pub(crate) fn from_uri(credentials: UriCredentials) -> Self {
        Self {
            anonymous: false,
            username: credentials.username,
            domain: credentials.domain.unwrap_or_default(),
            password: credentials.password,
            save: gio::PasswordSave::Never,
        }
    }

    pub(crate) fn from_response(response: &MountResponse) -> Option<Self> {
        match response {
            MountResponse::Anonymous => Some(Self {
                anonymous: true,
                username: String::new(),
                domain: String::new(),
                password: String::new(),
                save: gio::PasswordSave::Never,
            }),
            MountResponse::Password(credentials) => Some(Self {
                anonymous: false,
                username: credentials.user.clone().unwrap_or_default(),
                domain: credentials.domain.clone().unwrap_or_default(),
                password: credentials.password.clone().unwrap_or_default(),
                save: remember_to_gio(credentials.remember),
            }),
            MountResponse::Choice(_) | MountResponse::Abort => None,
        }
    }
}

/// Strips embedded URI credentials into one-shot [`MountCredentials`] that are never saved.
pub(crate) fn credentials_from_location_input(
    input: &str,
) -> Result<(String, Option<MountCredentials>), LocationValidationError> {
    let Some(uri) = typed_location_uri(input).filter(|uri| uri.contains("://")) else {
        return Ok((input.to_owned(), None));
    };
    let (sanitized, credentials) = sanitize_uri_credentials(uri)?;
    Ok((sanitized, credentials.map(MountCredentials::from_uri)))
}

#[derive(Clone, Debug)]
pub(crate) struct MountPromptDetails {
    pub(crate) message: String,
    pub(crate) default_user: String,
    pub(crate) default_domain: String,
    pub(crate) flags: gio::AskPasswordFlags,
    pub(crate) encrypted: bool,
}

impl MountPromptDetails {
    pub(crate) fn fallback(location: &Location) -> Self {
        Self {
            message: rust_i18n::t!(
                "Enter your credentials for “%{value1}”.",
                value1 = location.display_path()
            )
            .into_owned(),
            default_user: String::new(),
            default_domain: String::new(),
            flags: fallback_ask_password_flags(location),
            encrypted: false,
        }
    }

    pub(crate) fn password_request(
        &self,
        retry: bool,
        previous: Option<&RetryDefaults>,
    ) -> PasswordRequest {
        let secret = if self.encrypted || Secret::guess(&self.message) == Secret::Passphrase {
            Secret::Passphrase
        } else {
            Secret::Password
        };
        let (default_user, default_domain) = match previous {
            Some(prev) => (prev.username.clone(), prev.domain.clone()),
            None => (self.default_user.clone(), self.default_domain.clone()),
        };
        let has = |flag| self.flags.contains(flag);
        PasswordRequest {
            message: self.message.clone(),
            default_user,
            default_domain,
            needs_user: has(gio::AskPasswordFlags::NEED_USERNAME),
            needs_domain: has(gio::AskPasswordFlags::NEED_DOMAIN),
            needs_password: has(gio::AskPasswordFlags::NEED_PASSWORD),
            anonymous_allowed: has(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED),
            saving_allowed: has(gio::AskPasswordFlags::SAVING_SUPPORTED),
            secret,
            error: retry.then(|| authentication_retry_message(self.flags, &self.message, secret)),
        }
    }
}

fn fallback_ask_password_flags(location: &Location) -> gio::AskPasswordFlags {
    let flags = gio::AskPasswordFlags::NEED_USERNAME
        | gio::AskPasswordFlags::NEED_PASSWORD
        | gio::AskPasswordFlags::SAVING_SUPPORTED;
    if location
        .uri_value()
        .is_some_and(|uri| uri.starts_with("smb://"))
    {
        flags | gio::AskPasswordFlags::NEED_DOMAIN | gio::AskPasswordFlags::ANONYMOUS_SUPPORTED
    } else {
        flags
    }
}

/// How a mount operation ended, with non-secret retry defaults and what the backend asked for.
pub(crate) struct MountOutcome {
    pub(crate) result: Result<(), glib::Error>,
    pub(crate) attempted: Option<RetryDefaults>,
    pub(crate) details: Option<MountPromptDetails>,
}

/// Progress callback receiving GIO's `show-unmount-progress` text.
pub(crate) type ProgressHandler = Rc<dyn Fn(&str)>;

/// Pending prompt tickets owned by one [`BoundOperation`], each paired with its withdrawal flag.
type PendingPrompts = Rc<RefCell<Vec<(u64, Rc<Cell<bool>>)>>>;

/// Options for binding a [`gio::MountOperation`] to the window's mount prompts.
#[derive(Default)]
pub(crate) struct OperationOptions {
    pub(crate) encrypted: bool,
    /// What the backend's `ask-question` carries; see [`question_kind_for`].
    pub(crate) questions: QuestionKind,
    pub(crate) supplied: Option<MountCredentials>,
    pub(crate) on_prompt_open: Option<Rc<dyn Fn()>>,
    pub(crate) on_submitted: Option<Rc<dyn Fn()>>,
    pub(crate) on_unmount_progress: Option<ProgressHandler>,
}

pub(crate) struct BoundOperation {
    operation: gio::MountOperation,
    later: WeakLater<App>,
    pending: PendingPrompts,
    processes: processes::ProcessesState,
    attempted: Rc<RefCell<Option<RetryDefaults>>>,
    details: Rc<RefCell<Option<MountPromptDetails>>>,
    question_declined: Rc<Cell<bool>>,
}

impl BoundOperation {
    pub(crate) fn new(later: WeakLater<App>, options: OperationOptions) -> Self {
        let operation = gio::MountOperation::new();
        let pending: PendingPrompts = Rc::default();
        let processes = processes::ProcessesState::default();
        let initial_attempted = options
            .supplied
            .as_ref()
            .map(RetryDefaults::from_credentials);
        let attempted = Rc::new(RefCell::new(initial_attempted));
        let details = Rc::new(RefCell::new(None));
        let question_declined = Rc::new(Cell::new(false));

        connect_ask_password(
            &operation,
            later.clone(),
            PasswordState {
                encrypted: options.encrypted,
                supplied: RefCell::new(options.supplied),
                already_prompted: Cell::new(attempted.borrow().is_some()),
                pending: Rc::clone(&pending),
                attempted: Rc::clone(&attempted),
                details: Rc::clone(&details),
                on_prompt_open: options.on_prompt_open,
                on_submitted: options.on_submitted,
            },
        );
        connect_ask_question(
            &operation,
            later.clone(),
            QuestionState {
                kind: options.questions,
                pending: Rc::clone(&pending),
                declined: Rc::clone(&question_declined),
            },
        );
        processes::connect_show_processes(
            &operation,
            later.clone(),
            Rc::clone(&pending),
            processes.clone(),
        );
        if let Some(on_progress) = options.on_unmount_progress {
            connect_unmount_progress(&operation, on_progress);
        }
        connect_aborted(
            &operation,
            later.clone(),
            Rc::clone(&pending),
            processes.clone(),
        );

        Self {
            operation,
            later,
            pending,
            processes,
            attempted,
            details,
            question_declined,
        }
    }

    pub(crate) fn operation(&self) -> &gio::MountOperation {
        &self.operation
    }

    /// Asks before the first connection this run to an endpoint that sends credentials and
    /// content unencrypted. Declining, or the operation ending first, fails as `Cancelled` so
    /// the caller returns quietly to where it was.
    pub(crate) async fn confirm_plaintext(&self, location: &Location) -> Result<(), glib::Error> {
        let Some(endpoint) = plaintext_endpoint_to_confirm(location) else {
            return Ok(());
        };
        let request = QuestionRequest {
            message: endpoint.as_str().to_owned(),
            choices: vec![
                Choice {
                    label: tr("Connect Anyway"),
                    rejects: false,
                },
                Choice {
                    label: tr("Cancel"),
                    rejects: true,
                },
            ],
            kind: QuestionKind::PlaintextTransport,
        };
        let (sender, receiver) = futures_channel::oneshot::channel();
        enqueue_prompt(
            &self.later,
            &self.pending,
            MountRequest::Question(request),
            move |response| {
                let _ = sender.send(response == MountResponse::Choice(0));
            },
        );
        if receiver.await.unwrap_or(false) {
            endpoint.acknowledge();
            Ok(())
        } else {
            Err(glib::Error::new(
                gio::IOErrorEnum::Cancelled,
                "Unencrypted connection declined",
            ))
        }
    }

    pub(crate) fn finish(self, result: Result<(), glib::Error>) -> MountOutcome {
        withdraw_all(&self.later, &self.pending, &self.processes);
        MountOutcome {
            result: trust_question_result(result, self.question_declined.get()),
            attempted: self.attempted.borrow().clone(),
            details: self.details.borrow().clone(),
        }
    }
}

impl Drop for BoundOperation {
    fn drop(&mut self) {
        withdraw_all(&self.later, &self.pending, &self.processes);
    }
}

struct PasswordState {
    encrypted: bool,
    supplied: RefCell<Option<MountCredentials>>,
    already_prompted: Cell<bool>,
    pending: PendingPrompts,
    attempted: Rc<RefCell<Option<RetryDefaults>>>,
    details: Rc<RefCell<Option<MountPromptDetails>>>,
    on_prompt_open: Option<Rc<dyn Fn()>>,
    on_submitted: Option<Rc<dyn Fn()>>,
}

fn connect_ask_password(
    operation: &gio::MountOperation,
    later: WeakLater<App>,
    state: PasswordState,
) {
    operation.connect_ask_password(move |op, message, default_user, default_domain, flags| {
        op.stop_signal_emission_by_name("ask-password");
        let info = MountPromptDetails {
            message: message.to_owned(),
            default_user: default_user.to_owned(),
            default_domain: default_domain.to_owned(),
            flags,
            encrypted: state.encrypted,
        };
        state.details.replace(Some(info.clone()));
        if let Some(credentials) = state.supplied.borrow_mut().take() {
            apply_credentials(op, &credentials);
            op.reply(gio::MountOperationResult::Handled);
            return;
        }
        if let Some(on_open) = state.on_prompt_open.as_ref() {
            on_open();
        }
        let retry = state.already_prompted.replace(true);
        let request = info.password_request(retry, state.attempted.borrow().as_ref());
        let op = op.clone();
        let attempted = Rc::clone(&state.attempted);
        let on_submitted = state.on_submitted.clone();
        enqueue_prompt(
            &later,
            &state.pending,
            MountRequest::Password(request),
            move |response| {
                if let Some(credentials) = MountCredentials::from_response(&response) {
                    attempted.replace(Some(RetryDefaults::from_credentials(&credentials)));
                    if let Some(on_submitted) = on_submitted.as_ref() {
                        on_submitted();
                    }
                    apply_credentials(&op, &credentials);
                    op.reply(gio::MountOperationResult::Handled);
                } else {
                    op.reply(gio::MountOperationResult::Aborted);
                }
            },
        );
    });
}

/// What a backend's `ask-question` carries for `location`: SFTP's host key, or the certificate
/// GVfs's FTP and WebDAV backends ask about when it fails validation.
pub(crate) fn question_kind_for(location: &Location) -> QuestionKind {
    match location.backend_name().as_str() {
        "sftp" => QuestionKind::HostKey,
        "ftp" | "ftps" | "dav" | "davs" => QuestionKind::Certificate,
        _ => QuestionKind::Plain,
    }
}

struct QuestionState {
    kind: QuestionKind,
    pending: PendingPrompts,
    declined: Rc<Cell<bool>>,
}

const GVFS_REJECTION_LABELS: [&str; 7] = [
    "Cancel",
    "Cancel Login",
    "No",
    "Reject",
    "Deny",
    "Abort",
    "Disconnect",
];

fn gvfs_choice_rejects(label: &str) -> bool {
    if looks_like_rejection(label) {
        return true;
    }
    let normalized = label.trim().to_lowercase();
    GVFS_REJECTION_LABELS.iter().any(|&english| {
        let translated = glib::dgettext(Some("gvfs"), english).trim().to_lowercase();
        !translated.is_empty()
            && (normalized == translated || normalized.starts_with(&format!("{translated} ")))
    })
}

/// A trust question's choice left unmarked by its label still rejects: answering a two-choice
/// question with the second choice never accepts a key or certificate.
fn mark_default_trust_rejection(choices: &mut [Choice]) {
    if choices.len() != 2 {
        return;
    }
    if !choices.iter().any(|choice| choice.rejects) {
        choices[1].rejects = true;
    }
}

fn question_choices(raw: &glib::StrV, trust: bool) -> Vec<Choice> {
    let mut choices: Vec<Choice> = raw
        .iter()
        .map(|label| Choice {
            label: label.as_str().to_owned(),
            rejects: gvfs_choice_rejects(label.as_str()),
        })
        .collect();
    if trust {
        mark_default_trust_rejection(&mut choices);
    }
    choices
}

fn connect_ask_question(
    operation: &gio::MountOperation,
    later: WeakLater<App>,
    state: QuestionState,
) {
    operation.connect_local("ask-question", false, move |values| {
        let op = values.first()?.get::<gio::MountOperation>().ok()?;
        let message = values.get(1)?.get::<String>().ok()?;
        let choices = values.get(2)?.get::<glib::StrV>().ok()?;
        op.stop_signal_emission_by_name("ask-question");
        if choices.is_empty() {
            op.reply(gio::MountOperationResult::Unhandled);
            return None;
        }
        let trust = state.kind != QuestionKind::Plain;
        let choices = question_choices(&choices, trust);
        let rejects: Vec<bool> = choices.iter().map(|choice| choice.rejects).collect();
        // GVfs's certificate check ignores `Aborted` and reads the choice, which defaults to 0:
        // "Yes". Preselecting the rejecting one keeps every way of aborting from accepting.
        let rejecting = rejects.iter().position(|rejects| *rejects);
        op.set_choice(i32::try_from(rejecting.unwrap_or(rejects.len())).unwrap_or(i32::MAX));
        let message = if trust {
            sanitize_failure_message(&message)
        } else {
            message
        };
        let request = QuestionRequest {
            message,
            choices,
            kind: state.kind,
        };
        let declined = Rc::clone(&state.declined);
        enqueue_prompt(
            &later,
            &state.pending,
            MountRequest::Question(request),
            move |response| match response {
                MountResponse::Choice(index) => {
                    if trust && rejects.get(index).copied().unwrap_or(false) {
                        declined.set(true);
                    }
                    op.set_choice(i32::try_from(index).unwrap_or(i32::MAX));
                    op.reply(gio::MountOperationResult::Handled);
                }
                _ => {
                    if trust {
                        declined.set(true);
                    }
                    op.reply(gio::MountOperationResult::Aborted);
                }
            },
        );
        None
    });
}

fn connect_unmount_progress(operation: &gio::MountOperation, on_progress: ProgressHandler) {
    operation.connect_show_unmount_progress(move |op, message, _time_left, _bytes_left| {
        op.stop_signal_emission_by_name("show-unmount-progress");
        on_progress(message);
    });
}

fn connect_aborted(
    operation: &gio::MountOperation,
    later: WeakLater<App>,
    pending: PendingPrompts,
    processes: processes::ProcessesState,
) {
    operation.connect_aborted(move |_| withdraw_all(&later, &pending, &processes));
}

fn enqueue_prompt(
    later: &WeakLater<App>,
    pending: &PendingPrompts,
    request: MountRequest,
    reply: impl FnOnce(MountResponse) + 'static,
) {
    let Some(strong) = later.upgrade() else {
        reply(MountResponse::Abort);
        return;
    };
    let id = next_id();
    let withdrawn = Rc::new(Cell::new(false));
    pending.borrow_mut().push((id, Rc::clone(&withdrawn)));
    let ticket = PromptTicket::new(id, withdrawn, reply);
    strong.then(move |app: &mut App, _: &mut Tx| {
        open_prompt(app, request, ticket);
        true
    });
}

fn withdraw_all(
    later: &WeakLater<App>,
    pending: &PendingPrompts,
    processes: &processes::ProcessesState,
) {
    processes.invalidate();
    let ids: Vec<u64> = pending
        .borrow_mut()
        .drain(..)
        .map(|(id, withdrawn)| {
            withdrawn.set(true);
            id
        })
        .collect();
    if ids.is_empty() {
        return;
    }
    if let Some(strong) = later.upgrade() {
        strong.then(move |app: &mut App, _: &mut Tx| {
            for id in ids {
                withdraw_prompt(app, id);
            }
            true
        });
    }
}

pub(crate) fn show_retry_prompt(
    app: &mut App,
    details: &MountPromptDetails,
    previous: Option<&RetryDefaults>,
    on_submit: impl FnOnce(MountCredentials) + 'static,
    on_cancel: impl FnOnce() + 'static,
) -> u64 {
    let retry = previous.is_some();
    let defaults = previous
        .cloned()
        .unwrap_or_else(|| RetryDefaults::fallback_for(details));
    let request = details.password_request(retry, Some(&defaults));
    let id = next_id();
    let withdrawn = Rc::new(Cell::new(false));
    let ticket = PromptTicket::new(id, withdrawn, move |response| {
        if let Some(credentials) = MountCredentials::from_response(&response) {
            on_submit(credentials);
        } else {
            on_cancel();
        }
    });
    open_prompt(app, MountRequest::Password(request), ticket);
    id
}

/// Applies `credentials` onto a [`gio::MountOperation`] before replying `Handled`.
pub(crate) fn apply_credentials(operation: &gio::MountOperation, credentials: &MountCredentials) {
    operation.set_anonymous(credentials.anonymous);
    if credentials.anonymous {
        return;
    }
    operation.set_username(Some(&credentials.username));
    if !credentials.domain.is_empty() {
        operation.set_domain(Some(&credentials.domain));
    }
    operation.set_password(Some(&credentials.password));
    operation.set_password_save(credentials.save);
}

fn remember_to_gio(remember: Remember) -> gio::PasswordSave {
    match remember {
        Remember::Never => gio::PasswordSave::Never,
        Remember::ForSession => gio::PasswordSave::ForSession,
        Remember::Permanently => gio::PasswordSave::Permanently,
    }
}

pub(crate) fn authentication_retry_message(
    flags: gio::AskPasswordFlags,
    _message: &str,
    secret: Secret,
) -> String {
    let mut fields = Vec::new();
    if flags.contains(gio::AskPasswordFlags::NEED_USERNAME) {
        fields.push("username");
    }
    if flags.contains(gio::AskPasswordFlags::NEED_DOMAIN) {
        fields.push("domain");
    }
    if flags.contains(gio::AskPasswordFlags::NEED_PASSWORD) {
        fields.push(match secret {
            Secret::Passphrase => "passphrase",
            Secret::Password => "password",
        });
    }
    if fields.is_empty() {
        tr("That attempt wasn’t accepted. Try again.")
    } else {
        rust_i18n::t!(
            "Those credentials weren’t accepted. Check %{value1} and try again.",
            value1 = list(fields.into_iter().map(tr))
        )
        .into_owned()
    }
}

#[cfg(test)]
mod tests;
