// SPDX-License-Identifier: MIT

use rune::{El, TextStyle, Tx, col, row, spacer, text};
use strata_components::controls::slider::{Range, Slider, SliderChange, SliderState, Snap};
use strata_core::i18n::tr;
use strata_desktop::settings::{DensityPresets, Preferences, store_density_px, stored_density_px};
use strata_kit::{density::Scale, look::Look};

use crate::{App, shell};

/// One of the two densities: its scale, where it is saved, and its slider's keys.
pub(crate) struct Density {
    scale: Scale,
    saved: fn(&Preferences) -> (&str, u8),
    to_save: fn(&mut Preferences) -> (&mut String, &mut u8),
    pub(super) keys: [&'static str; 3],
    label: fn(&Labels) -> &String,
    state: fn(&App) -> &SliderState,
    state_mut: fn(&mut App) -> &mut SliderState,
}

pub(crate) const FRAME: Density = Density {
    scale: strata_kit::density::FRAME,
    saved: |saved| (&saved.frame_density, saved.frame_density_custom_px),
    to_save: |saved| (&mut saved.frame_density, &mut saved.frame_density_custom_px),
    keys: [
        "appearance-frame",
        "appearance-frame-snap-0",
        "appearance-frame-snap-1",
    ],
    label: |labels| &labels.frame,
    state: |app| &app.appearance.density.frame,
    state_mut: |app| &mut app.appearance.density.frame,
};

pub(crate) const CONTENT: Density = Density {
    scale: strata_kit::density::CONTENT,
    saved: |saved| (&saved.browser_density, saved.browser_density_custom_px),
    to_save: |saved| {
        (
            &mut saved.browser_density,
            &mut saved.browser_density_custom_px,
        )
    },
    keys: [
        "appearance-content",
        "appearance-content-snap-0",
        "appearance-content-snap-1",
    ],
    label: |labels| &labels.content,
    state: |app| &app.appearance.density.content,
    state_mut: |app| &mut app.appearance.density.content,
};

/// The sliders' state, kept aligned with saved density preferences.
pub(crate) struct Sliders {
    frame: SliderState,
    content: SliderState,
    /// The words, translated once: the language changes only on restart.
    labels: Labels,
}

pub(crate) struct Labels {
    frame: String,
    content: String,
    compact: String,
    airy: String,
}

impl Sliders {
    pub(crate) fn translated() -> Self {
        Self {
            frame: FRAME.slider_state(FRAME.scale.compact),
            content: CONTENT.slider_state(CONTENT.scale.compact),
            labels: Labels {
                frame: tr("Frame"),
                content: tr("Content"),
                compact: tr("Compact"),
                airy: tr("Airy"),
            },
        }
    }
}

impl Density {
    fn presets(&self) -> DensityPresets {
        DensityPresets {
            compact: self.scale.compact,
            airy: self.scale.airy,
            max: self.scale.max,
        }
    }

    /// The px `saved` holds for this density.
    pub(crate) fn saved(&self, saved: &Preferences) -> u8 {
        let (mode, custom_px) = (self.saved)(saved);
        stored_density_px(self.presets(), mode, custom_px)
    }

    fn slider_state(&self, px: u8) -> SliderState {
        let range = Range::new(0.0, f64::from(self.scale.max), 1.0)
            .page(f64::from(self.scale.airy - self.scale.compact));
        SliderState::new(f64::from(px), range)
    }

    /// Syncs the slider to the saved value unless a pointer drag is active.
    /// Returns `true` when the slider's value changed.
    pub(crate) fn follow_saved(&self, app: &mut App) -> bool {
        let target = f64::from(self.saved(shell::preferences(app)));
        let state = (self.state_mut)(app);
        if state.dragging() || state.value() == target {
            return false;
        }
        state.set_value(target);
        true
    }

    /// Saves `px` when it is not what is saved, and has the look follow it.
    fn save(&self, app: &mut App, px: u8) {
        if self.saved(shell::preferences(app)) == px {
            return;
        }
        let (presets, to_save) = (self.presets(), self.to_save);
        shell::saved(app).change(|saved| {
            let (mode, custom_px) = to_save(saved);
            store_density_px(presets, px, mode, custom_px);
        });
        shell::follow_look(app);
    }

    fn value_text(&self, px: u8) -> String {
        if px == self.scale.compact {
            rust_i18n::t!("Compact · %{px} px", px = px)
        } else if px == self.scale.airy {
            rust_i18n::t!("Airy · %{px} px", px = px)
        } else {
            rust_i18n::t!("Custom · %{px} px", px = px)
        }
        .into_owned()
    }

    fn slider(&'static self, app: &App) -> El {
        let look = &app.look;
        let labels = &app.appearance.density.labels;
        let px = self.scale.clamp((self.state)(app).value().round() as u8);
        let title = (self.label)(labels).clone();
        let summary = self.value_text(px);
        let slider = Slider::new(self.keys[0], self.state, self.state_mut)
            .snaps(vec![
                Snap::labelled(f64::from(self.scale.compact), labels.compact.clone()),
                Snap::labelled(f64::from(self.scale.airy), labels.airy.clone()),
            ])
            .label(title.clone())
            .value_text(summary.clone())
            .on_change(move |app: &mut App, value, _: SliderChange, _: &mut Tx| {
                self.save(app, self.scale.clamp(value.round() as u8));
            })
            .build(app, look);
        col()
            .w_full()
            .min_w(0.0)
            .gap(look.space.xs)
            .child(slider_heading(look, title, summary))
            .child(slider)
    }
}

/// What a slider sets, and its value muted at the row's end.
pub(super) fn slider_heading(look: &Look, title: String, value: String) -> El {
    let kit = &look.kit;
    let value_font = TextStyle {
        size: (kit.ty.ui.size * 0.9).round().max(1.0),
        ..kit.ty.mono
    };
    row()
        .w_full()
        .min_w(0.0)
        .gap(look.space.md)
        .items_center()
        .child(
            text(title)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
        .child(spacer().a11y_hidden())
        .child(
            text(value)
                .font(value_font)
                .color(kit.c.text_muted)
                .shrink()
                .min_w(0.0)
                .truncate(),
        )
}

/// Syncs both density sliders to saved preferences unless actively dragged.
pub(crate) fn follow_saved(app: &mut App) -> bool {
    FRAME.follow_saved(app) | CONTENT.follow_saved(app)
}

pub(super) fn sliders(app: &App) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(app.look.space.md)
        .px(app.look.space.md)
        .py(app.look.space.xxs)
        .child(FRAME.slider(app))
        .child(CONTENT.slider(app))
}
