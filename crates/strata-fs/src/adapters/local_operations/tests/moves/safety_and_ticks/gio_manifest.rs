// SPDX-License-Identifier: MIT

use super::super::super::replacement::guarded_progress;
use super::*;
use crate::adapters::local_operations as ops;

fn remote_copy(to: gio::File, progress: Rc<TransferProgressTracker>) -> ops::RemoteCopy {
    Rc::new(move |source, target, _, cancel, left| {
        let copy = ops::copy_recursively_with_progress(
            source,
            to.clone(),
            ops::CopyInto::New,
            cancel,
            ops::CopyRecord::Nothing,
            Some(progress.clone()),
            ops::GioNames::new(NamePolicy::default(), left),
        );
        Box::pin(async move {
            copy.await?;
            Ok(target)
        })
    })
}

fn restore_after_stat(root: &Path, changed: &Path) -> FsQuirks {
    let (saved, original) = (root.join("saved"), changed.to_owned());
    // The first stat stages the selection. Restore the path just after the
    // manifest's stat, before GIO validates and opens the source by name.
    fq_at(
        root,
        q_after(Quirks::ext4(), Op::Stat, "f", 1, move || {
            fs::rename(&saved, &original).expect("restore selection");
        }),
    )
}

#[test]
fn gio_move_checks_the_manifest_parent_and_recorded_root() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for case in ["redirect", "hardlink", "replace", "unchanged"] {
        let (root, a, b) = dirs()?;
        let alias = root.path().join("link");
        symlink(&a, &alias)?;
        let source = alias.join("f");
        fs::write(a.join("f"), b"selected")?;
        if case == "hardlink" {
            fs::hard_link(a.join("f"), b.join("f"))?;
        } else {
            fs::write(b.join("f"), b"other")?;
        }

        let changed = if case == "replace" { &source } else { &alias };
        let _scope = (case != "unchanged").then(|| restore_after_stat(root.path(), changed));
        let cancel = gio::Cancellable::new();
        let progress = guarded_progress(&source);
        if case != "unchanged" {
            fs::rename(changed, root.path().join("saved"))?;
            if case == "replace" {
                fs::write(changed, b"replacement")?;
            } else {
                symlink(&b, changed)?;
            }
        }

        let out = root.path().join("remote");
        let result = block_on(ops::move_local_with_progress(
            gf(&source),
            gio::File::for_uri("strata-test-remote:///f"),
            Taken::Fail,
            cancel,
            ops::Copying {
                progress: Some(progress.clone()),
                ..Default::default()
            },
            ops::attempt_move(None),
            remote_copy(gf(&out), progress),
        ));
        assert!(b.join("f").exists(), "{case}: deleted the wrong entry");
        if case == "unchanged" {
            result?;
            assert!(!source.exists());
            assert_eq!(fs::read(out)?, b"selected");
        } else {
            assert_eq!(fs::read(&source)?, b"selected");
            assert!(result.is_err() && !out.exists(), "{case}: {result:?}");
        }
    }
    Ok(())
}

#[test]
fn gio_merge_rejects_a_manifest_of_another_directory() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, a, b) = dirs()?;
    write_files(&a, &[("f/child", "selected")])?;
    write_files(&b, &[("f/child", "other")])?;
    let alias = root.path().join("link");
    symlink(&a, &alias)?;
    let source = alias.join("f");
    let _scope = restore_after_stat(root.path(), &alias);
    let cancel = gio::Cancellable::new();
    let progress = guarded_progress(&source);
    fs::rename(&alias, root.path().join("saved"))?;
    symlink(&b, &alias)?;

    let copy = ops::merge_copy(Some(progress), NamePolicy::default());
    let error = block_on(copy(
        gf(&source),
        gio::File::for_uri("strata-test-remote:///f"),
        ops::MergeCopy {
            moving: true,
            ..Default::default()
        },
        cancel,
    ))
    .err()
    .expect("reject the manifest before GIO accesses the target");
    assert_eq!(
        error.message(),
        rust_i18n::t!("%{name} changed while it was being copied", name = "f")
    );
    assert_eq!(fs::read(source.join("child"))?, b"selected");
    assert_eq!(fs::read(b.join("f/child"))?, b"other");
    Ok(())
}
