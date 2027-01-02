// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Cursor, El, TextStyle, Tx, col, icon, row, text};
use strata_components::controls::{
    number_field::NumberField,
    slider::{Range, Snap},
};
use strata_core::{
    i18n::{Language, tr},
    model::{SortDirection, SortKey},
};
use strata_desktop::settings::{
    DEFAULT_COLUMN_WIDTH, MAX_COLUMN_WIDTH, MIN_COLUMN_WIDTH, Preferences, PreviewDestination,
    SEARCH_ENTRY_LIMIT_CHOICES, SEARCH_TIME_LIMIT_CHOICES, TouchpadScrollSpeed, UnitSystem,
    folder_views::known_view_mode, sort_preferences,
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    controls::{
        ChoiceOption, ChoiceSpec, NamedSegment, PageCtx, RowSpec, action_surface, choice_menu,
        choice_menu_in_group, first_section_heading, form_button, form_surface, group_card,
        mix_srgb, number_field, option_row, option_row_narrow, panel_border, pref_switch, row_pad,
        section_description, section_heading, segmented_toggles, segmented_toggles_named,
        switch_row,
    },
    general_more,
    slider_field::{SliderField, SliderFieldState, slider_field_access},
    step_aside,
};
use crate::{
    App, buttons, folder_views, shell,
    sidebar::{self, SystemMountEntry},
};

pub(super) fn video_start_field() -> NumberField<App> {
    number_field(
        "settings-video-start",
        "Video preview start",
        (
            |app: &App| &app.settings_dialog.video_start,
            |app: &mut App| &mut app.settings_dialog.video_start,
        ),
        |app, value, _| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped 0..=99"
            )]
            let percent = value.round() as u32;
            shell::saved(app).change(|prefs| prefs.preview_video_start = percent);
        },
    )
}

pub(super) fn column_width_field() -> NumberField<App> {
    number_field(
        "settings-columns-width",
        "Default column width in pixels",
        (
            |app: &App| &app.settings_dialog.column_width,
            |app: &mut App| &mut app.settings_dialog.column_width,
        ),
        |app, value, tx| {
            #[expect(clippy::cast_possible_truncation, reason = "clamped 300..=2000")]
            let px = value.round() as i32;
            let stored = (px != DEFAULT_COLUMN_WIDTH).then_some(px);
            shell::saved(app).change(|prefs| prefs.browser_column_width = stored);
            app.columns.apply_default_width(px as f32, &app.look, tx);
        },
    )
}

pub(super) fn build(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Vec<El> {
    let mut blocks: Vec<Option<El>> = vec![
        first_section_heading(ctx, "language-units", "LANGUAGE & UNITS"),
        language_and_units(ctx, menu_layer),
        section_heading(ctx, "browsing", "BROWSING"),
        browsing_section(ctx, menu_layer),
        section_heading(ctx, "search", "SEARCH & FILTERING"),
        search_section(ctx, menu_layer),
        section_heading(ctx, "sidebar", "SIDEBAR"),
        sidebar_section(ctx),
        section_heading(ctx, "opening", "OPENING ITEMS"),
        opening_description(ctx),
        opening_section(ctx),
        section_heading(ctx, "terminal", "TERMINAL"),
        super::terminal_section::build_section(ctx, menu_layer),
        section_heading(ctx, "templates", "TEMPLATES"),
        super::templates::build_section(ctx),
    ];
    blocks.extend(general_more::build(ctx, menu_layer));
    blocks.into_iter().flatten().collect()
}

fn language_and_units(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Option<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let lang_col = language_controls(ctx, prefs.language, menu_layer);
    let units = units_control(ctx, prefs.unit_system);
    group_card(
        &app.look,
        vec![
            option_row(
                ctx,
                RowSpec::new(
                    "language",
                    "Language",
                    "Auto-detect follows your system language. Restart Strata to apply changes.",
                ),
                lang_col,
            ),
            option_row(
                ctx,
                RowSpec::new(
                    "units",
                    "Units",
                    "For things like distances, heights and volumes.",
                ),
                units,
            ),
        ],
    )
}

fn language_controls(ctx: PageCtx<'_>, current: Language, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let current_lang = Language::CHOICES
        .iter()
        .find_map(|(label, lang)| (*lang == current).then(|| tr(label)))
        .unwrap_or_else(|| tr("Auto-detect"));
    let options = Language::CHOICES
        .iter()
        .map(|&(label, lang)| {
            ChoiceOption::new(tr(label), current == lang, move |app, _| {
                shell::saved(app).change(|saved| saved.language = lang);
            })
        })
        .collect();
    let menu = choice_menu(
        ctx,
        ChoiceSpec {
            id: "language",
            title: "Language",
            current: current_lang,
            disabled: false,
            options,
        },
        menu_layer,
    );
    let mut lang_col = if ctx.layout.compact_content {
        col().w_full().min_w(0.0).gap(app.look.space.xs).child(menu)
    } else {
        col().gap(app.look.space.xs).items_end().child(menu)
    };
    if shell::language_restart_required(app) {
        let restart = form_button(tr("Restart now"))
            .on_press(super::restart_process)
            .build(&app.look.kit);
        lang_col = lang_col.child(buttons::on_return(
            "settings-language-restart",
            action_surface(&app.look, restart),
        ));
    }
    lang_col
}

fn units_control(ctx: PageCtx<'_>, unit_system: UnitSystem) -> El {
    let toggle = segmented_toggles(
        &ctx.app.look,
        "settings-units",
        Some(tr("Units")),
        vec![
            (
                tr("Metric"),
                unit_system == UnitSystem::Metric,
                Rc::new(|app, _| shell::saved(app).change(|s| s.unit_system = UnitSystem::Metric)),
            ),
            (
                tr("Imperial"),
                unit_system == UnitSystem::Imperial,
                Rc::new(|app, _| {
                    shell::saved(app).change(|s| s.unit_system = UnitSystem::Imperial);
                }),
            ),
        ],
    );
    if ctx.layout.compact_content {
        toggle.w_full().min_w(0.0)
    } else {
        toggle.w(units_width(ctx))
    }
}

/// GTK split the row's spare width evenly between the copy and this expanding control.
fn units_width(ctx: PageCtx<'_>) -> f32 {
    let look = &ctx.app.look;
    let width = |label: &str, font| rune::text::measure(&tr(label), &[], font, None).0;
    let copy = width("Units", fonts::title(look)).max(width(
        "For things like distances, heights and volumes.",
        fonts::description(look),
    ));
    let segment = width("Metric", fonts::text(look)).max(width("Imperial", fonts::text(look)));
    let natural = (segment + UNITS_SEGMENT_PAD) * 2.0 + CLICK_BAR_INSET;
    let row = ctx.layout.content_width() - ctx.layout.row_padding() * 2.0 - 16.0;
    (natural + ((row - copy - natural) / 2.0).max(0.0)).round()
}

type BoolSwitchDef = (
    &'static str,
    &'static str,
    &'static str,
    fn(&Preferences) -> bool,
    fn(&mut Preferences, bool),
);

const TENXER_UNUSED: &str = "Not used in 10xer mode.";
const TENXER_EXPERIMENTAL: &str = "(experimental feature, under active development)";
const PREVIEW_DEST_PANEL_DESC: &str = "Show previews beside the files in the current window.";
const PREVIEW_DEST_WINDOW_DESC: &str =
    "Use Quick preview to open a window. It follows your selection until you close it.";
const SINGLE_CLICK_WINDOW_DESC: &str = "Available when previews open in the panel.";

fn set_preview_destination(app: &mut App, destination: PreviewDestination, tx: &mut Tx) {
    shell::saved(app).change(|s| s.preview_destination = destination);
    shell::sync_live_preferences(app, tx);
}

fn preview_destination_control(ctx: PageCtx<'_>, destination: PreviewDestination) -> El {
    let toggle = segmented_toggles(
        &ctx.app.look,
        "settings-preview-destination",
        Some(tr("Open previews in")),
        vec![
            (
                tr("Panel"),
                destination == PreviewDestination::Panel,
                Rc::new(|app, tx| set_preview_destination(app, PreviewDestination::Panel, tx)),
            ),
            (
                tr("Window"),
                destination == PreviewDestination::Window,
                Rc::new(|app, tx| set_preview_destination(app, PreviewDestination::Window, tx)),
            ),
        ],
    );
    if ctx.layout.narrow_controls {
        toggle.w_full().min_w(0.0)
    } else {
        toggle.w(preview_destination_width(ctx))
    }
}

fn preview_destination_width(ctx: PageCtx<'_>) -> f32 {
    let look = &ctx.app.look;
    let width = |label: &str, font| rune::text::measure(&tr(label), &[], font, None).0;
    let segment = width("Panel", fonts::text(look)).max(width("Window", fonts::text(look)));
    ((segment + UNITS_SEGMENT_PAD) * 2.0 + CLICK_BAR_INSET)
        .round()
        .max(180.0)
}

const BROWSING_SWITCHES: [BoolSwitchDef; 5] = [
    (
        "peeking",
        "Folder peeking",
        "Preview folders on hover in Icons and List views.",
        |s| s.folder_peeking,
        |s, v| s.folder_peeking = v,
    ),
    (
        "previews",
        "Single-click file previews",
        "Show a quick preview when selecting a supported file.",
        |s| s.single_click_previews,
        |s, v| s.single_click_previews = v,
    ),
    (
        "preview-autoplay",
        "Autoplay media previews",
        "Start playing video, audio, and GIF previews as soon as they open.",
        |s| s.preview_autoplay,
        |s, v| s.preview_autoplay = v,
    ),
    (
        "render-documents",
        "Render documents by default",
        "Open Markdown and HTML previews in the rendered view instead of source.",
        |s| s.render_documents_by_default,
        |s, v| s.render_documents_by_default = v,
    ),
    (
        "arrow-scope",
        "Keep arrows in file list",
        "Stop arrow keys from leaving the file list. Use %{sidebar_focus_keys} to focus the sidebar, or use the mouse.",
        |s| s.arrow_navigation_scoped,
        |s, v| s.arrow_navigation_scoped = v,
    ),
];

fn browsing_section(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Option<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let in_window = prefs.preview_destination == PreviewDestination::Window;
    let simple = |idx: usize| {
        let (k, t, d, read, write) = BROWSING_SWITCHES[idx];
        let desc = if prefs.tenxer_mode && k == "arrow-scope" {
            TENXER_UNUSED
        } else if in_window && k == "previews" {
            SINGLE_CLICK_WINDOW_DESC
        } else {
            d
        };
        let spec = RowSpec::new(k, t, desc).disabled(in_window && k == "previews");
        pref_switch(ctx, spec, read(prefs), write)
    };
    let preview_dest_desc = if in_window {
        PREVIEW_DEST_WINDOW_DESC
    } else {
        PREVIEW_DEST_PANEL_DESC
    };
    let preview_destination = option_row_narrow(
        ctx,
        RowSpec::new("preview-destination", "Open previews in", preview_dest_desc),
        preview_destination_control(ctx, prefs.preview_destination),
    );
    let mut rows = vec![
        simple(0),
        preview_destination,
        simple(1),
        simple(2),
        option_row_narrow(
            ctx,
            RowSpec::new(
                "preview-video-start",
                "Video preview start",
                "Percent of a video's length to open it at; 0 starts at the beginning. A video you already previewed resumes where you left it.",
            ),
            video_start_field().build(app, &app.look),
        ),
        simple(3),
        simple(4),
        touchpad_scroll_speed_row(ctx),
    ];
    rows.extend(columns_and_hints_rows(ctx));
    rows.extend(folder_view_rows(ctx, menu_layer));
    group_card(&app.look, rows)
}

pub(super) fn touchpad_scroll_speed_state(prefs: &Preferences) -> SliderFieldState {
    let range = Range::new(
        f64::from(TouchpadScrollSpeed::MIN),
        f64::from(TouchpadScrollSpeed::MAX),
        f64::from(TouchpadScrollSpeed::STEP),
    );
    SliderFieldState::new(
        f64::from(prefs.touchpad_scroll_speed.percent()),
        range.page(50.0),
        "%",
    )
}

pub(super) fn touchpad_scroll_speed_field() -> SliderField {
    SliderField::new(
        "settings-touchpad-scroll-speed",
        "Touchpad scroll speed",
        slider_field_access!(settings_dialog.touchpad_scroll_speed),
        apply_touchpad_scroll_speed,
    )
    .snaps(vec![Snap::at(f64::from(
        TouchpadScrollSpeed::DEFAULT.percent(),
    ))])
}

fn touchpad_scroll_speed_row(ctx: PageCtx<'_>) -> Option<El> {
    let control = touchpad_scroll_speed_field().build(ctx.app, ctx.layout.compact_content);
    option_row(
        ctx,
        RowSpec::new(
            "touchpad-scroll-speed",
            "Touchpad scroll speed",
            "How far the view moves when you scroll with two fingers. Mouse wheels keep their own speed.",
        ),
        control,
    )
}

fn apply_touchpad_scroll_speed(app: &mut App, value: f64, _: &mut Tx) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "slider range is clamped 50..=500"
    )]
    let speed = TouchpadScrollSpeed::new(value.round().max(0.0) as u32);
    if shell::preferences(app).touchpad_scroll_speed != speed {
        shell::saved(app).change(|s| s.touchpad_scroll_speed = speed);
    }
}

fn columns_and_hints_rows(ctx: PageCtx<'_>) -> Vec<Option<El>> {
    let prefs = shell::preferences(ctx.app);
    vec![
        switch_row(
            ctx,
            RowSpec::new(
                "columns-sizes",
                "Show sizes in Columns view",
                "Show file sizes and folder item counts when hovering or selecting items in Columns view.",
            ),
            prefs.columns_show_sizes,
            |app, on, _| {
                shell::saved(app).change(|s| s.columns_show_sizes = on);
                app.columns.show_sizes(on);
            },
        ),
        switch_row(
            ctx,
            RowSpec::new(
                "columns-mirror",
                "Mirror columns selection",
                "Show the selected folder's contents in the next pane as you move with the keyboard.",
            ),
            prefs.columns_mirror_selection,
            |app, on, _| {
                shell::saved(app).change(|s| s.columns_mirror_selection = on);
                app.columns
                    .refresh_mirror_preferences(shell::preferences(app));
            },
        ),
        option_row_narrow(
            ctx,
            RowSpec::new(
                "columns-width",
                "Default column width",
                "Base width in pixels for panes in Columns view (default 300). Dragging a column edge also updates this when the ratio is 1.",
            ),
            column_width_field().build(ctx.app, &ctx.app.look),
        ),
        super::column_ratio::row(ctx),
        switch_row(
            ctx,
            RowSpec::new(BROWSING_TENXER.0, BROWSING_TENXER.1, BROWSING_TENXER.2)
                .note(prefs.tenxer_mode.then_some(TENXER_EXPERIMENTAL)),
            prefs.tenxer_mode,
            |app, on, tx| {
                crate::tenxer::set_mode(app, on, tx);
            },
        ),
        pref_switch(
            ctx,
            RowSpec::new(
                "hints",
                "Show %{reference_keys} Shortcuts button",
                "Show the shortcuts button in the bottom bar. Item counts and clipboard status remain visible when the button is hidden. %{reference_keys} always opens the full reference.",
            ),
            prefs.show_keybinding_hints,
            |s, v| s.show_keybinding_hints = v,
        ),
    ]
}

const BROWSING_TENXER: (&str, &str, &str) = (
    "tenxer",
    "10xer mode",
    "Opinionated keyboard-centric mode with Yazi-style navigation. Disables some features. Toggle with %{tenxer_mode_keys}.",
);

fn folder_view_rows(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Vec<Option<El>> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let view_menu = default_view_menu(ctx, menu_layer);
    let key_menu = default_sort_key_menu(ctx, menu_layer);
    let dir_menu = default_sort_dir_menu(ctx, menu_layer);
    let sort_controls = if ctx.layout.narrow_controls {
        col()
            .w_full()
            .min_w(0.0)
            .gap(app.look.space.xs)
            .child(key_menu)
            .child(dir_menu)
    } else {
        row().gap(8.0).child(key_menu).child(dir_menu)
    };
    let clear = form_button(tr("Clear"))
        .disabled(!folder_views::has_saved(app))
        .on_press(|app: &mut App, tx: &mut Tx| {
            step_aside(app, tx);
            folder_views::forget_all(app, tx);
        })
        .build(&app.look.kit)
        .label(tr("Forget all folder settings"));
    let clear = form_surface(&app.look, clear);
    vec![
        switch_row(
            ctx,
            RowSpec::new(
                "folder-views",
                "Remember sort and icon size per folder",
                "Each folder keeps the sort and thumbnail size you choose there. Other folders use the defaults.",
            ),
            prefs.remember_folder_views,
            folder_views::set_remember,
        ),
        switch_row(
            ctx,
            RowSpec::new(
                "folder-view-modes",
                "Remember view per folder",
                "Each folder opens in the view you last chose there. Other folders use the default view.",
            ),
            prefs.remember_folder_view_modes,
            shell::view_modes::set_remember,
        ),
        option_row(
            ctx,
            RowSpec::new(
                "default-view",
                "Default view",
                "Folders without their own view use this one.",
            ),
            view_menu,
        ),
        option_row(
            ctx,
            RowSpec::new(
                "default-sort",
                "Default sort",
                "Folders without their own sort use this order.",
            ),
            sort_controls,
        ),
        hidden_last_row(ctx),
        option_row(
            ctx,
            RowSpec::new(
                "forget-folder-views",
                "Forget all folder settings",
                "Return every folder to the default view, sort and thumbnail size.",
            ),
            buttons::on_return("settings-forget-folder-views", clear),
        ),
    ]
}

fn hidden_last_row(ctx: PageCtx<'_>) -> Option<El> {
    switch_row(
        ctx,
        RowSpec::new(
            "hidden-last",
            "Hidden files last",
            "When hidden files are shown, list them after everything else.",
        ),
        shell::preferences(ctx.app).hidden_last,
        |app, on, _| {
            shell::saved(app).change(|s| s.hidden_last = on);
            let sort = sort_preferences(shell::preferences(app));
            shell::sync_default_preferences(app, sort);
        },
    )
}

fn default_view_menu(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let current = known_view_mode(&shell::preferences(ctx.app).browser_mode);
    let choices = [("Columns", "columns"), ("Icons", "icons"), ("List", "list")];
    let label = choices.iter().find(|(_, mode)| current == Some(mode));
    choice_menu(
        ctx,
        ChoiceSpec {
            id: "default-view",
            title: "Default view",
            current: tr(label.unwrap_or(&choices[0]).0),
            disabled: false,
            options: choices
                .into_iter()
                .map(|(label, mode)| {
                    ChoiceOption::new(tr(label), current == Some(mode), move |app, tx| {
                        shell::view_modes::set_default(app, mode, tx);
                    })
                })
                .collect(),
        },
        menu_layer,
    )
}

fn default_sort_key_menu(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let (current_key, _, _) = sort_preferences(shell::preferences(app)).sort_options();
    let choices = [
        ("Name", SortKey::Name),
        ("Size", SortKey::Size),
        ("Modified", SortKey::Modified),
        ("Type", SortKey::Type),
        ("Extension", SortKey::Extension),
        ("Created", SortKey::Created),
        ("Duration", SortKey::Duration),
        ("Dimensions", SortKey::Dimensions),
        ("Unsorted", SortKey::Unsorted),
    ];
    let current = choices
        .iter()
        .find_map(|&(l, k)| (k == current_key).then(|| tr(l)))
        .unwrap_or_else(|| tr("Name"));
    choice_menu_in_group(
        ctx,
        ChoiceSpec {
            id: "default-sort-key",
            title: "Default sort",
            current,
            disabled: false,
            options: choices
                .into_iter()
                .map(|(label, key)| {
                    ChoiceOption::new(tr(label), current_key == key, move |app, tx| {
                        let (previous, dir, cmp) =
                            sort_preferences(shell::preferences(app)).sort_options();
                        let dir = if previous == key {
                            dir
                        } else {
                            key.natural_direction()
                        };
                        folder_views::set_default_sort(app, (key, dir, cmp), tx);
                    })
                })
                .collect(),
        },
        menu_layer,
    )
}

fn default_sort_dir_menu(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let (current_key, current_dir, comparison) =
        sort_preferences(shell::preferences(app)).sort_options();
    let dir_label = if current_dir == SortDirection::Descending {
        tr("Descending")
    } else {
        tr("Ascending")
    };
    let choices = [
        ("Ascending", SortDirection::Ascending),
        ("Descending", SortDirection::Descending),
    ];
    choice_menu_in_group(
        ctx,
        ChoiceSpec {
            id: "default-sort-dir",
            title: "Default sort direction",
            current: dir_label,
            disabled: current_key == SortKey::Unsorted,
            options: choices
                .into_iter()
                .map(|(label, dir)| {
                    ChoiceOption::new(tr(label), current_dir == dir, move |app, tx| {
                        let (key, _, _) = sort_preferences(shell::preferences(app)).sort_options();
                        folder_views::set_default_sort(app, (key, dir, comparison), tx);
                    })
                })
                .collect(),
        },
        menu_layer,
    )
}

struct LimitMenuSpec {
    id: &'static str,
    title: &'static str,
    current_val: u32,
    choices: &'static [(&'static str, u32)],
    write: fn(&mut Preferences, u32),
}

fn search_section(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Option<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let type_desc = if prefs.tenxer_mode {
        TENXER_UNUSED
    } else {
        "Start filtering the active pane as soon as you type."
    };
    let sub_desc = if prefs.tenxer_mode {
        TENXER_UNUSED
    } else {
        "Also match items inside nested folders."
    };
    let mut rows = vec![
        switch_row(
            ctx,
            RowSpec::new("type-search", "Type to search", type_desc),
            prefs.type_to_search,
            |app, on, _| {
                shell::saved(app).change(|s| s.type_to_search = on);
                shell::live_keys(app);
            },
        ),
        pref_switch(
            ctx,
            RowSpec::new("subfolders", "Include subfolders", sub_desc).indented(),
            prefs.filter_include_subfolders,
            |s, v| s.filter_include_subfolders = v,
        ),
        pref_switch(
            ctx,
            RowSpec::new(
                "search-results",
                "Open search results directly",
                "Launch files from search instead of showing the quick preview.",
            ),
            prefs.search_open_files_directly,
            |s, v| s.search_open_files_directly = v,
        ),
    ];
    rows.extend(search_limit_rows(ctx, menu_layer));
    group_card(&app.look, rows)
}

fn search_limit_rows(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Vec<Option<El>> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let time_menu = limit_choice_menu(
        ctx,
        LimitMenuSpec {
            id: "search-time-limit",
            title: "Search time limit",
            current_val: prefs.search_time_limit,
            choices: &SEARCH_TIME_LIMIT_CHOICES,
            write: |s, v| s.search_time_limit = v,
        },
        menu_layer,
    );
    let entry_menu = limit_choice_menu(
        ctx,
        LimitMenuSpec {
            id: "search-entry-limit",
            title: "Search entry limit",
            current_val: prefs.search_entry_limit,
            choices: &SEARCH_ENTRY_LIMIT_CHOICES,
            write: |s, v| s.search_entry_limit = v,
        },
        menu_layer,
    );
    vec![
        option_row(
            ctx,
            RowSpec::new(
                "search-time-limit",
                "Search time limit",
                "Stop indexing a search after this long. Slow or network mounts need longer to list every folder.",
            ),
            time_menu,
        ),
        option_row(
            ctx,
            RowSpec::new(
                "search-entry-limit",
                "Search entry limit",
                "Stop indexing a search after this many files and folders. Higher limits use more memory.",
            ),
            entry_menu,
        ),
        super::exclusions::build_row(ctx),
    ]
}

fn limit_choice_menu(ctx: PageCtx<'_>, spec: LimitMenuSpec, menu_layer: &mut Vec<El>) -> El {
    let current = spec
        .choices
        .iter()
        .find_map(|&(l, v)| (v == spec.current_val).then(|| tr(l)))
        .unwrap_or_else(|| tr(spec.choices[0].0));
    let write = spec.write;
    let options = spec
        .choices
        .iter()
        .map(|&(label, val)| {
            ChoiceOption::new(tr(label), spec.current_val == val, move |app, _| {
                shell::saved(app).change(|prefs| write(prefs, val));
            })
        })
        .collect();
    choice_menu(
        ctx,
        ChoiceSpec {
            id: spec.id,
            title: spec.title,
            current,
            disabled: false,
            options,
        },
        menu_layer,
    )
}

type PlaceToggle = (
    &'static str,
    &'static str,
    &'static str,
    IconName,
    fn(&Preferences) -> bool,
    fn(&mut Preferences, bool),
);

const SIDEBAR_PLACES: [PlaceToggle; 10] = [
    (
        "Home",
        "Show Home in sidebar",
        "Show the Home folder in the sidebar.",
        IconName::Home,
        |s| s.sidebar_show_home,
        |s, v| s.sidebar_show_home = v,
    ),
    (
        "Trash",
        "Show Trash in sidebar",
        "Show Trash in the sidebar.",
        IconName::Trash,
        |s| s.sidebar_show_trash,
        |s, v| s.sidebar_show_trash = v,
    ),
    (
        "Network",
        "Show Network in sidebar",
        "Show Network in the sidebar.",
        IconName::Globe,
        |s| s.sidebar_show_network,
        |s, v| s.sidebar_show_network = v,
    ),
    (
        "Recent",
        "Show Recent in sidebar",
        "Show Recent files in the sidebar.",
        IconName::Recent,
        |s| s.sidebar_show_recent,
        |s, v| s.sidebar_show_recent = v,
    ),
    (
        "Desktop",
        "Show Desktop in sidebar",
        "Show the Desktop folder in the sidebar.",
        IconName::Monitor,
        |s| s.sidebar_show_desktop,
        |s, v| s.sidebar_show_desktop = v,
    ),
    (
        "Documents",
        "Show Documents in sidebar",
        "Show the Documents folder in the sidebar.",
        IconName::Documents,
        |s| s.sidebar_show_documents,
        |s, v| s.sidebar_show_documents = v,
    ),
    (
        "Downloads",
        "Show Downloads in sidebar",
        "Show the Downloads folder in the sidebar.",
        IconName::Downloads,
        |s| s.sidebar_show_downloads,
        |s, v| s.sidebar_show_downloads = v,
    ),
    (
        "Music",
        "Show Music in sidebar",
        "Show the Music folder in the sidebar.",
        IconName::Music,
        |s| s.sidebar_show_music,
        |s, v| s.sidebar_show_music = v,
    ),
    (
        "Pictures",
        "Show Pictures in sidebar",
        "Show the Pictures folder in the sidebar.",
        IconName::Pictures,
        |s| s.sidebar_show_pictures,
        |s, v| s.sidebar_show_pictures = v,
    ),
    (
        "Videos",
        "Show Videos in sidebar",
        "Show the Videos folder in the sidebar.",
        IconName::Videos,
        |s| s.sidebar_show_videos,
        |s, v| s.sidebar_show_videos = v,
    ),
];

fn sidebar_section(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    let places_row = ctx
        .search
        .shows_row(app, "sidebar-places")
        .then(|| {
            let chips: Vec<El> = SIDEBAR_PLACES
                .into_iter()
                .enumerate()
                .map(|(idx, place)| sidebar_place_chip(app, idx, place))
                .collect();
            let kit = &app.look.kit;
            let content = col()
                .w_full()
                .min_w(0.0)
                .padding(row_pad(ctx.app))
                .gap(18.0)
                .child(
                    col()
                        .gap(2.0)
                        .child(ctx.search.title(
                            app,
                            &app.look,
                            &tr("Items shown in sidebar"),
                            fonts::title(&app.look),
                        ))
                        .child(
                            text(tr("Toggle which locations appear in the sidebar."))
                                .font(fonts::description(&app.look))
                                .color(kit.c.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .flex_wrap()
                        .gap(8.0)
                        .children(chips),
                );
            ctx.search.row(app, &app.look, "sidebar-places", content)
        })
        .flatten();
    let prefs = shell::preferences(app);
    let show_system = prefs.sidebar_show_system_mounts;
    let system_mounts_row = switch_row(
        ctx,
        RowSpec::new(
            "sidebar-system-mounts",
            "Show system drives",
            "Show internal drives such as Root under Devices.",
        ),
        show_system,
        |app, on, tx| {
            shell::saved(app).change(|s| s.sidebar_show_system_mounts = on);
            sidebar::refresh_devices(app, Some(tx));
        },
    );
    let system_chips_row = (show_system && ctx.search.shows_row(app, "sidebar-system-mounts"))
        .then(|| sidebar_system_mount_chips_row(ctx))
        .flatten();
    group_card(
        &app.look,
        vec![places_row, system_mounts_row, system_chips_row],
    )
}

fn sidebar_system_mount_chips_row(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    let choices = system_mount_choices(app);
    if choices.is_empty() {
        return None;
    }
    let chips: Vec<El> = choices
        .into_iter()
        .enumerate()
        .map(|(idx, choice)| sidebar_system_mount_chip(app, idx, choice))
        .collect();
    let kit = &app.look.kit;
    Some(
        col()
            .w_full()
            .min_w(0.0)
            .padding(row_pad(app))
            .gap(12.0)
            .child(
                text(tr("Choose which system drives appear under Devices."))
                    .font(fonts::description(&app.look))
                    .color(kit.c.text_muted)
                    .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .flex_wrap()
                    .gap(8.0)
                    .children(chips),
            ),
    )
}

/// The detected system drives, then the hidden ones that are not mounted now.
fn system_mount_choices(app: &App) -> Vec<SystemMountEntry> {
    let mut choices = sidebar::available_system_mounts(app).to_vec();
    for key in &shell::preferences(app).sidebar_hidden_system_mounts {
        if choices.iter().any(|choice| &choice.key == key) {
            continue;
        }
        let label = std::path::Path::new(key)
            .file_name()
            .map_or_else(|| key.clone(), |name| name.to_string_lossy().into_owned());
        choices.push(SystemMountEntry {
            key: key.clone(),
            label,
            path: key.clone(),
        });
    }
    choices
}

fn sidebar_system_mount_chip(app: &App, idx: usize, choice: SystemMountEntry) -> El {
    let hidden = &shell::preferences(app).sidebar_hidden_system_mounts;
    let shown = !hidden.contains(&choice.key);
    let key = choice.key;
    sidebar_toggle_chip(
        app,
        SidebarChipSpec {
            key: format!("settings-sidebar-system-chip-{idx}"),
            short: choice.label.clone(),
            full: choice.label,
            description: choice.path,
            glyph: IconName::Drive,
            on: shown,
        },
        move |app, tx| {
            let key = key.clone();
            shell::saved(app).change(move |s| {
                s.sidebar_hidden_system_mounts.retain(|item| item != &key);
                if shown {
                    s.sidebar_hidden_system_mounts.push(key);
                }
            });
            sidebar::refresh_devices(app, Some(tx));
        },
    )
}

struct SidebarChipSpec {
    key: String,
    short: String,
    full: String,
    description: String,
    glyph: IconName,
    on: bool,
}

fn sidebar_place_chip(app: &App, idx: usize, place: PlaceToggle) -> El {
    let (short, full, desc, glyph, read, write) = place;
    let on = read(shell::preferences(app));
    sidebar_toggle_chip(
        app,
        SidebarChipSpec {
            key: format!("settings-sidebar-chip-{idx}"),
            short: tr(short),
            full: tr(full),
            description: tr(desc),
            glyph,
            on,
        },
        move |app, _| {
            shell::saved(app).change(|s| write(s, !on));
            sidebar::relist_if_started(app);
        },
    )
}

fn sidebar_toggle_chip(
    app: &App,
    spec: SidebarChipSpec,
    on_press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let on = spec.on;
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let chip_bg = look.transparency.overlay_color(c.bg_base);
    let (fill, border, ink, icon_color) = if on {
        (
            mix_srgb(chip_bg, c.text_base, 0.12),
            kit.alpha(c.text_base, 0.40),
            c.text_base,
            c.icon_accent,
        )
    } else {
        (
            chip_bg,
            panel_border(look),
            c.text_muted,
            kit.alpha(c.icon_accent, 0.65),
        )
    };
    let pill_radius = look.round(999.0).min(14.0);
    let mut chip = row()
        .role("button")
        .label(spec.full)
        .description(spec.description)
        .checked(on)
        .px(12.0)
        .py(6.0)
        .gap(6.0)
        .items_center()
        .radius(pill_radius)
        .fill(fill)
        .border(1.0, border)
        .hover_group()
        .press_fill(mix_srgb(c.bg_base, c.text_base, 0.20))
        .focusable(true)
        .focus_ring(2.0, 2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .child(
            icon(look.icon(spec.glyph), fonts::icon_size(look, 16.0))
                .color(icon_color)
                .a11y_hidden(),
        )
        .child(
            text(spec.short)
                .font(fonts::text(look))
                .color(ink)
                .group_color(c.text_base)
                .a11y_hidden(),
        )
        .on_press(on_press);
    // GTK lights only a chip that is off; one that is on keeps its look.
    if !on {
        chip = chip.hover_fill(look.fill.highlight);
    }
    buttons::on_return(spec.key, chip)
}

type ClickSlot = (u8, fn(&mut Preferences, u8));
type OpeningModeRow = (&'static str, &'static str, ClickSlot, ClickSlot);

const CLICK_CONTROL_WIDTH: f32 = 180.0;
const CLICK_SEGMENT_PAD: f32 = 28.0;
const CLICK_BAR_INSET: f32 = 6.0;
const UNITS_SEGMENT_PAD: f32 = 20.0;

fn opening_description(ctx: PageCtx<'_>) -> Option<El> {
    ctx.search.shows_section(ctx.app, "opening").then(|| {
        section_description(
            &ctx.app.look,
            tr("How many clicks open a file or folder in each view."),
        )
    })
}

/// Both click columns share one width, so the headings stay over controls that grow for
/// longer translations.
fn click_control_width(look: &Look) -> f32 {
    let font = fonts::text(look);
    let widest = ["Single", "Double"]
        .into_iter()
        .map(|choice| rune::text::measure(&tr(choice), &[], font, None).0)
        .fold(0.0_f32, f32::max);
    ((widest + CLICK_SEGMENT_PAD) * 2.0 + CLICK_BAR_INSET)
        .ceil()
        .max(CLICK_CONTROL_WIDTH)
}

fn opening_section(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, "opening") {
        return None;
    }
    let prefs = shell::preferences(app);
    let modes: [OpeningModeRow; 3] = [
        (
            "columns",
            "Columns view",
            (prefs.columns_file_clicks, |s, n| s.columns_file_clicks = n),
            (prefs.columns_folder_clicks, |s, n| {
                s.columns_folder_clicks = n
            }),
        ),
        (
            "icons",
            "Icons view",
            (prefs.icons_file_clicks, |s, n| s.icons_file_clicks = n),
            (prefs.icons_folder_clicks, |s, n| s.icons_folder_clicks = n),
        ),
        (
            "list",
            "List view",
            (prefs.list_file_clicks, |s, n| s.list_file_clicks = n),
            (prefs.list_folder_clicks, |s, n| s.list_folder_clicks = n),
        ),
    ];
    let width = click_control_width(&app.look);
    let header = (!ctx.layout.activation_stacked()).then(|| opening_header(&app.look, width));
    let rows: Vec<Option<El>> = std::iter::once(header)
        .chain(modes.into_iter().map(|(slug, title, files, folders)| {
            Some(opening_mode_row(
                ctx,
                (slug, title, width),
                (files, folders),
            ))
        }))
        .collect();
    let card = group_card(&app.look, rows)?;
    ctx.search.row(app, &app.look, "opening", card)
}

fn opening_header(look: &Look, width: f32) -> El {
    let font = TextStyle {
        tracking: 1.5,
        ..fonts::caption(look)
    };
    let column = |heading: &str| {
        row().w(width).center().a11y_hidden().child(
            text(tr(heading))
                .font(font)
                .color(look.kit.c.text_muted)
                .truncate(),
        )
    };
    row()
        .w_full()
        .min_w(0.0)
        .min_h(32.0)
        .px(20.0)
        .gap(24.0)
        .items_center()
        .child(row().grow(1.0).min_w(0.0))
        .child(column("FILES"))
        .child(column("FOLDERS"))
}

fn opening_mode_row(
    ctx: PageCtx<'_>,
    (slug, title, width): (&str, &str, f32),
    (files, folders): (ClickSlot, ClickSlot),
) -> El {
    let app = ctx.app;
    let look = &app.look;
    let view_name = tr(title);
    let files_label = tr("Files");
    let folders_label = tr("Folders");
    let files_ctl = click_pair_control(
        app,
        &format!("settings-clicks-{slug}-files"),
        &format!("{view_name} {files_label}"),
        files,
    )
    .w(width);
    let folders_ctl = click_pair_control(
        app,
        &format!("settings-clicks-{slug}-folders"),
        &format!("{view_name} {folders_label}"),
        folders,
    )
    .w(width);
    let title = text(view_name)
        .font(fonts::title(look))
        .color(look.kit.c.text_base);
    if ctx.layout.activation_stacked() {
        return stacked_opening_mode_row(
            ctx,
            title,
            [(files_label, files_ctl), (folders_label, folders_ctl)],
        );
    }
    row()
        .w_full()
        .min_w(0.0)
        .min_h(46.0)
        .pl(18.0)
        .pr(20.0)
        .gap(24.0)
        .items_center()
        .child(title.grow(1.0).min_w(0.0))
        .child(files_ctl)
        .child(folders_ctl)
}

/// The reflowed row: the view's name over one labelled control per line.
fn stacked_opening_mode_row(ctx: PageCtx<'_>, title: El, options: [(String, El); 2]) -> El {
    let look = &ctx.app.look;
    let narrow = ctx.layout.activation_options_stacked();
    let label_width = fonts::caption(look).size * 5.0;
    let option = |(heading, ctl): (String, El)| {
        let label = text(heading)
            .font(fonts::description(look))
            .color(look.kit.c.text_muted);
        if narrow {
            col()
                .w_full()
                .min_w(0.0)
                .gap(2.0)
                .pb(8.0)
                .child(label)
                .child(ctl.w_full().min_w(0.0))
        } else {
            row()
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .pb(8.0)
                .items_center()
                .child(row().grow(1.0).min_w(0.0))
                .child(label.min_w(label_width))
                .child(ctl)
        }
    };
    col()
        .w_full()
        .min_w(0.0)
        .padding(10.0)
        .gap(4.0)
        .child(title.wrap())
        .children(options.into_iter().map(option))
}

fn click_pair_control(app: &App, key: &str, a11y_prefix: &str, (current, write): ClickSlot) -> El {
    let choices = [("Single", 1_u8), ("Double", 2_u8)]
        .into_iter()
        .map(|(choice, count)| {
            let active = if count == 1 {
                current == 1
            } else {
                current != 1
            };
            let label = tr(choice);
            let a11y_name = format!("{a11y_prefix} {label}");
            NamedSegment {
                visible: label,
                accessible: a11y_name,
                active,
                on_pick: Rc::new(move |app: &mut App, _: &mut Tx| {
                    shell::saved(app).change(|s| write(s, count));
                }),
            }
        })
        .collect();
    segmented_toggles_named(&app.look, key, None, choices)
}

pub(super) fn sync_general_fields(state: &mut super::SettingsDialog, prefs: &Preferences) {
    let super::SettingsDialog {
        workers,
        video_start,
        column_width,
        touchpad_scroll_speed,
        ..
    } = state;
    if !workers.edit().focused && !workers.held() {
        workers.set_value(prefs.thumbnail_workers as f64);
    }
    if !video_start.edit().focused && !video_start.held() {
        video_start.set_value(f64::from(prefs.preview_video_start));
    }
    if !column_width.edit().focused && !column_width.held() {
        let px = prefs.browser_column_width.unwrap_or(DEFAULT_COLUMN_WIDTH);
        column_width.set_value(f64::from(px.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)));
    }
    touchpad_scroll_speed.sync(f64::from(prefs.touchpad_scroll_speed.percent()));
}
