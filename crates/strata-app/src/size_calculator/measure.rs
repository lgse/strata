// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use gio::prelude::*;
use rune::Tx;
use strata_core::{
    i18n::{file_size, tr},
    model::{FileEntry, Location, MetadataValue},
};
use strata_fs::adapters::{
    directory_summary::{DirectorySummary, summarize_directory_with_progress},
    gio_file_for_location,
};

use super::{Dialog, DriveSpace, ItemStatus};
use crate::{
    App, drive_ops,
    properties::measure::{
        SizeProgressThrottle, directory_counts_label, measurement_warning_text, size_label,
    },
    slots::Later,
};

pub(super) fn initial_selection_summary(entries: &[FileEntry]) -> DirectorySummary {
    let mut total = DirectorySummary::default();
    for entry in entries.iter().filter(|entry| !entry.is_directory()) {
        total.item_count = total.item_count.saturating_add(1);
        total.visible_file_count = total.visible_file_count.saturating_add(1);
        match entry.size {
            MetadataValue::Known(size) => {
                total.total_size = total.total_size.saturating_add(size);
            }
            MetadataValue::Unavailable => total.issues.unreadable = true,
            MetadataValue::Unknown => {}
        }
    }
    total
}

pub(super) fn spawn_folder(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    let directory = gio_file_for_location(&location);
    let throttle = SizeProgressThrottle::default();
    let progress_later = later.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = summarize_directory_with_progress(&directory, move |partial| {
            if partial.item_count > 0 && throttle.should_update(Instant::now()) {
                progress_later.then(move |app: &mut App, _: &mut Tx| {
                    apply_summary(app, generation, partial, true)
                });
            }
        })
        .await;
        later.then(move |app: &mut App, _: &mut Tx| finish_folder(app, generation, result));
    })
}

pub(super) fn spawn_file(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    let file = gio_file_for_location(&location);
    spawn_query(
        later,
        async move { query_file_size(&file).await },
        move |app, size| apply_single_file(app, generation, size),
    )
}

pub(super) fn spawn_drive_space(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    spawn_query(
        later,
        async move {
            match location.native_path().map(Path::to_owned) {
                Some(path) => query_local_drive_space(path).await,
                None => query_remote_drive_space(&gio_file_for_location(&location)).await,
            }
        },
        move |app, space| apply_drive_space(app, generation, space),
    )
}

fn spawn_query<T: 'static>(
    later: Later<App>,
    query: impl Future<Output = T> + 'static,
    apply: impl FnOnce(&mut App, T) -> bool + 'static,
) -> glib::JoinHandle<()> {
    glib::MainContext::default().spawn_local(async move {
        let answer = query.await;
        later.then(move |app: &mut App, _: &mut Tx| apply(app, answer));
    })
}

pub(super) fn spawn_selection(
    later: Later<App>,
    generation: u64,
    entries: Vec<FileEntry>,
) -> glib::JoinHandle<()> {
    glib::MainContext::default().spawn_local(async move {
        let mut walk = SelectionWalk {
            reporter: Reporter {
                later: later.clone(),
                generation,
            },
            throttle: Rc::default(),
            total: initial_selection_summary(&entries),
        };
        for (index, entry) in entries.iter().enumerate() {
            if entry.is_directory() {
                walk.measure_folder(index, &entry.location).await;
            } else if entry.size == MetadataValue::Unknown {
                walk.measure_file(index, &entry.location).await;
            }
        }
        let total = walk.total;
        later.then(move |app: &mut App, _: &mut Tx| apply_summary(app, generation, total, false));
    })
}

#[derive(Clone)]
struct Reporter {
    later: Later<App>,
    generation: u64,
}

impl Reporter {
    fn report(&self, index: usize, status: ItemStatus, summary: DirectorySummary) {
        let generation = self.generation;
        self.later.then(move |app: &mut App, _: &mut Tx| {
            apply_item(app, generation, (index, status), summary)
        });
    }
}

struct SelectionWalk {
    reporter: Reporter,
    throttle: Rc<SizeProgressThrottle>,
    total: DirectorySummary,
}

impl SelectionWalk {
    async fn measure_file(&mut self, index: usize, location: &Location) {
        let file = gio_file_for_location(location);
        let status = match query_file_size(&file).await {
            Some(bytes) => {
                self.total.total_size = self.total.total_size.saturating_add(bytes);
                ItemStatus::Known {
                    bytes,
                    truncated: false,
                }
            }
            None => {
                self.total.issues.unreadable = true;
                ItemStatus::Unavailable
            }
        };
        self.reporter.report(index, status, self.total);
    }

    async fn measure_folder(&mut self, index: usize, location: &Location) {
        let directory = gio_file_for_location(location);
        let completed = self.total;
        self.reporter
            .report(index, ItemStatus::Measuring(0), completed);
        let reporter = self.reporter.clone();
        let throttle = self.throttle.clone();
        let summary = summarize_directory_with_progress(&directory, move |partial| {
            if partial.item_count > 0 && throttle.should_update(Instant::now()) {
                let mut combined = completed;
                combined.include(partial);
                reporter.report(index, ItemStatus::Measuring(partial.total_size), combined);
            }
        })
        .await;
        let status = match summary {
            Ok(summary) => {
                self.total.include(summary);
                ItemStatus::Known {
                    bytes: summary.total_size,
                    truncated: summary.truncated(),
                }
            }
            Err(_) => {
                self.total.issues.unreadable = true;
                ItemStatus::Unavailable
            }
        };
        self.reporter.report(index, status, self.total);
    }
}

async fn query_file_size(file: &gio::File) -> Option<u64> {
    let info = file
        .query_info_future(
            gio::FILE_ATTRIBUTE_STANDARD_SIZE,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
        .ok()?;
    info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        .then(|| info.size().max(0) as u64)
}

async fn query_local_drive_space(path: PathBuf) -> DriveSpace {
    match gio::spawn_blocking(move || drive_ops::usage_for_path(&path)).await {
        Ok(Some((total, available))) => DriveSpace::Known { total, available },
        _ => DriveSpace::Unavailable,
    }
}

async fn query_remote_drive_space(file: &gio::File) -> DriveSpace {
    let attrs = format!(
        "{},{}",
        gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE,
        gio::FILE_ATTRIBUTE_FILESYSTEM_FREE
    );
    let Ok(info) = file
        .query_filesystem_info_future(&attrs, glib::Priority::DEFAULT)
        .await
    else {
        return DriveSpace::Unavailable;
    };
    if !info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE) {
        return DriveSpace::Unavailable;
    }
    let available = info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE);
    let total = if info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE) {
        info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE)
    } else {
        0
    };
    DriveSpace::Known { total, available }
}

fn dialog_mut(app: &mut App, generation: u64) -> Option<&mut Dialog> {
    app.size_calculator
        .dialog
        .as_mut()
        .filter(|dialog| dialog.generation == generation)
}

fn show_summary(dialog: &mut Dialog, summary: &DirectorySummary, spinning: bool) {
    dialog.spinning = spinning;
    dialog.size = size_label(summary);
    dialog.contains = Some(directory_counts_label(summary));
    dialog.warning = measurement_warning_text(summary);
}

fn apply_summary(
    app: &mut App,
    generation: u64,
    summary: DirectorySummary,
    spinning: bool,
) -> bool {
    dialog_mut(app, generation)
        .map(|dialog| show_summary(dialog, &summary, spinning))
        .is_some()
}

fn apply_item(
    app: &mut App,
    generation: u64,
    (index, status): (usize, ItemStatus),
    summary: DirectorySummary,
) -> bool {
    let Some(dialog) = dialog_mut(app, generation) else {
        return false;
    };
    if let Some(item) = dialog.items.get_mut(index) {
        item.status = status;
    }
    show_summary(dialog, &summary, true);
    true
}

fn finish_folder(
    app: &mut App,
    generation: u64,
    result: Result<DirectorySummary, glib::Error>,
) -> bool {
    let Some(dialog) = dialog_mut(app, generation) else {
        return false;
    };
    match result {
        Ok(summary) => show_summary(dialog, &summary, false),
        Err(_) => {
            dialog.spinning = false;
            dialog.size = tr("Unavailable");
            dialog.contains = Some(tr("Unavailable"));
            dialog.warning = Some(tr("Folder contents couldn't be read."));
        }
    }
    true
}

fn apply_single_file(app: &mut App, generation: u64, size: Option<u64>) -> bool {
    let Some(dialog) = dialog_mut(app, generation) else {
        return false;
    };
    dialog.spinning = false;
    dialog.size = size.map_or_else(|| tr("Unavailable"), file_size);
    true
}

fn apply_drive_space(app: &mut App, generation: u64, space: DriveSpace) -> bool {
    dialog_mut(app, generation)
        .map(|dialog| dialog.drive_space = space)
        .is_some()
}
