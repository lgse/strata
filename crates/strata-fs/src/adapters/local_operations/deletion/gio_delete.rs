// SPDX-License-Identifier: MIT

use std::{future::Future, pin::Pin};

use gio::prelude::*;

use super::super::{
    await_cancellable, leftovers::Deadline, moving::validate_transfer_source, next_children,
    progress::TransferProgressTracker,
};
use crate::adapters::{gio_close, trash_support::TrashError};

pub(in crate::adapters::local_operations) fn permanently_delete(
    file: gio::File,
    directory: bool,
    cancellable: gio::Cancellable,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    Box::pin(async move {
        DeleteTree::new(&cancellable)
            .delete(&file, directory, &[])
            .await
            .map_err(|error| error.error)
    })
}

pub(in crate::adapters::local_operations) async fn permanently_delete_counted(
    file: gio::File,
    directory: bool,
    cancellable: gio::Cancellable,
    deadline: Deadline,
) -> Result<(), TrashError> {
    let mut tree = DeleteTree::new(&cancellable);
    tree.deadline = Some(&deadline);
    tree.delete(&file, directory, &[]).await
}

pub(in crate::adapters::local_operations) async fn delete_gio_move_source(
    root: &gio::File,
    kept: &[gio::File],
    progress: Option<&TransferProgressTracker>,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let mut tree = DeleteTree::new(cancellable);
    tree.source = progress.map(|progress| (root, progress));
    // A guarded cross-backend move can fall back to copying a single
    // file or symlink. Only enumerate roots staged as directories.
    let directory = match progress.and_then(|p| p.expected.as_ref()) {
        Some(expected) => {
            crate::adapters::location_for_file(root)
                .and_then(|location| expected.get(&location))
                .ok_or_else(super::super::probes::source_error)?
                .folder
        }
        None => true,
    };
    tree.delete(root, directory, kept)
        .await
        .map_err(|error| error.error)
}

#[cfg(test)]
pub(in crate::adapters::local_operations) async fn permanently_delete_keeping(
    file: gio::File,
    kept: std::rc::Rc<Vec<gio::File>>,
    cancellable: gio::Cancellable,
) -> Result<(), glib::Error> {
    delete_gio_move_source(&file, &kept, None, &cancellable).await
}

struct DeleteTree<'a> {
    cancellable: &'a gio::Cancellable,
    deadline: Option<&'a Deadline>,
    source: Option<(&'a gio::File, &'a TransferProgressTracker)>,
}

impl<'a> DeleteTree<'a> {
    fn new(cancellable: &'a gio::Cancellable) -> Self {
        Self {
            cancellable,
            deadline: None,
            source: None,
        }
    }

    async fn delete(
        &self,
        file: &gio::File,
        directory: bool,
        kept: &[gio::File],
    ) -> Result<(), TrashError> {
        if kept.iter().any(|link| link.equal(file)) {
            return Ok(());
        }
        if directory {
            let preserve = kept.iter().any(|link| link.has_prefix(file));
            self.delete_children(file, if preserve { kept } else { &[] })
                .await?;
            if preserve {
                return Ok(());
            }
        }
        self.delete_file(file)
            .await
            .map_err(TrashError::permanent)?;
        if let Some(deadline) = self.deadline {
            deadline.note_removed();
        }
        Ok(())
    }

    async fn delete_file(&self, file: &gio::File) -> Result<(), glib::Error> {
        // GIO resolves every child by path, even when an enumerator is still open
        // on the original directory. Check the selected root for every unlink.
        if let Some((root, progress)) = self.source {
            validate_transfer_source(Some(progress), root, self.cancellable).await?;
        }
        await_cancellable(file, self.cancellable, |file, cancellable, result| {
            file.delete_async(glib::Priority::DEFAULT, Some(cancellable), move |output| {
                result.resolve(output)
            });
        })
        .await
    }

    async fn delete_children(
        &self,
        file: &gio::File,
        kept: &[gio::File],
    ) -> Result<(), TrashError> {
        let enumerator = gio_close::enumerate_children(
            file,
            "standard::name,standard::type",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            Some(self.cancellable),
        )
        .await
        .map_err(TrashError::permanent)?;
        loop {
            let children = next_children(&enumerator, self.cancellable)
                .await
                .map_err(TrashError::permanent)?;
            if children.is_empty() {
                return Ok(());
            }
            for child in children {
                let name = child.name();
                Box::pin(self.delete(
                    &file.child(&name),
                    child.file_type() == gio::FileType::Directory,
                    kept,
                ))
                .await
                .map_err(|error| error.below(name))?;
            }
        }
    }
}
