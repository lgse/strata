// SPDX-License-Identifier: MIT

use std::os::fd::OwnedFd;

use super::super::{
    fs_ops::OffMain,
    native_fs::LocalFileIdentity,
    progress::FileProgressReporter,
    replacement::{StageContent, StagedSibling, discard_incomplete_staged},
};
use super::*;

/// How a GIO copy of a tree writes each item.
#[derive(Clone)]
pub(in crate::adapters::local_operations) struct GioCopy {
    pub(in crate::adapters::local_operations) into: CopyInto,
    pub(in crate::adapters::local_operations) cancellable: gio::Cancellable,
    pub(in crate::adapters::local_operations) record: CopyRecord,
    pub(in crate::adapters::local_operations) placing: Option<Arc<copy_engine::Placing>>,
    pub(in crate::adapters::local_operations) progress: Option<Rc<TransferProgressTracker>>,
    pub(in crate::adapters::local_operations) names: GioNames,
}

pub(in crate::adapters::local_operations) fn copy_tree(
    source: gio::File,
    target: gio::File,
    copy: GioCopy,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    let source = CopySource {
        root: source.clone(),
        file: source,
    };
    Box::pin(copy_entry(source, target, copy))
}

/// GIO opens each child by path. The selected root can change while the
/// destination creates a stage or accepts an earlier child.
struct CopySource {
    file: gio::File,
    root: gio::File,
}

impl CopySource {
    async fn validate(&self, copy: &GioCopy) -> Result<(), glib::Error> {
        copy.cancellable.set_error_if_cancelled()?;
        validate_transfer_source(copy.progress.as_deref(), &self.root, &copy.cancellable).await
    }

    async fn copy_to(
        self,
        target: gio::File,
        flags: gio::FileCopyFlags,
        copy: &GioCopy,
        reporter: Option<FileProgressReporter>,
    ) -> Result<(), glib::Error> {
        self.validate(copy).await?;
        copy_file_with_progress(self.file, target, flags, copy.cancellable.clone(), reporter).await
    }
}

async fn copy_entry(
    source: CopySource,
    target: gio::File,
    copy: GioCopy,
) -> Result<(), glib::Error> {
    let info = await_cancellable(
        &source.file,
        &copy.cancellable,
        |source, cancellable, result| {
            source.query_info_async(
                "standard::type,standard::size,unix::device",
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
                Some(cancellable),
                move |output| result.resolve(output),
            );
        },
    )
    .await?;
    if info.file_type() == gio::FileType::Directory {
        copy_folder(&source, &target, &info, copy).await
    } else {
        copy_file(source, target, &info, copy).await
    }
}

async fn copy_folder(
    source: &CopySource,
    target: &gio::File,
    info: &gio::FileInfo,
    copy: GioCopy,
) -> Result<(), glib::Error> {
    let existing = copy.into.existing_folder(target, &copy.cancellable).await;
    if existing.is_none() {
        source.validate(&copy).await?;
        let created_root = match &copy.record {
            CopyRecord::Root(root) => Some(root.clone()),
            CopyRecord::Nothing => None,
        };
        make_copy_folder(target, &copy.cancellable, &created_root).await?;
    }
    let source_folder = (&source.file, device(&source.file, info));
    let folder = copy
        .names
        .of(source_folder, target, existing, &copy.cancellable)
        .await?;
    source.validate(&copy).await?;
    let record = match copy.record {
        CopyRecord::Root(_) => CopyRecord::Nothing,
        record => record,
    };
    let placing = copy.placing.filter(|_| existing.is_some());
    let enumerator = gio_close::enumerate_children(
        &source.file,
        "standard::name,standard::type",
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        Some(&copy.cancellable),
    )
    .await?;
    let mut children = FolderCopy {
        source,
        target,
        links: folder.names.links,
        copy: GioCopy {
            record,
            placing,
            names: copy.names.within(folder),
            ..copy
        },
        renamed: Vec::new(),
    };
    let mut listed = NamedChildren::new(&enumerator, folder.names);
    let copied = children.copy_all(&mut listed).await;
    if let Some(progress) = &children.copy.progress {
        progress.report(TransferReport {
            renamed: children.renamed,
            ..TransferReport::default()
        });
    }
    copied
}

/// Copies the children of one folder, noting those saved under another name.
struct FolderCopy<'a> {
    source: &'a CopySource,
    target: &'a gio::File,
    links: bool,
    copy: GioCopy,
    renamed: Vec<RenamedItem>,
}

impl FolderCopy<'_> {
    async fn copy_all(&mut self, listed: &mut NamedChildren<'_>) -> Result<(), glib::Error> {
        loop {
            let children = listed.next(&self.copy.cancellable).await?;
            if children.is_empty() {
                return Ok(());
            }
            for (name, kind, planned) in children {
                self.copy_child(&name, kind, &planned).await?;
            }
        }
    }

    fn leaves_links_out(&self) -> bool {
        !self.links || self.copy.names.left.refused.get()
    }

    async fn copy_child(
        &mut self,
        name: &OsStr,
        kind: gio::FileType,
        planned: &Planned,
    ) -> Result<(), glib::Error> {
        let (source, target) = (&self.source.file, self.target);
        let link = kind == gio::FileType::SymbolicLink;
        if link && self.leaves_links_out() {
            self.copy
                .names
                .left
                .add(source.child(name), target.child(name));
            return Ok(());
        }
        let copied = Box::pin(copy_entry(
            CopySource {
                file: source.child(name),
                root: self.source.root.clone(),
            },
            target.child(&planned.target),
            self.copy.clone(),
        ))
        .await;
        if link && copied.as_ref().is_err_and(|error| unheld(error).is_some()) {
            self.copy.names.left.refused.set(true);
            self.copy
                .names
                .left
                .add(source.child(name), target.child(name));
            return Ok(());
        }
        self.note_renamed(name, planned, copied.is_ok()).await;
        copied
    }

    async fn note_renamed(&mut self, name: &OsStr, planned: &Planned, copied: bool) {
        let saved_as = self.target.child(&planned.target);
        let Some(cause) = planned.cause else {
            return;
        };
        if !copied && !query_exists(&saved_as, &self.copy.cancellable).await {
            return;
        }
        self.renamed
            .extend(renamed_item(&self.target.child(name), &saved_as, cause));
    }
}

async fn copy_file(
    source: CopySource,
    target: gio::File,
    info: &gio::FileInfo,
    copy: GioCopy,
) -> Result<(), glib::Error> {
    let source_size = info
        .has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        .then(|| info.size().max(0) as u64);
    let flags = copy.into.file_flags() | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
    let track_bytes = source_size.is_none_or(|size| size >= BYTE_PROGRESS_MIN_FILE_SIZE);
    let file_progress = copy.progress.as_ref().map(|progress| {
        progress.begin_file(
            transfer_source_name(&source.file)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            track_bytes,
        )
    });
    let reporter = file_progress
        .as_ref()
        .and_then(FileTransferProgress::reporter);
    let link = (info.file_type() == gio::FileType::SymbolicLink).then(|| source.file.clone());
    let over_aside = copy
        .placing
        .as_ref()
        .zip(native_path(&target))
        .filter(|(placing, path)| placing.is_aside(path));
    let result = match over_aside {
        Some((placing, target_path)) => {
            let aside = AsideTarget {
                source,
                target_path,
                placing: placing.clone(),
                link,
            };
            copy_file_over_aside(aside, &copy, reporter).await
        }
        None => source
            .copy_to(target, flags, &copy, reporter)
            .await
            .map_err(|error| refused_link(link, error)),
    };
    if result.is_ok()
        && let Some(file_progress) = file_progress
    {
        file_progress.finish(source_size);
    }
    result
}

struct AsideTarget {
    source: CopySource,
    target_path: PathBuf,
    placing: Arc<copy_engine::Placing>,
    link: Option<gio::File>,
}

async fn copy_file_over_aside(
    aside: AsideTarget,
    copy: &GioCopy,
    reporter: Option<FileProgressReporter>,
) -> Result<(), glib::Error> {
    copy.cancellable.set_error_if_cancelled()?;
    let (staged, stage_path, target_name) = create_aside_stage(&aside.target_path).await?;
    let staged = OffMain::new(staged);
    let flags = gio::FileCopyFlags::ALL_METADATA | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
    let copied = aside
        .source
        .copy_to(gio::File::for_path(stage_path), flags, copy, reporter)
        .await
        .map_err(|error| refused_link(aside.link, error))
        .and_then(|()| copy.cancellable.set_error_if_cancelled());
    if let Err(error) = copied {
        let cleanup = discard_incomplete_staged(staged.into_inner()).await;
        return Err(copy_failure_after_cleanup(error, cleanup));
    }
    place_aside_stage(staged, aside.target_path, target_name, aside.placing).await
}

async fn create_aside_stage(
    target_path: &Path,
) -> Result<(StagedSibling, PathBuf, OsString), glib::Error> {
    let (Some(parent_path), Some(target_name)) = (
        target_path.parent().map(Path::to_path_buf),
        target_path.file_name().map(OsStr::to_os_string),
    ) else {
        return Err(translated_io_error("Invalid local filesystem target"));
    };
    run_blocking(move || {
        let parent = Arc::new(open_local_parent_directory(&parent_path).map_err(io_error)?);
        let staged =
            StagedSibling::create(parent, StageContent::Directory).map_err(placement_error)?;
        let stage_path = parent_path.join(&staged.name).join(&target_name);
        Ok((staged, stage_path, target_name))
    })
    .await
}

async fn place_aside_stage(
    staged: OffMain<StagedSibling>,
    target_path: PathBuf,
    target_name: OsString,
    placing: Arc<copy_engine::Placing>,
) -> Result<(), glib::Error> {
    let parent = staged.parent.clone();
    let stage_name = staged.name.clone();
    let stage_identity = staged.identity;
    let step = gio::spawn_blocking(move || {
        place_staged_entry(
            &parent,
            (&stage_name, stage_identity),
            (&target_name, target_path),
            &placing,
        )
    })
    .await;
    let placed = match step {
        Ok(placed) => placed,
        Err(error) => {
            let cleanup = discard_incomplete_staged(staged.into_inner()).await;
            return Err(copy_failure_after_cleanup(
                io_error(blocking_join_message(error)),
                cleanup,
            ));
        }
    };
    match placed {
        Ok(true) => Ok(()),
        Ok(false) => discard_incomplete_staged(staged.into_inner())
            .await
            .map_err(|error| {
                io_error(rust_i18n::t!(
                    "The item was copied, but its staging copy could not be removed: %{error}",
                    error = crate::services::gio_error_detail(&error)
                ))
            }),
        // Either name may hold the copy, so neither is removed.
        Err(PlaceError::Unconfirmed) => Err(placement_error(PlaceError::Unconfirmed)),
        Err(error) => {
            let cleanup = discard_incomplete_staged(staged.into_inner()).await;
            Err(copy_failure_after_cleanup(placement_error(error), cleanup))
        }
    }
}

fn place_staged_entry(
    parent: &OwnedFd,
    (stage_name, stage_identity): (&OsStr, LocalFileIdentity),
    (target_name, target_path): (&OsStr, PathBuf),
    placing: &copy_engine::Placing,
) -> Result<bool, PlaceError> {
    let fs = fs();
    let stage_entry = Entry::new(parent, stage_name);
    let dir = fs.open_dir(stage_entry).map_err(PlaceError::Io)?;
    let dir_stat = fs.stat_fd(dir.as_fd()).map_err(PlaceError::Io)?;
    if !copy_engine::same_stage_identity(fs, parent.as_fd(), stage_identity, &dir_stat) {
        return Err(PlaceError::Changed);
    }
    let from = Entry::new(&dir, target_name);
    let to = Entry::new(parent, target_name);
    let stat = fs.stat(from, false).map_err(PlaceError::Io)?;
    if stat.is_directory() {
        return Err(PlaceError::Changed);
    }
    let identity = stat.identity;
    let ownership = copy_engine::file_ownership(&stat);
    let link = (identity.kind == rustix::fs::FileType::Symlink)
        .then(|| fs.readlink(from).ok())
        .flatten();
    let placed = placement::place_staged(fs, from, to, identity);
    drop(dir);
    let placed = placed?;
    let ownership = match placed {
        placement::Placed::RecreatedSymlink => {
            copy_engine::recreated_link_ownership(fs, to, link.as_deref())
        }
        _ => ownership,
    };
    placing.record_over_aside(target_path, ownership);
    Ok(placement::remove_if_unchanged(
        fs,
        stage_entry,
        dir_stat.identity,
        None,
        rustix::fs::AtFlags::REMOVEDIR,
    ))
}

/// SMB and MTP backends refuse links.
fn refused_link(link: Option<gio::File>, error: glib::Error) -> glib::Error {
    let Some(link) = link.filter(|_| error.matches(gio::IOErrorEnum::NotSupported)) else {
        return error;
    };
    let message = rust_i18n::t!(
        "Could not copy %{name}: %{error}",
        name = transfer_source_name(&link)
            .unwrap_or_default()
            .to_string_lossy(),
        error = crate::services::gio_error_detail(&error)
    );
    glib::Error::new(Unheld::Symlink, &message)
}
