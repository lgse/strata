// SPDX-License-Identifier: MIT
//! Replacements by renames beside the target, with local folders standing in for a server.

use super::super::super::{
    CopyInto, CopyRecord, GioCopy, GioNames, NamePolicy, RemoteFileStageCommit, copy_tree,
    gio_names::LeftOut,
    replacement::{RemoteReplace, Replacing, refuse_merge_into_itself, replace_with_download},
};
use super::*;
use crate::services::NameMode;

/// Renames as a server does, refusing those whose turn is in `failing`.
fn renames(failing: std::ops::Range<usize>, kind: gio::IOErrorEnum) -> RemoteFileStageCommit {
    let done = Rc::new(Cell::new(0));
    Rc::new(move |from, to, _| {
        let nth = done.replace(done.get() + 1);
        let fails = failing.contains(&nth);
        Box::pin(async move {
            if fails {
                return Err(glib::Error::new(kind, "refused by the server"));
            }
            let (from, to) = (from.path().expect("local"), to.path().expect("local"));
            assert!(!to.exists(), "a rename never overwrites");
            fs::rename(from, to).map_err(super::super::super::io_error)
        })
    })
}

fn run(
    (src, tgt): (&Path, &Path),
    (move_source, renames_source): (bool, bool),
    rename: RemoteFileStageCommit,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    glib::MainContext::default().block_on(async {
        RemoteReplace {
            source: gio::File::for_path(src),
            target: gio::File::for_path(tgt),
            replacing: Replacing {
                move_source,
                cancellable,
                affected_locations: None,
                copying: Copying::default(),
                on_replaced: &|_, _| {},
            },
            renames_source,
            rename,
        }
        .run()
        .await?
        .settle(None, cancellable)
        .await
    })
}

fn listing(folder: &Path) -> io::Result<Vec<String>> {
    let mut names = fs::read_dir(folder)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

#[test]
fn remote_replacement_swaps_the_finished_copy_in() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for directory in [false, true] {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), directory)?;
        if directory {
            fs::write(tgt.join("old"), b"old")?;
        }
        let rename = renames(0..0, gio::IOErrorEnum::Failed);
        run(
            (&src, &tgt),
            (false, false),
            rename,
            &gio::Cancellable::new(),
        )?;
        assert_eq!(read_item(&tgt, directory)?, b"new");
        assert!(!tgt.join("old").exists());
        assert_eq!(listing(root.path())?, ["source", "target"]);
    }
    Ok(())
}

#[test]
fn failed_remote_replacement_keeps_the_original_and_the_source() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let not_supported = gio::IOErrorEnum::NotSupported;
    for (failing, kind, message) in [
        (0..1, not_supported, "can’t be replaced safely"),
        (0..1, gio::IOErrorEnum::PermissionDenied, "refused"),
        (1..2, gio::IOErrorEnum::Failed, "refused"),
    ] {
        for move_source in [false, true] {
            let root = tempfile::tempdir()?;
            let (src, tgt) = setup_pair(root.path(), false)?;
            fs::write(&src, b"new")?;
            fs::write(&tgt, b"old")?;
            let rename = renames(failing.clone(), kind);
            let error = run(
                (&src, &tgt),
                (move_source, false),
                rename,
                &gio::Cancellable::new(),
            )
            .expect_err("the server refused");
            assert!(error.message().contains(message), "{error}");
            assert_eq!(
                (fs::read(&src)?, fs::read(&tgt)?),
                (b"new".into(), b"old".into())
            );
            assert_eq!(listing(root.path())?.len(), 2, "no stage stays");
        }
    }

    // The original can neither be replaced nor put back: the error names where it is.
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    fs::write(&src, b"new")?;
    fs::write(&tgt, b"old")?;
    let rename = renames(1..3, gio::IOErrorEnum::Failed);
    let error = run(
        (&src, &tgt),
        (true, false),
        rename,
        &gio::Cancellable::new(),
    )
    .expect_err("refused");
    let kept = listing(root.path())?
        .into_iter()
        .find(|name| error.message().contains(name.as_str()) && name.starts_with('.'))
        .expect("the original is named");
    assert_eq!(fs::read(root.path().join(kept))?, b"old");
    assert_eq!(fs::read(&src)?, b"new");

    let cancelled = gio::Cancellable::new();
    cancelled.cancel();
    fs::write(&tgt, b"old")?;
    let rename = renames(0..9, gio::IOErrorEnum::Failed);
    let error = run((&src, &tgt), (false, false), rename, &cancelled).expect_err("cancelled");
    assert!(error.matches(gio::IOErrorEnum::Cancelled) && fs::read(&tgt)? == b"old");
    Ok(())
}

#[test]
fn a_source_renamed_beside_the_target_returns_when_the_move_fails() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // The source is renamed first, then the original, then the source again.
    for failing in 0..3 {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), true)?;
        let rename = renames(failing..failing + 1, gio::IOErrorEnum::Failed);
        run((&src, &tgt), (true, true), rename, &gio::Cancellable::new()).expect_err("refused");
        let left = (read_item(&src, true)?, read_item(&tgt, true)?);
        assert_eq!(left, (b"new".into(), b"old".into()), "{failing}");
        assert_eq!(listing(root.path())?, ["source", "target"], "{failing}");
    }

    // GVfs reports a cancelled rename as such even where the server has done it.
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), true)?;
    let cancelled = gio::Cancellable::new();
    let (cancel, renames) = (cancelled.clone(), renames(0..0, gio::IOErrorEnum::Failed));
    let rename: RemoteFileStageCommit = Rc::new(move |from, to, cancellable| {
        let renamed = renames(from, to, cancellable.clone());
        let cancel = cancel.clone();
        Box::pin(async move {
            cancel.cancel();
            renamed.await?;
            cancellable.set_error_if_cancelled()
        })
    });
    let error = run((&src, &tgt), (true, true), rename, &cancelled).expect_err("cancelled");
    assert!(error.matches(gio::IOErrorEnum::Cancelled), "{error}");
    assert_eq!(listing(root.path())?, ["source", "target"]);
    assert_eq!(read_item(&tgt, true)?, b"old");
    Ok(())
}

#[test]
fn a_folder_is_not_merged_into_itself_through_a_link() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), true)?;
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&src, &link)?;
    let refuse = |target: &Path| {
        let (source, target) = (gio::File::for_path(&src), gio::File::for_path(target));
        let cancellable = gio::Cancellable::new();
        glib::MainContext::default().block_on(refuse_merge_into_itself(
            &source,
            &target,
            &cancellable,
        ))
    };
    assert!(refuse(&link).is_err());
    refuse(&tgt)?;
    assert_eq!(
        (listing(&src)?, listing(&tgt)?),
        (vec!["item".into()], vec!["item".into()])
    );
    Ok(())
}

#[test]
fn remote_replacement_refuses_a_file_for_a_folder_and_its_own_parent() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    let inner = folder.join("inner");
    let file = root.path().join("file");
    fs::create_dir_all(&inner)?;
    fs::write(&file, b"file")?;
    for (src, tgt) in [(&file, &folder), (&folder, &file), (&inner, &folder)] {
        let rename = renames(0..9, gio::IOErrorEnum::Failed);
        assert!(run((src, tgt), (false, false), rename, &gio::Cancellable::new()).is_err());
    }
    assert!(inner.is_dir() && fs::read(&file)? == b"file");
    assert_eq!(listing(root.path())?, ["file", "folder"]);
    Ok(())
}

#[test]
fn a_download_replaces_a_local_item_only_once_complete() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (src, tgt) = setup_pair(root.path(), false)?;
    let _quirks = FsQuirks::install(root.path(), without_trash(TMPFS_MAGIC, Quirks::default()));
    let download = |source: &Path| {
        let cancellable = gio::Cancellable::new();
        glib::MainContext::default().block_on(async {
            let replacing = Replacing {
                move_source: false,
                cancellable: &cancellable,
                affected_locations: None,
                copying: Copying::default(),
                on_replaced: &|_, _| {},
            };
            replace_with_download(gio::File::for_path(source), tgt.clone(), replacing)
                .await?
                .settle(None, &cancellable)
                .await
        })
    };
    assert!(download(&root.path().join("missing")).is_err());
    assert_eq!(fs::read(&tgt)?, b"old");
    download(&src)?;
    assert_eq!(fs::read(&tgt)?, b"new");
    assert_eq!(listing(root.path())?, ["source", "target"]);
    Ok(())
}

#[test]
fn remote_merge_replaces_each_file_beside_it() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let merge = |src: &Path, tgt: &Path, rename| {
        glib::MainContext::default().block_on(copy_tree(
            gio::File::for_path(src),
            gio::File::for_path(tgt),
            GioCopy {
                into: CopyInto::Existing,
                cancellable: gio::Cancellable::new(),
                record: CopyRecord::Nothing,
                placing: None,
                progress: None,
                names: GioNames::new(NamePolicy::new(NameMode::Keep), LeftOut::default()),
                replacing: Some(rename),
            },
        ))
    };
    let setup = || -> io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
        let root = tempfile::tempdir()?;
        let (src, tgt) = setup_pair(root.path(), true)?;
        fs::write(src.join("both"), b"new")?;
        fs::write(tgt.join("both"), b"old")?;
        Ok((root, src, tgt))
    };

    let (_root, src, tgt) = setup()?;
    fs::write(src.join("added"), b"added")?;
    fs::write(tgt.join("kept"), b"kept")?;
    merge(&src, &tgt, renames(0..0, gio::IOErrorEnum::Failed))?;
    assert_eq!(listing(&tgt)?, ["added", "both", "item", "kept"]);
    assert_eq!(fs::read(tgt.join("both"))?, b"new");

    let (_root, src, tgt) = setup()?;
    let refused = merge(&src, &tgt, renames(1..2, gio::IOErrorEnum::Failed));
    assert!(refused.is_err() && listing(&tgt)? == ["both", "item"]);
    assert_eq!(fs::read(tgt.join("both"))?, b"old");

    let (_root, src, tgt) = setup()?;
    fs::remove_file(tgt.join("both"))?;
    fs::create_dir(tgt.join("both"))?;
    fs::write(tgt.join("both/inside"), b"inside")?;
    let refused = merge(&src, &tgt, renames(0..0, gio::IOErrorEnum::Failed));
    assert!(refused.is_err() && fs::read(tgt.join("both/inside"))? == b"inside");
    Ok(())
}
