// SPDX-License-Identifier: MIT

use super::*;

type OnReplaced<'a> = &'a dyn Fn(ReplacedOriginal, Option<PlacedSnapshot>);

/// How a replace runs, and who hears about the original it removes.
pub(in crate::adapters::local_operations) struct Replacing<'a> {
    pub(in crate::adapters::local_operations) move_source: bool,
    pub(in crate::adapters::local_operations) cancellable: &'a gio::Cancellable,
    pub(in crate::adapters::local_operations) affected_locations: Option<&'a mut HashSet<Location>>,
    pub(in crate::adapters::local_operations) copying: Copying,
    pub(in crate::adapters::local_operations) on_replaced: OnReplaced<'a>,
}

async fn replace_as_administrator(
    (source, target): (gio::File, gio::File),
    move_source: bool,
    cancellable: &gio::Cancellable,
    on_replaced: OnReplaced<'_>,
) -> Result<Owed, glib::Error> {
    let target_kind = await_cancellable(&target, cancellable, |target, cancellable, result| {
        target.query_info_async(
            gio::FILE_ATTRIBUTE_STANDARD_TYPE,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            Some(cancellable),
            move |output| result.resolve(output),
        );
    })
    .await?
    .file_type();
    if target_kind == gio::FileType::Directory {
        return Err(glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            &crate::i18n::tr("Safe replacement is unavailable at this destination"),
        ));
    }
    let flags = gio::FileCopyFlags::OVERWRITE | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
    if move_source {
        super::super::progress::move_file_with_progress(
            source,
            target,
            flags,
            cancellable.clone(),
            None,
        )
        .await?;
    } else {
        super::super::progress::copy_file_with_progress(
            source,
            target,
            flags,
            cancellable.clone(),
            None,
        )
        .await?;
    }
    on_replaced(ReplacedOriginal::Deleted, None);
    Ok(Owed::default())
}

pub(in crate::adapters::local_operations) async fn replace_owing(
    source: gio::File,
    target: gio::File,
    replacing: Replacing<'_>,
) -> Result<Owed, glib::Error> {
    let mut replacing = replacing;
    if let Some(locations) = replacing.affected_locations.as_deref_mut() {
        locations.extend([&source, &target].into_iter().filter_map(location_for_file));
    }
    if sets_aside_remotely(&target) {
        return RemoteReplace {
            renames_source: replacing.move_source && !source.is_native(),
            source,
            target,
            replacing,
            rename: gio_rename(),
        }
        .run()
        .await;
    }
    if let Some(target_path) = native_path(&target).filter(|_| !source.is_native()) {
        return replace_with_download(source, target_path, replacing).await;
    }
    let Replacing {
        move_source,
        cancellable,
        copying,
        on_replaced,
        ..
    } = replacing;
    if target.has_uri_scheme(crate::model::ADMIN_SCHEME) {
        return replace_as_administrator((source, target), move_source, cancellable, on_replaced)
            .await;
    }
    let (source_path, target_path) = replaceable_paths(&source, &target)?;
    LocalReplace {
        source,
        source_path,
        target_path,
        move_source,
        cancellable,
        copying,
        on_replaced,
    }
    .run()
    .await
}

pub(in crate::adapters::local_operations) async fn replace_link_owing(
    link_target: OsString,
    target: gio::File,
    replacing: Replacing<'_>,
) -> Result<Owed, glib::Error> {
    let Replacing {
        move_source: _,
        cancellable,
        affected_locations,
        copying: _,
        on_replaced,
    } = replacing;
    if let Some(locations) = affected_locations {
        locations.extend(location_for_file(&target));
    }
    let target_path = native_path(&target).ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            &crate::i18n::tr("Safe replacement is unavailable at this destination"),
        )
    })?;
    let planned_path = target_path.to_path_buf();
    let plan = run_blocking(move || plan_link_replace(&planned_path)).await?;
    let plan = OffMain::new(Arc::new(plan));
    let ReplaceStrategy::Staged(removal) = plan.strategy else {
        return Err(translated_io_error(
            "Safe replacement is unavailable at this destination",
        ));
    };
    let mut owed = Owed::default();
    let replaced = match replace_symlink_through_stage(
        ReplaceTarget {
            plan: &plan,
            target_path: &target_path,
            cancellable,
        },
        removal,
        link_target,
    )
    .await
    {
        Ok(replaced) => replaced,
        Err(failure) => {
            if let Some(trashed) = failure.trashed {
                (on_replaced)(ReplacedOriginal::Trashed(*trashed), None);
            }
            return Err(failure.error);
        }
    };
    (on_replaced)(replaced.original, replaced.placed);
    if let Some(original) = replaced.displaced {
        owed.owe(Deletion::Displaced(original, target_path.to_path_buf()));
    }
    if let Some(error) = replaced.stage_error {
        owed.owe(Deletion::StageError(error));
    }
    Ok(owed)
}

fn replaceable_paths(
    source: &gio::File,
    target: &gio::File,
) -> Result<(PathBuf, PathBuf), glib::Error> {
    let source_path = native_path(source).ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            &crate::i18n::tr("Safe replacement is unavailable for this source"),
        )
    })?;
    let target_path = native_path(target).ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::NotSupported,
            &crate::i18n::tr("Safe replacement is unavailable at this destination"),
        )
    })?;
    Ok((source_path, target_path))
}

/// A replace between local paths.
pub(super) struct LocalReplace<'a> {
    pub(super) source: gio::File,
    pub(super) source_path: PathBuf,
    pub(super) target_path: PathBuf,
    pub(super) move_source: bool,
    pub(super) cancellable: &'a gio::Cancellable,
    pub(super) copying: Copying,
    pub(super) on_replaced: OnReplaced<'a>,
}

impl LocalReplace<'_> {
    pub(super) async fn run(self) -> Result<Owed, glib::Error> {
        self.cancellable.set_error_if_cancelled()?;
        let (planned_source, planned_target) = (self.source_path.clone(), self.target_path.clone());
        let move_source = self.move_source;
        let Some(plan) =
            run_blocking(move || plan_replace(&planned_source, &planned_target, move_source))
                .await?
        else {
            return Ok(Owed::default());
        };
        let plan = OffMain::new(Arc::new(plan));
        let removal = match plan.strategy {
            ReplaceStrategy::Staged(removal) => removal,
            ReplaceStrategy::PlaceSource => match self.place_source_first(&plan).await? {
                Some(removal) => removal,
                None => return Ok(Owed::default()),
            },
        };
        self.through_stage(&plan, removal).await
    }

    /// `None` when the source took the original's place and nothing is left to copy.
    async fn place_source_first(
        &self,
        plan: &Arc<ReplacePlan>,
    ) -> Result<Option<Removal>, glib::Error> {
        self.cancellable.set_error_if_cancelled()?;
        let (step_plan, path, step_cancellable) = (
            plan.clone(),
            self.target_path.clone(),
            self.cancellable.clone(),
        );
        match run_blocking(move || place_source(&step_plan, &path, &step_cancellable)).await? {
            SourcePlaced::Trashed(trashed) => {
                (self.on_replaced)(ReplacedOriginal::Trashed(trashed), None);
                Ok(None)
            }
            // The source took its place by a rename, so it was not copied.
            SourcePlaced::SetAside(aside) => {
                (self.on_replaced)(ReplacedOriginal::Deleted, None);
                self.remove_set_aside(plan, aside).await;
                Ok(None)
            }
            SourcePlaced::CopyAfterTrash(trashed) => Ok(Some(Removal::Trashed(trashed))),
            SourcePlaced::FailedAfterTrash(trashed, error) => {
                (self.on_replaced)(ReplacedOriginal::Trashed(trashed), None);
                Err(error)
            }
            SourcePlaced::PutBack => Ok(Some(Removal::Without(Displacement::SetAside))),
        }
    }

    fn fail_after_removal(&self, error: glib::Error, removal: Removal) -> glib::Error {
        match removal {
            Removal::Trashed(trashed) => {
                (self.on_replaced)(ReplacedOriginal::Trashed(trashed), None);
                original_in_trash(&crate::services::gio_error_detail(&error))
            }
            _ => error,
        }
    }

    async fn open_barrier(
        &self,
        removal: Removal,
    ) -> Result<Option<copy_engine::Barrier>, glib::Error> {
        if !self.move_source && matches!(removal, Removal::Trashed(_)) {
            return Ok(None);
        }
        let parent = split_local_path(&self.target_path)
            .map_err(|error| self.fail_after_removal(error, removal))?
            .0;
        copy_engine::barrier(parent)
            .await
            .map(Some)
            .map_err(|error| self.fail_after_removal(error, removal))
    }

    async fn remove_set_aside(&self, plan: &ReplacePlan, aside: placement::SetAside) {
        let kept = self
            .target_path
            .with_file_name(&aside.originals.name)
            .join(&aside.name);
        let original = DisplacedOriginal::aside(plan.target_parent.clone(), aside);
        let Err(error) = remove_displaced_original(original, &Deadline::default()).await else {
            return;
        };
        let Some(progress) = &self.copying.progress else {
            return;
        };
        progress.report(TransferReport {
            kept: vec![KeptItem {
                location: Location::local(kept),
                cause: KeptCause::OriginalNotRemoved(crate::services::gio_error_detail(&error)),
            }],
            ..TransferReport::default()
        });
    }

    async fn through_stage(
        self,
        plan: &Arc<ReplacePlan>,
        removal: Removal,
    ) -> Result<Owed, glib::Error> {
        self.copying.count_unread(self.cancellable).await;
        let mut owed = Owed::default();
        owed.barrier = self.open_barrier(removal).await?;
        let progress = self.copying.progress.clone();
        let durability = Durability {
            // A Trash attempt that falls back syncs the stage then.
            durable: self.move_source || matches!(removal, Removal::Without(_)),
            each_file: owed
                .barrier
                .as_ref()
                .is_some_and(copy_engine::Barrier::syncs_each_file),
        };
        let target = ReplaceTarget {
            plan,
            target_path: &self.target_path,
            cancellable: self.cancellable,
        };
        let (replaced, (sources, report)) = match replace_through_stage(
            target,
            removal,
            (&self.source_path, self.move_source),
            (self.copying, durability),
        )
        .await
        {
            Ok(result) => result,
            Err(failure) => {
                if let Some(trashed) = failure.trashed {
                    (self.on_replaced)(ReplacedOriginal::Trashed(*trashed), None);
                }
                return Err(failure.error);
            }
        };
        (self.on_replaced)(replaced.original, replaced.placed);
        if let Some(progress) = &progress {
            progress.report(report);
        }
        if let Some(original) = replaced.displaced {
            owed.owe(Deletion::Displaced(original, self.target_path));
        }
        if let Some(error) = replaced.stage_error {
            owed.owe(Deletion::StageError(error));
        }
        if let Some(sources) = sources {
            owed.owe(Deletion::Sources(self.source, sources));
        }
        Ok(owed)
    }
}

#[cfg(test)]
pub(in crate::adapters::local_operations) async fn replace_local_with(
    source: gio::File,
    target: gio::File,
    move_source: bool,
    cancellable: gio::Cancellable,
    affected_locations: Option<&mut HashSet<Location>>,
    copying: Copying,
    on_replaced: &dyn Fn(ReplacedOriginal, Option<PlacedSnapshot>),
) -> Result<(), glib::Error> {
    let progress = copying.progress.clone();
    let replacing = Replacing {
        move_source,
        cancellable: &cancellable,
        affected_locations,
        copying,
        on_replaced,
    };
    replace_owing(source, target, replacing)
        .await?
        .settle(progress.as_deref(), &cancellable)
        .await
}

#[cfg(test)]
pub(in crate::adapters::local_operations) async fn replace_local(
    source: gio::File,
    target: gio::File,
    move_source: bool,
    cancellable: gio::Cancellable,
    affected_locations: Option<&mut HashSet<Location>>,
) -> Result<(), glib::Error> {
    replace_local_with(
        source,
        target,
        move_source,
        cancellable,
        affected_locations,
        Copying::default(),
        &|_, _| {},
    )
    .await
}
