// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use gio::prelude::FileExt;
use strata_components::thumbnails::Outcome;
use strata_core::model::{EntryKind as ModelKind, FileEntry, Location, MetadataValue};
use strata_preview::sandbox::Cancellation;

use super::super::{
    Job, Kind, Made, Pool, Source, Start, Target, classify, classify_with, resolve_target, submit,
    target,
};

fn entry_at(loc: Location, name: &str, phys: Option<&str>, dir: bool) -> FileEntry {
    FileEntry {
        location: loc,
        thumbnail_path: phys.map(PathBuf::from),
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: if dir {
            ModelKind::Directory
        } else {
            ModelKind::File
        },
        size: MetadataValue::Known(1024),
        modified_unix_seconds: MetadataValue::Known(1_700_000_000),
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

#[test]
fn non_native_eligibility_classification_and_camera_pool() {
    const G: &str = "/run/user/1000/gvfs/smb-share:server=nas/p.png";
    const M: &str = "/run/user/1000/gvfs/mtp:host=p/DCIM/p.jpg";
    const TP: &str = "/t/p.png.2";
    const TS: &str = "/t/m.stl.2";
    let ft = |p: &str, kind| {
        Some(Target {
            source: Source::File(p.into()),
            kind,
        })
    };
    let ct = |u: &str| {
        Some(Target {
            source: Source::Camera(u.into()),
            kind: Kind::Camera,
        })
    };
    for (uri, phys, mir, want) in [
        ("trash:///p.png.2", Some(TP), None, ft(TP, Kind::Image)),
        (
            "trash:///m.stl.2",
            Some(TS),
            None,
            ft(TS, Kind::RenderedModel),
        ),
        ("trash:///p.png", None, Some(G), None),
        ("trash:///album/", Some("/t/album"), None, None),
        ("admin:///root/s.png", None, Some(G), None),
        ("gphoto2://cam/1.JPG", None, None, ct("gphoto2://cam/1.JPG")),
        ("gphoto2://cam/m.stl", None, Some(G), None),
        ("gphoto2://cam/r.txt", None, None, None),
        ("mtp://p/p.jpg", None, Some(M), ft(M, Kind::Image)),
        ("mtp://p/p.jpg", None, None, ct("mtp://p/p.jpg")),
        ("mtp://p/m.stl", None, Some(M), None),
        ("smb://nas/p.png", None, Some(G), ft(G, Kind::Image)),
        ("smb://nas/p.png", None, None, None),
        ("sftp://h/m.stl", None, Some(G), None),
    ] {
        let dir = uri.ends_with('/');
        let name = uri
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".2");
        let e = entry_at(Location::uri(uri.trim_end_matches('/')), name, phys, dir);
        assert_eq!(
            resolve_target(&e, |_| mir.map(PathBuf::from)),
            want,
            "{uri}"
        );
    }

    // Distinct keys across camera URIs/mtimes, GVfs sizes, trash vs native, and STL flags.
    let ca = entry_at(Location::uri("gphoto2://c/100/I.JPG"), "I.JPG", None, false);
    let cb = entry_at(Location::uri("gphoto2://c/101/I.JPG"), "I.JPG", None, false);
    let mut cm = ca.clone();
    cm.modified_unix_seconds = MetadataValue::Known(1_700_000_999);
    let (ka, ma) = classify(&ca);
    assert!(!ma && ka != classify(&cb).0 && ka != classify(&cm).0);

    let ga = entry_at(Location::uri("smb://nas/p.png"), "p.png", None, false);
    let mut gb = ga.clone();
    gb.size = MetadataValue::Known(2048);
    let mir = |_: &str| Some(PathBuf::from(G));
    assert_ne!(classify_with(&ga, mir).0, classify_with(&gb, mir).0);

    let t1 = entry_at(
        Location::uri("trash:///p.png"),
        "p.png",
        Some("/t/p.png"),
        false,
    );
    let t2 = entry_at(Location::uri("trash:///p.png.2"), "p.png", Some(TP), false);
    let nat = entry_at(Location::local("/t/p.png"), "p.png", None, false);
    assert!(classify(&t1).0 != classify(&t2).0 && classify(&t1).0 != classify(&nat).0);
    let ts = entry_at(Location::uri("trash:///m.stl.2"), "m.stl", Some(TS), false);
    assert!(matches!(classify(&ts), (Some(_), true)));

    // Camera jobs bypass disk cache reads and skip cancelled entries.
    let mut pool = Pool::default();
    let canc = Cancellation::default();
    canc.cancel();
    for (u, c) in [
        ("gphoto2://c/c.JPG", canc),
        ("gphoto2://c/live.JPG", Cancellation::default()),
    ] {
        pool.enqueue(Job {
            target: Target {
                source: Source::Camera(u.into()),
                kind: Kind::Camera,
            },
            edge: 64,
            cancellation: c,
            done: Box::new(|_| {}),
        });
    }
    assert!(pool.reads.is_empty() && pool.renders.len() == 2);
    let Some(Start::Render(st)) = pool.next(2) else {
        panic!("render")
    };
    assert!(
        st.job.target.source == Source::Camera("gphoto2://c/live.JPG".into())
            && (pool.running, pool.heavy, pool.next(2).is_none()) == (1, 0, true)
    );
}

fn write_cached_png(path: &Path) {
    let png = super::encode_png(48, 32);
    std::fs::write(path, &png).expect("w");
    strata_fs::adapters::thumbnail_cache::store(
        path,
        std::fs::metadata(path).expect("m").mtime(),
        &png,
    );
}

fn run_job(t: Target) -> Made {
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("ctx");
    let res: Rc<RefCell<Option<Made>>> = Rc::new(RefCell::new(None));
    let cap = res.clone();
    submit(Job {
        target: t,
        edge: 32,
        cancellation: Cancellation::default(),
        done: Box::new(move |m| *cap.borrow_mut() = Some(m)),
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while res.borrow().is_none() {
        assert!(Instant::now() < deadline, "timeout");
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    res.borrow_mut().take().expect("result")
}

#[test]
fn trash_and_gvfs_mirror_jobs_dispatch_and_camera_without_daemon_falls_back() {
    let cache = tempfile::tempdir().expect("cache");
    crate::test_support::in_own_process(
        "thumbnails::tests::non_native::trash_and_gvfs_mirror_jobs_dispatch_and_camera_without_daemon_falls_back",
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            let dir = tempfile::tempdir().expect("dir");
            let (trashed, mirror) = (
                dir.path().join("photo.png.2"),
                dir.path().join("mirror.png"),
            );
            write_cached_png(&trashed);
            write_cached_png(&mirror);
            for e in [
                entry_at(
                    Location::uri("trash:///photo.png.2"),
                    "photo.png",
                    trashed.to_str(),
                    false,
                ),
                entry_at(
                    Location::uri(gio::File::for_path(&mirror).uri().to_string()),
                    "mirror.png",
                    None,
                    false,
                ),
            ] {
                assert!(matches!(
                    run_job(target(&e).unwrap()).outcome,
                    Outcome::Ready { .. }
                ));
            }
            let cam = entry_at(
                Location::uri("gphoto2://missing-cam/IMG.JPG"),
                "IMG.JPG",
                None,
                false,
            );
            let made = run_job(target(&cam).unwrap());
            assert!(made.outcome == Outcome::Failed && made.metadata.is_none());
        },
    );
}
