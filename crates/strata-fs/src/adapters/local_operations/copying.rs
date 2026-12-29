// SPDX-License-Identifier: MIT

use super::{replacement::beside, *};

mod download;
mod tree;

use download::copy_whole_file;
pub(super) use download::download_file;
pub(super) use tree::*;

pub(super) struct CreatedCopyRoot {
    pub(super) was_created: Cell<bool>,
    pub(super) identity: Cell<Option<Recorded>>,
}

impl CreatedCopyRoot {
    pub(super) fn new() -> Self {
        Self {
            was_created: Cell::new(false),
            identity: Cell::new(None),
        }
    }
}

pub(super) async fn make_copy_folder(
    target: &gio::File,
    cancellable: &gio::Cancellable,
    created_root: &Option<Rc<CreatedCopyRoot>>,
) -> Result<(), glib::Error> {
    cancellable.set_error_if_cancelled()?;
    let folder = target.clone();
    run_blocking(move || folder.make_directory(gio::Cancellable::NONE))
        .await
        .map_err(|error| {
            if cancellable.is_cancelled() {
                cancelled_local_operation()
            } else {
                error
            }
        })?;
    if let Some(created_root) = created_root {
        created_root.was_created.set(true);
        created_root
            .identity
            .set(local_file_identity(target).await?);
    }
    Ok(())
}

pub(super) type RemoteFileStageCopy = Rc<
    dyn Fn(
        gio::File,
        gio::File,
        gio::Cancellable,
    ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>>,
>;

pub(super) type RemoteFileStageCommit = Rc<
    dyn Fn(
        gio::File,
        gio::File,
        gio::Cancellable,
    ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>>,
>;

/// FTP answers a missing file with a plain failure, so what is left decides.
pub(super) async fn discard_incomplete_copy(
    stage: gio::File,
    directory: bool,
) -> Result<(), glib::Error> {
    let uncancelled = gio::Cancellable::new;
    match permanently_delete(stage.clone(), directory, uncancelled()).await {
        Err(error)
            if !error.matches(gio::IOErrorEnum::NotFound)
                && query_exists(&stage, &uncancelled()).await =>
        {
            Err(error)
        }
        _ => Ok(()),
    }
}

async fn reserve_private(
    stage: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let stream = await_cancellable(stage, cancellable, |stage, cancellable, result| {
        stage.create_async(
            gio::FileCreateFlags::PRIVATE,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?;
    await_cancellable(&stream, cancellable, |stream, cancellable, result| {
        stream.close_async(glib::Priority::DEFAULT, Some(cancellable), move |output| {
            result.resolve(output)
        });
    })
    .await
}

/// Whether a copy of `source` has to stay unreadable to others while it is written.
async fn is_private(
    source: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<bool, glib::Error> {
    let info = await_cancellable(source, cancellable, |source, cancellable, result| {
        source.query_info_async(
            gio::FILE_ATTRIBUTE_UNIX_MODE,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?;
    Ok(info.has_attribute(gio::FILE_ATTRIBUTE_UNIX_MODE)
        && info.attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_MODE) & 0o004 == 0)
}

pub(super) fn copy_failure_after_cleanup(
    copy_error: glib::Error,
    cleanup_result: Result<(), glib::Error>,
) -> glib::Error {
    match cleanup_result {
        Ok(()) => copy_error,
        Err(cleanup_error) => io_error(rust_i18n::t!(
            "%{error}; the incomplete copy could not be removed: %{cleanup_error}",
            error = crate::services::gio_error_message(&copy_error),
            cleanup_error = crate::services::gio_error_detail(&cleanup_error)
        )),
    }
}

pub(super) async fn copy_new_remote_file_with(
    source: gio::File,
    target: gio::File,
    taken: Taken,
    cancellable: gio::Cancellable,
    copy_to_stage: RemoteFileStageCopy,
    commit_stage: RemoteFileStageCommit,
) -> Result<gio::File, glib::Error> {
    let stage = beside(&target, HiddenName::Copy)?;
    if let Err(error) = copy_to_stage(source, stage.clone(), cancellable.clone()).await {
        let cleanup = discard_incomplete_copy(stage, false).await;
        return Err(copy_failure_after_cleanup(error, cleanup));
    }
    if let Err(error) = cancellable.set_error_if_cancelled() {
        let cleanup = discard_incomplete_copy(stage, false).await;
        return Err(copy_failure_after_cleanup(error, cleanup));
    }
    let committed = first_free_target(&target, (taken, false), &cancellable, |target| {
        commit_stage(stage.clone(), target, cancellable.clone())
    })
    .await;
    match committed {
        Ok((target, ())) => Ok(target),
        Err(error) => {
            let cleanup = discard_incomplete_copy(stage, false).await;
            Err(copy_failure_after_cleanup(error, cleanup))
        }
    }
}

#[derive(Clone)]
pub(in crate::adapters::local_operations) enum CopyRecord {
    Nothing,
    Root(Rc<CreatedCopyRoot>),
}

#[cfg(test)]
pub(super) fn copy_recursively_with_progress(
    source: gio::File,
    target: gio::File,
    into: CopyInto,
    cancellable: gio::Cancellable,
    record: CopyRecord,
    progress: Option<Rc<TransferProgressTracker>>,
    names: GioNames,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    let copy = GioCopy {
        into,
        cancellable,
        record,
        placing: None,
        progress,
        names,
        replacing: None,
    };
    copy_tree(source, target, copy)
}

#[cfg(test)]
pub(super) fn copy_recursively(
    source: gio::File,
    target: gio::File,
    merge: bool,
    cancellable: gio::Cancellable,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    Box::pin(async move {
        if merge {
            return merge_copy(None, NamePolicy::default())(
                source,
                target,
                MergeCopy::default(),
                cancellable,
            )
            .await
            .map(drop);
        }
        copy_new_recursively_on_filesystem(
            source,
            target,
            Taken::Fail,
            cancellable,
            None,
            NamePolicy::default(),
            None,
        )
        .await
        .map(drop)
    })
}

pub(super) async fn copy_new_recursively_on_filesystem(
    source: gio::File,
    target: gio::File,
    taken: Taken,
    cancellable: gio::Cancellable,
    progress: Option<Rc<TransferProgressTracker>>,
    names: NamePolicy,
    left: Option<LeftOut>,
) -> Result<gio::File, glib::Error> {
    let copy = NewCopy {
        taken,
        cancellable,
        progress,
        names,
        left,
    };
    copy_new_with_ownership(source, target, copy)
        .await
        .map(|(target, _)| target)
}

/// A copy to a name nothing has yet.
pub(super) struct NewCopy {
    pub(super) taken: Taken,
    pub(super) cancellable: gio::Cancellable,
    pub(super) progress: Option<Rc<TransferProgressTracker>>,
    pub(super) names: NamePolicy,
    pub(super) left: Option<LeftOut>,
}

pub(super) async fn copy_new_with_ownership(
    source: gio::File,
    target: gio::File,
    copy: NewCopy,
) -> Result<(gio::File, Option<copy_engine::Ownership>), glib::Error> {
    if let Some((source_path, target_path)) = native_paths(&source, &target) {
        return copy_native(source_path, target_path, copy).await;
    }
    let source_type = if !target.is_native() || copy.taken.numbers() {
        Some(file_type(&source, &copy.cancellable).await?)
    } else {
        None
    };
    let is_directory = source_type == Some(gio::FileType::Directory);
    if !target.is_native() && !is_directory {
        return copy_remote_file(source, target, copy)
            .await
            .map(|target| (target, None));
    }
    copy_new_tree(source, target, is_directory, copy).await
}

fn native_paths(source: &gio::File, target: &gio::File) -> Option<(PathBuf, PathBuf)> {
    if !source.is_native() || !target.is_native() {
        return None;
    }
    let (Some(source_path), Some(target_path)) = (source.path(), target.path()) else {
        return None;
    };
    Some((source_path, target_path))
}

async fn copy_native(
    source_path: PathBuf,
    target_path: PathBuf,
    copy: NewCopy,
) -> Result<(gio::File, Option<copy_engine::Ownership>), glib::Error> {
    let options = copy_engine::Options {
        names: copy.names,
        ..copy_engine::Options::default()
    };
    let copied = copy_engine::copy_local(
        source_path,
        copy_engine::Destination::New(target_path.clone(), copy.taken),
        options,
        copy.progress,
        &copy.cancellable,
    )
    .await?;
    Ok((
        gio::File::for_path(target_path.with_file_name(copied.name)),
        copied.ownership,
    ))
}

pub(super) async fn file_type(
    source: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<gio::FileType, glib::Error> {
    let info = await_cancellable(source, cancellable, |source, cancellable, result| {
        source.query_info_async(
            "standard::type",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?;
    Ok(info.file_type())
}

async fn copy_remote_file(
    source: gio::File,
    target: gio::File,
    copy: NewCopy,
) -> Result<gio::File, glib::Error> {
    let NewCopy {
        taken,
        cancellable,
        progress,
        names,
        left,
    } = copy;
    let left = left.unwrap_or_default();
    copy_new_remote_file_with(
        source,
        target,
        taken,
        cancellable,
        Rc::new(move |source, stage, cancellable| {
            let mut copy = GioCopy {
                into: CopyInto::New,
                cancellable,
                record: CopyRecord::Nothing,
                placing: None,
                progress: progress.clone(),
                names: GioNames::new(names.clone(), left.clone()),
                replacing: None,
            };
            Box::pin(async move {
                // Only where it matters: a cancelled SFTP upload over an existing file leaves
                // GVfs's own `.giosave` file behind.
                if is_private(&source, &copy.cancellable).await? {
                    reserve_private(&stage, &copy.cancellable).await?;
                    copy.into = CopyInto::Existing;
                }
                copy_tree(source, stage, copy).await
            })
        }),
        gio_rename(),
    )
    .await
}

/// Renames on one server, never copying and never onto an existing item.
pub(super) fn gio_rename() -> RemoteFileStageCommit {
    Rc::new(|from, to, cancellable| {
        Box::pin(async move {
            await_cancellable(&from, &cancellable, move |from, cancellable, result| {
                from.move_async(
                    &to,
                    gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE
                        | gio::FileCopyFlags::NOFOLLOW_SYMLINKS,
                    glib::Priority::DEFAULT,
                    Some(cancellable),
                    None,
                    move |output| result.resolve(output),
                );
            })
            .await
        })
    })
}

async fn copy_new_tree(
    source: gio::File,
    target: gio::File,
    is_directory: bool,
    copy: NewCopy,
) -> Result<(gio::File, Option<copy_engine::Ownership>), glib::Error> {
    let left_out = copy.left.clone().unwrap_or_default();
    let numbers = copy.taken.numbers();
    let copied = first_free_target(
        &target,
        (copy.taken, is_directory),
        &copy.cancellable,
        |target| {
            let tree = GioCopy {
                into: CopyInto::New,
                cancellable: copy.cancellable.clone(),
                record: CopyRecord::Nothing,
                placing: None,
                progress: copy.progress.clone(),
                names: GioNames::new(copy.names.clone(), left_out.clone()),
                replacing: None,
            };
            copy_new_root(source.clone(), target, tree, numbers)
        },
    )
    .await?;
    if copy.left.is_none() {
        left_out.report(copy.progress.as_deref());
    }
    Ok((copied.0, None))
}

async fn copy_new_root(
    source: gio::File,
    target: gio::File,
    mut tree: GioCopy,
    numbers: bool,
) -> Result<(), glib::Error> {
    let created_root = Rc::new(CreatedCopyRoot::new());
    tree.record = CopyRecord::Root(created_root.clone());
    let Err(error) = copy_tree(source, target.clone(), tree).await else {
        return Ok(());
    };
    if !created_root.was_created.get() {
        return Err(error);
    }
    if was_cancelled(&error) {
        let cleanup_result = permanently_delete_maybe_local_if_unchanged(
            target,
            true,
            created_root.identity.get(),
            gio::Cancellable::new(),
        )
        .await;
        return Err(copy_failure_after_cleanup(error, cleanup_result));
    }
    // Taken inside a folder this copy made, where no other
    // name for the folder helps.
    if numbers && error.matches(gio::IOErrorEnum::Exists) {
        return Err(io_error(crate::services::gio_error_message(&error)));
    }
    Err(error)
}
