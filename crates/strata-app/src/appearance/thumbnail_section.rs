// SPDX-License-Identifier: MIT

//! The Appearance popover's thumbnail size: a slider over named sizes for the view shown.

use rune::{El, Tx, col};
use strata_components::controls::slider::{Slider, SliderChange, Snap};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::{
    DEFAULT_ICONS_THUMBNAIL_SIZE, MAX_ICONS_THUMBNAIL_SIZE, MAX_ROW_THUMBNAIL_SIZE,
    MIN_ICONS_THUMBNAIL_SIZE, MIN_ROW_THUMBNAIL_SIZE,
};

use super::{density::slider_heading, size_slider::SizeSlider};
use crate::{App, columns, icons, list, shell};

pub(super) const SLIDER: &str = "appearance-thumbnail-size";
/// The slider and its snap toggles, in the order the keyboard reaches them.
const KEYS: [&str; 4] = [
    SLIDER,
    "appearance-thumbnail-size-snap-0",
    "appearance-thumbnail-size-snap-1",
    "appearance-thumbnail-size-snap-2",
];

/// The sizes the slider names.
struct Presets {
    default: i32,
    medium: i32,
    large: i32,
}

/// A view's thumbnail size.
struct ViewSize {
    /// The slider's minimum, maximum and step.
    range: (i32, i32, i32),
    presets: Presets,
    /// The folder the size is for, where the view keeps one for each.
    folder: fn(&App) -> Option<&Location>,
    shown: fn(&App) -> i32,
    /// The size chosen, or `None` without one.
    chosen: fn(&App) -> Option<i32>,
    set: fn(&mut App, Option<i32>, &mut Tx),
    /// Goes back to the default preset's size.
    reset: fn(&mut App, &mut Tx),
}

const ROW_RANGE: (i32, i32, i32) = (MIN_ROW_THUMBNAIL_SIZE, MAX_ROW_THUMBNAIL_SIZE, 4);

const fn row_presets(base: f32) -> Presets {
    Presets {
        default: base as i32,
        medium: 32,
        large: MAX_ROW_THUMBNAIL_SIZE,
    }
}

/// One size for every folder.
static COLUMNS: ViewSize = ViewSize {
    range: ROW_RANGE,
    presets: row_presets(columns::size::BASE_ICON),
    folder: |_| None,
    shown: columns::size::shown,
    chosen: |app| shell::preferences(app).columns_thumbnail_size,
    set: columns::size::set,
    reset: |app, tx| columns::size::set(app, None, tx),
};

static ICONS: ViewSize = ViewSize {
    range: (MIN_ICONS_THUMBNAIL_SIZE, MAX_ICONS_THUMBNAIL_SIZE, 16),
    presets: Presets {
        default: DEFAULT_ICONS_THUMBNAIL_SIZE,
        medium: 128,
        large: MAX_ICONS_THUMBNAIL_SIZE,
    },
    folder: icons::size::shown_location,
    shown: icons::size::shown,
    chosen: |app| Some(icons::size::shown(app)),
    set: |app, size, tx| {
        if let Some(size) = size {
            icons::size::set(app, size, tx);
        }
    },
    reset: |app, tx| icons::size::set(app, DEFAULT_ICONS_THUMBNAIL_SIZE, tx),
};

static LIST: ViewSize = ViewSize {
    range: ROW_RANGE,
    presets: row_presets(list::size::BASE_ICON),
    folder: list::size::shown_location,
    shown: list::size::shown,
    chosen: list::size::chosen,
    set: list::size::set,
    reset: list::size::reset,
};

fn size_of(view: &str) -> Option<&'static ViewSize> {
    match view {
        columns::VIEW => Some(&COLUMNS),
        icons::VIEW => Some(&ICONS),
        list::VIEW => Some(&LIST),
        _ => None,
    }
}

fn active(app: &App) -> Option<&'static ViewSize> {
    shell::view_focus(app).and_then(size_of)
}

/// The view and folder the slider sizes. A drag over one never carries on over another.
#[derive(PartialEq)]
struct Over {
    view: &'static str,
    folder: Option<Location>,
}

pub(super) struct Thumbnails {
    over: Option<Over>,
    slider: SizeSlider,
    labels: Labels,
}

/// The words, translated once: the language changes only on restart.
struct Labels {
    heading: String,
    slider: String,
    default: String,
    medium: String,
    large: String,
}

impl Thumbnails {
    pub(super) fn translated() -> Self {
        Self {
            over: None,
            slider: SizeSlider::new(ROW_RANGE, ROW_RANGE.0),
            labels: Labels {
                heading: tr("Thumbnails"),
                slider: tr("Thumbnail size"),
                default: tr("Default"),
                medium: tr("Medium"),
                large: tr("Large"),
            },
        }
    }
}

fn is_over(app: &App, size: &ViewSize) -> bool {
    app.appearance.thumbnails.over.as_ref().is_some_and(|over| {
        shell::view_focus(app) == Some(over.view) && (size.folder)(app) == over.folder.as_ref()
    })
}

/// Syncs the slider to the size shown, unless actively dragged over the same view and folder.
pub(super) fn follow(app: &mut App) -> bool {
    let Some((view, size)) = shell::view_focus(app).and_then(|view| Some((view, size_of(view)?)))
    else {
        return false;
    };
    let shown = (size.shown)(app);
    if is_over(app, size) {
        return app.appearance.thumbnails.slider.follow(shown);
    }
    let folder = (size.folder)(app).cloned();
    let state = &mut app.appearance.thumbnails;
    state.over = Some(Over { view, folder });
    state.slider.restart(size.range, shown);
    true
}

/// The section's controls, in order.
pub(super) fn stops(app: &App) -> &'static [&'static str] {
    if active(app).is_some() { &KEYS } else { &[] }
}

impl Presets {
    fn snaps(&self, labels: &Labels) -> Vec<Snap> {
        vec![
            Snap::labelled(f64::from(self.default), labels.default.clone()),
            Snap::labelled(f64::from(self.medium), labels.medium.clone()),
            Snap::labelled(f64::from(self.large), labels.large.clone()),
        ]
    }

    fn value_text(&self, px: i32) -> String {
        if px == self.default {
            rust_i18n::t!("Default · %{px} px", px = px)
        } else if px == self.medium {
            rust_i18n::t!("Medium · %{px} px", px = px)
        } else if px == self.large {
            rust_i18n::t!("Large · %{px} px", px = px)
        } else {
            rust_i18n::t!("Custom · %{px} px", px = px)
        }
        .into_owned()
    }
}

pub(super) fn section(app: &App) -> Option<El> {
    let size = active(app)?;
    let look = &app.look;
    let labels = &app.appearance.thumbnails.labels;
    let value = size.presets.value_text((size.shown)(app));
    let slider = Slider::new(
        SLIDER,
        |app: &App| &app.appearance.thumbnails.slider.state,
        |app: &mut App| &mut app.appearance.thumbnails.slider.state,
    )
    .snaps(size.presets.snaps(labels))
    .label(labels.slider.clone())
    .value_text(value.clone())
    .wheel(Some(1.0))
    .free_drag(true)
    .on_change(slid)
    .build(app, look);
    let section = col()
        .w_full()
        .min_w(0.0)
        .gap(look.space.xs)
        .child(slider_heading(look, labels.heading.clone(), value))
        .child(slider);
    Some(section)
}

fn slid(app: &mut App, value: f64, change: SliderChange, tx: &mut Tx) {
    if let Some(size) = active(app).filter(|size| is_over(app, size)) {
        let was = ((size.chosen)(app), (size.shown)(app));
        let next = app.appearance.thumbnails.slider.slid(value, change, was);
        if change == SliderChange::Commit && value.round() as i32 == size.presets.default {
            (size.reset)(app, tx);
        } else {
            (size.set)(app, next, tx);
        }
    }
}
