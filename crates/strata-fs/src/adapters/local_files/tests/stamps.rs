// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    adapters::{Births, FsOp, FsQuirks, Quirks, evict},
    services::{InodeNumbers, ItemIdentity},
    test_support::MainContextGuard,
};

fn load_stamp(events: &[DirectoryEvent]) -> Option<DirectoryStamp> {
    events.iter().find_map(|e| match e {
        DirectoryEvent::Stamp { request_id, stamp } if *request_id == RequestId(1) => {
            Some((**stamp).clone())
        }
        _ => None,
    })
}

fn names_digest(events: &[DirectoryEvent]) -> Option<u64> {
    events.iter().find_map(|e| match e {
        DirectoryEvent::ListingDigest {
            request_id,
            names_digest,
        } if *request_id == RequestId(1) => Some(*names_digest),
        _ => None,
    })
}

fn probed_stamp(_serial: &MainContextGuard<'_>, path: &Path) -> DirectoryStamp {
    let ans = Rc::new(RefCell::new(None));
    let slot = ans.clone();
    let _p = LocalFileSource.probe_stamp(
        Location::local(path),
        Rc::new(move |s| {
            slot.replace(Some(s));
        }),
    );
    drain_until(|| ans.borrow().is_some());
    match ans.take().expect("answered") {
        StampAnswer::Stamp(s) => *s,
        other => panic!("no stamp: {other:?}"),
    }
}

fn wait_past_ctime(probe: &Path, than: &DirectoryStamp) {
    let than = than.changed.expect("ctime");
    loop {
        fs::write(probe, b"p").expect("w");
        let m = fs::metadata(probe).expect("stat");
        fs::remove_file(probe).expect("rm");
        if (m.ctime(), m.ctime_nsec() as u32) > than {
            break;
        }
    }
}

fn found_by_identity(departed: &Path, identity: ItemIdentity) -> Option<Location> {
    let _s = serial();
    let found = Rc::new(RefCell::new(None));
    let slot = found.clone();
    let _f = LocalFileSource.find_by_identity(
        Location::local(departed),
        identity,
        Rc::new(move |l| {
            slot.replace(Some(l));
        }),
    );
    drain_until(|| found.borrow().is_some());
    found.take().flatten()
}

#[test]
fn stamps_digests_cache_bypass_ctime_mount_classification_and_relocation()
-> Result<(), Box<dyn Error>> {
    // Load emits Stamp before listing finishes, ListingDigest before Finished, and omits digest on truncation.
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir(&folder)?;
    for n in ["a", "b"] {
        fs::write(folder.join(n), b"c")?;
    }
    let gate = Gate::default();
    let _s = FsQuirks::install(
        &folder,
        Quirks {
            before: vec![(FsOp::ListChunks, "*", 0, gate.racer())],
            ..Quirks::ext4()
        },
    );
    let events = Events::default();
    {
        let _serial = serial();
        let _load = load_into(&events, &folder, 1);
        drain_until(|| gate.reached() && load_stamp(&events.borrow()).is_some());
        assert_eq!(outcome_of(&events, 1), None);
        gate.release();
        drain_until(|| outcome_of(&events, 1).is_some());
    }
    let first = events.take();
    assert!(matches!(first.first(), Some(DirectoryEvent::Stamp { .. })));
    assert!(matches!(
        &first[first.len() - 2..],
        [
            DirectoryEvent::ListingDigest { .. },
            DirectoryEvent::Finished { .. }
        ]
    ));
    let digest = names_digest(&first);
    fs::rename(folder.join("b"), folder.join("c"))?;
    assert_ne!(
        names_digest(&run_enumerate(directory_request(Location::local(&folder)))),
        digest
    );
    assert_eq!(
        names_digest(&run_enumerate(DirectoryRequest {
            max_entries: 1,
            ..directory_request(Location::local(&folder))
        })),
        None
    );

    let not_mounted = glib::Error::new(gio::IOErrorEnum::NotMounted, "not mounted");
    assert!(matches!(
        remote_stamp_failure(&not_mounted),
        StampAnswer::NotMounted
    ));
    assert!(matches!(
        remote_directory_failure(
            RequestId(9),
            &Location::uri("sftp://host.example/"),
            &not_mounted
        ),
        DirectoryEvent::Failed {
            not_mounted: true,
            refused: false,
            denied: false,
            ..
        }
    ));

    // Probed stamp bypasses NFS attribute cache; restored mtime still moves stamp via ctime.
    {
        let lock = serial();
        let d = tempfile::tempdir()?;
        let share = d.path().join("share");
        fs::create_dir(&share)?;
        let _s = FsQuirks::install(&share, Quirks::nfs42());
        let base = probed_stamp(&lock, &share);
        wait_past_ctime(&d.path().join("probe"), &base);
        fs::write(share.join("added"), b"c")?;
        let cached = crate::adapters::local_operations::folder_stamp(&share, false)
            .map_err(|e| e.to_string())?;
        assert!(cached.modified == base.modified && probed_stamp(&lock, &share).moved_since(&base));

        let f = d.path().join("folder");
        fs::create_dir(&f)?;
        let base = probed_stamp(&lock, &f);
        wait_past_ctime(&d.path().join("probe"), &base);
        fs::write(f.join("added"), b"c")?;
        fs::File::open(&f)?.set_modified(
            SystemTime::UNIX_EPOCH
                + Duration::new(u64::try_from(base.modified.0)?, base.modified.1),
        )?;
        let after = probed_stamp(&lock, &f);
        assert!(after.modified == base.modified && after.moved_since(&base));
    }

    // Stamp classifies by target mount through symlink (including without mount IDs).
    let r = tempfile::tempdir()?;
    let (home, nas, ssh) = (
        r.path().join("home"),
        r.path().join("nas"),
        r.path().join("ssh"),
    );
    fs::create_dir_all(home.join("docs"))?;
    fs::create_dir_all(nas.join("music"))?;
    fs::create_dir_all(&ssh)?;
    std::os::unix::fs::symlink(nas.join("music"), home.join("music"))?;
    let _sc = [
        FsQuirks::install(
            &home,
            Quirks {
                no_mount_ids: true,
                ..Quirks::ext4()
            },
        ),
        FsQuirks::install(
            &nas,
            Quirks {
                no_mount_ids: true,
                ..Quirks::nfs42()
            },
        ),
        FsQuirks::install(
            &ssh,
            Quirks {
                no_mount_ids: true,
                ..Quirks::sshfs()
            },
        ),
    ];
    let s = |p: PathBuf| {
        load_stamp(&run_enumerate(directory_request(Location::local(&p)))).expect("stamp")
    };
    let (docs, linked, music, ssh_s) = (
        s(home.join("docs")),
        s(home.join("music")),
        s(nas.join("music")),
        s(ssh),
    );
    assert!(!docs.outside_writers && linked.outside_writers);
    assert_eq!(
        linked.identity.map(|i| i.traits.numbers),
        Some(InodeNumbers::Kept)
    );
    assert_eq!(ssh_s.daemon_cache, Some(Duration::from_secs(21)));
    assert!(music.mount.is_some() && linked.mount == music.mount && linked.mount != docs.mount);

    // Rename identity following (ext4, vfat+MadeUp, sshfs refused), ancestor rename, and mount-boundary confinement.
    for (quirks, evicted, followed) in [
        (Quirks::ext4 as fn() -> Quirks, false, true),
        (
            || Quirks {
                births: Births::MadeUp,
                ..Quirks::vfat()
            },
            true,
            true,
        ),
        (Quirks::sshfs, true, false),
    ] {
        let r = tempfile::tempdir()?;
        let (old, new) = (r.path().join("p/old"), r.path().join("p/new"));
        fs::create_dir_all(&old)?;
        let _s = FsQuirks::install(&r.path().join("p"), quirks());
        let id = folder_identity(&old)?;
        fs::rename(&old, &new)?;
        if evicted {
            assert!(evict(&new));
        }
        assert_eq!(
            found_by_identity(&old, id),
            followed.then(|| Location::local(&new))
        );
    }

    let r = tempfile::tempdir()?;
    let open = r.path().join("a/b/c");
    fs::create_dir_all(&open)?;
    let id = folder_identity(&open)?;
    fs::rename(r.path().join("a"), r.path().join("a2"))?;
    assert_eq!(
        found_by_identity(&open, id),
        Some(Location::local(r.path().join("a2/b/c")))
    );

    for (mounted, found) in [(None, true), (Some("a/b2"), false), (Some("a"), true)] {
        let r = tempfile::tempdir()?;
        let root = fs::canonicalize(r.path())?;
        let open = root.join("a/b/c/d");
        fs::create_dir_all(&open)?;
        let id = folder_identity(&open)?;
        fs::rename(root.join("a/b"), root.join("a/b2"))?;
        let mounts = MountTable::parse(mounted.map_or_else(String::new, |m| {
            format!(
                "36 35 98:0 / {} rw - ext4 /dev/sdb1 rw\n",
                root.join(m).display()
            )
        }));
        assert_eq!(
            native_relocated_folder(&open, id, &mounts, &Progress::unlaned()),
            found.then(|| root.join("a/b2/c/d"))
        );
    }
    Ok(())
}
