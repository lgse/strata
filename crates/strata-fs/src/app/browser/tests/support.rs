// SPDX-License-Identifier: MIT

use super::*;

type OpId = OperationRequestId;
type OpEv = OperationEvent;

macro_rules! has_ev {
    ($events:expr, $pat:pat $(if $guard:expr)? $(,)?) => {
        $events.borrow().iter().any(|e| matches!(e, $pat $(if $guard)?))
    };
}
pub(in crate::app::browser) use has_ev;

macro_rules! count_ev {
    ($events:expr, $pat:pat $(if $guard:expr)? $(,)?) => {
        $events.borrow().iter().filter(|e| matches!(e, $pat $(if $guard)?)).count()
    };
}
pub(in crate::app::browser) use count_ev;

pub(in crate::app::browser) fn loc(path: &str) -> Location {
    Location::local(path)
}

pub(in crate::app::browser) fn uri(s: &str) -> Location {
    Location::uri(s)
}

pub(in crate::app::browser) fn any_loc(path: &str) -> Location {
    if path.contains("://") {
        uri(path)
    } else {
        loc(path)
    }
}

pub(in crate::app::browser) struct PendingSource;
impl FileSource for PendingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, _: DirectoryRequest, _: DirectoryEmit) -> LoadHandle {
        LoadHandle::new(|| {})
    }
}

pub(in crate::app::browser) fn batch_event(
    request_id: RequestId,
    entries: Vec<FileEntry>,
) -> DirectoryEvent {
    DirectoryEvent::Batch {
        request_id,
        entries,
    }
}

pub(super) fn paste_item(source: Location) -> PasteItem {
    PasteItem {
        source,
        conflict: TransferConflict::FailIfExists,
        target_name: None,
    }
}

pub(super) fn op_failed(request_id: OpId, msg: &str) -> OpEv {
    OpEv::Failed {
        request_id,
        message: msg.into(),
        password_failure: None,
    }
}

pub(super) fn op_tfail(request_id: OpId, completed_locations: Vec<Location>, msg: &str) -> OpEv {
    OpEv::TransferFailed {
        request_id,
        completed_locations,
        message: msg.into(),
    }
}

pub(super) fn op_moved(request_id: OpId, from: Location, to: Location, merged: bool) -> OpEv {
    OpEv::ItemMoved {
        request_id,
        from,
        to,
        merged,
    }
}

pub(super) fn op_trashed(request_id: OpId, location: Location, identity: ItemIdentity) -> OpEv {
    OpEv::ItemTrashed {
        request_id,
        location,
        identity,
    }
}

pub(super) fn op_cancelled(request_id: OpId) -> OpEv {
    OpEv::Cancelled {
        request_id,
        result: Default::default(),
    }
}

pub(super) fn op_deleted(request_id: OpId, locations: Vec<Location>) -> OpEv {
    OpEv::Deleted {
        request_id,
        locations,
    }
}

pub(super) fn op_pasted(request_id: OpId, locations: Vec<Location>) -> OpEv {
    OpEv::Pasted {
        request_id,
        locations,
    }
}

pub(super) fn op_restored(
    request_id: OpId,
    locations: Vec<Location>,
    restored: Vec<Location>,
) -> OpEv {
    OpEv::Restored {
        request_id,
        locations,
        restored,
    }
}

pub(super) fn op_progress(request_id: OpId, count: usize, created: Option<Location>) -> OpEv {
    OpEv::TransferProgress {
        request_id,
        completed_items: count,
        completed_files: count,
        total_files: Some(count),
        current_file: created.as_ref().map(Location::display_name),
        transferred_bytes: 0,
        total_bytes: Some(0),
        created_location: created,
    }
}

pub(super) fn reset_undo() {
    PENDING_UNDO.with(|p| *p.borrow_mut() = UndoState::default());
}

pub(super) fn move_rec(from: &str, to: &str) -> MoveRecord {
    MoveRecord {
        original: loc(from),
        current: loc(to),
        renamed: Vec::new(),
        replaced: None,
    }
}

pub(in crate::app::browser) fn observe_events(browser: &Browser) -> Rc<RefCell<Vec<BrowserEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let obs = events.clone();
    browser.observe(move |e| obs.borrow_mut().push(e.clone()));
    events
}

pub(in crate::app::browser) fn lock_async() -> impl Drop {
    crate::test_support::ASYNC_MAIN_CONTEXT_DEFAULT
        .lock()
        .expect("async lock")
}

pub(in crate::app::browser) fn meta_update(location: Location) -> MetadataUpdate {
    MetadataUpdate {
        location,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
    }
}

pub(in crate::app::browser) fn finish_event(request_id: RequestId) -> DirectoryEvent {
    DirectoryEvent::Finished {
        request_id,
        truncated: false,
        can_trash: None,
        can_delete: None,
    }
}

pub(super) fn assert_invalid_creation_is_rejected(name: &str, create: impl FnOnce(&Rc<Browser>)) {
    let expected = validate_basename(name).expect_err("err");
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = observe_events(&browser);
    create(&browser);
    assert!(browser.current_operation.get().is_none() && browser.operation_load.borrow().is_none());
    assert!(
        matches!(events.borrow().as_slice(), [BrowserEvent::OperationFailed { message, .. }] if message == expected)
    );
}

pub(super) type WatchCallback = Rc<dyn Fn(DirectoryChange)>;

#[derive(Default)]
pub(super) struct FolderIdentities(RefCell<HashMap<Location, ItemIdentity>>);

pub(super) fn trash_undo(locations: Vec<Location>) -> UndoEntry {
    UndoEntry::Trash {
        locations,
        originals: HashMap::new(),
    }
}

pub(super) fn folder_identity(inode: u64, born: i64) -> ItemIdentity {
    ItemIdentity {
        evidence: Evidence {
            device: 1,
            inode,
            kind: rustix::fs::FileType::Directory,
            birth: Some((born, 0)),
            handle: None,
            attributes: None,
        },
        traits: IdentityTraits {
            numbers: InodeNumbers::Kept,
            folder_births: true,
            made_up_births: false,
        },
    }
}

pub(super) fn identified_stamp(identity: ItemIdentity) -> DirectoryStamp {
    DirectoryStamp {
        modified: (0, 0),
        changed: Some((0, 0)),
        identity: Some(identity),
        mount: Some(MountToken::Native(1)),
        outside_writers: false,
        coarse_window: None,
        daemon_cache: None,
        read_at: std::time::UNIX_EPOCH,
    }
}

impl FolderIdentities {
    pub(super) fn identify(&self, location: &Location) {
        let mut ids = self.0.borrow_mut();
        let n = ids.len() as u64 + 1;
        ids.insert(location.clone(), folder_identity(n, n as i64));
    }

    pub(super) fn reuse_inode(&self, from: &Location, to: &Location) {
        let mut ids = self.0.borrow_mut();
        let del = ids.remove(from).expect("ok");
        ids.insert(to.clone(), folder_identity(del.evidence.inode, 1_000));
    }

    pub(super) fn rename(&self, from: &Location, to: &Location) {
        let mut ids = self.0.borrow_mut();
        let id = ids.remove(from).expect("ok");
        ids.insert(to.clone(), id);
    }

    pub(super) fn stamp(&self, req: &DirectoryRequest, emit: &DirectoryEmit) {
        if let Some(id) = self.0.borrow().get(&req.location).copied() {
            emit(DirectoryEvent::Stamp {
                request_id: req.id,
                stamp: Box::new(identified_stamp(id)),
            });
        }
    }

    pub(super) fn find(
        &self,
        departed: &Location,
        identity: ItemIdentity,
        missing: impl Fn(&Location) -> bool,
    ) -> Option<Location> {
        let (mut cur, mut below) = (departed.clone(), Vec::new());
        let searched = loop {
            let p = cur.parent()?;
            if !missing(&p) {
                break p;
            }
            below.push(cur.file_name()?);
            cur = p;
        };
        let under = |l: &Location| {
            below
                .iter()
                .try_fold(l.clone(), |f, n| {
                    (f.file_name().as_ref() == Some(n))
                        .then(|| f.parent())
                        .flatten()
                })
                .and_then(|r| r.parent())
                == Some(searched.clone())
        };
        self.0
            .borrow()
            .iter()
            .find(|(l, c)| identity.same(c) && under(l))
            .map(|(l, _)| l.clone())
    }

    pub(super) fn rename_tree(&self, from: &Location, to: &Location) -> Vec<Location> {
        let mut ids = self.0.borrow_mut();
        let moved: Vec<_> = ids.keys().filter(|l| l.is_within(from)).cloned().collect();
        for l in &moved {
            let id = ids.remove(l).expect("ok");
            ids.insert(l.rebase(from, to).expect("ok"), id);
        }
        moved
    }
}

pub(super) fn fixture_entry(path: &str) -> FileEntry {
    entry_at(loc(path), EntryKind::File)
}

pub(super) fn directory_entry(path: &str) -> FileEntry {
    entry_at(loc(path), EntryKind::Directory)
}

pub(in crate::app::browser) fn entry_at(location: Location, kind: EntryKind) -> FileEntry {
    let name = location.display_name();
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: OsString::from(name.clone()),
        display_name: name,
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

pub(super) fn batch_entry(name: &str) -> FileEntry {
    entry_at(loc(&format!("/fixture/{name}")), EntryKind::File)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LocationChange {
    Relocated(Location, Location, bool),
    Removed(Location, Option<ItemIdentity>),
    Restored(Location, Option<ItemIdentity>),
}

pub(super) fn location_changes(events: &[BrowserEvent]) -> Vec<LocationChange> {
    events
        .iter()
        .filter_map(|e| match e {
            BrowserEvent::ItemRelocated { from, to, merged } => {
                Some(LocationChange::Relocated(from.clone(), to.clone(), *merged))
            }
            BrowserEvent::ItemRemoved {
                location,
                trash_identity,
            } => Some(LocationChange::Removed(location.clone(), *trash_identity)),
            BrowserEvent::ItemRestored { location, identity } => {
                Some(LocationChange::Restored(location.clone(), *identity))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn relocated(from: &Location, to: &Location) -> LocationChange {
    LocationChange::Relocated(from.clone(), to.clone(), false)
}

pub(super) fn removed(location: &Location) -> LocationChange {
    LocationChange::Removed(location.clone(), None)
}

pub(in crate::app::browser) fn pump_until(cond: impl Fn() -> bool) {
    let dl = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !cond() && std::time::Instant::now() < dl {
        glib::MainContext::default().iteration(true);
    }
}

pub(in crate::app::browser) fn drain_main_context() {
    let ctx = glib::MainContext::default();
    while ctx.iteration(false) {}
}

pub(super) fn finish_count(events: &RefCell<Vec<BrowserEvent>>) -> usize {
    count_ev!(events, BrowserEvent::SortingFinished { .. })
}

pub(super) fn replaced_count(events: &RefCell<Vec<BrowserEvent>>) -> usize {
    count_ev!(events, BrowserEvent::EntriesReplaced { .. })
}

pub(in crate::app::browser) fn column_names(browser: &Browser, depth: usize) -> Vec<String> {
    browser.state.borrow().columns[depth]
        .entries
        .iter()
        .map(|e| e.display_name.clone())
        .collect()
}

pub(super) fn staged_entry(
    name: &str,
    kind: EntryKind,
    size: MetadataValue<u64>,
    modified: i64,
) -> FileEntry {
    FileEntry {
        kind,
        size,
        modified_unix_seconds: MetadataValue::Known(modified),
        ..batch_entry(name)
    }
}
