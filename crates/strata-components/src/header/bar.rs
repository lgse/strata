// SPDX-License-Identifier: MIT

//! The bar: Strata's browser header, its action buttons and its window buttons.

use std::rc::Rc;

use rune::{Color, Cursor, El, Icon, Tx, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonMetrics, IconButtonVariant};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::chrome::{HeaderLabels, Shown, WindowAction, WindowButtons, WindowChrome};

/// GTK's `.sidebar-toggle` left margin.
const LEAD: f32 = 5.0;

pub struct Header<'a> {
    key: String,
    look: &'a Look,
    leading: Vec<El>,
    center: Option<El>,
    actions: Vec<El>,
    window: Vec<El>,
}

impl<'a> Header<'a> {
    pub fn new(key: impl Into<String>, look: &'a Look) -> Header<'a> {
        Header {
            key: key.into(),
            look,
            leading: Vec::new(),
            center: None,
            actions: Vec::new(),
            window: Vec::new(),
        }
    }

    /// An element before the location bar: Strata's sidebar toggle.
    pub fn leading(mut self, el: El) -> Self {
        self.leading.push(el);
        self
    }

    pub fn center(mut self, el: El) -> Self {
        self.center = Some(el);
        self
    }

    pub fn action(mut self, el: El) -> Self {
        self.actions.push(el);
        self
    }

    pub fn window_buttons<S: 'static>(
        mut self,
        buttons: WindowButtons,
        chrome: &WindowChrome,
        labels: &HeaderLabels,
        on_action: impl Fn(&mut S, WindowAction, &mut Tx) + 'static,
    ) -> Self {
        let shown = Shown::new(buttons, chrome);
        let on_action = Rc::new(on_action);
        self.window.clear();
        let look = self.look;
        let accent_kit = look.accent_icon_kit();
        let mut button = |shown: bool, suffix: &str, icon: IconName, label: &str, act| {
            if !shown {
                return;
            }
            let on_action = on_action.clone();
            self.window.push(
                action(look, icon, label)
                    .on_press_tx(move |s: &mut S, tx: &mut Tx| on_action(s, act, tx))
                    .build(&accent_kit)
                    .key(format!("{}-{suffix}", self.key))
                    .press_on_return(),
            );
        };
        let (max_icon, max_label) = labels.maximize_face(chrome.maximized);
        button(
            shown.minimize,
            "minimize",
            IconName::Minimize,
            &labels.minimize,
            WindowAction::Minimize,
        );
        button(
            shown.maximize,
            "maximize",
            max_icon,
            max_label,
            WindowAction::ToggleMaximize,
        );
        button(
            shown.close,
            "close",
            IconName::Close,
            &labels.close,
            WindowAction::Close,
        );
        self
    }

    pub fn build(self) -> El {
        let look = self.look;
        let k = &look.kit;
        let middle = match self.center {
            Some(center) => row().grow(1.0).min_w(0.0).items_center().child(center),
            None => row().grow(1.0).min_w(0.0),
        };
        row()
            .key(self.key)
            .w_full()
            .h(look.frame.bar + 2.0 * look.frame.inset)
            .pl(LEAD)
            .pr(trailing_inset(look))
            .gap(look.space.xs)
            .items_center()
            .fill(k.c.bg_deep)
            .border_sides(
                [0.0, 0.0, 1.0, 0.0],
                look.transparency.frosted_border(k.c.border_base),
            )
            .window_drag()
            // GTK's headerbar put the breadcrumbs straight after the leading buttons.
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .children(self.leading)
                    .child(middle),
            )
            .child(
                row()
                    .gap(look.frame.inset)
                    .items_center()
                    .children(self.actions)
                    .children(self.window),
            )
    }
}

pub fn action(look: &Look, icon: IconName, label: &str) -> IconButton {
    IconButton::new(look.icon(icon))
        .variant(IconButtonVariant::Ghost)
        .control_size(control_size(look))
        .help(label.to_owned())
}

const HEADER_PILL_ICON_SIZE: f32 = 14.0;
const HEADER_PILL_MAX_LABEL_W: f32 = 180.0;

/// Style tokens for a [`HeaderPill`] (resolved from `strata_kit::Look` by the host).
#[derive(Clone, Copy, Debug)]
pub struct HeaderPillStyle {
    /// Pill background fill.
    pub fill: Color,
    /// Pill 1 px border colour.
    pub border: Color,
    /// Label and optional leading icon foreground colour.
    pub fg: Color,
}

impl HeaderPillStyle {
    /// Neutral header pill style (`layer_01` fill, `border_base` border, `text_muted` foreground).
    pub fn neutral(look: &Look) -> Self {
        let c = &look.kit.c;
        Self {
            fill: c.layer_01,
            border: c.border_base,
            fg: c.text_muted,
        }
    }
}

/// Builder for a compact indicator pill in the window header bar (for example, an active Git branch).
pub struct HeaderPill<'a> {
    look: &'a Look,
    key: String,
    text: String,
    icon: Option<&'static Icon>,
    style: HeaderPillStyle,
    accessible: Option<String>,
}

/// Starts building a compact indicator pill for [`Header`].
pub fn header_pill<'a>(
    look: &'a Look,
    key: impl Into<String>,
    text: impl Into<String>,
) -> HeaderPill<'a> {
    HeaderPill {
        look,
        key: key.into(),
        text: text.into(),
        icon: None,
        style: HeaderPillStyle::neutral(look),
        accessible: None,
    }
}

impl<'a> HeaderPill<'a> {
    /// Optional leading `14pt` vector icon.
    pub fn icon(mut self, icon: Option<&'static Icon>) -> Self {
        self.icon = icon;
        self
    }

    /// Semantic fill, border, and foreground colours.
    pub fn style(mut self, style: HeaderPillStyle) -> Self {
        self.style = style;
        self
    }

    /// Custom accessible label read by assistive technology (defaults to the visible pill text).
    pub fn accessible(mut self, label: impl Into<String>) -> Self {
        self.accessible = Some(label.into());
        self
    }

    fn build_base(self) -> El {
        let look = self.look;
        let k = &look.kit;
        let accessible = self.accessible.unwrap_or_else(|| self.text.clone());
        let label = text(self.text.clone())
            .font(k.ty.ui_compact)
            .color(self.style.fg)
            .max_w(HEADER_PILL_MAX_LABEL_W)
            .truncate()
            .shrink()
            .min_w(0.0)
            .help_when_truncated(self.text)
            .a11y_hidden();
        let mut pill = row()
            .key(self.key)
            .label(accessible)
            .min_h(look.frame.control)
            .px(look.space.sm)
            .gap(look.space.xs)
            .items_center()
            .shrink()
            .min_w(0.0)
            .radius(look.round(k.radius.md))
            .fill(self.style.fill)
            .border(1.0, self.style.border);
        if let Some(art) = self.icon {
            pill = pill.child(
                icon(art, HEADER_PILL_ICON_SIZE)
                    .color(self.style.fg)
                    .a11y_hidden(),
            );
        }
        pill.child(label)
    }

    /// Builds a non-interactive status pill.
    pub fn build(self) -> El {
        self.build_base().role("status")
    }

    /// Builds an interactive button pill whose primary press invokes `on_press` and consumes
    /// window drag inside [`Header`].
    pub fn build_interactive<S: 'static>(self, on_press: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        let k = &self.look.kit;
        self.build_base()
            .role("button")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .focus_ring(2.0, -2.0, k.c.border_focus)
            .press_on_return()
            .on_press_tx(on_press)
    }
}

/// Non-interactive warning icon for a pane or column header (e.g. partial listing).
pub fn warning_icon(look: &Look, key: impl Into<String>, message: &str) -> El {
    let size = look.icon_size.sm;
    el().key(key.into())
        .role("image")
        .size(size, size)
        .label(message.to_owned())
        .description(message.to_owned())
        .help(message.to_owned())
        .center()
        .child(
            icon(look.icon(IconName::Warning), size)
                .color(look.kit.c.icon_accent)
                .a11y_hidden(),
        )
}

/// Horizontal trailing inset for top-bar chrome so the rightmost square action button sits
/// equidistant from the top and right edges across frame densities and text sizes.
pub fn trailing_inset(look: &Look) -> f32 {
    let bar_height = look.frame.bar + 2.0 * look.frame.inset;
    let (_, button_size) = control_spec(look);
    ((bar_height - 1.0 - button_size) / 2.0)
        .round()
        .max(look.space.xs)
}

fn control_size(look: &Look) -> ControlSize {
    control_spec(look).0
}

fn control_spec(look: &Look) -> (ControlSize, f32) {
    let m = look
        .kit
        .metrics
        .icon_button
        .unwrap_or_else(|| IconButtonMetrics::kit(&look.kit));
    let points = look.frame.control;
    [
        (m.mini.size, ControlSize::Mini),
        (m.small.size, ControlSize::Small),
        (m.regular.size, ControlSize::Regular),
        (m.large.size, ControlSize::Large),
        (m.extra_large.size, ControlSize::ExtraLarge),
    ]
    .into_iter()
    .min_by(|a, b| (a.0 - points).abs().total_cmp(&(b.0 - points).abs()))
    .map_or((ControlSize::Regular, m.regular.size), |(width, size)| {
        (size, width)
    })
}
