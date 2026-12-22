// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Color, Cursor, El, col, el, icon, row, text};
use strata_core::i18n::{integer, tr};
use strata_desktop::services::integration_catalog::{Category, RequirementResult, Status};
use strata_kit::{icons::IconName, look::Look, typography};

use super::{
    CatalogRow, IntegrationsState, copy_command, install_entry, install_key, run_command,
    select_category, toggle_requirements,
    view::{IconLabelButton, counted_heading, icon_label_button, logo_tile, note_text},
};
use crate::{
    App, buttons,
    settings_dialog::{
        controls::{card_surface, category_chip_colors, category_chip_states, panel_border},
        install_command::{CommandBoxSpec, command_box},
        responsive::ResponsiveLayout,
    },
};

const MAX_COLUMNS: usize = 3;
const MIN_COLUMN_WIDTH: f32 = 320.0;
const NARROW_CARD_WIDTH: f32 = 360.0;
const GRID_GAP: f32 = 12.0;
/// GTK's flow box pads each card by this much on every side.
const GRID_CHILD_PAD: f32 = 3.0;
const DESCRIPTION_MAX_LINES: u8 = 2;

#[derive(Clone, Copy)]
struct CardLayout {
    compact: bool,
    stacked: bool,
}

pub(super) fn section(app: &App, state: &IntegrationsState, layout: ResponsiveLayout) -> Vec<El> {
    let look = &app.look;
    let bundled = || state.rows.iter().filter(|row| row.extra.is_none());
    let mut items = vec![counted_heading(look, "CATALOG", bundled().count())];
    if let Some(filters) = category_filters(look, state) {
        items.push(filters);
    }
    let shown: Vec<&CatalogRow> = bundled()
        .filter(|row| state.category.is_none_or(|cat| row.entry.category == cat))
        .collect();
    if !shown.is_empty() {
        let cols = grid_columns(layout, shown.len());
        let card = CardLayout {
            compact: layout.compact_content,
            stacked: card_stacks_action(layout, cols),
        };
        let cards: Vec<El> = shown
            .into_iter()
            .map(|row| catalog_card(look, state, row, card))
            .collect();
        items.push(catalog_grid(cols, cards));
    } else if state.loaded {
        items.push(
            text(tr("No integrations are bundled with this build."))
                .key("integrations-empty")
                .font(fonts::description(look))
                .color(look.kit.c.text_muted)
                .px(4.0)
                .wrap(),
        );
    }
    items
}

pub(super) fn grid_columns(layout: ResponsiveLayout, shown: usize) -> usize {
    let content_w = layout.content_width();
    let min_col = MIN_COLUMN_WIDTH * layout.scale.max(1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive column count clamped to 1..=3"
    )]
    let fit =
        (((content_w + GRID_GAP) / (min_col + GRID_GAP)).floor() as usize).clamp(1, MAX_COLUMNS);
    fit.min(shown.max(1))
}

pub(super) fn card_stacks_action(layout: ResponsiveLayout, cols: usize) -> bool {
    let cols = f32::from(u16::try_from(cols.max(1)).unwrap_or(u16::MAX));
    let gaps = GRID_GAP * (cols - 1.0);
    let card_w = ((layout.content_width() - gaps) / cols).max(0.0);
    card_w < NARROW_CARD_WIDTH * layout.scale.max(1.0)
}

fn category_filters(look: &Look, state: &IntegrationsState) -> Option<El> {
    let bundled = || state.rows.iter().filter(|row| row.extra.is_none());
    let mut options = vec![(None, bundled().count())];
    for category in Category::ALL {
        let count = bundled()
            .filter(|row| row.entry.category == category)
            .count();
        if count > 0 {
            options.push((Some(category), count));
        }
    }
    if options.len() <= 2 {
        return None;
    }
    let chips: Vec<El> = options
        .into_iter()
        .map(|(category, count)| filter_chip(look, category, count, state.category == category))
        .collect();
    Some(
        row()
            .key("integrations-filters")
            .w_full()
            .min_w(0.0)
            .pb(12.0)
            .gap(6.0)
            .flex_wrap()
            .children(chips),
    )
}

/// The cards in equal columns, each padded as GTK's flow box padded its children.
fn catalog_grid(cols: usize, cards: Vec<El>) -> El {
    let gap = GRID_GAP + 2.0 * GRID_CHILD_PAD;
    el().key("integrations-catalog-grid")
        .w_full()
        .min_w(0.0)
        .equal_columns(cols)
        .padding(GRID_CHILD_PAD)
        .gaps(gap, gap)
        .items_start()
        .children(cards)
}

/// Whether an integration's requirements are all met, beside the toggle's title.
fn requirements_glyph(look: &Look, met: bool) -> El {
    let c = &look.kit.c;
    let (glyph, tint) = if met {
        (IconName::Success, c.icon_accent)
    } else {
        (IconName::CircleX, c.danger.icon)
    };
    fonts::glyph(look, glyph, 14.0).color(tint)
}

fn filter_chip(look: &Look, category: Option<Category>, count: usize, active: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let label = tr(category.map_or("All", category_label));
    let count_text = integer(count as u64);
    let accessible =
        rust_i18n::t!("%{label}: %{value}", label = label, value = count_text).into_owned();
    let (fill, border, ink) = category_chip_colors(look, active);
    let chip = row()
        .role("button")
        .label(accessible)
        .checked(active)
        .min_h(28.0)
        .px(11.0)
        .py(4.0)
        .gap(6.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border);
    let chip = category_chip_states(look, chip, active)
        .focusable(true)
        .focus_ring(2.0, 1.0, kit.alpha(c.border_focus, 0.50))
        .cursor(Cursor::Pointer)
        .child(
            text(label)
                .font(kit.ty.ui)
                .color(ink)
                .group_color(c.text_base)
                .a11y_hidden(),
        )
        .child(
            text(count_text)
                .font(fonts::description(look))
                .color(c.text_muted)
                .a11y_hidden(),
        )
        .on_press(move |app: &mut App| select_category(app, category));
    buttons::on_return(
        format!(
            "integration-filter-{}",
            category.map_or("all", Category::id)
        ),
        chip,
    )
}

fn catalog_card(
    look: &Look,
    state: &IntegrationsState,
    row_data: &CatalogRow,
    card: CardLayout,
) -> El {
    let entry = &row_data.entry;
    let kit = &look.kit;
    let c = &kit.c;
    let compact = card.compact;
    let pad = if compact { 10.0 } else { 18.0 };
    let name = entry.shown_name().to_owned();
    let description_min_h =
        typography::line_of(fonts::description(look)) * f32::from(DESCRIPTION_MAX_LINES);
    let description = note_text(look, entry.shown_description().to_owned(), false)
        .key(format!("integration-{}-description", entry.id))
        .wrap_anywhere()
        .max_lines(usize::from(DESCRIPTION_MAX_LINES));
    let mut copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(name.clone())
                .font(fonts::title(look))
                .color(c.text_base)
                .wrap(),
        )
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .min_h(description_min_h)
                .child(description),
        );
    if row_data.status == Status::NotInstalled
        && let Some(message) = state.row_messages.get(&entry.id)
    {
        copy = copy.child(
            note_text(look, message.clone(), true)
                .key(format!("integration-{}-card-message", entry.id)),
        );
    }
    if row_data.status == Status::NotInstalled && !entry.supported {
        copy = copy.child(
            note_text(
                look,
                tr("Update Strata to install this integration."),
                false,
            )
            .key(format!("integration-{}-unsupported", entry.id)),
        );
    }
    let trailing = card_trailing(look, state, row_data, &name);
    let logo = logo_tile(look, row_data.logo.as_ref(), entry.category);
    let body = catalog_card_body(look, (logo, copy, trailing), (pad, card.stacked));
    col()
        .key(format!("integration-{}-card", entry.id))
        .w_full()
        .min_w(0.0)
        .radius(look.round(10.0))
        .fill(card_surface(look))
        .border(1.0, panel_border(look))
        .border_layout()
        .child(body)
        .child(requirements_section(
            look,
            state,
            (&entry.id, &name),
            compact,
        ))
}

fn catalog_card_body(
    look: &Look,
    (logo, copy, trailing): (El, El, El),
    (pad, narrow): (f32, bool),
) -> El {
    if narrow {
        return col()
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .gap(look.space.sm)
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(12.0)
                    .items_start()
                    .child(logo)
                    .child(copy),
            )
            .child(row().w_full().min_w(0.0).justify_end().child(trailing));
    }
    row()
        .w_full()
        .min_w(0.0)
        .padding(pad)
        .gap(12.0)
        .items_start()
        .child(logo)
        .child(copy)
        .child(trailing)
}

fn card_trailing(look: &Look, state: &IntegrationsState, row_data: &CatalogRow, name: &str) -> El {
    let entry = &row_data.entry;
    if row_data.status == Status::NotInstalled {
        let entry_clone = entry.clone();
        return icon_label_button(
            look,
            IconLabelButton {
                key: install_key(&entry.id),
                icon: IconName::Downloads,
                label: tr("Install"),
                accessible: rust_i18n::t!("Install %{name}", name = name).into_owned(),
                disabled: !entry.supported || state.busy.contains_key(&entry.id),
                on_press: Rc::new(move |app, tx| install_entry(app, entry_clone.clone(), tx)),
            },
        );
    }
    installed_label(look, format!("integration-{}-installed", entry.id))
}

pub(in crate::settings_dialog) fn installed_label(look: &Look, key: String) -> El {
    let c = &look.kit.c;
    let action_min_h = 28.0_f32.max(typography::line_of(look.kit.ty.ui) + 8.0);
    row()
        .key(key)
        .min_h(action_min_h)
        .gap(6.0)
        .items_center()
        .child(
            icon(look.icon(IconName::Check), fonts::icon_size(look, 14.0))
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .child(
            text(tr("Installed"))
                .font(fonts::caption(look))
                .color(c.text_accent),
        )
}

fn requirements_section(
    look: &Look,
    state: &IntegrationsState,
    (id, name): (&str, &str),
    compact: bool,
) -> El {
    let results = state.requirements.get(id).map(Vec::as_slice);
    let expanded = state.expanded.contains(id);
    let mut section = col().w_full().min_w(0.0).child(requirements_toggle(
        look,
        (id, name),
        results,
        (expanded, compact),
    ));
    if expanded {
        section = section.child(requirements_details(look, state, (id, compact), results));
    }
    section
}

const TOGGLE_CONTENT_MIN: f32 = 24.0;

fn requirements_toggle(
    look: &Look,
    (id, name): (&str, &str),
    results: Option<&[RequirementResult]>,
    (expanded, compact): (bool, bool),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let met = results.map(|items| items.iter().all(|item| item.satisfied));
    let (title, accessible) = if expanded {
        (
            tr("Hide requirements"),
            rust_i18n::t!("Hide requirements for %{name}", name = name),
        )
    } else {
        (
            tr("Requirements"),
            rust_i18n::t!("Requirements for %{name}", name = name),
        )
    };
    let chevron = if expanded {
        IconName::ChevronUp
    } else {
        IconName::ChevronDown
    };
    let pad_y = if compact { 10.0 } else { 12.0 };
    let mut heading = row()
        .w_full()
        .min_w(0.0)
        // GTK's button keeps a 24 px content box; the top rule is laid out with it.
        .min_h(TOGGLE_CONTENT_MIN + 2.0 * pad_y + 1.0)
        .px(if compact { 10.0 } else { 18.0 })
        .py(pad_y)
        .gap(6.0)
        .items_center()
        .child(
            text(title)
                .font(fonts::description(look))
                .color(c.text_muted)
                .a11y_hidden(),
        );
    heading = heading.children(met.map(|met| requirements_glyph(look, met)));
    let chevron = fonts::glyph(look, chevron, 14.0).color(kit.alpha(c.icon_accent, 0.65));
    heading = heading.child(el().grow(1.0)).child(chevron);
    let toggle_id = id.to_owned();
    let mut btn = heading
        .role("button")
        .label(accessible.into_owned())
        .expanded(expanded)
        .border_sides([1.0, 0.0, 0.0, 0.0], panel_border(look))
        .border_layout()
        .fill(Color::TRANSPARENT)
        .hover_fill(kit.alpha(c.bg_accent, 0.08))
        .focusable(true)
        .focus_ring(2.0, -2.0, kit.alpha(c.border_focus, 0.50))
        .cursor(Cursor::Pointer)
        .on_press(move |app: &mut App| toggle_requirements(app, toggle_id.clone()));
    if let Some(met) = met {
        btn = btn.description(tr(if met {
            "All requirements are met."
        } else {
            "Some requirements are missing."
        }));
    }
    buttons::on_return(format!("integration-{id}-requirements"), btn)
}

fn requirements_details(
    look: &Look,
    state: &IntegrationsState,
    (id, compact): (&str, bool),
    results: Option<&[RequirementResult]>,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let pad = if compact { 10.0 } else { 18.0 };
    let mut chips = row()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(
            text(tr("Requires:"))
                .font(fonts::description(look))
                .color(c.text_muted),
        );
    let Some(results) = results else {
        chips = chips.child(
            text(tr("Checking…"))
                .font(fonts::description(look))
                .color(c.text_muted),
        );
        return col()
            .key(format!("integration-{id}-requirements-details"))
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .gap(10.0)
            .child(chips);
    };
    let mut hints = Vec::new();
    for (idx, result) in results.iter().enumerate() {
        chips = chips.child(requirement_chip(look, id, idx, result));
        if !result.satisfied
            && let Some(command) = result.requirement.install_command(state.manager)
            && !hints.contains(&command)
        {
            hints.push(command);
        }
    }
    let mut container = col()
        .key(format!("integration-{id}-requirements-details"))
        .w_full()
        .min_w(0.0)
        .padding(pad)
        .gap(10.0)
        .child(chips);
    for (idx, command) in hints.into_iter().enumerate() {
        container = container.child(install_hint_block(look, state, (id, idx), command));
    }
    container
}

fn requirement_chip(look: &Look, id: &str, idx: usize, result: &RequirementResult) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (glyph, icon_color, text_color, status) = if result.satisfied {
        (IconName::Success, c.icon_accent, c.text_muted, "Available")
    } else {
        (IconName::CircleX, c.danger.icon, c.danger.fg, "Missing")
    };
    let name = result.requirement.label();
    let accessible =
        rust_i18n::t!("%{label}: %{value}", label = name, value = tr(status)).into_owned();
    row()
        .key(format!("integration-{id}-req-{idx}"))
        .gap(4.0)
        .items_center()
        .child(
            icon(look.icon(glyph), fonts::icon_size(look, 14.0))
                .color(icon_color)
                .a11y_hidden(),
        )
        .child(
            text(name.to_owned())
                .label(accessible)
                .font(fonts::description(look))
                .color(text_color),
        )
}

fn install_hint_block(
    look: &Look,
    state: &IntegrationsState,
    (id, idx): (&str, usize),
    command: String,
) -> El {
    let cmd_key = (id.to_owned(), idx);
    let copied = state
        .copied_command
        .as_ref()
        .is_some_and(|(who, _)| who == &cmd_key);
    let run_key = cmd_key.clone();
    let run_cmd = command.clone();
    let copy_key = cmd_key.clone();
    let copy_cmd = command.clone();
    let box_el = command_box(
        look,
        CommandBoxSpec {
            key: format!("integration-{id}-fix-{idx}"),
            run_key: format!("integration-{id}-run-cmd-{idx}"),
            copy_key: format!("integration-{id}-copy-cmd-{idx}"),
            command,
            copied,
            on_run: Rc::new(move |app, _| run_command(app, run_key.clone(), &run_cmd)),
            on_copy: Rc::new(move |app, tx| copy_command(app, copy_key.clone(), &copy_cmd, tx)),
        },
    );
    let mut block = col()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(note_text(
            look,
            tr("Install missing dependencies with:"),
            false,
        ))
        .child(box_el);
    if let Some(status) = state.terminal_status.get(&cmd_key) {
        let (message, is_error) = match status {
            Ok(msg) => (msg.clone(), false),
            Err(err) => (err.clone(), true),
        };
        block = block.child(
            note_text(look, message, is_error).key(format!("integration-{id}-cmd-status-{idx}")),
        );
    }
    block
}

fn category_label(category: Category) -> &'static str {
    match category {
        Category::Cloud => "Cloud",
        Category::Devices => "Devices",
        Category::VersionControl => "Version control",
        Category::Other => "Other",
    }
}
