// SPDX-License-Identifier: MIT

//! The shelf drawer: a panel at the window's trailing edge listing staged items.
//!
//! The host owns what is staged and what leaving the shelf means. This panel lists the rows it
//! is given, keeps their selection, takes drops, and reports what the user asked for as a
//! [`ShelfIntent`].

mod state;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use rune::{El, KeyEvent, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use strata_kit::{icons::IconName, look::Look};

use crate::collection::element::{
    Activation, Collection, ContentSlot, Describe, Intent, RowCx, viewport_path,
};
use crate::contract::{
    Direction, Dnd, DropAction, DropHover, DropOffer, DropZone, Dropped, EntryId, EntrySource,
    Point,
};
use crate::preview_drawer::{HeaderAction, header_action_button};
use crate::scroll::BarLook;
use crate::viewers::archive::controllers;

pub use state::{ShelfRow, ShelfState};

/// The panel's key: the focus scope the host reads to know the shelf has the keyboard.
pub const PANEL_KEY: &str = "shelf";

/// The list's key, where the host sends the keyboard.
pub const LIST_KEY: &str = "shelf-list";

/// The panel's width.
pub const WIDTH: f32 = 320.0;

/// What the user asked of the shelf. The host applies Strata's policy to each.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ShelfIntent {
    /// Hide the panel; what is staged stays.
    Close,
    /// Take every item out.
    Empty,
    /// Take these rows out.
    TakeOut(Vec<EntryId>),
    /// Copy every item into the folder shown.
    CopyHere,
    /// Move every item there.
    MoveHere,
    /// Show the item where it is.
    Reveal(EntryId),
    /// Start dragging these rows from here, in window points.
    BeginDrag(Vec<EntryId>, Point),
    /// Left at the list's leading edge: the keyboard goes back to the files.
    Leave,
    /// Something was dropped on the panel.
    Dropped(Box<Dropped>),
}

/// The panel's text, which the host localizes.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ShelfLabels {
    /// The panel's title and accessible name.
    pub title: String,
    /// What is staged ("4 items · 6.3 MB"); empty hides it.
    pub summary: String,
    /// Shown instead of the list while nothing is staged.
    pub hint: String,
    /// Under the list: where the buttons put the items.
    pub status: String,
    pub copy_here: String,
    pub move_here: String,
    /// Takes the selected rows out.
    pub take_out: String,
    pub empty: String,
    pub close: String,
    /// The list's accessible name.
    pub list: String,
}

impl Default for ShelfLabels {
    fn default() -> Self {
        ShelfLabels {
            title: "Shelf".into(),
            summary: String::new(),
            hint: "Drop files here".into(),
            status: String::new(),
            copy_here: "Copy here".into(),
            move_here: "Move here".into(),
            take_out: "Take off the shelf".into(),
            empty: "Empty the shelf".into(),
            close: "Close the shelf".into(),
            list: "Shelf items".into(),
        }
    }
}

type GetFn<S> = fn(&S) -> &ShelfState;
type GetMutFn<S> = fn(&mut S) -> &mut ShelfState;
type IntentFn<S> = Rc<dyn Fn(&mut S, ShelfIntent, &mut Tx)>;
type BeforeKeysFn<S> = Rc<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;
type DragPhaseFn<S> = Rc<dyn Fn(&mut S, &rune::Drag, &str, &mut Tx) -> bool>;
type DropActionFn<S> = Rc<dyn Fn(&S, &DropOffer, rune::Mods) -> Option<DropAction>>;

/// The shelf panel: `ShelfDrawer::new(get, get_mut, look) … .build(s)`. It fills its height.
pub struct ShelfDrawer<S> {
    get: GetFn<S>,
    get_mut: GetMutFn<S>,
    look: fn(&S) -> &Look,
    labels: Rc<ShelfLabels>,
    letters: bool,
    can_copy: bool,
    can_move: bool,
    pending: bool,
    dnd: Option<Dnd<S>>,
    drop_action: Option<DropActionFn<S>>,
    intent: Option<IntentFn<S>>,
    before_keys: Option<BeforeKeysFn<S>>,
    drag_phase: Option<DragPhaseFn<S>>,
}

impl<S: 'static> ShelfDrawer<S> {
    pub fn new(get: GetFn<S>, get_mut: GetMutFn<S>, look: fn(&S) -> &Look) -> Self {
        ShelfDrawer {
            get,
            get_mut,
            look,
            labels: Rc::new(ShelfLabels::default()),
            letters: false,
            can_copy: false,
            can_move: false,
            pending: false,
            dnd: None,
            drop_action: None,
            intent: None,
            before_keys: None,
            drag_phase: None,
        }
    }

    pub fn labels(mut self, labels: ShelfLabels) -> Self {
        self.labels = Rc::new(labels);
        self
    }

    /// Whether `h j k l` act as the arrows: Strata's Type to search off.
    pub fn letters(mut self, on: bool) -> Self {
        self.letters = on;
        self
    }

    pub fn pending(mut self, pending: bool) -> Self {
        self.pending = pending;
        self
    }

    /// Whether Copy here and Move here have somewhere to go and something to take.
    pub fn transfers(mut self, copy: bool, moving: bool) -> Self {
        self.can_copy = copy;
        self.can_move = moving;
        self
    }

    /// Takes drops through `dnd`; `action` says which drags the panel accepts.
    pub fn drops(
        mut self,
        dnd: Dnd<S>,
        action: impl Fn(&S, &DropOffer, rune::Mods) -> Option<DropAction> + 'static,
    ) -> Self {
        self.dnd = Some(dnd);
        self.drop_action = Some(Rc::new(action));
        self
    }

    pub fn on_intent(mut self, f: impl Fn(&mut S, ShelfIntent, &mut Tx) + 'static) -> Self {
        self.intent = Some(Rc::new(f));
        self
    }

    /// Runs before the list's own keyboard controller; returning `true` consumes the key.
    pub fn before_keys(mut self, f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static) -> Self {
        self.before_keys = Some(Rc::new(f));
        self
    }

    /// Hears the rows' drag gestures, so a host can start a system drag from them.
    pub fn on_drag_phase(
        mut self,
        f: impl Fn(&mut S, &rune::Drag, &str, &mut Tx) -> bool + 'static,
    ) -> Self {
        self.drag_phase = Some(Rc::new(f));
        self
    }

    fn emitter(&self) -> impl Fn(&mut S, ShelfIntent, &mut Tx) + Clone + 'static {
        let intent = self.intent.clone();
        move |s: &mut S, what: ShelfIntent, tx: &mut Tx| {
            if let Some(f) = &intent {
                f(s, what, tx);
            }
        }
    }

    fn collection(&self) -> Collection<S> {
        let (get, get_mut, look) = (self.get, self.get_mut, self.look);
        let emit = self.emitter();
        let mut coll = Collection::new(
            LIST_KEY,
            move |s: &S| {
                let b = get(s);
                (b.source() as &dyn EntrySource, &b.coll)
            },
            move |s: &mut S| {
                let b = get_mut(s);
                let (source, coll) = b.parts_mut();
                (source as &dyn EntrySource, coll)
            },
            look,
            move |s: &S| get(s).version(),
        )
        .read_only()
        .row_height(|_, look: &Look| look.frame.control * 2.0)
        .settings(controllers::key_settings(self.letters))
        .settings(controllers::LeftPasses(false))
        .describe(Describe::new(
            move |s: &S, _: &RowCx<'_>| get(s).version(),
            move |s: &S, rcx: &RowCx<'_>| get(s).described(rcx.index),
        ))
        .content(ContentSlot::new(
            move |s: &S, _: &RowCx<'_>| get(s).version(),
            move |s: &S, rcx: &RowCx<'_>, icon_el, label| {
                let (origin, detail) = get(s).row_text(rcx.index);
                row_content(rcx.look, icon_el, label, origin, detail)
            },
        ))
        .on_intent(move |s: &mut S, intent, tx| {
            if let Some(what) = heard(intent) {
                emit(s, what, tx);
            }
        })
        .name(self.labels.list.clone());
        if let Some(phase) = &self.drag_phase {
            let phase = phase.clone();
            coll = coll.on_drag_phase(move |s: &mut S, d, key, tx| phase(s, d, key, tx));
        }
        if let Some(before) = &self.before_keys {
            let before = before.clone();
            coll = coll.before_keys(move |s: &mut S, e, tx| before(s, e, tx));
        }
        coll
    }

    pub fn tick(self, s: &mut S, tx: &mut Tx) -> bool {
        self.collection().tick(s, tx)
    }

    pub fn build(self, s: &S) -> El {
        let b = (self.get)(s);
        let look = (self.look)(s);
        let k = &look.kit;
        let hovered = b.drop_hovered();
        let body = if b.is_empty() {
            hint(&self.labels.hint, look)
        } else {
            let (bar, feed, edge_bar) = (b.bar().clone(), b.feed().clone(), b.bar().clone());
            let target = viewport_path(LIST_KEY);
            let look_of = self.look;
            let list = self
                .collection()
                .on_scroll(move |p| {
                    feed.set(p);
                    bar.follow(p);
                })
                .edge(move |s: &S| {
                    Some(edge_bar.build::<S>("shelf-bar", &target, BarLook::app(look_of(s))))
                })
                .build(s);
            b.bar().area(list)
        };
        let line = if hovered {
            k.c.border_focus
        } else {
            k.c.border_base
        };
        let mut panel = col()
            .key(PANEL_KEY)
            .role("region")
            .label(self.labels.title.clone())
            .w(WIDTH)
            .h_full()
            .min_h(0.0)
            .fill(k.c.bg_base)
            .border_sides([0.0, 0.0, 0.0, 1.0], line)
            .child(self.header(b, look))
            .child(col().w_full().grow(1.0).min_h(0.0).child(body))
            .child(self.footer(b, look));
        if hovered {
            panel = panel.child(
                el().key("shelf-drop-tint")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(k.alpha(k.c.bg_accent, 0.08))
                    .a11y_hidden()
                    .inert(),
            );
        }
        let get_mut = self.get_mut;
        let panel = panel.on_focus_within_change(move |s: &mut S, within: bool, _: &mut Tx| {
            get_mut(s).set_focus_within(within);
        });
        match &self.dnd {
            Some(dnd) => dnd.drop_zone_keyed(panel, PANEL_KEY, self.zone()),
            None => panel,
        }
    }

    fn zone(&self) -> DropZone<S> {
        let get_mut = self.get_mut;
        let emit = self.emitter();
        let mut zone = DropZone::new(move |s: &mut S, dropped, tx: &mut Tx| {
            get_mut(s).set_drop_hover(false);
            emit(s, ShelfIntent::Dropped(Box::new(dropped)), tx);
        })
        .on_hover(move |s: &mut S, hover, _: &DropOffer, _: &mut Tx| {
            get_mut(s).set_drop_hover(hover == DropHover::Accepting);
        });
        if let Some(action) = &self.drop_action {
            let action = action.clone();
            zone = zone.action(move |s: &S, offer, mods| action(s, offer, mods));
        }
        zone
    }

    fn header(&self, b: &ShelfState, look: &Look) -> El {
        let k = &look.kit;
        let title = text(self.labels.title.clone())
            .key("shelf-title")
            .font(k.ty.ui_medium)
            .color(k.c.text_base);
        let summary = text(self.labels.summary.clone())
            .key("shelf-summary")
            .font(k.ty.small)
            .color(k.c.text_muted)
            .grow(1.0)
            .min_w(0.0)
            .truncate();
        let mut bar = row()
            .key("shelf-header")
            .w_full()
            .min_h(look.frame.bar + 2.0 * look.frame.inset)
            .py(look.frame.inset)
            .pl(look.space.md)
            .pr(look.space.sm)
            .gap(look.space.sm)
            .items_center()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_base)
            .child(
                icon(look.icon(IconName::PackagePlus), look.icon_size.md)
                    .color(k.c.icon_accent)
                    .a11y_hidden(),
            )
            .child(title)
            .child(summary)
            .children(self.header_buttons(b, look));
        if b.focus_within() {
            bar = bar
                .fill(strata_kit::slots::columns::header_fill(look))
                .child(
                    el().key("shelf-header-indicator")
                        .pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .h(strata_kit::slots::columns::header_indicator(look))
                        .fill(k.c.bg_accent)
                        .a11y_hidden()
                        .inert(),
                );
        }
        bar
    }

    /// Take out, Empty and Close, in that order.
    fn header_buttons(&self, b: &ShelfState, look: &Look) -> [El; 3] {
        let targets = b.targets();
        let button = |key, icon, label: &str, disabled, what: ShelfIntent| {
            let emit = self.emitter();
            let action = HeaderAction {
                key,
                icon,
                label,
                active: false,
                disabled,
            };
            header_action_button(action, look, move |s: &mut S, tx: &mut Tx| {
                emit(s, what.clone(), tx);
            })
        };
        let labels = &self.labels;
        [
            button(
                "shelf-take-out",
                IconName::Minus,
                &labels.take_out,
                targets.is_empty(),
                ShelfIntent::TakeOut(targets.clone()),
            ),
            button(
                "shelf-empty",
                IconName::CircleX,
                &labels.empty,
                b.is_empty() && !self.pending,
                ShelfIntent::Empty,
            ),
            button(
                "shelf-close",
                IconName::ClosePanel,
                &labels.close,
                false,
                ShelfIntent::Close,
            ),
        ]
    }

    fn footer(&self, b: &ShelfState, look: &Look) -> El {
        let k = &look.kit;
        let button = |key: &str, label: &str, variant, enabled: bool, what: ShelfIntent| {
            let emit = self.emitter();
            Button::new(label.to_owned())
                .variant(variant)
                .control_size(ControlSize::Small)
                .disabled(!enabled)
                .on_press(move |s: &mut S, tx: &mut Tx| emit(s, what.clone(), tx))
                .build(k)
                .key(key.to_owned())
                .grow(1.0)
        };
        let ready = !b.is_empty();
        col()
            .key("shelf-footer")
            .w_full()
            .padding(look.space.md)
            .gap(look.space.sm)
            .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_base)
            .children((!self.labels.status.is_empty()).then(|| {
                text(self.labels.status.clone())
                    .key("shelf-status")
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .w_full()
                    .truncate_middle()
            }))
            .child(
                row()
                    .w_full()
                    .gap(look.space.sm)
                    .child(button(
                        "shelf-copy-here",
                        &self.labels.copy_here,
                        ButtonVariant::Submit,
                        ready && self.can_copy,
                        ShelfIntent::CopyHere,
                    ))
                    .child(button(
                        "shelf-move-here",
                        &self.labels.move_here,
                        ButtonVariant::Neutral,
                        ready && self.can_move,
                        ShelfIntent::MoveHere,
                    )),
            )
    }
}

/// What a collection intent means for the shelf.
fn heard(intent: Intent) -> Option<ShelfIntent> {
    match intent {
        // A click only selects: the list's pointer reports one on a folder, which here would
        // leave the folder being browsed.
        Intent::Activate {
            id,
            how: Activation::Key | Activation::DoubleClick,
        } => Some(ShelfIntent::Reveal(id)),
        Intent::Edge(Direction::Left) => Some(ShelfIntent::Leave),
        Intent::BeginDrag { ids, window } => Some(ShelfIntent::BeginDrag(ids, window)),
        _ => None,
    }
}

fn row_content(look: &Look, icon_el: El, label: El, origin: &str, detail: &str) -> El {
    let k = &look.kit;
    let names = col().grow(1.0).min_w(0.0).child(label).child(
        text(origin.to_owned())
            .key("shelf-origin")
            .font(k.ty.small)
            .color(k.c.text_muted)
            .w_full()
            .truncate_middle()
            .a11y_hidden(),
    );
    row()
        .w_full()
        .h_full()
        .px(look.space.md)
        .gap(look.space.md)
        .center_y()
        .child(icon_el)
        .child(names)
        .children((!detail.is_empty()).then(|| {
            text(detail.to_owned())
                .key(crate::columns::keys::BADGE)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .a11y_hidden()
        }))
}

fn hint(message: &str, look: &Look) -> El {
    let k = &look.kit;
    col()
        .w_full()
        .h_full()
        .center()
        .gap(look.space.md)
        .px(look.space.lg)
        .child(
            icon(look.icon(IconName::PackagePlus), look.icon_size.md * 2.0)
                .color(k.c.icon_muted)
                .a11y_hidden(),
        )
        .child(
            text(message.to_owned())
                .key("shelf-hint")
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .align(rune::Align::Center)
                .wrap()
                .shrink(),
        )
}
