// SPDX-License-Identifier: MIT

use std::{cell::Cell, ffi::OsString, rc::Rc};

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    app::{Browser, BrowserEvent},
    services::{DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError},
};

use super::{Change, read, replay};
use crate::{listing::Load, slots::Ids};

struct StubSource {
    truncated: Rc<Cell<bool>>,
}

impl StubSource {
    fn new(truncated: bool) -> (Self, Rc<Cell<bool>>) {
        let flag = Rc::new(Cell::new(truncated));
        (
            Self {
                truncated: flag.clone(),
            },
            flag,
        )
    }
}

fn stub_entry(parent: &Location, name: &str) -> FileEntry {
    FileEntry {
        location: parent.child(std::ffi::OsStr::new(name)).expect("child"),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(12),
        modified_unix_seconds: MetadataValue::Unavailable,
        created_unix_seconds: MetadataValue::Unavailable,
        recent_unix_seconds: MetadataValue::Unavailable,
        recent_uri: None,
        mode: MetadataValue::Unavailable,
        image_dimensions: MetadataValue::Unavailable,
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

impl FileSource for StubSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![stub_entry(&request.location, "alpha.txt")],
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: self.truncated.get(),
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

fn loaded_states(changes: &[Change]) -> Vec<(usize, Load, bool)> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Loaded {
                depth,
                load,
                truncated,
                ..
            } => Some((*depth, load.clone(), *truncated)),
            _ => None,
        })
        .collect()
}

#[test]
fn load_finished_reload_failure_and_replay_track_truncated_state() {
    let (source, truncated) = StubSource::new(true);
    let browser = Browser::new(Rc::new(source));
    let ids = Ids::default();

    let partial = Location::local("/partial");
    browser.navigate(partial.clone());
    let replayed = replay(&browser, &ids);
    assert_eq!(
        loaded_states(&replayed.changes),
        vec![(0, Load::Listed, true)],
        "replay carries snapshot.truncated for a truncated column"
    );

    let finished_truncated = read(
        &BrowserEvent::LoadFinished {
            depth: 0,
            truncated: true,
        },
        &browser,
        &ids,
    );
    assert_eq!(
        loaded_states(&finished_truncated.changes),
        vec![(0, Load::Listed, true)]
    );

    let reloaded = read(&BrowserEvent::ColumnReloaded { depth: 0 }, &browser, &ids);
    assert_eq!(
        loaded_states(&reloaded.changes),
        vec![(0, Load::Loading, false)],
        "ColumnReloaded clears truncated while reloading"
    );

    let failed = read(
        &BrowserEvent::LoadFailed {
            depth: 0,
            message: "Permission denied".to_owned(),
            administrator: None,
        },
        &browser,
        &ids,
    );
    assert_eq!(
        loaded_states(&failed.changes),
        vec![(0, Load::Failed("Permission denied".to_owned()), false)],
        "LoadFailed clears truncated"
    );

    truncated.set(false);
    browser.refresh_columns_at(&partial);
    let after_refresh = replay(&browser, &ids);
    assert_eq!(
        loaded_states(&after_refresh.changes),
        vec![(0, Load::Listed, false)],
        "subsequent non-truncated refresh clears snapshot.truncated"
    );
}
