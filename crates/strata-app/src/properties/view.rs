// SPDX-License-Identifier: MIT

use rune::{Color, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Spinner};
use strata_components::controls::form_check::FormCheck;
use strata_components::dialog::{
    Focus, MESSAGE_WIDTH, StrataDialog, Tone, WIDTH, keep_words_whole, tool_action_width,
};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::{
    Dialog, Notice, Selection, Single,
    actions::{self, PinAction},
    close_notice, dismiss, drive_space, items, media,
    permissions::{self, BitSpec, GROUPS, GroupSpec},
    rows::{self, DetailRow, PAD_X, SECTION_GAP},
};
use crate::{App, clipboard::paths::is_trash, raw_details, sidebar::PinState, slots::Frame};

const LABEL_WIDTH: f32 = 128.0;
/// A permission bit's box (`.properties-permission-bit`), its border included.
const BIT_WIDTH: f32 = 30.0;
const BIT_HEIGHT: f32 = 24.0;
const BIT_RADIUS: f32 = 4.0;
/// The gap between a permission row's parts, and their least widths.
const PERMISSION_GAP: f32 = 6.0;
const PERMISSION_TITLE_W: f32 = 48.0;
const PERMISSION_IDENTITY_W: f32 = 72.0;
/// GTK's `.properties-content` floor on the dialog's width, inside its border.
const MIN_INNER_WIDTH: f32 = 382.0;

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.properties;
    match &state.dialog {
        Some(Dialog::Single(single)) => build_single(app, single, state.open, frame),
        Some(Dialog::Selection(selection)) => {
            build_selection(&app.look, selection, state.open, frame);
        }
        None => {}
    }
    if let Some(notice) = &state.notice {
        build_notice(&app.look, notice, state.notice_open, frame);
    }
    None
}

fn build_single(app: &App, single: &Single, open: bool, frame: &mut Frame<'_, App>) {
    let look = &app.look;
    let key = format!("properties-{}", single.generation);
    let interactive = !app.browser.is_chooser_mode();
    let pin_state = app.sidebar.pin_state(&single.location);
    let mut dialog = StrataDialog::new(&key, single.name.clone(), dismiss)
        .open(open)
        .title_elide_middle(true)
        .subtitle(single.subtitle.clone())
        .expose_subtitle(true)
        .entry_icon(single.header_icon.clone())
        .default_button(false)
        .initial_focus(Focus::Close)
        .close_label(tr("Close dialog"))
        .flush_body(true)
        .tool_actions(true)
        .child(general_section(look, &key, single, pin_state));
    let drive = drive_space::meter_section(look, &key, single.drive_space);
    for section in drive
        .into_iter()
        .chain(media_section(look, &key, &single.media))
    {
        dialog = dialog.child(section);
    }
    let labels = action_labels(single, interactive, pin_state);
    let width = natural_width(look, single, &labels);
    let compact = use_compact_executable_label(look, app.window_size(), width);
    dialog = dialog.child(permissions_section(look, &key, single, compact));
    if interactive {
        dialog = dialog
            .action_tx("open", tr("Open"), actions::open_clicked)
            .action_icon("open", IconName::Open);
    }
    if !is_trash(&single.location) {
        dialog = dialog
            .action_tx("rename", tr("Rename"), actions::rename_clicked)
            .action_enabled(
                "rename",
                single.entry.is_some() && single.rename_depth.is_some(),
            )
            .action_icon("rename", IconName::Rename);
    }
    if interactive
        && let Some(pin) = actions::pin_action_for(&single.location, single.is_directory, pin_state)
    {
        let handler: fn(&mut App) = match pin {
            PinAction::Pin => actions::pin_clicked,
            PinAction::Unpin => actions::unpin_clicked,
        };
        dialog = dialog
            .action("pin", tr(pin.label()), handler)
            .action_icon("pin", IconName::Pin);
    }
    let copy_label = tr(if single.copied { "Copied" } else { "Copy path" });
    dialog
        .action("copy-path", copy_label, actions::copy_path_clicked)
        .action_icon("copy-path", IconName::Copy)
        .width(width)
        .build(look, frame.layer);
}

fn action_labels(single: &Single, interactive: bool, pin_state: PinState) -> Vec<String> {
    let mut labels = Vec::new();
    if interactive {
        labels.push(tr("Open"));
    }
    if !is_trash(&single.location) {
        labels.push(tr("Rename"));
    }
    if interactive
        && let Some(pin) = actions::pin_action_for(&single.location, single.is_directory, pin_state)
    {
        labels.push(tr(pin.label()));
    }
    labels.push(tr(if single.copied { "Copied" } else { "Copy path" }));
    labels
}

/// GTK sized the dialog to its header, its buttons and its executable check, whichever is
/// widest; its rows' values are cut to fit rather than widening it.
fn natural_width(look: &Look, single: &Single, labels: &[String]) -> f32 {
    let button = labels
        .iter()
        .map(|label| tool_action_width(look, label))
        .fold(0.0, f32::max);
    let gaps = 8.0 * labels.len().saturating_sub(1) as f32;
    let footer = button * labels.len() as f32 + gaps;
    let executable = if single.is_directory {
        0.0
    } else {
        FormCheck::<App>::label_offset()
            + rune::text::measure(
                &tr("Allow executing file as a program (+x)"),
                &[],
                rows::font(look, 1.0, look.kit.ty.ui.weight),
                None,
            )
            .0
            .ceil()
    };
    let inner = (footer.max(executable) + 2.0 * PAD_X).max(MIN_INNER_WIDTH);
    (inner + 2.0).min(WIDTH.max(MESSAGE_WIDTH) * 2.0)
}

fn build_selection(look: &Look, selection: &Selection, open: bool, frame: &mut Frame<'_, App>) {
    let key = format!("properties-selection-{}", selection.generation);
    let size_suffix = selection.spinning.then(|| {
        spinner_el(
            look,
            format!("{key}-spinner"),
            tr("Calculating selection size"),
        )
    });
    let warning = selection
        .warning
        .as_deref()
        .map(|msg| warning_el(look, format!("{key}-warning"), msg));
    let details = rows::details(
        look,
        format!("{key}-details"),
        vec![
            DetailRow::new(&tr("SIZE"), &selection.size)
                .maybe_suffix(size_suffix)
                .build(look),
            DetailRow::new(&tr("CONTAINS"), &selection.contains)
                .maybe_suffix(warning)
                .build(look),
        ],
    );
    StrataDialog::new(&key, selection.title.clone(), dismiss)
        .open(open)
        .subtitle(tr("Selection"))
        .expose_subtitle(true)
        .icon(IconName::Info)
        .default_button(false)
        .initial_focus(Focus::Close)
        .close_label(tr("Close dialog"))
        .flush_body(true)
        .child(details)
        .child(items::section(look, &key, &selection.items))
        .build(look, frame.layer);
}

fn build_notice(look: &Look, notice: &Notice, open: bool, frame: &mut Frame<'_, App>) {
    StrataDialog::new(
        format!("properties-notice-{}", notice.generation),
        notice.title.clone(),
        close_notice,
    )
    .open(open)
    .stacked(true)
    .icon(IconName::Close)
    .tone(Tone::Danger)
    .subtitle(tr("The operation could not be completed"))
    .message(notice.message.clone())
    .primary(tr("Close"), close_notice)
    .initial_focus(Focus::Primary)
    .close_label(tr("Close dialog"))
    .width(MESSAGE_WIDTH)
    .build(look, frame.layer);
}

fn media_section(look: &Look, key: &str, section: &media::Section) -> Option<El> {
    match section {
        media::Section::None => None,
        media::Section::Media(list) => {
            let lines = list
                .iter()
                .map(|(heading, value)| {
                    DetailRow::new(&tr(heading), value)
                        .selectable(true)
                        .build(look)
                })
                .collect();
            Some(
                rows::details(look, format!("{key}-media-rows"), lines)
                    .key(format!("{key}-media"))
                    .mt(SECTION_GAP),
            )
        }
        media::Section::Raw(list) => Some(
            col()
                .key(format!("{key}-media"))
                .w_full()
                .mt(SECTION_GAP)
                .pt(8.0)
                .pb(10.0)
                .px(PAD_X)
                .child(raw_details::section_el(
                    look,
                    &format!("{key}-raw-rows"),
                    list,
                    LABEL_WIDTH,
                )),
        ),
    }
}

fn general_section(look: &Look, key: &str, single: &Single, pin_state: PinState) -> El {
    let compact = actions::compact_display_path(&single.location);
    let full = single.location.display_path();
    let size_suffix = single.spinning.then(|| {
        spinner_el(
            look,
            format!("{key}-spinner"),
            tr("Calculating folder size"),
        )
    });
    let mut lines = vec![
        DetailRow::new(&tr("LOCATION"), &compact)
            .description(&full)
            .build(look),
        DetailRow::new(&tr("SIZE"), &single.size)
            .maybe_suffix(size_suffix)
            .build(look),
    ];
    if let Some(contains) = &single.contains {
        let warning = single
            .warning
            .as_deref()
            .map(|msg| warning_el(look, format!("{key}-warning"), msg));
        lines.push(
            DetailRow::new(&tr("CONTAINS"), contains)
                .maybe_suffix(warning)
                .build(look),
        );
    }
    if let Some(space) = single.drive_space {
        lines.push(DetailRow::new(&tr("FREE SPACE"), &space.free_text()).build(look));
    }
    let pinned = tr(if pin_state == PinState::Pinned {
        "Yes"
    } else {
        "No"
    });
    lines.extend([
        DetailRow::new(&tr("MODIFIED"), &single.modified).build(look),
        DetailRow::new(&tr("OPENS WITH"), &single.opens_with).build(look),
        DetailRow::new(&tr("HIDDEN"), &single.hidden).build(look),
        DetailRow::new(&tr("properties.pinned"), &pinned).build(look),
    ]);
    rows::details(look, format!("{key}-general"), lines)
}

pub(super) fn spinner_el(look: &Look, key: String, label: String) -> El {
    el().key(key).role("progressbar").label(label).child(
        Spinner::new()
            .size(look.icon_size.sm)
            .build(&look.kit)
            .a11y_hidden(),
    )
}

fn warning_el(look: &Look, key: String, message: &str) -> El {
    let size = look.icon_size.md;
    el().key(key)
        .role("image")
        .size(size, size)
        .focusable(true)
        .label(message.to_owned())
        .help(message.to_owned())
        .center()
        .child(
            icon(look.icon(IconName::Warning), size)
                .color(look.kit.c.warning.icon)
                .a11y_hidden(),
        )
}

/// GTK swapped in the short executable label once the window could not hold the dialog.
fn use_compact_executable_label(look: &Look, window_size: Option<(i32, i32)>, width: f32) -> bool {
    window_size.is_some_and(|(window, _)| window as f32 - look.space.lg * 2.0 < width)
}

fn permissions_section(look: &Look, key: &str, single: &Single, compact: bool) -> El {
    let kit = &look.kit;
    let editor = &single.permissions;
    let mode_text = editor.mode_text();
    let header = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(keep_words_whole(&tr("PERMISSIONS")))
                .label(tr("PERMISSIONS"))
                .font(rows::label_font(look))
                .color(kit.c.text_muted)
                .grow(1.0),
        )
        .child(
            text(mode_text.clone())
                .label(mode_text)
                .font(rows::label_font(look))
                .color(kit.c.text_muted),
        );
    let mut section = col()
        .key(format!("{key}-permissions"))
        .w_full()
        .gap(8.0)
        .mt(SECTION_GAP)
        .pt(12.0)
        .pb(14.0)
        .px(PAD_X)
        .border_sides([1.0, 0.0, 0.0, 0.0], rows::rule(look))
        .border_layout()
        .child(header);
    for group in &GROUPS {
        section = section.child(permission_group_row(look, key, editor, group));
    }
    if !single.is_directory {
        let executable = editor.mode.is_some_and(|mode| mode & 0o111 != 0);
        let full_label = tr("Allow executing file as a program (+x)");
        let visible_label = if compact {
            tr("Executable (+x)")
        } else {
            full_label.clone()
        };
        section = section.child(
            FormCheck::new(executable, visible_label)
                .accessible_label(full_label)
                .solid(true)
                .disabled(!editor.sensitive())
                .on_toggle_tx(|app: &mut App, _| permissions::toggle_executable(app))
                .build(look)
                .key(format!("{key}-executable"))
                .mt(4.0),
        );
    }
    section
}

fn permission_group_row(
    look: &Look,
    key: &str,
    editor: &permissions::Editor,
    group: &GroupSpec,
) -> El {
    let kit = &look.kit;
    let title = tr(group.title);
    let identity = editor.identity(group.id).to_owned();
    let mut line = row()
        .key(format!("{key}-perm-{}", group.id))
        .w_full()
        .min_h(BIT_HEIGHT)
        .gap(PERMISSION_GAP)
        .center_y()
        .child(
            text(keep_words_whole(&title))
                .label(title)
                .font(rows::font(look, 1.0, look.kit.ty.ui.weight))
                .color(kit.c.text_base)
                .min_w(PERMISSION_TITLE_W),
        )
        .child(
            text(identity.clone())
                .label(identity)
                .font(rows::font(look, 0.82, look.kit.ty.ui.weight))
                .color(kit.c.text_muted)
                .min_w(PERMISSION_IDENTITY_W)
                .truncate(),
        )
        .child(el().grow(1.0));
    for bit in &group.bits {
        line = line.child(permission_bit_button(look, key, editor, bit));
    }
    line
}

/// `.properties-permission-bit`: an outlined box, accent-bordered over the highlight when set.
fn permission_bit_button(
    look: &Look,
    key: &str,
    editor: &permissions::Editor,
    bit: &BitSpec,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let enabled = editor.mode.is_some_and(|mode| mode & bit.mask != 0);
    let sensitive = editor.sensitive();
    let glyph = if enabled { bit.glyph } else { "—" };
    let (fill, border, ink) = if enabled {
        let highlight = look.fill.highlight;
        (
            kit.alpha(highlight, highlight.a * 0.48),
            c.border_active,
            c.text_accent,
        )
    } else {
        (
            Color::TRANSPARENT,
            kit.alpha(c.std_border, c.std_border.a * 0.34),
            c.text_muted,
        )
    };
    let hover_ink = if enabled { c.text_accent } else { c.text_base };
    let ui = rows::font(look, 1.0, look.kit.ty.ui.weight);
    let mask = bit.mask;
    let built = Button::new(tr(bit.label))
        .variant(ButtonVariant::Ghost)
        .disabled(!sensitive)
        .label_with(move |_, _| {
            text(glyph)
                .font(ui)
                .color(ink)
                .group_color(hover_ink)
                .a11y_hidden()
        })
        .on_press(move |app: &mut App| permissions::toggle_bit(app, mask))
        .build(kit)
        .key(format!("{key}-bit-{}", bit.id))
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .size(BIT_WIDTH, BIT_HEIGHT)
        .padding(0.0)
        .radius(look.round(BIT_RADIUS))
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .checked(enabled)
        .description(tr(bit.description));
    if !sensitive {
        return built.opacity(0.58);
    }
    built
        .hover_group()
        .hover_fill(kit.alpha(c.bg_accent, 0.12))
        .hover_border(c.border_active)
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .press_border(c.border_active)
}
