// SPDX-License-Identifier: MIT

use super::{
    await_cancellable, cancelled_event,
    mount_profile::folder_name_limit,
    names::{numbered_name, with_number},
    operation_handle,
    release::{self, ActiveOperation},
    run_blocking, typed_names, validated_child, was_cancelled,
};
use crate::{
    adapters::{gio_file_for_location, location_for_file, query_file_entry, volume::NameLimit},
    model::Location,
    services::{LoadHandle, OperationEvent, OperationRequestId},
};
use gio::prelude::*;
use std::{collections::HashSet, ffi::OsStr, rc::Rc};

pub(super) struct NewEntry {
    pub(super) id: OperationRequestId,
    pub(super) parent: Location,
    pub(super) name: String,
    pub(super) unique_name: bool,
    pub(super) is_directory: bool,
    /// File whose content seeds the new file.
    pub(super) template: Option<Location>,
}

/// Which step failed: only creation errors can mean the name is taken.
enum Failure {
    Create(glib::Error),
    Fill(glib::Error),
}

const SPLICE_CLOSE_BOTH: gio::OutputStreamSpliceFlags =
    gio::OutputStreamSpliceFlags::CLOSE_SOURCE.union(gio::OutputStreamSpliceFlags::CLOSE_TARGET);

pub(super) fn start(entry: NewEntry, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
    let cancellable = gio::Cancellable::new();
    let operation_cancellable = cancellable.clone();
    let _task = glib::MainContext::default().spawn_local(async move {
        let natives = release::natives(std::iter::once(&entry.parent).chain(&entry.template));
        let _operation = ActiveOperation::begin(natives);
        emit(create(&entry, &operation_cancellable).await);
    });
    operation_handle(cancellable)
}

async fn create(entry: &NewEntry, cancellable: &gio::Cancellable) -> OperationEvent {
    let id = entry.id;
    let directory = gio_file_for_location(&entry.parent);
    let mut suffix = 0u64;
    let mut limit = NameLimit::default();
    loop {
        let candidate = candidate_name(entry, suffix, limit);
        let file = match validated_child(&directory, &candidate) {
            Ok(file) => file,
            Err(message) => return failed(id, crate::i18n::tr(message)),
        };
        // Only typed names are refused; default ones are Strata's own.
        if !entry.unique_name
            && let Some(message) =
                typed_names::refused_in(&directory, &entry.name, entry.is_directory).await
        {
            return failed(id, message);
        }
        let Some(location) = location_for_file(&file) else {
            return failed(id, crate::i18n::tr("The new item has an invalid URI"));
        };
        if cancellable.is_cancelled() {
            let affected = HashSet::from([entry.parent.clone()]);
            return cancelled_event(id, Vec::new(), Vec::new(), vec![location], affected);
        }
        match make_entry(&file, entry, cancellable).await {
            Ok(()) => return created_event(entry, location).await,
            // Retry only a collision from atomic creation, never a preflight exists() check.
            Err(Failure::Create(error)) if retries(entry, &error, suffix) => {
                if suffix == 0 {
                    limit = folder_name_limit(&directory).await;
                }
                suffix += 1;
            }
            Err(failure) => {
                if matches!(failure, Failure::Fill(_)) {
                    discard_partial(&file).await;
                }
                return failure_event(entry, &candidate, location, failure);
            }
        }
    }
}

fn retries(entry: &NewEntry, error: &glib::Error, suffix: u64) -> bool {
    entry.unique_name && name_taken(error, entry.is_directory) && suffix < u64::MAX
}

async fn created_event(entry: &NewEntry, location: Location) -> OperationEvent {
    if entry.unique_name {
        let listed = query_file_entry(location.clone()).await;
        OperationEvent::EntryCreated {
            request_id: entry.id,
            location,
            entry: listed.ok().map(Box::new),
        }
    } else {
        OperationEvent::Created {
            request_id: entry.id,
        }
    }
}

fn failure_event(
    entry: &NewEntry,
    candidate: &str,
    location: Location,
    failure: Failure,
) -> OperationEvent {
    let error = match failure {
        Failure::Create(error) if name_taken(&error, entry.is_directory) => {
            let message = rust_i18n::t!("“%{name}” already exists", name = candidate);
            return failed(entry.id, message.into_owned());
        }
        Failure::Create(error) | Failure::Fill(error) => error,
    };
    if was_cancelled(&error) {
        let affected = HashSet::from([entry.parent.clone()]);
        return cancelled_event(entry.id, Vec::new(), vec![location], Vec::new(), affected);
    }
    failed(entry.id, creation_failed(candidate, &error))
}

/// Default names number the whole name; template copies keep their extension.
fn candidate_name(entry: &NewEntry, suffix: u64, limit: NameLimit) -> String {
    if suffix == 0 {
        return entry.name.clone();
    }
    let name = OsStr::new(&entry.name);
    let numbered = if entry.template.is_some() {
        with_number(name, suffix, entry.is_directory, limit)
    } else {
        numbered_name(name, suffix, OsStr::new(""), limit, entry.is_directory)
    };
    numbered.to_string_lossy().into_owned()
}

fn failed(request_id: OperationRequestId, message: String) -> OperationEvent {
    OperationEvent::Failed {
        request_id,
        message,
        password_failure: None,
    }
}

async fn make_entry(
    file: &gio::File,
    entry: &NewEntry,
    cancellable: &gio::Cancellable,
) -> Result<(), Failure> {
    if entry.is_directory {
        return await_cancellable(file, cancellable, |file, cancellable, result| {
            file.make_directory_async(glib::Priority::DEFAULT, Some(cancellable), move |output| {
                result.resolve(output)
            });
        })
        .await
        .map_err(Failure::Create);
    }
    match &entry.template {
        Some(template) => {
            create_from_template(file, &gio_file_for_location(template), cancellable).await
        }
        None => create_empty_file(file, cancellable)
            .await
            .map_err(Failure::Create),
    }
}

/// Create the target exclusively, then fill it; it is published only once closed.
async fn create_from_template(
    file: &gio::File,
    template: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), Failure> {
    if file.is_native() && template.is_native() {
        let (file, template, cancellable) = (file.clone(), template.clone(), cancellable.clone());
        return run_blocking(move || {
            cancellable.set_error_if_cancelled()?;
            let output = file.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE)?;
            let filled = template
                .read(Some(&cancellable))
                .and_then(|input| output.splice(&input, SPLICE_CLOSE_BOTH, Some(&cancellable)));
            if filled.is_err() {
                let _ = output.close(gio::Cancellable::NONE);
            }
            Ok(filled.map(drop))
        })
        .await
        .map_err(Failure::Create)?
        .map_err(Failure::Fill);
    }
    let output = await_cancellable(file, cancellable, |file, cancellable, result| {
        file.create_async(
            gio::FileCreateFlags::NONE,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await
    .map_err(Failure::Create)?;
    let filled = splice_template(&output, template, cancellable).await;
    if filled.is_err() {
        let _ = output.close_future(glib::Priority::DEFAULT).await;
    }
    filled.map_err(Failure::Fill)
}

async fn splice_template(
    output: &gio::FileOutputStream,
    template: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let input = await_cancellable(template, cancellable, |template, cancellable, result| {
        template.read_async(glib::Priority::DEFAULT, Some(cancellable), move |input| {
            result.resolve(input)
        });
    })
    .await?;
    await_cancellable(output, cancellable, move |output, cancellable, result| {
        output.splice_async(
            &input,
            SPLICE_CLOSE_BOTH,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |spliced| result.resolve(spliced),
        );
    })
    .await
    .map(drop)
}

/// Best effort: the operation's own cancellable may already be cancelled.
async fn discard_partial(file: &gio::File) {
    if file.is_native() {
        let file = file.clone();
        let _ = run_blocking(move || file.delete(gio::Cancellable::NONE)).await;
    } else {
        let _ = file.delete_future(glib::Priority::DEFAULT).await;
    }
}

/// Finish closing the empty file before publishing it for rename.
pub(super) async fn create_empty_file(
    file: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    if file.is_native() {
        let file = file.clone();
        let cancellable = cancellable.clone();
        return run_blocking(move || {
            cancellable.set_error_if_cancelled()?;
            file.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE)?
                .close(gio::Cancellable::NONE)
        })
        .await;
    }
    let stream = await_cancellable(file, cancellable, |file, cancellable, result| {
        file.create_async(
            gio::FileCreateFlags::NONE,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?;
    stream.close_future(glib::Priority::DEFAULT).await
}

pub(super) fn name_taken(error: &glib::Error, is_directory: bool) -> bool {
    error.matches(gio::IOErrorEnum::Exists)
        || (!is_directory && error.matches(gio::IOErrorEnum::IsDirectory))
}

fn creation_failed(name: &str, error: &glib::Error) -> String {
    rust_i18n::t!(
        "Could not create “%{name}”: %{error}",
        name = name,
        error = crate::services::gio_error_detail(error)
    )
    .into_owned()
}
