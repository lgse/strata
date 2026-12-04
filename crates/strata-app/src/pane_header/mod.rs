// SPDX-License-Identifier: MIT

use rune::{Drag, El, Key, KeyEvent, Mods, Phase, PointerEvent, Tx, row, text};
use strata_components::{
    context_menu::{ContextMenu, ContextMenuState, MenuIntent, MenuTarget, menu_chord},
    contract::Point,
    header,
    scroll::WheelHandoff,
};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    Keys, Modifiers,
    bindings::{
        BACKSPACE, CONTEXT_MENU, DOWN, HISTORY_BACK, HISTORY_FORWARD, LEFT, PARENT_FOLDER, RIGHT,
        UP,
    },
};
use strata_kit::icons::IconName;

use crate::{
    App, buttons,
    commands::{self, Action, Holds, On, Situation},
    location::labels::with_keys,
    shell,
    slots::{Frame, Part, Place, Setup},
};

pub(crate) mod actions;
mod empty_trash;
mod history;
mod leftovers;
mod nav;
mod refresh;
mod thumbnail_size;

pub(crate) use nav::{
    column_filter_tab, focus_column_from_listing, focus_from_listing, is_column_control,
};

#[cfg(test)]
mod tests;

/// The header's state: the back history's menu, and a press held on Back.
pub(crate) struct PaneHeader {
    labels: Labels,
    menu: ContextMenuState,
    heading: String,
    /// When a press on Back began, on the poll's clock, while it is held.
    held: Option<f64>,
    /// The held press opened the history: its release does not go back.
    swallow: bool,
    /// Back's box in window points, where the history opens under it.
    back: [f32; 4],
    /// Where keyboard focus returns when the non-modal history menu closes.
    return_focus: Option<String>,
    /// Whether the history menu was opened from the keyboard (controls focus ring on return).
    opened_by_keys: bool,
    thumbnails: thumbnail_size::ThumbnailSize,
    /// One-shot pass-through so a synthetic `Shift+Tab` from `"columns"` leaves before the strip.
    pass_through_tab: bool,
}

/// The header's own words.
struct Labels {
    empty_trash: String,
    leftovers: String,
    truncated: String,
}

/// Inputs for rendering the single-pane header bar in Icons and List views.
pub(crate) struct PaneHeaderSpec<'a> {
    pub(crate) view: &'a str,
    pub(crate) title: &'a str,
    pub(crate) truncated: bool,
    pub(crate) own: Option<El>,
}

struct Button {
    suffix: &'static str,
    icon: IconName,
    message: &'static str,
    keyless: &'static str,
    keys: Keys,
    command: &'static str,
    able: fn(&App) -> bool,
}

/// `list_navigation`'s three, named by each binding's first alternate.
const BUTTONS: [Button; 3] = [
    Button {
        suffix: "back",
        icon: IconName::Back,
        message: "Back (%{keys})",
        keyless: "Back",
        keys: Keys::One(HISTORY_BACK.alternate(0).shown()),
        command: "history-back",
        able: |app| app.browser.can_go_back(),
    },
    Button {
        suffix: "forward",
        icon: IconName::Forward,
        message: "Forward (%{keys})",
        keyless: "Forward",
        keys: Keys::One(HISTORY_FORWARD.alternate(0).shown()),
        command: "history-forward",
        able: |app| app.browser.can_go_forward(),
    },
    Button {
        suffix: "up",
        icon: IconName::Up,
        message: "Parent folder (%{keys})",
        keyless: "Go to the parent folder",
        keys: Keys::One(PARENT_FOLDER.alternate(0).shown()),
        command: "parent-folder",
        able: |app| app.browser.can_go_parent(),
    },
];

pub(crate) fn bar(app: &App, spec: PaneHeaderSpec<'_>) -> El {
    let look = &app.look;
    let view = spec.view;
    let navigation = BUTTONS
        .iter()
        .fold(
            row().gap(look.frame.inset).mr(look.space.xs).items_center(),
            |buttons, button| buttons.child(navigation(app, view, button)),
        )
        .on_drag(|_: &mut App, _: &mut Drag, tx: &mut Tx| tx.live_only())
        .focusable(false)
        .preserve_focus_on_press(true);
    let heading_row = heading_row(app, &spec);
    let mut actions = row()
        .key(format!("{view}-header-actions"))
        .gap(look.frame.inset)
        .items_center()
        .children(actions::pane(app, view));
    if view == crate::icons::VIEW {
        actions = actions.child(thumbnail_size::button(app));
    }
    if view == crate::icons::VIEW || view == crate::list::VIEW {
        actions = actions.children(crate::sort::direction_and_menu(app, view));
    }
    actions = actions.children(spec.own);
    actions = actions
        .children(crate::filter::pane::toggle(app, view))
        .on_drag(|_: &mut App, _: &mut Drag, tx: &mut Tx| tx.live_only())
        .focusable(false)
        .preserve_focus_on_press(true);
    row()
        .key(format!("{view}-header"))
        .w_full()
        .h(look.frame.bar + 2.0 * look.frame.inset)
        .pl(look.space.sm)
        .pr(header::trailing_inset(look))
        .gap(look.space.md)
        .items_center()
        .fill(look.kit.c.bg_deep)
        .border_sides(
            [0.0, 0.0, 1.0, 0.0],
            look.transparency.frosted_border(look.kit.c.border_base),
        )
        .on_drag(crate::pointer::leading_origin_drag)
        .focusable(false)
        .preserve_focus_on_press(true)
        .child(navigation)
        .child(heading_row)
        .child(actions)
}

fn heading_row(app: &App, spec: &PaneHeaderSpec<'_>) -> El {
    let look = &app.look;
    let heading_font = rune::TextStyle {
        weight: 700.0,
        ..look.kit.ty.ui_medium
    };
    let heading = text(spec.title.to_owned())
        .font(heading_font)
        .color(look.kit.c.text_accent)
        .truncate_middle()
        .shrink()
        .min_w(0.0)
        .description(spec.title.to_owned())
        .on_drag(|_: &mut App, _: &mut Drag, tx: &mut Tx| tx.live_only())
        .focusable(false)
        .preserve_focus_on_press(true);
    let mut container = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center()
        .child(heading);
    if spec.truncated {
        let key = format!("{}-truncated", spec.view);
        let hint = header::warning_icon(look, key, &app.pane_header.labels.truncated)
            .on_drag(|_: &mut App, _: &mut Drag, tx: &mut Tx| tx.live_only())
            .focusable(false)
            .preserve_focus_on_press(true);
        container = container.child(hint);
    }
    container
}

fn navigation(app: &App, view: &str, button: &Button) -> El {
    let look = &app.look;
    let name = with_keys(button.message, Some(button.keyless), button.keys);
    let command = button.command;
    let built = header::action(look, button.icon, &name)
        .disabled(!(button.able)(app))
        .on_press_tx(move |app: &mut App, tx: &mut Tx| pressed(app, command, tx))
        .build(&look.accent_icon_kit());
    let key = format!("{view}-{}", button.suffix);
    if button.suffix != "back" {
        return buttons::on_return(key, built);
    }
    let described = with_keys(
        "Right-click, hold, or press %{keys} to list the back history",
        None,
        Keys::One(CONTEXT_MENU.shown()),
    );
    let built = built.description(described);
    if !app.browser.can_go_back() {
        return buttons::on_return(key, built);
    }
    buttons::on_return(key, built)
        .on_layout_tx(|app: &mut App, rect, _: &mut Tx| app.pane_header.back = rect)
        .on_drag(held)
        .on_secondary_press_local(|app: &mut App, _: PointerEvent, tx: &mut Tx| {
            open(app, tx, false);
        })
        .on_key(back_key)
}

fn pressed(app: &mut App, command: &str, tx: &mut Tx) {
    if command == "history-back" && std::mem::take(&mut app.pane_header.swallow) {
        return;
    }
    commands::run(app, command, On::Focus, tx);
}

fn closed(app: &mut App, tx: &mut Tx) {
    app.pane_header.swallow = false;
    if let Some(key) = app.pane_header.return_focus.take() {
        tx.focus(key, app.pane_header.opened_by_keys);
    }
}

/// A press held on Back: its start, until it is let go or dragged past the threshold.
fn held(app: &mut App, drag: &mut Drag, tx: &mut Tx) {
    let header = &mut app.pane_header;
    match drag.phase {
        Phase::Down => {
            header.held = Some(tx.clock());
            header.swallow = false;
            tx.wake_after(std::time::Duration::from_secs_f64(history::HOLD));
        }
        Phase::Move => {
            if drag.dx.hypot(drag.dy) > rune::drag_out::DRAG_THRESHOLD {
                header.held = None;
            }
        }
        Phase::Up => header.held = None,
    }
}

fn back_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let at = Situation::of(app, tx);
    if commands::read(app, event, &at, tx).is(CONTEXT_MENU) {
        if !tx.key_repeat() {
            open(app, tx, true);
        }
        return true;
    }
    menu_chord(event).is_some()
}

/// Opens the back history under Back.
fn open(app: &mut App, tx: &mut Tx, by_keys: bool) {
    let back = app.browser.back_locations();
    if back.is_empty() {
        return;
    }
    let home = glib::home_dir();
    let model = history::model(&app.pane_header.heading, &back, &home);
    let [x, y, _, h] = app.pane_header.back;
    app.pane_header.return_focus = tx.focused().map(str::to_owned);
    app.pane_header.opened_by_keys = by_keys;
    app.pane_header
        .menu
        .open(MenuTarget::Background, Point::new(x, y + h), model);
    tx.focus("pane-history-item-back-0", by_keys);
}

/// A history entry was chosen: the browser goes back to it in one step.
fn chosen(app: &mut App, intent: MenuIntent, tx: &mut Tx) {
    closed(app, tx);
    let MenuIntent::Activate { action, .. } = intent;
    let Some(index) = history::index_of(&action) else {
        return;
    };
    shell::publish(app);
    app.browser.back_to(index + 1);
    shell::settle(app, tx);
}

const DISMISS_MODIFIERS: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);

/// Backspace closes the history menu and vim keys move between its items.
fn history_menu_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let at = Situation::of(app, tx);
    let press = commands::read(app, event, &at, tx);
    if press.is(BACKSPACE.ignoring(DISMISS_MODIFIERS)) {
        if !tx.key_repeat() && app.pane_header.menu.close().is_some() {
            closed(app, tx);
        }
        return true;
    }
    let arrow = if press.is(DOWN.alternates()) {
        Some(Key::Down)
    } else if press.is(UP.alternates()) {
        Some(Key::Up)
    } else {
        None
    };
    if let Some(key) = arrow {
        tx.send_key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        return true;
    }
    press.is(LEFT.alternates()) || press.is(RIGHT.alternates())
}

/// The history's surfaces, in the layer while it is open.
fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let listing = shell::view_focus(app).and_then(|key| frame.cx.window_layout(key));
    let viewports = shell::listing_viewports(app)
        .into_iter()
        .filter_map(|path| Some((path.clone(), frame.cx.window_layout(&path)?)))
        .collect();
    let menu = ContextMenu::new(
        "pane-history",
        |app: &App| &app.pane_header.menu,
        |app: &mut App| &mut app.pane_header.menu,
    )
    .name(tr("Back history"))
    .max_height(history::MAX_HEIGHT)
    .start_aligned(true)
    .wheel_handoff(WheelHandoff::new(listing, viewports))
    .before_keys(history_menu_key)
    .on_intent(chosen)
    .on_dismiss_tx(|app: &mut App, _, tx| closed(app, tx))
    .build(app, &app.look, frame.layer);
    thumbnail_size::build(app, frame);
    Some(menu)
}

impl Part for PaneHeader {
    const PLACE: Place<App> = Place::Overlays(build);

    const COMMANDS: &'static [Action<App>] = &[
        nav::TO_LEFT,
        nav::TO_RIGHT,
        nav::TO_DOWN,
        nav::COLUMNS_TAB_NEXT,
        nav::COLUMNS_TAB_PREV,
    ];

    fn new(_: &Setup<'_>) -> Self {
        Self {
            menu: ContextMenuState::default(),
            labels: Labels {
                empty_trash: tr("Empty Trash"),
                leftovers: tr("Items left by an interrupted operation"),
                truncated: tr(
                    "This directory has more entries than could be loaded; showing a partial listing.",
                ),
            },
            heading: tr("BACK TO"),
            held: None,
            swallow: false,
            back: [0.0; 4],
            return_focus: None,
            opened_by_keys: false,
            thumbnails: thumbnail_size::ThumbnailSize::new(),
            pass_through_tab: false,
        }
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let followed = thumbnail_size::follow(app, tx);
        let Some(since) = app.pane_header.held else {
            return followed;
        };
        let left = history::HOLD - (clock - since);
        if left > 1e-6 {
            tx.wake_after(std::time::Duration::from_secs_f64(left));
            return followed;
        }
        app.pane_header.held = None;
        app.pane_header.swallow = true;
        open(app, tx, false);
        true
    }

    fn keyboard(app: &App) -> Option<Holds> {
        if app.pane_header.menu.is_open() {
            return Some(Holds::Menu);
        }
        app.pane_header
            .thumbnails
            .is_open()
            .then_some(Holds::Popover)
    }
}
