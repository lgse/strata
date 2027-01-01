// SPDX-License-Identifier: MIT

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{OsStr, OsString},
    hash::{BuildHasherDefault, Hasher},
    ops::Range,
    path::Path,
    rc::Rc,
    sync::Arc,
};

use strata_components::contract::{
    Entry, EntryId, EntryKind, EntrySource, LinkTarget, ListEntry, ThumbKey,
};
use strata_core::{
    i18n::tr,
    model::{EntryKind as Kind, FileEntry, Location, MetadataValue, ViewPreferences},
};
use strata_fs::services::{PathMatcher, PathQuery, filter_name_matches, fold_for_search};
use strata_kit::icons::FileCategory;

use crate::slots::{Ids, Worn};

mod groups;
mod plugin_sort;
mod type_group;

use groups::GroupedBuckets;
pub(crate) use plugin_sort::PluginSortPlan;
pub(crate) use type_group::{TypeGroup, entry_type_of};

/// Fast non-cryptographic hasher for in-process sequential [`EntryId`] keys.
#[derive(Default)]
struct EntryIdHasher(u64);

impl Hasher for EntryIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(0x517cc1b727220a95) ^ u64::from(b);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = value.wrapping_mul(0x9e3779b97f4a7c15);
    }
}

type EntryIdMap<V> = HashMap<EntryId, V, BuildHasherDefault<EntryIdHasher>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Described {
    Folder,
    FolderLink,
    File,
    FileLink,
    BrokenLink,
    Other,
    LockedFolder,
    LockedFolderLink,
}

impl Described {
    /// The catalog's English for each, in the order they are declared.
    const WORDS: [&'static str; 8] = [
        "Folder",
        "Folder link",
        "File",
        "File link",
        "Broken link",
        "Other",
        "Folder that requires administrator access",
        "Folder link that requires administrator access",
    ];

    /// A folder the user may not enter is described as one.
    fn locked(self) -> Self {
        match self {
            Self::Folder => Self::LockedFolder,
            Self::FolderLink => Self::LockedFolderLink,
            other => other,
        }
    }
}

/// What the view draws an entry as, and what it is described as.
fn kinds(entry: &FileEntry) -> (EntryKind, Described) {
    let (kind, described) = match entry.kind {
        Kind::Directory => (EntryKind::Folder, Described::Folder),
        Kind::DirectorySymbolicLink => (
            EntryKind::Symlink(LinkTarget::Folder),
            Described::FolderLink,
        ),
        Kind::File => (EntryKind::File, Described::File),
        Kind::FileSymbolicLink => (EntryKind::Symlink(LinkTarget::File), Described::FileLink),
        Kind::SymbolicLink => (
            EntryKind::Symlink(LinkTarget::Broken),
            Described::BrokenLink,
        ),
        Kind::Other => (EntryKind::Special, Described::Other),
    };
    match entry.is_locked_folder() {
        true => (kind, described.locked()),
        false => (kind, described),
    }
}

/// `entry` as a row of a list that is not one of the browser's own listings.
pub(crate) fn list_entry(entry: &FileEntry, id: EntryId) -> ListEntry {
    let icon = crate::entry_icon::entry_icon(entry);
    ListEntry::new(id, entry.display_name.clone(), kinds(entry).0, icon)
        .maybe_icon_category(crate::entry_icon::entry_category(entry))
}

pub(crate) struct Words([String; 8]);

impl Words {
    pub(crate) fn translated() -> Self {
        Self(Described::WORDS.map(tr))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Facts {
    /// A file's size in bytes.
    pub(crate) size: Option<u64>,
    /// How many entries a folder holds.
    pub(crate) child_count: Option<u64>,
    /// A video's or a sound's length, in whole seconds.
    pub(crate) duration_seconds: Option<u64>,
    /// An image's width and height, in pixels.
    pub(crate) dimensions: Option<(u32, u32)>,
    /// When it was last modified, in seconds since the epoch: the List view's Modified column.
    pub(crate) modified: Option<i64>,
    /// When it was created, in seconds since the epoch: the List view's Created column.
    pub(crate) created: Option<i64>,
    /// Its permission bits: the List view's Mode column.
    pub(crate) mode: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct KeyedFacts {
    modified: Option<i64>,
    size: Option<u64>,
}

impl KeyedFacts {
    fn of(facts: &Facts) -> Self {
        Self {
            modified: facts.modified,
            size: facts.size,
        }
    }

    /// These facts, with a time or a size still unknown here taken from `now`.
    fn learning(self, now: &Facts) -> Self {
        Self {
            modified: self.modified.or(now.modified),
            size: self.size.or(now.size),
        }
    }

    /// Whether a time or a size known in both differs: the file changed.
    fn contradict(self, other: &Facts) -> bool {
        fn differ<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
            matches!((a, b), (Some(a), Some(b)) if a != b)
        }
        differ(self.modified, other.modified) || differ(self.size, other.size)
    }
}

impl Facts {
    fn of(entry: &FileEntry) -> Self {
        Self {
            size: known(&entry.size),
            child_count: known(&entry.child_count),
            duration_seconds: known(&entry.duration_seconds),
            dimensions: known(&entry.image_dimensions),
            modified: known(&entry.modified_unix_seconds),
            created: known(&entry.created_unix_seconds),
            mode: known(&entry.mode),
        }
    }
}

/// The value, when the browser knows it.
pub(crate) fn known<T: Copy>(value: &MetadataValue<T>) -> Option<T> {
    match value {
        MetadataValue::Known(value) => Some(*value),
        MetadataValue::Unknown | MetadataValue::Unavailable => None,
    }
}

/// What one row shows: the browser's entry, shared rather than copied, and what is derived from it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    id: EntryId,
    entry: Arc<FileEntry>,
    kind: EntryKind,
    icon: &'static str,
    category: Option<FileCategory>,
    described: Described,
    thumbnail: Option<ThumbKey>,
    /// Whether `thumbnail` is an STL model gated by `stl_thumbnails`.
    rendered_model: bool,
    group: Option<TypeGroup>,
    keyed: KeyedFacts,
}

impl Row {
    /// Returns `previous`'s key and this row's when they are one file whose content changed.
    pub(crate) fn keep_key_of(&mut self, previous: &Row) -> Option<(ThumbKey, ThumbKey)> {
        if self.same_file_as(previous) {
            self.thumbnail = previous.thumbnail;
            self.keyed = previous.keyed.learning(&self.facts());
            return None;
        }
        if self.id != previous.id || self.entry_kind() != previous.entry_kind() {
            return None;
        }
        Some((previous.thumbnail?, self.thumbnail?))
    }

    fn same_file_as(&self, previous: &Row) -> bool {
        let keyed = previous.thumbnail.is_some() && self.thumbnail.is_some();
        let same_entry = self.id == previous.id;
        keyed && same_entry && !previous.keyed.contradict(&self.facts())
    }

    pub(crate) fn of(entry: impl Into<Arc<FileEntry>>, ids: &Ids) -> Self {
        let entry = entry.into();
        let id = ids.of(&entry.location);
        Self::of_with_id(entry, id)
    }

    pub(crate) fn of_with_id(entry: impl Into<Arc<FileEntry>>, id: EntryId) -> Self {
        let entry = entry.into();
        let (kind, described) = kinds(&entry);
        let (thumbnail, rendered_model) = crate::thumbnails::classify(&entry);
        Self {
            id,
            kind,
            icon: crate::entry_icon::entry_icon(&entry),
            category: crate::entry_icon::entry_category(&entry),
            described,
            thumbnail,
            rendered_model,
            group: None,
            keyed: KeyedFacts::of(&Facts::of(&entry)),
            entry,
        }
    }

    pub(super) fn name_str(&self) -> &str {
        &self.entry.display_name
    }

    fn type_group(&mut self, folder: &Location) -> TypeGroup {
        *self.group.get_or_insert_with(|| {
            TypeGroup::of_row(folder, self.entry.kind, &self.entry.display_name)
        })
    }

    pub(crate) fn is_folder(&self) -> bool {
        self.kind.is_folder_like()
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.entry.is_hidden
    }

    pub(crate) fn facts(&self) -> Facts {
        Facts::of(&self.entry)
    }

    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn name(&self) -> &str {
        self.name_str()
    }

    pub(crate) fn native_name(&self) -> Cow<'_, str> {
        self.entry.native_name.to_string_lossy()
    }

    /// The browser's kind of entry, which with the name says its file type.
    pub(crate) fn entry_kind(&self) -> Kind {
        self.entry.kind
    }

    pub(crate) fn thumb_origin(&self) -> Option<ThumbOrigin> {
        Some(ThumbOrigin {
            key: self.thumbnail?,
            entry_kind: self.entry_kind(),
            extension: Path::new(self.name_str())
                .extension()
                .map(OsStr::to_os_string),
            keyed: self.keyed,
        })
    }

    pub(crate) fn relocated_thumbnail(&self, origin: &ThumbOrigin) -> Option<(ThumbKey, ThumbKey)> {
        let to = self.thumbnail?;
        let same_ext = Path::new(self.name_str()).extension() == origin.extension.as_deref();
        let reuse = origin.key != to
            && self.entry_kind() == origin.entry_kind
            && same_ext
            && !origin.keyed.contradict(&self.facts());
        reuse.then_some((origin.key, to))
    }
}

/// What a renamed row needs from the row it replaced to reuse its thumbnail in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThumbOrigin {
    key: ThumbKey,
    entry_kind: Kind,
    extension: Option<OsString>,
    keyed: KeyedFacts,
}

#[derive(Debug)]
pub(crate) enum Edit {
    /// These are all the rows now.
    Replace(Vec<Row>),
    /// Rows put in at a position, each insertion counted after the ones before it.
    Insert(Vec<(usize, Vec<Row>)>),
    Splice(Vec<(usize, usize, Vec<Row>)>),
    /// Rows that stay where they are and show something new.
    Refill(Vec<(usize, Row)>),
}

/// Whether a column's folder has been read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Load {
    Loading,
    Listed,
    Failed(String),
}

/// An active in-place filter narrowing a listing's already-loaded rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowFilter {
    query: String,
    tenxer: bool,
}

thread_local! {
    static ROW_FILTER_MATCHER: RefCell<Option<(String, PathMatcher)>> =
        const { RefCell::new(None) };
}

impl RowFilter {
    pub(crate) fn new(query: &str, tenxer: bool) -> Option<Self> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(Self {
            query: fold_for_search(trimmed),
            tenxer,
        })
    }

    fn with_matcher<R>(&self, apply: impl FnOnce(&mut PathMatcher) -> R) -> R {
        ROW_FILTER_MATCHER.with_borrow_mut(|cached| {
            if cached.as_ref().is_none_or(|(last, _)| last != &self.query) {
                *cached = Some((
                    self.query.clone(),
                    PathMatcher::new(&PathQuery::parse(&self.query)),
                ));
            }
            let (_, matcher) = cached.as_mut().expect("row filter matcher cached above");
            apply(matcher)
        })
    }

    pub(crate) fn matches(&self, name: &str) -> bool {
        let folded = fold_for_search(name);
        if self.tenxer {
            self.with_matcher(|matcher| matcher.score(&folded, 0).is_some())
        } else {
            filter_name_matches(&folded, &self.query)
        }
    }

    pub(crate) fn highlight_ranges(&self, name: &str) -> Option<Vec<Range<usize>>> {
        self.tenxer
            .then(|| self.with_matcher(|matcher| matcher.highlight(name, 0)))
    }
}

fn row_matches(show_hidden: bool, filter: Option<&RowFilter>, row: &Row) -> bool {
    (show_hidden || !row.is_hidden()) && filter.is_none_or(|filter| filter.matches(row.name_str()))
}

/// Optimistic display name for an entry whose plain inline rename was committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingName {
    pub(crate) id: EntryId,
    pub(crate) name: Rc<str>,
}

pub(crate) struct Column {
    location: Location,
    title: String,
    /// The browser's entries, each at the browser's position.
    rows: Vec<Row>,
    shown: Vec<usize>,
    back: Vec<usize>,
    grouped: GroupedBuckets,
    positions: EntryIdMap<usize>,
    show_hidden: bool,
    filter: Option<RowFilter>,
    /// Moves on every edit to the column's rows (including metadata refills).
    version: u64,
    key_version: u64,
    /// Moves when row keys, order, or any row's thumbnail key/model kind changes.
    thumb_version: u64,
    /// The folders among the shown rows, and the `version` they were counted at.
    shown_folders: Cell<Option<(u64, usize)>>,
    #[cfg(test)]
    folder_recounts: Cell<usize>,
    load: Load,
    /// The last finished load stopped early (entry cap or timeout) and is partial.
    truncated: bool,
    /// The folder's source has stopped responding to reads or freshness probes.
    not_responding: bool,
    /// The enclosing remote mount has disconnected.
    disconnected: bool,
    /// A sort or a refresh is running over a listing that stays up.
    busy: bool,
    /// The row of the column before this one whose folder this is.
    from: Option<EntryId>,
    grouping: Option<ViewPreferences>,
    plugin_sort: Option<PluginSortPlan>,
    /// The window's saved item colours and icons, indexed by [`EntryId`].
    worn: Rc<Worn>,
    /// Optimistic label override for an in-flight or awaiting-refresh plain rename.
    pending_rename: Option<PendingName>,
}

impl Column {
    pub(crate) fn new(location: Location, show_hidden: bool, from: Option<EntryId>) -> Self {
        Self {
            title: location.display_name(),
            location,
            rows: Vec::new(),
            shown: Vec::new(),
            back: Vec::new(),
            grouped: GroupedBuckets::default(),
            positions: EntryIdMap::default(),
            show_hidden,
            filter: None,
            version: 0,
            key_version: 0,
            thumb_version: 0,
            shown_folders: Cell::new(None),
            #[cfg(test)]
            folder_recounts: Cell::new(0),
            load: Load::Loading,
            truncated: false,
            not_responding: false,
            disconnected: false,
            busy: false,
            from,
            grouping: None,
            plugin_sort: None,
            worn: Worn::empty(),
            pending_rename: None,
        }
    }

    pub(crate) fn with_worn(mut self, worn: Rc<Worn>) -> Self {
        self.worn = worn;
        self
    }

    pub(crate) fn set_worn(&mut self, worn: &Rc<Worn>) {
        self.worn = worn.clone();
    }

    pub(crate) fn with_pending_rename(mut self, pending: Option<PendingName>) -> Self {
        self.pending_rename = pending;
        self
    }

    pub(crate) fn set_pending_rename(&mut self, pending: Option<PendingName>) {
        if self.pending_rename == pending {
            return;
        }
        let affects = |item: &Option<PendingName>| {
            item.as_ref()
                .is_some_and(|pending| self.position_of(pending.id).is_some())
        };
        let touched = affects(&self.pending_rename) || affects(&pending);
        self.pending_rename = pending;
        if touched {
            self.version += 1;
        }
    }

    /// The same column under its folder's new location.
    pub(crate) fn relocate(&mut self, location: Location, from: Option<EntryId>) {
        self.title = location.display_name();
        self.location = location;
        self.from = from;
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn location(&self) -> &Location {
        &self.location
    }

    /// Whether type grouping is actively applied (suppressed while a plugin sort is active).
    pub(crate) fn is_grouped(&self) -> bool {
        self.grouping.is_some() && self.plugin_sort.is_none()
    }

    pub(crate) fn set_grouping(&mut self, grouping: Option<ViewPreferences>) -> bool {
        if self.grouping == grouping {
            return false;
        }
        self.grouping = grouping;
        self.index();
        true
    }

    pub(crate) fn plugin_sort(&self) -> Option<&PluginSortPlan> {
        self.plugin_sort.as_ref()
    }

    pub(crate) fn set_plugin_sort(&mut self, plan: Option<PluginSortPlan>) -> bool {
        if self.plugin_sort == plan {
            return false;
        }
        self.plugin_sort = plan;
        self.index();
        true
    }

    pub(crate) fn load(&self) -> &Load {
        &self.load
    }

    pub(crate) fn set_load(&mut self, load: Load) {
        if load != Load::Listed {
            self.truncated = false;
        }
        if matches!(load, Load::Failed(_)) {
            self.not_responding = false;
        }
        if load == Load::Listed {
            self.release_spare_capacity();
        }
        self.load = load;
    }

    /// Staged loads grow the row storage batch by batch; give back what the finished listing
    /// does not use.
    fn release_spare_capacity(&mut self) {
        self.rows.shrink_to_fit();
        self.shown.shrink_to_fit();
        self.back.shrink_to_fit();
        self.positions.shrink_to_fit();
    }

    pub(crate) fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub(crate) fn set_truncated(&mut self, truncated: bool) {
        self.truncated = truncated && self.load == Load::Listed;
    }

    pub(crate) fn not_responding(&self) -> bool {
        self.not_responding
    }

    pub(crate) fn set_not_responding(&mut self, not_responding: bool) {
        self.not_responding =
            not_responding && !self.disconnected && !matches!(self.load, Load::Failed(_));
    }

    pub(crate) fn disconnected(&self) -> bool {
        self.disconnected
    }

    pub(crate) fn set_disconnected(&mut self, disconnected: bool) {
        self.disconnected = disconnected;
        if disconnected {
            self.not_responding = false;
        }
    }

    pub(crate) fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    pub(crate) fn set_show_hidden(&mut self, show_hidden: bool) {
        if self.show_hidden != show_hidden {
            self.show_hidden = show_hidden;
            self.index();
        }
    }

    pub(crate) fn has_filter(&self) -> bool {
        self.filter.is_some()
    }

    pub(crate) fn filter(&self) -> Option<&RowFilter> {
        self.filter.as_ref()
    }

    pub(crate) fn set_filter(&mut self, filter: Option<RowFilter>) -> bool {
        if self.filter == filter {
            return false;
        }
        self.filter = filter;
        self.index();
        true
    }

    /// How many visible rows this folder holds before any in-place filter narrows them.
    pub(crate) fn unfiltered_len(&self) -> usize {
        if self.filter.is_none() {
            return self.shown.len();
        }
        if self.show_hidden {
            self.rows.len()
        } else {
            self.rows.iter().filter(|row| !row.is_hidden()).count()
        }
    }

    fn row_visible(&self, row: &Row) -> bool {
        row_matches(self.show_hidden, self.filter.as_ref(), row)
    }

    /// Returns the old and new thumbnail keys of the files whose content changed.
    pub(crate) fn apply(&mut self, edit: Edit) -> Vec<(ThumbKey, ThumbKey)> {
        let mut outdated = Vec::new();
        match edit {
            Edit::Replace(mut rows) => {
                self.keep_keys(&mut rows, &mut outdated);
                self.rows = rows;
                self.index();
            }
            Edit::Insert(insertions) => {
                let mut insertions = insertions.into_iter().peekable();
                while let Some((_, rows)) =
                    insertions.next_if(|&(position, _)| position >= self.rows.len())
                {
                    self.append(rows);
                }
                if insertions.peek().is_some() {
                    let splices = insertions.map(|(position, rows)| (position, 0, rows));
                    self.splice_rows(splices.collect());
                    self.index();
                }
            }
            Edit::Splice(splices) => self.splice(splices, &mut outdated),
            Edit::Refill(updates) => {
                for (position, row) in updates {
                    outdated.extend(self.refill(position, row));
                }
                self.version += 1;
            }
        }
        outdated
    }

    fn splice(
        &mut self,
        mut splices: Vec<(usize, usize, Vec<Row>)>,
        outdated: &mut Vec<(ThumbKey, ThumbKey)>,
    ) {
        // Before any splice: a changed file that also moves is removed, then inserted.
        for (_, _, rows) in &mut splices {
            self.keep_keys(rows, outdated);
        }
        self.splice_rows(splices);
        self.index();
    }

    /// Applies splices in order. A run of them that moves down the list costs one pass, not a
    /// shift of the following rows for each.
    fn splice_rows(&mut self, mut splices: Vec<(usize, usize, Vec<Row>)>) {
        if splices.len() == 1 {
            let (position, removed, rows) = splices.remove(0);
            let start = position.min(self.rows.len());
            let end = start.saturating_add(removed).min(self.rows.len());
            self.rows.splice(start..end, rows);
            return;
        }
        let length = self.rows.len();
        let mut remaining = std::mem::take(&mut self.rows).into_iter();
        let mut spliced = Vec::with_capacity(length);
        for (position, removed, rows) in splices {
            if position < spliced.len() {
                spliced.extend(remaining);
                remaining = std::mem::take(&mut spliced).into_iter();
                spliced.reserve(length);
            }
            spliced.extend(remaining.by_ref().take(position - spliced.len()));
            remaining.by_ref().take(removed).for_each(drop);
            spliced.extend(rows);
        }
        spliced.extend(remaining);
        self.rows = spliced;
    }

    fn append(&mut self, rows: Vec<Row>) {
        if self.plugin_sort.is_some() {
            self.rows.extend(rows);
            self.index();
            return;
        }
        if self.is_grouped()
            && let Some(preferences) = self.grouping
        {
            self.append_grouped(rows, preferences);
            return;
        }
        self.rows.reserve(rows.len());
        self.positions.reserve(rows.len());
        self.shown.reserve(rows.len());
        for row in rows {
            let position = self.rows.len();
            self.positions.insert(row.id, position);
            if self.row_visible(&row) {
                self.shown.push(position);
            }
            self.rows.push(row);
        }
        self.version += 1;
        self.key_version += 1;
        self.thumb_version += 1;
    }

    fn append_grouped(&mut self, rows: Vec<Row>, preferences: ViewPreferences) {
        if rows.is_empty() {
            return;
        }
        let start = self.rows.len();
        self.rows.reserve(rows.len());
        self.positions.reserve(rows.len());
        let folder = &self.location;
        let show_hidden = self.show_hidden;
        let filter = self.filter.as_ref();
        for mut row in rows {
            let position = self.rows.len();
            self.positions.insert(row.id, position);
            if row_matches(show_hidden, filter, &row) {
                let group = row.type_group(folder);
                self.grouped.push(position, group, preferences);
            }
            self.rows.push(row);
        }
        self.grouped.refresh_runs();
        if self.grouped.single_group() {
            self.append_single_group_tail(start);
        } else {
            self.grouped
                .flatten_into(self.rows.len(), &mut self.shown, &mut self.back);
        }
        self.version += 1;
        self.key_version += 1;
        self.thumb_version += 1;
    }

    fn append_single_group_tail(&mut self, start: usize) {
        self.back.resize(self.rows.len(), usize::MAX);
        for position in start..self.rows.len() {
            if row_matches(self.show_hidden, self.filter.as_ref(), &self.rows[position]) {
                let index = self.shown.len();
                self.shown.push(position);
                self.back[position] = index;
            }
        }
    }

    fn refill(&mut self, position: usize, row: Row) -> Option<(ThumbKey, ThumbKey)> {
        let is_grouped = self.is_grouped();
        let has_filter = self.filter.is_some();
        let has_plugin_sort = self.plugin_sort.is_some();
        let current = self.rows.get_mut(position)?;
        // A row that changed its name or its kind may have changed its type, filter, or sort order.
        let name_changed =
            current.name_str() != row.name_str() || current.native_name() != row.native_name();
        let retyped = name_changed || current.entry_kind() != row.entry_kind();
        let regroup = is_grouped && retyped;
        let refilter = has_filter && name_changed;
        let resort = has_plugin_sort && (name_changed || current.is_folder() != row.is_folder());
        let moved = current.id != row.id
            || current.is_hidden() != row.is_hidden()
            || regroup
            || refilter
            || resort;
        let old_thumb = current.thumbnail;
        let old_model = current.rendered_model;
        let group = current.group.filter(|_| !retyped);
        let mut row = row;
        let outdated = row.keep_key_of(current);
        *current = row;
        current.group = group;
        if moved {
            self.index();
        } else if current.thumbnail != old_thumb || current.rendered_model != old_model {
            self.thumb_version += 1;
        }
        outdated
    }

    /// Rows read again keep the thumbnail keys of the rows they replace ([`Row::keep_key_of`]).
    fn keep_keys(&self, rows: &mut [Row], outdated: &mut Vec<(ThumbKey, ThumbKey)>) {
        for row in rows {
            if let Some(previous) = self.row_of(row.id) {
                outdated.extend(row.keep_key_of(previous));
            }
        }
    }

    fn index(&mut self) {
        self.positions.clear();
        self.positions.reserve(self.rows.len());
        self.shown.clear();
        self.shown.reserve(self.rows.len());
        let show_hidden = self.show_hidden;
        let filter = self.filter.as_ref();
        for (position, row) in self.rows.iter().enumerate() {
            self.positions.insert(row.id, position);
            if row_matches(show_hidden, filter, row) {
                self.shown.push(position);
            }
        }
        self.group();
        self.version += 1;
        self.key_version += 1;
        self.thumb_version += 1;
    }

    fn group(&mut self) {
        self.back.clear();
        if let Some(plan) = self.plugin_sort.as_ref() {
            self.grouped.clear();
            plugin_sort::sort_shown(&self.rows, &mut self.shown, &mut self.back, plan);
            return;
        }
        let Some(preferences) = self.grouping.filter(|_| self.is_grouped()) else {
            self.grouped.clear();
            return;
        };
        let folder = &self.location;
        let rows = &mut self.rows;
        self.grouped.rebuild(
            preferences,
            self.shown
                .iter()
                .map(|&position| (position, rows[position].type_group(folder))),
        );
        self.grouped
            .flatten_into(self.rows.len(), &mut self.shown, &mut self.back);
    }

    /// The file-type runs of this column's shown rows, in O(groups). Empty when ungrouped.
    pub(crate) fn group_runs(&self) -> &[(TypeGroup, usize)] {
        self.grouped.runs()
    }

    /// The browser's position of the row the view shows at `index`.
    pub(crate) fn position_at(&self, index: usize) -> Option<usize> {
        self.shown.get(index).copied()
    }

    /// The browser's position of the entry `id`, shown or not.
    pub(crate) fn position_of(&self, id: EntryId) -> Option<usize> {
        self.positions.get(&id).copied()
    }

    pub(crate) fn row_of(&self, id: EntryId) -> Option<&Row> {
        self.position_of(id)
            .and_then(|position| self.rows.get(position))
    }

    pub(crate) fn thumbnail_of(&self, id: EntryId) -> Option<ThumbKey> {
        self.row_of(id).and_then(|row| row.thumbnail)
    }

    /// The name rendered for entry `id`, honouring any optimistic pending rename.
    pub(crate) fn displayed_name_of(&self, id: EntryId) -> Option<&str> {
        let row = self.row_of(id)?;
        Some(self.displayed_name(row))
    }

    fn displayed_name<'a>(&'a self, row: &'a Row) -> &'a str {
        self.pending_rename
            .as_ref()
            .filter(|pending| pending.id == row.id)
            .map_or(row.name_str(), |pending| pending.name.as_ref())
    }

    /// The row shown at view index `index`, in O(1) without a hash lookup.
    pub(crate) fn row_at(&self, index: usize) -> Option<&Row> {
        self.rows.get(*self.shown.get(index)?)
    }

    /// The folders among the shown rows, walked once per edit however often it is asked.
    pub(crate) fn shown_folders(&self) -> usize {
        if let Some((version, folders)) = self.shown_folders.get()
            && version == self.version
        {
            return folders;
        }
        let folders = self
            .shown
            .iter()
            .filter(|&&position| self.rows[position].is_folder())
            .count();
        self.shown_folders.set(Some((self.version, folders)));
        #[cfg(test)]
        self.folder_recounts.set(self.folder_recounts.get() + 1);
        folders
    }

    #[cfg(test)]
    pub(crate) fn folder_recounts(&self) -> usize {
        self.folder_recounts.get()
    }

    /// Moves with every change to what the column shows.
    pub(crate) fn version(&self) -> u64 {
        self.version ^ self.worn.version().wrapping_shl(24)
    }

    /// Moves only when the shown row keys or their order change (`virtual_rows_version`).
    pub(crate) fn key_version(&self) -> u64 {
        self.key_version
    }

    /// Moves when row keys, order, thumbnail keys, or worn customizations change.
    pub(crate) fn thumb_version(&self) -> u64 {
        self.thumb_version ^ self.worn.version().wrapping_shl(24)
    }

    /// The folder is being read, or a sort or a refresh runs over its listing.
    pub(crate) fn is_loading(&self) -> bool {
        self.busy || self.load == Load::Loading
    }

    /// A sort or a refresh is actively running over this column's listing.
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    /// The row of the column before this one whose folder this is.
    pub(crate) fn from(&self) -> Option<EntryId> {
        self.from
    }

    /// Appends every [`EntryId`] currently referenced by this listing into `out`.
    pub(crate) fn collect_ids(&self, out: &mut impl Extend<EntryId>) {
        out.extend(self.rows.iter().map(|row| row.id));
        if let Some(from) = self.from {
            out.extend(std::iter::once(from));
        }
        if let Some(pending) = &self.pending_rename {
            out.extend(std::iter::once(pending.id));
        }
    }

    /// The file type of the row shown at `index`.
    #[cfg(test)]
    pub(crate) fn group_at(&self, index: usize) -> Option<TypeGroup> {
        self.rows.get(self.position_at(index)?)?.group
    }

    /// What the row the view shows at `index` is, as assistive technology hears it.
    pub(crate) fn description<'a>(&self, index: usize, words: &'a Words) -> Option<&'a str> {
        let row = self.rows.get(self.position_at(index)?)?;
        Some(&words.0[row.described as usize])
    }
}

impl EntrySource for Column {
    fn len(&self) -> usize {
        self.shown.len()
    }

    fn id_at(&self, index: usize) -> EntryId {
        self.rows[self.shown[index]].id
    }

    fn index_of(&self, id: EntryId) -> Option<usize> {
        let position = *self.positions.get(&id)?;
        if self.is_grouped() || self.plugin_sort.is_some() {
            return self
                .back
                .get(position)
                .copied()
                .filter(|index| *index != usize::MAX);
        }
        self.shown.binary_search(&position).ok()
    }

    fn is_selectable(&self, index: usize) -> bool {
        !self.worn.unselectable_files() || self.rows[self.shown[index]].is_folder()
    }

    fn entry(&self, index: usize) -> Entry<'_> {
        let row = &self.rows[self.shown[index]];
        let display_name = self
            .pending_rename
            .as_ref()
            .filter(|pending| pending.id == row.id)
            .map(|pending| pending.name.as_ref());
        let (color, glyph) = self.worn.get(row.id).unwrap_or((None, None));
        let has_glyph = glyph.is_some();
        let entry = Entry::new(row.id, row.name_str(), row.kind, row.icon)
            .hidden(row.is_hidden())
            .maybe_display_name(display_name)
            .maybe_icon_category(row.category)
            .maybe_color(color)
            .maybe_glyph(glyph);
        let allow_thumbnail = !has_glyph && (!row.rendered_model || self.worn.stl_thumbnails());
        match row.thumbnail.filter(|_| allow_thumbnail) {
            Some(key) => entry.thumbnail(key),
            None => entry,
        }
    }
}

#[cfg(test)]
mod tests;
