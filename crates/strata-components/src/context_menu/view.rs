// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use rune::{
    Align, El, Key, KeyEvent, Mods, Side, SurfaceFit, TextStyle, Tx, WheelEvent, col, el, icon,
    row, text,
};
use rune_kit::{Palette, Placement, popover};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::model::{Item, MenuIcon, Section};
use crate::contract::Point;
use crate::location_bar::elide_middle;
use crate::scroll::{Bar, BarLook, WheelHandoff, anchor};

/// Strata's menu corners before roundness (`.item-context-menu`, 9 px).
pub(super) const RADIUS: f32 = 9.0;
/// Menu row highlight corners before roundness (`.item-context-option`, 5 px).
const ROW_RADIUS: f32 = 5.0;
/// Least menu width in window points.
pub(super) const MIN_WIDTH: f32 = 160.0;
/// The widest a menu grows to show its rows whole; past it, labels end in an ellipsis.
pub(super) const MAX_WIDTH: f32 = 360.0;
pub(super) const HEADER_CHARS: usize = 30;
/// A compact row's height, and a group label's (`.item-context-option`, 26 px).
const ROW: f32 = 26.0;
/// Row side padding, in points.
const ROW_PL: f32 = 8.0;
const ROW_PR: f32 = 8.0;
/// Gap between a row's leading icon, label, shortcut, indicator, and chevron.
const ROW_GAP: f32 = 8.0;
/// Space above and below a separator, in points.
const SEPARATOR_GAP: f32 = 5.0;
/// List padding inside the menu frame (`.item-context-menu`, `.folder-context-menu`).
const LIST_PAD: f32 = 8.0;
/// The menu frame's border width.
const BORDER: f32 = 1.0;
/// The item header's padding and line gap (`.item-context-header`).
const HEADER_PAD_TOP: f32 = 6.0;
const HEADER_PAD_X: f32 = 8.0;
const HEADER_PAD_BOTTOM: f32 = 7.0;
const HEADER_GAP: f32 = 2.0;
/// A header line's height against its size, as GTK laid out the interface font.
const HEADER_LINE_EM: f32 = 1.4;
const ICON_SIZE: f32 = 15.0;
/// Section heading icon size, in points.
const HEADING_ICON_SIZE: f32 = 14.0;
/// Gap between a section heading's icon and label, in points.
const HEADING_ICON_GAP: f32 = 6.0;
/// Trailing submenu chevron size, in points.
const CHEVRON_SIZE: f32 = 14.0;
/// Trailing check indicator slot size, in points.
const INDICATOR_SIZE: f32 = 16.0;
const BAR_INSET: f32 = 2.0;
/// How long the pointer rests on a row before its submenu opens, or before a sibling row closes
/// an open submenu (giving diagonal moves into the open submenu grace across sibling rows).
const SUBMENU_HOVER_DELAY: Duration = Duration::from_millis(200);

/// A header line as it is measured: GTK capped its natural width at 30 characters.
fn shown(line: &str) -> Cow<'_, str> {
    elide_middle(line, HEADER_CHARS)
}

/// Whether the menu draws a line of its header shortened.
fn shortens(look: &Look, spec: &SurfaceSpec<'_>) -> bool {
    let room = header_room(spec.width);
    spec.header.iter().enumerate().any(|(index, line)| {
        matches!(
            fitted(line, header_line_style(look, index).0, room),
            Cow::Owned(_)
        )
    })
}

type Select<S> = Rc<dyn Fn(&mut S, &[usize], &mut Tx)>;
type Submenu<S> = Rc<dyn Fn(&mut S, Vec<usize>)>;
type CloseTo<S> = Rc<dyn Fn(&mut S, usize)>;
type Dismiss<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
type HoverOpen<S> = Rc<dyn Fn(&mut S, &[usize]) -> bool>;
type HoverClose<S> = Rc<dyn Fn(&mut S, usize) -> bool>;
type HoverFlag<S> = Rc<dyn Fn(&mut S)>;
pub(super) type KeyHook<S> = Rc<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;

/// Pointer-hover submenu coordination hooks for menus that can open submenus.
pub(super) struct HoverHooks<S> {
    pub open_submenu: HoverOpen<S>,
    pub close_to: HoverClose<S>,
    pub suppress: HoverFlag<S>,
    pub allow: HoverFlag<S>,
}

/// One menu to draw.
pub(super) struct Render<'a, S> {
    /// The menu's key: its surface is `{key}-menu`, its rows `{key}-item-{action}`.
    pub key: &'a str,
    /// Where it opens, in window points.
    pub at: Point,
    /// The menu's accessible name.
    pub name: &'a str,
    pub header: &'a [String],
    pub sections: &'a [Section],
    /// The open submenus: item indices at each level.
    pub open: &'a [usize],
    /// Lays the menu out without drawing it.
    pub concealed: bool,
    /// The top-level menu's width, in window points.
    pub top_width: f32,
    /// Optional height cap for the top-level menu, in window points.
    pub max_height: Option<f32>,
    /// Keeps underlying selectable text non-inert while open (omits Rune's modal trap).
    pub keeps_text_selection: bool,
    /// Separators span the top-level surface instead of its rows' padding.
    pub full_width_separators: bool,
    /// The top-level menu starts at `at` instead of centring under it.
    pub start_aligned: bool,
    /// Opt-in outside-wheel dismissal and viewport handoff (uses a non-modal scrim).
    pub wheel_handoff: Option<WheelHandoff>,
    pub scroll_bars: Vec<Bar>,
    pub look: &'a Look,
    /// Runs before the menu's own key handler; returning `true` consumes the key.
    pub before_keys: Option<KeyHook<S>>,
    /// An item without a submenu was chosen: its path.
    pub on_select: Select<S>,
    /// Open the submenu at a path.
    pub on_submenu: Submenu<S>,
    /// Close the submenus this many levels in and deeper.
    pub close_to: CloseTo<S>,
    /// Escape, or a press outside: close the whole menu.
    pub on_dismiss: Dismiss<S>,
    /// Pointer-hover open/close and keyboard-suppression hooks (`None` for flat menus).
    pub hover: Option<HoverHooks<S>>,
}

/// A row as the surfaces' key handlers see it.
#[derive(Clone, Debug)]
struct Row {
    key: String,
    path: Vec<usize>,
    submenu: bool,
    /// Its submenu has a sensitive row for the keyboard to move to.
    enterable: bool,
}

/// Per-surface parameters passed while building a menu level and its open submenus.
struct SurfaceSpec<'a> {
    prefix: &'a str,
    depth: usize,
    name: &'a str,
    header: &'a [String],
    sections: &'a [Section],
    path: &'a [usize],
    open: &'a [usize],
    width: f32,
    max_height: Option<f32>,
}

/// Per-row parameters passed while building a single menu item and its press handler.
struct RowSpec<'a> {
    item: &'a Item,
    key: &'a str,
    path: &'a [usize],
    is_open: bool,
    has_icons: bool,
    has_submenus: bool,
}

/// Visual state flags for styling a menu row's highlight and ink.
#[derive(Clone, Copy)]
struct RowTone {
    is_open: bool,
    danger: bool,
    disabled: bool,
}

/// Parameters for walking one menu level while collecting [`Row`] metadata.
struct CollectScope<'a> {
    sections: &'a [Section],
    path: &'a [usize],
    prefix: &'a str,
    open: &'a [usize],
}

/// Generates collision-free stable key tokens within one menu surface.
#[derive(Default)]
struct UniqueTokens {
    counts: HashMap<String, usize>,
    used: HashSet<String>,
}

impl UniqueTokens {
    fn next(&mut self, raw: &str) -> String {
        let count = self.counts.entry(raw.to_owned()).or_insert(0);
        loop {
            *count += 1;
            let candidate = if *count == 1 {
                raw.to_owned()
            } else {
                format!("{raw}#{}", *count)
            };
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

fn item_row_key(prefix: &str, tokens: &mut UniqueTokens, item: &Item) -> String {
    let raw = if item.action.is_empty() {
        item.label.as_str()
    } else {
        item.action.as_ref()
    };
    let token = tokens.next(raw);
    format!("{prefix}-item-{token}")
}

fn section_token(tokens: &mut UniqueTokens, section: &Section) -> String {
    let raw = section
        .label
        .as_deref()
        .or_else(|| section.items.first().map(|item| item.action.as_ref()))
        .unwrap_or_default();
    tokens.next(raw)
}

/// Parameters for mounting an open submenu surface beside its owning row.
struct SubmenuMount<'a> {
    parent: &'a SurfaceSpec<'a>,
    row: &'a RowSpec<'a>,
    rows: &'a Rc<Vec<Row>>,
}

/// Geometry and key inputs for mounting a submenu's two-stage horizontal anchor.
struct SubmenuAnchor<'a> {
    prefix: &'a str,
    row_key: &'a str,
    width: f32,
    row_height: f32,
}

/// Horizontal slack added to horizontal carriers so Rune's `1/64`-px paint snapping on the
/// `{key}-edge` anchor at fractional HiDPI scales cannot push `Placement::RightStart`
/// past `right_max` and trigger a spurious `Side::Right -> Side::Left` double-flip.
const CARRIER_SLACK: f32 = 0.25;

/// Mounts the two-stage point anchor for a top-level context menu and returns the key to anchor
/// the menu surface against with [`Placement::RightStart`].
///
/// Stage 1 anchors a zero-height horizontal carrier of the menu's width below `at`, centred on
/// it as GTK centred a popover on its 1 px pointing rectangle, or starting at it with
/// `start_aligned`, so Rune flips or slides `x` inside `[8, window_w - 8]` without
/// half-viewport width clamping. Stage 2
/// places a `0×0` edge anchor at the carrier's left edge so `Placement::RightStart` treats the
/// vertical axis as the cross axis: the menu flips above/below or slides whole inside
/// `[8, window_h - 8]` and only scrolls when taller than `window_h - 16`.
fn push_point_anchors(
    layer: &mut Vec<El>,
    key: &str,
    (at, width): (Point, f32),
    start_aligned: bool,
) -> String {
    let point_key = format!("{key}-point");
    let carrier_key = format!("{key}-x-anchor");
    let edge_key = format!("{key}-edge");
    let (x, pointer_h, align) = if start_aligned {
        (at.x, 0.0, Align::Start)
    } else {
        (at.x + CARRIER_SLACK / 2.0, 1.0, Align::Center)
    };
    layer.push(
        el().key(point_key.clone())
            .absolute(x, at.y)
            .size(0.0, pointer_h)
            .a11y_hidden()
            .instant_changes(),
    );
    layer.push(
        el().key(carrier_key)
            .w(width + CARRIER_SLACK)
            .h(0.0)
            .a11y_hidden()
            .child(
                el().key(edge_key.clone())
                    .absolute(0.0, 0.0)
                    .size(0.0, 0.0)
                    .a11y_hidden(),
            )
            .anchored(&point_key, Side::Bottom, align, 0.0)
            .instant_changes(),
    );
    edge_key
}

/// Mounts the two-stage anchor for a submenu beside its owning row and returns the key to anchor
/// the submenu surface against with [`Placement::RightStart`].
///
/// Stage 1 anchors a zero-height probe of the submenu's width beside `row_key` with
/// [`El::anchored`] (`Side::Right`) so Rune places it on the right when it fits, flips it to the
/// left when only the left fits, and keeps its full width instead of shrinking when neither side
/// has room. Stage 2 anchors a same-width carrier below that probe with [`Align::Center`],
/// clamping `x` inside `[8, window_w - 8]` without align-flipping so the submenu overlaps the
/// parent menu at full width when neither side fits. Its `0×row_height` edge child preserves
/// vertical alignment with the owning row while letting `Placement::RightStart` slide vertically
/// and clamp only to `window - 16` in ultra-narrow or short windows.
fn push_submenu_anchors(layer: &mut Vec<El>, anchor: &SubmenuAnchor<'_>) -> String {
    let side_key = format!("{}-side", anchor.prefix);
    let carrier_key = format!("{}-x-anchor", anchor.prefix);
    let edge_key = format!("{}-edge", anchor.prefix);
    let carrier_w = anchor.width + CARRIER_SLACK;
    layer.push(
        el().key(side_key.clone())
            .w(carrier_w)
            .h(0.0)
            .a11y_hidden()
            .anchored(anchor.row_key, Side::Right, Align::Start, 0.0)
            .instant_changes(),
    );
    layer.push(
        el().key(carrier_key)
            .w(carrier_w)
            .h(0.0)
            .a11y_hidden()
            .child(
                el().key(edge_key.clone())
                    .absolute(0.0, 0.0)
                    .size(0.0, anchor.row_height)
                    .a11y_hidden(),
            )
            .anchored(&side_key, Side::Bottom, Align::Center, 0.0)
            .instant_changes(),
    );
    edge_key
}

impl<S: 'static> Render<'_, S> {
    fn non_modal(&self) -> bool {
        self.keeps_text_selection || self.wheel_handoff.is_some()
    }

    pub fn build(mut self, layer: &mut Vec<El>) -> El {
        let kit = &self.look.kit;
        let anchor_key = format!("{}-trigger", self.key);
        let trigger = row()
            .key(anchor_key.clone())
            .child(el().size(0.0, 0.0))
            .absolute(0.0, 0.0);

        let edge_key = push_point_anchors(
            layer,
            self.key,
            (self.at, self.top_width),
            self.start_aligned,
        );
        let non_modal = self.non_modal();
        let wheel_handoff = self.wheel_handoff.take();
        let scrim_dismiss = self.on_dismiss.clone();
        let mut scrim = el()
            .key(format!("{}-scrim", self.key))
            .role("none")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .keeps_text_selection();
        scrim = if non_modal {
            let scrim_secondary = self.on_dismiss.clone();
            scrim
                .on_background_press(move |s: &mut S, tx: &mut Tx| scrim_dismiss(s, tx))
                .on_secondary_press(move |s: &mut S, _, tx: &mut Tx| scrim_secondary(s, tx))
        } else {
            scrim.on_press(move |s: &mut S, tx: &mut Tx| scrim_dismiss(s, tx))
        };
        if let Some(handoff) = wheel_handoff {
            let scrim_wheel = self.on_dismiss.clone();
            scrim = handoff.attach(scrim.a11y_hidden(), move |s: &mut S, tx: &mut Tx| {
                scrim_wheel(s, tx);
            });
        }
        layer.push(scrim);

        let mut rows = Vec::new();
        let scope = CollectScope {
            sections: self.sections,
            path: &[],
            prefix: self.key,
            open: self.open,
        };
        collect_rows(&scope, &mut rows);
        let rows = Rc::new(rows);

        let mut subs = Vec::new();
        let top_spec = SurfaceSpec {
            prefix: self.key,
            depth: 0,
            name: self.name,
            header: self.header,
            sections: self.sections,
            path: &[],
            open: self.open,
            width: self.top_width,
            max_height: self.max_height,
        };
        let top = self.build_surface(&top_spec, &rows, &mut subs, non_modal);
        let top = if non_modal {
            top
        } else {
            let modal_dismiss = self.on_dismiss.clone();
            top.focus_return(anchor_key)
                .modal_tx(true, move |s: &mut S, tx: &mut Tx| modal_dismiss(s, tx))
                .modal_secondary_repost(true)
        };
        layer.push(popover::anchored(
            kit,
            top,
            &edge_key,
            Placement::RightStart,
            0.0,
        ));
        layer.extend(subs);
        trigger
    }

    fn build_surface(
        &self,
        spec: &SurfaceSpec<'_>,
        rows: &Rc<Vec<Row>>,
        subs: &mut Vec<El>,
        non_modal: bool,
    ) -> El {
        let look = self.look;
        let kit = &look.kit;
        let has_body = spec.sections.iter().any(|s| !s.items.is_empty());
        let list = self.build_list(spec, has_body, rows, subs, non_modal);
        let bar = self
            .scroll_bars
            .get(spec.depth)
            .cloned()
            .unwrap_or_else(super::state::menu_bar);
        let body = scroll_body::<S>(spec.prefix, &bar, look, list);

        let mut frame = col()
            .key(format!("{}-menu", spec.prefix))
            .role("menu")
            .focus_group()
            .min_w(spec.width)
            .w(spec.width)
            .items_stretch();
        if let Some(max_h) = spec.max_height {
            frame = frame.max_h(max_h);
        }
        let mut surface = kit
            .elevate(
                frame.radius(look.round(RADIUS)).fill(kit.c.layer_01),
                &kit.elevation.floating,
            )
            .border(BORDER, look.transparency.frosted_border(kit.c.border_base))
            .border_layout()
            .label(spec.name.to_owned())
            .keeps_text_selection()
            .child(surface_shield(spec.prefix));
        if let Some(header) = header_section(look, spec, has_body) {
            surface = surface.child(header);
        }
        surface = surface.child(body);
        if self.concealed {
            surface = surface.layer_opacity(0.0);
        } else if look.transparency.frosted_glass {
            surface = surface.backdrop_blur(look.transparency.backdrop_blur);
        }
        if look.glow.on {
            surface = surface.shadow(
                0.0,
                look.glow.radius,
                look.glow.color.alpha(look.glow.opacity),
            );
        }
        if spec.depth == 0 && shortens(look, spec) {
            surface = surface.description(spec.header.join("\n"));
        }
        if spec.depth > 0
            && let Some(owner) = rows.iter().find(|r| r.path == self.open[..spec.depth])
        {
            // Left (or a click on its row) closes it: the keyboard goes back to its row.
            surface = surface.focus_return(owner.key.clone());
        }
        if non_modal && spec.depth == 0 && !super::model::items(spec.sections).any(|i| i.enabled) {
            surface = surface.focusable(true).no_focus_ring();
        }
        if non_modal {
            surface = surface.on_wheel(|_: &mut S, wheel: WheelEvent, _: &mut Tx| wheel.mods.ctrl);
        }
        let hands = Hands {
            depth: spec.depth,
            has_open_child: !spec.open.is_empty(),
            open: self.on_submenu.clone(),
            close_to: self.close_to.clone(),
            dismiss: non_modal.then(|| self.on_dismiss.clone()),
            before_keys: self.before_keys.clone(),
            suppress_hover: self.hover.as_ref().map(|h| h.suppress.clone()),
        };
        let rows = rows.clone();
        let surface = surface.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            menu_key(s, ev, tx, &rows, &hands)
        });
        if non_modal {
            surface
        } else {
            crate::key_preview::attach_modal_key_preview(surface)
        }
    }

    /// Builds the rows, labels, and separators of one menu surface.
    fn build_list(
        &self,
        spec: &SurfaceSpec<'_>,
        has_body: bool,
        rows: &Rc<Vec<Row>>,
        subs: &mut Vec<El>,
        non_modal: bool,
    ) -> El {
        let has_icons = super::model::items(spec.sections).any(|i| i.icon.is_some());
        let has_submenus = !spec.open.is_empty()
            || super::model::items(spec.sections).any(|i| i.submenu.is_some());
        let mut list = col().key("rows").items_stretch();
        if spec.header.is_empty() {
            list = list.padding(LIST_PAD);
        } else if has_body {
            list = list.px(LIST_PAD).pb(LIST_PAD);
        }
        let mut item_index = 0usize;
        let mut section_tokens = UniqueTokens::default();
        let mut item_tokens = UniqueTokens::default();

        for (sec_i, section) in spec
            .sections
            .iter()
            .filter(|s| !s.items.is_empty())
            .enumerate()
        {
            let sec_token = section_token(&mut section_tokens, section);
            if sec_i > 0 {
                let sep_key = format!("{}-sep-section-{sec_token}", spec.prefix);
                let full = self.full_width_separators && spec.depth == 0;
                list = list.child(separator_row(self.look, sep_key, full));
            }
            if let Some(label) = &section.label {
                let label_key = format!("{}-label-section-{sec_token}", spec.prefix);
                list = list.child(label_row(
                    self.look,
                    label_key,
                    label.clone(),
                    section.icon.as_ref(),
                ));
            }
            for item in &section.items {
                let item_key = item_row_key(spec.prefix, &mut item_tokens, item);
                let mut here = spec.path.to_vec();
                here.push(item_index);
                let is_open = item.submenu.is_some() && spec.open.first() == Some(&item_index);
                let row_spec = RowSpec {
                    item,
                    key: &item_key,
                    path: &here,
                    is_open,
                    has_icons,
                    has_submenus,
                };
                list = list.child(self.build_item(&row_spec));
                if is_open {
                    let mount = SubmenuMount {
                        parent: spec,
                        row: &row_spec,
                        rows,
                    };
                    self.mount_submenu(&mount, subs, non_modal);
                }
                item_index += 1;
            }
        }
        list
    }

    /// Mounts an open submenu surface anchored to its owning row and appends deeper submenus.
    fn mount_submenu(&self, mount: &SubmenuMount<'_>, subs: &mut Vec<El>, non_modal: bool) {
        let Some(sub) = mount.row.item.submenu.as_deref() else {
            return;
        };
        let sub_prefix = format!("{}-sub", mount.row.key);
        let sub_spec = SurfaceSpec {
            prefix: &sub_prefix,
            depth: mount.parent.depth + 1,
            name: &mount.row.item.label,
            header: &[],
            sections: sub,
            path: mount.row.path,
            open: &mount.parent.open[1..],
            width: width(self.look, &[], sub),
            max_height: None,
        };
        let mut deeper = Vec::new();
        let sub_surface = self.build_surface(&sub_spec, mount.rows, &mut deeper, non_modal);
        let edge_key = push_submenu_anchors(
            subs,
            &SubmenuAnchor {
                prefix: &sub_prefix,
                row_key: mount.row.key,
                width: sub_spec.width,
                row_height: item_height(self.look, mount.row.item),
            },
        );
        subs.push(popover::anchored(
            &self.look.kit,
            sub_surface,
            &edge_key,
            Placement::RightStart,
            0.0,
        ));
        subs.extend(deeper);
    }

    fn build_item(&self, row_spec: &RowSpec<'_>) -> El {
        let look = self.look;
        let item = row_spec.item;
        let disabled = !item.enabled;
        let tone = RowTone {
            is_open: row_spec.is_open,
            danger: item.danger && !disabled,
            disabled,
        };
        let mut e = row()
            .key(row_spec.key.to_owned())
            .role(item_role(item))
            .label(item.label.clone())
            .radius(look.round(ROW_RADIUS))
            .gap(ROW_GAP)
            .center_y();
        e = item_padding(e, item.description.is_some());
        e = item_a11y(e, item, row_spec.is_open);
        e = item_highlight(e, &look.kit.c, tone);
        e = e.child(item_content(look, item, tone.danger, row_spec.has_icons));
        e = append_trailing(e, look, item);
        e = apply_sensitivity(e, item, disabled);
        if !disabled {
            e = self.attach_press(e, row_spec);
        }
        self.attach_hover(e, row_spec, disabled)
    }

    fn attach_hover(&self, e: El, row_spec: &RowSpec<'_>, disabled: bool) -> El {
        let Some(hover) = self.hover.as_ref().filter(|_| row_spec.has_submenus) else {
            return e;
        };
        // Immediate row enter clears keyboard hover suppression before Rune's `hover_delays` timer
        // fires (even inside a single coarse headless `frame(dt)` step).
        let allow = hover.allow.clone();
        let row = e.on_hover_change(move |s: &mut S, inside: bool, tx: &mut Tx| {
            if inside {
                allow(s);
            }
            tx.live_only();
        });
        let depth = row_spec.path.len() - 1;
        let wrapper = col()
            .key(format!("{}-hover", row_spec.key))
            .items_stretch()
            .hover_delays(SUBMENU_HOVER_DELAY, Duration::ZERO)
            .child(row);
        if !disabled && row_spec.item.submenu.is_some() {
            let at = row_spec.path.to_vec();
            let open_submenu = hover.open_submenu.clone();
            wrapper.on_hover_change(move |s: &mut S, inside: bool, tx: &mut Tx| {
                if !inside || !open_submenu(s, &at) {
                    tx.live_only();
                }
            })
        } else {
            let close_to = hover.close_to.clone();
            wrapper.on_hover_change(move |s: &mut S, inside: bool, tx: &mut Tx| {
                if !inside || !close_to(s, depth) {
                    tx.live_only();
                }
            })
        }
    }

    fn attach_press(&self, e: El, row_spec: &RowSpec<'_>) -> El {
        let at = row_spec.path.to_vec();
        let is_open = row_spec.is_open;
        match row_spec.item.submenu.as_deref() {
            Some(sub) => {
                let enterable = super::model::items(sub).any(|i| i.enabled);
                let sub_menu = format!("{}-sub-menu", row_spec.key);
                let (toggle, close_to) = (self.on_submenu.clone(), self.close_to.clone());
                e.on_press(move |s: &mut S, tx: &mut Tx| {
                    if is_open && !tx.by_keys() {
                        close_to(s, at.len() - 1);
                    } else {
                        toggle(s, at.clone());
                        if tx.by_keys() && enterable {
                            tx.focus(sub_menu.clone(), true);
                        }
                    }
                })
            }
            None => {
                let select = self.on_select.clone();
                e.on_press(move |s: &mut S, tx: &mut Tx| select(s, &at, tx))
            }
        }
    }
}

/// Full-surface pointer shield mounted behind a menu's rows so hover and clicks on disabled
/// items, separators, section labels, or frame padding never pass through to an occluded parent
/// menu row or the backdrop scrim.
fn surface_shield(prefix: &str) -> El {
    el().key(format!("{prefix}-shield"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden()
        .cursor(rune::Cursor::Default)
        .preserve_focus_on_press(true)
        .on_press(rune::TxHandler::any(|tx| tx.live_only()))
}

/// Pinned non-scrolling header block rendered above the menu's scroll viewport: GTK's
/// `.item-context-header`, a bold accent title over dim summary lines.
fn header_section(look: &Look, spec: &SurfaceSpec<'_>, has_body: bool) -> Option<El> {
    if spec.header.is_empty() {
        return None;
    }
    let prefix = spec.prefix;
    let room = header_room(spec.width);
    let mut lines = col()
        .key(format!("{prefix}-header-lines"))
        .items_stretch()
        .mt(LIST_PAD)
        .mx(LIST_PAD)
        .pt(HEADER_PAD_TOP)
        .px(HEADER_PAD_X)
        .pb(HEADER_PAD_BOTTOM)
        .gap(HEADER_GAP);
    for (index, line) in spec.header.iter().enumerate() {
        let (font, color) = header_line_style(look, index);
        lines = lines.child(
            text(fitted(line, font, room).into_owned())
                .key(format!("{prefix}-header-{index}"))
                .font(font)
                .color(color)
                .truncate(),
        );
    }
    let mut block = col()
        .key(format!("{prefix}-header"))
        .items_stretch()
        .child(lines);
    if has_body {
        block = block.child(header_separator(look, format!("{prefix}-sep-header")));
    }
    Some(block)
}

/// The width a header line has inside a menu `width` points wide.
fn header_room(width: f32) -> f32 {
    width - 2.0 * (BORDER + LIST_PAD + HEADER_PAD_X)
}

/// The font and colour of header line `index`: the bold accent title first, then summaries in
/// the dim ink. GTK set both at the interface size, one font height tall.
fn header_line_style(look: &Look, index: usize) -> (TextStyle, rune::Color) {
    let kit = &look.kit;
    let ui = kit.ty.ui_compact;
    let line = TextStyle {
        line_height: (ui.size * HEADER_LINE_EM).round(),
        ..ui
    };
    if index == 0 {
        let title = TextStyle {
            weight: 700.0,
            ..line
        };
        (title, kit.c.text_accent)
    } else {
        let summary = TextStyle {
            weight: kit.ty.ui.weight,
            ..line
        };
        (summary, kit.c.text_faint)
    }
}

fn header_height(look: &Look, header: &[String]) -> f32 {
    if header.is_empty() {
        return 0.0;
    }
    let lines: f32 = (0..header.len())
        .map(|index| header_line_style(look, index).0.line_px())
        .sum();
    LIST_PAD + HEADER_PAD_TOP + lines + HEADER_GAP * (header.len() - 1) as f32 + HEADER_PAD_BOTTOM
}

/// `line` cut in the middle to the most of it that fits `room` points, as GTK ellipsized it.
fn fitted(line: &str, font: TextStyle, room: f32) -> Cow<'_, str> {
    let fits = |t: &str| rune::text::measure(t, &[], font, None).0 <= room;
    if fits(line) {
        return Cow::Borrowed(line);
    }
    let chars = line.chars().count();
    (1..chars)
        .rev()
        .map(|max| elide_middle(line, max))
        .find(|t| fits(t))
        .unwrap_or(Cow::Borrowed(line))
}

fn header_separator(look: &Look, key: String) -> El {
    el().key(key)
        .h(1.0)
        .my(SEPARATOR_GAP)
        .fill(look.kit.c.border_muted)
        .a11y_hidden()
}

fn item_role(item: &Item) -> &'static str {
    if item.checked.is_some() {
        "menuitemcheckbox"
    } else {
        "menuitem"
    }
}

fn item_padding(e: El, described: bool) -> El {
    if described {
        e.min_h(ROW).py(6.0).pl(ROW_PL).pr(ROW_PR)
    } else {
        e.h(ROW).pl(ROW_PL).pr(ROW_PR)
    }
}

fn item_a11y(mut e: El, item: &Item, is_open: bool) -> El {
    if let Some(on) = item.checked {
        e = e.checked(on);
    }
    if let Some(s) = &item.shortcut {
        e = e.shortcut_hint(s.clone());
    }
    if let Some(d) = item
        .description
        .as_ref()
        .or(item.accessible_description.as_ref())
    {
        e = e.description(d.clone());
    }
    if item.submenu.is_some() {
        e = e.expanded(is_open);
    }
    e
}

fn item_highlight(e: El, c: &Palette, tone: RowTone) -> El {
    let hover = if tone.danger { c.danger.bg } else { c.hover };
    if tone.is_open {
        e.fill(hover)
    } else if !tone.disabled {
        // One highlight for pointer and keys, landing at once like NSMenu's.
        e.focus_highlight(hover)
    } else {
        e
    }
}

fn apply_sensitivity(mut e: El, item: &Item, disabled: bool) -> El {
    if disabled {
        e = e.layer_opacity(0.5);
    }
    e.focusable(!disabled)
        .focus_selected(item.checked == Some(true))
        .disabled(disabled)
}

/// Leading icon (or alignment spacer), label, and optional description inside a menu row.
fn item_content(look: &Look, item: &Item, danger: bool, has_icons: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let ink = if danger { c.danger.fg } else { c.text_base };
    let mut content = row()
        .key("content")
        .grow(1.0)
        .shrink()
        .gap(ROW_GAP)
        .center_y()
        .a11y_hidden();
    if has_icons {
        content = content.child(leading_icon(look, item, danger));
    }
    let label = text(item.label.clone())
        .key("label")
        .font(kit.ty.ui_compact)
        .color(ink)
        .truncate();
    match &item.description {
        Some(d) => content.child(
            col()
                .key("text")
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(label)
                .child(
                    text(d.clone())
                        .key("description")
                        .font(kit.ty.small)
                        .color(c.text_faint)
                        .truncate(),
                ),
        ),
        None => content.child(label),
    }
}

fn leading_icon(look: &Look, item: &Item, danger: bool) -> El {
    let c = &look.kit.c;
    match &item.icon {
        Some(MenuIcon::Named(name)) => {
            let color = if danger { c.danger.fg } else { c.icon_accent };
            icon_slot(look, icon(look.icon(*name), ICON_SIZE).color(color)).key("icon")
        }
        Some(MenuIcon::Pixels(pixels)) => icon_slot(
            look,
            el().size(ICON_SIZE, ICON_SIZE)
                .pixels_fit(pixels, SurfaceFit::Fit),
        )
        .key("icon"),
        None => el()
            .key("icon-spacer")
            .size(icon_slot_width(look), ICON_SIZE),
    }
}

/// The leading icon's box: GTK's 1.25 em in whole pixels, wider than the icon at most text sizes.
fn icon_slot_width(look: &Look) -> f32 {
    (look.kit.ty.ui_compact.size * 1.25).ceil().max(ICON_SIZE)
}

fn icon_slot(look: &Look, glyph: El) -> El {
    row()
        .w(icon_slot_width(look))
        .h(ICON_SIZE)
        .center()
        .child(glyph)
}

/// Shortcut hint, check mark, and submenu chevron at the trailing edge of a menu row.
fn append_trailing(mut e: El, look: &Look, item: &Item) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    if let Some(s) = &item.shortcut {
        let st = TextStyle {
            line_height: 11.0,
            ..kit.ty.small_medium
        };
        e = e.child(
            text(s.clone())
                .key("shortcut")
                .font(st)
                .color(c.text_faint)
                .a11y_hidden(),
        );
    }
    if let Some(on) = item.checked {
        let mark = icon(look.icon(IconName::Check), 14.0)
            .color(c.icon_accent)
            .opacity(if on { 1.0 } else { 0.0 });
        e = e.child(
            el().key("indicator")
                .size(INDICATOR_SIZE, INDICATOR_SIZE)
                .center()
                .child(mark)
                .a11y_hidden(),
        );
    }
    if item.submenu.is_some() {
        e = e.child(
            icon(look.icon(IconName::ChevronRight), CHEVRON_SIZE)
                .key("chevron")
                .a11y_hidden()
                .mirror_in_rtl()
                .color(c.icon_muted),
        );
    }
    e
}

fn section_heading_icon(look: &Look, heading_icon: &MenuIcon) -> El {
    match heading_icon {
        MenuIcon::Named(name) => icon(look.icon(*name), HEADING_ICON_SIZE)
            .key("heading-icon")
            .color(look.kit.c.icon_muted)
            .a11y_hidden(),
        MenuIcon::Pixels(pixels) => el()
            .key("heading-icon")
            .size(HEADING_ICON_SIZE, HEADING_ICON_SIZE)
            .pixels_fit(pixels, SurfaceFit::Fit)
            .a11y_hidden(),
    }
}

fn label_row(look: &Look, key: String, label: String, heading_icon: Option<&MenuIcon>) -> El {
    let kit = &look.kit;
    let mut r = row().key(key).h(ROW).pl(ROW_PL).pr(ROW_PR).center_y();
    if let Some(heading_icon) = heading_icon {
        r = r
            .gap(HEADING_ICON_GAP)
            .child(section_heading_icon(look, heading_icon));
    }
    r.child(
        text(label)
            .font(kit.ty.small_medium)
            .color(kit.c.text_faint)
            .truncate(),
    )
}

fn separator_row(look: &Look, key: String, full_width: bool) -> El {
    let bleed = if full_width { -LIST_PAD } else { 0.0 };
    el().key(key)
        .h(1.0)
        .my(SEPARATOR_GAP)
        .mx(bleed)
        .fill(look.kit.c.border_muted)
        .a11y_hidden()
}

fn scroll_body<S: 'static>(prefix: &str, bar: &Bar, look: &Look, list: El) -> El {
    let scroll_key = format!("{prefix}-scroll");
    let bar_key = format!("{prefix}-scrollbar");
    let area_key = format!("{prefix}-scroll-area");
    let viewport = popover::fit_scroll(list)
        .key(scroll_key.clone())
        .on_scroll_offset(bar.watch());
    let mut bar_look = BarLook::app(look);
    bar_look.edge = BAR_INSET;
    bar_look.ends = BAR_INSET;
    let bar_el = bar
        .build::<S>(&bar_key, &scroll_key, bar_look)
        .wheel_scrolls(scroll_key);
    col()
        .key(area_key)
        .w_full()
        .shrink()
        .min_h(0.0)
        .child(viewport)
        .child(anchor(0.0, 0.0, bar_el))
}

fn collect_rows(scope: &CollectScope<'_>, rows: &mut Vec<Row>) {
    let mut item_index = 0usize;
    let mut item_tokens = UniqueTokens::default();

    for section in scope.sections.iter().filter(|s| !s.items.is_empty()) {
        for item in &section.items {
            let key = item_row_key(scope.prefix, &mut item_tokens, item);
            let mut here = scope.path.to_vec();
            here.push(item_index);
            let enterable = item
                .submenu
                .as_deref()
                .is_some_and(|sub| super::model::items(sub).any(|i| i.enabled));
            if let Some(sub) = item.submenu.as_deref()
                && scope.open.first() == Some(&item_index)
            {
                let sub_prefix = format!("{key}-sub");
                let child_scope = CollectScope {
                    sections: sub,
                    path: &here,
                    prefix: &sub_prefix,
                    open: &scope.open[1..],
                };
                collect_rows(&child_scope, rows);
            }
            rows.push(Row {
                key,
                path: here,
                submenu: item.submenu.is_some(),
                enterable,
            });
            item_index += 1;
        }
    }
}

/// What a surface's keys can ask of the menu.
struct Hands<S> {
    depth: usize,
    has_open_child: bool,
    open: Submenu<S>,
    close_to: CloseTo<S>,
    /// Present for non-modal (`keeps_text_selection`) menus so Escape closes the menu.
    dismiss: Option<Dismiss<S>>,
    before_keys: Option<KeyHook<S>>,
    suppress_hover: Option<HoverFlag<S>>,
}

fn menu_key<S>(s: &mut S, ev: &KeyEvent, tx: &mut Tx, rows: &[Row], hands: &Hands<S>) -> bool {
    if let Some(suppress) = &hands.suppress_hover {
        suppress(s);
    }
    if let Some(before) = &hands.before_keys
        && before(s, ev, tx)
    {
        return true;
    }
    let focused = tx.focused().and_then(|k| rows.iter().find(|r| r.key == k));
    if let Some(dismiss) = &hands.dismiss
        && non_modal_key(s, ev, tx, focused.is_some(), dismiss)
    {
        return true;
    }
    let m = ev.mods;
    let plain = !(m.ctrl || m.cmd || m.alt || m.logo || m.shift);
    if ev.is_command('a') {
        return true;
    }
    if ev.key == Key::Tab && !(m.ctrl || m.cmd || m.alt || m.logo) {
        let to = if m.shift { Key::Up } else { Key::Down };
        tx.send_key(KeyEvent {
            key: to,
            mods: Mods::default(),
        });
        return true;
    }
    if !plain {
        return false;
    }
    match &ev.key {
        Key::Right | Key::Enter => {}
        Key::Text(t) if t == " " => {}
        Key::Left if hands.has_open_child => {
            (hands.close_to)(s, hands.depth);
            return true;
        }
        Key::Left if hands.depth > 0 => {
            (hands.close_to)(s, hands.depth - 1);
            return true;
        }
        Key::Up | Key::Down | Key::Home | Key::End if hands.has_open_child => {
            (hands.close_to)(s, hands.depth);
            return false;
        }
        _ => return false,
    }
    match focused {
        Some(row) if row.submenu => {
            (hands.open)(s, row.path.clone());
            if row.enterable {
                tx.focus(format!("{}-sub-menu", row.key), true);
            }
            true
        }
        _ => false,
    }
}

fn non_modal_key<S>(
    s: &mut S,
    ev: &KeyEvent,
    tx: &mut Tx,
    focused_row: bool,
    dismiss: &Dismiss<S>,
) -> bool {
    let m = ev.mods;
    if m.ctrl || m.cmd || m.alt || m.logo {
        return false;
    }
    match ev.key {
        Key::Escape => {
            if !tx.key_repeat() {
                dismiss(s, tx);
            }
            true
        }
        Key::Function(6) => true,
        Key::PageUp | Key::PageDown | Key::Home | Key::End if !focused_row => true,
        _ => false,
    }
}

pub(super) fn width(look: &Look, header: &[String], sections: &[Section]) -> f32 {
    width_with_min(look, header, sections, MIN_WIDTH)
}

/// Like [`width`], with a minimum width floor of at least `min_width` points.
pub(super) fn width_with_min(
    look: &Look,
    header: &[String],
    sections: &[Section],
    min_width: f32,
) -> f32 {
    let k = &look.kit;
    let measure = |t: &str, style: TextStyle| rune::text::measure(t, &[], style, None).0.ceil();
    let hint = TextStyle {
        line_height: 11.0,
        ..k.ty.small_medium
    };
    let row_pad = ROW_PL + ROW_PR;
    let has_icons = super::model::items(sections).any(|i| i.icon.is_some());
    let header_w = header.iter().enumerate().map(|(index, l)| {
        2.0 * HEADER_PAD_X + measure(&shown(l), header_line_style(look, index).0)
    });
    let section_label_w = sections.iter().filter_map(|s| {
        let label = s.label.as_deref()?;
        let icon_extra = if s.icon.is_some() {
            HEADING_ICON_SIZE + HEADING_ICON_GAP
        } else {
            0.0
        };
        Some(row_pad + icon_extra + measure(label, k.ty.small_medium))
    });
    let mut w: f32 = header_w.chain(section_label_w).fold(0.0, f32::max);
    for item in super::model::items(sections) {
        let mut text = measure(&item.label, k.ty.ui_compact);
        if let Some(d) = &item.description {
            text = text.max(measure(d, k.ty.small));
        }
        let mut row = row_pad + text;
        if has_icons {
            row += icon_slot_width(look) + ROW_GAP;
        }
        if let Some(s) = &item.shortcut {
            row += ROW_GAP + measure(s, hint);
        }
        if item.checked.is_some() {
            row += ROW_GAP + INDICATOR_SIZE;
        }
        if item.submenu.is_some() {
            row += ROW_GAP + CHEVRON_SIZE;
        }
        w = w.max(row);
    }
    // The floor counts the rows' width alone, as GTK's `min-width` did, so the frame adds to it.
    let frame = 2.0 * (LIST_PAD + BORDER);
    let floor = min_width.max(MIN_WIDTH) + frame;
    let scale = strata_kit::typography::factor(k.ty.ui_compact.size).max(1.0);
    let ceiling = (MAX_WIDTH * scale).round().max(floor);
    (w + frame).clamp(floor, ceiling)
}

fn item_height(look: &Look, item: &Item) -> f32 {
    if item.description.is_some() {
        let ty = &look.kit.ty;
        (12.0 + ty.ui_compact.line_px() + 2.0 + ty.small.line_px()).max(ROW)
    } else {
        ROW
    }
}

pub(super) fn height(look: &Look, header: &[String], sections: &[Section]) -> f32 {
    let sections: Vec<&Section> = sections.iter().filter(|s| !s.items.is_empty()).collect();
    let separators =
        sections.len().saturating_sub(1) + usize::from(!header.is_empty() && !sections.is_empty());
    let labels = sections.iter().filter(|s| s.label.is_some()).count();
    let (list_top, list_bottom) = match (header.is_empty(), sections.is_empty()) {
        (true, _) => (LIST_PAD, LIST_PAD),
        (false, false) => (0.0, LIST_PAD),
        (false, true) => (0.0, 0.0),
    };
    let rows: f32 = sections
        .iter()
        .flat_map(|s| s.items.iter())
        .map(|i| item_height(look, i))
        .sum();
    2.0 * BORDER
        + header_height(look, header)
        + list_top
        + list_bottom
        + ROW * labels as f32
        + rows
        + (1.0 + 2.0 * SEPARATOR_GAP) * separators as f32
}
