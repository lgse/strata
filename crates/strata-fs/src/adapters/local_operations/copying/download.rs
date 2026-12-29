// SPDX-License-Identifier: MIT
//! Files read from a server, whose connection may end before they do.

use super::super::{
    moving::native_path, native_fs::open_local_parent_directory, progress::FileProgressReporter,
    replacement::split_local_path,
};
use super::*;

/// Copies one file and checks that all of the `listed` bytes arrived: GVfs ends a WebDAV
/// download that lost its connection as if the file were complete.
pub(super) async fn copy_whole_file(
    (source, target): (gio::File, gio::File),
    flags: gio::FileCopyFlags,
    cancellable: gio::Cancellable,
    reporter: Option<FileProgressReporter>,
    listed: Option<u64>,
) -> Result<(), glib::Error> {
    copy_file_with_progress(source, target.clone(), flags, cancellable.clone(), reporter).await?;
    let Some(listed) = listed else {
        return Ok(());
    };
    let arrived = await_cancellable(&target, &cancellable, |target, cancellable, result| {
        target.query_info_async(
            gio::FILE_ATTRIBUTE_STANDARD_SIZE,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?;
    if arrived.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        && (arrived.size().max(0) as u64) < listed
    {
        return Err(glib::Error::new(
            gio::IOErrorEnum::BrokenPipe,
            &crate::i18n::tr("The connection was interrupted"),
        ));
    }
    Ok(())
}

/// Copies to a hidden name beside a local `target`, which gets its name once it is whole.
pub(in crate::adapters::local_operations) async fn download_file(
    (source, target): (gio::File, gio::File),
    cancellable: gio::Cancellable,
    reporter: Option<FileProgressReporter>,
    listed: Option<u64>,
) -> Result<(), glib::Error> {
    let target_path = native_path(&target)
        .ok_or_else(|| translated_io_error("Invalid local filesystem target"))?;
    let (parent, name) = split_local_path(&target_path)?;
    let stage_name = HiddenName::Copy.fresh();
    let stage = gio::File::for_path(parent.join(&stage_name));
    let (free_in, free_name) = (parent.clone(), name.clone());
    run_blocking(move || refuse_taken(&free_in, &free_name)).await?;
    let copied = copy_whole_file(
        (source, stage.clone()),
        CopyInto::New.file_flags() | gio::FileCopyFlags::NOFOLLOW_SYMLINKS,
        cancellable.clone(),
        reporter,
        listed,
    )
    .await
    .and_then(|()| cancellable.set_error_if_cancelled());
    let placed = match copied {
        Ok(()) => run_blocking(move || place_download(&parent, &stage_name, &name)).await,
        Err(error) => Err(error),
    };
    match placed {
        Ok(()) => Ok(()),
        Err(error) => {
            let cleanup = discard_incomplete_copy(stage, false).await;
            Err(copy_failure_after_cleanup(error, cleanup))
        }
    }
}

/// Fails before the download where its name is already in use.
fn refuse_taken(parent: &Path, name: &OsStr) -> Result<(), glib::Error> {
    let parent = open_local_parent_directory(parent).map_err(io_error)?;
    match fs().stat(Entry::new(&parent, name), false) {
        Ok(_) => Err(placement_error(PlaceError::Exists)),
        Err(_) => Ok(()),
    }
}

fn place_download(parent: &Path, stage: &OsStr, name: &OsStr) -> Result<(), glib::Error> {
    let parent = open_local_parent_directory(parent).map_err(io_error)?;
    let from = Entry::new(&parent, stage);
    let staged = fs()
        .stat(from, false)
        .map_err(|error| placement_error(PlaceError::Io(error)))?;
    placement::place_staged(fs(), from, Entry::new(&parent, name), staged.identity)
        .map(drop)
        .map_err(placement_error)
}
