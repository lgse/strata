// SPDX-License-Identifier: MIT

use gio::prelude::*;
use strata_core::{
    i18n::{file_size, tr},
    model::{Location, MetadataValue},
};
use strata_fs::adapters::{directory_summary::summarize_directory, gio_file_for_location};

use super::Basket;

#[derive(Clone, Copy, Default)]
pub(super) struct Size {
    bytes: u64,
    incomplete: bool,
}

impl Size {
    pub(super) fn known(bytes: u64) -> Self {
        Self {
            bytes,
            incomplete: false,
        }
    }

    fn include(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.incomplete |= other.incomplete;
    }
}

async fn measure(location: &Location, folder: bool) -> (Size, Option<u64>) {
    let file = gio_file_for_location(location);
    let unknown = Size {
        bytes: 0,
        incomplete: true,
    };
    if folder {
        let Ok(summary) = summarize_directory(&file).await else {
            return (unknown, None);
        };
        let size = Size {
            bytes: summary.total_size,
            incomplete: summary.truncated(),
        };
        return (size, (!size.incomplete).then_some(summary.child_count));
    }
    let size = file
        .query_info_future(
            "standard::size",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
        .ok()
        .filter(|info| info.has_attribute("standard::size"))
        .and_then(|info| u64::try_from(info.size()).ok())
        .map_or(unknown, Size::known);
    (size, None)
}

impl Basket {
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
                measured.push((index, measure(&location, folder).await));
            }
            if let Some(later) = later.upgrade() {
                later.then(move |app, _| {
                    let basket = &mut app.basket;
                    if generation != basket.measure_generation {
                        return false;
                    }
                    for (index, (size, children)) in measured {
                        let item = &mut basket.items[index];
                        item.size = Some(size);
                        if let Some(count) = children {
                            item.entry.child_count = MetadataValue::Known(count);
                        }
                        basket.total.include(size);
                    }
                    basket.revision = basket.revision.wrapping_add(1);
                    basket.measurement = None;
                    true
                });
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

impl Drop for Basket {
    fn drop(&mut self) {
        self.stop_measurement();
    }
}
