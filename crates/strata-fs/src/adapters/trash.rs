// SPDX-License-Identifier: MIT

//! Bounded GIO Trash deletion, independent of browser widgets.

use std::path::{Path, PathBuf};

use gio::prelude::*;

use super::{ActiveOperation, MountTable, gio_close, mount_watch};

const ITEM_ATTRIBUTES: &str = "standard::name,standard::display-name,id::file,trash::deletion-date";
/// Items listed at once, and deleted between two progress reports.
const BATCH: usize = 64;

pub struct EmptyTrashOutcome {
    pub(crate) deleted: usize,
    pub failed: usize,
    /// Capped at 8 messages regardless of `failed`.
    pub errors: Vec<String>,
}

impl EmptyTrashOutcome {
    async fn record_deletion(
        &mut self,
        file: &gio::File,
        info: &gio::FileInfo,
        result: Result<(), glib::Error>,
        cancellable: &gio::Cancellable,
    ) {
        let Err(error) = result else {
            self.deleted += 1;
            return;
        };
        if already_removed(file, &error, cancellable).await {
            self.deleted += 1;
            return;
        }
        self.failed += 1;
        if self.errors.len() < 8 {
            self.errors
                .push(format!("{}: {error}", info.display_name()));
        }
    }
}

/// gvfs reports a generic failure when its expunge rename fails after the item is already gone (#1854).
pub(super) async fn already_removed(
    file: &gio::File,
    error: &glib::Error,
    cancellable: &gio::Cancellable,
) -> bool {
    if error.matches(gio::IOErrorEnum::NotFound) {
        return true;
    }
    if error.matches(gio::IOErrorEnum::Cancelled) || cancellable.is_cancelled() {
        return false;
    }
    let cancellable = cancellable.clone();
    gio::GioFuture::new(file, move |file, _, result| {
        file.query_info_async(
            "standard::type",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(&cancellable),
            move |output| result.resolve(output),
        );
    })
    .await
    .is_err_and(|probe| probe.matches(gio::IOErrorEnum::NotFound))
}

/// Deletes what the Trash holds now, reporting how many of how many are done. Items trashed
/// while this runs were never confirmed for deletion, so they stay.
pub async fn empty_trash(
    root: &gio::File,
    cancellable: &gio::Cancellable,
    on_progress: impl FnMut(usize, usize),
) -> Result<EmptyTrashOutcome, glib::Error> {
    let roots = trash_file_roots(
        &glib::user_data_dir().join("Trash"),
        &mount_watch::latest(),
        rustix::process::getuid().as_raw(),
    );
    empty_releasing(root, roots, cancellable, on_progress).await
}

fn trash_file_roots(home_trash: &Path, mounts: &MountTable, uid: u32) -> Vec<PathBuf> {
    let mut roots = vec![home_trash.join("files")];
    for mount in mounts.non_virtual_mounts() {
        roots.push(mount.join(format!(".Trash-{uid}")).join("files"));
        roots.push(mount.join(".Trash").join(uid.to_string()).join("files"));
    }
    roots
}

fn normalize_cancelled<T>(
    cancellable: &gio::Cancellable,
    result: Result<T, glib::Error>,
) -> Result<T, glib::Error> {
    cancellable.set_error_if_cancelled()?;
    result
}

async fn next_children(
    enumerator: &gio::FileEnumerator,
    cancellable: &gio::Cancellable,
) -> Result<Vec<gio::FileInfo>, glib::Error> {
    cancellable.set_error_if_cancelled()?;
    let cancellable = cancellable.clone();
    gio::GioFuture::new(enumerator, move |enumerator, _, result| {
        enumerator.next_files_async(
            BATCH as i32,
            glib::Priority::DEFAULT,
            Some(&cancellable),
            move |output| result.resolve(output),
        );
    })
    .await
}

async fn list_items(
    root: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<Vec<gio::FileInfo>, glib::Error> {
    let enumerator = normalize_cancelled(
        cancellable,
        gio_close::enumerate_children(
            root,
            ITEM_ATTRIBUTES,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            Some(cancellable),
        )
        .await,
    )?;
    let mut items = Vec::new();
    loop {
        let batch =
            normalize_cancelled(cancellable, next_children(&enumerator, cancellable).await)?;
        if batch.is_empty() {
            return Ok(items);
        }
        items.extend(batch);
    }
}

/// Whether another item has taken the listed one's name since: a file restored and trashed
/// again keeps its name and inode, but not its deletion date.
async fn replaced(
    file: &gio::File,
    listed: &gio::FileInfo,
    cancellable: &gio::Cancellable,
) -> bool {
    let cancellable = cancellable.clone();
    let now = gio::GioFuture::new(file, move |file, _, result| {
        file.query_info_async(
            ITEM_ATTRIBUTES,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(&cancellable),
            move |output| result.resolve(output),
        );
    })
    .await;
    now.is_ok_and(|now| {
        ["id::file", "trash::deletion-date"]
            .iter()
            .any(|key| now.attribute_as_string(key) != listed.attribute_as_string(key))
    })
}

async fn delete_file(file: &gio::File, cancellable: &gio::Cancellable) -> Result<(), glib::Error> {
    cancellable.set_error_if_cancelled()?;
    let cancellable = cancellable.clone();
    gio::GioFuture::new(file, move |file, _, result| {
        file.delete_async(glib::Priority::DEFAULT, Some(&cancellable), move |output| {
            result.resolve(output)
        });
    })
    .await
}

async fn empty_releasing(
    root: &gio::File,
    roots: Vec<PathBuf>,
    cancellable: &gio::Cancellable,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<EmptyTrashOutcome, glib::Error> {
    cancellable.set_error_if_cancelled()?;
    // Before waiting for previews to let go, which can take a while.
    let items = list_items(root, cancellable).await?;
    let operation = ActiveOperation::begin([]);
    operation.release_lexically(roots, cancellable).await;
    cancellable.set_error_if_cancelled()?;
    let mut outcome = EmptyTrashOutcome {
        deleted: 0,
        failed: 0,
        errors: Vec::new(),
    };
    let total = items.len();
    for (index, info) in items.iter().enumerate() {
        let file = root.child(info.name());
        if !replaced(&file, info, cancellable).await {
            let result = delete_file(&file, cancellable).await;
            cancellable.set_error_if_cancelled()?;
            if let Err(error) = &result
                && error.matches(gio::IOErrorEnum::Cancelled)
            {
                return Err(error.clone());
            }
            outcome
                .record_deletion(&file, info, result, cancellable)
                .await;
        }
        cancellable.set_error_if_cancelled()?;
        let done = index + 1;
        if done.is_multiple_of(BATCH) || done == total {
            on_progress(done, total);
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
