// SPDX-License-Identifier: MIT
//! Local folders stand in for a server's.

use std::io::Write;

use super::super::super::{
    CopyInto, CopyRecord, GioCopy, GioNames, LeftOut, NamePolicy, copy_tree,
};
use super::*;
use crate::{adapters::gio_close::tests::pump_until, services::NameMode};

/// Copies as a move off a server does, leaving links out.
fn copied(source: &gio::File, target: &Path) -> Result<LeftOut, glib::Error> {
    let left = LeftOut::of_move();
    left.refused.set(true);
    let copy = GioCopy {
        into: CopyInto::New,
        cancellable: gio::Cancellable::new(),
        record: CopyRecord::Nothing,
        placing: None,
        progress: None,
        names: GioNames::new(NamePolicy::new(NameMode::Keep), left.clone()),
        replacing: None,
    };
    let target = gio::File::for_path(target);
    glib::MainContext::default().block_on(copy_tree(source.clone(), target, copy))?;
    Ok(left)
}

#[test]
fn a_move_off_a_server_deletes_only_what_it_copied() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir_all(folder.join("sub"))?;
    fs::create_dir(folder.join("empty"))?;
    for name in ["same", "longer", "rewritten", "swapped", "gone", "sub/same"] {
        fs::write(folder.join(name), b"first")?;
    }
    symlink("same", folder.join("link"))?;
    let source = gio::File::for_path(&folder);
    let left = copied(&source, &root.path().join("copy"))?;

    fs::write(folder.join("longer"), b"first and more")?;
    fs::write(folder.join("rewritten"), b"other")?;
    set_times(&folder.join("rewritten"), 1_000_000, 0)?;
    fs::remove_file(folder.join("swapped"))?;
    fs::create_dir(folder.join("swapped"))?;
    fs::remove_file(folder.join("gone"))?;
    fs::write(folder.join("sub/added"), b"added")?;
    fs::create_dir(folder.join("added"))?;
    fs::write(folder.join("added/inside"), b"added")?;

    let cancellable = gio::Cancellable::new();
    let sources = left.copied_sources();
    let (kept, deleted) =
        glib::MainContext::default().block_on(sources.delete(&source, &cancellable));
    deleted?;
    let mut kept = kept
        .into_iter()
        .map(|item| {
            let path = item.location.native_path().expect("local").to_path_buf();
            let name = path.strip_prefix(&folder).expect("inside").to_path_buf();
            (name.display().to_string(), item.cause)
        })
        .collect::<Vec<_>>();
    kept.sort_by(|(first, _), (second, _)| first.cmp(second));
    let expected = [
        ("added", KC::Changed),
        ("link", KC::Skipped(SpecialKind::Symlink)),
        ("longer", KC::Changed),
        ("rewritten", KC::Changed),
        ("sub/added", KC::Changed),
        ("swapped", KC::Changed),
    ];
    assert_eq!(kept, expected.map(|(name, cause)| (name.to_owned(), cause)));
    assert_eq!(
        names(&folder)?,
        ["added", "link", "longer", "rewritten", "sub", "swapped"]
    );
    assert_eq!(names(&folder.join("sub"))?, ["added"]);
    assert_eq!(fs::read(folder.join("added/inside"))?, b"added");
    Ok(())
}

#[test]
fn a_file_edited_while_others_are_deleted_stays() -> Result<(), Box<dyn Error>> {
    /// Few enough to all be listed before the first is deleted.
    const FILES: usize = 40;
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir(&folder)?;
    for index in 0..FILES {
        fs::write(folder.join(index.to_string()), b"first")?;
    }
    let source = gio::File::for_path(&folder);
    let sources = copied(&source, &root.path().join("copy"))?.copied_sources();

    let context = glib::MainContext::default();
    let _owner = context.acquire()?;
    let settled = Rc::new(RefCell::new(None));
    let result = settled.clone();
    context.spawn_local(async move {
        let deleted = sources.delete(&source, &gio::Cancellable::new()).await;
        result.replace(Some(deleted));
    });
    let left = || names(&folder).map_or(0, |names| names.len());
    pump_until(&context, "the first deletion", || left() < FILES);
    let mut edited = 0;
    for name in names(&folder)? {
        let file = fs::File::options().append(true).open(folder.join(name));
        edited += usize::from(file.and_then(|mut file| file.write_all(b" edit")).is_ok());
    }
    pump_until(&context, "the end", || settled.borrow().is_some());

    let (kept, deleted) = settled.take().expect("settled");
    deleted?;
    // The one already being deleted may be gone.
    assert!(left() + 1 >= edited, "{} of {edited} stayed", left());
    assert_eq!(kept.len(), left());
    Ok(())
}

#[test]
fn a_move_off_a_server_deletes_an_unchanged_source_whole() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir_all(folder.join("sub/empty"))?;
    fs::write(folder.join("sub/file"), b"file")?;
    let file = root.path().join("file");
    fs::write(&file, b"file")?;
    for path in [folder, file] {
        let source = gio::File::for_path(&path);
        let left = copied(&source, &root.path().join("copy"))?;
        let cancellable = gio::Cancellable::new();
        let sources = left.copied_sources();
        let (kept, deleted) =
            glib::MainContext::default().block_on(sources.delete(&source, &cancellable));
        deleted?;
        assert_eq!(kept, []);
        assert!(!path.exists());
        fs::remove_dir_all(root.path().join("copy")).ok();
    }
    Ok(())
}
