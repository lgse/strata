// SPDX-License-Identifier: MIT

use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use rune::{
    Color, El, HasPopup, KeyEvent, LineCap, LiveRegion, Shape, Tx, canvas, col, el, icon, row,
    text, text_input,
};
use rune_kit::{IconButton, IconButtonVariant, Placement, Spinner};
use strata_components::{
    controls::form_check::FormCheck,
    dialog::{
        Focus, MESSAGE_WIDTH, StrataDialog, Tone, confirm_button,
        form::{self, EntryState},
        outline_button,
    },
    suggestions::{SuggestionList, option_key},
};
use strata_core::i18n::{list, tr};
use strata_desktop::keys::{
    self, Keys as KeyLabels, Map,
    bindings::{CHOOSE_FOLDER, ENTER, ESCAPE_ANY_SHIFT, OPEN, RENAME},
    label_in_map,
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    ChooserPrompt, NAME_KEY, accept,
    download::DownloadProgress,
    image_conversion,
    options::ChoiceControl,
    select::{IndexedSelect, SelectHandlers, build_indexed_select},
    state::{self, ActiveChooser},
    suggest,
};
use crate::{
    App, buttons,
    commands::{self, Situation},
    location::labels::with_keys,
    portal::{ChooserKind, DestinationCheck},
    shell,
};

const ACCEPT_KEY: &str = "chooser-accept";
const CANCEL_KEY: &str = "chooser-cancel";
const DOWNLOAD_CANCEL_KEY: &str = "chooser-download-cancel";
const DOWNLOAD_RING_SIZE: f32 = 20.0;
const DOWNLOAD_RING_STROKE: f32 = 2.0;
const DOWNLOAD_RING_RADIUS: f32 = (DOWNLOAD_RING_SIZE - 3.0) / 2.0;
const DOWNLOAD_RING_CENTER: f32 = DOWNLOAD_RING_SIZE / 2.0;
const DOWNLOAD_RING_TRACK_OPACITY: f32 = 0.2;
const DOWNLOAD_RING_SEGMENTS: u16 = 48;
const FILTER_KEY: &str = "chooser-filter";
/// The Name field's frame, which its suggestions hang from.
const NAME_FRAME_KEY: &str = "chooser-name-frame";
const READ_ONLY_KEY: &str = "chooser-read-only";
/// GTK's `.chooser-details` and `.chooser-actions` side padding.
const PAD_X: f32 = 16.0;
const DETAILS_PAD_Y: f32 = 12.0;
const DETAILS_GAP: f32 = 8.0;
const ACTIONS_PAD_Y: f32 = 10.0;
const ACTIONS_GAP: f32 = 8.0;
/// GTK's options flow box: 16 px between options, 6 px between their rows.
const OPTIONS_GAP: f32 = 16.0;
const OPTIONS_ROW_GAP: f32 = 6.0;
/// The gap between a labelled row's label and its control.
const LABEL_GAP: f32 = 10.0;

fn choice_key(idx: usize, id: &str) -> String {
    format!("chooser-choice-{idx}-{id}")
}

/// The request's visible option controls in layout order, matching their rendered focus keys.
pub(super) fn option_focus_keys(active: &ActiveChooser) -> Vec<String> {
    let mut keys = Vec::new();
    if !active.filters.is_empty() {
        keys.push(format!("{FILTER_KEY}-trigger"));
    }
    for (idx, choice) in active.choices.iter().enumerate() {
        match choice {
            ChoiceControl::Boolean { id, .. } => keys.push(choice_key(idx, id)),
            ChoiceControl::Select { id, .. } => {
                keys.push(format!("{}-trigger", choice_key(idx, id)));
            }
        }
    }
    if active.read_only.is_some() {
        keys.push(READ_ONLY_KEY.to_owned());
    }
    keys
}

pub(crate) fn build_footer(app: &App, frame: &mut crate::slots::Frame<'_, App>) -> Option<El> {
    let active = app.chooser.active.as_ref()?;
    let look = &app.look;
    let details = build_details(active, look, frame.layer);
    if name_suggestions_open(active) {
        build_name_suggestions(active, look, frame);
    }
    let actions = build_actions(active, look, shell::preferences(app).tenxer_mode);
    Some(
        col()
            .key("chooser-footer")
            .w_full()
            .fill(look.kit.c.bg_deep)
            .children(details)
            .child(actions),
    )
}

fn build_details(active: &ActiveChooser, look: &Look, layer: &mut Vec<El>) -> Option<El> {
    let name_or_files = build_name_or_files(active, look);
    let options = build_options(active, look, layer);
    if name_or_files.is_none() && options.is_empty() {
        return None;
    }
    let mut details = col()
        .key("chooser-details")
        .w_full()
        .px(PAD_X)
        .py(DETAILS_PAD_Y)
        .gap(DETAILS_GAP)
        .border_sides([1.0, 0.0, 0.0, 0.0], rule(look, 0.6));
    if let Some(first) = name_or_files {
        details = details.child(first);
    }
    if !options.is_empty() {
        details = details.child(
            row()
                .key("chooser-options")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(OPTIONS_ROW_GAP)
                .children(
                    options
                        .into_iter()
                        .map(|option| option.mr(OPTIONS_GAP - OPTIONS_ROW_GAP)),
                ),
        );
    }
    Some(details)
}

/// GTK's chooser rules: the border at `alpha` over the surface.
fn rule(look: &Look, alpha: f32) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * alpha)
}

fn build_name_or_files(active: &ActiveChooser, look: &Look) -> Option<El> {
    if active.has_name {
        return Some(labeled_row(
            look,
            &tr("Name"),
            build_name_input(active, look),
        ));
    }
    let ChooserKind::SaveFiles { names } = &active.request.kind else {
        return None;
    };
    let joined = list(names.iter().map(|name| name.to_string_lossy().into_owned()));
    let files = text(joined.clone())
        .key("chooser-save-files")
        .label(joined.clone())
        .description(joined)
        .font(look.kit.ty.ui)
        .color(look.kit.c.text_muted)
        .grow(1.0)
        .shrink()
        .truncate();
    Some(labeled_row(look, &tr("Files"), files))
}

fn name_suggestions_open(active: &ActiveChooser) -> bool {
    active.has_name && active.name.focused && active.suggestions.is_open()
}

/// The typed name's suggestions. They open upwards: the footer is the window's bottom edge.
fn build_name_suggestions(
    active: &ActiveChooser,
    look: &Look,
    frame: &mut crate::slots::Frame<'_, App>,
) {
    let width = frame.cx.layout(NAME_FRAME_KEY).map_or(0.0, |rect| rect[2]);
    SuggestionList::new(
        NAME_KEY,
        NAME_FRAME_KEY,
        active.suggestions.model(),
        suggest::choose,
    )
    .label(tr("Name"))
    .placement(Placement::TopStart)
    .width(width)
    .build(look, frame.layer);
}

fn build_name_input(active: &ActiveChooser, look: &Look) -> El {
    let kit = &look.kit;
    let invalid = active.name_error.is_some();
    let suggesting = name_suggestions_open(active);
    let ink = if invalid && kit.invalid_text {
        kit.c.danger.fg
    } else {
        kit.c.text_base
    };
    let mut input = text_input(&active.name, form::entry_font(look))
        .single_line()
        // Our file-drop shim owns the Wayland data device. A second device for text
        // drags can reject the sidebar’s offer after the shim has accepted it.
        .drag_selection(false)
        .accepts_text_drop(false)
        .key(NAME_KEY)
        .label(tr("Name"))
        .placeholder(active.name_placeholder.clone(), kit.c.text_faint)
        .color(ink)
        .caret(kit.c.bg_accent, kit.c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .has_popup(HasPopup::Listbox)
        .expanded(suggesting)
        .on_edit(|app: &mut App| &mut app.chooser.active.as_mut().expect("chooser name edit").name)
        .on_input_change(|app: &mut App, _: &mut Tx| {
            state::name_changed(app);
            suggest::edited(app);
        })
        .on_input_selection(|app: &mut App, _: &mut Tx| suggest::caret_moved(app))
        .chain_on_focus_change(|app: &mut App, focused, _: &mut Tx| {
            if !focused {
                suggest::blurred(app);
            }
        })
        .on_input_key(on_name_key);
    if let Some(error) = &active.name_error {
        input = input.description(error.clone());
    }
    if suggesting {
        let highlighted = active.suggestions.model().highlighted();
        input = input
            .controls(format!("{NAME_KEY}-suggestions"))
            .active_descendant(highlighted.map_or_else(String::new, |i| option_key(NAME_KEY, i)));
    }
    let inner = row()
        .key(NAME_FRAME_KEY)
        .items_center()
        .min_w(0.0)
        .child(input);
    let state = EntryState {
        focused: active.name.focused,
        invalid,
        disabled: false,
    };
    form::entry_frame(look, inner, state)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

fn on_name_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_composing_name(app) {
        return false;
    }
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    if suggest::key(app, &press, tx) || super::keys::name_tab(app, &press, &at, tx) {
        return true;
    }
    let action: fn(&mut App, &mut Tx) = if press.is(ENTER) {
        accept::accept
    } else if press.is(ESCAPE_ANY_SHIFT) {
        super::keys::escape_name
    } else {
        return false;
    };
    if !tx.key_repeat() {
        action(app, tx);
    }
    true
}

fn is_composing_name(app: &App) -> bool {
    app.chooser
        .active
        .as_ref()
        .is_some_and(|active| active.name.is_composing())
}

fn build_options(active: &ActiveChooser, look: &Look, layer: &mut Vec<El>) -> Vec<El> {
    let mut items = Vec::new();
    if let Some(filter_el) = build_filter_select(active, look, layer) {
        items.push(filter_el);
    }
    for (idx, choice) in active.choices.iter().enumerate() {
        items.push(build_choice_control(idx, choice, look, layer));
    }
    if let Some(read_only) = active.read_only {
        let label = tr("Open files read-only");
        let check = FormCheck::new(read_only, label)
            .on_toggle(|app: &mut App| {
                if let Some(active) = app.chooser.active.as_mut()
                    && let Some(flag) = active.read_only.as_mut()
                {
                    *flag = !*flag;
                }
            })
            .build(look)
            .key(READ_ONLY_KEY);
        items.push(check);
    }
    items
}

fn build_filter_select(active: &ActiveChooser, look: &Look, layer: &mut Vec<El>) -> Option<El> {
    if active.filters.is_empty() {
        return None;
    }
    let labels: Vec<String> = active
        .filters
        .iter()
        .map(|f| f.portal.label.clone())
        .collect();
    let filter_title = tr("chooser.filter");
    let select = build_indexed_select(
        IndexedSelect {
            key: FILTER_KEY.to_owned(),
            label: filter_title.clone(),
            width: 200.0,
            options: &labels,
            selected: active.filter_selected,
            open: active.filter_open,
        },
        SelectHandlers {
            on_toggle: Box::new(|app: &mut App| {
                if let Some(active) = app.chooser.active.as_mut() {
                    let next = !active.filter_open;
                    active.dismiss_dropdown();
                    active.filter_open = next;
                }
            }),
            on_close: Rc::new(|app: &mut App| {
                if let Some(active) = app.chooser.active.as_mut() {
                    active.filter_open = false;
                }
            }),
            on_choose: Rc::new(super::choose_filter),
        },
        &look.kit,
        layer,
    );
    Some(labeled_row(look, &filter_title, select))
}

fn build_choice_control(
    idx: usize,
    choice: &ChoiceControl,
    look: &Look,
    layer: &mut Vec<El>,
) -> El {
    match choice {
        ChoiceControl::Boolean {
            id, label, checked, ..
        } => build_choice_check(idx, (id, label, *checked), look),
        ChoiceControl::Select {
            id,
            label,
            options,
            selected,
            open,
        } => {
            let labels: Vec<String> = options.iter().map(|(_, text)| text.clone()).collect();
            let select = build_indexed_select(
                IndexedSelect {
                    key: choice_key(idx, id),
                    label: label.clone(),
                    width: 180.0,
                    options: &labels,
                    selected: Some(*selected),
                    open: *open,
                },
                SelectHandlers {
                    on_toggle: Box::new(move |app: &mut App| {
                        if let Some(active) = app.chooser.active.as_mut() {
                            active.toggle_choice_list(idx);
                        }
                    }),
                    on_close: Rc::new(move |app: &mut App| {
                        if let Some(choice) = choice_at(app, idx) {
                            choice.set_open(false);
                        }
                    }),
                    on_choose: Rc::new(move |app: &mut App, option_idx: usize, _tx: &mut Tx| {
                        if let Some(choice) = choice_at(app, idx) {
                            choice.choose_index(option_idx);
                        }
                    }),
                },
                &look.kit,
                layer,
            );
            labeled_row(look, label, select)
        }
    }
}

fn choice_at(app: &mut App, idx: usize) -> Option<&mut ChoiceControl> {
    app.chooser.active.as_mut()?.choice_mut(idx)
}

fn build_choice_check(idx: usize, (id, label, checked): (&str, &str, bool), look: &Look) -> El {
    FormCheck::new(checked, label.to_owned())
        .on_toggle(move |app: &mut App| {
            if let Some(choice) = choice_at(app, idx) {
                choice.toggle_checked();
            }
        })
        .build(look)
        .key(choice_key(idx, id))
}

fn labeled_row(look: &Look, title: &str, control: El) -> El {
    row()
        .items_center()
        .gap(LABEL_GAP)
        .child(
            text(title.to_owned())
                .label(title.to_owned())
                .description(title.to_owned())
                .font(form::font(look, 0.82))
                .color(look.kit.c.text_muted)
                .truncate()
                .shrink(),
        )
        .child(control)
}

fn build_actions(active: &ActiveChooser, look: &Look, tenxer: bool) -> El {
    let status = build_action_status(active, look, tenxer);
    let cancel = buttons::on_return(
        CANCEL_KEY.to_owned(),
        outline_button(look, tr("Cancel"), |app: &mut App, tx: &mut Tx| {
            accept::cancel(app, tx);
        })
        .key(CANCEL_KEY),
    );
    let accept_label = mnemonic_stripped(&active.request.accept_label);
    let on_accept = active.accept_sensitive.then_some(accept::accept);
    let mut accept = confirm_button(look, accept_label, on_accept)
        .key(ACCEPT_KEY)
        .default_button();
    if matches!(
        &active.request.kind,
        ChooserKind::Open {
            directory: true,
            ..
        }
    ) {
        let desc = with_keys(
            "Select folder (%{keys})",
            Some("Select folder"),
            KeyLabels::One(CHOOSE_FOLDER.shown()),
        );
        accept = accept.description(desc);
    }
    let accept = if active.accept_sensitive {
        buttons::on_return(ACCEPT_KEY.to_owned(), accept)
    } else {
        accept
    };
    row()
        .key("chooser-actions")
        .w_full()
        .px(PAD_X)
        .py(ACTIONS_PAD_Y)
        .gap(ACTIONS_GAP)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], rule(look, 0.35))
        .child(status)
        .child(cancel)
        .child(accept)
}

fn build_action_status(active: &ActiveChooser, look: &Look, tenxer: bool) -> El {
    let kit = &look.kit;
    if let Some(error) = &active.error {
        return row()
            .key("chooser-status-error")
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .child(
                text(error.clone())
                    .key("chooser-error")
                    .role("alert")
                    .label(error.clone())
                    .live_region(LiveRegion::Assertive)
                    .font(kit.ty.small)
                    .color(kit.c.danger.fg)
                    .grow(1.0)
                    .shrink()
                    .truncate(),
            );
    }
    let mut normal = row()
        .key("chooser-status-normal")
        .grow(1.0)
        .min_w(0.0)
        .gap(look.space.md)
        .items_center();
    if let Some(progress) = &active.download_progress {
        normal = normal.child(build_download_progress(progress, look));
    }
    if tenxer && let Some(hints) = build_save_hints(&active.request.kind, look) {
        normal = normal.child(hints);
    }
    normal
}

fn normalized_progress(fraction: f64) -> f64 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn ring_point(angle: f32) -> [f32; 2] {
    [
        DOWNLOAD_RING_CENTER + DOWNLOAD_RING_RADIUS * angle.cos(),
        DOWNLOAD_RING_CENTER + DOWNLOAD_RING_RADIUS * angle.sin(),
    ]
}

fn download_ring_circle(color: Color) -> Shape {
    let total = f32::from(DOWNLOAD_RING_SEGMENTS);
    let points: Vec<[f32; 2]> = (0..DOWNLOAD_RING_SEGMENTS)
        .map(|i| ring_point(-FRAC_PI_2 + TAU * (f32::from(i) / total)))
        .collect();
    Shape::new().stroke_with(points, true, DOWNLOAD_RING_STROKE, LineCap::Round, color)
}

fn download_ring_arc(fraction: f64, color: Color) -> Shape {
    if fraction <= 0.0 {
        return Shape::new();
    }
    if fraction >= 1.0 {
        return download_ring_circle(color);
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "fraction is clamped to (0.0, 1.0)"
    )]
    let frac = fraction as f32;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "segment count is clamped to 1..=DOWNLOAD_RING_SEGMENTS"
    )]
    let segments =
        ((frac * f32::from(DOWNLOAD_RING_SEGMENTS)).ceil() as u16).clamp(1, DOWNLOAD_RING_SEGMENTS);
    let denom = f32::from(segments);
    let sweep = TAU * frac;
    let points: Vec<[f32; 2]> = (0..=segments)
        .map(|i| ring_point(-FRAC_PI_2 + sweep * (f32::from(i) / denom)))
        .collect();
    Shape::new().stroke_with(points, false, DOWNLOAD_RING_STROKE, LineCap::Round, color)
}

fn build_download_ring(fraction: f64, value_text: Option<&str>, color: Color) -> El {
    let fraction = normalized_progress(fraction);
    let percent = (fraction * 1e4).round() / 1e2;
    let mut bar = el()
        .key("chooser-download-ring")
        .role("progressbar")
        .label(tr("Download progress"))
        .range_value(percent, 0.0, 100.0)
        .size(DOWNLOAD_RING_SIZE, DOWNLOAD_RING_SIZE)
        .child(
            canvas(download_ring_circle(color))
                .key("chooser-download-ring-track")
                .absolute(0.0, 0.0)
                .size(DOWNLOAD_RING_SIZE, DOWNLOAD_RING_SIZE)
                .opacity(DOWNLOAD_RING_TRACK_OPACITY)
                .a11y_hidden(),
        );
    if fraction > 0.0 {
        bar = bar.child(
            canvas(download_ring_arc(fraction, color))
                .key("chooser-download-ring-arc")
                .absolute(0.0, 0.0)
                .size(DOWNLOAD_RING_SIZE, DOWNLOAD_RING_SIZE)
                .a11y_hidden(),
        );
    }
    if let Some(val) = value_text {
        bar = bar.a11y_value(val.to_owned());
    }
    bar
}

fn build_download_progress(progress: &DownloadProgress, look: &Look) -> El {
    let kit = &look.kit;
    let indicator = match progress.fraction {
        Some(fraction) => {
            build_download_ring(fraction, progress.value_text.as_deref(), kit.c.icon_accent)
        }
        None => Spinner::new().size(16.0).build(kit),
    };
    let cancel = buttons::on_return(
        DOWNLOAD_CANCEL_KEY.to_owned(),
        IconButton::new(look.icon(IconName::Close))
            .variant(IconButtonVariant::Ghost)
            .label(progress.cancel_label.clone())
            .on_press(|app: &mut App| {
                if let Some(active) = app.chooser.active.as_mut() {
                    active.cancel_download();
                }
            })
            .build(&look.accent_icon_kit())
            .key(DOWNLOAD_CANCEL_KEY),
    );
    let mut item = row()
        .key("chooser-download")
        .items_center()
        .gap(look.space.sm)
        .child(
            icon(look.icon(IconName::Downloads), look.icon_size.sm)
                .color(kit.c.icon_accent)
                .a11y_hidden(),
        )
        .child(
            text(progress.name.clone())
                .font(kit.ty.small_medium)
                .color(kit.c.text_base)
                .truncate(),
        )
        .child(indicator);
    if let Some(status) = &progress.status {
        item = item.child(
            text(status.clone())
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        );
    }
    item.child(cancel)
}

fn build_save_hints(kind: &ChooserKind, look: &Look) -> Option<El> {
    let pairs: &[(keys::Shown, &str)] = match kind {
        ChooserKind::SaveFile { .. } => &[
            (ENTER.shown(), "Save here"),
            (RENAME.alternate(0).shown(), "Edit name"),
            (OPEN.shown(), "Replace file"),
        ],
        ChooserKind::SaveFiles { .. } => &[(ENTER.shown(), "Save here")],
        ChooserKind::Open { .. } => return None,
    };
    let kit = &look.kit;
    let locale = rust_i18n::locale();
    let mut hints = row()
        .key("chooser-save-hints")
        .items_center()
        .gap(look.space.sm);
    for (idx, (shown, action)) in pairs.iter().enumerate() {
        let cap = label_in_map(&locale, &KeyLabels::One(*shown), Map::Tenxer);
        hints = hints
            .child(
                row()
                    .key(format!("chooser-hint-{idx}"))
                    .px(look.space.xs)
                    .radius(look.round(4.0))
                    .fill(kit.c.layer_02)
                    .child(text(cap).font(kit.ty.small).color(kit.c.text_muted)),
            )
            .child(text(tr(action)).font(kit.ty.small).color(kit.c.text_muted));
    }
    Some(hints)
}

fn mnemonic_stripped(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if chars.peek() == Some(&'_') {
                out.push('_');
                chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn build_dialog(app: &App, frame: &mut crate::slots::Frame<'_, App>) -> Option<El> {
    let prompt = app.chooser_dialog.prompt.as_ref()?;
    match prompt {
        ChooserPrompt::Overwrite(destinations) => {
            build_overwrite_dialog(destinations, &app.look, frame.layer);
        }
        ChooserPrompt::ConvertImage(consent) => {
            build_conversion_dialog(consent, &app.look, frame.layer);
        }
    }
    None
}

fn build_overwrite_dialog(destinations: &DestinationCheck, look: &Look, layer: &mut Vec<El>) {
    let multiple = destinations.existing.len() > 1;
    let names = list(
        destinations
            .existing
            .iter()
            .take(3)
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().chars().take(80).collect::<String>()),
    );
    let title = tr(if multiple {
        "Replace existing files?"
    } else {
        "Replace existing file?"
    });
    let message = tr(if multiple {
        "One or more destination files already exist. Continuing may overwrite them."
    } else {
        "The destination file already exists. Continuing may overwrite it."
    });
    let paths = destinations.paths.clone();
    StrataDialog::new("chooser-overwrite", title, |app: &mut App| {
        app.chooser_dialog.close();
    })
    .open(true)
    .width(MESSAGE_WIDTH)
    .icon(IconName::Copy)
    .tone(Tone::Danger)
    .subtitle(names)
    .message(message)
    .close_label(tr("Close dialog"))
    .secondary(tr("Cancel"), |app: &mut App| {
        app.chooser_dialog.close();
    })
    .primary_tx(tr("Replace"), move |app: &mut App, tx: &mut Tx| {
        app.chooser_dialog.close();
        accept::complete_paths(app, paths.clone(), None, tx);
    })
    .initial_focus(Focus::Secondary)
    .build(look, layer);
}

fn build_conversion_dialog(
    consent: &image_conversion::ConversionConsent,
    look: &Look,
    layer: &mut Vec<El>,
) {
    let subtitle = rust_i18n::t!(
        "This image is %{value1}, which the selected filter does not accept. Convert it to PNG?",
        value1 = consent.kind.label()
    )
    .into_owned();
    let owned = consent.clone();
    StrataDialog::new(
        "chooser-convert-png",
        tr("Convert image to PNG?"),
        |app: &mut App| {
            app.chooser_dialog.close();
        },
    )
    .open(true)
    .width(MESSAGE_WIDTH)
    .icon(IconName::Copy)
    .tone(Tone::Accent)
    .subtitle(subtitle)
    .close_label(tr("Close dialog"))
    .secondary(tr("Cancel"), |app: &mut App| {
        app.chooser_dialog.close();
    })
    .primary(tr("Convert to PNG"), move |app: &mut App| {
        app.chooser_dialog.close();
        image_conversion::confirm_conversion(app, owned.clone());
    })
    .initial_focus(Focus::Secondary)
    .build(look, layer);
}
