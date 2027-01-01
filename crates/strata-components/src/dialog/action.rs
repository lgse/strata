// SPDX-License-Identifier: MIT

//! The action dialog: a header, a body and a footer of buttons, in the shell.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::{Anim, Color, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{ButtonVariant, Spinner};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::chrome::Chrome;
use super::footer_button::{self, FooterButton};
use super::shell::DialogShell;
use super::text::{attach_leading_bullets, keep_words_whole};
use super::tool::{self, ToolButton};
use super::{ICON_BOX, ICON_BOX_RADIUS};
use crate::contract::{Entry, EntryId, EntryKind, OwnedGlyph};
use crate::scroll::{Bar, BarLook, BarMode, anchor};
use crate::thumbnails::entry_glyph;

/// The emphasis of a dialog's icon box or of its primary button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Accent,
    /// An error or a risk on the icon box, a destructive action on the button.
    Danger,
}

/// Where focus starts when the dialog opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    First,
    /// The primary button: a confirmation, so Enter confirms.
    Primary,
    /// The secondary button (Cancel), when Enter should keep things as they are.
    Secondary,
    Action(String),
    Close,
}

/// The parts of a dialog keyed `<key>-<part>`, which an action id can't take.
pub const RESERVED: &[&str] = &[
    "dialog",
    "layer",
    "body",
    "body-scrollbar",
    "title",
    "subtitle",
    "primary",
    "secondary",
    "loading",
    "close",
    "closing-shield",
];

/// GTK's `.action-dialog-header`, `-body` and `-actions` spacing.
const PAD_X: f32 = 20.0;
const HEADER_GAP: f32 = 12.0;
const HEADING_GAP: f32 = 1.0;
const BODY_PAD_Y: f32 = 14.0;
const BODY_GAP: f32 = 12.0;
const TOOL_FOOTER_PAD_TOP: f32 = 12.0;
const FOOTER_GAP: f32 = 8.0;
/// GTK's `.action-dialog-close`: 28 px of content in 4 px padding around a 16 px glyph.
const CLOSE_SIZE: f32 = 36.0;
const CLOSE_ICON: f32 = 16.0;
const CLOSE_RADIUS: f32 = 5.0;
/// The header and footer rules: GTK's `alpha(@strata_border, 0.22)`.
const RULE_ALPHA: f32 = 0.22;

const BODY_BAR_EDGE_INSET: f32 = 2.0;
const BODY_BAR_END_INSET: f32 = 4.0;
const MAX_KEPT_BARS: usize = 64;

thread_local! {
    static BODY_BARS: RefCell<HashMap<(u64, String), Bar>> = RefCell::new(HashMap::new());
    static FOOTER_WIDTHS: RefCell<HashMap<(u64, String), f32>> = RefCell::new(HashMap::new());
    static HEADER_HEIGHTS: RefCell<HashMap<(u64, String), f32>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy)]
struct FooterFit {
    pad_x: f32,
    needed: f32,
    /// [`Self::needed`] with every button at least [`footer_button::MIN_WIDTH`] wide.
    even: f32,
    multi: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FooterLayout {
    Stacked,
    Natural,
    Even,
}

impl FooterFit {
    fn layout(self, footer_width: f32) -> FooterLayout {
        let available = (footer_width - self.pad_x).max(0.0) + 0.5;
        if self.multi && self.needed > available {
            FooterLayout::Stacked
        } else if self.even > available {
            FooterLayout::Natural
        } else {
            FooterLayout::Even
        }
    }
}

fn dialog_layout_id(key: &str) -> (u64, String) {
    (rune::current_runtime_id(), key.to_owned())
}

fn stored_footer_width(id: &(u64, String)) -> Option<f32> {
    FOOTER_WIDTHS.with(|widths| widths.borrow().get(id).copied())
}

fn release_footer_width(key: &str) {
    let id = dialog_layout_id(key);
    FOOTER_WIDTHS.with(|widths| {
        widths.borrow_mut().remove(&id);
    });
}

fn record_footer_width(
    id: &(u64, String),
    width: f32,
    fit: FooterFit,
    drawn: FooterLayout,
) -> bool {
    FOOTER_WIDTHS.with(|widths| {
        let mut widths = widths.borrow_mut();
        if widths.len() >= MAX_KEPT_BARS && !widths.contains_key(id) {
            widths.clear();
        }
        widths.insert(id.clone(), width);
    });
    fit.layout(width) != drawn
}

fn stored_header_height(id: &(u64, String)) -> Option<f32> {
    HEADER_HEIGHTS.with(|heights| heights.borrow().get(id).copied())
}

fn release_header_height(key: &str) {
    let id = dialog_layout_id(key);
    HEADER_HEIGHTS.with(|heights| {
        heights.borrow_mut().remove(&id);
    });
}

fn close_button_top(header_height: f32, close_size: f32) -> f32 {
    ((header_height - close_size) * 0.5).max(0.0)
}

fn record_header_height(id: &(u64, String), height: f32, prev_top: f32, close_size: f32) -> bool {
    HEADER_HEIGHTS.with(|heights| {
        let mut heights = heights.borrow_mut();
        if heights.len() >= MAX_KEPT_BARS && !heights.contains_key(id) {
            heights.clear();
        }
        heights.insert(id.clone(), height);
    });
    (close_button_top(height, close_size) - prev_top).abs() > 0.25
}

fn estimated_header_height(look: &Look, chrome: Chrome, has: [bool; 3]) -> f32 {
    let [has_icon, has_subtitle, has_loading] = has;
    let mut content_h = title_font(look).line_px();
    if has_subtitle {
        content_h += HEADING_GAP + subtitle_font(look).line_px();
    }
    if has_icon {
        content_h = content_h.max(icon_box_side(look) + 2.0);
    }
    if has_loading {
        content_h = content_h.max(look.icon_size.md);
    }
    let rule = if chrome.header_rule { 1.0 } else { 0.0 };
    chrome.header_top + chrome.header_bottom + content_h.max(CLOSE_SIZE) + rule
}

fn body_bar(key: &str) -> Bar {
    let id = (rune::current_runtime_id(), key.to_owned());
    BODY_BARS.with(|bars| {
        let mut bars = bars.borrow_mut();
        if let Some(existing) = bars.get(&id)
            && existing.is_shared()
        {
            return existing.clone();
        }
        bars.retain(|_, bar| bar.is_shared());
        if bars.len() >= MAX_KEPT_BARS {
            bars.clear();
        }
        let bar = Bar::new();
        bar.set_mode(BarMode::Always);
        bars.insert(id, bar.clone());
        bar
    })
}

fn release_body_bar(key: &str) {
    let id = (rune::current_runtime_id(), key.to_owned());
    BODY_BARS.with(|bars| {
        let mut bars = bars.borrow_mut();
        bars.remove(&id);
        bars.retain(|_, bar| bar.is_shared());
    });
}

fn body_bar_look(look: &Look) -> BarLook {
    let mut bar_look = BarLook::app(look);
    bar_look.edge = BODY_BAR_EDGE_INSET;
    bar_look.ends = BODY_BAR_END_INSET;
    bar_look
}

/// A body item: an element, or message text drawn with the look at build time.
enum Body {
    El(Box<El>),
    Message(String),
    Selectable(String, String),
}

/// A button's or a dismissal's handler, with the change's `Tx`.
pub(super) type Handler<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

struct Action<S> {
    key: String,
    label: String,
    accessible_label: Option<String>,
    danger: bool,
    icon: Option<IconName>,
    on_press: Option<Handler<S>>,
}

/// Cap wrapped header titles at two lines so very long names never crush the dialog body.
const TITLE_MAX_LINES: usize = 2;

impl<S: 'static> Action<S> {
    fn new(key: String, label: String, danger: bool, on_press: Handler<S>) -> Self {
        Action {
            key,
            label,
            accessible_label: None,
            danger,
            icon: None,
            on_press: Some(on_press),
        }
    }

    fn button(&self, look: &Look, variant: ButtonVariant, layout: FooterLayout) -> El {
        let kind = footer_button::Kind::of(variant);
        let (width, offset, ring) = footer_button::focus_ring(kind, look);
        let el = footer_button::build(
            look,
            FooterButton {
                kind,
                label: self.label.clone(),
                accessible_label: self
                    .accessible_label
                    .clone()
                    .unwrap_or_else(|| self.label.clone()),
                glyph: None,
                on_press: self.on_press.clone(),
            },
        )
        .key(self.key.clone())
        .focus_ring(width, offset, ring);
        match layout {
            FooterLayout::Stacked => el.w_full(),
            FooterLayout::Natural => el.shrink(),
            FooterLayout::Even => el.min_w(footer_button::MIN_WIDTH).shrink(),
        }
    }
}

impl<S: 'static> Action<S> {
    fn tool_button(&self, look: &Look, width: f32, (stacked, fill): (bool, bool)) -> El {
        let b = tool::build(
            look,
            ToolButton {
                label: self.label.clone(),
                accessible_label: self.accessible_label.clone().unwrap_or(self.label.clone()),
                glyph: self.icon.unwrap_or(IconName::Info),
                on_press: self.on_press.clone(),
            },
        )
        .key(self.key.clone())
        .focus_ring(2.0, 1.0, look.kit.c.text_accent.alpha(0.48));
        if stacked {
            b.w_full()
        } else if fill {
            b.w(width).grow(1.0)
        } else {
            b.w(width)
        }
    }
}

/// The header and footer rules.
fn rule_color(look: &Look) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * RULE_ALPHA)
}

fn footer_fit<S>(
    footer: &[(&Action<S>, ButtonVariant)],
    look: &Look,
    (tool_width, start_w): (Option<f32>, Option<f32>),
    pad_x: f32,
) -> FooterFit {
    let buttons_w = |min: f32| -> f32 {
        match tool_width {
            Some(w) => w * footer.len() as f32,
            None => footer
                .iter()
                .map(|(action, _)| footer_button::natural_width(look, &action.label).max(min))
                .sum(),
        }
    };
    let gaps_w = FOOTER_GAP * footer.len().saturating_sub(1) as f32;
    let start_w = start_w.map_or(0.0, |w| w + FOOTER_GAP);
    FooterFit {
        pad_x: 2.0 * pad_x,
        needed: buttons_w(0.0) + gaps_w + start_w,
        even: buttons_w(footer_button::MIN_WIDTH) + gaps_w + start_w,
        multi: footer.len() + usize::from(start_w > 0.0) > 1,
    }
}

fn autofocus_button<S: 'static>(el: El, key: &str, show_ring: bool) -> El {
    let el = el.autofocus();
    if !show_ring {
        return el;
    }
    let key = key.to_owned();
    // Modal autofocus inherits pointer modality when opened via shortcuts such as
    // Shift+Delete or async prompts; promote focus_visible once on mount so the
    // button's ring/halo renders on the initial frame without firing on later clicks.
    el.on_mount(move |_: &mut S, tx: &mut Tx| {
        if tx.focused() == Some(key.as_str()) && !tx.focus_visible() {
            tx.focus(key.clone(), true);
        } else {
            tx.live_only();
        }
    })
}

/// An entry's header icon for [`StrataDialog::entry_icon`]: its default catalog icon plus any
/// custom glyph or colour tint.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryIcon {
    pub kind: EntryKind,
    pub icon: String,
    pub icon_category: Option<strata_kit::icons::FileCategory>,
    pub glyph: Option<OwnedGlyph>,
    pub color: Option<Color>,
}

impl EntryIcon {
    pub fn new(kind: EntryKind, icon: impl Into<String>) -> Self {
        Self {
            kind,
            icon: icon.into(),
            icon_category: None,
            glyph: None,
            color: None,
        }
    }

    pub fn icon_category(mut self, category: strata_kit::icons::FileCategory) -> Self {
        self.icon_category = Some(category);
        self
    }

    pub fn maybe_icon_category(
        mut self,
        category: Option<strata_kit::icons::FileCategory>,
    ) -> Self {
        self.icon_category = category;
        self
    }

    pub fn glyph(mut self, glyph: OwnedGlyph) -> Self {
        self.glyph = Some(glyph);
        self
    }

    pub fn maybe_glyph(mut self, glyph: Option<OwnedGlyph>) -> Self {
        self.glyph = glyph;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn maybe_color(mut self, color: Option<Color>) -> Self {
        self.color = color;
        self
    }
}

enum HeaderIcon {
    Name(IconName),
    Entry(EntryIcon),
}

pub struct StrataDialog<S> {
    key: String,
    title: String,
    title_elide_middle: bool,
    subtitle: Option<String>,
    icon: Option<HeaderIcon>,
    icon_tone: Option<Tone>,
    tone: Tone,
    body: Vec<Body>,
    actions: Vec<Action<S>>,
    secondary: Option<Action<S>>,
    primary: Option<Action<S>>,
    initial: Focus,
    initial_focus_ring: bool,
    primary_enabled: bool,
    secondary_enabled: bool,
    default_button: bool,
    expose_subtitle: bool,
    loading: Option<String>,
    close_label: String,
    closable: bool,
    flex_body: bool,
    flush_body: bool,
    fill_height: bool,
    footer_start: Option<(El, f32)>,
    tool_actions: bool,
    fill_actions: bool,
    chrome: Chrome,
    shell: DialogShell<S>,
    dismiss: Handler<S>,
}

impl<S: 'static> StrataDialog<S> {
    pub fn new(
        key: impl Into<String>,
        title: impl Into<String>,
        on_dismiss: impl Fn(&mut S) + 'static,
    ) -> Self {
        let key = key.into();
        let title = title.into();
        let dismiss: Handler<S> = Rc::new(move |s, _| on_dismiss(s));
        let shell_dismiss = dismiss.clone();
        StrataDialog {
            shell: DialogShell::new(key.clone(), title.clone(), |_| {})
                .border_layout(true)
                .on_dismiss_tx(move |s: &mut S, tx: &mut Tx| shell_dismiss(s, tx)),
            key,
            title,
            title_elide_middle: false,
            subtitle: None,
            icon: None,
            icon_tone: None,
            tone: Tone::Accent,
            body: Vec::new(),
            actions: Vec::new(),
            secondary: None,
            primary: None,
            initial: Focus::First,
            initial_focus_ring: false,
            primary_enabled: true,
            secondary_enabled: true,
            default_button: true,
            expose_subtitle: false,
            loading: None,
            close_label: String::new(),
            closable: true,
            flex_body: false,
            flush_body: false,
            fill_height: false,
            footer_start: None,
            tool_actions: false,
            fill_actions: false,
            chrome: Chrome::ACTION,
            dismiss,
        }
    }

    pub fn on_dismiss_tx(mut self, on_dismiss: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        let dismiss: Handler<S> = Rc::new(on_dismiss);
        let shell_dismiss = dismiss.clone();
        self.shell = self
            .shell
            .on_dismiss_tx(move |s: &mut S, tx: &mut Tx| shell_dismiss(s, tx));
        self.dismiss = dismiss;
        self
    }

    /// Shown while true.
    pub fn open(mut self, open: bool) -> Self {
        self.shell = self.shell.open(open);
        self
    }

    /// Places the ellipsis in the middle when a title is clamped to [`TITLE_MAX_LINES`],
    /// keeping both the start and trailing characters (such as a file extension).
    pub fn title_elide_middle(mut self, elide_middle: bool) -> Self {
        self.title_elide_middle = elide_middle;
        self
    }

    /// The line under the title; assistive technology reads it as the dialog's description.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn expose_subtitle(mut self, expose: bool) -> Self {
        self.expose_subtitle = expose;
        self
    }

    /// The icon in the header's box.
    pub fn icon(mut self, name: IconName) -> Self {
        self.icon = Some(HeaderIcon::Name(name));
        self
    }

    /// An entry's icon (with optional custom glyph or colour) in the header's box.
    pub fn entry_icon(mut self, icon: EntryIcon) -> Self {
        self.icon = Some(HeaderIcon::Entry(icon));
        self
    }

    /// The primary button's tone, and the icon box's unless [`Self::icon_tone`] sets its own.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn icon_tone(mut self, tone: Tone) -> Self {
        self.icon_tone = Some(tone);
        self
    }

    pub fn child(mut self, child: El) -> Self {
        self.body.push(Body::El(Box::new(child)));
        self
    }

    /// Adds `children` to the body, top to bottom.
    pub fn children(mut self, children: impl IntoIterator<Item = El>) -> Self {
        self.body
            .extend(children.into_iter().map(|c| Body::El(Box::new(c))));
        self
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.body.push(Body::Message(message.into()));
        self
    }

    /// A [`StrataDialog::message`] the user can select, keyed `key`.
    pub fn selectable_message(
        mut self,
        key: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        self.body.push(Body::Selectable(key.into(), message.into()));
        self
    }

    pub fn primary(self, label: impl Into<String>, on_press: impl Fn(&mut S) + 'static) -> Self {
        self.primary_tx(label, move |s, _| on_press(s))
    }

    /// [`StrataDialog::primary`] with the press's `Tx`.
    pub fn primary_tx(
        mut self,
        label: impl Into<String>,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        let key = format!("{}-primary", self.key);
        self.primary = Some(Action::new(key, label.into(), false, Rc::new(on_press)));
        self
    }

    pub fn primary_enabled(mut self, enabled: bool) -> Self {
        self.primary_enabled = enabled;
        self
    }

    pub fn default_button(mut self, default: bool) -> Self {
        self.default_button = default;
        self
    }

    /// The secondary button, before the primary: usually Cancel or Close.
    pub fn secondary(self, label: impl Into<String>, on_press: impl Fn(&mut S) + 'static) -> Self {
        self.secondary_tx(label, move |s, _| on_press(s))
    }

    /// [`StrataDialog::secondary`] with the press's `Tx`.
    pub fn secondary_tx(
        mut self,
        label: impl Into<String>,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        let key = format!("{}-secondary", self.key);
        self.secondary = Some(Action::new(key, label.into(), false, Rc::new(on_press)));
        self
    }

    pub fn secondary_enabled(mut self, enabled: bool) -> Self {
        self.secondary_enabled = enabled;
        self
    }

    /// Sets the accessible name of the secondary button when its drawn label is shortened.
    pub fn secondary_accessible_label(mut self, label: impl Into<String>) -> Self {
        debug_assert!(
            self.secondary.is_some(),
            "secondary_accessible_label called without a secondary button on dialog {:?}",
            self.key
        );
        if let Some(secondary) = &mut self.secondary {
            secondary.accessible_label = Some(label.into());
        }
        self
    }

    pub fn action(
        self,
        id: &str,
        label: impl Into<String>,
        on_press: impl Fn(&mut S) + 'static,
    ) -> Self {
        self.action_tx(id, label, move |s, _| on_press(s))
    }

    /// [`StrataDialog::action`] with the press's `Tx`.
    pub fn action_tx(
        self,
        id: &str,
        label: impl Into<String>,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.push_action(id, label, false, on_press)
    }

    /// An extra footer action styled with the danger variant (e.g. Format in Drive Properties).
    pub fn danger_action_tx(
        self,
        id: &str,
        label: impl Into<String>,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        self.push_action(id, label, true, on_press)
    }

    fn push_action(
        mut self,
        id: &str,
        label: impl Into<String>,
        danger: bool,
        on_press: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> Self {
        debug_assert!(
            !RESERVED.contains(&id),
            "action id {id:?} would collide with the dialog's own <key>-{id}"
        );
        debug_assert!(
            !self
                .actions
                .iter()
                .any(|a| a.key == format!("{}-{id}", self.key)),
            "two actions share the id {id:?}"
        );
        let key = format!("{}-{id}", self.key);
        self.actions
            .push(Action::new(key, label.into(), danger, Rc::new(on_press)));
        self
    }

    /// Sets the accessible name of an extra action when its drawn label is shortened.
    pub fn action_accessible_label(self, id: &str, label: impl Into<String>) -> Self {
        let label = label.into();
        self.edit_action(id, move |action| action.accessible_label = Some(label))
    }

    /// The glyph a [`Self::tool_actions`] footer draws before an extra action's label.
    pub fn action_icon(self, id: &str, glyph: IconName) -> Self {
        self.edit_action(id, move |action| action.icon = Some(glyph))
    }

    /// Draws the extra actions as GTK's properties actions: outlined, iconed and equally wide.
    pub fn tool_actions(mut self, on: bool) -> Self {
        self.tool_actions = on;
        self
    }

    /// Stretches the [`Self::tool_actions`] buttons across the footer, as GTK's homogeneous box did.
    pub fn fill_actions(mut self, on: bool) -> Self {
        self.fill_actions = on;
        self
    }

    /// Leaves the body without padding or gaps, for children that bring their own.
    /// The header's and footer's padding and rule: `Chrome::ACTION` unless a dialog class
    /// gave GTK's panel its own.
    pub fn chrome(mut self, chrome: Chrome) -> Self {
        self.chrome = chrome;
        self
    }

    pub fn flush_body(mut self, on: bool) -> Self {
        self.flush_body = on;
        self
    }

    pub fn action_enabled(self, id: &str, enabled: bool) -> Self {
        self.edit_action(id, move |action| {
            if !enabled {
                action.on_press = None;
            }
        })
    }

    fn edit_action(mut self, id: &str, edit: impl FnOnce(&mut Action<S>)) -> Self {
        let key = format!("{}-{id}", self.key);
        let found = self.actions.iter_mut().find(|a| a.key == key);
        debug_assert!(
            found.is_some(),
            "action {id:?} names no action of dialog {:?}",
            self.key
        );
        if let Some(action) = found {
            edit(action);
        }
        self
    }

    pub fn initial_focus(mut self, focus: Focus) -> Self {
        self.initial = focus;
        self
    }

    /// Shows the keyboard focus ring on the initially focused button even when the dialog
    /// opens without keyboard modality. Off by default: GTK's `focus_button` hid it.
    pub fn initial_focus_ring(mut self, show: bool) -> Self {
        self.initial_focus_ring = show;
        self
    }

    /// See [`DialogShell::blocking`].
    pub fn blocking(mut self, blocking: bool) -> Self {
        self.shell = self.shell.blocking(blocking);
        self
    }

    /// See [`DialogShell::stacked`].
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.shell = self.shell.stacked(stacked);
        self
    }

    /// See [`DialogShell::width`].
    pub fn width(mut self, width: f32) -> Self {
        self.shell = self.shell.width(width);
        self
    }

    /// A fixed panel height, capped by the window; the body fills what the header and footer
    /// leave, so a growing child takes the rest.
    pub fn height(mut self, height: f32) -> Self {
        self.shell = self.shell.height(height);
        self.fill_height = true;
        self
    }

    /// A control at the footer's start, before the buttons, as GTK prepended to its actions;
    /// `natural_width` decides when the footer stacks.
    pub fn footer_start(mut self, control: El, natural_width: f32) -> Self {
        self.footer_start = Some((control, natural_width));
        self
    }

    /// See [`DialogShell::reduced_motion`].
    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.shell = self.shell.reduced_motion(reduced);
        self
    }

    /// See [`DialogShell::return_focus`].
    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.shell = self.shell.return_focus(key);
        self
    }

    /// A spinner in the header while `Some`, described by the text: "Calculating…".
    pub fn loading(mut self, description: Option<String>) -> Self {
        self.loading = description;
        self
    }

    pub fn close_label(mut self, label: impl Into<String>) -> Self {
        self.close_label = label.into();
        self
    }

    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Lays body children directly inside the scrollable body column so shrinking children
    /// (such as a bounded scrollable list) flex-shrink before the body itself overflows and
    /// scrolls, keeping sibling messages visible on short viewports while still clipping and
    /// scrolling overflow at large text sizes.
    pub fn flex_body(mut self, flex: bool) -> Self {
        self.flex_body = flex;
        self
    }

    /// Pushes the dialog onto `layer`, the overlays `rune_kit::root` mounts, when open.
    pub fn build(mut self, look: &Look, layer: &mut Vec<El>) {
        if !self.shell.is_open() {
            release_body_bar(&self.key);
            release_footer_width(&self.key);
            release_header_height(&self.key);
            self.shell.build(look, layer);
            return;
        }
        if !self.primary_enabled
            && let Some(p) = &mut self.primary
        {
            p.on_press = None;
        }
        if !self.secondary_enabled
            && let Some(s) = &mut self.secondary
        {
            s.on_press = None;
        }
        let start = self.footer_start.take();
        let show_initial_ring = self.initial_focus_ring;

        let footer = self.footer_actions(self.tone == Tone::Danger);
        // Only buttons that can take focus count for Tab and the footer's arrows.
        let focusable: Vec<usize> = (0..footer.len())
            .filter(|&i| footer[i].0.on_press.is_some())
            .collect();
        let initial_key = match &self.initial {
            Focus::First | Focus::Close => None,
            Focus::Primary => self.primary.as_ref().map(|a| a.key.clone()),
            Focus::Secondary => self.secondary.as_ref().map(|a| a.key.clone()),
            Focus::Action(id) => {
                let key = format!("{}-{id}", self.key);
                debug_assert!(
                    self.actions.iter().any(|a| a.key == key),
                    "Focus::Action({id:?}) names no action of dialog {:?}",
                    self.key
                );
                Some(key)
            }
        };
        let initial = initial_key.filter(|k| focusable.iter().any(|&i| footer[i].0.key == *k));
        let footer_keys: Vec<String> = focusable.iter().map(|&i| footer[i].0.key.clone()).collect();

        let setup = FooterSetup {
            initial: initial.as_deref(),
            ring: show_initial_ring,
            start,
        };
        let buttons = self.build_footer(look, &footer, setup);

        let icon_tone = self.icon_tone.unwrap_or(self.tone);
        let (header, close_top) = self.build_header(look, icon_tone == Tone::Danger);

        let mode = BodyMode {
            flex: self.flex_body,
            flush: self.flush_body,
            fill: self.fill_height,
        };
        let body = build_body::<S>(&self.key, mode, self.body, look);

        let dismiss = self.dismiss.clone();
        let close_key = format!("{}-close", self.key);
        let mut close = close_button(look, self.close_label.clone(), dismiss)
            .key(close_key.clone())
            .focus_ring(2.0, 1.0, look.kit.c.text_accent.alpha(0.52))
            .frame_motion(Anim::INSTANT)
            .pin(None, Some(close_top), Some(self.chrome.pad_x), None);
        if self.initial == Focus::Close {
            close = autofocus_button::<S>(close, &close_key, show_initial_ring);
        }

        let mut shell = self
            .shell
            .footer_keys(footer_keys)
            .child(header)
            .child(body)
            .child(buttons);
        if self.closable {
            shell = shell.child(close);
        }
        if let Some(sub) = self.subtitle {
            shell = shell.description(sub);
        }
        shell.build(look, layer);
    }

    /// The footer in document order: extra actions, the secondary, the primary.
    fn footer_actions(&self, danger: bool) -> Vec<(&Action<S>, ButtonVariant)> {
        let extra = self.actions.iter().chain(&self.secondary).map(|a| {
            let variant = if a.danger {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Neutral
            };
            (a, variant)
        });
        let primary_variant = if danger {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Submit
        };
        let primary = self.primary.iter().map(|a| (a, primary_variant));
        extra.chain(primary).collect()
    }

    /// The footer row: a rule, then the buttons at the end, or stacked once they no longer fit.
    fn build_footer(
        &self,
        look: &Look,
        footer: &[(&Action<S>, ButtonVariant)],
        setup: FooterSetup<'_>,
    ) -> El {
        let FooterSetup {
            initial,
            ring: show_initial_ring,
            start,
        } = setup;
        let tool_width = self.tool_actions.then(|| {
            footer
                .iter()
                .map(|(action, _)| tool::natural_width(look, &action.label))
                .fold(0.0, f32::max)
        });
        let start_w = start.as_ref().map(|(_, w)| *w);
        let fit = footer_fit(footer, look, (tool_width, start_w), self.chrome.pad_x);
        let width_id = dialog_layout_id(&self.key);
        let layout = fit.layout(stored_footer_width(&width_id).unwrap_or(self.shell.panel_width()));
        let stacked = layout == FooterLayout::Stacked;
        let defaults = self.default_button && self.primary.is_some();
        let mut buttons = footer_frame(look, (stacked, self.tool_actions), self.chrome, start);
        for (i, (action, variant)) in footer.iter().enumerate() {
            let mut b = match tool_width {
                Some(w) => action.tool_button(look, w, (stacked, self.fill_actions)),
                None => action.button(look, *variant, layout),
            };
            if initial == Some(action.key.as_str()) {
                b = autofocus_button::<S>(b, &action.key, show_initial_ring);
            }
            if defaults && i + 1 == footer.len() {
                // Return presses it from a single-line field or with nothing focused.
                b = b.default_button();
            }
            buttons = buttons.child(b);
        }
        if footer.is_empty() {
            return buttons;
        }
        buttons.on_layout_any(move |[_, _, w, _], tx: &mut Tx| {
            let measured = w.is_finite() && w > 0.0;
            if !measured || !record_footer_width(&width_id, w, fit, layout) {
                tx.live_only();
            }
        })
    }

    /// The title over its optional subtitle.
    fn heading(&self, look: &Look) -> El {
        let mut title = text(keep_words_whole(&self.title))
            .key(format!("{}-title", self.key))
            .font(title_font(look))
            .color(look.kit.c.text_base)
            .wrap_anywhere()
            .max_lines(TITLE_MAX_LINES)
            // The dialog carries the title as its name.
            .a11y_hidden();
        if self.title_elide_middle {
            title = title.elide_middle();
        }
        let mut heading = col().grow(1.0).min_w(0.0).gap(HEADING_GAP).child(title);
        if let Some(sub) = &self.subtitle {
            heading = heading.child(subtitle_el(&self.key, sub, look, self.expose_subtitle));
        }
        heading
    }

    /// The header row's padding and rule, leaving room for the close button.
    fn header_frame(&self, look: &Look) -> El {
        let chrome = self.chrome;
        let (close_room, min_h) = if self.closable {
            let rule = if chrome.header_rule { 1.0 } else { 0.0 };
            let min_h = chrome.header_top + chrome.header_bottom + CLOSE_SIZE + rule;
            (CLOSE_SIZE + HEADER_GAP, min_h)
        } else {
            (0.0, 0.0)
        };
        let header = row()
            .w_full()
            .min_h(min_h)
            .gap(HEADER_GAP)
            .center_y()
            .pt(chrome.header_top)
            .pb(chrome.header_bottom)
            .pl(chrome.pad_x)
            .pr(chrome.pad_x + close_room)
            .border_layout();
        if chrome.header_rule {
            header.border_sides([0.0, 0.0, 1.0, 0.0], rule_color(look))
        } else {
            header
        }
    }

    fn build_header(&self, look: &Look, danger: bool) -> (El, f32) {
        let kit = &look.kit;
        let header_id = dialog_layout_id(&self.key);
        let header_h = stored_header_height(&header_id).unwrap_or_else(|| {
            estimated_header_height(
                look,
                self.chrome,
                [
                    self.icon.is_some(),
                    self.subtitle.is_some(),
                    self.loading.is_some(),
                ],
            )
        });
        let close_top = close_button_top(header_h, CLOSE_SIZE);

        let mut header = self.header_frame(look);
        if let Some(header_icon) = &self.icon {
            header = header.child(icon_box(look, header_icon, danger));
        }
        header = header.child(self.heading(look));
        if let Some(desc) = &self.loading {
            header = header.child(
                el().key(format!("{}-loading", self.key))
                    .role("progressbar")
                    .label(desc.clone())
                    // The wrapper carries the name; the spinner itself says nothing more.
                    .child(
                        Spinner::new()
                            .size(look.icon_size.md)
                            .build(kit)
                            .a11y_hidden(),
                    ),
            );
        }
        if self.closable {
            header = header.on_layout_any(move |[_, _, _, h], tx: &mut Tx| {
                if !h.is_finite() || h <= 0.0 {
                    tx.live_only();
                    return;
                }
                if !record_header_height(&header_id, h, close_top, CLOSE_SIZE) {
                    tx.live_only();
                }
            });
        }
        (header, close_top)
    }
}

/// The footer's initial focus and the control GTK placed at its start.
struct FooterSetup<'a> {
    initial: Option<&'a str>,
    ring: bool,
    start: Option<(El, f32)>,
}

/// The footer's ruled frame, with the start control and its spacer when given.
fn footer_frame(
    look: &Look,
    (stacked, tool): (bool, bool),
    chrome: Chrome,
    start: Option<(El, f32)>,
) -> El {
    let pt = if tool {
        TOOL_FOOTER_PAD_TOP
    } else {
        chrome.footer_top
    };
    let mut frame = if stacked {
        col()
    } else {
        row().justify_end().items_center()
    }
    .w_full()
    .gap(FOOTER_GAP)
    .px(chrome.pad_x)
    .pt(pt)
    .pb(chrome.footer_bottom)
    .border_sides([1.0, 0.0, 0.0, 0.0], rule_color(look))
    .border_layout();
    if let Some((control, _)) = start {
        frame = frame.child(control);
        if !stacked {
            frame = frame.child(el().grow(1.0));
        }
    }
    frame
}

#[derive(Clone, Copy)]
struct BodyMode {
    flex: bool,
    flush: bool,
    fill: bool,
}

fn build_body<S: 'static>(key: &str, mode: BodyMode, items: Vec<Body>, look: &Look) -> El {
    let space = look.space;
    let body_content = if mode.flush {
        col().w_full()
    } else {
        col().w_full().gap(BODY_GAP).px(PAD_X).py(BODY_PAD_Y)
    }
    .children(items.into_iter().map(|b| match b {
        Body::El(e) => *e,
        Body::Message(m) => paragraph(look, &m),
        Body::Selectable(k, m) => paragraph(look, &m).key(k).selectable(true),
    }));
    let scroll_key = format!("{key}-body");
    let bar_key = format!("{key}-body-scrollbar");
    let bar = body_bar(key);
    let viewport = if mode.flex {
        body_content
    } else {
        col().w_full().child(body_content)
    }
    .key(scroll_key.clone())
    .shrink()
    .min_h(0.0)
    .scroll(ScrollSpec {
        stick_bottom: false,
    })
    .scroll_margin(space.lg)
    .on_scroll_offset(bar.watch());
    let bar_el = bar
        .build::<S>(&bar_key, &scroll_key, body_bar_look(look))
        .wheel_scrolls(scroll_key);
    let body = col().w_full().shrink().min_h(0.0);
    if mode.fill {
        return body
            .grow(1.0)
            .child(viewport.grow(1.0))
            .child(anchor(0.0, 0.0, bar_el));
    }
    body.child(viewport).child(anchor(0.0, 0.0, bar_el))
}

pub(super) fn icon_box_side(look: &Look) -> f32 {
    (look.icon_size.lg + 2.0 * look.space.md).max(ICON_BOX)
}

fn icon_box(look: &Look, header_icon: &HeaderIcon, danger: bool) -> El {
    let c = &look.kit.c;
    let (fill, border, ink) = if danger {
        (c.danger.bg, c.danger.border, c.danger.icon)
    } else {
        accent_tile(look)
    };
    let glyph = match header_icon {
        HeaderIcon::Name(name) => icon(look.icon(*name), look.icon_size.lg).color(ink),
        HeaderIcon::Entry(entry_icon) => {
            let entry = Entry::new(EntryId::new(0), "", entry_icon.kind, &entry_icon.icon)
                .maybe_icon_category(entry_icon.icon_category)
                .maybe_glyph(entry_icon.glyph.as_ref().map(OwnedGlyph::as_glyph))
                .maybe_color(entry_icon.color);
            entry_glyph(look, entry, look.icon_size.lg, ink)
        }
    };
    tile(look, (fill, border), glyph)
}

/// A dialog header's icon box, for use outside a dialog.
pub fn icon_tile(look: &Look, glyph: IconName) -> El {
    let (fill, border, ink) = accent_tile(look);
    let glyph = icon(look.icon(glyph), look.icon_size.lg).color(ink);
    tile(look, (fill, border), glyph)
}

/// The fill, border and icon colour.
fn accent_tile(look: &Look) -> (Color, Color, Color) {
    let kit = &look.kit;
    let c = &kit.c;
    (
        kit.alpha(look.fill.highlight, look.fill.highlight.a * 0.64),
        kit.alpha(c.bg_accent, c.bg_accent.a * 0.24),
        c.icon_accent,
    )
}

fn tile(look: &Look, (fill, border): (Color, Color), glyph: El) -> El {
    let side = icon_box_side(look) + 2.0;
    el().size(side, side)
        .radius(look.round(ICON_BOX_RADIUS))
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .center()
        .a11y_hidden()
        .child(glyph)
}

/// GTK's `.action-dialog-description`: a wrapping paragraph in the dim ink, named with the text
/// as written.
fn paragraph(look: &Look, message: &str) -> El {
    text(attach_leading_bullets(keep_words_whole(message)))
        .label(message.to_owned())
        .font(header_font(look, 1.0, look.kit.ty.ui.weight))
        .color(look.kit.c.text_muted)
        .wrap_anywhere()
        .w_full()
}

/// GTK's header text: the interface font at `em` (`.action-dialog-title` 1.08em bold,
/// `.action-dialog-subtitle` 0.82em).
fn header_font(look: &Look, em: f32, weight: f32) -> TextStyle {
    strata_kit::typography::gtk_ui(look.kit.ty.ui, em, weight)
}

fn title_font(look: &Look) -> TextStyle {
    header_font(look, 1.08, 700.0)
}

fn subtitle_font(look: &Look) -> TextStyle {
    header_font(look, 0.82, look.kit.ty.ui.weight)
}

/// GTK's close button: a clear 36 px square with the accent cross, washed on hover.
fn close_button<S: 'static>(look: &Look, label: String, dismiss: Handler<S>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    el().role("button")
        .label(label)
        .size(CLOSE_SIZE, CLOSE_SIZE)
        .center()
        .radius(look.round(CLOSE_RADIUS))
        .fill(Color::TRANSPARENT)
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .press_scale(0.97)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .child(
            icon(look.icon(IconName::Close), CLOSE_ICON)
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .on_press(move |s: &mut S, tx: &mut Tx| dismiss(s, tx))
}

fn subtitle_el(key: &str, sub: &str, look: &Look, expose: bool) -> El {
    let el = text(keep_words_whole(sub))
        .key(format!("{key}-subtitle"))
        .font(subtitle_font(look))
        .color(look.kit.c.text_muted)
        .wrap();
    if expose {
        el.label(sub.to_owned())
    } else {
        el.a11y_hidden()
    }
}
