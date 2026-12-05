// SPDX-License-Identifier: MIT

#[cfg(test)]
pub(crate) mod argument;
#[cfg(not(test))]
mod argument;
mod reveal;

use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::{OsStr, OsString},
    path::Path,
};

use strata_core::model::Location;
use strata_fs::{
    adapters::{
        RevealMethod, RevealRequest, location_for_commandline_arg, location_for_uri_arg,
        reveal_requests,
    },
    services::sanitize_diagnostic_target,
};
use strata_platform::single_instance::{
    self, AppId, Claim, Event, Launch, Options, Reveal, RevealMethod as Called,
};

pub(crate) use argument::{
    OpenArgument, open as open_argument, open_in_tab as open_argument_in_tab, open_unavailable,
    overlay as argument_overlay,
};
pub(crate) use reveal::open as open_reveal;

use crate::{sidebar::unlock_argument::UnlockTarget, startup::APPLICATION_ID};

/// A window the process is asked to open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Opening {
    /// The process's own launch with no argument: the saved session, or the default folder.
    Plain,
    Present,
    /// An argument: a folder opens, a file is shown selected in its folder.
    Argument(Location),
    /// An explicit launch target that could not be resolved to a valid location.
    Unavailable(String),
    Reveal(RevealRequest),
    /// `--unlock-volume`: a window that unlocks the encrypted volume named.
    Unlock(UnlockTarget),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    pub(crate) opening: Opening,
    pub(crate) token: Option<String>,
}

thread_local! {
    /// What the bus asked for since the host last looked: on the interface thread.
    static QUEUED: RefCell<VecDeque<Asked>> = const { RefCell::new(VecDeque::new()) };
    /// The primary, kept for the life of the process and released as it quits.
    static PRIMARY: RefCell<Option<single_instance::Primary>> = const { RefCell::new(None) };
}

pub(crate) fn claim(launch: Launch, service: bool) -> Claim {
    let id = AppId::new(APPLICATION_ID).expect("Strata's application id is a valid one");
    single_instance::claim(
        &id,
        launch,
        &Options {
            service,
            file_manager1: true,
            ..Options::default()
        },
    )
}

pub(crate) fn attach(primary: single_instance::Primary) {
    primary.attach(|event| glib::MainContext::default().invoke(move || heard(event)));
    PRIMARY.with(|kept| *kept.borrow_mut() = Some(primary));
}

pub(crate) fn release() -> bool {
    let Some(primary) = PRIMARY.with(|kept| kept.borrow_mut().take()) else {
        return false;
    };
    let was_claimed = primary.is_claimed();
    primary.release();
    was_claimed
}

/// Re-claims the single-instance bus name if a launch arrived right before `release` completed.
pub(crate) fn reclaim() {
    if let Claim::Primary(primary) = claim(Launch::default(), true) {
        attach(primary);
    }
}

pub(crate) fn has_asked() -> bool {
    QUEUED.with(|queued| !queued.borrow().is_empty())
}

pub(crate) fn take_asked() -> Vec<Asked> {
    QUEUED.with(|queued| queued.borrow_mut().drain(..).collect())
}

/// [`take_asked`], for a host whose windows take no activation token.
#[cfg(any(test, feature = "qa"))]
pub(crate) fn take() -> Vec<Opening> {
    take_asked()
        .into_iter()
        .map(|asked| asked.opening)
        .collect()
}

pub(crate) fn queue_first(asked: impl IntoIterator<Item = Asked>) {
    let asked: Vec<Asked> = asked.into_iter().collect();
    QUEUED.with(|queued| {
        let mut queued = queued.borrow_mut();
        for item in asked.into_iter().rev() {
            queued.push_front(item);
        }
    });
}

pub(crate) fn ask_for_window(location: Location) {
    queue_with([Opening::Argument(location)], None);
}

/// Queues `openings`, each to be created with `token`.
fn queue_with(openings: impl IntoIterator<Item = Opening>, token: Option<&str>) {
    let token = token.filter(|token| !token.is_empty()).map(str::to_owned);
    QUEUED.with(|queued| {
        queued
            .borrow_mut()
            .extend(openings.into_iter().map(|opening| Asked {
                opening,
                token: token.clone(),
            }));
    });
}

#[cfg(test)]
pub(crate) fn queue_event(event: Event) {
    heard(event);
}

fn heard(event: Event) {
    match event {
        Event::CommandLine(command) => queue_with(
            openings(command.arguments(), command.cwd(), command.is_remote()),
            command.activation().token(),
        ),
        Event::Activate(activation) => queue_with([Opening::Present], activation.token()),
        Event::Open {
            uris, activation, ..
        } => queue_with(
            uris.iter().map(|uri| opening_for_uri(uri)),
            activation.token(),
        ),
        // FileManager1's startup id is the caller's activation token, when it has one.
        Event::Reveal(reveal) => queue_with(revealed(&reveal), Some(&reveal.startup_id)),
        // No actions are exported.
        Event::Action { .. } => {}
    }
}

fn revealed(reveal: &Reveal) -> Vec<Opening> {
    let method = match reveal.method {
        Called::Folders => RevealMethod::Folders,
        Called::Items => RevealMethod::Items,
        Called::ItemProperties => RevealMethod::ItemProperties,
    };
    let requests = reveal_requests(method, &reveal.uris);
    requests.into_iter().map(Opening::Reveal).collect()
}

pub(crate) const UNLOCK_VOLUME: &str = "--unlock-volume";

/// Matches `--unlock-volume=<bytes>` on raw `OsStr` bytes so non-UTF-8 operands
/// are still recognized as `--unlock-volume` (returning `Some(None)`) rather than paths.
pub(crate) fn unlock_inline_operand(option: &OsStr) -> Option<Option<&str>> {
    option
        .as_encoded_bytes()
        .strip_prefix(UNLOCK_VOLUME.as_bytes())
        .and_then(|rest| rest.strip_prefix(b"="))
        .map(|rest| std::str::from_utf8(rest).ok())
}

/// The operand of `--unlock-volume DEVICE` or `--unlock-volume=DEVICE`, before any `--`.
/// Follows GLib's last-wins semantics when repeated.
fn unlock_operand(arguments: &[OsString]) -> Option<&str> {
    let mut operand = None;
    let mut options = arguments.iter().skip(1);
    while let Some(argument) = options.next() {
        if argument == "--" {
            break;
        }
        if argument == UNLOCK_VOLUME {
            operand = options.next().and_then(|value| value.to_str());
        } else if let Some(value) = unlock_inline_operand(argument) {
            operand = value;
        }
    }
    operand
}

fn unlock_target(arguments: &[OsString]) -> Option<UnlockTarget> {
    unlock_operand(arguments).and_then(UnlockTarget::parse)
}

fn openings(arguments: &[OsString], cwd: Option<&Path>, handed_over: bool) -> Vec<Opening> {
    if let Some(target) = unlock_target(arguments) {
        return vec![Opening::Unlock(target)];
    }
    let paths = paths(arguments);
    if paths.is_empty() {
        return vec![if handed_over {
            Opening::Present
        } else {
            Opening::Plain
        }];
    }
    paths
        .iter()
        .map(|path| opening_for_argument(path, cwd))
        .collect()
}

fn paths(arguments: &[OsString]) -> Vec<&OsString> {
    let mut ended = false;
    let mut paths = Vec::new();
    for argument in arguments.iter().skip(1) {
        if !ended && argument == "--" {
            ended = true;
            continue;
        }
        let option = !ended
            && argument
                .to_str()
                .is_some_and(|text| text.starts_with('-') && text != "-");
        if !option {
            paths.push(argument);
        }
    }
    paths
}

fn location_for_argument(argument: &OsString, cwd: Option<&Path>) -> Option<Location> {
    location_for_commandline_arg(argument, cwd)
}

fn unavailable_opening(raw: &str) -> Opening {
    let sanitized = sanitize_diagnostic_target(raw);
    tracing::warn!(target = %sanitized, "unresolvable launch target");
    Opening::Unavailable(sanitized)
}

fn opening_for_argument(argument: &OsString, cwd: Option<&Path>) -> Opening {
    match location_for_argument(argument, cwd) {
        Some(location) => Opening::Argument(location),
        None => unavailable_opening(&argument.to_string_lossy()),
    }
}

fn opening_for_uri(uri: &str) -> Opening {
    match location_for_uri_arg(uri) {
        Some(location) => Opening::Argument(location),
        None => unavailable_opening(uri),
    }
}

#[cfg(test)]
mod tests;
