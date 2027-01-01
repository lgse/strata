// SPDX-License-Identifier: MIT

//! The per-item sizes Selection Properties list under their totals.

use rune::{El, col, icon, row, text};
use strata_components::dialog::keep_words_whole;
use strata_core::{
    i18n::{file_size, integer, tr},
    model::{FileEntry, Location, MetadataValue},
};
use strata_kit::{
    icons::{FileCategory, IconName},
    look::Look,
};

use super::{
    rows::{self, PAD_X, SECTION_GAP},
    view::spinner_el,
};

/// A larger selection ends in a count of the items left out.
const MAX_SHOWN: usize = 100;
const ROW_HEIGHT: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemSize {
    Pending,
    Measuring(u64),
    Known { bytes: u64, truncated: bool },
    Unavailable,
}

pub(super) struct Item {
    pub(super) name: String,
    location: Location,
    icon: &'static str,
    icon_category: Option<FileCategory>,
    is_directory: bool,
    pub(super) size: ItemSize,
}

impl Item {
    pub(super) fn new(entry: &FileEntry) -> Self {
        let is_directory = entry.is_directory();
        let size = match entry.size {
            _ if is_directory => ItemSize::Pending,
            MetadataValue::Known(bytes) => ItemSize::Known {
                bytes,
                truncated: false,
            },
            _ => ItemSize::Unavailable,
        };
        Self {
            name: entry.display_name.clone(),
            location: entry.location.clone(),
            icon: crate::entry_icon::entry_icon(entry),
            icon_category: crate::entry_icon::entry_category(entry),
            is_directory,
            size,
        }
    }

    fn size_text(&self) -> String {
        match self.size {
            ItemSize::Pending => "—".to_owned(),
            ItemSize::Measuring(bytes)
            | ItemSize::Known {
                bytes,
                truncated: false,
            } => file_size(bytes),
            ItemSize::Known {
                bytes,
                truncated: true,
            } => format!("≥ {}", file_size(bytes)),
            ItemSize::Unavailable => tr("Unavailable"),
        }
    }
}

pub(super) fn section(look: &Look, key: &str, items: &[Item]) -> El {
    let kit = &look.kit;
    let heading = tr("SELECTED ITEMS");
    let mut section = col()
        .key(format!("{key}-items"))
        .w_full()
        .gap(4.0)
        .mt(SECTION_GAP)
        .pt(12.0)
        .pb(10.0)
        .px(PAD_X)
        .border_sides([1.0, 0.0, 0.0, 0.0], rows::rule(look))
        .border_layout()
        .child(
            text(keep_words_whole(&heading))
                .label(heading)
                .font(rows::label_font(look))
                .color(kit.c.text_muted)
                .pb(4.0),
        );
    for (index, item) in items.iter().take(MAX_SHOWN).enumerate() {
        section = section.child(item_row(look, &format!("{key}-item-{index}"), item));
    }
    if let Some(extra) = items.len().checked_sub(MAX_SHOWN).filter(|&n| n > 0) {
        let more = rust_i18n::t!("+%{count} more", count = integer(extra as u64)).into_owned();
        section = section.child(
            text(more.clone())
                .key(format!("{key}-items-more"))
                .label(more)
                .font(rows::font(look, 0.85, 400.0))
                .color(kit.c.text_muted)
                .pt(2.0),
        );
    }
    section
}

fn item_row(look: &Look, key: &str, item: &Item) -> El {
    let kit = &look.kit;
    let fallback = if item.is_directory {
        IconName::Folder
    } else {
        IconName::File
    };
    let art = look
        .icon_named(item.icon)
        .unwrap_or_else(|| look.icon(fallback));
    let mut size = row().gap(6.0).center_y();
    if matches!(item.size, ItemSize::Measuring(_)) {
        size = size.child(spinner_el(
            look,
            format!("{key}-spinner"),
            tr("Calculating folder size"),
        ));
    }
    let size_text = item.size_text();
    size = size.child(
        text(size_text.clone())
            .key(format!("{key}-size"))
            .label(size_text)
            .font(rows::font(look, 0.9, 400.0))
            .color(kit.c.text_muted),
    );
    row()
        .key(key.to_owned())
        .w_full()
        .min_h(ROW_HEIGHT)
        .gap(8.0)
        .center_y()
        .child(
            icon(art, look.icon_size.md)
                .color(look.file_icon_color(item.icon_category, kit.c.icon_accent))
                .a11y_hidden(),
        )
        .child(
            text(item.name.clone())
                .label(item.name.clone())
                .description(item.location.display_path())
                .font(rows::font(look, 1.0, 400.0))
                .color(kit.c.text_base)
                .truncate_middle()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(size)
}
