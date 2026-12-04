// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone)]
pub(super) enum FillAnswer {
    Complete(Vec<(&'static str, u64)>),
    Chunks(Vec<Vec<(&'static str, u64)>>, MetadataOutcome),
    Never,
}

pub(super) struct FillCall {
    pub(super) id: RequestId,
    pub(super) full: bool,
    pub(super) include_icon_details: bool,
    pub(super) entries: Vec<Location>,
    pub(super) emit: DirectoryEmit,
}

pub(super) type DirectoryEmit = Rc<dyn Fn(DirectoryEvent)>;

#[derive(Default)]
pub(super) struct ScriptedSource {
    pub(super) files: Vec<&'static str>,
    pub(super) dirs: Vec<&'static str>,
    pub(super) uri_base: Option<&'static str>,
    pub(super) script: RefCell<Vec<FillAnswer>>,
    pub(super) fill_calls: RefCell<Vec<FillCall>>,
    pub(super) enumerate_calls: RefCell<Vec<(RequestId, DirectoryEmit)>>,
    pub(super) manual_enumerate: bool,
    pub(super) missing: RefCell<HashSet<Location>>,
    pub(super) unreachable: RefCell<HashSet<Location>>,
    pub(super) identities: FolderIdentities,
    pub(super) watched: bool,
}

impl ScriptedSource {
    pub(super) fn scripted(files: Vec<&'static str>, script: Vec<FillAnswer>) -> Self {
        Self {
            files,
            script: RefCell::new(script),
            ..Self::default()
        }
    }

    pub(super) fn manual(files: Vec<&'static str>, script: Vec<FillAnswer>) -> Self {
        Self {
            manual_enumerate: true,
            ..Self::scripted(files, script)
        }
    }

    pub(super) fn entry_location(&self, name: &str) -> Location {
        match self.uri_base {
            Some(base) => uri(&format!("{base}/{name}")),
            None => loc(&format!("/fixture/{name}")),
        }
    }

    pub(super) fn listed_entry(&self, name: &'static str, is_dir: bool) -> FileEntry {
        let kind = if is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        FileEntry {
            is_hidden: name.starts_with('.'),
            ..entry_at(self.entry_location(name), kind)
        }
    }

    pub(super) fn answer(
        id: RequestId,
        uri_base: Option<&str>,
        answer: FillAnswer,
        emit: &DirectoryEmit,
    ) {
        let locate = |n: &str| {
            uri_base.map_or_else(
                || loc(&format!("/fixture/{n}")),
                |b| uri(&format!("{b}/{n}")),
            )
        };
        let chunk = |rows: &[(&'static str, u64)]| DirectoryEvent::MetadataFilled {
            request_id: id,
            updates: rows
                .iter()
                .map(|(n, sz)| MetadataUpdate {
                    size: MetadataValue::Known(*sz),
                    modified_unix_seconds: MetadataValue::Known(7),
                    ..meta_update(locate(n))
                })
                .collect(),
        };
        let finish = |outcome| {
            emit(DirectoryEvent::MetadataFinished {
                request_id: id,
                outcome,
            })
        };
        match answer {
            FillAnswer::Complete(rows) => {
                emit(chunk(&rows));
                finish(MetadataOutcome::Complete);
            }
            FillAnswer::Chunks(chunks, outcome) => {
                for rows in &chunks {
                    emit(chunk(rows));
                }
                finish(outcome);
            }
            FillAnswer::Never => {}
        }
    }
}

impl FileSource for ScriptedSource {
    fn find_by_identity(
        &self,
        departed: Location,
        identity: ItemIdentity,
        emit: Rc<dyn Fn(Option<Location>)>,
    ) -> LoadHandle {
        emit(
            self.identities
                .find(&departed, identity, |l| self.missing.borrow().contains(l)),
        );
        LoadHandle::new(|| {})
    }

    fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
        if self.missing.borrow().contains(l) {
            Err(LocationValidationError::Missing)
        } else if self.unreachable.borrow().contains(l) {
            Err(LocationValidationError::Unavailable("offline".into()))
        } else {
            Ok(())
        }
    }

    fn supports_metadata_fill(&self, _: &Location) -> bool {
        true
    }

    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if self.manual_enumerate {
            self.enumerate_calls.borrow_mut().push((req.id, emit));
            return LoadHandle::new(|| {});
        }
        self.identities.stamp(&req, &emit);
        let entries = self
            .files
            .iter()
            .map(|n| self.listed_entry(n, false))
            .chain(self.dirs.iter().map(|n| self.listed_entry(n, true)))
            .collect();
        emit(batch_event(req.id, entries));
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }

    fn fill_metadata(&self, req: MetadataRequest, emit: DirectoryEmit) -> LoadHandle {
        let answer = self.script.borrow_mut().pop();
        let id = req.id;
        self.fill_calls.borrow_mut().push(FillCall {
            id,
            full: req.full,
            include_icon_details: req.include_icon_details,
            entries: req.entries,
            emit: emit.clone(),
        });
        if let Some(answer) = answer
            && !matches!(answer, FillAnswer::Never)
        {
            Self::answer(id, self.uri_base, answer, &emit);
        }
        LoadHandle::new(|| {})
    }

    fn watch(&self, _: Location, _: bool, _: WatchCallback) -> Option<LoadHandle> {
        self.watched.then(|| LoadHandle::new(|| {}))
    }
}

pub(super) fn scripted_browser(
    source: ScriptedSource,
) -> (
    Rc<Browser>,
    Rc<RefCell<Vec<BrowserEvent>>>,
    Rc<ScriptedSource>,
) {
    let source = Rc::new(source);
    let browser = Browser::new(source.clone());
    let events = observe_events(&browser);
    (browser, events, source)
}
