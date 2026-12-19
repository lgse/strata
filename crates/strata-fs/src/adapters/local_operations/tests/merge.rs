// SPDX-License-Identifier: MIT

use std::{os::unix::fs::MetadataExt, sync::atomic::Ordering};

use rustix::io::Errno;

use super::super::{fs_ops::System, placement::probe};
use super::copy::{
    assert_files, block_on, fq_at, fq_pair, gf, learn_in_place, paste_item, paste_req, q_after,
    q_before, q_fail, q_mt, qd, set_mode, write_files,
};
use super::fs_quirks::{self as fq, Op, Racer, Support, Trash, hold};
use super::*;
use crate::services::TransferConflict as TC;
use crate::{
    adapters::volume::learn_mount_capability,
    services::{KeptCause, KeptItem, PlacedSnapshot, ReplacedOriginal},
};

mod applying;
mod aside_rollback;
mod undo_cleanup;
mod undo_restore;

type UndoParts = (
    Vec<Location>,
    Vec<Location>,
    HashMap<Location, PlacedSnapshot>,
);

#[cfg(feature = "test-support")]
fn register_test_resources() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        gio::resources_register_include!("strata.gresource").expect("register test resources");
    });
}

fn aside_folder(target: &Path) -> io::Result<Option<String>> {
    Ok(names(target)?
        .into_iter()
        .find(|n| n.starts_with(".strata-merge-")))
}

fn merge_through_trash(
    src: &Path,
    dst: &Path,
    moving: bool,
    copy: CopyStep,
) -> (Result<(), glib::Error>, Vec<MergePlan>) {
    let (plans, on_merged) = recorded_plans();
    let res = block_on(merge_local_with(
        gf(src),
        gf(dst),
        moving,
        gio::Cancellable::new(),
        None,
        hooks(
            NamePolicy::default(),
            copy,
            Rc::new(trash_stage_overwrite),
            &on_merged,
        ),
    ));
    (res, plans.take())
}

fn real_copy() -> CopyStep {
    super::super::merge_copy(None, NamePolicy::default())
}

fn dirs() -> io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let root = tempfile::tempdir()?;
    let (s, t) = (root.path().join("source"), root.path().join("target"));
    Ok((root, s, t))
}

fn rename_stage(staging: PathBuf) -> (StageOverwrite, Rc<RefCell<Vec<Location>>>) {
    fs::create_dir_all(&staging).expect("staging dir");
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (rec, idx) = (calls.clone(), Rc::new(Cell::new(0usize)));
    let stage: StageOverwrite = Rc::new(move |loc: Location, _| {
        rec.borrow_mut().push(loc.clone());
        let i = idx.replace(idx.get() + 1);
        let staging = staging.clone();
        Box::pin(async move {
            let p = loc.native_path().ok_or_else(|| io_error("no path"))?;
            fs::rename(p, staging.join(format!("staged-{i}"))).map_err(io_error)?;
            Ok(None)
        })
    });
    (stage, calls)
}

fn recorded_plans() -> (Rc<RefCell<Vec<MergePlan>>>, impl Fn(MergePlan)) {
    let plans = Rc::new(RefCell::new(Vec::new()));
    let rec = plans.clone();
    (plans, move |p| rec.borrow_mut().push(p))
}

fn placed_paths(placed: &HashMap<Location, PlacedSnapshot>) -> Vec<PathBuf> {
    let mut paths: Vec<_> = placed
        .keys()
        .filter_map(|l| l.native_path().map(Path::to_path_buf))
        .collect();
    paths.sort();
    paths
}

fn staged_trash_fixture(
    root: &Path,
    name: &str,
    orig: &Path,
    data: &[u8],
) -> Result<RestoreEntry, Box<dyn Error>> {
    let trash = trash_in(root);
    fs::create_dir_all(trash.join("files"))?;
    fs::create_dir_all(trash.join("info"))?;
    let staged = trash.join("files").join(name);
    fs::write(&staged, data)?;
    let info = trash.join("info").join(format!("{name}.trashinfo"));
    fs::write(
        &info,
        format!(
            "[Trash Info]\nPath={}\nDeletionDate=2026-01-01T00:00:00\n",
            orig.display()
        ),
    )?;
    Ok(RestoreEntry {
        source: Location::local(&staged),
        display_name: name.into(),
        original_target: Some(Location::local(orig)),
        trash_info: Some(info),
        confirmed_destination: None,
        physical_path: Some(staged),
    })
}

fn staged_trash_folder(
    root: &Path,
    name: &str,
    orig: &Path,
    files: &[(&str, &str)],
) -> Result<RestoreEntry, Box<dyn Error>> {
    let entry = staged_trash_fixture(root, name, orig, b"")?;
    let staged = entry.physical_path.clone().ok_or("staged path")?;
    fs::remove_file(&staged)?;
    write_files(&staged, files)?;
    Ok(entry)
}

fn staged_lookup(entries: HashMap<PathBuf, RestoreEntry>) -> StagedOriginalLookup {
    let entries = RefCell::new(entries);
    Rc::new(move |loc, _| {
        let entry = loc
            .native_path()
            .and_then(|p| entries.borrow_mut().remove(p));
        Box::pin(async move {
            entry.ok_or_else(|| {
                glib::Error::new(
                    gio::IOErrorEnum::NotFound,
                    "The original is no longer in Trash",
                )
            })
        })
    })
}

fn undo_parts(plans: Vec<MergePlan>) -> UndoParts {
    let mut parts = UndoParts::default();
    for p in plans {
        parts.0.extend(p.created);
        parts.1.extend(p.overwritten);
        parts.2.extend(p.placed);
    }
    parts
}

fn run_undo(parts: UndoParts, lookup: StagedOriginalLookup) -> Vec<OperationEvent> {
    undo_merge(1616, parts, gio::Cancellable::new(), lookup)
}

fn undo_merge(
    id: u64,
    parts: UndoParts,
    c: gio::Cancellable,
    lookup: StagedOriginalLookup,
) -> Vec<OperationEvent> {
    undo_merge_cancelling(id, parts, (c, lookup), |_| false)
}

fn undo_merge_cancelling(
    id: u64,
    parts: UndoParts,
    (c, lookup): (gio::Cancellable, StagedOriginalLookup),
    cancel_on: impl Fn(&OperationEvent) -> bool + 'static,
) -> Vec<OperationEvent> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (emitted, c2) = (events.clone(), c.clone());
    let emit = Rc::new(move |ev: OperationEvent| {
        if cancel_on(&ev) {
            let c3 = c2.clone();
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                c3.cancel();
                glib::ControlFlow::Break
            });
        }
        emitted.borrow_mut().push(ev);
    });
    block_on(run_merge_undo(
        OperationRequestId(id),
        parts,
        emit,
        c,
        lookup,
    ));
    events.take()
}

fn kept_in_trash(events: &[OperationEvent]) -> Vec<KeptItem> {
    events
        .iter()
        .filter_map(|e| match e {
            OperationEvent::ItemsReported { report, .. } => Some(report.kept_in_trash.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn kept_items(events: &[OperationEvent]) -> Vec<Location> {
    events
        .iter()
        .filter_map(|e| match e {
            OperationEvent::ItemKept { location, .. } => Some(location.clone()),
            _ => None,
        })
        .collect()
}

fn restored(events: &[OperationEvent]) -> Option<Vec<Location>> {
    match events.last() {
        Some(OperationEvent::Restored { restored, .. }) => Some(restored.clone()),
        _ => None,
    }
}

fn changed_after(loc: &Path) -> Vec<KeptItem> {
    vec![KeptItem {
        location: Location::local(loc),
        cause: KeptCause::ReplacementChanged,
    }]
}

fn trash_in(root: &Path) -> PathBuf {
    root.join(format!(".Trash-{}", rustix::process::getuid().as_raw()))
}

fn loc(p: impl AsRef<Path>) -> Location {
    Location::local(p.as_ref())
}

fn staged_map(
    root: &Path,
    items: &[(&str, &Path, &[u8])],
) -> Result<StagedOriginalLookup, Box<dyn Error>> {
    let mut map = HashMap::new();
    for &(name, orig, data) in items {
        map.insert(
            orig.to_path_buf(),
            staged_trash_fixture(root, name, orig, data)?,
        );
    }
    Ok(staged_lookup(map))
}

fn no_staged() -> StagedOriginalLookup {
    staged_lookup(HashMap::new())
}

fn without_trash(mut q: Quirks) -> Quirks {
    q.trash = Trash::Unsupported;
    q
}

fn merge_into(src: &Path, dst: &Path, on_merged: &dyn Fn(MergePlan)) -> Result<(), glib::Error> {
    merge_file_into(gf(src), dst, on_merged)
}

fn merge_file_into(
    src: gio::File,
    dst: &Path,
    on_merged: &dyn Fn(MergePlan),
) -> Result<(), glib::Error> {
    block_on(merge_local(
        src,
        gf(dst),
        false,
        gio::Cancellable::new(),
        on_merged,
    ))
}

fn merge_hooked(src: gio::File, dst: &Path, hooks: MergeHooks<'_>) -> Result<(), glib::Error> {
    block_on(merge_local_with(
        src,
        gf(dst),
        false,
        gio::Cancellable::new(),
        None,
        hooks,
    ))
}

fn hooks<'a>(
    names: NamePolicy,
    copy_into_target: CopyStep,
    stage_overwrite: StageOverwrite,
    on_merged: &'a dyn Fn(MergePlan),
) -> MergeHooks<'a> {
    MergeHooks {
        names,
        operation: None,
        copy_into_target,
        stage_overwrite,
        on_merged,
        progress: None,
    }
}

fn merge_staged(
    src: &Path,
    dst: &Path,
    stage: StageOverwrite,
    on_merged: &dyn Fn(MergePlan),
) -> Result<(), glib::Error> {
    merge_hooked(
        gf(src),
        dst,
        hooks(NamePolicy::default(), real_copy(), stage, on_merged),
    )
}

fn locations_in(dir: &Path, items: &[&str]) -> HashSet<Location> {
    items.iter().map(|n| Location::local(dir.join(n))).collect()
}

fn cancel_outcome(events: &[OperationEvent], ctx: &str) -> [Vec<Location>; 3] {
    let Some(OperationEvent::Cancelled { result, .. }) = events.last() else {
        panic!("{ctx}: expected cancel, got {events:?}")
    };
    [
        result.completed.clone(),
        result.failed.clone(),
        result.not_attempted.clone(),
    ]
}

fn assert_kept_in_trash(ev: &[OperationEvent], (trash, name): (&Path, &str), placed: &Path) {
    assert!(
        kept_in_trash(ev) == changed_after(placed)
            && trash.join(format!("info/{name}.trashinfo")).exists()
    );
}
