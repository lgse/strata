// SPDX-License-Identifier: MIT

//! [`PlacesSidebar`]: the builder that lays out the places, PINNED, the user's sections and DEVICES.

use std::rc::Rc;

use rune::{Drag, El, Mods, Phase, PointerPress, ScrollSpec, Tx, col, el, row, text};
use strata_kit::look::Look;
use strata_kit::slots::sidebar as slot;

use super::across::{PinSpan, PinSpans};
use super::data::{CustomSection, ItemId, Pin, SidebarData};
use super::drag::{Block, Landing, RowDrag};
use super::heading::{Heading, HeadingId, heading};
use super::intent::{DropSite, Gap, Section, SidebarIntent};
use super::rows::{
    Ctx, Reordering, RowNav, Spec, custom_row, device_row, folder_row, row_icon, trash_full,
    trash_icon,
};
use super::state::{SidebarState, Step};
use super::{ActionFn, Emit, drops};
use crate::contract::dnd::{Dnd, DropAction, DropHover, DropOffer};
use crate::scroll::{Bar, BarLook, anchor};

type DragFn<S> = Rc<dyn Fn(&mut S, &mut Drag, &mut Tx)>;

pub struct PlacesSidebar<'a, S> {
    key: String,
    state: &'a SidebarState,
    access: fn(&mut S) -> &mut SidebarState,
    data: SidebarData<'a>,
    custom_sections: &'a [CustomSection],
    dnd: Dnd<S>,
    content: &'static [&'static str],
    action: Option<ActionFn<S>>,
    reorder: bool,
    new_tabs: bool,
    tenxer: bool,
    confined_grip: bool,
    footer: Option<Box<dyn FnOnce(Step) -> El + 'a>>,
    trash: Option<Box<dyn FnOnce(El) -> El + 'a>>,
    background_drag: Option<DragFn<S>>,
    emit: Emit<S>,
}

impl<'a, S: 'static> PlacesSidebar<'a, S> {
    /// A sidebar of `data`, with its state `state`, which `access` finds in the app's state.
    pub fn new(
        state: &'a SidebarState,
        access: fn(&mut S) -> &mut SidebarState,
        data: SidebarData<'a>,
    ) -> Self {
        PlacesSidebar {
            key: super::DEFAULT_KEY.into(),
            state,
            access,
            data,
            custom_sections: &[],
            dnd: Dnd::rune(),
            content: &[],
            action: None,
            reorder: false,
            new_tabs: true,
            tenxer: false,
            confined_grip: false,
            footer: None,
            trash: None,
            background_drag: None,
            emit: Rc::new(|_, _, _| {}),
        }
    }

    /// The key every element's key starts with (default `places`).
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn custom_sections(mut self, sections: &'a [CustomSection]) -> Self {
        self.custom_sections = sections;
        self
    }

    /// How drop zones attach (default [`Dnd::rune`]).
    pub fn dnd(mut self, dnd: Dnd<S>) -> Self {
        self.dnd = dnd;
        self
    }

    pub fn content_types(mut self, mimes: &'static [&'static str]) -> Self {
        self.content = mimes;
        self
    }

    pub fn drop_action(
        mut self,
        f: impl Fn(&S, &ItemId, &DropOffer, Mods) -> Option<DropAction> + 'static,
    ) -> Self {
        self.action = Some(Rc::new(f));
        self
    }

    pub fn reorder(mut self, on: bool) -> Self {
        self.reorder = on;
        self
    }

    /// Whether a middle click opens a row in a new tab (default on; off in the file chooser).
    pub fn open_in_new_tab(mut self, on: bool) -> Self {
        self.new_tabs = on;
        self
    }

    pub fn tenxer(mut self, on: bool) -> Self {
        self.tenxer = on;
        self
    }

    pub fn confined_grip(mut self, on: bool) -> Self {
        self.confined_grip = on;
        self
    }

    /// Below the list, outside its scroll: Strata's update notice, built for the step shown.
    pub fn footer(mut self, f: impl FnOnce(Step) -> El + 'a) -> Self {
        self.footer = Some(Box::new(f));
        self
    }

    pub fn trash_icon(mut self, f: impl FnOnce(El) -> El + 'a) -> Self {
        self.trash = Some(Box::new(f));
        self
    }

    /// Hears every [`SidebarIntent`].
    pub fn on_intent(mut self, f: impl Fn(&mut S, SidebarIntent, &mut Tx) + 'static) -> Self {
        self.emit = Rc::new(f);
        self
    }

    pub fn on_background_drag(mut self, f: impl Fn(&mut S, &mut Drag, &mut Tx) + 'static) -> Self {
        self.background_drag = Some(Rc::new(f));
        self
    }

    fn resize_grip(&self, look: &Look, width: f32) -> El {
        grip(
            &self.key,
            look,
            self.access,
            GripSpec {
                width,
                resizing: self.state.resizing,
                confined: self.confined_grip,
            },
        )
    }

    pub fn build(self, look: &Look) -> El {
        let shown = self.state.width.shown();
        if self.state.last_shown.replace(Some(shown)) != Some(shown) || shown == Step::Hidden {
            self.state.scroll_bar.release();
        }
        let card = &look.slots.sidebar.card;
        // Keep fill and border color attached while hidden (at zero width) so
        // `Hidden -> Full` disclosure motion never interpolates from transparent.
        let root = col()
            .key(self.key.clone())
            .min_h(0.0)
            .motion(look.kit.motion.disclosure);
        if shown == Step::Hidden {
            let root = root
                .w(0.0)
                .fill(slot::card_fill(look))
                .border_sides([0.0; 4], look.kit.c.border_base)
                .a11y_hidden();
            return card.place_hidden(look, root);
        }
        let rail = shown == Step::Rail;
        let bar_look = sidebar_bar_look(look, rail);
        let bar_shown = self.state.sync_bar_shown(bar_look);
        let action_row = (!rail && !self.state.devices_collapsed)
            .then_some(self.state.action_row.as_ref())
            .flatten()
            .filter(|item| {
                self.data.devices.iter().any(|d| {
                    !d.pending && &d.item() == *item && (d.lock.is_some() || d.release.is_some())
                })
            });
        let ctx = Ctx {
            key: &self.key,
            look,
            state: self.state,
            access: self.access,
            emit: self.emit.clone(),
            dnd: &self.dnd,
            content: self.content,
            action: self.action.as_ref(),
            action_row,
            reorder: self.reorder,
            rail,
            bar_shown,
            new_tabs: self.new_tabs,
            tenxer: self.tenxer,
            labels: self.data.labels,
            spans: Rc::new(pin_spans(
                self.state,
                &self.data,
                self.custom_sections,
                look,
            )),
        };
        let width = if rail {
            slot::rail_width(look)
        } else {
            self.state.width.pane.width()
        };
        let grip = (!rail).then(|| self.resize_grip(look, width));
        let list = build_list(&ctx, &self.data, self.custom_sections, bar_look, self.trash);
        let scroll = scroll_area(
            list,
            ScrollAreaSpec {
                key: &self.key,
                access: self.access,
                bar: &self.state.scroll_bar,
                bar_look,
                grip,
                emit: &self.emit,
                background_drag: self.background_drag,
            },
        );
        let mut root = slot::paint(look, root.w(width)).child(scroll);
        if let Some(f) = self.footer {
            root = root.child(f(shown));
        }
        let root = self.dnd.drop_zone_keyed(
            root,
            self.key.clone(),
            drops::background(self.access, &self.emit),
        );
        card.place(look, root).motion(look.kit.motion.disclosure)
    }
}

fn build_list<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    custom_sections: &[CustomSection],
    bar_look: BarLook,
    trash_hook: Option<Box<dyn FnOnce(El) -> El + '_>>,
) -> El {
    let fill_empty_pins =
        empty_pins_fill_list(ctx, data) && !custom_sections.iter().any(CustomSection::is_visible);
    let pad = list_pad(ctx.look, ctx.rail);
    let pr = list_trailing_pad(ctx.look, ctx.rail, ctx.bar_shown, bar_look);
    let pl = if ctx.rail {
        (slot::rail_width(ctx.look) - pr - rail_icon_width(ctx.look)).clamp(0.0, pad)
    } else {
        pad
    };
    let access = ctx.access;
    let mut list = col()
        .key(format!("{}-list", ctx.key))
        .role("list")
        .focus_group()
        .w_full()
        .pt(pad + slot::row_gap(ctx.look))
        .pb(pad)
        .pl(pl)
        .pr(pr)
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            let st = access(s);
            st.list_height = rect[3];
            if st.sync_bar_shown_changed(bar_look) {
                tx.instant();
            } else {
                tx.live_only();
            }
        })
        .child(places(ctx, data, trash_hook));
    if fill_empty_pins {
        list = list.grow(1.0);
    }
    let mut has_above = !data.places.is_empty();
    for group in pin_groups(ctx.state, data) {
        let around = Around {
            above: has_above,
            fills_below: fill_empty_pins && group.section == Section::Pinned,
        };
        if let Some(section) = pin_group(ctx, data, &group, around) {
            list = list.child(section);
            has_above = true;
        }
    }
    if let Some(devices) = devices(ctx, data, custom_sections, has_above) {
        list = list.child(devices);
        has_above = true;
    }
    for section in custom_sections.iter().filter(|s| s.is_visible()) {
        list = list.child(custom_section(ctx, data, section, has_above));
        has_above = true;
    }
    list
}

/// Whether PINNED, empty and revealed by a drag, takes the blank space below it as its drop
/// target: nothing is listed after it.
fn empty_pins_fill_list<S>(ctx: &Ctx<'_, S>, data: &SidebarData<'_>) -> bool {
    data.pins.is_empty()
        && ctx.state.pinning()
        && data.sections.is_empty()
        && data.devices.is_empty()
}

/// Full-sidebar trailing resize grip width: 1 pt right border plus `space.sm` (6 pt) inside.
pub(crate) fn full_grip_width(look: &Look) -> f32 {
    look.space.sm + 1.0
}

fn list_pad(look: &Look, rail: bool) -> f32 {
    if rail {
        slot::rail_padding(look)
    } else {
        slot::card_padding(look)
    }
}

/// A rail row's icon and the space before it.
fn rail_icon_width(look: &Look) -> f32 {
    slot::rail_row_padding(look) + slot::icon_box(look)
}

/// Trailing padding on the list container: balanced `space.xs`, as GTK's overlay scrollbar
/// rested in that margin at the pane's edge. The narrow rail makes room for its bar.
fn list_trailing_pad(look: &Look, rail: bool, bar_shown: bool, bar_look: BarLook) -> f32 {
    let pad = list_pad(look, rail);
    if !(rail && bar_shown) {
        return pad;
    }
    let max_pr = (slot::rail_width(look) - rail_icon_width(look)).max(pad);
    (bar_look.edge + bar_look.thickness + 1.0)
        .min(max_pr)
        .max(pad)
}

fn sidebar_bar_look(look: &Look, rail: bool) -> BarLook {
    let mut bar_look = BarLook::app(look);
    // Clear of the card's rounded corners, which would cut the bar off.
    bar_look.ends = look.space.xs.max(look.slots.sidebar.card.radius());
    // The full sidebar's bar rests against the pane's 1 px right border, as GTK's did.
    bar_look.edge = if rail { look.space.xxs } else { 1.0 };
    bar_look
}

struct ScrollAreaSpec<'a, S> {
    key: &'a str,
    access: fn(&mut S) -> &mut SidebarState,
    bar: &'a Bar,
    bar_look: BarLook,
    /// The resize grip, under the bar so the bar's thumb stays draggable at the pane's edge.
    grip: Option<El>,
    emit: &'a super::Emit<S>,
    background_drag: Option<DragFn<S>>,
}

fn scroll_area<S: 'static>(list: El, spec: ScrollAreaSpec<'_, S>) -> El {
    let scroll_key = format!("{}-scroll", spec.key);
    let bar_key = format!("{}-scrollbar", spec.key);
    let emit = spec.emit.clone();
    let access = spec.access;
    let bar_look = spec.bar_look;
    let scroll = col()
        .key(scroll_key.clone())
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(spec.bar.watch())
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            let st = access(s);
            st.viewport_height = rect[3];
            if st.sync_bar_shown_changed(bar_look) {
                tx.instant();
            } else {
                tx.live_only();
            }
        })
        .child(list)
        .on_secondary_press(move |s: &mut S, point: PointerPress, tx: &mut Tx| {
            emit(s, SidebarIntent::ContextMenu { item: None, point }, tx)
        });
    let viewport = match spec.background_drag {
        Some(drag) => scroll
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| drag(s, d, tx))
            .focusable(false)
            .preserve_focus_on_press(true),
        None => scroll,
    };
    let bar_el = spec
        .bar
        .build::<S>(&bar_key, &scroll_key, bar_look)
        .wheel_scrolls(scroll_key);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .clip_soft(0.0)
        .child(viewport)
        .children(spec.grip)
        .child(anchor(0.0, 0.0, bar_el))
}

/// The built-in places block: one reorderable list.
fn places<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    trash_hook: Option<Box<dyn FnOnce(El) -> El + '_>>,
) -> El {
    let look = ctx.look;
    let n = data.places.len();
    let mut hook = trash_hook;
    let mut block = col()
        .key(format!("{}-places", ctx.key))
        .w_full()
        .gap(slot::row_gap(look));
    for (i, p) in data.places.iter().enumerate() {
        let item = p.item();
        let selected = data.current == Some(&item);
        let icon = match trash_full(p.kind) {
            Some(full) => trash_icon(ctx.key, look, full, selected, hook.take()),
            None => row_icon(look, &p.icon, p.tint, selected),
        };
        let spec = Spec {
            item,
            label: &p.label,
            selected,
            disabled: false,
            accepts_drops: p.accepts_drops,
            new_tab: ctx.new_tabs,
            keycap: p.keycap.as_deref(),
            description: p.description.as_deref(),
            reorder: Some((i, n)),
            lifted: ctx.state.places_reorder.dragging() == Some(i),
            error: false,
        };
        let intent: Rc<dyn Fn(usize, Landing) -> SidebarIntent> =
            Rc::new(move |from, landing| SidebarIntent::MovePlace {
                from,
                to: landing.place(from, n),
                landing,
            });
        let reorder = ctx.reorder.then_some(Reordering {
            state: &ctx.state.places_reorder,
            block: Block::Places,
            intent,
            nudge: 0.0,
        });
        block = block.child(folder_row(ctx, spec, icon, reorder));
    }
    block
}

/// One block of pins under a heading: PINNED, or a section the user made.
struct PinGroup<'a> {
    section: Section,
    name: &'a str,
    title: &'a str,
    pins: &'a [Pin],
    /// Shown with no pins. PINNED shows empty only while a drag could pin into it.
    kept_empty: bool,
    block: Block,
    drag: RowDrag,
    /// The pins' ids, for the move a reordering drag asks for.
    ids: Rc<[String]>,
}

/// What surrounds a pin group in the list.
#[derive(Clone, Copy)]
struct Around {
    /// Rows are drawn above it: a separator sets it apart.
    above: bool,
    /// Empty, it takes the blank space left below it as its drop target.
    fills_below: bool,
}

/// PINNED, then the sections the user made, in the order they are drawn.
fn pin_groups<'a>(state: &SidebarState, data: &SidebarData<'a>) -> Vec<PinGroup<'a>> {
    let pinned = PinGroup {
        section: Section::Pinned,
        name: data.labels.pinned,
        title: data.labels.pinned,
        pins: data.pins,
        kept_empty: false,
        block: Block::Pins,
        drag: state.pins_reorder,
        ids: pin_ids(data.pins),
    };
    let custom = data.sections.iter().map(|section| PinGroup {
        section: section.section(),
        name: &section.name,
        title: &section.label,
        pins: &section.pins,
        kept_empty: true,
        block: Block::Custom(section.id),
        drag: state.section_drag(section.id),
        ids: pin_ids(&section.pins),
    });
    std::iter::once(pinned).chain(custom).collect()
}

fn pin_ids(pins: &[Pin]) -> Rc<[String]> {
    pins.iter().map(|p| p.id.clone()).collect()
}

impl PinGroup<'_> {
    fn shown(&self, state: &SidebarState) -> bool {
        !self.pins.is_empty() || self.kept_empty || state.pinning()
    }

    /// Folded: only the open pin, if it is one of these, stays under the heading.
    fn collapsed(&self, state: &SidebarState) -> bool {
        state.collapsed(self.section) && !self.pins.is_empty()
    }

    /// The pins drawn under the heading, by index.
    fn drawn(&self, state: &SidebarState, data: &SidebarData<'_>) -> Vec<usize> {
        if self.collapsed(state) {
            data.current_in(self.pins).into_iter().collect()
        } else {
            (0..self.pins.len()).collect()
        }
    }
}

/// Where the pin headings and their rows are drawn, for a pin dragged from one to another.
fn pin_spans(
    state: &SidebarState,
    data: &SidebarData<'_>,
    custom: &[CustomSection],
    look: &Look,
) -> PinSpans {
    let spans = pin_groups(state, data)
        .into_iter()
        .filter(|group| group.shown(state))
        .map(|group| PinSpan {
            section: group.section,
            rows: group
                .drawn(state, data)
                .into_iter()
                .map(|i| group.pins[i].item())
                .collect(),
            folded: group.collapsed(state),
            ids: group.ids,
        })
        .collect();
    PinSpans {
        spans,
        below: if data.devices.is_empty() {
            custom
                .iter()
                .find(|s| s.is_visible())
                .map(|s| HeadingId::Contributed(s.id.clone()))
        } else {
            Some(HeadingId::Section(Section::Devices))
        },
        pitch: slot::row_height(look) + slot::row_gap(look),
    }
}

fn pin_group<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    group: &PinGroup<'_>,
    around: Around,
) -> Option<El> {
    let look = ctx.look;
    let n = group.pins.len();
    if !group.shown(ctx.state) {
        return None;
    }
    let collapsed = group.collapsed(ctx.state);
    let mut section = col()
        .key(format!("{}-section-{}", ctx.key, group.section.id()))
        .role("group")
        .w_full()
        .offset(0.0, ctx.spans.section_shift(ctx.state, group.section))
        .motion(look.kit.motion.disclosure);
    if around.fills_below {
        section = section.grow(1.0);
    }
    if around.above {
        section = section.child(separator(ctx, &group.section.id()));
    }
    section = section.child(heading(
        ctx,
        Heading {
            section: HeadingId::Section(group.section),
            name: group.name,
            title: group.title,
            rows: n,
            collapsed,
        },
    ));
    let shown = group.drawn(ctx.state, data);
    let verdict = ctx.state.gap_verdict();
    if let Some(&first) = shown.first() {
        section = section.child(gap(ctx, group, first, verdict));
    }
    for i in shown {
        section = section.child(pin_row(ctx, data, group, i));
        section = section.child(gap(ctx, group, i + 1, verdict));
    }
    if n == 0 && ctx.state.pinning() {
        let fills_below = around.fills_below;
        section = section.child(empty_pin_gap(ctx, group.section, verdict, fills_below));
    }
    Some(section)
}

fn pin_row<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    group: &PinGroup<'_>,
    i: usize,
) -> El {
    let n = group.pins.len();
    let p = &group.pins[i];
    let item = p.item();
    let selected = data.current == Some(&item);
    // Collapsed, the lone open pin has nowhere to move to.
    let movable = !group.collapsed(ctx.state);
    let spec = Spec {
        item,
        label: &p.label,
        selected,
        disabled: false,
        accepts_drops: p.accepts_drops,
        new_tab: ctx.new_tabs,
        keycap: p.keycap.as_deref(),
        description: p.description.as_deref(),
        reorder: Some((i, n)),
        lifted: movable && group.drag.dragging() == Some(i),
        error: p.error,
    };
    // The held pin stays under the pointer while its section makes way; the others open a slot.
    let nudge = if spec.lifted {
        -ctx.spans.section_shift(ctx.state, group.section)
    } else {
        ctx.spans.row_shift(ctx.state, group.section, i)
    };
    let (ids, section) = (group.ids.clone(), group.section);
    let intent: Rc<dyn Fn(usize, Landing) -> SidebarIntent> =
        Rc::new(move |from, landing| SidebarIntent::MovePin {
            section,
            id: ids[from].clone(),
            from,
            to: landing.place(from, n),
            landing,
        });
    let reorder = (ctx.reorder && movable).then_some(Reordering {
        state: &group.drag,
        block: group.block,
        intent,
        nudge,
    });
    let icon = row_icon(ctx.look, &p.icon, p.tint, selected);
    folder_row(ctx, spec, icon, reorder)
}

/// The gap at index `i` of `section`'s full list of `pins`, with the pins on either side.
pub(crate) fn gap_at(section: Section, pins: &[Pin], i: usize) -> Gap {
    Gap {
        section,
        index: i,
        before: i
            .checked_sub(1)
            .and_then(|b| pins.get(b))
            .map(|p| p.id.clone()),
        after: pins.get(i).map(|p| p.id.clone()),
    }
}

/// The key of a gap's `part` (`gap` or `band`). PINNED's are `{key}-{part}-{i}`.
fn gap_key<S>(ctx: &Ctx<'_, S>, section: Section, part: &str, i: usize) -> String {
    match section {
        Section::Custom(_) => format!("{}-{part}-{}-{i}", ctx.key, section.id()),
        Section::Pinned | Section::Devices => format!("{}-{part}-{i}", ctx.key),
    }
}

fn gap_open<S>(ctx: &Ctx<'_, S>, section: Section, i: usize, verdict: super::PinVerdict) -> bool {
    matches!(
        ctx.state.drop_over(),
        Some((DropSite::Gap(s, g), DropHover::Accepting)) if *s == section && *g == i
    ) && ctx.state.pin_check.shows(verdict)
}

fn gap_line(look: &Look) -> El {
    let closed = slot::row_gap(look);
    el().key("line")
        .h(closed)
        .w_full()
        .radius(closed / 2.0)
        .fill(look.kit.c.bg_accent)
}

fn gap<S: 'static>(
    ctx: &Ctx<'_, S>,
    group: &PinGroup<'_>,
    i: usize,
    verdict: super::PinVerdict,
) -> El {
    let look = ctx.look;
    let open = gap_open(ctx, group.section, i, verdict);
    let closed = slot::row_gap(look);
    let height = if open { slot::gap_open(look) } else { closed };
    let reach = slot::gap_reach(look);
    let band_h = (height + reach).max(closed + 2.0 * reach);
    let gap = gap_at(group.section, group.pins, i);
    let band_key = gap_key(ctx, group.section, "band", i);
    let band = el()
        .key(band_key.clone())
        .absolute(0.0, -reach)
        .w_full()
        .h(band_h);
    let band = ctx.dnd.drop_zone_keyed(
        band,
        band_key,
        drops::gap(ctx.access, &ctx.emit, gap, verdict, &ctx.state.pin_check),
    );
    let mut g = col()
        .key(gap_key(ctx, group.section, "gap", i))
        .w_full()
        .h(height)
        .px(look.space.xs)
        .justify_center()
        .paint_order(1)
        .motion(look.kit.motion.disclosure)
        .a11y_hidden();
    if open {
        g = g.child(gap_line(look));
    }
    g.child(band)
}

/// Generous drop target below an empty pin heading during a drag: PINNED's, revealed by the
/// drag, or a section's the user made. PINNED's fills the remaining blank sidebar space when
/// nothing follows it, and otherwise reserves one row height without overlapping the rows below.
fn empty_pin_gap<S: 'static>(
    ctx: &Ctx<'_, S>,
    section: Section,
    verdict: super::PinVerdict,
    fill_below: bool,
) -> El {
    let look = ctx.look;
    let open = gap_open(ctx, section, 0, verdict);
    let reach = slot::gap_reach(look);
    let bottom = if fill_below {
        -look.space.xs
    } else {
        -look.space.sm
    };
    let band_key = gap_key(ctx, section, "band", 0);
    let band = el()
        .key(band_key.clone())
        .pin(Some(0.0), Some(-reach), Some(0.0), Some(bottom));
    let band = ctx.dnd.drop_zone_keyed(
        band,
        band_key,
        drops::gap(
            ctx.access,
            &ctx.emit,
            gap_at(section, &[], 0),
            verdict,
            &ctx.state.pin_check,
        ),
    );
    let min_h = slot::row_height(look).max(slot::gap_open(look));
    let mut g = col()
        .key(gap_key(ctx, section, "gap", 0))
        .w_full()
        .px(look.space.xs)
        .paint_order(1)
        .motion(look.kit.motion.disclosure)
        .a11y_hidden();
    g = if fill_below {
        g.min_h(min_h).grow(1.0)
    } else {
        g.h(min_h)
    };
    if open {
        g = g.child(
            col()
                .w_full()
                .h(slot::gap_open(look))
                .justify_center()
                .a11y_hidden()
                .child(gap_line(look)),
        );
    }
    g.child(band)
}

fn devices<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    custom_sections: &[CustomSection],
    has_above: bool,
) -> Option<El> {
    let look = ctx.look;
    let n = data.devices.len();
    if n == 0 {
        return None;
    }
    let collapsed = ctx.state.devices_collapsed;
    let mut section = col()
        .key(format!("{}-section-devices", ctx.key))
        .role("group")
        .w_full()
        .gap(slot::row_gap(look))
        .offset(0.0, ctx.spans.section_shift(ctx.state, Section::Devices))
        .motion(look.kit.motion.disclosure);
    if has_above {
        section = section.child(separator(ctx, &Section::Devices.id()));
    }
    section = section.child(heading(
        ctx,
        Heading {
            section: HeadingId::Section(Section::Devices),
            name: data.labels.devices,
            title: data.labels.devices,
            rows: n,
            collapsed,
        },
    ));
    if collapsed {
        return Some(section);
    }
    let row_keys = focusable_row_keys(ctx, data, custom_sections);
    for (index, d) in data.devices.iter().enumerate() {
        if index > 0 && d.divider_before {
            section = section.child(drive_divider(ctx, &d.id));
        }
        let nav = row_nav(&row_keys, d.item().key(ctx.key));
        section = section.child(device_row(ctx, d, data.current == Some(&d.item()), &nav));
    }
    Some(section)
}

fn custom_section<S: 'static>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    section: &CustomSection,
    has_above: bool,
) -> El {
    let look = ctx.look;
    let id = format!("custom-{}", section.id);
    let collapsed = ctx.state.contributed_is_collapsed(&section.id);
    let mut block = col()
        .key(format!("{}-section-{id}", ctx.key))
        .role("group")
        .w_full()
        .gap(slot::row_gap(look))
        .offset(0.0, ctx.spans.section_shift(ctx.state, Section::Devices))
        .motion(look.kit.motion.disclosure);
    if has_above {
        block = block.child(separator(ctx, &id));
    }
    block = block.child(heading(
        ctx,
        Heading {
            section: HeadingId::Contributed(section.id.clone()),
            name: &section.title,
            title: &section.title,
            rows: section.items.len(),
            collapsed,
        },
    ));
    if collapsed {
        return block;
    }
    if section.items.is_empty() {
        if !ctx.rail
            && let Some(msg) = section
                .error_text
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| section.empty_text.as_deref().filter(|s| !s.is_empty()))
        {
            block = block.child(custom_status_caption(ctx, &section.id, msg));
        }
        return block;
    }
    for entry in &section.items {
        let item = entry.item(&section.id);
        let selected = data.current == Some(&item);
        block = block.child(custom_row(ctx, &section.id, entry, selected));
    }
    block
}

fn custom_status_caption<S>(ctx: &Ctx<'_, S>, section_id: &str, message: &str) -> El {
    let look = ctx.look;
    let pl =
        slot::row_padding(look) + ((slot::icon_box(look) - slot::icon_glyph(look)) / 2.0).floor();
    row()
        .key(format!("{}-custom-status-{section_id}", ctx.key))
        .w_full()
        .pl(pl)
        .pr(look.space.md)
        .py(look.space.xs)
        .child(
            text(message)
                .font(look.kit.ty.ui_compact)
                .color(look.kit.c.text_muted)
                .wrap()
                .w_full(),
        )
}

/// Ordered keys of every focusable row in `PlacesSidebar`'s roving `focus_group`.
fn focusable_row_keys<S>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    custom_sections: &[CustomSection],
) -> Vec<String> {
    let mut keys: Vec<String> = data.places.iter().map(|p| p.item().key(ctx.key)).collect();
    for group in pin_groups(ctx.state, data) {
        push_group_row_keys(ctx, data, &group, &mut keys);
    }
    push_device_row_keys(ctx, data, &mut keys);
    push_custom_row_keys(ctx, custom_sections, &mut keys);
    keys
}

fn push_custom_row_keys<S>(
    ctx: &Ctx<'_, S>,
    custom_sections: &[CustomSection],
    keys: &mut Vec<String>,
) {
    for section in custom_sections.iter().filter(|s| s.is_visible()) {
        keys.push(format!("{}-heading-custom-{}", ctx.key, section.id));
        if ctx.state.contributed_is_collapsed(&section.id) {
            continue;
        }
        keys.extend(
            section
                .items
                .iter()
                .map(|entry| entry.item(&section.id).key(ctx.key)),
        );
    }
}

fn push_group_row_keys<S>(
    ctx: &Ctx<'_, S>,
    data: &SidebarData<'_>,
    group: &PinGroup<'_>,
    keys: &mut Vec<String>,
) {
    if !group.shown(ctx.state) {
        return;
    }
    keys.push(group.section.heading_key(ctx.key));
    if group.collapsed(ctx.state) {
        if let Some(i) = data.current_in(group.pins) {
            keys.push(group.pins[i].item().key(ctx.key));
        }
        return;
    }
    keys.extend(group.pins.iter().map(|p| p.item().key(ctx.key)));
}

fn push_device_row_keys<S>(ctx: &Ctx<'_, S>, data: &SidebarData<'_>, keys: &mut Vec<String>) {
    if data.devices.is_empty() {
        return;
    }
    keys.push(Section::Devices.heading_key(ctx.key));
    if ctx.state.devices_collapsed {
        return;
    }
    keys.extend(
        data.devices
            .iter()
            .filter(|d| !d.pending)
            .map(|d| d.item().key(ctx.key)),
    );
}

fn row_nav(row_keys: &[String], row: String) -> RowNav {
    let pos = row_keys.iter().position(|k| k == &row);
    let prev = pos
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| row_keys.get(i))
        .cloned();
    let next = pos.and_then(|i| row_keys.get(i + 1)).cloned();
    let first = row_keys.first().cloned().unwrap_or_else(|| row.clone());
    let last = row_keys.last().cloned().unwrap_or(row);
    RowNav {
        prev,
        next,
        first,
        last,
    }
}

/// Subtle inset hairline separating consecutive drive groups in DEVICES.
fn drive_divider<S>(ctx: &Ctx<'_, S>, id: &str) -> El {
    let look = ctx.look;
    let inset = if ctx.rail { 2.0 } else { 10.0 };
    el().key(format!("{}-device-divider-{id}", ctx.key))
        .h(1.0)
        .mx(inset)
        .my(4.0)
        .fill(slot::divider_color(look))
        .a11y_hidden()
}

/// Section separator above PINNED, a section the user made and DEVICES: reserves the same vertical slot in
/// both modes and paints a hairline only in the rail, where headings hide their rule.
fn separator<S>(ctx: &Ctx<'_, S>, id: &str) -> El {
    let look = ctx.look;
    let fill = if ctx.rail {
        slot::divider_color(look)
    } else {
        rune::Color::TRANSPARENT
    };
    el().key(format!("{}-separator-{id}", ctx.key))
        .h(1.0)
        .w_full()
        // The block above ends in a row gap, as GTK's drop gaps did.
        .mt(look.space.sm + slot::row_gap(look))
        .mb(look.space.sm)
        .fill(fill)
        .a11y_hidden()
}

#[derive(Clone, Copy)]
struct GripSpec {
    width: f32,
    resizing: bool,
    confined: bool,
}

fn grip<S: 'static>(
    key: &str,
    look: &Look,
    access: fn(&mut S) -> &mut SidebarState,
    spec: GripSpec,
) -> El {
    let w = if spec.confined {
        1.0
    } else {
        full_grip_width(look)
    };
    let x = spec.width - w;
    let line_x = w - 1.0;
    let rest = if spec.resizing { 1.0 } else { 0.0 };
    let line = el()
        .key(format!("{key}-grip-line"))
        .pin(Some(line_x), Some(0.0), None, Some(0.0))
        .w(1.0)
        .fill(look.kit.c.border_focus)
        .group_opacity(rest, 1.0)
        .opacity_motion(rune::Anim::INSTANT)
        .a11y_hidden()
        .inert();
    el().key(format!("{key}-grip"))
        .absolute(x, 0.0)
        .w(w)
        .h_full()
        .cursor(rune::Cursor::ResizeColumn)
        .hover_group()
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .a11y_hidden()
        .child(line)
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            let state = access(s);
            match d.phase {
                Phase::Down => {
                    d.data = state.width.pane.width();
                    state.resizing = true;
                }
                Phase::Move => {
                    tx.instant();
                    state.width.pane.set_width(d.data + d.dx);
                }
                Phase::Up => {
                    state.resizing = false;
                    if d.cancelled() {
                        state.width.pane.set_width(d.data);
                    }
                }
            }
        })
        .on_double_press(move |s: &mut S| {
            let state = access(s);
            state.resizing = false;
            state.width.pane.reset_width();
        })
}
