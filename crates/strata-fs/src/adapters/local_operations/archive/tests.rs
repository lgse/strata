// SPDX-License-Identifier: MIT

mod compressing;
mod extraction;

use std::{
    cell::RefCell,
    error::Error,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

use rustix::io::Errno;

use super::{
    ArchiveError, copy_with_big_buf,
    fixtures::{
        COMPRESSION_STAGE, FixtureMember, HomeTrashGuard, compress_bytes, stages,
        tempdir_on_home_device, test_file_entry, write_7z_entries, write_members,
        write_tar_entries, write_zip_stored,
    },
};
use crate::{
    adapters::local_operations::{
        LocalOperationProvider,
        tests::{
            base_places_files_by_linking,
            fs_quirks::{FsQuirks, Op, Preset, Quirks, Trash},
        },
    },
    model::Location,
    services::{
        ArchiveFormat, ArchiveMembers, CompressRequest, ExtractRequest, KeptCause, KeptItem,
        LoadHandle, OperationEvent, OperationProvider, OperationRequestId, PasswordFailure,
        RenameCause, RenamedItem, ReplacedOriginal, SkippedItem, SpecialKind, TransferConflict,
    },
    test_support::ASYNC_MAIN_CONTEXT_DEFAULT,
};

fn run_until<H>(
    start: impl FnOnce(Rc<dyn Fn(OperationEvent)>) -> H,
    ends: fn(&OperationEvent) -> bool,
) -> Vec<OperationEvent> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let op = start(Rc::new(move |e| emitted.borrow_mut().push(e)));
    while !events.borrow().iter().any(ends) {
        glib::MainContext::default().iteration(true);
    }
    drop(op);
    events.borrow().clone()
}

fn run_compression(req: CompressRequest) -> Vec<OperationEvent> {
    run_until(
        |emit| LocalOperationProvider.compress(req, emit),
        |e| {
            matches!(
                e,
                OperationEvent::Compressed { .. } | OperationEvent::Failed { .. }
            )
        },
    )
}

fn run_extraction(req: ExtractRequest) -> Vec<OperationEvent> {
    run_until(
        |emit| LocalOperationProvider.extract(req, emit),
        |e| {
            matches!(
                e,
                OperationEvent::Extracted { .. } | OperationEvent::Failed { .. }
            )
        },
    )
}

fn serial() -> Result<crate::test_support::MainContextGuard<'static>, String> {
    ASYNC_MAIN_CONTEXT_DEFAULT.lock().map_err(|e| e.to_string())
}

fn zip_request(src: &Path, dest: &Path, name: &str, conflict: TransferConflict) -> CompressRequest {
    CompressRequest {
        id: OperationRequestId(1),
        entries: vec![test_file_entry(src)],
        destination: Location::local(dest),
        archive_name: name.to_owned(),
        conflict,
        format: ArchiveFormat::Zip,
        password: None,
    }
}

fn extract_request(id: u64, archive: &Path, dest: &Path) -> ExtractRequest {
    ExtractRequest {
        id: OperationRequestId(id),
        entry: test_file_entry(archive),
        destination: Location::local(dest),
        created_destination: false,
        password: None,
        members: None,
    }
}

fn entry_names(dir: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let mut names = fs::read_dir(dir)?
        .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<Vec<_>, std::io::Error>>()?;
    names.sort();
    Ok(names)
}

fn expect_extracted_as(events: &[OperationEvent], first: &str) {
    assert!(
        matches!(events.last(), Some(OperationEvent::Extracted { first_name: Some(n), .. }) if n == first),
        "{first}: {events:?}"
    );
}
