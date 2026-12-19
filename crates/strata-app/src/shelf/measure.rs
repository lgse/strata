// SPDX-License-Identifier: MIT

use gio::prelude::*;
use strata_core::{
    i18n::{file_size, tr},
    model::{Location, MetadataValue},
};
use strata_fs::adapters::{directory_summary::summarize_directory, gio_file_for_location};

use super::{Shelf, forget_locations};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Size {
    bytes: u64,
    pub(super) incomplete: bool,
}

impl Size {
    pub(super) fn unknown() -> Self {
        Self {
            bytes: 0,
            incomplete: true,
        }
    }
    pub(super) fn known(bytes: u64) -> Self {
        Self {
            bytes,
            incomplete: false,
        }
    }

    pub(super) fn bytes(self) -> u64 {
        self.bytes
    }

    fn include(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.incomplete |= other.incomplete;
    }
}

struct Measured {
    size: Size,
    children: Option<u64>,
    missing: bool,
}

async fn measure(location: &Location, folder: bool) -> Measured {
    let file = gio_file_for_location(location);
    let unknown = Size {
        bytes: 0,
        incomplete: true,
    };
    if folder {
        match summarize_directory(&file).await {
            Ok(summary) => {
                let size = Size {
                    bytes: summary.total_size,
                    incomplete: summary.truncated(),
                };
                return Measured {
                    size,
                    children: summary
                        .child_count_complete()
                        .then_some(summary.child_count),
                    missing: false,
                };
            }
            Err(error) => {
                let missing = error.matches(gio::IOErrorEnum::NotFound);
                return Measured {
                    size: unknown,
                    children: None,
                    missing,
                };
            }
        }
    }
    match file
        .query_info_future(
            "standard::size",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
    {
        Ok(info) => {
            let size = info
                .has_attribute("standard::size")
                .then(|| u64::try_from(info.size()).ok())
                .flatten()
                .map_or(unknown, Size::known);
            Measured {
                size,
                children: None,
                missing: false,
            }
        }
        Err(error) => Measured {
            size: unknown,
            children: None,
            missing: error.matches(gio::IOErrorEnum::NotFound),
        },
    }
}

impl Shelf {
    pub(super) fn size_label(&self) -> String {
        match (
            self.measurement.is_some(),
            self.total.incomplete,
            self.total.bytes,
        ) {
            (true, _, _) => tr("Calculating…"),
            (_, true, 0) => tr("unknown size"),
            (_, true, bytes) => format!("≥ {}", file_size(bytes)),
            (_, false, bytes) => file_size(bytes),
        }
    }

    /// Source probes cannot tell whether a folder's contents changed.
    pub(super) fn invalidate_measurements(&mut self) {
        for item in &mut self.items {
            if item.folder && item.verified {
                item.size = None;
                item.entry.child_count = MetadataValue::Unknown;
            }
        }
    }

    pub(super) fn measure(&mut self) {
        self.stop_measurement();
        let mut pending = Vec::new();
        self.total = Size::default();
        for (index, item) in self.items.iter().enumerate() {
            if let Some(size) = item.size {
                self.total.include(size);
            } else {
                pending.push((index, item.entry.location.clone(), item.folder));
            }
        }
        if pending.is_empty() {
            return;
        }
        let generation = self.measure_generation;
        let later = self.later.downgrade();
        self.measurement = Some(glib::MainContext::default().spawn_local(async move {
            let mut measured = Vec::with_capacity(pending.len());
            for (index, location, folder) in pending {
                let result = measure(&location, folder).await;
                measured.push((index, location, result));
            }
            if let Some(later) = later.upgrade() {
                later.then(move |app, _| {
                    let shelf = &mut app.shelf;
                    if generation != shelf.measure_generation {
                        return false;
                    }
                    let mut missing = Vec::new();
                    // A membership change cancels the generation, so indices stay valid.
                    for (index, location, result) in measured {
                        if result.missing {
                            missing.push(location);
                            continue;
                        }
                        let item = &mut shelf.items[index];
                        item.size = Some(result.size);
                        if let Some(count) = result.children {
                            item.entry.child_count = MetadataValue::Known(count);
                        }
                        shelf.total.include(result.size);
                    }
                    shelf.measurement = None;
                    shelf.sync_rows();
                    if !missing.is_empty() {
                        forget_locations(app, &missing);
                    }
                    true
                });
                crate::host::queues::wake_pending();
            }
        }));
    }

    pub(super) fn stop_measurement(&mut self) {
        self.measure_generation = self.measure_generation.wrapping_add(1);
        if let Some(handle) = self.measurement.take() {
            handle.abort();
        }
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.stop_measurement();
    }
}
