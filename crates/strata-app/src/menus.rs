// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, Tx};
use strata_components::{
    context_menu::{
        ContextMenu, ContextMenuState, Item, MenuIntent, MenuModel, MenuTarget, Section,
    },
    contract::{EntryId, Point, Rect},
};
use strata_core::{
    i18n::{count, tr},
    model::{ArchiveFormat, FileEntry, Location, administrator_access_available},
};
use strata_desktop::keys::{
    self, Binding, Command, Key as DesktopKey, Keys, Map, Shown, bindings as key,
};
use strata_desktop::services::templates::TemplateCatalog;
use strata_kit::icons::IconName;

use crate::{
    App,
    clipboard::paths,
    commands::{self, Action, Holds, On},
    rename, shell,
    sidebar::PinState,
    slots::{Frame, Part, Place, Setup},
};

mod field;
mod send_to;
mod templates;

pub(crate) use field::{
    build as build_field_menu, is_open as field_menu_open, open as open_field_menu,
};

/// The one menu the window has open, and what it was opened on.
pub(crate) struct Menu {
    pub(crate) state: ContextMenuState,
    /// The column the menu is for.
    depth: usize,
    /// Index in `MenuModel::sections` where external file-provider sections are spliced.
    provider_slot: usize,
    /// Active `Send to…` destinations and actions for the currently open item menu.
    send_to: send_to::OpenSendTo,
    templates: templates::OpenTemplates,
    pub(crate) catalog: Rc<TemplateCatalog>,
    /// Keeps the removable-destination watcher live while the window exists.
    _removable_watch: Option<crate::removable::RemovableWatch>,
    /// What assistive technology hears the menu called: its entry or its folder.
    name: String,
    /// In-window text-field context menu opened through Rune's `App::on_field_menu`.
    field: field::FieldMenu,
    /// Frame clock when `state` closed; focus returns to the previous widget after the view rebuilds.
    closing_at: Option<f64>,
}

/// A menu to open: what it is for, and what it lists.
struct Opening {
    name: String,
    target: MenuTarget,
    model: MenuModel,
    custom_slot: Option<usize>,
    provider_slot: usize,
    provider_paths: Option<Vec<std::path::PathBuf>>,
    send_to_sources: Option<Vec<Location>>,
    background: bool,
}

pub(crate) fn context_entries(
    app: &App,
    depth: usize,
    id: EntryId,
) -> Option<(FileEntry, Vec<FileEntry>)> {
    let rows = &shell::shown_view(app)?.rows;
    let (entry, entries) = match crate::filter::targets::at(app, depth, id) {
        Some(entry) => {
            let entries = crate::filter::targets::of_row(app, depth, id).unwrap_or_default();
            (entry, entries)
        }
        None => {
            let position = (rows.position)(app, (depth, id))?;
            let entry = app.browser.entry_at(depth, position)?;
            // The selection when the entry is in it, else the entry alone.
            let entries = if app.browser.active_selection_contains(depth, position) {
                app.browser.selected_entries()
            } else {
                vec![entry.clone()]
            };
            (entry, entries)
        }
    };
    Some((entry, entries))
}

fn can_create_in_pane(app: &App, depth: usize, id: EntryId) -> bool {
    if crate::filter::targets::at(app, depth, id).is_some() {
        return false;
    }
    app.browser.location_at(depth).is_some_and(|location| {
        !paths::is_trash(&location)
            && !location.is_recent_location()
            && !crate::write_access::read_only(app, &location)
    })
}

/// What a chooser entry's menu is built from.
pub(crate) struct ChooserEntryTarget<'a> {
    pub(crate) entry: &'a FileEntry,
    pub(crate) entries: &'a [FileEntry],
    pub(crate) in_trash: bool,
    pub(crate) can_trash: Option<bool>,
    pub(crate) can_delete: Option<bool>,
    pub(crate) typing: Hints,
}

pub(crate) fn chooser_entry(target: &ChooserEntryTarget<'_>) -> MenuModel {
    let (entry, entries, typing) = (target.entry, target.entries, target.typing);
    let single = entries.len() == 1;
    let in_trash = target.in_trash || paths::is_trash(&entry.location);
    let selected = target_entries(entries, entry);
    let mut items = Vec::new();
    if !in_trash {
        items.push(RENAME.item(typing).enabled(single));
    }
    if single && crate::preview::entry_supports_quick_preview(entry) {
        items.push(CHOOSER_PREVIEW.item(typing));
    }
    items.push(PROPERTIES.item(typing));
    if selected
        .iter()
        .all(|item| item.location.native_path().is_some())
    {
        items.push(COMPRESS.item(typing));
    }
    items.extend(delete_items(&DeleteSpec {
        in_trash,
        entries: selected,
        can_trash: target.can_trash,
        can_delete: target.can_delete,
        typing,
    }));
    MenuModel::new().section(Section::new(items))
}

fn chooser_entry_menu(app: &App, depth: usize, id: EntryId) -> Option<Opening> {
    let (entry, entries) = context_entries(app, depth, id)?;
    let in_trash = app
        .browser
        .location_at(depth)
        .as_ref()
        .is_some_and(paths::is_trash);
    let model = chooser_entry(&ChooserEntryTarget {
        entry: &entry,
        entries: &entries,
        in_trash,
        can_trash: app.browser.can_trash_at(depth),
        can_delete: app.browser.can_delete_at(depth),
        typing: Hints::of(shell::preferences(app)),
    });
    Some(Opening {
        name: entry.display_name,
        target: MenuTarget::Entry(id),
        model,
        custom_slot: None,
        provider_slot: 0,
        provider_paths: None,
        send_to_sources: None,
        background: false,
    })
}

fn chooser_folder_menu(app: &App, depth: usize) -> Option<Opening> {
    let location = app.browser.location_at(depth)?;
    let item = NEW_FOLDER
        .item(Hints::of(shell::preferences(app)))
        .enabled(app.chooser.allows_create() && !crate::write_access::read_only(app, &location));
    Some(Opening {
        name: location.display_name(),
        target: MenuTarget::Background,
        model: MenuModel::new().section(Section::new([item])),
        custom_slot: None,
        provider_slot: 0,
        provider_paths: None,
        send_to_sources: None,
        background: true,
    })
}

fn entry_menu(app: &App, depth: usize, id: EntryId) -> Option<Opening> {
    if app.browser.column_disconnected(depth) {
        let (entry, entries) = context_entries(app, depth, id)?;
        return Some(disconnected_entry_menu(
            &entry,
            &entries,
            Hints::of(shell::preferences(app)),
            id,
        ));
    }
    if app.browser.is_chooser_mode() {
        return chooser_entry_menu(app, depth, id);
    }
    let (entry, entries) = context_entries(app, depth, id)?;
    let folder = app.browser.location_at(depth);
    let can_create = can_create_in_pane(app, depth, id);
    let restorable_leftover =
        entries.len() == 1 && crate::leftovers::leftover_kind(app, depth, &entry).is_some();
    let model = self::entry(&EntryTarget {
        entry: &entry,
        entries: &entries,
        folder: folder.as_ref(),
        filtering: crate::filter::is_active_at(app, depth),
        can_stage: crate::shelf::can_add(app, &entries),
        can_create,
        read_only: crate::write_access::holds(app, &entries),
        can_trash: app.browser.can_trash_at(depth),
        can_delete: app.browser.can_delete_at(depth),
        restorable_leftover,
        pin_state: app.sidebar.pin_state(&entry.location),
        typing: Hints::of(shell::preferences(app)),
    });
    let has_native_parent = folder
        .as_ref()
        .is_some_and(|loc| loc.native_path().is_some());
    let provider_paths = has_native_parent
        .then(|| {
            entries
                .iter()
                .map(|e| e.location.native_path().map(std::path::Path::to_path_buf))
                .collect::<Option<Vec<_>>>()
        })
        .flatten();
    let send_to_sources =
        (!entries.is_empty()).then(|| entries.iter().map(|e| e.location.clone()).collect());
    Some(Opening {
        name: entry.display_name,
        target: MenuTarget::Entry(id),
        model,
        custom_slot: Some(3),
        provider_slot: 4,
        provider_paths,
        send_to_sources,
        background: false,
    })
}

fn folder_menu(app: &App, depth: usize) -> Option<Opening> {
    if app.browser.column_disconnected(depth) {
        let location = app.browser.location_at(depth)?;
        return Some(disconnected_folder_menu(
            &location,
            app.browser.preferences().show_hidden,
            Hints::of(shell::preferences(app)),
        ));
    }
    if app.browser.is_chooser_mode() {
        return chooser_folder_menu(app, depth);
    }
    let location = app.browser.location_at(depth)?;
    let name = location.display_name();
    let counts = app.browser.column_entry_counts(depth);
    let provider_paths = location.native_path().map(|p| vec![p.to_path_buf()]);
    let can_paste = crate::clipboard::may_paste(app, &location);
    let model = folder(&FolderTarget {
        location: &location,
        has_entries: counts.is_some_and(|counts| counts.total > 0),
        can_create: !crate::write_access::read_only(app, &location),
        can_paste,
        can_paste_symlink: can_paste
            && crate::clipboard::has_files(app)
            && location.native_path().is_some(),
        can_open_terminal: crate::terminal::can_open(&location),
        hidden_shown: app.browser.preferences().show_hidden,
        administrator_access: administrator_access_available(),
        typing: Hints::of(shell::preferences(app)),
    });
    Some(Opening {
        name,
        target: MenuTarget::Background,
        model,
        custom_slot: Some(2),
        provider_slot: 3,
        provider_paths,
        send_to_sources: None,
        background: true,
    })
}

/// A menu asked for, in any view: by a secondary press, or by the Menu key.
pub(crate) struct Request {
    /// The browser's column the menu is for.
    pub(crate) depth: usize,
    /// The row's entry, or `None` for the column's folder.
    pub(crate) entry: Option<EntryId>,
    /// Where it opens, in window points.
    pub(crate) anchor: Rect,
}

pub(crate) fn open(app: &mut App, request: Request, tx: &mut Tx) {
    let Request {
        depth,
        entry,
        anchor,
    } = request;
    rename::commit(app, tx);
    // The menu acts on the browser's selection, which takes what the view changed first.
    shell::publish(app);
    if app.browser.location_at(depth).is_some() && app.browser.active_depth() != Some(depth) {
        app.browser.set_active_column(depth);
    }
    let search_active = entry.is_none()
        && crate::filter::targets::selected_with_depth(app)
            .is_some_and(|(_, showing)| showing == depth);
    if !search_active && let Some(view) = shell::view_focus(app) {
        tx.focus(view, tx.by_keys());
    }
    let opening = match entry {
        Some(id) => entry_menu(app, depth, id),
        None => folder_menu(app, depth),
    };
    if let Some(mut opening) = opening {
        fill_custom_slot(app, &mut opening, depth, entry);
        let send_to_sources = opening.send_to_sources.take();
        let (sections, send_to_providers) = crate::file_providers::begin_menu(
            app,
            opening.provider_paths.take(),
            opening.background,
            send_to_sources.is_some(),
            tx,
        );
        crate::file_providers::menus::splice_provider_sections(
            &mut opening.model,
            opening.provider_slot,
            sections,
        );
        let preferences = shell::preferences(app).clone();
        app.menu
            .send_to
            .begin(send_to_sources, send_to_providers, &preferences);
        app.menu.send_to.splice(&mut opening.model);
        let templates = if preferences.document_templates {
            app.menu.catalog.templates()
        } else {
            Rc::from([])
        };
        app.menu.templates.splice(&mut opening.model, &templates);
        app.menu
            .show(depth, opening, Point::new(anchor.x, anchor.y));
        crate::file_providers::conceal_until_answered(app);
        crate::open_with::prepare_menu(app, depth, entry);
    }
}

pub(crate) fn targets_entry(app: &App) -> bool {
    app.menu
        .state
        .target()
        .is_some_and(|target| target.entry().is_some())
}

/// Puts the custom actions that match into the menu's slot for them, when it has one.
fn fill_custom_slot(app: &mut App, opening: &mut Opening, depth: usize, entry: Option<EntryId>) {
    if let Some(slot) = opening.custom_slot {
        opening.model.sections[slot] = crate::custom_actions::begin_menu(app, depth, entry);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextViewerStamp {
    Code(u64),
    Document(u64),
    Pdf(u64),
}

#[derive(Clone, Debug)]
pub(crate) enum SavedPreviewSelection {
    All,
    Node(String, std::ops::Range<usize>),
    CodeRange(usize, usize),
    DocumentRange(
        strata_components::document_view::DocPos,
        strata_components::document_view::DocPos,
    ),
}

#[derive(Clone, Debug)]
struct PreviewTextTarget {
    stamp: TextViewerStamp,
    focus_key: &'static str,
    selected: Option<String>,
    restore: Option<SavedPreviewSelection>,
}

/// Inputs for opening a preview text viewer's context menu.
pub(crate) struct PreviewTextRequest {
    pub(crate) stamp: TextViewerStamp,
    pub(crate) anchor: Point,
    pub(crate) focus_key: &'static str,
    pub(crate) selected: Option<String>,
    pub(crate) restore: Option<SavedPreviewSelection>,
    pub(crate) can_select_all: bool,
}

/// Context carried from a preview text menu action or dismissal back into `preview`.
pub(crate) struct PreviewTextMenuOutcome<'a> {
    pub(crate) stamp: TextViewerStamp,
    pub(crate) focus_key: &'static str,
    pub(crate) selected: Option<&'a str>,
    pub(crate) restore: Option<&'a SavedPreviewSelection>,
}

/// Opens Strata's styled context menu for read-only preview text (`Copy`, `Select All`).
pub(crate) fn open_preview_text(app: &mut App, request: PreviewTextRequest, tx: &mut Tx) {
    let model = preview_text_model(request.selected.is_some(), request.can_select_all);
    let name = crate::preview::current_entry(app)
        .map(|entry| entry.display_name.clone())
        .unwrap_or_else(|| tr("Preview"));
    crate::preview::arm_focus_handoff(app, tx);
    crate::file_providers::clear_menu(app);
    app.menu.send_to.clear();
    app.menu.show_other(
        name,
        MenuTarget::Other(Rc::new(PreviewTextTarget {
            stamp: request.stamp,
            focus_key: request.focus_key,
            selected: request.selected,
            restore: request.restore,
        })),
        request.anchor,
        model,
    );
    tx.focus("menu-menu", false);
}

fn preview_text_model(has_selection: bool, can_select_all: bool) -> MenuModel {
    let copy_hint = keys::label(&Keys::One(Shown::Binding(Binding::ctrl(DesktopKey::c))));
    let select_all_hint = keys::label(&Keys::One(Shown::Binding(Binding::ctrl(DesktopKey::a))));
    let copy = Item::new("copy", tr("Copy"))
        .icon(IconName::Copy)
        .shortcut(copy_hint)
        .enabled(has_selection);
    let select_all = Item::new("select-all", tr("Select All"))
        .icon(IconName::ListChecks)
        .shortcut(select_all_hint)
        .enabled(can_select_all);
    MenuModel::new().section(Section::new([copy, select_all]))
}

#[derive(Clone, Copy, Debug)]
struct ArchiveMembersTarget;

pub(crate) fn open_archive_members(app: &mut App, at: Point, tx: &mut Tx) {
    let Some(entry) =
        crate::preview::current_entry(app).filter(|e| e.location.native_path().is_some())
    else {
        return;
    };
    let title = entry.display_name.clone();
    let typing = Hints::of(shell::preferences(app));
    let model = MenuModel::new().section(Section::new([
        EXTRACT.item(typing),
        EXTRACT_TO.hint(key::EXTRACT_PICKED.shown()).item(typing),
    ]));
    crate::preview::arm_focus_handoff(app, tx);
    crate::file_providers::clear_menu(app);
    app.menu.send_to.clear();
    let target = MenuTarget::Other(Rc::new(ArchiveMembersTarget));
    app.menu.show_other(title, target, at, model);
    tx.focus("menu-menu", false);
}

pub(crate) fn is_preview_text_menu(app: &App) -> bool {
    matches!(
        app.menu.state.target(),
        Some(MenuTarget::Other(other)) if other.downcast_ref::<PreviewTextTarget>().is_some()
    )
}

fn chosen(app: &mut App, intent: MenuIntent, tx: &mut Tx) {
    app.menu.closing_at = Some(tx.clock());
    let MenuIntent::Activate { target, action } = intent;
    if let MenuTarget::Other(other) = &target
        && let Some(preview_target) = other.downcast_ref::<PreviewTextTarget>()
    {
        crate::file_providers::clear_menu(app);
        crate::preview::run_text_menu_action(
            app,
            &action,
            &PreviewTextMenuOutcome {
                stamp: preview_target.stamp,
                focus_key: preview_target.focus_key,
                selected: preview_target.selected.as_deref(),
                restore: preview_target.restore.as_ref(),
            },
            tx,
        );
        return;
    }
    if let MenuTarget::Other(other) = &target
        && other.downcast_ref::<ArchiveMembersTarget>().is_some()
    {
        crate::preview::focus_archive_tree(app, tx);
        match &*action {
            "extract" => crate::archive::members::extract_here(app, tx),
            "extract-to" => crate::archive::members::extract_to(app),
            _ => {}
        }
        return;
    }
    if crate::custom_actions::is_menu_action(&action) {
        crate::file_providers::clear_menu(app);
        app.menu.send_to.clear();
        crate::custom_actions::activate_menu_action(app, &action);
        return;
    }
    if send_to::is_action(&action) {
        crate::file_providers::clear_menu(app);
        send_to::activate(app, &action);
        return;
    }
    if templates::is_action(&action) {
        crate::file_providers::clear_menu(app);
        app.menu.send_to.clear();
        templates::activate(app, &action, tx);
        return;
    }
    if crate::file_providers::menus::is_provider_action(&action) {
        app.menu.send_to.clear();
        crate::file_providers::activate_menu_action(app, &action, tx);
        return;
    }
    crate::file_providers::clear_menu(app);
    app.menu.send_to.clear();
    let depth = app.menu.depth();
    let on = match target.entry() {
        Some(id) => On::Row((depth, id)),
        None => On::Column(depth),
    };
    commands::run(app, &action, on, tx);
}

/// GTK's 310 px floor on its native file menus, less the menu's 8 px padding on each side.
const MENU_ROWS_MIN_WIDTH: f32 = 294.0;

fn min_width(look: &strata_kit::look::Look) -> f32 {
    let scale = strata_kit::typography::factor(look.kit.ty.ui_compact.size);
    (MENU_ROWS_MIN_WIDTH * scale).round()
}

fn dismissed(app: &mut App, target: MenuTarget, tx: &mut Tx) {
    app.menu.closing_at = Some(tx.clock());
    crate::file_providers::clear_menu(app);
    app.menu.send_to.clear();
    if let MenuTarget::Other(other) = &target
        && let Some(preview_target) = other.downcast_ref::<PreviewTextTarget>()
    {
        crate::preview::dismiss_text_menu(
            app,
            &PreviewTextMenuOutcome {
                stamp: preview_target.stamp,
                focus_key: preview_target.focus_key,
                selected: preview_target.selected.as_deref(),
                restore: preview_target.restore.as_ref(),
            },
            tx,
        );
    } else if let MenuTarget::Other(other) = &target
        && other.downcast_ref::<ArchiveMembersTarget>().is_some()
    {
        crate::preview::focus_archive_tree(app, tx);
    }
}

/// The menu's element, with its surfaces in the layer while it is open.
fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let preview_text = is_preview_text_menu(app);
    let mut menu = ContextMenu::new(
        "menu",
        |app: &App| &app.menu.state,
        |app: &mut App| &mut app.menu.state,
    )
    .name(app.menu.name())
    .keeps_text_selection(preview_text)
    .on_intent(chosen)
    .on_dismiss_tx(dismissed);
    if !app.browser.is_chooser_mode() && !preview_text {
        menu = menu
            .min_width(min_width(&app.look))
            .full_width_separators(true);
    }
    Some(menu.build(app, &app.look, frame.layer))
}

impl Part for Menu {
    const PLACE: Place<App> = Place::Overlays(build);

    const COMMANDS: &'static [Action<App>] = crate::window_keys::COMMANDS;

    fn keyboard(app: &App) -> Option<Holds> {
        (app.menu.state.is_open() || app.menu.field.is_open()).then_some(Holds::Menu)
    }

    fn new(setup: &Setup<'_>) -> Self {
        let later = setup.later.downgrade();
        let watch = crate::removable::watch_removable_destinations(move || {
            if let Some(later) = later.upgrade() {
                later.then(|app: &mut App, _| refresh_send_to_devices(app));
                crate::host::queues::wake_pending();
            }
        });
        Self {
            state: ContextMenuState::default(),
            depth: 0,
            provider_slot: 0,
            send_to: send_to::OpenSendTo::default(),
            templates: templates::OpenTemplates::default(),
            catalog: strata_desktop::services::templates::shared(),
            _removable_watch: Some(watch),
            name: String::new(),
            field: field::FieldMenu::default(),
            closing_at: None,
        }
    }

    fn tab_hidden(app: &mut App, _: &mut Tx) {
        // The wait that would reveal it belongs to the window, which has moved to another tab.
        app.menu.state.reveal();
    }
}

fn refresh_send_to_devices(app: &mut App) -> bool {
    if !app.menu.state.is_open() {
        app.menu.send_to.clear();
        return false;
    }
    let preferences = shell::preferences(app).clone();
    if !app.menu.send_to.refresh_devices(&preferences) {
        return false;
    }
    let Some(mut model) = app.menu.state.model().cloned() else {
        return false;
    };
    app.menu.send_to.splice(&mut model);
    app.menu.state.update_model(model);
    true
}

impl Menu {
    fn show(&mut self, depth: usize, opening: Opening, at: Point) {
        self.depth = depth;
        self.provider_slot = opening.provider_slot;
        self.name = opening.name;
        self.closing_at = None;
        self.state.open(opening.target, at, opening.model);
    }

    fn show_other(&mut self, name: String, target: MenuTarget, at: Point, model: MenuModel) {
        self.name = name;
        self.closing_at = None;
        self.state.open(target, at, model);
    }

    /// Whether a context menu is open or closing on `clock` while focus returns to its opener.
    pub(crate) fn holds_focus(&self, clock: f64) -> bool {
        self.state.is_open() || self.closing_at == Some(clock) || self.field.holds_focus(clock)
    }

    pub(crate) fn depth(&self) -> usize {
        self.depth
    }

    pub(crate) fn provider_slot(&self) -> usize {
        self.provider_slot
    }

    pub(crate) fn state_and_send_to_mut(
        &mut self,
    ) -> (&mut ContextMenuState, &mut send_to::OpenSendTo) {
        (&mut self.state, &mut self.send_to)
    }

    fn name(&self) -> &str {
        &self.name
    }
}

/// Which map's hints a menu shows, as the keymap in force when it opens says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hints {
    typing: bool,
    tenxer: bool,
}

impl Hints {
    pub(crate) fn of(settings: &strata_desktop::settings::Preferences) -> Self {
        Self {
            typing: settings.type_to_search && !settings.tenxer_mode,
            tenxer: settings.tenxer_mode,
        }
    }

    /// The default map's hints, with "Type to search" on or off.
    #[cfg(test)]
    pub(crate) const fn default_map(typing: bool) -> Self {
        Self {
            typing,
            tenxer: false,
        }
    }

    #[cfg(test)]
    pub(crate) const TENXER: Self = Self {
        typing: false,
        tenxer: true,
    };
}

/// What a row hints in 10xer mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TenxerHint {
    /// The default map's hint.
    Same,
    /// Another command's keys: 10xer's verb for the row.
    Keys(Shown),
    /// None: the row's command has no key of its own there.
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: IconName,
    hint: Option<Shown>,
    typed: Option<Command>,
    tenxer: TenxerHint,
}

const fn row(id: &'static str, label: &'static str, icon: IconName) -> Row {
    Row {
        id,
        label,
        icon,
        hint: None,
        typed: None,
        tenxer: TenxerHint::Same,
    }
}

/// Whether every key the default map binds to `command` types.
fn types(command: Command) -> bool {
    let bindings = command.bindings_in(Map::Default);
    bindings.iter().all(|binding| binding.is_typed())
}

impl Row {
    const fn hint(mut self, keys: Shown) -> Self {
        self.hint = Some(keys);
        self
    }

    /// The hint of `command`, whose keys "Type to search" may take. 10xer mode shows none.
    const fn typed_hint(mut self, command: Command) -> Self {
        self.hint = Some(command.shown());
        self.typed = Some(command);
        self.tenxer = TenxerHint::Hidden;
        self
    }

    /// 10xer mode's hint for the row: `keys`.
    const fn tenxer_hint(mut self, keys: Shown) -> Self {
        self.tenxer = TenxerHint::Keys(keys);
        self
    }

    /// No hint in 10xer mode.
    const fn no_tenxer_hint(mut self) -> Self {
        self.tenxer = TenxerHint::Hidden;
        self
    }

    fn hinted(&self, hints: Hints) -> Option<Shown> {
        if !hints.tenxer {
            let taken = hints.typing && self.typed.is_some_and(types);
            return self.hint.filter(|_| !taken);
        }
        match self.tenxer {
            TenxerHint::Same => self.hint,
            TenxerHint::Keys(keys) => Some(keys),
            TenxerHint::Hidden => None,
        }
    }

    fn hint_label(&self, typing: Hints) -> Option<String> {
        let shown = self.hinted(typing)?;
        let label = keys::label(&Keys::One(shown));
        (!label.is_empty()).then_some(label)
    }

    fn item(&self, typing: Hints) -> Item {
        let item = Item::new(self.id, tr(self.label)).icon(self.icon);
        match self.hint_label(typing) {
            Some(label) => item.shortcut(label),
            None => item,
        }
    }
}

pub(crate) const NEW_FOLDER: Row =
    row("new-folder", "New Folder", IconName::FolderPlus).hint(key::NEW_FOLDER.shown());
pub(crate) const NEW_FILE: Row = row("new-file", "New File", IconName::FilePlus);
/// Takes New File's place while templates are stored (`templates.rs`).
const NEW_FILE_FROM: Row = row("new-file-from", NEW_FILE.label, NEW_FILE.icon);
/// Runs New File from that submenu.
const BLANK_FILE: Row = row(NEW_FILE.id, "new_file.blank", IconName::FilePlus);
pub(crate) const GROUP: Row = row("group", "New Folder with Selection", IconName::FolderPlus);
pub(crate) const OPEN: Row = row("open", "Open", IconName::Open).hint(key::ENTER.shown());
pub(crate) const OPEN_WITH: Row = row("open-with", "Open With…", IconName::AppWindow);
pub(crate) const PREVIEW: Row =
    row("preview", "Quick preview", IconName::Eye).hint(key::PREVIEW.shown());
/// Chooser menus hide Quick preview's 10xer hint because `i` is refused in choosers.
pub(crate) const CHOOSER_PREVIEW: Row = PREVIEW.no_tenxer_hint();
pub(crate) const OPEN_FILE_LOCATION: Row = row(
    "open-file-location",
    "Open file location",
    IconName::FolderOpen,
);
pub(crate) const RUN: Row = row("run", "Run", IconName::Play);
pub(crate) const TERMINAL: Row = row("terminal", "Open in Terminal", IconName::Terminal)
    .hint(key::TERMINAL.shown())
    .no_tenxer_hint();
pub(crate) const OPEN_IN: Row = row("open-in", "Open in…", IconName::Open);
pub(crate) const NEW_TAB: Row =
    row("open-in-tab", "New Tab", IconName::Plus).hint(key::OPEN_IN_NEW_TAB.shown());
/// No hint: Ctrl+Enter opens the focused entry, not the pane's folder.
pub(crate) const FOLDER_NEW_TAB: Row = row("open-in-tab", "Open in New Tab", IconName::Plus);
pub(crate) const OPEN_AS_ADMINISTRATOR: Row = row(
    "open-as-administrator",
    "Open as Administrator",
    IconName::Unlock,
);
pub(crate) const NEW_WINDOW: Row =
    row("open-in-window", "New Window", IconName::AppWindow).hint(key::OPEN_IN_NEW_WINDOW.shown());
pub(crate) const RESTORE: Row =
    row("restore", "Restore", IconName::Undo).tenxer_hint(key::RESTORE.shown());
pub(crate) const RESTORE_ITEMS: Row =
    row("restore", "Restore items", IconName::Undo).tenxer_hint(key::RESTORE.shown());
pub(crate) const REMOVE_FROM_RECENT: Row =
    row("remove-from-recent", "Remove from Recent", IconName::Recent);
pub(crate) const EXTRACT_MENU: Row = row("extract-menu", "Extract to…", IconName::FolderArchive);
pub(crate) const EXTRACT: Row = row("extract", "Extract here", IconName::Extract);
pub(crate) const EXTRACT_DELETE: Row =
    row("extract-delete", "Extract here and delete", IconName::Trash);
pub(crate) const EXTRACT_TO_FOLDER: Row =
    row("extract-to", "Extract to folder…", IconName::FolderInput);
pub(crate) const EXTRACT_TO_FOLDER_DELETE: Row = row(
    "extract-to-delete",
    "Extract to folder and delete…",
    IconName::Trash,
);
/// The preview's menu for picked members, which never touches the archive itself.
pub(crate) const EXTRACT_TO: Row = row("extract-to", "Extract to…", IconName::FolderArchive);
pub(crate) const CUT: Row = row("cut", "Cut", IconName::Cut)
    .hint(key::CUT.shown())
    .tenxer_hint(key::YANK_CUT.shown());
pub(crate) const COPY: Row = row("copy", "Copy", IconName::Copy)
    .hint(key::COPY.shown())
    .tenxer_hint(key::YANK.shown());
const ADD_TO_SHELF: Row = row("add-to-shelf", "Add to shelf", IconName::PackagePlus)
    .hint(key::ADD_TO_SHELF.shown())
    .no_tenxer_hint();
pub(crate) const DUPLICATE: Row = row("duplicate", "Duplicate", IconName::CopyPlus)
    .hint(key::DUPLICATE.shown())
    .no_tenxer_hint();
pub(crate) const RENAME: Row = row("rename", "Rename", IconName::Rename)
    .hint(key::RENAME.shown())
    .tenxer_hint(key::RENAME.alternate(0).shown());
pub(crate) const MOVE_TO: Row =
    row("move-to", "Move to…", IconName::FolderInput).tenxer_hint(key::MOVE_TO.shown());
pub(crate) const COPY_TO: Row =
    row("copy-to", "Copy to…", IconName::FolderOutput).tenxer_hint(key::COPY_TO.shown());
pub(crate) const SEND_TO: Row = row("send-to", "Send to…", IconName::Send);
pub(crate) const COMPRESS: Row = row("compress", "Compress…", IconName::PackagePlus);
pub(crate) const PIN: Row = row("pin", "Pin to sidebar", IconName::Pin).typed_hint(key::PIN);
pub(crate) const CUSTOMIZE: Row = row("customize", "Customize…", IconName::Palette);
pub(crate) const COPY_PATH: Row =
    row("copy-path", "Copy path", IconName::Route).typed_hint(key::COPY_PATH);
pub(crate) const COPY_NAME: Row = row("copy-name", "Copy name", IconName::FileType);
pub(crate) const COPY_PATHS: Row =
    row("copy-paths", "Copy paths", IconName::Route).typed_hint(key::COPY_PATH);
pub(crate) const COPY_NAMES: Row = row("copy-names", "Copy names", IconName::FileType);
pub(crate) const PROPERTIES: Row =
    row("properties", "Properties", IconName::Properties).hint(key::PROPERTIES.shown());
/// The background menu's Properties shows no hint (`ContextHint::None` in `folder_menu.rs`).
pub(crate) const FOLDER_PROPERTIES: Row = row("properties", "Properties", IconName::Properties);
pub(crate) const TRASH: Row = row("trash", "Move to Trash", IconName::Trash)
    .hint(key::MOVE_TO_TRASH.shown())
    .tenxer_hint(key::MOVE_TO_TRASH.alternate(0).shown());
pub(crate) const TRASH_DELETE: Row = row("delete", "Permanently delete", IconName::CircleX)
    .hint(key::MOVE_TO_TRASH.shown())
    .tenxer_hint(key::MOVE_TO_TRASH.alternate(0).shown());
pub(crate) const DELETE: Row = row("delete", "Permanently delete", IconName::CircleX)
    .hint(key::DELETE_PERMANENTLY.shown())
    .tenxer_hint(key::DELETE_PERMANENTLY.alternate(0).shown());
pub(crate) const DELETE_WITHOUT_TRASH: Row =
    row("delete", "Delete without Trash", IconName::CircleX)
        .hint(key::DELETE_PERMANENTLY.shown())
        .tenxer_hint(key::DELETE_PERMANENTLY.alternate(0).shown());
pub(crate) const PASTE: Row = row("paste", "Paste", IconName::Paste)
    .hint(key::PASTE.shown())
    .tenxer_hint(key::PASTE_KEEP_BOTH.shown());
pub(crate) const PASTE_AS_SYMLINK: Row =
    row("paste-as-symlink", "Paste as Symlink", IconName::Symlink);
pub(crate) const SELECT_ALL: Row =
    row("select-all", "Select All", IconName::ListChecks).hint(key::SELECT_ALL.shown());
pub(crate) const REFRESH: Row =
    row("refresh", "Refresh", IconName::Refresh).hint(key::REFRESH.shown());
/// The hidden-files rows show the primary key alone: `HIDDEN_FILES.alternate(0)`.
pub(crate) const SHOW_HIDDEN: Row = row("hidden", "Show Hidden Files", IconName::EyeOff)
    .hint(key::HIDDEN_FILES.alternate(0).shown());
pub(crate) const HIDE_HIDDEN: Row =
    row("hidden", "Hide Hidden Files", IconName::Eye).hint(key::HIDDEN_FILES.alternate(0).shown());

#[cfg(test)]
const ROWS: &[Row] = &[
    NEW_FOLDER,
    NEW_FILE,
    NEW_FILE_FROM,
    BLANK_FILE,
    GROUP,
    OPEN,
    OPEN_WITH,
    PREVIEW,
    CHOOSER_PREVIEW,
    OPEN_FILE_LOCATION,
    RUN,
    TERMINAL,
    OPEN_IN,
    NEW_TAB,
    FOLDER_NEW_TAB,
    OPEN_AS_ADMINISTRATOR,
    NEW_WINDOW,
    RESTORE,
    RESTORE_ITEMS,
    REMOVE_FROM_RECENT,
    EXTRACT_MENU,
    EXTRACT,
    EXTRACT_DELETE,
    EXTRACT_TO_FOLDER,
    EXTRACT_TO_FOLDER_DELETE,
    EXTRACT_TO,
    CUT,
    COPY,
    ADD_TO_SHELF,
    DUPLICATE,
    RENAME,
    MOVE_TO,
    COPY_TO,
    SEND_TO,
    COMPRESS,
    PIN,
    CUSTOMIZE,
    COPY_PATH,
    COPY_NAME,
    COPY_PATHS,
    COPY_NAMES,
    PROPERTIES,
    TRASH,
    TRASH_DELETE,
    DELETE,
    DELETE_WITHOUT_TRASH,
    PASTE,
    PASTE_AS_SYMLINK,
    SELECT_ALL,
    REFRESH,
    SHOW_HIDDEN,
    HIDE_HIDDEN,
    FOLDER_PROPERTIES,
];

/// What an entry's menu is built from.
pub(crate) struct EntryTarget<'a> {
    /// The entry under the pointer.
    pub(crate) entry: &'a FileEntry,
    pub(crate) entries: &'a [FileEntry],
    /// The folder the pane is showing, when open.
    pub(crate) folder: Option<&'a Location>,
    /// Whether a filter or search is active in the entry's column.
    pub(crate) filtering: bool,
    /// Whether plain creation and grouping apply in the pane (`can_create_in_pane`).
    pub(crate) can_create: bool,
    /// Whether a folder that takes no changes holds any of the entries.
    pub(crate) read_only: bool,
    /// Whether the pane's folder can be trashed from and deleted from, where GIO says.
    pub(crate) can_trash: Option<bool>,
    pub(crate) can_delete: Option<bool>,
    /// Whether the shelf would take any of the entries.
    pub(crate) can_stage: bool,
    /// Whether this single entry is a restorable interrupted-operation leftover.
    pub(crate) restorable_leftover: bool,
    /// Whether the target folder can be pinned to the sidebar.
    pub(crate) pin_state: PinState,
    /// "Type to search" takes plain keys, so their hints are hidden; 10xer mode has its own.
    pub(crate) typing: Hints,
}

impl EntryTarget<'_> {
    fn selected(&self) -> &[FileEntry] {
        target_entries(self.entries, self.entry)
    }

    fn in_trash(&self) -> bool {
        self.folder.is_some_and(paths::is_trash) || paths::is_trash(&self.entry.location)
    }

    fn in_recent(&self) -> bool {
        self.folder.is_some_and(Location::is_recent_location)
    }

    fn recent_removable(&self) -> bool {
        self.in_recent()
            && !self.entries.is_empty()
            && self.entries.iter().all(|entry| entry.recent_uri.is_some())
    }

    fn removable(&self) -> bool {
        !self.read_only
            && self
                .selected()
                .iter()
                .all(|entry| paths::can_remove(&entry.location))
    }

    fn any_administrator(&self) -> bool {
        self.selected()
            .iter()
            .any(|entry| entry.location.is_administrator())
    }

    fn can_compress(&self) -> bool {
        self.selected()
            .iter()
            .all(|entry| entry.location.native_path().is_some())
    }

    fn shows_file_location(&self) -> bool {
        if self.in_trash() || self.entry.is_directory() {
            return false;
        }
        let Some(parent) = self.entry.location.parent() else {
            return false;
        };
        let in_different_folder = self.folder.is_some_and(|folder| folder != &parent);
        self.filtering || in_different_folder
    }
}

fn target_entries<'a>(entries: &'a [FileEntry], fallback: &'a FileEntry) -> &'a [FileEntry] {
    if entries.is_empty() {
        std::slice::from_ref(fallback)
    } else {
        entries
    }
}

pub(crate) fn compact_path(location: &Location) -> String {
    let Some(path) = location.native_path() else {
        return location.display_path();
    };
    let home = glib::home_dir();
    if path == home {
        return "~".to_owned();
    }
    match path.strip_prefix(&home) {
        Ok(below) => format!("~/{}", below.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

fn summary(entries: &[FileEntry]) -> String {
    const MAX_CHARS: usize = 30;
    let first: Vec<&str> = entries
        .iter()
        .take(3)
        .map(|entry| entry.display_name.as_str())
        .collect();
    let mut names = first.join(", ");
    if entries.len() > 3 {
        names.push_str(", …");
    }
    if names.chars().count() > MAX_CHARS {
        names = names.chars().take(MAX_CHARS - 1).collect();
        names.push('…');
    }
    names
}

fn can_restore(entries: &[FileEntry]) -> bool {
    !entries.is_empty()
        && entries
            .iter()
            .all(|entry| paths::is_trash_item(&entry.location))
}

fn section(rows: &[(Row, bool)], typing: Hints) -> Section {
    let shown = rows.iter().filter(|(_, shown)| *shown);
    Section::new(shown.map(|(row, _)| row.item(typing)))
}

fn open_in(typing: Hints) -> Item {
    let children = Section::new([NEW_TAB.item(typing), NEW_WINDOW.item(typing)]);
    Item::submenu(OPEN_IN.id, tr(OPEN_IN.label), [children]).icon(OPEN_IN.icon)
}

/// A chosen folder takes one archive at a time.
fn extract_menu(target: &EntryTarget<'_>) -> Item {
    let one = target.selected().len() == 1;
    let deletable = target.removable() && !target.in_trash() && target.can_delete != Some(false);
    let rows = [
        [(EXTRACT, true), (EXTRACT_TO_FOLDER, one)],
        [
            (EXTRACT_DELETE, deletable),
            (EXTRACT_TO_FOLDER_DELETE, deletable && one),
        ],
    ];
    let sections = rows.map(|rows| section(&rows, target.typing));
    Item::submenu(EXTRACT_MENU.id, tr(EXTRACT_MENU.label), sections).icon(EXTRACT_MENU.icon)
}

struct DeleteSpec<'a> {
    in_trash: bool,
    entries: &'a [FileEntry],
    can_trash: Option<bool>,
    can_delete: Option<bool>,
    typing: Hints,
}

fn delete_items(spec: &DeleteSpec<'_>) -> Vec<Item> {
    let removable = spec
        .entries
        .iter()
        .all(|entry| paths::can_remove(&entry.location));
    let any_admin = spec
        .entries
        .iter()
        .any(|entry| entry.location.is_administrator());
    let mut rows = Vec::new();
    if spec.in_trash {
        if removable {
            rows.push(TRASH_DELETE.item(spec.typing).danger(true));
        }
        return rows;
    }
    if removable && !any_admin && crate::trash::offers_trash(spec.can_trash, spec.entries) {
        rows.push(TRASH.item(spec.typing));
    }
    if spec.can_delete.unwrap_or(true) {
        let row = match crate::trash::deletion_reach(spec.entries) {
            crate::trash::Reach::Remote => DELETE_WITHOUT_TRASH,
            crate::trash::Reach::Local => DELETE,
        };
        rows.push(row.item(spec.typing).danger(true));
    }
    rows
}

fn delete_rows(target: &EntryTarget<'_>) -> Section {
    if target.read_only {
        return Section::default();
    }
    Section::new(delete_items(&DeleteSpec {
        in_trash: target.in_trash(),
        entries: target.selected(),
        can_trash: target.can_trash,
        can_delete: target.can_delete,
        typing: target.typing,
    }))
}

fn creation(target: &EntryTarget<'_>) -> Section {
    if !target.can_create {
        return Section::default();
    }
    Section::new([NEW_FOLDER.item(target.typing), NEW_FILE.item(target.typing)])
}

fn transfer_rows(target: &EntryTarget<'_>, removable: bool) -> Section {
    section(
        &[
            (MOVE_TO, removable),
            (COPY_TO, true),
            (ADD_TO_SHELF, target.can_stage),
        ],
        target.typing,
    )
}

fn organize_rows(target: &EntryTarget<'_>) -> Section {
    let (entry, typing) = (target.entry, target.typing);
    let in_trash = target.in_trash();
    let mut rows = Vec::new();
    let show_pin = entry.is_directory()
        && !in_trash
        && !paths::is_trash(&entry.location)
        && !entry.location.is_recent_location();
    if show_pin {
        rows.push(
            PIN.item(typing)
                .enabled(target.pin_state == PinState::Available),
        );
    }
    let show_customize = !in_trash && entry.location.native_path().is_some();
    rows.extend(
        section(
            &[
                (CUSTOMIZE, show_customize),
                (COPY_PATH, true),
                (COPY_NAME, true),
                (PROPERTIES, true),
            ],
            typing,
        )
        .items,
    );
    Section::new(rows)
}

/// One entry's menu: `SingleOpenOptions` and `SingleEditOptions`.
fn single(target: &EntryTarget<'_>) -> MenuModel {
    let (entry, typing) = (target.entry, target.typing);
    let in_trash = target.in_trash();
    let removable = target.removable();
    let folder = entry.is_directory();
    let mut open = section(
        &[
            (OPEN, true),
            (OPEN_WITH, !target.any_administrator()),
            (PREVIEW, crate::preview::entry_supports_quick_preview(entry)),
            (OPEN_FILE_LOCATION, target.shows_file_location()),
            (RUN, !in_trash && crate::run::runs(entry)),
            (
                TERMINAL,
                folder && crate::terminal::can_open(&entry.location),
            ),
        ],
        typing,
    );
    if folder {
        open.items.push(open_in(typing));
    }
    if can_restore(target.entries) || target.restorable_leftover {
        open.items.push(RESTORE.item(typing));
    }
    if target.recent_removable() {
        open.items.push(REMOVE_FROM_RECENT.item(typing));
    }
    if ArchiveFormat::for_entry(entry).is_some() {
        open.items.push(extract_menu(target));
    }
    MenuModel::new()
        .header_line(entry.display_name.clone())
        .header_line(compact_path(&entry.location))
        .section(creation(target))
        .section(section(&[(GROUP, target.can_create && removable)], typing))
        .section(open)
        .section(Section::default())
        .section(section(
            &[
                (CUT, removable),
                (COPY, true),
                (DUPLICATE, !target.read_only),
                (
                    RENAME,
                    !in_trash && !paths::is_trash(&entry.location) && !target.read_only,
                ),
            ],
            typing,
        ))
        .section(transfer_rows(target, removable))
        .section(section(&[(COMPRESS, target.can_compress())], typing))
        .section(organize_rows(target))
        .section(delete_rows(target))
}

/// Several entries' menu: `MultipleOpenOptions` and `MultipleEditOptions`.
fn several(target: &EntryTarget<'_>) -> MenuModel {
    let typing = target.typing;
    let removable = target.removable();
    let heading = rust_i18n::t!(
        "%{items} selected",
        items = count("items", target.entries.len())
    );
    let mut open = Section::default();
    if !target.any_administrator() {
        // Open With's lookup enables Open when one default application, or the portal, takes them all.
        open.items = vec![OPEN.item(typing).enabled(false), OPEN_WITH.item(typing)];
    }
    if target.entries.iter().any(FileEntry::is_directory) {
        open.items.push(open_in(typing));
    }
    if can_restore(target.entries) {
        open.items.push(RESTORE_ITEMS.item(typing));
    }
    if target.recent_removable() {
        open.items.push(REMOVE_FROM_RECENT.item(typing));
    }
    if crate::archive::extractable(target.entries).is_ok() {
        open.items.push(extract_menu(target));
    }
    MenuModel::new()
        .header_line(heading)
        .header_line(summary(target.entries))
        .section(creation(target))
        .section(section(&[(GROUP, target.can_create && removable)], typing))
        .section(open)
        .section(Section::default())
        .section(section(
            &[
                (CUT, removable),
                (COPY, true),
                (DUPLICATE, !target.read_only),
            ],
            typing,
        ))
        .section(transfer_rows(target, removable))
        .section(section(&[(COMPRESS, target.can_compress())], typing))
        .section(section(
            &[(COPY_PATHS, true), (COPY_NAMES, true), (PROPERTIES, true)],
            typing,
        ))
        .section(delete_rows(target))
}

fn disconnected_entry_menu(
    entry: &FileEntry,
    entries: &[FileEntry],
    typing: Hints,
    id: EntryId,
) -> Opening {
    let model = if entries.len() > 1 {
        let heading = rust_i18n::t!("%{items} selected", items = count("items", entries.len()));
        MenuModel::new()
            .header_line(heading)
            .header_line(summary(entries))
            .section(section(&[(COPY_PATHS, true), (COPY_NAMES, true)], typing))
    } else {
        MenuModel::new()
            .header_line(entry.display_name.clone())
            .header_line(compact_path(&entry.location))
            .section(section(&[(COPY_PATH, true), (COPY_NAME, true)], typing))
    };
    Opening {
        name: entry.display_name.clone(),
        target: MenuTarget::Entry(id),
        model,
        custom_slot: None,
        provider_slot: 0,
        provider_paths: None,
        send_to_sources: None,
        background: false,
    }
}

fn disconnected_folder_menu(location: &Location, hidden_shown: bool, typing: Hints) -> Opening {
    let hidden = if hidden_shown {
        HIDE_HIDDEN
    } else {
        SHOW_HIDDEN
    };
    let model = MenuModel::new().section(Section::new([REFRESH.item(typing), hidden.item(typing)]));
    Opening {
        name: location.display_name(),
        target: MenuTarget::Background,
        model,
        custom_slot: None,
        provider_slot: 0,
        provider_paths: None,
        send_to_sources: None,
        background: true,
    }
}

/// The menu of the entry under the pointer, or of the selection it is part of.
pub(crate) fn entry(target: &EntryTarget<'_>) -> MenuModel {
    if target.entries.len() > 1 {
        several(target)
    } else {
        single(target)
    }
}

/// What a pane's background menu is built from.
pub(crate) struct FolderTarget<'a> {
    pub(crate) location: &'a Location,
    /// The folder lists something: Select All has entries to select.
    pub(crate) has_entries: bool,
    pub(crate) can_create: bool,
    pub(crate) can_paste: bool,
    pub(crate) can_paste_symlink: bool,
    pub(crate) can_open_terminal: bool,
    pub(crate) hidden_shown: bool,
    pub(crate) administrator_access: bool,
    pub(crate) typing: Hints,
}

pub(crate) fn folder(target: &FolderTarget<'_>) -> MenuModel {
    let typing = target.typing;
    let location = target.location;
    let directory_actions = !paths::is_trash(location) && !location.is_recent_location();
    let hidden = if target.hidden_shown {
        HIDE_HIDDEN
    } else {
        SHOW_HIDDEN
    };
    let create = if directory_actions {
        let mut create = section(
            &[
                (NEW_FOLDER, target.can_create),
                (NEW_FILE, target.can_create),
            ],
            typing,
        );
        create.items.extend([
            PASTE.item(typing).enabled(target.can_paste),
            PASTE_AS_SYMLINK
                .item(typing)
                .enabled(target.can_paste_symlink && location.native_path().is_some()),
        ]);
        create
    } else {
        Section::default()
    };
    let open = if directory_actions {
        let mut items = Vec::new();
        if !location.is_administrator() {
            items.push(OPEN_WITH.item(typing));
        }
        items.push(TERMINAL.item(typing).enabled(target.can_open_terminal));
        items.push(FOLDER_NEW_TAB.item(typing));
        if target.administrator_access
            && location.native_path().is_some()
            && !location.is_administrator()
        {
            items.push(OPEN_AS_ADMINISTRATOR.item(typing));
        }
        Section::new(items)
    } else {
        Section::default()
    };
    MenuModel::new()
        .section(create)
        .section(open)
        .section(Section::default())
        .section(Section::new([
            SELECT_ALL.item(typing).enabled(target.has_entries),
            REFRESH.item(typing),
            hidden.item(typing),
        ]))
        .section(section(
            &[
                (
                    CUSTOMIZE,
                    directory_actions && location.native_path().is_some(),
                ),
                (FOLDER_PROPERTIES, !location.is_recent_location()),
            ],
            typing,
        ))
}

#[cfg(test)]
mod tests;
