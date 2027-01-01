// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

#[cfg(test)]
use crate::services::{
    ArchiveFormat, CreateDirectoryRequest, CreateFileRequest, DeleteRequest, DirectoryRequest,
    DirectoryStamp, MoveRecord, NameMode, OperationEvent, PasteItem, PasteRequest,
    PlaceEntryRequest, RenameRecord, RenameRequest, RestoreRequest, RestoreSource,
    RestoreTrashItem, TransferConflict, UndoMergeRequest, UndoMoveItem, UndoRenameRequest,
    validate_basename,
};
use crate::{
    app::navigation::{EntryInsertion, EntrySplice, NavigationState},
    model::{FileEntry, Location, SortDirection, SortKey, ViewPreferences},
    services::{
        DirectoryChange, FileSource, ItemIdentity, LoadHandle, LocationValidationError, MountToken,
        OperationProvider, OperationRequestId, PasswordFailure, RequestId, TransferReport,
    },
};

pub use crate::app::navigation::{ColumnEntryCounts, CursorToggle, VisualKind, VisualRange};

mod deferred;
mod directory_changes;
mod folder_sorts;
mod freshness;
mod leftovers;
mod live_changes;
mod loading;
mod navigation_lifecycle;
mod operation_events;
mod operation_updates;
mod publication;
mod remote;
mod sorting;

mod activation;
mod columns;
mod entries;
mod file_operations;
mod listing;
mod location_input;
mod metadata_fills;
mod navigate;
mod operation_start;
mod refresh;
mod replay;
mod selection;
mod sort_settings;
mod undo;

use folder_sorts::SortOrigin;
pub use freshness::{FreshnessInput, Presence, VisibleDepths};
pub use location_input::{
    ParsedLocationInput, UNSUPPORTED_HOME_SHORTHAND, is_path_like_input, parse_location_input,
    typed_location_uri,
};
#[cfg(test)]
use location_input::{location_from_input_with_home, parse_location_input_with_home};
pub use operation_start::{folder_destination_texts, trash_destination_texts};
use publication::{PublicationPlan, PublishTerminal, StagedPublish};
#[cfg(test)]
use refresh::deletion_parent_location;
use remote::RemoteState;
#[cfg(test)]
use undo::{
    MAX_UNDO_HISTORY, PENDING_UNDO, UndoState, claim_pending_undo, claim_replay, finish_undo,
    peek_replay, pending_redo_entry, pending_undo_entry, retain_replay_locations,
    retain_replay_merge_items, retain_replay_move_items, undo_move_parents,
};
use undo::{
    MergeUndoState, UndoEntry, completed_replay_items, finish_replay, mark_replay_item_completed,
    move_records, moved_target, push_background_undo, push_pending_redo, push_pending_undo,
    push_regenerated_undo, record_replaced_originals, retain_merge_records,
};

const MAX_DIRECTORY_ENTRIES: usize = 250_000;
const DIRECTORY_LOAD_TIME_BUDGET: Duration = Duration::from_secs(10);

const NATIVE_DIRECTORY_BATCH_SIZE: usize = 512;
const REMOTE_DIRECTORY_BATCH_SIZE: usize = 128;

const PEEK_MAX_ENTRIES: usize = 64;
const PEEK_TIME_BUDGET: Duration = Duration::from_secs(3);

#[derive(Clone)]
enum LoadSelection {
    Nothing,
    FirstEntry,
    Target(Vec<Location>),
    /// Selected if it is listed, otherwise near `fallback_position` or the first visible entry; never revealed.
    Prefer {
        location: Location,
        fallback_position: Option<usize>,
    },
}

fn load_selection(select_first: bool) -> LoadSelection {
    if select_first {
        LoadSelection::FirstEntry
    } else {
        LoadSelection::Nothing
    }
}

fn select_on_load(state: &mut NavigationState, depth: usize, selection: LoadSelection) {
    match selection {
        LoadSelection::FirstEntry => state.select_first_on_load(depth),
        LoadSelection::Target(targets) => state.select_locations_on_load(depth, targets),
        LoadSelection::Prefer {
            location,
            fallback_position: Some(fallback_position),
        } => state.prefer_location_or_position_on_load(depth, location, fallback_position),
        LoadSelection::Prefer {
            location,
            fallback_position: None,
        } => state.prefer_location_on_load(depth, location),
        LoadSelection::Nothing => {}
    }
}

#[derive(Clone, Debug)]
pub struct BrowserColumnSnapshot {
    pub location: Location,
    pub count: usize,
    pub selected_positions: Vec<usize>,
    pub loading: bool,
    pub error: Option<String>,
    /// Offered beside `error` when only permissions kept the user out.
    pub administrator: Option<Location>,
    pub truncated: bool,
    pub reveal_pending: bool,
    pub not_responding: bool,
    pub disconnected: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectionUpdate {
    All,
    Positions(Vec<usize>),
}

#[derive(Clone, Debug)]
pub enum BrowserEvent {
    NavigationStarting {
        history: bool,
    },
    ColumnReloading {
        depth: usize,
    },
    Reset,
    ColumnsTruncated {
        len: usize,
        /// A sibling's `ColumnAdded` at `len` follows immediately.
        replacing: bool,
    },
    ColumnAdded {
        depth: usize,
        location: Location,
    },
    /// Existing directories moved; retain the unaffected views and current focus.
    ColumnsRelocated {
        from_depth: usize,
    },
    EntriesInserted {
        depth: usize,
        insertions: Vec<EntryInsertion>,
    },
    EntriesReplaced {
        depth: usize,
        count: usize,
    },
    EntriesPublished {
        depth: usize,
        position: usize,
        count: usize,
    },
    SortingStarted {
        depth: usize,
    },
    SortingFinished {
        depth: usize,
    },
    EntriesSpliced {
        depth: usize,
        splices: Vec<EntrySplice>,
    },
    /// Refreshed entries for already-rendered rows; the order never changes here.
    MetadataFilled {
        depth: usize,
        updates: Vec<(usize, Arc<FileEntry>)>,
    },
    /// Re-admit viewport metadata without replacing rows or clearing their last displayed count.
    FolderCountsInvalidated,
    ColumnReloaded {
        depth: usize,
    },
    ColumnRefreshing {
        depth: usize,
    },
    ColumnNotResponding {
        depth: usize,
        not_responding: bool,
    },
    ColumnDisconnected {
        depth: usize,
        disconnected: bool,
    },
    DisconnectedOperationRejected {
        depth: usize,
        location: Location,
    },
    HiddenToggled {
        show_hidden: bool,
    },
    LoadFinished {
        depth: usize,
        truncated: bool,
        /// The folder was not read through: the listing shown before stays.
        kept: bool,
    },
    LoadFailed {
        depth: usize,
        message: String,
        /// The folder's `admin://` form when only permissions kept the user out.
        administrator: Option<Location>,
        /// The folder had been reachable and its remote mount is gone.
        not_mounted: bool,
    },
    PeekStarted {
        location: Location,
    },
    PeekEntriesAdded {
        entries: Vec<FileEntry>,
    },
    PeekFinished,
    PeekFailed {
        message: String,
    },
    PeekClosed,
    FocusChanged {
        depth: usize,
        position: Option<usize>,
        /// A deletion, not the user, moved focus here.
        triggered_by_removal: bool,
    },
    SelectionSetChanged {
        depth: usize,
        selection: SelectionUpdate,
        focused: usize,
        take_focus: bool,
    },
    /// Selection already applied by a view. Observers must not reapply it or move focus.
    SelectionSynced {
        depth: usize,
        focused: Option<usize>,
    },
    PreviewRequested {
        entry: FileEntry,
        automatic: bool,
    },
    ExtractRequested {
        entry: FileEntry,
    },
    OpenRequested {
        location: Location,
    },
    RenameCompleted {
        request_id: OperationRequestId,
    },
    RenameAbandoned {
        request_id: OperationRequestId,
    },
    EntryCreated {
        location: Location,
    },
    /// `None` means the request was rejected before an operation was allocated.
    RenameFailed {
        request_id: Option<OperationRequestId>,
        message: String,
    },
    BackgroundOperation {
        request_id: OperationRequestId,
        event: Box<BrowserEvent>,
    },
    /// Terminal file operation result, independent of foreground/background placement.
    FilesSettled {
        request_id: OperationRequestId,
        completed: Option<usize>,
    },
    TransferStarted {
        total: usize,
        moving: bool,
    },
    TransferProgress {
        completed_items: usize,
        completed_files: usize,
        total_files: Option<usize>,
        current_file: Option<String>,
        transferred_bytes: u64,
        total_bytes: Option<u64>,
    },
    FlushingToDevice,
    TransferCancellationPending,
    OperationInProgress,
    TransferFinished {
        moved_locations: Vec<Location>,
    },
    ItemsReported {
        report: TransferReport,
    },
    /// Only for remembered folders; the default sort is left unchanged.
    FolderSortChosen {
        location: Location,
        sort_key: SortKey,
        sort_direction: SortDirection,
        name_comparison: crate::model::NameComparison,
    },
    ItemRelocated {
        from: Location,
        to: Location,
        merged: bool,
    },
    ItemRemoved {
        location: Location,
        trash_identity: Option<ItemIdentity>,
    },
    /// A directory monitor reported `location` removed or moved away outside this browser.
    ExternalItemRemoved {
        location: Location,
    },
    /// An item an operation of this browser brought back from Trash to `location`.
    ItemRestored {
        location: Location,
        identity: Option<ItemIdentity>,
    },
    DeletionStarted {
        total: usize,
    },
    DeletionProgress {
        completed: usize,
        total: usize,
    },
    DeletionEntriesRemoved {
        removed: usize,
    },
    DeletionFinished {
        succeeded: bool,
    },
    RestorationStarted {
        total: usize,
    },
    RestorationProgress {
        completed: usize,
        total: usize,
    },
    RestorationFinished {
        succeeded: bool,
        /// Items a trash undo put back in the still-active folder.
        reselect: Vec<Location>,
    },
    OperationFailed {
        message: String,
        password_failure: Option<PasswordFailure>,
        report: TransferReport,
    },
    OperationCompletedWithErrors {
        message: String,
        retryable_locations: Vec<Location>,
        has_non_retryable_failures: bool,
        blocker: Option<crate::services::DeleteBlocker>,
        report: TransferReport,
    },
    OperationCancelled {
        completed: usize,
        failed: usize,
        not_attempted: usize,
        affected_locations: HashSet<Location>,
        report: TransferReport,
    },
    OperationRefreshRequired {
        depths: Vec<usize>,
    },
    NavigationRejected {
        parent_depth: usize,
        location: Location,
        error: LocationValidationError,
    },
    LocationNavigationRejected {
        location: Location,
        error: LocationValidationError,
    },
    LocationRevealFailed {
        location: Location,
    },
    LeftoverReviewRequested {
        depth: usize,
    },
    LeftoversChanged {
        depth: usize,
        announce: bool,
    },
    ArchiveStarted {
        total: usize,
    },
    ArchiveProgress {
        completed: usize,
        total: usize,
    },
    ArchiveCompleted {
        select_name: String,
        /// Nothing in the archive was left out; when something was, `ItemsReported` follows.
        complete: bool,
        /// The archive operation ended by cancellation; `OperationCancelled` follows.
        cancelled: bool,
    },
    TransferCompleted,
    TransferReveal {
        destination: Location,
        locations: Vec<Location>,
    },
}

type Observer = Rc<dyn Fn(&BrowserEvent)>;
type PreferencesObserver = Rc<dyn Fn(ViewPreferences)>;
type DeferredDirectoryChanges = HashMap<usize, Vec<(Location, DirectoryChange)>>;

const MAX_INCREMENTAL_OPERATION_UPDATES: usize = 64;
const OPERATION_PUBLICATION_BATCH: usize = 512;

const METADATA_FILL_TIME_BUDGET: Duration = Duration::from_secs(5);
/// Defensive cap per depth: the UI only ever asks for its visible window.
const MAX_PENDING_FILL_LOCATIONS: usize = 1024;
const MAX_VIEWPORT_FILL_BATCH: usize = 16;

const COALESCE_ENTRIES: usize = 2048;
const REMOTE_FLUSH_CAP: usize = 512;
// Camera folders repeat filenames, creating many interleaved insertions rather
// than one cheap append. Keep each publication small enough for input/frame work.
const CAMERA_FLUSH_CAP: usize = 32;
/// Latency bound so later remote batches flush on the next idle/frame.
const REMOTE_FLUSH_DELAY: Duration = Duration::from_millis(50);

type BatchSelectionState = HashMap<usize, (RequestId, Vec<usize>, usize)>;

struct ViewportTarget {
    position: usize,
    location: Location,
    include_icon_details: bool,
}

struct ViewportFill {
    depth: usize,
    directory_request: RequestId,
    tokens: HashMap<Location, usize>,
    include_icon_details: bool,
}

#[derive(Clone, Copy)]
struct SortFill {
    generation: u64,
    depth: usize,
    origin: SortOrigin,
    fill_request: RequestId,
    directory_request: RequestId,
    preferences: ViewPreferences,
    media: Option<MediaSortFill>,
}

#[derive(Clone, Copy)]
struct MediaSortFill {
    revision: Option<RequestId>,
}

struct PendingSort {
    generation: u64,
    applied: bool,
    requested: Option<(ViewPreferences, Location)>,
    debounce: Option<gio::glib::SourceId>,
}

impl Drop for PendingSort {
    fn drop(&mut self) {
        if let Some(source) = self.debounce.take() {
            source.remove();
        }
    }
}

struct StagingLoad {
    request_id: RequestId,
    entries: Vec<Arc<FileEntry>>,
    removed: HashSet<Location>,
    deltas: Vec<(Location, DirectoryChange)>,
    metadata_incomplete: bool,
}

struct SortingLoad {
    request_id: RequestId,
    deltas: Vec<(Location, DirectoryChange)>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum MonitorState {
    #[default]
    Pending,
    Active,
    Unavailable,
}

#[derive(Clone, Copy)]
struct KeptListing {
    request_id: RequestId,
    truncated: bool,
    background: bool,
}

#[derive(Default)]
struct ColumnMonitor {
    requested: bool,
    mount: Option<MountToken>,
    state: Rc<Cell<MonitorState>>,
    watch: Option<LoadHandle>,
    gap_check: Rc<RefCell<Option<LoadHandle>>>,
    freshness: Rc<RefCell<freshness::ColumnFreshness>>,
}

pub struct Browser {
    source: Rc<dyn FileSource>,
    state: RefCell<NavigationState>,
    loads: RefCell<Vec<LoadHandle>>,
    monitors: RefCell<Vec<ColumnMonitor>>,
    /// The depth-0 folder's identity when it loaded, which finds it after a rename.
    root_identity: RefCell<Option<(Location, ItemIdentity)>>,
    /// The current step of each depth's in-flight departure check.
    departure_probes: RefCell<HashMap<usize, directory_changes::DepartureProbe>>,
    freshness: freshness::Freshness,
    metadata_pending: RefCell<HashMap<usize, metadata_fills::PendingQueue>>,
    folder_counts_after_load: RefCell<HashMap<usize, RequestId>>,
    metadata_idle: RefCell<Option<gio::glib::SourceId>>,
    staging: RefCell<HashMap<usize, StagingLoad>>,
    sorting: RefCell<HashMap<usize, SortingLoad>>,
    staged_publishes: RefCell<HashMap<usize, StagedPublish>>,
    publication_chunks: Cell<(usize, usize)>,
    preserving_refreshes: RefCell<HashSet<usize>>,
    kept_listings: RefCell<HashMap<usize, KeptListing>>,
    publish_timer: RefCell<Option<gio::glib::SourceId>>,
    remote: RefCell<RemoteState>,
    metadata_loads: RefCell<HashMap<usize, LoadHandle>>,
    fill_tokens: RefCell<HashMap<RequestId, ViewportFill>>,
    sort_loads: RefCell<HashMap<usize, LoadHandle>>,
    sort_awaiting_fill: RefCell<HashMap<usize, SortFill>>,
    last_batch_selection: RefCell<BatchSelectionState>,
    peek_load: RefCell<Option<LoadHandle>>,
    validation_load: RefCell<Option<LoadHandle>>,
    deferred_reveal: RefCell<Option<(Location, Vec<Location>)>>,
    preview_revealed_location: RefCell<Option<Location>>,
    validation_generation: Cell<u64>,
    navigation_lifecycle: navigation_lifecycle::NavigationLifecycle,
    navigation_cleanup: RefCell<Option<Box<dyn FnOnce()>>>,
    operation_provider: RefCell<Option<Rc<dyn OperationProvider>>>,
    operation_load: RefCell<Option<LoadHandle>>,
    background_operations:
        RefCell<HashMap<OperationRequestId, Rc<operation_events::BackgroundOperation>>>,
    operation_backgroundable: Cell<bool>,
    operation_cancel_requested: Cell<bool>,
    operation_description: RefCell<String>,
    /// Accessible description of the operation's destination.
    operation_destination_description: RefCell<String>,
    /// Compact visible form of the destination, read only while a description is set.
    operation_destination_label: RefCell<String>,
    transfer_cancel_pending: Cell<bool>,
    current_operation: Cell<Option<OperationRequestId>>,
    last_started_operation: Cell<Option<OperationRequestId>>,
    rename_operation: Cell<Option<OperationRequestId>>,
    transfer_operation: Cell<Option<bool>>,
    deletion_operation: Cell<bool>,
    deletion_permanent: Cell<bool>,
    deferred_file_operation_changes: RefCell<DeferredDirectoryChanges>,
    live_changes: live_changes::LiveChanges,
    operation_rescan_depths: RefCell<HashSet<usize>>,
    restoration_operation: Cell<bool>,
    recovery_operation: Cell<bool>,
    archive_operation: Cell<bool>,
    transfer_destination: RefCell<Option<Location>>,
    transfer_reveal: Cell<bool>,
    created_locations: RefCell<Vec<Location>>,
    merged_undo: RefCell<MergeUndoState>,
    moved_items: RefCell<HashMap<Location, Location>>,
    transfer_report: RefCell<TransferReport>,
    undo_claim: RefCell<Option<(u64, UndoEntry)>>,
    redo_claim: RefCell<Option<(u64, UndoEntry)>>,
    next_request: Cell<u64>,
    pending_sorts: RefCell<HashMap<usize, PendingSort>>,
    sort_generation: Cell<u64>,
    preferences: Cell<ViewPreferences>,
    chooser_mode: Cell<bool>,
    suppress_child_mirror: Cell<bool>,
    columns_departure: RefCell<Option<columns::ColumnsDeparture>>,
    external_change_focus: Cell<bool>,
    background_load_focus: Cell<bool>,
    observers: RefCell<Vec<Observer>>,
    preferences_observers: RefCell<Vec<PreferencesObserver>>,
    sort_resync: folder_sorts::SortResync,
    _operations_ended: crate::services::file_activity::Subscription,
    self_weak: Weak<Browser>,
}

impl Browser {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(source: Rc<dyn FileSource>) -> Rc<Self> {
        Self::with_preferences(source, ViewPreferences::default())
    }

    pub fn with_preferences(source: Rc<dyn FileSource>, preferences: ViewPreferences) -> Rc<Self> {
        let browser = Rc::new_cyclic(|self_weak| Self {
            source,
            state: RefCell::new(NavigationState::with_preferences(preferences)),
            loads: RefCell::new(Vec::new()),
            monitors: RefCell::new(Vec::new()),
            root_identity: RefCell::new(None),
            departure_probes: RefCell::new(HashMap::new()),
            freshness: freshness::Freshness::default(),
            metadata_pending: RefCell::new(HashMap::new()),
            folder_counts_after_load: RefCell::new(HashMap::new()),
            metadata_idle: RefCell::new(None),
            staging: RefCell::new(HashMap::new()),
            sorting: RefCell::new(HashMap::new()),
            staged_publishes: RefCell::new(HashMap::new()),
            publication_chunks: Cell::new(publication::DEFAULT_CHUNKS),
            preserving_refreshes: RefCell::new(HashSet::new()),
            kept_listings: RefCell::new(HashMap::new()),
            publish_timer: RefCell::new(None),
            remote: RefCell::new(RemoteState::new()),
            metadata_loads: RefCell::new(HashMap::new()),
            fill_tokens: RefCell::new(HashMap::new()),
            sort_loads: RefCell::new(HashMap::new()),
            sort_awaiting_fill: RefCell::new(HashMap::new()),
            last_batch_selection: RefCell::new(HashMap::new()),
            peek_load: RefCell::new(None),
            validation_load: RefCell::new(None),
            deferred_reveal: RefCell::new(None),
            preview_revealed_location: RefCell::new(None),
            validation_generation: Cell::new(0),
            navigation_lifecycle: navigation_lifecycle::NavigationLifecycle::default(),
            navigation_cleanup: RefCell::new(None),
            operation_provider: RefCell::new(None),
            operation_load: RefCell::new(None),
            background_operations: RefCell::new(HashMap::new()),
            operation_backgroundable: Cell::new(false),
            operation_cancel_requested: Cell::new(false),
            operation_description: RefCell::new(String::new()),
            operation_destination_description: RefCell::new(String::new()),
            operation_destination_label: RefCell::new(String::new()),
            transfer_cancel_pending: Cell::new(false),
            current_operation: Cell::new(None),
            last_started_operation: Cell::new(None),
            rename_operation: Cell::new(None),
            transfer_operation: Cell::new(None),
            deletion_operation: Cell::new(false),
            deletion_permanent: Cell::new(false),
            deferred_file_operation_changes: RefCell::new(HashMap::new()),
            live_changes: live_changes::LiveChanges::default(),
            operation_rescan_depths: RefCell::new(HashSet::new()),
            restoration_operation: Cell::new(false),
            recovery_operation: Cell::new(false),
            archive_operation: Cell::new(false),
            transfer_destination: RefCell::new(None),
            transfer_reveal: Cell::new(true),
            created_locations: RefCell::new(Vec::new()),
            merged_undo: RefCell::new(MergeUndoState::default()),
            moved_items: RefCell::new(HashMap::new()),
            transfer_report: RefCell::new(TransferReport::default()),
            undo_claim: RefCell::new(None),
            redo_claim: RefCell::new(None),
            next_request: Cell::new(1),
            pending_sorts: RefCell::new(HashMap::new()),
            sort_generation: Cell::new(0),
            preferences: Cell::new(preferences),
            chooser_mode: Cell::new(false),
            suppress_child_mirror: Cell::new(false),
            columns_departure: RefCell::new(None),
            external_change_focus: Cell::new(false),
            background_load_focus: Cell::new(false),
            observers: RefCell::new(Vec::new()),
            preferences_observers: RefCell::new(Vec::new()),
            sort_resync: folder_sorts::SortResync::default(),
            _operations_ended: Self::follow_ended_operations(self_weak.clone()),
            self_weak: self_weak.clone(),
        });
        browser.follow_lanes();
        browser.follow_remote_mounts();
        browser
    }

    pub fn observe(&self, observer: impl Fn(&BrowserEvent) + 'static) {
        self.observers.borrow_mut().push(Rc::new(observer));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn observer_count(&self) -> usize {
        self.observers.borrow().len()
    }

    pub fn set_chooser_mode(&self, chooser: bool) {
        self.chooser_mode.set(chooser);
    }

    pub fn is_chooser_mode(&self) -> bool {
        self.chooser_mode.get()
    }

    pub fn clear_observer(&self) {
        self.observers.borrow_mut().clear();
        self.clear_navigation_observers();
    }

    pub fn preferences(&self) -> ViewPreferences {
        self.preferences.get()
    }

    pub fn observe_preferences(&self, observer: impl Fn(ViewPreferences) + 'static) {
        self.preferences_observers
            .borrow_mut()
            .push(Rc::new(observer));
    }

    fn notify_preferences_observers(&self) {
        let preferences = self.preferences.get();
        for observer in self.preferences_observers.borrow().iter() {
            observer(preferences);
        }
    }

    pub fn set_operation_provider(&self, provider: Rc<dyn OperationProvider>) {
        self.operation_provider.replace(Some(provider));
    }

    pub fn active_location(&self) -> Option<Location> {
        self.state.borrow().active_location()
    }

    pub fn preview_revealed_location(&self) -> Option<Location> {
        self.preview_revealed_location.borrow().clone()
    }

    pub fn navigation_generation(&self) -> u64 {
        self.validation_generation.get()
    }

    /// Invalidates work whose result is guarded by the navigation generation.
    pub fn bump_navigation_generation(&self) -> u64 {
        let _update = self.navigation_update();
        let generation = self.validation_generation.get().saturating_add(1);
        self.validation_generation.set(generation);
        self.navigation_lifecycle.pending.set(None);
        let load = self.validation_load.take();
        let cleanup = self.navigation_cleanup.take();
        drop(load);
        if let Some(cleanup) = cleanup {
            cleanup();
        }
        generation
    }

    pub fn set_navigation_cleanup(&self, cleanup: impl FnOnce() + 'static) {
        if let Some(previous) = self.navigation_cleanup.replace(Some(Box::new(cleanup))) {
            previous();
        }
    }

    pub fn finish_navigation_cleanup(&self) {
        self.navigation_cleanup.take();
    }

    pub fn active_depth(&self) -> Option<usize> {
        self.state.borrow().active_depth()
    }

    pub fn location_at(&self, depth: usize) -> Option<Location> {
        self.state.borrow().location_at(depth)
    }

    pub fn can_trash_at(&self, depth: usize) -> Option<bool> {
        self.state.borrow().can_trash_at(depth)
    }

    pub fn can_delete_at(&self, depth: usize) -> Option<bool> {
        self.state.borrow().can_delete_at(depth)
    }

    pub fn can_write_to(&self, folder: &Location) -> Option<bool> {
        self.state.borrow().can_write_to(folder)
    }

    pub fn allows_entry(&self, entry: &FileEntry) -> bool {
        self.source.allows_entry(entry)
    }

    pub fn selects_files(&self) -> bool {
        self.source.selects_files()
    }

    pub fn confined_to(&self) -> Option<PathBuf> {
        self.source.confined_to().map(Path::to_path_buf)
    }

    /// Synchronizes widget focus without changing selection or reopening a directory.
    pub fn set_active_column(&self, depth: usize) {
        self.state.borrow_mut().focus_column(depth);
    }

    pub fn select_first_on_load(&self, depth: usize) {
        self.state.borrow_mut().select_first_on_load(depth);
    }

    pub fn selection_anchor_position(&self, depth: usize) -> Option<usize> {
        self.state.borrow().selection_anchor_position(depth)
    }

    pub fn set_selection_anchor(&self, depth: usize, position: usize) {
        self.state
            .borrow_mut()
            .set_selection_anchor(depth, position);
    }

    pub fn clear_selection_anchor(&self, depth: usize) {
        self.state.borrow_mut().clear_selection_anchor(depth);
    }

    pub fn focus_active(&self) {
        let focus = self.state.borrow().active_focus();
        if let Some((depth, position)) = focus {
            self.emit_suppressed_focus(depth, position);
        }
    }

    fn emit(&self, event: BrowserEvent) {
        self.invalidate_loaded_folder_counts(&event);
        let observers = self.observers.borrow().clone();
        for observer in &observers {
            observer(&event);
        }
        self.follow_leftovers(&event);
        self.follow_preview_reveals(&event);
    }

    fn follow_preview_reveals(&self, event: &BrowserEvent) {
        match event {
            BrowserEvent::SelectionSetChanged {
                depth,
                focused,
                take_focus: true,
                ..
            } => {
                let target = self.preview_revealed_location.borrow().clone();
                if let Some(target) = target
                    && let Some(entry) = self
                        .entry_at(*depth, *focused)
                        .filter(|e| e.location == target)
                {
                    self.preview_revealed_location.take();
                    self.request_preview(entry);
                }
            }
            BrowserEvent::LocationRevealFailed { location } => {
                let matches_target = self
                    .preview_revealed_location
                    .borrow()
                    .as_ref()
                    .is_some_and(|target| target == location);
                if matches_target {
                    self.preview_revealed_location.take();
                }
            }
            _ => {}
        }
    }

    fn new_request_id(&self) -> RequestId {
        let id = self.next_request.get();
        self.next_request.set(id.saturating_add(1));
        RequestId(id)
    }
}

#[cfg(test)]
mod tests;
