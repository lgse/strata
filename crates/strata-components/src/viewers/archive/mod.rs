// SPDX-License-Identifier: MIT

pub mod controllers;
mod prompt;
mod tree;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use rune::{El, KeyEvent, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use crate::collection::element::{
    Collection, CollectionState, ContentSlot, Describe, Intent, viewport_path,
};
use crate::collection::selection::Listing;
use crate::contract::{Direction, EntrySource, Point, Rect};
use crate::scroll::{Bar, BarLook, BarMode, ScrollFeed};

pub use prompt::{ArchivePrompt, PromptLabels, PromptState};
pub use tree::{ArchiveDir, ArchiveItem, ArchiveListing, ArchiveTree};

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ArchiveLabels {
    /// The root crumb.
    pub root: String,
    pub up: String,
    pub empty: String,
    /// The tree's accessible name.
    pub list: String,
    /// "3 files, 2 folders".
    pub counts: fn(usize, usize) -> String,
    /// "12.4 kB".
    pub size: fn(u64) -> String,
}

impl Default for ArchiveLabels {
    fn default() -> Self {
        ArchiveLabels {
            root: "Contents".into(),
            up: "Go up one level".into(),
            empty: "This folder is empty".into(),
            list: "Archive contents".into(),
            counts: |files, folders| {
                let count = |n: usize, one: &str, many: &str| match n {
                    1 => format!("1 {one}"),
                    n => format!("{n} {many}"),
                };
                match (files, folders) {
                    (0, 0) => "Empty folder".into(),
                    (f, 0) => count(f, "file", "files"),
                    (0, d) => count(d, "folder", "folders"),
                    (f, d) => format!(
                        "{}, {}",
                        count(f, "file", "files"),
                        count(d, "folder", "folders")
                    ),
                }
            },
            size: file_size,
        }
    }
}

fn member_trailing(size: Option<String>, look: &Look) -> El {
    let k = &look.kit;
    match size {
        Some(size) => text(size)
            .key(crate::columns::keys::BADGE)
            .font(k.ty.small)
            .color(k.c.text_muted)
            .a11y_hidden(),
        None => icon(look.icon(IconName::ChevronRight), look.icon_size.sm)
            .color(k.c.icon_accent)
            .opacity(0.55)
            .a11y_hidden(),
    }
}

/// Strata's `i18n::file_size`: decimal units, one decimal unless it would be ".0".
pub fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if bytes < 1_000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1_000.0 && unit + 1 < UNITS.len() {
        value /= 1_000.0;
        unit += 1;
    }
    let mut rounded = (value * 10.0).round() / 10.0;
    if rounded >= 1_000.0 && unit + 1 < UNITS.len() {
        rounded /= 1_000.0;
        unit += 1;
    }
    if rounded.fract() == 0.0 {
        format!("{rounded:.0} {}", UNITS[unit])
    } else {
        format!("{rounded:.1} {}", UNITS[unit])
    }
}

#[derive(Debug)]
pub struct ArchiveState {
    scope: Rc<str>,
    listing: ArchiveListing,
    pub coll: CollectionState,
    labels: ArchiveLabels,
    version: u64,
    bar: Bar,
    feed: ScrollFeed,
}

impl ArchiveState {
    pub fn new(scope: impl Into<Rc<str>>, tree: ArchiveTree) -> ArchiveState {
        let mut coll = CollectionState::new();
        coll.controllers.pointer = Some(Box::new(controllers::ArchivePointer::default()));
        coll.controllers.keyboard = Some(Box::<controllers::ArchiveKeys>::default());
        ArchiveState {
            scope: scope.into(),
            listing: ArchiveListing::new(tree),
            coll,
            labels: ArchiveLabels::default(),
            version: 0,
            bar: Bar::new(),
            feed: ScrollFeed::new(),
        }
    }

    pub fn with_labels(mut self, labels: ArchiveLabels) -> ArchiveState {
        self.labels = labels;
        self
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Where the list stands, as its scroll bar follows it.
    pub fn feed(&self) -> &ScrollFeed {
        &self.feed
    }

    /// When the list's scroll bar shows: overlay (Strata's, the default) or always.
    pub fn set_bar_mode(&mut self, mode: BarMode) {
        self.bar.set_mode(mode);
    }

    pub fn listing(&self) -> &ArchiveListing {
        &self.listing
    }

    /// Selected names and file occurrences (`None` for folders). Equal file names
    /// are adjacent in the stable listing, including rows the user didn't pick.
    pub fn picked(&self) -> impl Iterator<Item = (&str, Option<usize>)> {
        let mut occurrence = 0;
        (0..self.listing.len()).filter_map(move |i| {
            let name = self.listing.name(i);
            if i > 0 && !self.listing.is_dir(i - 1) && self.listing.name(i - 1) == name {
                occurrence += 1;
            } else {
                occurrence = 0;
            }
            self.coll
                .selection
                .is_selected_at(&self.listing, i)
                .then_some((name, (!self.listing.is_dir(i)).then_some(occurrence)))
        })
    }

    pub fn labels(&self) -> &ArchiveLabels {
        &self.labels
    }

    /// Changes whenever the folder shown does: the collection's listing version.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// No member is highlighted: the preview shows the archive but hasn't been entered.
    pub fn passive(&self) -> bool {
        self.coll.selection.is_empty()
    }

    pub fn enter(&mut self) {
        if self.listing.is_empty() {
            return;
        }
        self.coll.selection.select_only(&self.listing, 0);
        self.coll.keyboard_moved();
        self.coll.note_selection(&self.listing);
    }

    pub fn at_root(&self) -> bool {
        self.listing.depth() == 0
    }

    /// Opens the folder at `index`, its first member highlighted. False on a file.
    pub fn open(&mut self, index: usize, tx: &mut Tx) -> bool {
        if !self.listing.open(index) {
            return false;
        }
        self.show(Some(0), tx);
        true
    }

    /// Goes to the parent folder, with the folder left highlighted. False at the root.
    pub fn up(&mut self, tx: &mut Tx) -> bool {
        match self.listing.depth() {
            0 => false,
            depth => {
                self.go_to(depth - 1, tx);
                true
            }
        }
    }

    pub fn go_to(&mut self, depth: usize, tx: &mut Tx) {
        if let Some(cursor) = self.listing.go_to(depth) {
            self.show(Some(cursor), tx);
        }
    }

    /// Selects the first (`last = false`) or last (`last = true`) member in the current folder
    /// and reveals it. Returns `false` when the folder is empty.
    pub fn select_edge(&mut self, last: bool, tx: &mut Tx) -> bool {
        let len = self.listing.len();
        if len == 0 {
            return false;
        }
        let index = if last { len - 1 } else { 0 };
        self.coll.selection.select_only(&self.listing, index);
        self.coll.reveal(&self.scope, &self.listing, index, tx);
        self.coll.keyboard_moved();
        self.coll.note_selection(&self.listing);
        true
    }

    fn show(&mut self, cursor: Option<usize>, tx: &mut Tx) {
        let keyboard = self.coll.keyboard_mode();
        self.version += 1;
        self.coll
            .enter(&self.scope, &self.listing, None, Listing::Complete, tx);
        if let Some(i) = cursor.filter(|&i| i < self.listing.len()) {
            self.coll.selection.select_only(&self.listing, i);
            self.coll.reveal(&self.scope, &self.listing, i, tx);
        }
        // A folder opened from the keyboard keeps the cursor outline.
        if keyboard {
            self.coll.keyboard_moved();
        }
        self.coll.note_selection(&self.listing);
    }

    fn cursor_index(&self) -> Option<usize> {
        self.coll.selection.cursor_index(&self.listing)
    }

    /// What the collection's controllers asked for.
    fn heard(&mut self, intent: Intent, tx: &mut Tx) -> Heard {
        match intent {
            Intent::Activate { id, .. } => {
                if let Some(i) = self.listing.index_of(id) {
                    self.open(i, tx);
                }
                Heard::Done
            }
            Intent::Edge(Direction::Right) => {
                if let Some(i) = self.cursor_index() {
                    self.open(i, tx);
                }
                Heard::Done
            }
            Intent::Edge(Direction::Left) => {
                if self.up(tx) {
                    Heard::Done
                } else {
                    Heard::Leave
                }
            }
            Intent::ContextMenu {
                target: Some(_),
                anchor,
            } => Heard::Pick(Picking::Menu(anchor)),
            Intent::BeginDrag { window, .. } => Heard::Pick(Picking::Drag(window)),
            _ => Heard::Done,
        }
    }
}

enum Heard {
    Done,
    /// Left at the root.
    Leave,
    Pick(Picking),
}

/// What the user asked of the selected entries ([`ArchiveState::picked`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picking {
    /// Open their context menu here, in window points.
    Menu(Rect),
    /// Start dragging them from here, in window points.
    Drag(Point),
}

type GetFn<S> = fn(&S) -> &ArchiveState;
type GetMutFn<S> = fn(&mut S) -> &mut ArchiveState;
type LeaveFn<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
type BeforeKeysFn<S> = Rc<dyn Fn(&mut S, &KeyEvent, &mut Tx) -> bool>;
type PickFn<S> = Rc<dyn Fn(&mut S, Picking, &mut Tx)>;
type DragPhaseFn<S> = Rc<dyn Fn(&mut S, &rune::Drag, &str, &mut Tx) -> bool>;

/// The archive preview: `ArchiveView::new(get, get_mut, look) … .build(s)`. It fills its parent.
pub struct ArchiveView<S> {
    get: GetFn<S>,
    get_mut: GetMutFn<S>,
    look: fn(&S) -> &Look,
    letters: bool,
    on_leave: Option<LeaveFn<S>>,
    before_keys: Option<BeforeKeysFn<S>>,
    on_pick: Option<PickFn<S>>,
    drag_phase: Option<DragPhaseFn<S>>,
}

impl<S: 'static> ArchiveView<S> {
    pub fn new(get: GetFn<S>, get_mut: GetMutFn<S>, look: fn(&S) -> &Look) -> Self {
        ArchiveView {
            get,
            get_mut,
            look,
            letters: false,
            on_leave: None,
            before_keys: None,
            on_pick: None,
            drag_phase: None,
        }
    }

    /// Hears the rows' drag gestures, so a host can start a system drag from them.
    pub fn on_drag_phase(
        mut self,
        f: impl Fn(&mut S, &rune::Drag, &str, &mut Tx) -> bool + 'static,
    ) -> Self {
        self.drag_phase = Some(Rc::new(f));
        self
    }

    /// A context menu or drag asked of the selected entries ([`ArchiveState::picked`]).
    pub fn on_pick(mut self, f: impl Fn(&mut S, Picking, &mut Tx) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }

    /// Whether `h j k l` act as the arrows: Strata's Type to search off.
    pub fn letters(mut self, on: bool) -> Self {
        self.letters = on;
        self
    }

    /// Left at the root: Strata returns focus to the listing, leaving the preview open.
    pub fn on_leave(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_leave = Some(Rc::new(f));
        self
    }

    /// Runs before the archive tree's own keyboard controller; returning `true` consumes the key.
    pub fn before_keys(mut self, f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static) -> Self {
        self.before_keys = Some(Rc::new(f));
        self
    }

    /// The collection as the view builds it.
    fn collection(&self, s: &S) -> Collection<S> {
        let (get, get_mut, look) = (self.get, self.get_mut, self.look);
        let scope = get(s).scope.clone();
        let (on_leave, on_pick) = (self.on_leave.clone(), self.on_pick.clone());
        let mut coll = Collection::new(
            scope,
            move |s: &S| {
                let a = get(s);
                (&a.listing as &dyn EntrySource, &a.coll)
            },
            move |s: &mut S| {
                let a = get_mut(s);
                (&a.listing as &dyn EntrySource, &mut a.coll)
            },
            self.look,
            move |s: &S| get(s).version,
        )
        .read_only()
        .settings(controllers::key_settings(self.letters))
        .settings(controllers::LeftPasses(
            get(s).at_root() && self.on_leave.is_none(),
        ));
        if let Some(phase) = &self.drag_phase {
            let phase = phase.clone();
            coll = coll.on_drag_phase(move |s: &mut S, d, key, tx| phase(s, d, key, tx));
        }
        if let Some(before) = &self.before_keys {
            let before = before.clone();
            coll = coll.before_keys(move |s: &mut S, e, tx| before(s, e, tx));
        }
        let coll = coll
            .on_intent(
                move |s: &mut S, intent, tx| match get_mut(s).heard(intent, tx) {
                    Heard::Leave => {
                        if let Some(f) = &on_leave {
                            f(s, tx);
                        }
                    }
                    Heard::Pick(picking) => {
                        if let Some(f) = &on_pick {
                            f(s, picking, tx);
                        }
                    }
                    Heard::Done => {}
                },
            )
            .describe(Describe::new(
                move |s: &S, rcx| get(s).listing.size(rcx.index).unwrap_or(u64::MAX),
                move |s: &S, rcx| {
                    let a = get(s);
                    a.listing.size(rcx.index).map(a.labels.size)
                },
            ))
            .content(ContentSlot::new(
                move |s: &S, rcx| get(s).listing.size(rcx.index).unwrap_or(u64::MAX),
                move |s: &S, rcx, icon_el, label| {
                    let look = rcx.look;
                    let a = get(s);
                    let trailing =
                        member_trailing(a.listing.size(rcx.index).map(a.labels.size), look);
                    row()
                        .w_full()
                        .h_full()
                        .px(look.space.md)
                        .gap(look.space.lg)
                        .center_y()
                        .child(icon_el)
                        .child(label.grow(1.0))
                        .child(trailing)
                },
            ))
            .empty(move |s: &S| {
                let a = get(s);
                let k = &look(s).kit;
                Some(
                    col()
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .center()
                        .child(
                            text(a.labels.empty.clone())
                                .key(format!("{}-empty", a.scope))
                                .font(k.ty.ui)
                                .color(k.c.text_muted),
                        ),
                )
            });
        let a = get(s);
        let (bar, feed, edge_bar) = (a.bar.clone(), a.feed.clone(), a.bar.clone());
        let (bar_key, target) = (format!("{}-bar", a.scope), viewport_path(&a.scope));
        coll.on_scroll(move |p| {
            feed.set(p);
            bar.follow(p);
        })
        .edge(move |s: &S| Some(edge_bar.build::<S>(&bar_key, &target, BarLook::app(look(s)))))
        .name(a.labels.list.clone())
    }

    pub fn tick(self, s: &mut S, tx: &mut Tx) -> bool {
        self.collection(s).tick(s, tx)
    }

    pub fn build(self, s: &S) -> El {
        let a = (self.get)(s);
        let look = (self.look)(s);
        let k = &look.kit;
        let scope = a.scope.to_string();
        let crumbs = self.crumbs(a, look);
        let (files, folders) = a.listing.counts();
        let count = text((a.labels.counts)(files, folders))
            .key(format!("{scope}-count"))
            .font(k.ty.small)
            .color(k.c.text_muted)
            .truncate()
            .px(look.space.md);
        let list = self.collection(s).build(s);
        col()
            .key(format!("{scope}-preview"))
            .w_full()
            .h_full()
            .min_h(0.0)
            .gap(look.space.xs)
            .padding(look.space.sm)
            .child(row().w_full().scroll_x().child(crumbs))
            .child(count)
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child((self.get)(s).bar.area(list)),
            )
    }

    fn crumbs(&self, a: &ArchiveState, look: &Look) -> El {
        let k = &look.kit;
        let scope = a.scope.to_string();
        let get_mut = self.get_mut;
        let depth = a.listing.depth();
        let mut crumbs = row()
            .key(format!("{scope}-crumbs"))
            .gap(look.space.xs)
            .center_y();
        if depth > 0 {
            crumbs = crumbs.child(
                IconButton::new(look.icon(IconName::Back))
                    .variant(IconButtonVariant::Ghost)
                    .label(a.labels.up.clone())
                    .help(a.labels.up.clone())
                    .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                        let ring = tx.focus_visible() || tx.by_keys();
                        let a = get_mut(s);
                        a.up(tx);
                        tx.focus(a.scope(), ring);
                    })
                    .build(&look.accent_icon_kit())
                    // The tooltip repeats the name: no description, so it isn't read twice.
                    .description("")
                    .key(format!("{scope}-up")),
            );
        }
        let names = std::iter::once(a.labels.root.as_str()).chain(a.listing.crumbs());
        for (level, name) in names.enumerate() {
            if level == depth {
                crumbs = crumbs.child(
                    text(name.to_owned())
                        .key(format!("{scope}-crumb-current"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .px(look.space.sm),
                );
            } else {
                crumbs = crumbs.child(
                    Button::new(name.to_owned())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                            let ring = tx.focus_visible() || tx.by_keys();
                            let a = get_mut(s);
                            a.go_to(level, tx);
                            tx.focus(a.scope(), ring);
                        })
                        .build(k)
                        .key(format!("{scope}-crumb-{level}")),
                );
            }
        }
        crumbs
    }
}
