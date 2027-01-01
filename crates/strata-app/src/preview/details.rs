// SPDX-License-Identifier: MIT

use rune::{El, col};
use strata_core::model::FileEntry;
use strata_kit::look::Look;

use crate::{
    App,
    file_details::{self, DetailsLoad, FileDetails},
    slots::Later,
};

const LABEL_WIDTH: f32 = 128.0;

#[derive(Default)]
pub(super) struct DetailsSection {
    generation: u64,
    details: Option<FileDetails>,
    load: Option<DetailsLoad>,
}

impl DetailsSection {
    pub(super) fn clear(&mut self) {
        if let Some(mut load) = self.load.take() {
            load.cancel();
        }
        self.details = None;
    }

    pub(super) fn load(&mut self, entry: &FileEntry, later: Later<App>) {
        self.clear();
        let Some(pending) = FileDetails::pending(entry) else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.details = Some(pending.clone());
        let path = entry.local_thumbnail_path().map(ToOwned::to_owned);
        self.load = Some(file_details::spawn(
            pending,
            path,
            later,
            move |app, details| {
                let section = &mut app.preview.details;
                if section.generation != generation || section.details.is_none() {
                    return false;
                }
                section.details = Some(details);
                true
            },
        ));
    }

    pub(super) fn wrap_body(&self, look: &Look, body: El) -> El {
        let rows = self
            .details
            .as_ref()
            .map(FileDetails::rows)
            .unwrap_or_default();
        if rows.is_empty() {
            return body;
        }
        let footer = col()
            .key("preview-details-footer")
            .w_full()
            .px(look.space.lg)
            .py(look.space.md)
            .border_sides([1.0, 0.0, 0.0, 0.0], look.kit.c.border_muted)
            .child(file_details::section_el(
                look,
                "preview-details",
                &rows,
                LABEL_WIDTH,
            ));
        col()
            .key("preview-details-stack")
            .w_full()
            .h_full()
            .child(col().w_full().grow(1.0).min_h(0.0).child(body))
            .child(footer)
    }
}
