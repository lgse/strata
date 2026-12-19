// SPDX-License-Identifier: MIT

use super::fs_quirks::{Op, Support, Trash, hold};
use super::*;
use crate::services::{KeptCause, KeptItem};

fn pitem(p: &Path, conflict: TransferConflict) -> PasteItem {
    PasteItem {
        source: Location::local(p),
        conflict,
        target_name: None,
    }
}

fn paste(dest: &Path, items: Vec<PasteItem>, mv: bool) -> Vec<OperationEvent> {
    run_paste(PasteRequest {
        expected: None,
        id: OperationRequestId(74),
        destination: Location::local(dest),
        items,
        move_sources: mv,
    })
}

fn created_in(ev: &[OperationEvent]) -> Vec<Location> {
    ev.iter()
        .filter_map(|e| match e {
            OperationEvent::TransferProgress {
                created_location, ..
            } => created_location.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn paste_reporting_unremovable_originals_and_cancelled_accounting() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (s, d) = (root.path().join("s"), root.path().join("d"));
    fs::create_dir(&s)?;
    fs::create_dir(&d)?;
    fs::write(s.join("rep"), b"in")?;
    fs::write(s.join("new"), b"new")?;
    fs::write(d.join("rep"), b"old")?;
    let _q = FsQuirks::install(
        root.path(),
        Quirks {
            trash: Trash::Unsupported,
            fs_type: Some(0x6969),
            ..Quirks::default()
        },
    );
    let ev = paste(
        &d,
        vec![
            pitem(&s.join("rep"), TransferConflict::ReplaceExisting),
            pitem(&s.join("new"), TransferConflict::FailIfExists),
        ],
        false,
    );
    assert!(
        created_in(&ev) == [Location::local(d.join("new"))]
            && item_moves(&ev).is_empty()
            && fs::read(d.join("rep"))? == b"in"
    );
    let ev = paste(
        &d,
        vec![pitem(&s.join("rep"), TransferConflict::ReplaceExisting)],
        true,
    );
    assert!(
        created_in(&ev).is_empty()
            && item_moves(&ev)
                == [(
                    Location::local(s.join("rep")),
                    Location::local(d.join("rep"))
                )]
    );
    drop(_q);

    for (open, preset) in [(false, Quirks::ext4 as Preset), (true, Quirks::cifs_posix)] {
        let _clk = ClockGuard::set(SystemTime::now());
        let r = tempfile::tempdir()?;
        if !open && base_places_files_by_linking(r.path())? {
            continue;
        }
        let (s, d) = (r.path().join("s"), r.path().join("d"));
        fs::create_dir(&s)?;
        fs::create_dir(&d)?;
        fs::write(s.join("r"), b"in")?;
        fs::write(d.join("r"), b"old")?;
        let mut q = Quirks {
            trash: Trash::Unsupported,
            ..preset()
        };
        if open {
            q.holder = Some(crate::services::Holder::Program("Text Editor".into()));
        } else {
            q.fail.push((Op::Unlink, "r", 0, rustix::io::Errno::ACCESS));
        }
        let _q = FsQuirks::install(r.path(), q);
        let _h = open.then(|| hold(&d.join("r")));
        let ev = paste(
            &d,
            vec![pitem(&s.join("r"), TransferConflict::ReplaceExisting)],
            true,
        );
        let left = names(&d)?;
        let [aside, _] = left.as_slice() else {
            panic!("{left:?}");
        };
        let kept: Vec<_> = ev
            .iter()
            .filter_map(|e| match e {
                OperationEvent::ItemsReported { report, .. } => Some(report.kept.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let [
            KeptItem {
                location,
                cause: KeptCause::OriginalNotRemoved(err),
            },
        ] = kept.as_slice()
        else {
            panic!("{kept:?}");
        };
        assert!(
            *location == Location::local(d.join(aside).join("r"))
                && !err.contains(".strata-")
                && (!open || err.contains("Text Editor"))
        );
    }

    let (loc, rem) = (
        gio::File::for_path("/tmp/x"),
        gio::File::for_uri("sftp://h/x"),
    );
    assert!(
        super::super::undone_when_cancelled(&loc, &loc)
            && !super::super::undone_when_cancelled(&loc, &rem)
    );
    assert!(!super::super::deletion_undone_when_cancelled(
        &Location::uri("sftp://h/x"),
        false
    ));

    let (sz, r) = (64 * 1024, tempfile::tempdir()?);
    let (s, d) = (r.path().join("s"), r.path().join("d"));
    fs::create_dir(&s)?;
    fs::create_dir(&d)?;
    let items: Vec<_> = (0..2)
        .map(|i| {
            let p = s.join(format!("f-{i}"));
            fs::write(&p, vec![0x5a; sz]).expect("ok");
            p
        })
        .collect();
    let cancel = CancelFromMain::default();
    let _sq = FsQuirks::install(&s, Quirks::default());
    let _dq = FsQuirks::install(
        &d,
        Quirks {
            before: vec![
                (Op::CopyRange, "*", 0, cancel.racer()),
                (Op::Write, "*", 0, cancel.racer()),
            ],
            reflink: Support::Rejected(rustix::io::Errno::OPNOTSUPP),
            ..Quirks::default()
        },
    );
    let browser = crate::app::Browser::new(Rc::new(crate::adapters::LocalFileSource));
    browser.set_operation_provider(Rc::new(LocalOperationProvider));
    let ended = Rc::new(RefCell::new(None));
    let obs = ended.clone();
    browser.observe(move |e| {
        if let crate::app::BrowserEvent::OperationCancelled {
            completed,
            failed,
            not_attempted,
            ..
        } = crate::test_support::operations::operation_event(e)
        {
            obs.replace(Some((*completed, *failed, *not_attempted)));
        }
    });
    browser.transfer(
        Location::local(&d),
        items
            .iter()
            .map(|p| pitem(p, TransferConflict::FailIfExists))
            .collect(),
        true,
        false,
    );
    let id = browser.last_started_operation().expect("ok");
    assert!(!browser.background_file_operation(id));
    let dl = Instant::now() + Duration::from_secs(20);
    while ended.borrow().is_none() {
        assert!(Instant::now() < dl);
        cancel.serve(|| browser.cancel_operation(id));
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    let (c, f, na) = ended.take().expect("ok");
    assert!(cancel.served() && f == 0 && na > 0 && c + na == 2 && fs::read_dir(&d)?.count() == c);
    assert_eq!(
        items
            .iter()
            .filter(|p| fs::metadata(p).is_ok_and(|m| m.len() == sz as u64))
            .count(),
        na
    );
    Ok(())
}

fn pasted_locations(events: &[OperationEvent]) -> &[Location] {
    match terminal_transfer(events) {
        Some(OperationEvent::Pasted { locations, .. }) => locations,
        other => panic!("expected Pasted terminal, got {other:?}"),
    }
}

#[test]
fn skipped_noop_move_in_mixed_batch_reports_only_relocated_items() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let pictures = root.path().join("pictures");
    let inner = pictures.join("inner");
    fs::create_dir_all(&inner)?;
    fs::write(pictures.join("photo.txt"), b"photo")?;
    let todo = root.path().join("todo.txt");
    fs::write(&todo, b"todo")?;
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(root.path(), &alias)?;

    let (alias_pictures, alias_todo, landed_todo) = (
        alias.join("pictures"),
        alias.join("todo.txt"),
        inner.join("todo.txt"),
    );
    let (skipped_loc, moved_loc, landed_loc) = (
        Location::local(&alias_pictures),
        Location::local(&alias_todo),
        Location::local(&landed_todo),
    );
    let batch = || {
        vec![
            pitem(&alias_pictures, TransferConflict::FailIfExists),
            pitem(&alias_todo, TransferConflict::FailIfExists),
        ]
    };

    // Direct provider: move omits the skipped no-op; copy preserves completed accounting.
    let ev = paste(&inner, batch(), true);
    assert_eq!(item_moves(&ev), [(moved_loc.clone(), landed_loc.clone())]);
    assert_eq!(pasted_locations(&ev), std::slice::from_ref(&moved_loc));
    assert!(
        fs::read(pictures.join("photo.txt"))? == b"photo"
            && !inner.join("pictures").exists()
            && !todo.exists()
            && fs::read(&landed_todo)? == b"todo"
    );

    fs::write(&todo, b"todo")?;
    fs::remove_file(&landed_todo)?;
    let ev = paste(&inner, batch(), false);
    assert!(item_moves(&ev).is_empty());
    assert_eq!(created_in(&ev), [landed_loc]);
    assert_eq!(pasted_locations(&ev), &[skipped_loc, moved_loc]);
    assert!(!inner.join("pictures").exists() && fs::read(&landed_todo)? == b"todo");
    Ok(())
}

#[test]
fn a_guarded_move_requires_more_than_vfat_creation_times() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let _volume = FsQuirks::install(root.path(), Quirks::vfat());
    let source = root.path().join("report");
    let dest = root.path().join("out");
    fs::create_dir(&dest)?;
    fs::write(&source, b"report")?;
    let item = pitem(&source, TransferConflict::FailIfExists);
    let evidence = glib::MainContext::default()
        .block_on(super::super::probes::sources(
            std::slice::from_ref(&item.source),
            &gio::Cancellable::new(),
        ))
        .pop()
        .expect("probe result")
        .expect("read vfat source")
        .expected;
    let events = paste_events(PasteRequest {
        id: OperationRequestId(83),
        destination: Location::local(&dest),
        expected: Some(Arc::new(HashMap::from([(item.source.clone(), evidence)]))),
        items: vec![item.clone()],
        move_sources: true,
    });
    assert!(matches!(
        events.last(),
        Some(OperationEvent::TransferFailed { .. })
    ));
    assert_eq!(fs::read(&source)?, b"report");
    assert!(!dest.join("report").exists());

    // A listing move can still use the normal short-lived operation checks.
    paste(&dest, vec![item], true);
    assert!(!source.exists());
    assert_eq!(fs::read(dest.join("report"))?, b"report");
    Ok(())
}

#[test]
fn guarded_paste_checks_every_source_before_displacing_any_target() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for moving in [false, true] {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let dest = dir.join("out");
        fs::create_dir(&dest)?;
        let mut items = Vec::new();
        for i in 0..36 {
            let path = dir.join(format!("item{i}"));
            fs::write(&path, b"first")?;
            items.push(pitem(&path, TransferConflict::ReplaceExisting));
        }
        let locations: Vec<_> = items.iter().map(|item| item.source.clone()).collect();
        let answers = glib::MainContext::default().block_on(super::super::probes::sources(
            &locations,
            &gio::Cancellable::new(),
        ));
        let expected = locations
            .into_iter()
            .zip(
                answers
                    .into_iter()
                    .map(|r| r.expect("capture source").expected),
            )
            .collect();
        fs::write(dest.join("item0"), b"keep")?;
        fs::rename(dir.join("item35"), dir.join("original"))?;
        fs::write(dir.join("item35"), b"other")?;
        let events = paste_events(PasteRequest {
            id: OperationRequestId(82),
            destination: Location::local(&dest),
            items,
            move_sources: moving,
            expected: Some(Arc::new(expected)),
        });
        assert!(events.iter().any(|e| {
            matches!(e, OperationEvent::TransferFailed { completed_locations, .. } if completed_locations.is_empty())
        }));
        assert_eq!(fs::read(dest.join("item0"))?, b"keep");
        assert_eq!(fs::read(dir.join("item35"))?, b"other");
        assert_eq!(fs::read(dir.join("item0"))?, b"first");
        assert!(!dest.join("item35").exists());
    }
    Ok(())
}
