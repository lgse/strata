// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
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

use super::{DriveSpace, ItemStatus};
use crate::{
    App,
    properties::measure::{directory_counts_label, measurement_warning_text, size_label},
    slots::Later,
};

const SIZE_PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Default)]
struct SizeProgressThrottle {
    last_update: Cell<Option<Instant>>,
}

impl SizeProgressThrottle {
    fn should_update(&self, now: Instant) -> bool {
        if self
            .last_update
            .get()
            .is_some_and(|last| now.duration_since(last) < SIZE_PROGRESS_INTERVAL)
        {
            return false;
        }
        self.last_update.set(Some(now));
        true
    }
}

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
    let throttle = Rc::new(SizeProgressThrottle::default());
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
    glib::MainContext::default().spawn_local(async move {
        let size = query_file_size(&file).await;
        later.then(move |app: &mut App, _: &mut Tx| apply_single_file(app, generation, size));
    })
}

pub(super) fn spawn_selection(
    later: Later<App>,
    generation: u64,
    entries: Vec<FileEntry>,
) -> glib::JoinHandle<()> {
    let throttle = Rc::new(SizeProgressThrottle::default());
    glib::MainContext::default().spawn_local(async move {
        let mut total = initial_selection_summary(&entries);
        for (index, entry) in entries.iter().enumerate() {
            if entry.is_directory() {
                measure_selection_folder(
                    &later,
                    &throttle,
                    generation,
                    index,
                    &entry.location,
                    &mut total,
                )
                .await;
            } else if entry.size == MetadataValue::Unknown {
                measure_selection_file(&later, generation, index, &entry.location, &mut total)
                    .await;
            }
        }
        later.then(move |app: &mut App, _: &mut Tx| apply_summary(app, generation, total, false));
    })
}

async fn measure_selection_file(
    later: &Later<App>,
    generation: u64,
    index: usize,
    location: &Location,
    total: &mut DirectorySummary,
) {
    let file = gio_file_for_location(location);
    let status = match query_file_size(&file).await {
        Some(bytes) => {
            total.total_size = total.total_size.saturating_add(bytes);
            ItemStatus::Known {
                bytes,
                truncated: false,
            }
        }
        None => {
            total.issues.unreadable = true;
            ItemStatus::Unavailable
        }
    };
    let current = *total;
    later.then(move |app: &mut App, _: &mut Tx| {
        apply_selection_step(app, generation, index, status, current, true)
    });
}

async fn measure_selection_folder(
    later: &Later<App>,
    throttle: &Rc<SizeProgressThrottle>,
    generation: u64,
    index: usize,
    location: &Location,
    total: &mut DirectorySummary,
) {
    let directory = gio_file_for_location(location);
    let completed = *total;
    later.then(move |app: &mut App, _: &mut Tx| {
        apply_selection_step(
            app,
            generation,
            index,
            ItemStatus::Measuring(0),
            completed,
            true,
        )
    });
    let step_later = later.clone();
    let step_throttle = throttle.clone();
    let summary = summarize_directory_with_progress(&directory, move |partial| {
        if partial.item_count > 0 && step_throttle.should_update(Instant::now()) {
            let mut combined = completed;
            combined.include(partial);
            let status = ItemStatus::Measuring(partial.total_size);
            step_later.then(move |app: &mut App, _: &mut Tx| {
                apply_selection_step(app, generation, index, status, combined, true)
            });
        }
    })
    .await;
    let status = match summary {
        Ok(summary) => {
            total.include(summary);
            ItemStatus::Known {
                bytes: summary.total_size,
                truncated: summary.truncated(),
            }
        }
        Err(_) => {
            total.issues.unreadable = true;
            ItemStatus::Unavailable
        }
    };
    let current = *total;
    later.then(move |app: &mut App, _: &mut Tx| {
        apply_selection_step(app, generation, index, status, current, true)
    });
}

pub(super) fn spawn_drive_space(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    let file = gio_file_for_location(&location);
    glib::MainContext::default().spawn_local(async move {
        let space = query_remote_drive_space(&file).await;
        later.then(move |app: &mut App, _: &mut Tx| apply_drive_space(app, generation, space));
    })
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

fn apply_summary(
    app: &mut App,
    generation: u64,
    summary: DirectorySummary,
    spinning: bool,
) -> bool {
    let Some(dialog) = app
        .size_calculator
        .dialog
        .as_mut()
        .filter(|dialog| dialog.generation == generation)
    else {
        return false;
    };
    dialog.spinning = spinning;
    dialog.size = size_label(&summary);
    dialog.contains = Some(directory_counts_label(&summary));
    dialog.warning = measurement_warning_text(&summary);
    true
}

fn apply_selection_step(
    app: &mut App,
    generation: u64,
    index: usize,
    status: ItemStatus,
    summary: DirectorySummary,
    spinning: bool,
) -> bool {
    let Some(dialog) = app
        .size_calculator
        .dialog
        .as_mut()
        .filter(|dialog| dialog.generation == generation)
    else {
        return false;
    };
    if let Some(item) = dialog.items.get_mut(index) {
        item.status = status;
    }
    dialog.spinning = spinning;
    dialog.size = size_label(&summary);
    dialog.contains = Some(directory_counts_label(&summary));
    dialog.warning = measurement_warning_text(&summary);
    true
}

fn finish_folder(
    app: &mut App,
    generation: u64,
    result: Result<DirectorySummary, glib::Error>,
) -> bool {
    match result {
        Ok(summary) => apply_summary(app, generation, summary, false),
        Err(_) => {
            let Some(dialog) = app
                .size_calculator
                .dialog
                .as_mut()
                .filter(|dialog| dialog.generation == generation)
            else {
                return false;
            };
            dialog.spinning = false;
            dialog.size = tr("Unavailable");
            dialog.contains = Some(tr("Unavailable"));
            dialog.warning = Some(tr("Folder contents couldn't be read."));
            true
        }
    }
}

fn apply_single_file(app: &mut App, generation: u64, size: Option<u64>) -> bool {
    let Some(dialog) = app
        .size_calculator
        .dialog
        .as_mut()
        .filter(|dialog| dialog.generation == generation)
    else {
        return false;
    };
    dialog.spinning = false;
    dialog.size = size.map_or_else(|| tr("Unavailable"), file_size);
    true
}

fn apply_drive_space(app: &mut App, generation: u64, space: DriveSpace) -> bool {
    let Some(dialog) = app
        .size_calculator
        .dialog
        .as_mut()
        .filter(|dialog| dialog.generation == generation)
    else {
        return false;
    };
    dialog.drive_space = space;
    true
}
