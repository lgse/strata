// SPDX-License-Identifier: MIT

use rune::{Cursor, El, Key, KeyEvent, PointerPress, Side, Tx, col, el, icon, row, text};
use rune_kit::{Keybind, Spinner};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::sidebar as slot;

use super::across::PinSpans;
use super::data::{
    CustomBadge, CustomItem, Device, DeviceUsage, ItemId, LockState, PlaceKind, RowIcon,
    SidebarLabels,
};
use super::drag::{self, Block, Landing, RowDrag};
use super::intent::{DropSite, SidebarIntent, Via};
use super::state::SidebarState;
use super::{ActionFn, Emit, trash_target_key};
use crate::contract::dnd::{Dnd, DropHover};

fn raw_action_icon_size(look: &Look) -> f32 {
    ((look.icon_size.sm + look.icon_size.md) / 2.0).round()
}

/// Square container for a trailing action or heading chevron, capped to `max_height`.
pub(crate) fn action_slot_for(look: &Look, max_height: f32) -> f32 {
    (raw_action_icon_size(look) + look.space.sm)
        .min(max_height)
        .max(1.0)
}

/// Glyph size inside an [`action_slot_for`] box, capped so it never overflows its container.
pub(crate) fn action_icon_size_for(look: &Look, slot_size: f32) -> f32 {
    let max_icon = (slot_size - 2.0).max(1.0).min(slot_size);
    raw_action_icon_size(look).min(max_icon).max(1.0)
}

pub(crate) fn action_slot(look: &Look) -> f32 {
    action_slot_for(look, slot::row_height(look))
}

pub(crate) fn action_icon_size(look: &Look) -> f32 {
    action_icon_size_for(look, action_slot(look))
}

/// Opacity applied to a disabled (pending-release) row's icon and label, matching `rune-kit`
/// controls while keeping the trailing status spinner at full contrast.
const DISABLED_CONTENT_OPACITY: f32 = 0.5;
const USAGE_BAR_HEIGHT: f32 = 3.0;
const USAGE_WARNING_THRESHOLD: f32 = 0.80;
const USAGE_DANGER_THRESHOLD: f32 = 0.95;

fn icon_cutout(look: &Look, selected: bool, lifted: bool) -> rune::Color {
    let c = &look.kit.c;
    let base = if lifted {
        over(c.pressed, slot::card_fill(look))
    } else {
        slot::card_fill(look)
    };
    if selected {
        over(slot::selected_fill(look), base)
    } else {
        base
    }
}

fn icon_slot(look: &Look, icon_el: El, dimmed: bool, error_cutout: Option<rune::Color>) -> El {
    let size = slot::icon_box(look);
    let mut slot = row()
        .key("icon")
        .size(size, size)
        .center()
        .child(icon_el)
        .a11y_hidden();
    if let Some(cutout) = error_cutout {
        let glyph = slot::icon_glyph(look);
        slot = crate::thumbnails::overlay_error_chip(
            look,
            slot,
            ((size - glyph) / 2.0, glyph),
            cutout,
        );
    }
    if dimmed {
        slot.layer_opacity(DISABLED_CONTENT_OPACITY)
    } else {
        slot
    }
}

fn interactive_shell(look: &Look, el: El, selected: bool, interactive: bool) -> El {
    let el = el.w_full().motion(look.kit.motion.control);
    if interactive {
        look.kit.interactive(
            el.hover_group()
                .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
                .focusable(true)
                .focus_selected(selected),
        )
    } else {
        el
    }
}

fn row_shell(look: &Look, leading: El, selected: bool, interactive: bool) -> El {
    let r = row()
        .h(slot::row_height(look))
        .pl(slot::rail_row_padding(look))
        .radius(slot::rail_row_radius(look))
        .center_y()
        .child(leading);
    interactive_shell(look, r, selected, interactive)
}

/// A rail row: the icon alone, where the full row has it, so a step moves no icon.
fn rail_row(look: &Look, icon: El, selected: bool, spec: &Spec<'_>) -> El {
    let error_cutout = spec
        .error
        .then(|| icon_cutout(look, spec.selected, spec.lifted));
    row_shell(
        look,
        icon_slot(look, icon, spec.disabled, error_cutout),
        selected,
        !spec.disabled,
    )
}

struct FullRow<'a> {
    icon: El,
    label: &'a str,
    /// The row is the open location, which dresses its label.
    current: bool,
    /// The row stands for the list in the Tab order.
    selected: bool,
    dimmed: bool,
    error_cutout: Option<rune::Color>,
    trailing: Option<El>,
}

fn full_row_line(look: &Look, spec: FullRow<'_>) -> El {
    let mut font = look.kit.ty.ui_compact;
    let mut color = look.kit.c.text_base;
    if spec.current {
        font.weight = slot::selected_weight(look);
        color = slot::selected_text(look);
    }
    let mut label = text(spec.label)
        .key("label")
        .font(font)
        .color(color)
        .truncate()
        .grow(1.0)
        .shrink()
        .a11y_hidden();
    if spec.dimmed {
        label = label.layer_opacity(DISABLED_CONTENT_OPACITY);
    }
    let mut r = row()
        .w_full()
        .h(slot::row_height(look))
        .center_y()
        .pl(slot::row_padding(look))
        .pr(slot::row_padding(look) + look.space.md)
        .gap(look.space.md)
        .child(icon_slot(look, spec.icon, spec.dimmed, spec.error_cutout))
        .child(label);
    if let Some(t) = spec.trailing {
        r = r.child(t);
    }
    r
}

fn full_row(look: &Look, spec: FullRow<'_>) -> El {
    let selected = spec.selected;
    let interactive = !spec.dimmed;
    let line = full_row_line(look, spec).radius(slot::row_radius(look));
    interactive_shell(look, line, selected, interactive)
}

/// Device rows always use a `col()` container with a keyed `"line"` child so asynchronously
/// attaching or removing the usage bar never changes the outer element kind or shifts the path
/// of focusable inline action buttons.
fn device_full_row(
    look: &Look,
    spec: FullRow<'_>,
    key_prefix: &str,
    usage: Option<DeviceUsage>,
) -> El {
    let selected = spec.selected;
    let interactive = !spec.dimmed;
    let mut stack = col()
        .radius(slot::row_radius(look))
        .child(full_row_line(look, spec).key("line"));
    if let Some(usage) = usage {
        stack = stack.child(device_usage_bar(look, key_prefix, usage));
    }
    interactive_shell(look, stack, selected, interactive)
}

fn usage_fill_color(look: &Look, fraction: f32) -> rune::Color {
    if fraction >= USAGE_DANGER_THRESHOLD {
        look.kit.c.danger.fg
    } else if fraction >= USAGE_WARNING_THRESHOLD {
        look.kit.c.warning.fg
    } else {
        look.kit.c.border_active
    }
}

fn device_usage_bar(look: &Look, key_prefix: &str, usage: DeviceUsage) -> El {
    let fraction = usage.fraction();
    let radius = look.round(USAGE_BAR_HEIGHT / 2.0);
    let left = ((slot::icon_box(look) - slot::icon_glyph(look)) / 2.0).max(0.0);
    let track = row()
        .key(format!("{key_prefix}-usage-bar"))
        .w_full()
        .h(USAGE_BAR_HEIGHT)
        .radius(radius)
        .fill(look.kit.alpha(look.kit.c.text_base, 0.14))
        .clip_rounded(radius)
        .a11y_hidden()
        .child(
            el().key(format!("{key_prefix}-usage-fill"))
                .h_full()
                .w_frac(fraction)
                .radius(radius)
                .fill(usage_fill_color(look, fraction)),
        );
    row()
        .key(format!("{key_prefix}-usage"))
        .w_full()
        .pl(slot::row_padding(look) + left)
        .pr(slot::row_padding(look) + look.space.md)
        .pb(look.space.xs)
        .a11y_hidden()
        .child(track)
}

/// The busy spinner shown while a device release is running (trailing in full mode, or in
/// place of the drive icon in collapsed rail mode).
fn busy_slot(look: &Look, box_size: f32, spinner_size: f32, label: &str) -> El {
    let slot = row()
        .key("status")
        .role("progressbar")
        .size(box_size, box_size)
        .center()
        // The wrapper carries the localized progress label; hide the inner spinner's
        // default "Loading" label so assistive tech never reads duplicates.
        .child(
            Spinner::new()
                .size(spinner_size)
                .color(look.kit.c.icon_accent)
                .build(&look.kit)
                .a11y_hidden(),
        );
    if label.is_empty() {
        slot
    } else {
        slot.label(label)
    }
}

/// What every row builder shares.
pub(crate) struct Ctx<'a, S> {
    pub key: &'a str,
    pub look: &'a Look,
    pub state: &'a SidebarState,
    pub access: fn(&mut S) -> &mut SidebarState,
    pub emit: Emit<S>,
    pub dnd: &'a Dnd<S>,
    pub content: &'static [&'static str],
    pub action: Option<&'a ActionFn<S>>,
    pub action_row: Option<&'a ItemId>,
    pub reorder: bool,
    pub rail: bool,
    pub bar_shown: bool,
    pub new_tabs: bool,
    pub tenxer: bool,
    pub labels: SidebarLabels<'a>,
    pub spans: std::rc::Rc<PinSpans>,
}

impl<S> Ctx<'_, S> {
    /// Which row represents the `focus_group` in Rune's `tab_order()`: normally `data.current`,
    /// or the owning device row while one of its `tab_index(-1)` inline actions holds focus so
    /// `Tab` out of the last action button always leaves the sidebar.
    pub(crate) fn focus_selected(&self, item: &ItemId, selected: bool) -> bool {
        match self.action_row {
            Some(active) => active == item,
            None => selected,
        }
    }
}

/// What one row shows and does.
pub(crate) struct Spec<'a> {
    pub item: ItemId,
    pub label: &'a str,
    pub selected: bool,
    pub disabled: bool,
    pub accepts_drops: bool,
    /// A middle click opens a new tab.
    pub new_tab: bool,
    pub keycap: Option<&'a str>,
    /// The row's accessible description, if the host gave one.
    pub description: Option<&'a str>,
    /// The row's place in its reorderable list: index and count.
    pub reorder: Option<(usize, usize)>,
    /// The row is lifted by its reorder drag.
    pub lifted: bool,
    /// The row's primary icon wears a corner danger error chip.
    pub error: bool,
}

pub(crate) fn over(top: rune::Color, bottom: rune::Color) -> rune::Color {
    use rune::theme::{blends_srgb, srgb_decode, srgb_encode};
    let a = top.a + bottom.a * (1.0 - top.a);
    if a <= 0.0 {
        return rune::Color::TRANSPARENT;
    }
    type Channel = fn(f32) -> f32;
    let (enc, dec): (Channel, Channel) = if blends_srgb() {
        (srgb_encode, srgb_decode)
    } else {
        (|c| c, |c| c)
    };
    let mix = |t: f32, b: f32| dec((enc(t) * top.a + enc(b) * bottom.a * (1.0 - top.a)) / a);
    rune::Color {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a,
    }
}

pub(crate) fn row_icon(look: &Look, i: &RowIcon, tint: Option<rune::Color>, selected: bool) -> El {
    let badge_fill = tint.unwrap_or(look.kit.c.icon_accent);
    let size = slot::icon_glyph(look);
    let glyph_color = || {
        tint.unwrap_or_else(|| {
            if selected {
                slot::selected_icon(look)
            } else {
                look.kit.c.icon_accent
            }
        })
    };
    match i {
        RowIcon::Catalog(name) => crate::thumbnails::folder_badge(
            look,
            crate::contract::EntryGlyph::Icon(name),
            size,
            badge_fill,
        ),
        RowIcon::Emoji(emoji) => crate::thumbnails::folder_badge(
            look,
            crate::contract::EntryGlyph::Emoji(emoji),
            size,
            badge_fill,
        ),
        RowIcon::Name(n) => icon(look.icon(*n), size).color(glyph_color()),
        RowIcon::Named(name) => {
            let glyph = crate::luau_view::style::resolve_named_icon(name, look)
                .unwrap_or_else(|| look.icon(IconName::Network));
            icon(glyph, size).color(glyph_color())
        }
    }
}

pub(crate) fn trash_icon(
    key: &str,
    look: &Look,
    full: bool,
    selected: bool,
    hook: Option<Box<dyn FnOnce(El) -> El + '_>>,
) -> El {
    let name = if full {
        IconName::TrashFull
    } else {
        IconName::Trash
    };
    let glyph = row_icon(look, &RowIcon::Name(name), None, selected);
    let size = slot::icon_box(look);
    let target = row()
        .key(trash_target_key(key))
        .size(size, size)
        .center()
        .child(glyph);
    match hook {
        Some(f) => f(target),
        None => target,
    }
}

struct RowHandlers {
    item: ItemId,
    new_tab: bool,
    first_action: Option<String>,
}

fn activate<S: 'static>(ctx: &Ctx<'_, S>, el: El, handlers: RowHandlers) -> El {
    let access = ctx.access;
    let press_emit = ctx.emit.clone();
    let menu_emit = ctx.emit.clone();
    let press_item = handlers.item.clone();
    let menu_item = handlers.item.clone();
    let laid_out = handlers.item.clone();
    let el = el
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            access(s).boxes.insert(laid_out.clone(), rect);
            tx.live_only();
        })
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let cancelled = access(s).cancelled_press.take();
            if !tx.by_keys() && cancelled.as_ref() == Some(&press_item) {
                return;
            }
            let via = if tx.by_keys() {
                Via::Keyboard
            } else {
                Via::Pointer
            };
            press_emit(
                s,
                SidebarIntent::Open {
                    item: press_item.clone(),
                    via,
                },
                tx,
            );
        })
        .on_secondary_press(move |s: &mut S, point: PointerPress, tx: &mut Tx| {
            menu_emit(
                s,
                SidebarIntent::ContextMenu {
                    item: Some(menu_item.clone()),
                    point,
                },
                tx,
            );
        });
    optional_row_handlers(ctx, el, handlers)
}

fn optional_row_handlers<S: 'static>(ctx: &Ctx<'_, S>, mut el: El, handlers: RowHandlers) -> El {
    if handlers.new_tab {
        let middle_emit = ctx.emit.clone();
        let middle_item = handlers.item.clone();
        el = el.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            middle_emit(
                s,
                SidebarIntent::OpenInNewTab {
                    item: middle_item.clone(),
                },
                tx,
            );
        });
    }
    if ctx.tenxer || handlers.first_action.is_some() {
        let key_emit = ctx.emit.clone();
        let tenxer = ctx.tenxer;
        let row_key = handlers.item.key(ctx.key);
        let first_action = handlers.first_action;
        let item = handlers.item;
        el = el.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if tx.focused() != Some(row_key.as_str()) {
                return false;
            }
            if let Some(target) = &first_action
                && plain_tab(ev)
            {
                focus_row(tx, target);
                return true;
            }
            if !tenxer {
                return false;
            }
            let open = |s: &mut S, tx: &mut Tx| {
                key_emit(
                    s,
                    SidebarIntent::Open {
                        item: item.clone(),
                        via: Via::Keyboard,
                    },
                    tx,
                );
                true
            };
            tenxer_key(s, ev, tx, &key_emit, open)
        });
    }
    el
}

fn plain_tab(ev: &KeyEvent) -> bool {
    ev.key == Key::Tab
        && !ev.mods.shift
        && !ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.cmd
        && !ev.mods.logo
}

pub(crate) fn tenxer_key<S: 'static>(
    s: &mut S,
    ev: &KeyEvent,
    tx: &mut Tx,
    emit: &Emit<S>,
    activate: impl FnOnce(&mut S, &mut Tx) -> bool,
) -> bool {
    let step = |tx: &mut Tx, key| {
        tx.send_key(KeyEvent { key, mods: ev.mods });
        true
    };
    match &ev.key {
        Key::Text(t) if t == "j" => step(tx, Key::Down),
        Key::Text(t) if t == "k" => step(tx, Key::Up),
        Key::Text(t) if t == "l" => activate(s, tx),
        Key::Text(t) if t == "h" => {
            emit(s, SidebarIntent::LeaveToFiles, tx);
            true
        }
        Key::Left | Key::Backspace => {
            emit(s, SidebarIntent::LeaveToFiles, tx);
            true
        }
        _ => false,
    }
}

fn named(el: El, spec: &Spec<'_>) -> El {
    let el = el.role("button").label(spec.label);
    match spec.description {
        Some(description) if !description.is_empty() => el.description(description),
        _ => el,
    }
}

fn dress<S>(ctx: &Ctx<'_, S>, el: El, spec: &Spec<'_>) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let dragging = ctx.state.dragging();
    let hovered = matches!(
        ctx.state.drop_over(),
        Some((DropSite::Item(i), DropHover::Accepting)) if *i == spec.item
    );
    let mut el = named(el.key(spec.item.key(ctx.key)), spec);
    if spec.selected && spec.lifted {
        let lift = over(c.pressed, slot::card_fill(look));
        el = el.fill(over(slot::selected_fill(look), lift));
    } else if spec.selected {
        el = el.fill(slot::selected_fill(look));
    } else if hovered && !spec.lifted {
        el = el.fill(slot::hover_fill(look));
    }
    if hovered {
        el = el.border(1.0, c.border_focus);
    }
    if !spec.disabled {
        el = el.hover(if dragging {
            rune::Color::TRANSPARENT
        } else {
            slot::hover_fill(look)
        });
    }
    if dragging {
        // No focus ring while a drag is over the sidebar.
        el = el.focus_ring(0.0, 0.0, rune::Color::TRANSPARENT);
    }
    let (hover, rail) = help_detail(spec);
    if ctx.rail {
        let help = match rail {
            Some(desc) if desc != spec.label => format!("{} — {desc}", spec.label),
            _ => spec.label.to_owned(),
        };
        el = el
            .help(crate::tooltip::wrappable(&help).into_owned())
            .help_side(Side::Right);
        if spec.description.is_none_or(str::is_empty) {
            el = el.description("");
        }
    } else if let Some(path) = hover {
        el = el
            .help(crate::tooltip::wrappable(path).into_owned())
            .help_side(Side::Right);
    }
    el
}

/// What a row's help adds to its name: hovered in the full sidebar, and on the rail. A pin or a
/// device gives where it is. A plugin's row gives the plugin's words only when it is off, where
/// they say why.
fn help_detail<'a>(spec: &Spec<'a>) -> (Option<&'a str>, Option<&'a str>) {
    let described = spec.description.filter(|desc| !desc.is_empty());
    match spec.item {
        ItemId::Place(_) => (None, None),
        ItemId::Pin(_) | ItemId::Device(_) => (described.filter(|_| !spec.disabled), described),
        ItemId::Custom { .. } => (None, described.filter(|_| spec.disabled)),
    }
}

/// How a row drags to reorder.
pub(crate) struct Reordering<'a> {
    pub state: &'a RowDrag,
    pub block: Block,
    pub intent: std::rc::Rc<dyn Fn(usize, Landing) -> SidebarIntent>,
    /// Points the row is drawn lower by, on top of its own drag.
    pub nudge: f32,
}

/// A built-in place or a pin. Both widths drag to reorder ([`super::drag`]).
pub(crate) fn folder_row<S: 'static>(
    ctx: &Ctx<'_, S>,
    spec: Spec<'_>,
    icon: El,
    reorder: Option<Reordering<'_>>,
) -> El {
    let look = ctx.look;
    let focus_selected = ctx.focus_selected(&spec.item, spec.selected);
    let built = if ctx.rail {
        rail_row(look, icon, focus_selected, &spec)
    } else {
        let trailing = match (spec.keycap, ctx.state.keycaps) {
            (Some(cap), true) => Some(
                Keybind::new(&[cap])
                    .keep_case()
                    .build(&look.kit)
                    .a11y_hidden(),
            ),
            _ => None,
        };
        let error_cutout = spec
            .error
            .then(|| icon_cutout(look, spec.selected, spec.lifted));
        full_row(
            look,
            FullRow {
                icon,
                label: spec.label,
                current: spec.selected,
                selected: focus_selected,
                dimmed: false,
                error_cutout,
                trailing,
            },
        )
    };
    let built = match (spec.reorder, reorder) {
        (Some((index, count)), Some(reorder)) => drag::attach(
            built,
            drag::AttachSpec {
                look,
                state: reorder.state,
                block: reorder.block,
                access: ctx.access,
                emit: ctx.emit.clone(),
                item: spec.item.clone(),
                index,
                count,
                intent: reorder.intent,
                spans: ctx.spans.clone(),
                nudge: reorder.nudge,
            },
        ),
        _ => built,
    };
    let el = activate(
        ctx,
        built,
        RowHandlers {
            item: spec.item.clone(),
            new_tab: spec.new_tab,
            first_action: None,
        },
    );
    let el = dress(ctx, el, &spec);
    let el = match spec.reorder {
        Some((index, count)) => el.position_in_set(index + 1, count),
        None => el,
    };
    attach(ctx, el, &spec)
}

fn attach<S: 'static>(ctx: &Ctx<'_, S>, el: El, spec: &Spec<'_>) -> El {
    if spec.accepts_drops {
        let zone = super::drops::row(ctx.access, &ctx.emit, ctx.action, spec.item.clone())
            .takes_content(ctx.content);
        ctx.dnd.drop_zone_keyed(el, spec.item.key(ctx.key), zone)
    } else {
        el
    }
}

/// Row-level keyboard navigation targets for a device row's inline action buttons.
#[derive(Clone)]
pub(crate) struct RowNav {
    pub prev: Option<String>,
    pub next: Option<String>,
    pub first: String,
    pub last: String,
}

struct ActionButton<'a> {
    key: String,
    glyph: IconName,
    label: &'a str,
    intent: SidebarIntent,
    prev_tab: String,
    next_tab: Option<String>,
}

struct ActionKey<S> {
    nav: RowNav,
    prev_tab: String,
    next_tab: Option<String>,
    tenxer: bool,
    emit: Emit<S>,
    intent: SidebarIntent,
}

fn focus_row(tx: &mut Tx, key: &str) {
    tx.focus(key, true);
    tx.scroll_into_view(key);
}

fn tenxer_action_key<S: 'static>(
    s: &mut S,
    ev: &KeyEvent,
    tx: &mut Tx,
    spec: &ActionKey<S>,
) -> bool {
    match &ev.key {
        Key::Text(t) if t == "j" => {
            if let Some(next) = &spec.nav.next {
                focus_row(tx, next);
            }
            true
        }
        Key::Text(t) if t == "k" => {
            if let Some(prev) = &spec.nav.prev {
                focus_row(tx, prev);
            }
            true
        }
        Key::Text(t) if t == "l" => {
            if !tx.key_repeat() {
                (spec.emit)(s, spec.intent.clone(), tx);
            }
            true
        }
        Key::Text(t) if t == "h" => {
            (spec.emit)(s, SidebarIntent::LeaveToFiles, tx);
            true
        }
        Key::Left | Key::Backspace => {
            (spec.emit)(s, SidebarIntent::LeaveToFiles, tx);
            true
        }
        _ => false,
    }
}

fn device_action_key<S: 'static>(
    s: &mut S,
    ev: &KeyEvent,
    tx: &mut Tx,
    spec: &ActionKey<S>,
) -> bool {
    if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || ev.mods.logo {
        return false;
    }
    if ev.key == Key::Tab {
        if ev.mods.shift {
            focus_row(tx, &spec.prev_tab);
            return true;
        }
        if let Some(next) = &spec.next_tab {
            focus_row(tx, next);
            return true;
        }
        return false;
    }
    if ev.mods.shift {
        return false;
    }
    match &ev.key {
        Key::Up => {
            if let Some(prev) = &spec.nav.prev {
                focus_row(tx, prev);
            }
            true
        }
        Key::Down => {
            if let Some(next) = &spec.nav.next {
                focus_row(tx, next);
            }
            true
        }
        Key::Home => {
            focus_row(tx, &spec.nav.first);
            true
        }
        Key::End => {
            focus_row(tx, &spec.nav.last);
            true
        }
        _ if spec.tenxer => tenxer_action_key(s, ev, tx, spec),
        _ => false,
    }
}

fn first_device_action_key<S>(ctx: &Ctx<'_, S>, d: &Device, item: &ItemId) -> Option<String> {
    if ctx.rail || d.pending {
        return None;
    }
    let base = item.key(ctx.key);
    if d.lock.is_some() {
        Some(format!("{base}-lock"))
    } else if d.release.is_some() {
        Some(format!("{base}-eject"))
    } else {
        None
    }
}

fn pending_device_el<S>(ctx: &Ctx<'_, S>, d: &Device, selected: bool, focus_selected: bool) -> El {
    let look = ctx.look;
    if ctx.rail {
        let size = slot::icon_box(look);
        let spinner = busy_slot(look, size, size, ctx.labels.device.releasing);
        return row_shell(look, spinner, focus_selected, false);
    }
    let icon = row_icon(look, &RowIcon::Name(d.icon), None, selected);
    let trailing = Some(busy_slot(
        look,
        action_slot(look),
        action_icon_size(look),
        ctx.labels.device.releasing,
    ));
    full_row(
        look,
        FullRow {
            icon,
            label: d.label.as_str(),
            current: selected,
            selected: focus_selected,
            dimmed: true,
            error_cutout: None,
            trailing,
        },
    )
}

pub(crate) fn device_row<S: 'static>(
    ctx: &Ctx<'_, S>,
    d: &Device,
    selected: bool,
    nav: &RowNav,
) -> El {
    let look = ctx.look;
    let item = d.item();
    let spec = Spec {
        item: item.clone(),
        label: &d.label,
        selected,
        disabled: d.pending,
        accepts_drops: d.accepts_drops && d.mounted && !d.pending,
        new_tab: ctx.new_tabs && d.mounted,
        keycap: None,
        description: Some(if d.pending {
            ctx.labels.device.releasing
        } else {
            &d.description
        }),
        reorder: None,
        lifted: false,
        error: false,
    };
    let focus_selected = ctx.focus_selected(&item, selected);
    if d.pending {
        let el = pending_device_el(ctx, d, selected, focus_selected);
        return dress(ctx, el, &spec).disabled(true);
    }
    let icon = row_icon(look, &RowIcon::Name(d.icon), None, selected);
    let el = if ctx.rail {
        rail_row(look, icon, focus_selected, &spec)
    } else {
        let trailing =
            (d.lock.is_some() || d.release.is_some()).then(|| device_actions(ctx, d, nav));
        let row_spec = FullRow {
            icon,
            label: d.label.as_str(),
            current: selected,
            selected: focus_selected,
            dimmed: false,
            error_cutout: None,
            trailing,
        };
        device_full_row(
            look,
            row_spec,
            &item.key(ctx.key),
            d.usage.filter(|_| d.mounted),
        )
    };
    let first_action = first_device_action_key(ctx, d, &item);
    let el = activate(
        ctx,
        el,
        RowHandlers {
            item,
            new_tab: spec.new_tab,
            first_action,
        },
    );
    let el = dress(ctx, el, &spec);
    attach(ctx, el, &spec)
}

fn device_action_button<S: 'static>(ctx: &Ctx<'_, S>, nav: &RowNav, spec: ActionButton<'_>) -> El {
    let look = ctx.look;
    let slot_size = action_slot(look);
    let icon_size = action_icon_size(look);
    let press_emit = ctx.emit.clone();
    let press_intent = spec.intent.clone();
    let action_key = ActionKey {
        nav: nav.clone(),
        prev_tab: spec.prev_tab,
        next_tab: spec.next_tab,
        tenxer: ctx.tenxer,
        emit: ctx.emit.clone(),
        intent: spec.intent,
    };
    let glyph = icon(look.icon(spec.glyph), icon_size)
        .key("icon")
        .color(look.kit.c.icon_accent)
        .group_opacity(0.75, 1.0)
        .opacity_motion(rune::Anim::INSTANT)
        .a11y_hidden();
    let btn = row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .help(spec.label)
        .size(slot_size, slot_size)
        .center()
        .radius(look.kit.radius.sm)
        .cursor(Cursor::Pointer)
        .hover_group()
        .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .focusable(true)
        .tab_index(-1)
        .keyboard_focus_only()
        .preserve_focus_on_press(true)
        .press_on_return()
        .on_press(move |s: &mut S, tx: &mut Tx| press_emit(s, press_intent.clone(), tx))
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            device_action_key(s, ev, tx, &action_key)
        })
        .child(glyph);
    if ctx.state.dragging() {
        btn.focus_ring(0.0, 0.0, rune::Color::TRANSPARENT)
    } else {
        btn.focus_ring(2.0, -2.0, look.kit.c.border_focus)
    }
}

fn device_actions<S: 'static>(ctx: &Ctx<'_, S>, d: &Device, nav: &RowNav) -> El {
    let look = ctx.look;
    let mut actions = row().gap(look.space.xxs).center_y();
    let base = d.item().key(ctx.key);
    let words = ctx.labels.device;
    let eject_key = d.release.map(|_| format!("{base}-eject"));
    let mut prev_tab = base.clone();
    if let Some(lock) = d.lock {
        let key = format!("{base}-lock");
        let (glyph, label, intent) = match lock {
            LockState::Locked => (
                IconName::Lock,
                words.unlock,
                SidebarIntent::Unlock(d.id.clone()),
            ),
            LockState::Unlocked => (
                IconName::Unlock,
                words.lock,
                SidebarIntent::Lock(d.id.clone()),
            ),
        };
        actions = actions.child(device_action_button(
            ctx,
            nav,
            ActionButton {
                key: key.clone(),
                glyph,
                label,
                intent,
                prev_tab: base,
                next_tab: eject_key.clone(),
            },
        ));
        prev_tab = key;
    }
    if let (Some(release), Some(key)) = (d.release, eject_key) {
        actions = actions.child(device_action_button(
            ctx,
            nav,
            ActionButton {
                key,
                glyph: IconName::Eject,
                label: words.release(release),
                intent: SidebarIntent::Eject(d.id.clone()),
                prev_tab,
                next_tab: None,
            },
        ));
    }
    let access = ctx.access;
    let item = d.item();
    actions.on_focus_within_change(move |s: &mut S, within, _| {
        let state = access(s);
        if within {
            state.action_row = Some(item.clone());
        } else if state.action_row.as_ref() == Some(&item) {
            state.action_row = None;
        }
    })
}

/// Whether a place is the Trash, and full.
pub(crate) fn trash_full(kind: PlaceKind) -> Option<bool> {
    match kind {
        PlaceKind::Trash { full } => Some(full),
        _ => None,
    }
}

fn activate_disabled<S: 'static>(ctx: &Ctx<'_, S>, el: El, item: ItemId) -> El {
    let access = ctx.access;
    let laid_out = item.clone();
    let mut el = el.on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
        access(s).boxes.insert(laid_out.clone(), rect);
        tx.live_only();
    });
    if ctx.tenxer {
        let key_emit = ctx.emit.clone();
        let row_key = item.key(ctx.key);
        el = el.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if tx.focused() != Some(row_key.as_str()) {
                return false;
            }
            tenxer_key(s, ev, tx, &key_emit, |_, _| true)
        });
    }
    el
}

/// Rune sends no secondary press, from the pointer or the Menu key, to an `aria_disabled`
/// element, so a disabled row's menu opens from an enabled element around it.
fn disabled_row_menu<S: 'static>(ctx: &Ctx<'_, S>, row: El, item: ItemId) -> El {
    let emit = ctx.emit.clone();
    col().w_full().child(row).on_secondary_press(
        move |s: &mut S, point: PointerPress, tx: &mut Tx| {
            emit(
                s,
                SidebarIntent::ContextMenu {
                    item: Some(item.clone()),
                    point,
                },
                tx,
            );
        },
    )
}

fn custom_badge(look: &Look, badge: &CustomBadge) -> Option<El> {
    let label = badge.text.as_deref().filter(|s| !s.is_empty());
    if !badge.dot && label.is_none() {
        return None;
    }
    let mut r = row()
        .key("badge")
        .center_y()
        .gap(look.space.xs)
        .a11y_hidden();
    if let Some(txt) = label {
        r = r.child(
            text(txt)
                .key("badge-text")
                .font(look.kit.ty.small)
                .color(look.kit.c.text_muted),
        );
    }
    if badge.dot {
        r = r.child(
            el().key("badge-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(badge.color),
        );
    }
    Some(r)
}

pub(crate) fn custom_row<S: 'static>(
    ctx: &Ctx<'_, S>,
    section_id: &str,
    entry: &CustomItem,
    selected: bool,
) -> El {
    let look = ctx.look;
    let item = entry.item(section_id);
    let spec = Spec {
        item: item.clone(),
        label: &entry.label,
        selected,
        disabled: entry.disabled,
        accepts_drops: false,
        new_tab: ctx.new_tabs && !entry.disabled,
        keycap: None,
        description: entry.description.as_deref(),
        reorder: None,
        lifted: false,
        error: false,
    };
    let focus_selected = ctx.focus_selected(&item, selected);
    let icon = row_icon(look, &entry.icon, entry.tint, selected);
    let el = if ctx.rail {
        rail_row(look, icon, focus_selected, &spec)
    } else {
        let trailing = entry.badge.as_ref().and_then(|b| custom_badge(look, b));
        full_row(
            look,
            FullRow {
                icon,
                label: &entry.label,
                current: selected,
                selected: focus_selected,
                dimmed: entry.disabled,
                error_cutout: None,
                trailing,
            },
        )
    };
    if entry.disabled {
        // Keep disabled custom rows focusable via `aria_disabled(true)` so keyboard users
        // can inspect and open context menus on them without clickable press highlights.
        let el = el
            .focusable(true)
            .focus_selected(focus_selected)
            .aria_disabled(true);
        let row = dress(ctx, activate_disabled(ctx, el, item.clone()), &spec);
        return disabled_row_menu(ctx, row, item);
    }
    let el = activate(
        ctx,
        el,
        RowHandlers {
            item,
            new_tab: spec.new_tab,
            first_action: None,
        },
    );
    dress(ctx, el, &spec)
}
