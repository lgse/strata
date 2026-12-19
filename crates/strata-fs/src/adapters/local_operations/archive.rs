// SPDX-License-Identifier: MIT

mod compression;
mod decoders;
mod destination;
mod extraction;
mod listing;

#[cfg(any(test, feature = "test-support"))]
pub use listing::ArchiveListing;
pub use listing::{
    ARCHIVE_UNSUPPORTED_MESSAGE, ArchiveListingStatus, decode_archive_listing,
    list_archive_entries_direct,
};

#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the tests use most of these fixtures")
)]
mod fixtures;
#[cfg(test)]
mod helper_tests;
#[cfg(any(test, feature = "test-support"))]
pub use fixtures::write_compression_fixture;
#[cfg(test)]
mod tests;

use super::{
    fs_ops::{Entry, folder_stamp, fs},
    progress::TransferProgressTracker,
    release::ActiveOperation,
};
use crate::{
    model::{ArchiveLayout, Location},
    services::{
        ArchiveFormat, CancelledOperation, CompressRequest, ExtractRequest, LoadHandle,
        OperationEvent, OperationRequestId, PasswordFailure, TransferConflict, TransferReport,
        validate_basename,
    },
};
use compression::{
    compress_7z, compress_tar, compress_zip, inspect_archive_sources, write_staged_archive,
};
#[cfg(feature = "rar")]
use decoders::extract_rar;
use decoders::{extract_7z_from_reader, extract_single, extract_tar, extract_zip_from_archive};
use extraction::{ArchiveOutcome, ExtractTo};
use gio::prelude::*;
use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags},
    io::Errno,
};
use std::{
    collections::HashSet,
    ffi::OsStr,
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

pub(super) fn compress(request: CompressRequest, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
    let cancellable = gio::Cancellable::new();
    let release_cancellable = cancellable.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let task_cancelled = cancelled.clone();
    let work_cancelled = cancelled.clone();
    let destination = request.destination.clone();
    let source_locations = request
        .entries
        .iter()
        .map(|entry| entry.location.clone())
        .collect::<Vec<_>>();
    let _task = glib::MainContext::default().spawn_local(async move {
        let Some(dest_dir) = request.destination.native_path().map(Path::to_path_buf) else {
            emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr("Archive destination must be a local path"),
                password_failure: None,
            });
            return;
        };
        if let Err(message) = validate_basename(&request.archive_name) {
            emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr(message),
                password_failure: None,
            });
            return;
        }
        let archive_name = format!("{}.{}", request.archive_name, request.format.extension());
        let archive_path = dest_dir.join(&archive_name);
        let operation = ActiveOperation::begin([dest_dir.clone()]);
        if request.conflict == TransferConflict::ReplaceExisting {
            operation
                .release(vec![archive_path.clone()], &release_cancellable)
                .await;
        }
        let entries: Vec<std::path::PathBuf> = request
            .entries
            .iter()
            .filter_map(|e| e.location.native_path().map(Path::to_path_buf))
            .collect();
        if entries.is_empty() {
            emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr("Nothing to compress"),
                password_failure: None,
            });
            return;
        }
        let total = Arc::new(AtomicUsize::new(0));
        let progress = Arc::new(AtomicUsize::new(0));
        emit(OperationEvent::ArchiveStarted {
            request_id: request.id,
            total: 0,
        });
        let timer_id =
            archive_progress_timer(request.id, &progress, &total, &task_cancelled, &emit);
        let format = request.format;
        let password = request.password.clone();
        let work_progress = progress.clone();
        let work_total = total.clone();
        let reports = TransferProgressTracker::new(request.id, None, None, emit.clone());
        let result = write_staged_archive(
            &dest_dir,
            &archive_path,
            request.conflict,
            task_cancelled.clone(),
            Some(&reports),
            move |file| {
                let sources = inspect_archive_sources(&entries, &work_cancelled)?;
                work_total.store(sources.files, Ordering::Relaxed);
                match format {
                    ArchiveFormat::Zip => compress_zip(
                        file,
                        &entries,
                        password.as_deref(),
                        &work_progress,
                        &work_cancelled,
                    ),
                    ArchiveFormat::SevenZ => compress_7z(
                        file,
                        &entries,
                        password.as_deref(),
                        &work_progress,
                        &work_cancelled,
                    ),
                    ArchiveFormat::TarGz => compress_tar(
                        file,
                        &entries,
                        Some(sources.gzip_level()),
                        &work_progress,
                        &work_cancelled,
                    ),
                    ArchiveFormat::Tar => {
                        compress_tar(file, &entries, None, &work_progress, &work_cancelled)
                    }
                    ArchiveFormat::Rar => Err(ArchiveError::Failed(crate::i18n::tr(
                        "RAR compression is not supported",
                    ))),
                    ArchiveFormat::TarXz
                    | ArchiveFormat::TarZst
                    | ArchiveFormat::TarBz2
                    | ArchiveFormat::Gz
                    | ArchiveFormat::Xz
                    | ArchiveFormat::Zst
                    | ArchiveFormat::Bz2 => Err(ArchiveError::Failed(crate::i18n::tr(
                        "This archive uses a compression method or feature that Strata does not support.",
                    ))),
                }
            },
        )
        .await;
        timer_id.remove();
        match result {
            Ok((archive_name, original, placed)) => emit(OperationEvent::Compressed {
                request_id: request.id,
                original,
                placed,
                // Keep Both may publish under a renamed name, so rebuild the
                // location from the returned name rather than `archive_path`.
                archive: Location::local(dest_dir.join(&archive_name)),
                archive_name,
            }),
            Err(ArchiveError::Cancelled) => emit(cancelled_archive_event(
                request.id,
                destination,
                Vec::new(),
                Vec::new(),
                source_locations,
            )),
            Err(error) => emit(OperationEvent::Failed {
                request_id: request.id,
                message: error.user_message(),
                password_failure: None,
            }),
        }
    });
    LoadHandle::new(move || {
        cancelled.store(true, Ordering::Relaxed);
        cancellable.cancel();
    })
}

/// Dropping the returned handle cancels the worker. Events run on the default main context.
pub(super) fn extract(request: ExtractRequest, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
    let cancelled = Arc::new(AtomicBool::new(false));
    let task_cancelled = cancelled.clone();
    let work_cancelled = cancelled.clone();
    let destination = request.destination.clone();
    let _task = glib::MainContext::default().spawn_local(async move {
        let Some(archive_path) = request.entry.location.native_path().map(Path::to_path_buf) else {
            emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr("Archive must be a local file"),
                password_failure: None,
            });
            return;
        };
        let Some(dest_dir) = request.destination.native_path().map(Path::to_path_buf) else {
            emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr("Extract destination must be a local path"),
                password_failure: None,
            });
            return;
        };
        let _operation = ActiveOperation::begin([dest_dir.clone()]);
        let created_destination = request.created_destination;
        let format = ArchiveFormat::from_extension(&request.entry.display_name);
        let password = request.password.clone();
        let members = request.members.clone();
        let display_name = request.entry.display_name.clone();
        let progress = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(0));
        emit(OperationEvent::ArchiveStarted {
            request_id: request.id,
            total: 0,
        });
        let timer_id =
            archive_progress_timer(request.id, &progress, &total, &task_cancelled, &emit);
        let work_progress = progress.clone();
        let work_total = total.clone();
        let result = gio::spawn_blocking(move || {
            let mut report = TransferReport::default();
            // Recheck stale listings before a decoder can block opening a FIFO.
            if folder_stamp(&archive_path, false)
                .is_ok_and(|stamp| stamp.kind != FileType::RegularFile)
            {
                return Err(
                    rust_i18n::t!("Not an archive: “%{name}”", name = display_name).into_owned(),
                );
            }
            let created = created_destination
                || folder_stamp(&dest_dir, false).is_err_and(|error| error == Errno::NOENT);
            if created && let Err(e) = std::fs::create_dir_all(&dest_dir) {
                return Err(rust_i18n::t!(
                    "Could not create folder: %{error}",
                    error = crate::services::io_error_detail(&e)
                )
                .into_owned());
            }
            let mut created = CreatedFolder(created.then_some(dest_dir.as_path()));
            let to = ExtractTo {
                dir: &dest_dir,
                members: members.as_ref(),
            };
            let extracted = (|| match format.map(ArchiveFormat::layout) {
                Some(ArchiveLayout::Zip) => {
                    let file = std::fs::File::open(&archive_path)
                        .map_err(|e| crate::services::io_error_message(&e))?;
                    let mut archive = zip::ZipArchive::new(file).map_err(decoders::zip_error)?;
                    work_total.store(archive.len(), Ordering::Relaxed);
                    extract_zip_from_archive(
                        &mut archive,
                        to,
                        &display_name,
                        password.as_deref(),
                        &work_progress,
                        &work_cancelled,
                        &mut report,
                    )
                }
                Some(ArchiveLayout::SevenZ) => {
                    let pw = password
                        .as_deref()
                        .map(sevenz_rust2::Password::from)
                        .unwrap_or_default();
                    let file = std::fs::File::open(&archive_path)
                        .map_err(|e| crate::services::io_error_message(&e))?;
                    extract_7z_from_reader(
                        file,
                        to,
                        &display_name,
                        pw,
                        &work_progress,
                        &work_cancelled,
                        &mut report,
                    )
                }
                Some(ArchiveLayout::Tar(compression)) => extract_tar(
                    &archive_path,
                    to,
                    &display_name,
                    compression,
                    &work_progress,
                    &work_cancelled,
                    &mut report,
                ),
                Some(ArchiveLayout::Single(compression)) => extract_single(
                    &archive_path,
                    to,
                    &display_name,
                    compression,
                    &work_progress,
                    &work_cancelled,
                    &mut report,
                ),
                #[cfg(not(feature = "rar"))]
                Some(ArchiveLayout::Rar) => Err(archive_failed(crate::i18n::tr(
                    "RAR support is disabled in this build.",
                ))),
                #[cfg(feature = "rar")]
                Some(ArchiveLayout::Rar) => extract_rar(
                    &archive_path,
                    to,
                    &display_name,
                    password.as_deref(),
                    &work_progress,
                    &work_cancelled,
                    &mut report,
                ),
                None => Err(archive_failed(rust_i18n::t!(
                    "Unsupported archive format: %{name}",
                    name = display_name
                ))),
            })();
            if matches!(extracted, Ok(ArchiveOutcome::Completed(_))) {
                created.0 = None;
            }
            Ok((extracted, report))
        })
        .await;
        timer_id.remove();
        let result = match result {
            Ok(Err(message)) => {
                emit(OperationEvent::Failed {
                    request_id: request.id,
                    message,
                    password_failure: None,
                });
                return;
            }
            Ok(Ok((extracted, report))) => {
                if !report.is_empty() {
                    emit(OperationEvent::ItemsReported {
                        request_id: request.id,
                        report,
                    });
                }
                Ok(extracted)
            }
            Err(panic) => Err(panic),
        };
        match result {
            Ok(Ok(ArchiveOutcome::Completed(first_name))) => emit(OperationEvent::Extracted {
                request_id: request.id,
                created: first_name
                    .iter()
                    .filter_map(|name| destination.child(OsStr::new(name)))
                    .collect(),
                first_name,
            }),
            Ok(Ok(ArchiveOutcome::Cancelled {
                completed,
                failed,
                not_attempted,
            })) => emit(cancelled_archive_event(
                request.id,
                destination,
                completed,
                failed,
                not_attempted,
            )),
            Ok(Err(ArchiveError::Cancelled)) => emit(cancelled_archive_event(
                request.id,
                destination,
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )),
            Ok(Err(error)) => emit(OperationEvent::Failed {
                request_id: request.id,
                password_failure: error.password_failure(),
                message: error.user_message(),
            }),
            Err(_) => emit(OperationEvent::Failed {
                request_id: request.id,
                message: crate::i18n::tr("Extraction stopped unexpectedly"),
                password_failure: None,
            }),
        }
    });
    LoadHandle::new(move || {
        cancelled.store(true, Ordering::Relaxed);
    })
}

struct CreatedFolder<'a>(Option<&'a Path>);

impl Drop for CreatedFolder<'_> {
    fn drop(&mut self) {
        let Some((parent, name)) = self
            .0
            .and_then(|folder| Some((folder.parent()?, folder.file_name()?)))
        else {
            return;
        };
        if let Ok(parent) = fs().open_path(
            parent.as_os_str(),
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            let _ = fs().unlink(Entry::new(&parent, name), AtFlags::REMOVEDIR);
        }
    }
}

pub(crate) use crate::sandbox::archive_listing::{MAYBE_BAD_PASSWORD, PASSWORD_REQUIRED};

/// Byte size of the reusable read/write buffer used by [`copy_with_big_buf`].
const COPY_BUF: usize = 1 << 20;
const ARCHIVE_CANCELLED: &str = "Operation cancelled";

/// Failure or cooperative cancellation of a compress or extract step.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ArchiveError {
    /// The [`LoadHandle`] cancelled the operation before it finished.
    Cancelled,
    /// Encoding, decoding, or filesystem work failed with this message.
    Failed(String),
    PasswordRequired(String),
    IncorrectPassword(String),
}

impl ArchiveError {
    fn user_message(&self) -> String {
        match self {
            Self::Cancelled => crate::i18n::tr(ARCHIVE_CANCELLED),
            Self::PasswordRequired(message) | Self::IncorrectPassword(message) => {
                crate::i18n::tr(message)
            }
            Self::Failed(message) => message.clone(),
        }
    }

    fn password_failure(&self) -> Option<PasswordFailure> {
        match self {
            Self::PasswordRequired(_) => Some(PasswordFailure::Required),
            Self::IncorrectPassword(_) => Some(PasswordFailure::Incorrect),
            Self::Cancelled | Self::Failed(_) => None,
        }
    }
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str(ARCHIVE_CANCELLED),
            Self::Failed(message)
            | Self::PasswordRequired(message)
            | Self::IncorrectPassword(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<String> for ArchiveError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for ArchiveError {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }
}

fn archive_failed(error: impl std::fmt::Display) -> ArchiveError {
    ArchiveError::Failed(error.to_string())
}

fn archive_read_failed(error: std::io::Error) -> ArchiveError {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ArchiveError>())
    {
        Some(inner) => inner.clone(),
        None => archive_io_failed(&error),
    }
}

fn archive_io_failed(error: &std::io::Error) -> ArchiveError {
    archive_failed(crate::services::io_error_message(error))
}

fn check_archive_cancelled(cancelled: &AtomicBool) -> Result<(), ArchiveError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(ArchiveError::Cancelled)
    } else {
        Ok(())
    }
}

fn cancelled_archive_event(
    request_id: OperationRequestId,
    destination: Location,
    completed: Vec<Location>,
    failed: Vec<Location>,
    not_attempted: Vec<Location>,
) -> OperationEvent {
    OperationEvent::Cancelled {
        request_id,
        result: CancelledOperation {
            completed,
            failed,
            not_attempted,
            affected_locations: HashSet::from([destination]),
        },
    }
}

fn copy_with_big_buf(
    mut reader: impl std::io::Read,
    writer: &mut (impl std::io::Write + ?Sized),
    cancelled: &AtomicBool,
) -> Result<u64, ArchiveError> {
    let mut buf = vec![0u8; COPY_BUF];
    let mut total = 0;
    loop {
        check_archive_cancelled(cancelled)?;
        let n = reader.read(&mut buf).map_err(archive_read_failed)?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|error| archive_io_failed(&error))?;
        total += n as u64;
    }
    Ok(total)
}

fn archive_progress_timer(
    request_id: OperationRequestId,
    progress: &Arc<AtomicUsize>,
    total: &Arc<AtomicUsize>,
    cancelled: &Arc<AtomicBool>,
    emit: &Rc<dyn Fn(OperationEvent)>,
) -> glib::SourceId {
    let timer_progress = progress.clone();
    let timer_total = total.clone();
    let timer_cancelled = cancelled.clone();
    let timer_emit = emit.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        // Keep the source until the task calls remove(); Break would double-remove.
        if !timer_cancelled.load(Ordering::Relaxed) {
            timer_emit(OperationEvent::ArchiveProgress {
                request_id,
                completed: timer_progress.load(Ordering::Relaxed),
                total: timer_total.load(Ordering::Relaxed),
            });
        }
        glib::ControlFlow::Continue
    })
}
