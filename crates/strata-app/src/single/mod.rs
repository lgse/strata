// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::{Align, El, Mods, Tx, WheelEvent, col};
use strata_components::{
    collection::{
        element::{Activation, Collection, CollectionState, Describe, Intent, RowMarks},
        keyboard::{KeyHandle, KeySettings, Keyboard, Letters, NothingToSelect},
        marquee::Marquee,
        pointer::{ClickModes, PointerIntent, PointerSettings},
    },
    context_menu::AnchorEdge,
    contract::{
        Direction, EntryId, EntrySource,
        dnd::{DropAction, DropOffer, Dropped},
    },
    rename::{By, Polled, RenameEditor},
    scroll::{Autoscroll, AutoscrollSettings, ScrollFeed},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_desktop::settings::Preferences;
use strata_kit::slots::pane::view_fill;

use self::{first_visit::FirstVisit, focus::NavigationFocus};
use crate::{
    App,
    commands::{self, On},
    events::{self, Change},
    filter,
    listing::{Column, Load, Words},
    menus::{self, Request},
    network_page,
    pane::{Applied, Pane},
    pane_header, rename, shell,
    slots::{At, Editing, Listener, RenameStart, Rows, Setup, Worn},
    surface::{self, Surface},
    tenxer::highlight,
};

/// A single-pane view's state that is not its component's.
pub(crate) struct Single {
    pub(crate) pane: Pane,
    pub(crate) keys_handle: KeyHandle,
    wrap_rows: bool,
    left_leaves: bool,
    words: Words,
    described: String,
    /// `ENTRY_CONTAINER_DESCRIPTION` there: what the list of entries is.
    entries: String,
    /// What the pane says while it shows no entry.
    surface: Surface,
    /// Another folder shows, until its load ends or the user's input reaches the pane.
    first_visit: FirstVisit,
    /// Whether an in-flight navigation may hand keyboard focus to the listing on arrival.
    navigation_focus: NavigationFocus,
    /// Display scale at the last build, for drag preview icons.
    scale: Cell<f32>,
}

/// The collection's controllers: the pointer's clicks, the keyboard and the marquee.
fn controlled(handle: KeyHandle) -> CollectionState {
    let mut collection = CollectionState::new();
    collection.controllers.pointer = Some(Box::new(PointerIntent::new()));
    collection.controllers.keyboard = Some(Box::new(Keyboard::new(handle)));
    collection.controllers.marquee = Some(Box::new(Marquee::new()));
    collection
}

pub(crate) fn results_state(list: bool, handle: KeyHandle) -> CollectionState {
    let mut collection = controlled(handle);
    let menu_at = match list {
        true => AnchorEdge::Center,
        false => AnchorEdge::Right,
    };
    commands::view_keys(&mut collection, menu_at);
    collection
}

/// What a single-pane view is made with.
pub(crate) struct Made {
    /// The view's collection's key ([`SinglePane::KEY`]).
    pub(crate) key: &'static str,
    pub(crate) wrap_rows: bool,
    pub(crate) left_leaves: bool,
    /// The view's translated `view_name`.
    pub(crate) described: String,
    pub(crate) menu_at: AnchorEdge,
    pub(crate) worn: Rc<Worn>,
}

impl Single {
    pub(crate) fn new(made: Made) -> Self {
        let Made {
            key,
            wrap_rows,
            left_leaves,
            described,
            menu_at,
            worn,
        } = made;
        let keys_handle = KeyHandle::new();
        let mut collection = controlled(keys_handle.clone());
        commands::view_keys(&mut collection, menu_at);
        Self {
            pane: Pane::new(key, collection).with_worn(worn),
            keys_handle,
            wrap_rows,
            left_leaves,
            words: Words::translated(),
            described,
            entries: tr("Files"),
            surface: Surface::translated(surface::Page::Pane),
            first_visit: FirstVisit::default(),
            navigation_focus: NavigationFocus::default(),
            scale: Cell::new(1.0),
        }
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub(crate) fn set_scale(&self, scale: f32) {
        self.scale.set(scale);
    }

    pub(crate) fn in_band(&self) -> bool {
        self.pane.collection().selection.in_band()
    }

    pub(crate) fn ended_band(&self) -> bool {
        self.pane.collection().selection.ended_band()
    }
}

pub(crate) fn sync_worn<V: SinglePane>(app: &mut App) {
    let worn = shell::worn(app).clone();
    V::single_mut(app).pane.set_worn(&worn);
}

/// A view that shows one pane: its key, and where its [`Single`] is in the [`App`].
pub(crate) trait SinglePane: 'static {
    const KEY: &'static str;

    /// Horizontal text alignment inside the inline rename editor for a pane `viewport_w` points wide.
    fn rename_align(app: &App, viewport_w: f32) -> Align;

    /// The view's own shape for the inline rename `editor`, which fills its slot by default.
    fn shape_rename(editor: RenameEditor<App>) -> RenameEditor<App> {
        editor
    }

    fn single(app: &App) -> &Single;

    fn single_mut(app: &mut App) -> &mut Single;

    fn autoscroll(app: &App) -> &Autoscroll;
    fn feed(app: &App) -> &ScrollFeed;

    fn fills_mut(app: &mut App) -> &mut crate::fills::Fills;

    /// The view's state and the rename editor's, borrowed together.
    fn renaming(app: &mut App) -> (&Single, &mut rename::Rename);

    /// The view's live click-activation modes, read from `settings`.
    fn clicks(settings: &Preferences) -> ClickModes;

    /// Takes the shown folder's own size. Says whether the size changed.
    fn follow_folder(app: &mut App, tx: &mut Tx) -> bool;

    fn layout_key(app: &App) -> u64;

    /// The view-shaped loading skeleton shown once a read outlasts [`surface::GRACE`].
    fn loading_skeleton(app: &App, label: &str) -> El;

    /// A message shown under the view's headings, kept in the part of the pane on screen.
    fn message_in_view(_: &App, message: El) -> El {
        message
    }
}

fn pane<V: SinglePane>(app: &App) -> &Pane {
    &V::single(app).pane
}

pub(crate) fn title<V: SinglePane>(app: &App) -> String {
    pane::<V>(app)
        .listing()
        .map(Column::title)
        .unwrap_or_default()
        .to_owned()
}

fn in_place_filtered<V: SinglePane>(app: &App) -> bool {
    pane::<V>(app)
        .depth()
        .is_some_and(|depth| filter::shows_in_place(app, depth))
}

fn surface_status<V: SinglePane>(app: &App) -> Option<surface::Status<'_>> {
    let single = V::single(app);
    let listing = single.pane.listing()?;
    if listing.is_empty()
        && !listing.is_loading()
        && single
            .pane
            .depth()
            .is_none_or(|depth| surface::failed(listing, depth).is_none())
        && crate::motion::defers_empty_state(app, single.pane.depth())
    {
        return None;
    }
    single.surface.status(0, listing)
}

fn described<V: SinglePane>(app: &App) -> String {
    if in_place_filtered::<V>(app)
        && let Some(said) = filter::status(app)
    {
        return said;
    }
    match surface_status::<V>(app) {
        Some(status) => status.description().into_owned(),
        None => V::single(app).entries.clone(),
    }
}

fn shown_status<V: SinglePane>(app: &App) -> Option<El> {
    if in_place_filtered::<V>(app)
        && let Some(el) = filter::pane::status(app)
    {
        return Some(V::message_in_view(app, el));
    }
    match surface_status::<V>(app)? {
        surface::Status::Pending => None,
        surface::Status::Loading(label) => Some(V::loading_skeleton(app, label)),
        status => {
            let single = V::single(app);
            Some(surface::drawn(
                app,
                &single.surface,
                &status,
                single.pane.depth(),
            ))
        }
    }
}

/// GTK's status page replaced the whole table, its headings included.
fn status_page_shown<V: SinglePane>(app: &App) -> bool {
    let filtered = in_place_filtered::<V>(app) && filter::pane::status(app).is_some();
    !filtered
        && matches!(
            surface_status::<V>(app),
            Some(
                surface::Status::Empty(_)
                    | surface::Status::Undiscovered(_)
                    | surface::Status::Failed(_)
            )
        )
}

fn source<V: SinglePane>(app: &App) -> (&dyn EntrySource, &CollectionState) {
    let pane = pane::<V>(app);
    (pane.source(), pane.collection())
}

fn autoscroll_settings(app: &App) -> AutoscrollSettings {
    let mut settings = AutoscrollSettings::STRATA;
    settings.margin = strata_kit::slots::collection::row_inset(&app.look);
    settings
}

fn live_keys(app: &App, single: &Single) -> KeySettings {
    let settings = shell::preferences(app);
    let mut keys = if settings.tenxer_mode {
        KeySettings::tenxer()
    } else if settings.type_to_search {
        KeySettings::default()
    } else {
        KeySettings::default().letters(Letters::Arrows)
    };
    keys.wrap_rows = single.wrap_rows;
    keys.left_leaves_without_cursor = single.left_leaves;
    keys.multiple(app.chooser.allows_multiple())
}

fn live_pointer<V: SinglePane>(app: &App) -> PointerSettings {
    let chooser = app.browser.is_chooser_mode();
    let modes = crate::clicks::for_chooser(V::clicks(shell::preferences(app)), chooser);
    PointerSettings::default()
        .modes(modes)
        .rename(!chooser)
        .drags(!chooser)
        .multiple(app.chooser.allows_multiple())
}

pub(crate) fn collection<V: SinglePane>(app: &App) -> Collection<App> {
    let single = V::single(app);
    // The registry reads a key ahead of the view's own, and a first visit hears it first.
    let collection = commands::in_view_with(
        Collection::new(
            V::KEY,
            source::<V>,
            |app: &mut App| V::single_mut(app).pane.parts_mut(),
            |app: &App| &app.look,
            |app: &App| pane::<V>(app).key_version(),
        ),
        interrupted::<V>,
    )
    .name(title::<V>(app))
    .description(described::<V>(app))
    .announce(|_: &App, a| crate::footer::selection_announcement(a))
    .settings(live_keys(app, single))
    .settings(live_pointer::<V>(app))
    .settings(autoscroll_settings(app))
    .describe(Describe::new(
        |app: &App, row| {
            use std::hash::{DefaultHasher, Hash as _, Hasher as _};
            let mut hasher = DefaultHasher::new();
            crate::file_providers::badge_version(app, row.entry.id).hash(&mut hasher);
            pane::<V>(app)
                .listing()
                .map_or(0, |listing| app.plugins.annotation_rev(listing.location()))
                .hash(&mut hasher);
            crate::remote_status::revision().hash(&mut hasher);
            hasher.finish()
        },
        |app: &App, row| {
            let single = V::single(app);
            let listing = single.pane.listing();
            let base = listing
                .and_then(|listing| listing.description(row.index, &single.words))
                .map(str::to_owned);
            let remote = single.pane.depth().and_then(|d| {
                crate::remote_status::network_entry_description(app, d, row.entry.id)
            });
            let base = crate::file_providers::combine_description(base, remote.as_deref());
            let ann_a11y = listing
                .and_then(|listing| {
                    crate::plugins::annotations::ui::item_at(app, listing, row.index)
                })
                .and_then(|item| item.a11y_label.as_deref());
            crate::plugins::annotations::ui::combine_a11y(
                base,
                crate::file_providers::badge_description(app, row.entry.id),
                ann_a11y,
            )
        },
    ))
    .dnd(crate::dnd::binder(app))
    .content_types(crate::dnd::CONTENT_TYPES)
    .on_drag_phase(|app: &mut App, d, key, tx| crate::dnd::drag_phase(app, d, key, tx))
    .on_drag_over(edge_hover::<V>)
    .on_drop(dropped::<V>)
    .drop_action(drop_action::<V>)
    .marks(listing_marks::<V>)
    .empty(shown_status::<V>)
    .empty_covers_header(status_page_shown::<V>(app))
    .on_press(|app: &mut App, _, _| {
        interrupted::<V>(app);
        crate::chooser::clicked_entry_in_chooser(app);
    })
    .on_wheel(wheeled::<V>)
    .on_intent(heard::<V>)
    .on_cursor(|app: &mut App, _, tx| moved(app, tx))
    .on_selection(moved);
    // The editor answers in this view only while its edit names it.
    let align = V::rename_align(app, pane::<V>(app).collection().viewport().w);
    collection.rename(
        |app: &App| app.rename.state.renaming_in(V::KEY),
        V::shape_rename(rename::editor(app).align(align)).slot(),
    )
}

pub(crate) fn results<V: SinglePane>(app: &App) -> Collection<App> {
    let single = V::single(app);
    let collection = commands::in_view(Collection::new(
        V::KEY,
        |app: &App| {
            let hits = &app.filter.pane;
            (hits.source(), hits.collection())
        },
        |app: &mut App| app.filter.pane.parts_mut(),
        |app: &App| &app.look,
        |app: &App| app.filter.pane.version(),
    ))
    .name(tr(filter::pane::SEARCH_RESULTS))
    .announce(|_: &App, a| crate::footer::selection_announcement(a))
    .settings(live_keys(app, single))
    .settings(live_pointer::<V>(app).missing_anchor_stays(true))
    .settings(autoscroll_settings(app))
    .describe(Describe::new(
        |app: &App, row| {
            use std::hash::{DefaultHasher, Hash as _, Hasher as _};
            let mut hasher = DefaultHasher::new();
            crate::filter::pane::relative_path_of(app, row.entry.id).hash(&mut hasher);
            crate::file_providers::badge_version(app, row.entry.id).hash(&mut hasher);
            crate::remote_status::revision().hash(&mut hasher);
            hasher.finish()
        },
        |app: &App, row| {
            let base = crate::file_providers::combine_description(
                crate::filter::pane::path_of(app, row.entry.id),
                crate::file_providers::badge_description(app, row.entry.id),
            );
            let remote = app.browser.active_depth().and_then(|d| {
                crate::remote_status::network_entry_description(app, d, row.entry.id)
            });
            crate::file_providers::combine_description(base, remote.as_deref())
        },
    ))
    .on_drag_phase(|app: &mut App, d, key, tx| crate::dnd::drag_phase(app, d, key, tx))
    .marks(|app: &App, id| crate::peek::with_marks(app, V::KEY, id, result_marks(app, id)))
    .empty(filter::pane::status)
    .on_intent(filter::pane::heard)
    .on_cursor(|app: &mut App, _, _| filter::picked(app))
    .on_selection(|app: &mut App, _| filter::picked(app));
    let align = V::rename_align(app, app.filter.pane.collection().viewport().w);
    let collection = collection.rename(
        |app: &App| app.rename.state.renaming_in(V::KEY),
        V::shape_rename(rename::editor(app).align(align)).slot(),
    );
    match filter::status(app) {
        Some(said) => collection.description(said),
        None => collection,
    }
}

pub(crate) fn group<V: SinglePane>(app: &App, component: El, actions: Option<El>) -> El {
    let title = title::<V>(app);
    let tenxer = shell::preferences(app).tenxer_mode;
    let mut group = col()
        .key(format!("{}-pane", V::KEY))
        .role("group")
        .label(title.clone())
        .description(V::single(app).described.clone())
        .w_full()
        .grow(1.0)
        .min_h(0.0);
    if !tenxer {
        let filter_band = filter::pane::band(app)
            .map(|band| col().w_full().fill(view_fill(&app.look)).child(band));
        group = group
            .child(pane_header::bar(
                app,
                pane_header::PaneHeaderSpec {
                    view: V::KEY,
                    title: &title,
                    truncated: pane::<V>(app).listing().is_some_and(Column::is_truncated),
                    own: actions,
                },
            ))
            .children(filter_band);
    }
    if let Some(partial) = filter::pane_partial_notice(app) {
        group = group.child(col().w_full().fill(view_fill(&app.look)).child(partial));
    }
    if let Some(notices) = pane::<V>(app).listing().and_then(|listing| {
        surface::notices(
            &app.look,
            &V::single(app).surface,
            surface::NoticeSlot {
                scope: V::KEY,
                listing,
                administrator: true,
            },
        )
    }) {
        group = group.child(col().w_full().fill(view_fill(&app.look)).child(notices));
    }
    let shown = pane::<V>(app).listing().zip(pane::<V>(app).depth());
    if let Some(servers) = shown
        .filter(|_| !app.filter.pane.shows())
        .and_then(|(listing, depth)| network_page::panel(app, listing.location(), depth))
    {
        group = group.child(
            col()
                .key(format!("{}-servers", V::KEY))
                .w_full()
                .shrink()
                .min_h(0.0)
                .fill(view_fill(&app.look))
                .child(servers),
        );
    }
    // What is left under the header: the component fills its parent's height.
    group.child(body::<V>(app).child(component))
}

fn body<V: SinglePane>(app: &App) -> El {
    let mut body = col().w_full().grow(1.0).min_h(0.0);
    let table_paints_own_surface = V::KEY == crate::list::VIEW && !app.filter.pane.shows();
    if !table_paints_own_surface {
        body = body.fill(view_fill(&app.look));
    }
    match app.filter.pane.shows() {
        true => body.key("filter-results"),
        false => body,
    }
}

pub(crate) fn poll<V: SinglePane>(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let memory = shell::restore_memory(app).clone();
    let Single {
        pane,
        surface,
        first_visit,
        ..
    } = V::single_mut(app);
    let placed = first_visit.settle(pane, tx);
    if placed {
        memory.set_visit_cursor(pane.depth().zip(pane.collection().selection.cursor()));
        let source = pane.source();
        memory.set_visit_rows((source.len(), (!source.is_empty()).then(|| source.id_at(0))));
    }
    let kept = first_visit::keep_on_first_row(pane, &memory);
    surface.watch(std::iter::once(pane.listing()), clock, tx) | placed | kept
}

/// The user's input reached the view's pane: a first visit leaves the cursor to them.
pub(crate) fn interrupted<V: SinglePane>(app: &mut App) {
    V::single_mut(app).first_visit.interrupt();
}

/// A wheel over the view's entries: it ends a first visit and bubbles on to the window's zoom or scroll.
pub(crate) fn wheeled<V: SinglePane>(app: &mut App, _: WheelEvent, _: &mut Tx) -> bool {
    interrupted::<V>(app);
    false
}

/// Restores the view's scroll offset after its tab remounts.
pub(crate) fn restore_scroll<V: SinglePane>(app: &App, tx: &mut Tx) {
    let y = if app.filter.pane.shows() {
        app.filter.pane.collection().scroll_offset()
    } else {
        pane::<V>(app).collection().scroll_offset()
    };
    if y > 0.0 {
        tx.scroll_to_instant(
            strata_components::collection::element::viewport_path(V::KEY),
            0.0,
            y,
        );
    }
}

/// What reads the view's share of each event out of the browser.
pub(crate) fn listen<V: SinglePane>(setup: &Setup<'_>) -> Option<Listener<App>> {
    let ids = setup.ids.clone();
    Some(Box::new(move |event, browser, heard| {
        match event {
            strata_fs::app::BrowserEvent::NavigationStarting { history } => {
                let history = *history;
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    let stopped = V::autoscroll(app).stop_now(tx);
                    focus::leave::<V>(app, history, tx);
                    stopped
                });
            }
            strata_fs::app::BrowserEvent::FolderCountsInvalidated => {
                heard.then(|app: &mut App, _: &mut Tx| {
                    V::fills_mut(app).invalidate();
                    true
                });
            }
            strata_fs::app::BrowserEvent::ColumnReloaded { depth }
            | strata_fs::app::BrowserEvent::ColumnRefreshing { depth } => {
                let depth = *depth;
                heard.then(move |app: &mut App, _: &mut Tx| {
                    if pane::<V>(app).depth() == Some(depth) {
                        V::fills_mut(app).invalidate();
                    }
                    true
                });
            }
            _ => {}
        }
        let read = events::read(event, browser, &ids);
        heard.copied(read.copied);
        for change in read.changes {
            heard.then(move |app: &mut App, tx: &mut Tx| apply::<V>(app, change, tx));
        }
    }))
}

/// Applies one change the listener read, or a rebuild's.
pub(crate) fn apply<V: SinglePane>(app: &mut App, change: Change, tx: &mut Tx) -> bool {
    let shows_hits = app.filter.pane.shows();
    // A folder can open and list between two polls: its scroll offset is restored only in the
    // layout of its own size.
    V::follow_folder(app, tx);
    let layout = V::layout_key(app);
    let memory = shell::restore_memory(app).clone();
    let transient = matches!(
        change,
        Change::Reset
            | Change::Truncated {
                replacing: true,
                ..
            }
    );
    let navigates = matches!(
        change,
        Change::Reset | Change::Truncated { .. } | Change::Added(_)
    );
    let single = V::single_mut(app);
    if shows_hits && !navigates {
        single.pane.cancel_restore();
        if matches!(change, Change::Reloading { .. }) {
            return true;
        }
    }
    single.pane.set_layout_key(layout);
    single.pane.share_memory(&memory);
    let mut hidden = Tx::default();
    let apply_tx = if shows_hits && !navigates {
        &mut hidden
    } else {
        &mut *tx
    };
    let applied = single.pane.apply(change, apply_tx);
    let relocated = single.pane.take_relocated_thumbnails();
    let mut outdated = single.pane.take_outdated_thumbnails();
    if shows_hits {
        // The results draw these files by the keys they were found with.
        outdated.clear();
    }
    // A folder back at its remembered position arms no first visit.
    single.first_visit.follow(applied, &single.pane);
    let listing_gone = matches!(applied, Applied::Entered | Applied::Returned)
        || single
            .pane
            .listing()
            .is_none_or(|listing| matches!(listing.load(), Load::Failed(_)) || listing.is_empty());
    let arrived = !transient
        && single.pane.depth().is_some()
        && matches!(applied, Applied::Entered | Applied::Returned);
    crate::thumbnails::rekey(app, relocated, outdated);
    if listing_gone {
        V::autoscroll(app).stop_now(tx);
    }
    if arrived {
        if crate::dnd::active_drag_serial(app).is_some() {
            app.dnd.repick_after_layout = true;
            tx.wake_after(std::time::Duration::ZERO);
        }
        focus::arrive::<V>(app, tx);
    }
    true
}

/// A modal layer opened over the view: the pane's pointer gesture ends.
pub(crate) fn end_gestures<V: SinglePane>(app: &mut App) {
    V::single_mut(app).pane.parts_mut().1.end_gestures();
}

/// Hands the browser what the view changed since it last agreed with it.
pub(crate) fn publish<V: SinglePane>(app: &mut App) {
    let browser = app.browser.clone();
    V::single_mut(app).pane.publish(&browser);
}

fn open_in_place<V: SinglePane>(app: &mut App, (depth, id): At, how: Activation, tx: &mut Tx) {
    let Some(position) = pane::<V>(app).position(depth, id) else {
        return;
    };
    if crate::chooser::confirm_key_activation(app, (depth, position), how, tx) {
        return;
    }
    let focused = app
        .browser
        .focused_item()
        .is_some_and(|(at, focused, _)| (at, focused) == (depth, position));
    match how {
        Activation::Key if focused => app.browser.activate_focused_in_place(),
        _ => app.browser.activate_in_place(depth, position),
    }
}

fn open_in_new<V: SinglePane>(app: &mut App, (depth, id): At, window: bool, tx: &mut Tx) {
    let Some(position) = pane::<V>(app).position(depth, id) else {
        return;
    };
    let Some(entry) = app.browser.entry_at(depth, position) else {
        return;
    };
    if crate::remote_status::refuse(app, Some(depth), &[]) {
        return;
    }
    let command = if window {
        "open-in-window"
    } else {
        "open-in-tab"
    };
    commands::run(app, command, On::Place(entry.location), tx);
}

fn reveal<V: SinglePane>(app: &mut App, (depth, id): At, tx: &mut Tx) {
    let Some(position) = pane::<V>(app).position(depth, id) else {
        return;
    };
    let Some(entry) = app.browser.entry_at(depth, position) else {
        return;
    };
    let Some(folder) = entry.location.parent() else {
        return;
    };
    if let Some(open) = app.browser.open_depth(&folder) {
        filter::clear_for_reveal(app, open, tx);
    }
    shell::publish(app);
    app.browser.reveal_locations(folder, vec![entry.location]);
    tx.focus(V::KEY, false);
}

/// What the view's collection asks of its host, taken to `Browser`.
fn heard<V: SinglePane>(app: &mut App, intent: Intent, tx: &mut Tx) {
    shell::publish(app);
    let Some(depth) = pane::<V>(app).depth() else {
        return;
    };
    match intent {
        Intent::Activate { id, how } => open_in_place::<V>(app, (depth, id), how, tx),
        // A slow second click on the name.
        Intent::BeginRename { id } => rename::begin_on(app, depth, id, tx),
        Intent::Clicked { id } => clicked::<V>(app, depth, id),
        Intent::BlankPress => crate::preview::dismiss_for_blank_press(app, tx),
        Intent::Reclicked { id } => {
            let entry = pane::<V>(app)
                .position(depth, id)
                .and_then(|position| app.browser.entry_at(depth, position));
            crate::preview::follow_reclick(app, depth, entry, tx);
        }
        Intent::ContextMenu { target, anchor } => {
            let request = Request {
                depth,
                entry: target,
                anchor,
            };
            menus::open(app, request, tx);
        }
        Intent::OpenInNew { id, window } => open_in_new::<V>(app, (depth, id), window, tx),
        Intent::Reveal { id } => reveal::<V>(app, (depth, id), tx),
        Intent::Edge(Direction::Up) if !filter::edge_up(app, depth, tx) => {
            pane_header::focus_from_listing(app, V::KEY, tx);
        }
        Intent::Edge(Direction::Left) => {
            shell::leave_view_at_start(app, tx);
        }
        Intent::Other(other) if other.downcast_ref::<NothingToSelect>().is_some() => {
            crate::tenxer::flash_nothing_to_select(app, tx);
        }
        Intent::BeginDrag { ids, .. } => {
            let entries: Vec<_> = ids
                .into_iter()
                .filter_map(|id| {
                    let position = pane::<V>(app).position(depth, id)?;
                    app.browser.entry_at(depth, position)
                })
                .collect();
            crate::dnd::begin_entries(app, entries, V::single(app).scale(), tx);
        }
        _ => {}
    }
    shell::settle(app, tx);
}

pub(crate) struct EdgeScroll {
    key: &'static str,
    feed: ScrollFeed,
    speed: f32,
    last: f64,
}

fn edge_hover<V: SinglePane>(
    app: &mut App,
    at: Option<strata_components::contract::Point>,
    tx: &mut Tx,
) -> bool {
    use strata_components::columns::drag_scroll::speed::{MAX_VERTICAL_SPEED, band_direction};
    let viewport = pane::<V>(app).collection().viewport();
    let speed =
        at.map_or(0.0, |p| band_direction(p.y, viewport.y, viewport.h)) * MAX_VERTICAL_SPEED;
    if let Some(edge) = &mut app.dnd.edge
        && edge.key == V::KEY
    {
        edge.speed = speed;
    } else if speed != 0.0 && V::feed(app).get().max[1] > 0.0 {
        app.dnd.edge = Some(EdgeScroll {
            key: V::KEY,
            feed: V::feed(app).clone(),
            speed,
            last: tx.clock(),
        });
        tx.wake_after(std::time::Duration::from_millis(16));
    }
    false
}

pub(crate) fn scroll_drop(app: &mut App, clock: f64, tx: &mut Tx) {
    let Some(mut edge) = app.dnd.edge.take() else {
        return;
    };
    if edge.speed == 0.0 || crate::dnd::active_drag_serial(app).is_none() {
        return;
    }
    let dt = (clock - edge.last).clamp(0.0, 0.05) as f32;
    if dt > 0.0 {
        let pos = edge.feed.get();
        let y = (pos.offset[1] + edge.speed * dt).clamp(0.0, pos.max[1]);
        if y == pos.offset[1] {
            return;
        }
        tx.scroll_to_instant(
            strata_components::collection::element::viewport_path(edge.key),
            0.0,
            y,
        );
        edge.last = clock;
        app.dnd.repick_after_layout = true;
    }
    app.dnd.edge = Some(edge);
    tx.wake_after(std::time::Duration::from_millis(16));
}

fn drop_destination<V: SinglePane>(app: &App, target: Option<EntryId>) -> Option<Location> {
    let pane = pane::<V>(app);
    let depth = pane.depth()?;
    match target {
        Some(id) => {
            let position = pane.position(depth, id)?;
            app.browser
                .entry_at(depth, position)
                .filter(FileEntry::is_directory)
                .map(|entry| entry.location)
        }
        None => app.browser.location_at(depth),
    }
}

fn drop_action<V: SinglePane>(
    app: &App,
    target: Option<EntryId>,
    offer: &DropOffer,
    mods: Mods,
) -> Option<DropAction> {
    let dest = drop_destination::<V>(app, target)?;
    crate::dnd::drop_action(app, &dest, offer, mods)
}

fn dropped<V: SinglePane>(app: &mut App, target: Option<EntryId>, dropped: Dropped, tx: &mut Tx) {
    if let Some(dest) = drop_destination::<V>(app, target) {
        crate::dnd::commit_file_drop(app, dest, &dropped, tx);
    }
}

pub(crate) fn spring_open(app: &mut App, depth: usize, id: EntryId, tx: &mut Tx) {
    let view = shell::shown_view(app);
    let position = if view.is_some_and(|shown| (shown.shows)("icons")) {
        app.icons.single.pane.position(depth, id)
    } else if view.is_some_and(|shown| (shown.shows)("list")) {
        app.list.single.pane.position(depth, id)
    } else {
        None
    };
    let Some(entry) = position
        .and_then(|pos| app.browser.entry_at(depth, pos))
        .filter(FileEntry::is_directory)
    else {
        return;
    };
    shell::publish(app);
    app.browser.navigate_location(entry.location, false);
    shell::settle(app, tx);
}

fn clicked<V: SinglePane>(app: &App, depth: usize, id: EntryId) {
    let settings = shell::preferences(app);
    let modes = crate::clicks::for_chooser(V::clicks(settings), app.browser.is_chooser_mode());
    if crate::clicks::one_click_files(modes) || !crate::preview::single_click_enabled(app) {
        return;
    }
    let Some(position) = pane::<V>(app).position(depth, id) else {
        return;
    };
    let previews = app.browser.entry_at(depth, position).is_some_and(|entry| {
        !entry.is_directory() && crate::preview::entry_supports_quick_preview(&entry)
    });
    if previews {
        app.browser.preview(depth, position);
    }
}

pub(crate) fn moved(app: &mut App, tx: &mut Tx) {
    // The user's own move: the cursor is no first visit's any more.
    shell::restore_memory(app).set_visit_cursor(None);
    if filter::shows_in_place_pane(app) {
        filter::picked(app);
    }
    shell::settle(app, tx);
}

pub(crate) fn listing_marks<V: SinglePane>(app: &App, id: EntryId) -> RowMarks {
    let marks = match pane::<V>(app).depth() {
        Some(depth) => filter::marks(app, depth, id),
        None => RowMarks::default(),
    };
    let marks = crate::dnd::with_marks(app, id, crate::clipboard::with_marks(app, id, marks));
    let marks = crate::shelf::with_marks(app, id, marks);
    let marks = if let Some(column) = pane::<V>(app).listing()
        && (highlight::has_find(app) || column.has_filter())
    {
        highlight::listing_marks(app, column.displayed_name_of(id), column.filter(), marks)
    } else {
        marks
    };
    let marks = crate::peek::with_marks(app, V::KEY, id, marks);
    let marks = match pane::<V>(app).depth() {
        Some(depth) => crate::remote_status::with_marks(app, depth, id, marks),
        None => marks,
    };
    let mut marks = crate::motion::with_marks(app, id, marks);
    if let Some(listing) = pane::<V>(app).listing()
        && let Some(item) = crate::plugins::annotations::ui::item_for_id(app, listing, id)
    {
        marks.dimmed = item.dimmed;
    }
    marks
}

pub(crate) fn result_marks(app: &App, id: EntryId) -> RowMarks {
    let marks = highlight::hit_marks(app, id, filter::pane::marks(app, id));
    let marks = crate::dnd::with_marks(app, id, crate::clipboard::with_marks(app, id, marks));
    let marks = match app.browser.active_depth() {
        Some(depth) => crate::remote_status::with_marks(app, depth, id, marks),
        None => marks,
    };
    let marks = crate::shelf::with_marks(app, id, marks);
    crate::motion::with_marks(app, id, marks)
}

/// What the context menu and the rename editor ask of the view's rows.
pub(crate) const fn rows<V: SinglePane>() -> Rows<App> {
    Rows {
        position: |app, (depth, id)| pane::<V>(app).position(depth, id),
        neighbour: |app, (depth, id), step| pane::<V>(app).neighbour(depth, id, step),
        activate: |app, (depth, id), tx| match filter::targets::at(app, depth, id) {
            Some(_) => filter::open_hit(app, depth, id, tx),
            None => {
                if let Some(position) = pane::<V>(app).position(depth, id) {
                    app.browser.activate_in_place(depth, position);
                }
            }
        },
        select_only: |app, (depth, id), tx| match filter::targets::at(app, depth, id) {
            Some(_) => filter::pane::select_only::<V>(app, id, tx),
            None => {
                V::single_mut(app).pane.select_only(depth, id);
                if filter::shows_in_place(app, depth) {
                    filter::picked(app);
                }
            }
        },
        select_all: |app, depth| {
            if app.filter.pane.shows() {
                app.filter.pane.select_all();
            } else {
                V::single_mut(app).pane.select_all(depth);
                publish::<V>(app);
            }
        },
        reveal: reveal_row::<V>,
    }
}

fn reveal_row<V: SinglePane>(app: &mut App, (depth, id): At, tx: &mut Tx) {
    if filter::targets::at(app, depth, id).is_some() {
        filter::pane::reveal::<V>(app, id, tx);
        return;
    }
    let pane = &V::single(app).pane;
    let Some(listing) = pane.listing().filter(|_| pane.depth() == Some(depth)) else {
        return;
    };
    if let Some(index) = listing.index_of(id) {
        pane.collection().reveal(V::KEY, listing, index, tx);
    }
}

/// What the rename editor asks of the view: no follower, since nothing follows the cursor.
pub(crate) const fn editing<V: SinglePane>() -> Editing<App> {
    Editing {
        begin: begin_rename::<V>,
        tick: tick_rename::<V>,
        hold: None,
        follow_now: None,
    }
}

fn begin_rename<V: SinglePane>(
    app: &mut App,
    start: RenameStart<'_>,
    tx: &mut Tx,
) -> Option<Polled> {
    let (depth, id) = start.at;
    // A filter's result renames in the results, which the listing under them does not draw.
    if app.filter.pane.shows() {
        let hits = &app.filter.pane;
        let index = hits.source().index_of(id)?;
        let entry = hits.source().entry(index);
        let polled = app
            .rename
            .state
            .begin(V::KEY, id, start.name, entry.kind, start.initial);
        hits.reveal_index(V::KEY, index, tx);
        return Some(polled);
    }
    let (single, rename) = V::renaming(app);
    let pane = &single.pane;
    let listing = pane.listing().filter(|_| pane.depth() == Some(depth))?;
    let index = listing.index_of(id)?;
    let entry = listing.entry(index);
    let polled = rename
        .state
        .begin(V::KEY, id, start.name, entry.kind, start.initial);
    pane.collection().reveal(V::KEY, listing, index, tx);
    Some(polled)
}

fn tick_rename<V: SinglePane>(app: &mut App) -> Polled {
    if app.filter.pane.shows() {
        let hits = &app.filter.pane;
        return app
            .rename
            .state
            .tick(V::KEY, hits.source(), hits.collection());
    }
    let (single, rename) = V::renaming(app);
    let pane = &single.pane;
    match pane.listing() {
        Some(listing) => rename.state.tick(V::KEY, listing, pane.collection()),
        None => rename.state.cancel(By::Listing),
    }
}

/// Whether the folder the launch opened has been listed, or could not be: the probe's.
#[cfg(feature = "qa")]
pub(crate) fn listed<V: SinglePane>(app: &App) -> bool {
    use crate::listing::Load;
    matches!(pane::<V>(app).load(), Some(Load::Listed | Load::Failed(_)))
}

/// The key of the view's one entry list, while it shows a folder: the probe's.
#[cfg(feature = "qa")]
pub(crate) fn lists<V: SinglePane>(app: &App) -> Vec<String> {
    match pane::<V>(app).listing() {
        Some(_) => vec![V::KEY.to_owned()],
        None => Vec::new(),
    }
}

#[cfg(feature = "qa")]
pub(crate) fn presented<V: SinglePane>(app: &App) -> crate::handover::Presented<'_> {
    let pane = pane::<V>(app);
    let mut presented = pane.presented();
    let hits = &app.filter.pane;
    if let (Some(depth), Some(column)) = (pane.depth(), hits.hits()) {
        presented.drawn.push(crate::handover::Drawn {
            depth,
            column,
            collection: hits.collection(),
        });
    }
    presented
}

mod first_visit;
mod focus;

#[cfg(test)]
mod tests;
