// SPDX-License-Identifier: MIT

use super::*;

pub(super) struct FakeFileSource;
pub(super) struct RestoredSortingSource;
pub(super) struct FilePreviewSource;
pub(super) struct OpenChildBesideFileSource;
pub(super) struct RejectingFileSource;
pub(super) struct NotMountedFileSource;
pub(super) struct ArchiveFileSource;
pub(super) struct RetryFileSource {
    pub(super) attempts: Rc<Cell<usize>>,
}
pub(super) struct TrackingFileSource {
    pub(super) cancellations: Rc<Cell<usize>>,
}
pub(super) struct RecordingFileSource {
    pub(super) request_count: Rc<Cell<usize>>,
}
pub(super) struct WatchingFileSource {
    pub(super) notify: Rc<RefCell<Option<WatchCallback>>>,
}
pub(super) type CapturedLoad = Rc<RefCell<Option<(RequestId, DirectoryEmit)>>>;
pub(super) struct BatchReplaySource {
    pub(super) captured: CapturedLoad,
}

#[derive(Default)]
pub(super) struct MapSource {
    pub(super) listings: RefCell<HashMap<Location, Vec<FileEntry>>>,
    pub(super) unmounted: Option<Location>,
    pub(super) missing_if_absent: bool,
}

fn list_entries(req: &DirectoryRequest, emit: &DirectoryEmit, entries: Vec<FileEntry>) {
    emit(batch_event(req.id, entries));
    emit(finish_event(req.id));
}

fn sized_file(path: &str, size: u64) -> FileEntry {
    FileEntry {
        size: MetadataValue::Known(size),
        modified_unix_seconds: MetadataValue::Known(1),
        ..fixture_entry(path)
    }
}

fn ok_handle() -> LoadHandle {
    LoadHandle::new(|| {})
}

macro_rules! static_source {
    ($ty:ty, |$req:ident| $entries:expr) => {
        impl FileSource for $ty {
            fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
                Ok(())
            }
            fn enumerate(&self, $req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
                list_entries(&$req, &emit, $entries);
                ok_handle()
            }
        }
    };
}

macro_rules! enum_source {
    ($ty:ty, |$self:ident, $req:ident, $emit:ident| $body:expr) => {
        impl FileSource for $ty {
            fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> { Ok(()) }
            fn enumerate(&$self, $req: DirectoryRequest, $emit: DirectoryEmit) -> LoadHandle { $body }
        }
    };
}

macro_rules! err_source {
    ($ty:ty, |$loc:ident| $err:expr) => {
        impl FileSource for $ty {
            fn validate_location(&self, $loc: &Location) -> Result<(), LocationValidationError> {
                Err($err)
            }
            fn enumerate(&self, _: DirectoryRequest, _: DirectoryEmit) -> LoadHandle {
                ok_handle()
            }
        }
    };
}

static_source!(FakeFileSource, |_r| vec![directory_entry("/fixture/child")]);
static_source!(FilePreviewSource, |_r| vec![sized_file(
    "/fixture/example.conf",
    12
)]);
static_source!(RestoredSortingSource, |_r| vec![
    FileEntry {
        size: MetadataValue::Known(5),
        ..batch_entry("small")
    },
    FileEntry {
        size: MetadataValue::Known(20),
        ..batch_entry("large")
    },
]);
static_source!(OpenChildBesideFileSource, |r| {
    if r.location == loc("/fixture") {
        vec![
            directory_entry("/fixture/child"),
            sized_file("/fixture/example.conf", 12),
        ]
    } else {
        Vec::new()
    }
});
static_source!(ArchiveFileSource, |_r| vec![
    sized_file("/fixture/archive.zip", 100),
    sized_file("/fixture/notes.txt", 20),
    FileEntry {
        size: MetadataValue::Known(50),
        modified_unix_seconds: MetadataValue::Known(1),
        ..entry_at(
            uri("sftp://example.com/remote-archive.zip"),
            EntryKind::File
        )
    },
    FileEntry {
        kind: EntryKind::Other,
        ..sized_file("/fixture/socket.zip", 0)
    },
]);

enum_source!(RecordingFileSource, |self, _r, _e| {
    self.request_count.set(self.request_count.get() + 1);
    ok_handle()
});
enum_source!(TrackingFileSource, |self, _r, _e| {
    let c = self.cancellations.clone();
    LoadHandle::new(move || c.set(c.get() + 1))
});
enum_source!(BatchReplaySource, |self, req, emit| {
    self.captured.replace(Some((req.id, emit)));
    ok_handle()
});
enum_source!(RetryFileSource, |self, req, emit| {
    let n = self.attempts.get();
    self.attempts.set(n + 1);
    if n == 0 {
        emit(DirectoryEvent::Failed {
            request_id: req.id,
            message: "temporarily unavailable".into(),
            refused: false,
            denied: false,
            not_mounted: false,
        });
    } else {
        list_entries(&req, &emit, vec![directory_entry("/fixture/recovered")]);
    }
    ok_handle()
});
err_source!(RejectingFileSource, |_l| {
    LocationValidationError::Inaccessible
});
err_source!(NotMountedFileSource, |l| {
    LocationValidationError::NotMounted(l.clone())
});

impl FileSource for WatchingFileSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        list_entries(&req, &emit, vec![directory_entry("/fixture/child")]);
        ok_handle()
    }
    fn watch(&self, _: Location, _: bool, notify: WatchCallback) -> Option<LoadHandle> {
        self.notify.replace(Some(notify));
        Some(ok_handle())
    }
}

impl FileSource for MapSource {
    fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
        if self.unmounted.as_ref() == Some(l) {
            return Err(LocationValidationError::NotMounted(l.clone()));
        }
        if self.missing_if_absent && !self.listings.borrow().contains_key(l) {
            return Err(LocationValidationError::Missing);
        }
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if let Some(entries) = self.listings.borrow().get(&req.location).cloned() {
            emit(batch_event(req.id, entries));
        }
        emit(finish_event(req.id));
        ok_handle()
    }
}
