// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn set_aside_names_stranded_item_and_probe_learns_mount_quirks() -> Result<(), Box<dyn Error>> {
    // Racing substitution during set_aside reports Stranded { Unconfirmed } with hidden path.
    let r = tempfile::tempdir()?;
    let item = r.path().join("target");
    fs::write(&item, b"original")?;
    let expected = identity(&item);
    let (moved, stranger) = (r.path().join("moved"), item.clone());
    let racer: Racer = Box::new(move || {
        fs::rename(&stranger, &moved).expect("ok");
        fs::write(&stranger, b"stranger").expect("ok");
    });
    let _s = FsQuirks::install(
        r.path(),
        q_before(Quirks::default(), Op::Rename, "target", 0, racer),
    );
    let p = open_local_parent_directory(r.path())?;
    let res = set_aside(fs(), Entry::new(&p, OsStr::new("target")), expected, None).map(drop);
    let left = names(r.path())?;
    let [hidden, _] = &left[..] else {
        panic!("{left:?}");
    };
    assert!(
        hidden.starts_with(HiddenName::Originals.prefix())
            && fs::read(r.path().join("moved"))? == b"original"
    );
    assert_eq!(fs::read(r.path().join(hidden).join("target"))?, b"stranger");
    let temporary = Path::new(hidden).join("target").into_os_string();
    assert_eq!(
        res,
        Err(RenameFailure::Stranded {
            temporary,
            error: PlaceError::Unconfirmed
        })
    );

    // Probe learns mount quirks cleanly and leaves unproven raced files untouched.
    use Feasibility::{No, Yes};
    use InodeNumbers::{Kept, Renewed};
    let p = |nr, hl, oe, lkn| Probed {
        no_replace: nr,
        hard_links: hl,
        rename_over_empty_directory: oe,
        links_keep_numbers: lkn,
    };
    let cases: [(Preset, Probed, Feasibility, Feasibility, InodeNumbers); 4] = [
        (
            Quirks::default,
            p(Some(true), Some(true), Some(true), true),
            Yes,
            Yes,
            Kept,
        ),
        (
            Quirks::vboxsf,
            p(Some(false), Some(false), Some(false), false),
            Yes,
            Yes,
            Renewed,
        ),
        (
            Quirks::without_placement,
            p(Some(false), None, Some(false), false),
            No,
            No,
            Kept,
        ),
        (
            Quirks::sshfs,
            p(Some(false), Some(false), Some(true), false),
            Yes,
            Yes,
            Renewed,
        ),
    ];
    for (preset, expected, files, folders, numbers) in cases {
        let mk = || match preset() {
            q if q.mount_type.is_none() => q.on_ext4(),
            q => q,
        };
        let r = tempfile::tempdir()?;
        let parent = open_local_parent_directory(r.path())?;
        {
            let _s = FsQuirks::install(r.path(), mk());
            assert_eq!(probe(fs(), parent.as_fd(), true, true, true), Ok(expected));
        }
        let _s = FsQuirks::install(r.path(), mk());
        assert_eq!(
            [false, true].map(|f| can_set_aside(fs(), parent.as_fd(), f)),
            [Ok(files), Ok(folders)]
        );
        links_hold(fs(), parent.as_fd());
        assert!(
            known_mount(fs(), parent.as_fd()).1.identity.numbers == numbers
                && names(r.path())?.is_empty()
        );
    }

    let r = tempfile::tempdir()?;
    let parent = open_local_parent_directory(r.path())?;
    let dir = r.path().to_path_buf();
    let hook: Racer = Box::new(move || {
        for n in names(&dir).expect("ok") {
            fs::write(dir.join("theirs"), b"theirs").expect("ok");
            fs::rename(dir.join("theirs"), dir.join(n)).expect("ok");
        }
    });
    let _s = FsQuirks::install(
        r.path(),
        q_before(Quirks::sshfs(), Op::Stat, ".strata-probe-*", 2, hook),
    );
    assert_eq!(
        probe(fs(), parent.as_fd(), true, true, false)?.hard_links,
        Some(false)
    );
    let left = names(r.path())?;
    assert!(
        left.len() == 2
            && left
                .iter()
                .all(|n| fs::read(r.path().join(n)).unwrap_or_default() == b"theirs")
    );
    Ok(())
}
