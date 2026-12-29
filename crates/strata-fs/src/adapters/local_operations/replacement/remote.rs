// SPDX-License-Identifier: MIT
//! Replacing an item only GIO can reach, by renames beside it.

use super::super::{
    Moved, Moving, RemoteFileStageCommit, discard_incomplete_copy, file_type, move_owing,
    names::Taken, permanently_delete, remote_copy, transfer_source_name,
};
use super::*;

/// GVfs overwrites by deleting first, so an original is set aside instead: `admin://` alone
/// replaces files in place.
pub(in crate::adapters::local_operations) fn sets_aside_remotely(target: &gio::File) -> bool {
    !target.is_native() && !target.has_uri_scheme(crate::model::ADMIN_SCHEME)
}

pub(in crate::adapters::local_operations) struct RemoteReplace<'a> {
    pub(in crate::adapters::local_operations) source: gio::File,
    pub(in crate::adapters::local_operations) target: gio::File,
    pub(in crate::adapters::local_operations) replacing: Replacing<'a>,
    pub(in crate::adapters::local_operations) renames_source: bool,
    pub(in crate::adapters::local_operations) rename: RemoteFileStageCommit,
}

/// The replacement, complete beside the item it replaces.
struct Staged {
    file: gio::File,
    /// Whether it is the source itself, which a failure must put back.
    is_source: bool,
    owed: Owed,
}

impl RemoteReplace<'_> {
    pub(in crate::adapters::local_operations) async fn run(self) -> Result<Owed, glib::Error> {
        let cancellable = self.replacing.cancellable;
        cancellable.set_error_if_cancelled()?;
        let directory = is_directory(&self.source, cancellable).await?;
        if directory != is_directory(&self.target, cancellable).await? {
            return Err(file_meets_folder());
        }
        if self.source.equal(&self.target) {
            return Ok(Owed::default());
        }
        if self.source.has_prefix(&self.target) || self.target.has_prefix(&self.source) {
            return Err(placement_error(PlaceError::IntoItself));
        }
        let staged = self.stage(directory).await?;
        if let Err(error) = cancellable.set_error_if_cancelled() {
            return Err(self.abandon(staged, directory, error).await);
        }
        let placed = place_over(
            (staged.file.clone(), self.target.clone(), directory),
            &self.rename,
            self.replacing.copying.progress.as_deref(),
        )
        .await;
        if let Err(error) = placed {
            return Err(self.abandon(staged, directory, error).await);
        }
        (self.replacing.on_replaced)(ReplacedOriginal::Deleted, None);
        Ok(staged.owed)
    }

    async fn stage(&self, directory: bool) -> Result<Staged, glib::Error> {
        if let Some(file) = self.rename_source_beside().await? {
            return Ok(Staged {
                file,
                is_source: true,
                owed: Owed::default(),
            });
        }
        let stage = beside(&self.target, HiddenName::Copy)?;
        match self.copy_to(stage.clone()).await {
            Ok(owed) => Ok(Staged {
                file: stage,
                is_source: false,
                owed,
            }),
            Err(error) => Err(discard(stage, directory, error).await),
        }
    }

    /// `None` where the source has to be copied: another server, or no rename there.
    async fn rename_source_beside(&self) -> Result<Option<gio::File>, glib::Error> {
        if !self.renames_source {
            return Ok(None);
        }
        let stage = beside(&self.target, HiddenName::Rename)?;
        // Not cancellable: GVfs answers a cancelled rename at once, and the server may still do it.
        let uncancelled = gio::Cancellable::new();
        match (self.rename)(self.source.clone(), stage.clone(), uncancelled).await {
            Ok(()) => Ok(Some(stage)),
            Err(error) if needs_copy(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn copy_to(&self, stage: gio::File) -> Result<Owed, glib::Error> {
        fetch((self.source.clone(), stage, &self.target), &self.replacing).await
    }

    async fn abandon(&self, staged: Staged, directory: bool, error: glib::Error) -> glib::Error {
        if !staged.is_source {
            return discard(staged.file, directory, error).await;
        }
        let back = (self.rename)(
            staged.file.clone(),
            self.source.clone(),
            gio::Cancellable::new(),
        );
        match back.await {
            Ok(()) => error,
            Err(_) => kept_as(&self.source, &staged.file, &error),
        }
    }
}

pub(in crate::adapters::local_operations) fn file_meets_folder() -> glib::Error {
    glib::Error::new(
        gio::IOErrorEnum::NotSupported,
        &crate::i18n::tr("A file and a folder cannot safely replace one another"),
    )
}

/// Copies `source` to `stage`, on its way to `target`; what a move still owes deletes the source.
async fn fetch(
    (source, stage, target): (gio::File, gio::File, &gio::File),
    replacing: &Replacing<'_>,
) -> Result<Owed, glib::Error> {
    let cancellable = replacing.cancellable.clone();
    let copying = replacing.copying.clone();
    if !replacing.move_source {
        let left = LeftOut::default();
        let staged = stage.clone();
        remote_copy(copying.clone())(source, stage, Taken::Fail, cancellable, left.clone()).await?;
        left.moved(&staged, target)
            .report(copying.progress.as_deref());
        return Ok(Owed::default());
    }
    let moving = Moving {
        // GIO's own fallback deletes the source before the original is safely replaced.
        attempt_move: Rc::new(|_, _, _, _| Box::pin(async { Ok(Moved::Copy) })),
        ..Moving::new(Taken::Fail, cancellable.clone(), copying)
    };
    let moved = move_owing(source.clone(), stage.clone(), moving).await?;
    let folders = source.parent().zip(stage.parent());
    if let Some((from, _)) = folders.filter(|(from, to)| !source.is_native() && !from.equal(to)) {
        refuse_shared_folder(&from, &stage, &cancellable).await?;
    }
    Ok(moved.owed)
}

/// Refuses to move the contents of `source` into the same folder under another address.
pub(in crate::adapters::local_operations) async fn refuse_merge_into_itself(
    source: &gio::File,
    target: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let probe = target.child(HiddenName::Probe.fresh());
    let checked = match make_copy_folder(&probe, cancellable, &None).await {
        Ok(()) => refuse_shared_folder(source, &probe, cancellable).await,
        Err(error) => Err(error),
    };
    let removed = discard_incomplete_copy(probe, false).await;
    checked.and(removed)
}

/// Fails where `folder` shows `made`, which was made under another address. A link or a second
/// name of the server leads to one folder then, and a move would end by deleting its own result.
async fn refuse_shared_folder(
    folder: &gio::File,
    made: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let name = made.basename().unwrap_or_default();
    match file_type(&folder.child(name), cancellable).await {
        Ok(_) => Err(translated_io_error("Can\u{2019}t move an item onto itself")),
        Err(error) if error.matches(gio::IOErrorEnum::NotFound) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Replaces a local item with one only GIO can read, downloaded beside it first.
pub(in crate::adapters::local_operations) async fn replace_with_download(
    source: gio::File,
    target_path: PathBuf,
    replacing: Replacing<'_>,
) -> Result<Owed, glib::Error> {
    let cancellable = replacing.cancellable;
    let directory = is_directory(&source, cancellable).await?;
    let target = gio::File::for_path(&target_path);
    let stage = beside(&target, HiddenName::Copy)?;
    let fetched = match fetch((source, stage.clone(), &target), &replacing).await {
        Ok(owed) => owed,
        Err(error) => return Err(discard(stage, directory, error).await),
    };
    let moves = replacing.move_source;
    let source_path = stage
        .path()
        .ok_or_else(|| translated_io_error("Invalid local filesystem target"))?;
    let local = LocalReplace {
        source: stage.clone(),
        source_path,
        target_path,
        move_source: moves,
        cancellable,
        copying: Copying {
            progress: replacing.copying.progress.clone().filter(|_| moves),
            unread: None,
            ..replacing.copying
        },
        on_replaced: replacing.on_replaced,
    };
    match local.run().await {
        Ok(mut owed) => {
            if !moves {
                permanently_delete(stage, directory, gio::Cancellable::new()).await?;
            }
            owed.absorb(fetched);
            Ok(owed)
        }
        Err(error) => Err(discard(stage, directory, error).await),
    }
}

/// Puts the finished `stage` at `target`, whose original returns if that fails.
pub(in crate::adapters::local_operations) async fn place_over(
    (stage, target, directory): (gio::File, gio::File, bool),
    rename: &RemoteFileStageCommit,
    progress: Option<&TransferProgressTracker>,
) -> Result<(), glib::Error> {
    let aside = beside(&target, HiddenName::Replaced)?;
    // Not cancellable: stopping between the renames would leave the name empty.
    let uncancelled = gio::Cancellable::new;
    if let Err(error) = rename(target.clone(), aside.clone(), uncancelled()).await {
        return Err(if needs_copy(&error) {
            io_error(cannot_replace_safely(&shown(&target)))
        } else {
            error
        });
    }
    if let Err(error) = rename(stage, target.clone(), uncancelled()).await {
        return Err(
            match rename(aside.clone(), target.clone(), uncancelled()).await {
                Ok(()) => error,
                Err(_) => kept_as(&target, &aside, &error),
            },
        );
    }
    let removed = permanently_delete(aside.clone(), directory, uncancelled()).await;
    if let (Err(error), Some(progress), Some(location)) =
        (removed, progress, location_for_file(&aside))
    {
        progress.report(TransferReport {
            kept: vec![KeptItem {
                location,
                cause: KeptCause::OriginalNotRemoved(crate::services::gio_error_detail(&error)),
            }],
            ..TransferReport::default()
        });
    }
    Ok(())
}

pub(in crate::adapters::local_operations) fn beside(
    target: &gio::File,
    name: HiddenName,
) -> Result<gio::File, glib::Error> {
    target
        .parent()
        .map(|parent| parent.child(name.fresh()))
        .ok_or_else(|| translated_io_error("The destination has no parent directory"))
}

pub(in crate::adapters::local_operations) async fn discard(
    stage: gio::File,
    directory: bool,
    error: glib::Error,
) -> glib::Error {
    let cleanup = discard_incomplete_copy(stage, directory).await;
    copy_failure_after_cleanup(error, cleanup)
}

/// Whether the server left a rename to be done as a copy.
pub(in crate::adapters::local_operations) fn needs_copy(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::NotSupported) || error.matches(gio::IOErrorEnum::WouldRecurse)
}

fn shown(file: &gio::File) -> String {
    transfer_source_name(file)
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn kept_as(original: &gio::File, kept: &gio::File, error: &glib::Error) -> glib::Error {
    io_error(original_kept_aside(
        &shown(original),
        kept.basename().unwrap_or_default().as_os_str(),
        &crate::services::gio_error_detail(error),
    ))
}

async fn is_directory(
    file: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<bool, glib::Error> {
    file_type(file, cancellable)
        .await
        .map(|kind| kind == gio::FileType::Directory)
}
