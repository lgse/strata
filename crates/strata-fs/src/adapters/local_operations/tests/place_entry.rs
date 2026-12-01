// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{PlaceEntryRequest, TypedPath};

fn place(source: &Path, dir: bool, typed: &str, new_item: bool) -> OperationEvent {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock();
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("ok");
    let events = Rc::new(RefCell::new(Vec::new()));
    let rec = events.clone();
    let entry = if dir {
        directory_entry(source)
    } else {
        file_entry(source)
    };
    let req = PlaceEntryRequest {
        id: OperationRequestId(1),
        entry,
        path: TypedPath::parse(typed, dir, true).expect("ok"),
        new_item,
    };
    let _load = LocalOperationProvider.place_entry(req, Rc::new(move |e| rec.borrow_mut().push(e)));
    let dl = Instant::now() + Duration::from_secs(5);
    while events.borrow().is_empty() {
        assert!(Instant::now() < dl);
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    events.take().remove(0)
}

fn fixture(dir: bool, contents: &[u8]) -> Result<(tempfile::TempDir, PathBuf), Box<dyn Error>> {
    let r = tempfile::tempdir()?;
    fs::create_dir(r.path().join("kept"))?;
    fs::write(r.path().join("kept/other"), "keep")?;
    fs::write(r.path().join("file"), "keep")?;
    std::os::unix::fs::symlink(r.path().join("kept"), r.path().join("link"))?;
    let src = r.path().join(if dir { "new folder" } else { "new file" });
    if dir {
        fs::create_dir(&src)?;
    } else {
        fs::write(&src, contents)?;
    }
    Ok((r, src))
}

#[test]
fn place_entry_paths_refusals_and_rollback() -> Result<(), Box<dyn Error>> {
    for (dir, contents, new_item, typed, created) in [
        (false, &b""[..], true, "new file/", &["new file"][..]),
        (
            false,
            b"draft",
            false,
            "notes/today.txt",
            &["notes", "notes/today.txt"],
        ),
        (true, b"", false, "kept/moved", &["kept/moved"]),
    ] {
        let (r, src) = fixture(dir, contents)?;
        let ev = place(&src, dir, typed, new_item);
        let exp: Vec<_> = created
            .iter()
            .map(|p| Location::local(r.path().join(p)))
            .collect();
        assert!(matches!(&ev, OperationEvent::EntryPlaced { placed, .. } if *placed == exp));
        let placed = r.path().join(created[created.len() - 1]);
        assert!(placed.is_dir() == (dir || typed.ends_with('/')));
    }

    // Moves above its folder via `..`, refusing collisions there.
    let (r, _) = fixture(false, b"")?;
    fs::create_dir(r.path().join("inner"))?;
    let (src, src2) = (
        r.path().join("inner/draft.txt"),
        r.path().join("inner/other"),
    );
    fs::write(&src, "draft")?;
    fs::write(&src2, "draft")?;
    assert!(matches!(
        place(&src, false, "../made/moved.txt", false),
        OperationEvent::EntryPlaced { .. }
    ));
    assert!(fs::read(r.path().join("made/moved.txt"))? == b"draft" && !src.exists());
    assert!(
        matches!(place(&src2, false, "../kept/other", false), OperationEvent::Failed { message, .. } if message.contains("already exists"))
    );
    assert_eq!(fs::read(r.path().join("kept/other"))?, b"keep");

    // Refusals keep source and clean created folders.
    for (typed, contents, new_item, needle) in [
        ("file/today.txt", &b""[..], true, "is not a folder"),
        ("link/today.txt", b"", true, "is not a folder"),
        ("kept/other", b"", true, "already exists"),
        ("made/deeper/docs/", b"typed", true, "changed"),
        ("made/docs/", b"", false, "can’t become a folder"),
    ] {
        let (r, src) = fixture(false, contents)?;
        let before = names(r.path())?;
        assert!(
            matches!(place(&src, false, typed, new_item), OperationEvent::Failed { message, .. } if message.contains(needle))
        );
        assert!(names(r.path())? == before && fs::read(&src)? == contents);
    }

    // New file is restored if creating folder taking its name fails.
    let (r, src) = fixture(false, b"")?;
    let before = names(r.path())?;
    let _q = FsQuirks::install(
        r.path(),
        Quirks {
            fail: vec![(fs_quirks::Op::Mkdir, "new file", 0, rustix::io::Errno::IO)],
            ..Quirks::default()
        },
    );
    assert!(matches!(
        place(&src, false, "new file/", true),
        OperationEvent::Failed { .. }
    ));
    assert!(names(r.path())? == before && src.is_file());
    Ok(())
}
