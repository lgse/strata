// SPDX-License-Identifier: MIT

use rune::{El, col, icon, row, text};
use strata_components::dialog::{Focus, StrataDialog, keep_words_whole};
use strata_core::i18n::{file_size, integer, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{Dialog, DriveSpace, ItemBreakdown, ItemStatus, dismiss};
use crate::{
    App,
    drive_dialogs::capacity_meter,
    properties::rows::{self, DetailRow, PAD_X, SECTION_GAP, spinner_el, warning_el},
    slots::Frame,
};

const MAX_SHOWN_ITEMS: usize = 100;
const ITEM_ROW_HEIGHT: f32 = 26.0;
const ITEM_ICON_SIZE: f32 = 16.0;

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.size_calculator;
    let Some(dialog) = &state.dialog else {
        return None;
    };
    build_dialog(&app.look, dialog, state.open, frame);
    None
}

fn build_dialog(look: &Look, dialog: &Dialog, open: bool, frame: &mut Frame<'_, App>) {
    let key = format!("size-calculator-{}", dialog.generation);
    let mut built = StrataDialog::new(&key, dialog.title.clone(), dismiss)
        .open(open)
        .title_elide_middle(true)
        .subtitle(dialog.subtitle.clone())
        .expose_subtitle(true)
        .default_button(false)
        .initial_focus(Focus::Close)
        .close_label(tr("Close dialog"))
        .flush_body(true);
    built = match &dialog.header_icon {
        Some(entry_icon) => built.entry_icon(entry_icon.clone()),
        None => built.icon(IconName::Info),
    };
    built = built.child(summary_section(look, &key, dialog));
    if dialog.items.len() > 1 {
        built = built.child(items_section(look, &key, &dialog.items));
    }
    if let DriveSpace::Known { total, available } = dialog.drive_space
        && total > 0
    {
        built = built.child(drive_capacity_section(look, &key, total, available));
    }
    built.build(look, frame.layer);
}

fn summary_section(look: &Look, key: &str, dialog: &Dialog) -> El {
    let size_suffix = dialog
        .spinning
        .then(|| spinner_el(look, format!("{key}-spinner"), tr("Calculating size")));
    let mut lines = vec![
        DetailRow::new(&tr("SIZE"), &dialog.size)
            .maybe_suffix(size_suffix)
            .build(look),
    ];
    if let Some(contains) = &dialog.contains {
        let warning = dialog
            .warning
            .as_deref()
            .map(|msg| warning_el(look, format!("{key}-warning"), msg));
        lines.push(
            DetailRow::new(&tr("CONTAINS"), contains)
                .maybe_suffix(warning)
                .build(look),
        );
    }
    let free = free_space_text(dialog.drive_space);
    lines.push(DetailRow::new(&tr("FREE SPACE"), &free).build(look));
    rows::details(look, format!("{key}-summary"), lines)
}

fn free_space_text(space: DriveSpace) -> String {
    match space {
        DriveSpace::Known { available, .. } => file_size(available),
        DriveSpace::Pending => "—".to_owned(),
        DriveSpace::Unavailable => tr("Unavailable"),
    }
}

fn items_section(look: &Look, key: &str, items: &[ItemBreakdown]) -> El {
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
    for (index, item) in items.iter().take(MAX_SHOWN_ITEMS).enumerate() {
        section = section.child(item_row(look, key, index, item));
    }
    if let Some(extra) = items.len().checked_sub(MAX_SHOWN_ITEMS).filter(|&n| n > 0) {
        let more = rust_i18n::t!("+%{count} more", count = integer(extra as u64)).into_owned();
        section = section.child(
            text(more.clone())
                .label(more)
                .font(rows::font(look, 0.85, 400.0))
                .color(kit.c.text_muted)
                .pt(2.0),
        );
    }
    section
}

fn item_row(look: &Look, key: &str, index: usize, item: &ItemBreakdown) -> El {
    let kit = &look.kit;
    let fallback = if item.is_directory {
        IconName::Folder
    } else {
        IconName::File
    };
    let art = look
        .icon_named(item.icon)
        .unwrap_or_else(|| look.icon(fallback));
    let mut right = row().gap(6.0).center_y();
    if matches!(item.status, ItemStatus::Measuring(_)) {
        right = right.child(spinner_el(
            look,
            format!("{key}-item-{index}-spinner"),
            tr("Calculating size"),
        ));
    }
    let size_text = item_size_text(item.status);
    right = right.child(
        text(size_text.clone())
            .key(format!("{key}-item-{index}-size"))
            .label(size_text)
            .font(rows::font(look, 0.9, 400.0))
            .color(kit.c.text_muted),
    );
    row()
        .key(format!("{key}-item-{index}"))
        .w_full()
        .min_h(ITEM_ROW_HEIGHT)
        .gap(8.0)
        .center_y()
        .child(
            icon(art, ITEM_ICON_SIZE)
                .color(kit.c.icon_accent)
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
        .child(right)
}

fn item_size_text(status: ItemStatus) -> String {
    match status {
        ItemStatus::Pending => "—".to_owned(),
        ItemStatus::Measuring(bytes) => file_size(bytes),
        ItemStatus::Known { bytes, truncated } => {
            if truncated {
                format!("≥ {}", file_size(bytes))
            } else {
                file_size(bytes)
            }
        }
        ItemStatus::Unavailable => tr("Unavailable"),
    }
}

fn drive_capacity_section(look: &Look, key: &str, total: u64, available: u64) -> El {
    col()
        .key(format!("{key}-capacity-section"))
        .w_full()
        .mt(SECTION_GAP)
        .pt(12.0)
        .pb(14.0)
        .px(PAD_X)
        .border_sides([1.0, 0.0, 0.0, 0.0], rows::rule(look))
        .border_layout()
        .child(capacity_meter(look, key, total, available))
}
