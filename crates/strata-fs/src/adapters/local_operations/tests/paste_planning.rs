// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::symlink,
    sync::atomic::{AtomicUsize, Ordering},
};

use rustix::io::Errno;

use super::super::owed::Limits;
use super::copy::{
    assert_files, block_on, dirs, fq_at, gf, paste_item, paste_req, q_fail, qd, write_files,
};
use super::fs_quirks::{Op, Racer};
use super::sync::LimitsGuard;
use super::*;
use crate::services::{RenameCause, TransferConflict as TC};

const TREE: [(&str, &str); 3] = [
    ("folder/a.txt", "12345"),
    ("folder/sub/b.txt", "678"),
    ("folder/sub/deep/c.txt", "9"),
];
const TREE_TOTAL: (Option<u64>, Option<usize>) = (Some(9), Some(3));

fn reads_inside_folder(scope: &FsQuirks) -> bool {
    scope.calls().iter().any(|call| {
        matches!(call.op, Op::Size | Op::ListChunks | Op::OpenAt)
            && call
                .names
                .iter()
                .any(|name| ["a.txt", "sub"].contains(&name.to_string_lossy().as_ref()))
    })
}

/// The last totals, once no count went back or passed its total.
fn steady_totals(events: &[OperationEvent]) -> (Option<u64>, Option<usize>) {
    let (mut last, mut totals) = ((0, 0), (None, None));
    for event in events {
        let OperationEvent::TransferProgress {
            completed_files,
            total_files,
            transferred_bytes,
            total_bytes,
            ..
        } = event
        else {
            continue;
        };
        assert!(*transferred_bytes >= last.0 && *completed_files >= last.1);
        assert!(total_bytes.is_none_or(|total| *transferred_bytes <= total));
        assert!(total_files.is_none_or(|total| *completed_files <= total));
        (last, totals) = (
            (*transferred_bytes, *completed_files),
            (*total_bytes, *total_files),
        );
    }
    totals
}

fn settled(start: impl FnOnce(Rc<dyn Fn(OperationEvent)>) -> LoadHandle) -> Vec<OperationEvent> {
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let _operation = start(Rc::new(move |event| emitted.borrow_mut().push(event)));
    drive_until_transfer_settles(&events);
    events.take()
}

fn paste(request: PasteRequest) -> Vec<OperationEvent> {
    settled(|emit| LocalOperationProvider.paste(request, emit))
}

fn undo(folder: &Path, original: &Path) -> Vec<OperationEvent> {
    let record = MoveRecord {
        original: Location::local(original),
        current: Location::local(folder),
        renamed: vec![],
        replaced: None,
    };
    let request = UndoMoveRequest {
        names: NameMode::Keep,
        cleanup_locations: vec![],
        id: OperationRequestId(7),
        items: vec![UndoMoveItem {
            record,
            conflict: TC::FailIfExists,
        }],
    };
    settled(|emit| LocalOperationProvider.undo_move(request, emit))
}

fn assert_pasted(events: &[OperationEvent], case: &str) {
    let last = terminal_transfer(events);
    assert!(
        matches!(last, Some(OperationEvent::Pasted { .. })),
        "{case}: {last:?}"
    );
}

#[test]
fn a_moved_folder_is_read_only_once_a_rename_cannot_take_it() -> Result<(), Box<dyn Error>> {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Mount {
        Same,
        /// One filesystem by its ids, but renames answer `EXDEV`, as between bind mounts.
        SameRefusing,
        Other,
    }
    let _serial = serial()?;
    for mount in [Mount::Same, Mount::SameRefusing, Mount::Other] {
        for (conflict, undoing) in [
            (TC::FailIfExists, false),
            (TC::ReplaceExisting, false),
            (TC::FailIfExists, true),
        ] {
            let case = format!("{mount:?} {conflict:?} undoing={undoing}");
            let (root, src, dst) = dirs()?;
            write_files(&src, &TREE)?;
            if conflict == TC::ReplaceExisting {
                write_files(&dst, &[("folder/old.txt", "old")])?;
            }
            let quirks = Quirks {
                trash: super::fs_quirks::Trash::Unsupported,
                ..qd()
            };
            // A replace sets the original aside by the first rename.
            let nth = usize::from(conflict == TC::ReplaceExisting);
            let refusing = |quirks| q_fail(quirks, Op::Rename, "folder", nth, Errno::XDEV);
            let scopes = match mount {
                Mount::Same => vec![fq_at(root.path(), quirks)],
                Mount::SameRefusing => vec![fq_at(root.path(), refusing(quirks))],
                Mount::Other => vec![fq_at(&src, qd()), fq_at(&dst, quirks)],
            };
            let folder = src.join("folder");
            let events = if undoing {
                undo(&folder, &dst.join("folder"))
            } else {
                paste(paste_req(
                    1,
                    &dst,
                    vec![paste_item(&folder, conflict)],
                    true,
                ))
            };
            assert_pasted(&events, &case);
            assert_files(&dst, &TREE, &case)?;
            assert!(!folder.exists() && !dst.join("folder/old.txt").exists());
            let totals = steady_totals(&events);
            if mount == Mount::Same {
                assert!(!reads_inside_folder(&scopes[0]), "{case}");
                assert_eq!(totals, (Some(0), Some(0)), "{case}");
            } else {
                assert_eq!(totals, TREE_TOTAL, "{case}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_file_too_large_for_fat32_is_refused_before_anything_transfers() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (moving, on_stick) in [(false, false), (true, false), (true, true)] {
        let (root, src, dst) = dirs()?;
        write_files(
            &src,
            &[("first.txt", "first"), ("folder/small.txt", "small")],
        )?;
        fs::create_dir(src.join("folder/sub"))?;
        fs::File::create(src.join("folder/sub/big.iso"))?.set_len(FAT32_MAX_FILE_SIZE + 1)?;
        let stick = if on_stick { root.path() } else { &dst };
        let _stick = fq_at(stick, Quirks::vfat());
        let items = ["first.txt", "folder"]
            .map(|name| paste_item(src.join(name), TC::FailIfExists))
            .into();
        let events = paste(paste_req(2, &dst, items, moving));
        assert!(matches!(
            terminal_transfer(&events),
            Some(OperationEvent::TransferFailed { message, completed_locations, .. })
                if message.contains("big.iso") && completed_locations.is_empty()
        ));
        assert!(names(&dst)?.is_empty() && names(&src)? == ["first.txt", "folder"]);
    }
    Ok(())
}

#[test]
fn native_sizes_match_what_gio_reads() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_root, src, _) = dirs()?;
    write_files(&src, &TREE)?;
    fs::create_dir_all(src.join("folder/empty"))?;
    for index in 0..150 {
        fs::write(src.join(format!("folder/many-{index}")), vec![0; index])?;
    }
    symlink(src.join("folder"), src.join("folder/loop"))?;
    symlink("folder", src.join("link"))?;
    let _socket = std::os::unix::net::UnixListener::bind(src.join("folder/socket"))?;
    let files = ["folder", "link", "folder/a.txt", "folder/socket", "missing"]
        .map(|name| gf(src.join(name)));
    let cancellable = gio::Cancellable::new();
    let sizes = block_on(transfer_sizes(&files, &cancellable, None))?;
    for (index, file) in files.iter().enumerate() {
        let gio = block_on(super::super::transfer_size(
            file.clone(),
            cancellable.clone(),
            None,
        ))
        .ok();
        let expected = Contents {
            bytes: gio.as_ref().and_then(|estimate| estimate.bytes),
            files: gio.as_ref().map(|estimate| estimate.files),
        };
        assert_eq!(sizes.contents(index), expected, "{}", file.uri());
        assert_eq!(sizes.kinds[index], gio.map(|estimate| estimate.kind));
    }

    // An entry that cannot be read leaves only its own item unknown.
    for (op, name) in [(Op::Size, "b.txt"), (Op::OpenAt, "sub")] {
        let _scope = fq_at(&src, q_fail(qd(), op, name, 0, Errno::NOENT));
        let sizes = block_on(transfer_sizes(&files[..2], &cancellable, None))?;
        assert_eq!(sizes.contents(0), Contents::default(), "{name}");
        assert!(sizes.kinds[0].is_none() && sizes.contents(1).files == Some(1));
        assert_eq!(sizes.total, Contents::default());
    }

    // Nor does it hide a file the destination cannot hold.
    fs::File::create(src.join("folder/empty/big.iso"))?.set_len(FAT32_MAX_FILE_SIZE + 1)?;
    let _scope = fq_at(&src, q_fail(qd(), Op::OpenAt, "sub", 0, Errno::ACCESS));
    let refused = block_on(transfer_sizes(
        &files[..1],
        &cancellable,
        Some(FAT32_MAX_FILE_SIZE),
    ));
    assert!(refused.is_err_and(|error| error.message().contains("big.iso")));

    let stop = cancellable.clone();
    let mut quirks = qd();
    quirks
        .before
        .push((Op::ListChunks, "deep", 0, Box::new(move || stop.cancel())));
    let _scope = fq_at(&src.join("folder/sub"), quirks);
    let stopped = block_on(transfer_sizes(&files[..1], &cancellable, None));
    assert!(stopped.is_err_and(|error| was_cancelled(&error)));
    Ok(())
}

/// Twelve files between a folder, a symlink and a folder that is already in place.
struct Mixed {
    _root: tempfile::TempDir,
    src: PathBuf,
    dst: PathBuf,
    sources: Vec<PathBuf>,
}

impl Mixed {
    fn new() -> Result<Self, Box<dyn Error>> {
        let (root, src, dst) = dirs()?;
        write_files(&src, &TREE)?;
        fs::create_dir(dst.join("in place"))?;
        symlink("elsewhere", src.join("link"))?;
        let mut sources = vec![src.join("folder")];
        for index in 0..12 {
            let file = src.join(format!("file-{index:02}"));
            fs::write(&file, format!("{index}"))?;
            sources.push(file);
        }
        sources.insert(5, dst.join("in place"));
        sources.push(src.join("link"));
        Ok(Self {
            _root: root,
            src,
            dst,
            sources,
        })
    }

    fn paste(&self, moving: bool) -> Vec<OperationEvent> {
        paste(self.request(moving))
    }

    fn request(&self, moving: bool) -> PasteRequest {
        let items = self
            .sources
            .iter()
            .map(|source| paste_item(source, TC::FailIfExists))
            .collect();
        paste_req(3, &self.dst, items, moving)
    }

    fn locations(&self, kept: impl Fn(&Path) -> bool) -> Vec<Location> {
        let kept = self.sources.iter().filter(|source| kept(source));
        kept.map(Location::local).collect()
    }
}

/// Holds the first open until `count` were made, and tells whether that many came.
fn waiting_for_opens(count: usize) -> (Quirks, Arc<AtomicBool>) {
    let (opened, reached) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let mut quirks = qd();
    for index in 0..count {
        let (opened, seen) = (opened.clone(), reached.clone());
        let racer: Racer = Box::new(move || {
            opened.fetch_add(1, Ordering::SeqCst);
            let started = Instant::now();
            while index == 0 && started.elapsed() < Duration::from_secs(5) {
                if opened.load(Ordering::SeqCst) == count {
                    seen.store(true, Ordering::SeqCst);
                    return;
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        quirks.before.push((Op::OpenSource, "file-*", 0, racer));
    }
    (quirks, reached)
}

#[test]
fn a_mixed_selection_transfers_its_files_side_by_side() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for moving in [false, true] {
        let mixed = Mixed::new()?;
        // More than the workers there are, so the others go on past a slow file.
        let (quirks, passed) = waiting_for_opens(12);
        let _src = fq_at(&mixed.src, quirks);
        let _dst = fq_at(&mixed.dst, qd());
        let events = mixed.paste(moving);
        let in_place = mixed.dst.join("in place");
        let mut expected = mixed.locations(|source| source != in_place);
        // A copy into its own folder is named after the others; such a move does nothing.
        expected.extend((!moving).then(|| Location::local(&in_place)));
        assert!(
            matches!(terminal_transfer(&events), Some(OperationEvent::Pasted { locations, .. })
                if *locations == expected),
            "moving={moving}: {:?}",
            terminal_transfer(&events)
        );
        assert_eq!(
            passed.load(Ordering::SeqCst),
            thread::available_parallelism().map_or(1, usize::from) > 1
        );
        assert_files(&mixed.dst, &TREE, "mixed")?;
        for index in 0..12 {
            let copied = fs::read_to_string(mixed.dst.join(format!("file-{index:02}")))?;
            assert_eq!(copied, format!("{index}"));
        }
        assert_eq!(
            fs::read_link(mixed.dst.join("link"))?,
            Path::new("elsewhere")
        );
        assert_eq!(names(&mixed.dst)?.len(), if moving { 15 } else { 16 });
        assert_eq!(names(&mixed.src)?.is_empty(), moving);
        assert_eq!(item_moves(&events).len(), if moving { 14 } else { 0 });
        steady_totals(&events);
    }
    Ok(())
}

#[test]
fn a_mixed_selection_stops_at_its_first_failure() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // A failed file leaves the rest unstarted; a failed folder comes after every file.
    for (op, name) in [(Op::OpenSource, "file-02"), (Op::Mkdir, "*")] {
        let mixed = Mixed::new()?;
        let failing = q_fail(qd(), op, name, 0, Errno::IO);
        let (src, dst) = if op == Op::Mkdir {
            (qd(), failing)
        } else {
            (failing, qd())
        };
        let _scopes = (fq_at(&mixed.src, src), fq_at(&mixed.dst, dst));
        let events = mixed.paste(true);
        let Some(OperationEvent::TransferFailed {
            completed_locations,
            ..
        }) = terminal_transfer(&events)
        else {
            panic!("{name}: {:?}", terminal_transfer(&events));
        };
        let gone = mixed.locations(|source| !source.exists() && !source.is_symlink());
        assert_eq!(*completed_locations, gone, "{name}");
        assert_eq!(item_moves(&events).len(), gone.len(), "{name}");
        assert!(mixed.src.join("folder/sub/deep/c.txt").exists());
        assert!(mixed.src.join("link").is_symlink() && !mixed.dst.join("link").is_symlink());
        assert_eq!(names(&mixed.dst)?.len(), gone.len() + 1, "{name}");
        assert!(gone.len() < 12 || op == Op::Mkdir);
    }

    let mixed = Mixed::new()?;
    let cancel = CancelFromMain::default();
    let mut quirks = qd();
    quirks
        .before
        .push((Op::OpenSource, "file-03", 0, cancel.racer()));
    let _src = fq_at(&mixed.src, quirks);
    let _dst = fq_at(&mixed.dst, qd());
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let operation = LocalOperationProvider.paste(
        mixed.request(true),
        Rc::new(move |event| emitted.borrow_mut().push(event)),
    );
    let mut operation = Some(operation);
    let deadline = Instant::now() + Duration::from_secs(20);
    while terminal_transfer(&events.borrow()).is_none() {
        cancel.serve(|| drop(operation.take()));
        assert!(Instant::now() < deadline);
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    let events = events.take();
    let Some(OperationEvent::Cancelled { result, .. }) = terminal_transfer(&events) else {
        panic!("{:?}", terminal_transfer(&events));
    };
    let copied = |source: &Path| {
        let name = source.file_name().unwrap_or_default();
        source.starts_with(&mixed.src) && mixed.dst.join(name).exists()
    };
    assert_eq!(result.completed, mixed.locations(copied));
    assert_eq!(
        result.not_attempted,
        mixed.locations(|source| !copied(source))
    );
    assert!(result.failed.is_empty() && !mixed.dst.join("folder").exists());
    Ok(())
}

#[test]
fn a_failed_flush_keeps_every_source_it_was_for() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // The files' batch closes while they transfer when it is short, and with the folder's if not.
    for items in [3, 256] {
        let mixed = Mixed::new()?;
        let limits = Limits {
            items,
            bytes: u64::MAX,
            age: Duration::MAX,
        };
        let _limits = LimitsGuard::set(limits);
        let failing = q_fail(Quirks::ext4(), Op::SyncFs, "*", 0, Errno::IO);
        let _scopes = (fq_at(&mixed.src, qd()), fq_at(&mixed.dst, failing));
        let events = mixed.paste(true);
        let Some(OperationEvent::TransferFailed {
            completed_locations,
            message,
            ..
        }) = terminal_transfer(&events)
        else {
            panic!("{items}: {:?}", terminal_transfer(&events));
        };
        assert!(
            message.contains("writes may still be pending"),
            "{items}: {message}"
        );
        let gone = mixed.locations(|source| !source.exists() && !source.is_symlink());
        assert_eq!(*completed_locations, gone, "{items}");
        assert_eq!(item_moves(&events).len(), gone.len(), "{items}");
        assert!(gone.len() + items.min(12) <= mixed.sources.len(), "{items}");
        assert_files(&mixed.src, &TREE, "the folder stays")?;
        for index in 0..12 {
            let name = format!("file-{index:02}");
            let kept = [&mixed.src, &mixed.dst].map(|folder| folder.join(&name).exists());
            assert!(kept.contains(&true), "{items}: {name}");
        }
    }
    Ok(())
}

#[test]
fn a_file_inside_a_selected_folder_keeps_its_turn() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let mut mixed = Mixed::new()?;
    let inside = mixed.src.join("folder/a.txt");
    mixed.sources.push(inside.clone());
    let events = mixed.paste(true);
    assert!(matches!(
        terminal_transfer(&events),
        Some(OperationEvent::TransferFailed { completed_locations, .. })
            if !completed_locations.contains(&Location::local(&inside))
    ));
    assert_files(&mixed.dst, &TREE, "the folder moved whole")?;
    assert!(!mixed.dst.join("a.txt").exists());
    Ok(())
}

#[test]
fn a_file_named_like_a_folder_but_for_case_keeps_its_turn() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for moving in [false, true] {
        let mut mixed = Mixed::new()?;
        let variant = mixed.src.join("FOLDER");
        fs::write(&variant, "file")?;
        mixed.sources.push(variant);
        let folding = Quirks {
            case_insensitive: true,
            ..Quirks::ext4()
        };
        let _scopes = (
            fq_at(&mixed.src, Quirks::ext4()),
            fq_at(&mixed.dst, folding),
        );
        let events = mixed.paste(moving);
        assert_pasted(&events, "a case variant of a folder");
        assert_eq!(
            renamed_beneath(&mixed.dst, &followed_report(&events)),
            vec![("FOLDER".into(), "FOLDER (1)".into(), RenameCause::Alias)],
            "moving={moving}"
        );
        assert_files(&mixed.dst, &TREE, "the folder came first")?;
        assert_eq!(fs::read_to_string(mixed.dst.join("FOLDER (1)"))?, "file");
    }
    Ok(())
}
