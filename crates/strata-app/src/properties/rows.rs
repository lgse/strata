// SPDX-License-Identifier: MIT

//! The Properties dialog's sections and rows, as GTK's `.properties-*` styles drew them.

use rune::{Color, El, TextStyle, col, el, icon, row, text};
use rune_kit::Spinner;
use strata_components::dialog::keep_words_whole;
use strata_kit::{icons::IconName, look::Look, typography::gtk_ui};

/// The side padding of every section.
pub(crate) const PAD_X: f32 = 20.0;
/// A detail label's least width, and the gap before its value.
const LABEL_MIN_W: f32 = 90.0;
const LABEL_GAP: f32 = 12.0;
const ROW_MIN_H: f32 = 28.0;
/// The gap GTK's body box left between sections.
pub(crate) const SECTION_GAP: f32 = 12.0;

/// The interface font at `em`, one GTK line tall.
pub(crate) fn font(look: &Look, em: f32, weight: f32) -> TextStyle {
    gtk_ui(look.kit.ty.ui, em, weight)
}

/// The small bold caps of row labels and section titles (`.properties-row-label`, 0.76em).
pub(crate) fn label_font(look: &Look) -> TextStyle {
    font(look, 0.76, 700.0)
}

/// The faint rules between rows (`alpha(@strata_border, 0.18)`).
pub(crate) fn rule(look: &Look) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * 0.18)
}

/// A block of detail rows (`.properties-details`), each ruled off from the next.
pub(crate) fn details(look: &Look, key: String, rows: Vec<El>) -> El {
    let count = rows.len();
    let ruled = rows.into_iter().enumerate().map(|(index, row)| {
        if index + 1 < count {
            row.min_h(ROW_MIN_H + 1.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], rule(look))
                .border_layout()
        } else {
            row
        }
    });
    col()
        .key(key)
        .w_full()
        .pt(8.0)
        .pb(10.0)
        .px(PAD_X)
        .children(ruled)
}

pub(crate) struct DetailRow<'a> {
    heading: &'a str,
    value: &'a str,
    description: Option<&'a str>,
    suffix: Option<El>,
    selectable: bool,
}

impl<'a> DetailRow<'a> {
    pub(crate) fn new(heading: &'a str, value: &'a str) -> Self {
        Self {
            heading,
            value,
            description: None,
            suffix: None,
            selectable: false,
        }
    }

    pub(crate) fn description(mut self, description: &'a str) -> Self {
        self.description = Some(description);
        self
    }

    pub(crate) fn maybe_suffix(mut self, suffix: Option<El>) -> Self {
        self.suffix = suffix;
        self
    }

    pub(crate) fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    /// The label, then the value on one line cut in the middle (`.properties-row`).
    pub(crate) fn build(self, look: &Look) -> El {
        let kit = &look.kit;
        let mut val = text(self.value.to_owned())
            .label(self.value.to_owned())
            .font(font(look, 1.0, 400.0))
            .color(kit.c.text_base)
            .grow(1.0)
            .min_w(0.0)
            .truncate_middle();
        if self.selectable {
            val = val.selectable(true).selection_color(kit.selection());
        }
        if let Some(desc) = self.description {
            val = val.description(desc.to_owned());
        }
        let mut line = row()
            .w_full()
            .min_h(ROW_MIN_H)
            .gap(LABEL_GAP)
            .center_y()
            .child(
                text(keep_words_whole(self.heading))
                    .label(self.heading.to_owned())
                    .font(label_font(look))
                    .color(kit.c.text_muted)
                    .min_w(LABEL_MIN_W),
            )
            .child(val);
        if let Some(end) = self.suffix {
            line = line.child(end);
        }
        line
    }
}

pub(crate) fn spinner_el(look: &Look, key: String, label: String) -> El {
    el().key(key).role("progressbar").label(label).child(
        Spinner::new()
            .size(look.icon_size.sm)
            .build(&look.kit)
            .a11y_hidden(),
    )
}

pub(crate) fn warning_el(look: &Look, key: String, message: &str) -> El {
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
