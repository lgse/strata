// SPDX-License-Identifier: MIT

//! Bounded GIO Trash deletion, independent of browser widgets.

use std::{
    future::Future,
    path::{Path, PathBuf},
};

use gio::prelude::*;

use super::{ActiveOperation, MountTable, gio_close, mount_watch};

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
    ) {
        let Err(error) = result else {
            self.deleted += 1;
            return;
        };
        if already_removed(file, &error).await {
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
async fn already_removed(file: &gio::File, error: &glib::Error) -> bool {
    if error.matches(gio::IOErrorEnum::NotFound) {
        return true;
    }
    if error.matches(gio::IOErrorEnum::Cancelled) {
        return false;
    }
    file.query_info_future(
        "standard::type",
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        glib::Priority::DEFAULT,
    )
    .await
    .is_err_and(|probe| probe.matches(gio::IOErrorEnum::NotFound))
}

/// Deletes one batch at a time, independently of any prior measurement's budget or truncation.
pub async fn empty_trash(
    root: &gio::File,
    cancellable: &gio::Cancellable,
    on_progress: impl FnMut(usize),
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

async fn cancellable_op<T>(
    cancellable: &gio::Cancellable,
    op: impl Future<Output = Result<T, glib::Error>>,
) -> Result<T, glib::Error> {
    cancellable.set_error_if_cancelled()?;
    let output = futures_lite::future::or(async { Some(op.await) }, async {
        cancellable.future().await;
        None
    })
    .await;
    match output {
        Some(result) => {
            cancellable.set_error_if_cancelled()?;
            result
        }
        None => Err(glib::Error::new(
            gio::IOErrorEnum::Cancelled,
            "Operation was cancelled",
        )),
    }
}

async fn empty_releasing(
    root: &gio::File,
    roots: Vec<PathBuf>,
    cancellable: &gio::Cancellable,
    mut on_progress: impl FnMut(usize),
) -> Result<EmptyTrashOutcome, glib::Error> {
    cancellable.set_error_if_cancelled()?;
    let operation = ActiveOperation::begin([]);
    operation.release_lexically(roots, cancellable).await;
    cancellable.set_error_if_cancelled()?;
    let enumerator = cancellable_op(
        cancellable,
        gio_close::enumerate_children(
            root,
            "standard::name,standard::display-name",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            Some(cancellable),
        ),
    )
    .await?;
    let mut outcome = EmptyTrashOutcome {
        deleted: 0,
        failed: 0,
        errors: Vec::new(),
    };
    loop {
        let children = cancellable_op(
            cancellable,
            enumerator.next_files_future(64, glib::Priority::DEFAULT),
        )
        .await?;
        if children.is_empty() {
            break;
        }
        for info in children {
            cancellable.set_error_if_cancelled()?;
            let file = root.child(info.name());
            let result =
                cancellable_op(cancellable, file.delete_future(glib::Priority::DEFAULT)).await;
            if let Err(error) = &result
                && cancellable.is_cancelled()
            {
                return Err(error.clone());
            }
            outcome.record_deletion(&file, &info, result).await;
        }
        on_progress(outcome.deleted + outcome.failed);
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
