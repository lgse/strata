// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    io::Cursor,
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

fn entry_at(location: Location, name: &str) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: ModelKind::File,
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

fn trash_entry(location: Location, display_name: &str, physical: Option<PathBuf>) -> FileEntry {
    let mut entry = entry_at(location, display_name);
    entry.thumbnail_path = physical;
    entry
}

fn file_target(path: PathBuf, kind: Kind) -> Option<Target> {
    Some(Target {
        source: Source::File(path),
        kind,
    })
}

fn camera_target(uri: &str) -> Option<Target> {
    Some(Target {
        source: Source::Camera(uri.to_owned()),
        kind: Kind::Camera,
    })
}

#[test]
fn trash_and_admin_target_eligibility() {
    let gvfs_mirror = PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas/photo.png");
    let trash_png = PathBuf::from("/home/u/.local/share/Trash/files/photo.png.2");
    let trash_raw = PathBuf::from("/home/u/.local/share/Trash/files/shot.cr2.2");
    let trash_stl = PathBuf::from("/home/u/.local/share/Trash/files/part.stl.2");
    let mut trash_dir = trash_entry(
        Location::uri("trash:///album"),
        "album",
        Some(PathBuf::from("/home/u/.local/share/Trash/files/album")),
    );
    trash_dir.kind = ModelKind::Directory;

    let cases = [
        (
            "trash image uses physical path and display name extension",
            trash_entry(
                Location::uri("trash:///photo.png.2"),
                "photo.png",
                Some(trash_png.clone()),
            ),
            None,
            file_target(trash_png, Kind::Image),
        ),
        (
            "trash RAW uses display name extension",
            trash_entry(
                Location::uri("trash:///shot.cr2.2"),
                "shot.cr2",
                Some(trash_raw.clone()),
            ),
            None,
            file_target(trash_raw, Kind::RawImage),
        ),
        (
            "trash STL keeps rendered model classification",
            trash_entry(
                Location::uri("trash:///part.stl.2"),
                "part.stl",
                Some(trash_stl.clone()),
            ),
            None,
            file_target(trash_stl, Kind::RenderedModel),
        ),
        (
            "trash without validated local path never queries mirror",
            trash_entry(Location::uri("trash:///photo.png"), "photo.png", None),
            Some(gvfs_mirror.clone()),
            None,
        ),
        (
            "trash directory never gets a thumbnail",
            trash_dir,
            None,
            None,
        ),
        (
            "administrator files never cache thumbnails",
            entry_at(Location::uri("admin:///root/secret.png"), "secret.png"),
            Some(gvfs_mirror),
            None,
        ),
    ];

    for (label, entry, mirror, expected) in cases {
        assert_eq!(
            resolve_target(&entry, |_| mirror.clone()),
            expected,
            "{label}"
        );
    }
}

#[test]
fn camera_target_eligibility() {
    let gvfs_mirror = PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas/photo.png");
    let cases = [
        (
            "gphoto2 JPEG uses camera preview pipeline",
            entry_at(
                Location::uri("gphoto2://camera/DCIM/100CANON/IMG_0001.JPG"),
                "IMG_0001.JPG",
            ),
            None,
            camera_target("gphoto2://camera/DCIM/100CANON/IMG_0001.JPG"),
        ),
        (
            "gphoto2 RAW uses camera preview pipeline",
            entry_at(
                Location::uri("gphoto2://camera/DCIM/100CANON/IMG_0002.CR2"),
                "IMG_0002.CR2",
            ),
            None,
            camera_target("gphoto2://camera/DCIM/100CANON/IMG_0002.CR2"),
        ),
        (
            "gphoto2 STL is rejected without mirror fallback",
            entry_at(Location::uri("gphoto2://camera/model.stl"), "model.stl"),
            Some(gvfs_mirror),
            None,
        ),
        (
            "gphoto2 text file gets fallback icon",
            entry_at(Location::uri("gphoto2://camera/readme.txt"), "readme.txt"),
            None,
            None,
        ),
    ];

    for (label, entry, mirror, expected) in cases {
        assert_eq!(
            resolve_target(&entry, |_| mirror.clone()),
            expected,
            "{label}"
        );
    }
}

#[test]
fn mtp_and_gvfs_target_eligibility() {
    let gvfs_mirror = PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas/photo.png");
    let mtp_mirror = PathBuf::from("/run/user/1000/gvfs/mtp:host=phone/DCIM/photo.jpg");

    let cases = [
        (
            "MTP with FUSE mirror renders through local sandbox path",
            entry_at(
                Location::uri("mtp://phone/Internal/DCIM/photo.jpg"),
                "photo.jpg",
            ),
            Some(mtp_mirror.clone()),
            file_target(mtp_mirror.clone(), Kind::Image),
        ),
        (
            "MTP without FUSE mirror falls back to preview icon pipeline",
            entry_at(
                Location::uri("mtp://phone/Internal/DCIM/photo.jpg"),
                "photo.jpg",
            ),
            None,
            camera_target("mtp://phone/Internal/DCIM/photo.jpg"),
        ),
        (
            "MTP STL is rejected even with mirror",
            entry_at(Location::uri("mtp://phone/Internal/model.stl"), "model.stl"),
            Some(mtp_mirror),
            None,
        ),
        (
            "GVfs SMB with FUSE mirror renders through mirror path",
            entry_at(Location::uri("smb://nas/share/photo.png"), "photo.png"),
            Some(gvfs_mirror.clone()),
            file_target(gvfs_mirror.clone(), Kind::Image),
        ),
        (
            "GVfs SMB without FUSE mirror falls back to generic icon",
            entry_at(Location::uri("smb://nas/share/photo.png"), "photo.png"),
            None,
            None,
        ),
        (
            "GVfs STL never renders a 3D model over FUSE",
            entry_at(Location::uri("sftp://host/models/part.stl"), "part.stl"),
            Some(gvfs_mirror),
            None,
        ),
    ];

    for (label, entry, mirror, expected) in cases {
        assert_eq!(
            resolve_target(&entry, |_| mirror.clone()),
            expected,
            "{label}"
        );
    }
}

#[test]
fn non_native_classify_keys_distinct_uris_and_stamps() {
    let camera_a = entry_at(
        Location::uri("gphoto2://camera/DCIM/100CANON/IMG_0001.JPG"),
        "IMG_0001.JPG",
    );
    let camera_b = entry_at(
        Location::uri("gphoto2://camera/DCIM/101CANON/IMG_0001.JPG"),
        "IMG_0001.JPG",
    );
    let (key_a, model_a) = classify(&camera_a);
    let (key_b, model_b) = classify(&camera_b);
    assert!(!model_a && !model_b);
    assert_ne!(key_a.expect("camera a key"), key_b.expect("camera b key"));

    let mut camera_changed = camera_a.clone();
    camera_changed.modified_unix_seconds = MetadataValue::Known(1_700_000_999);
    assert_ne!(classify(&camera_a).0, classify(&camera_changed).0);

    let gvfs_a = entry_at(Location::uri("smb://nas/share/photo.png"), "photo.png");
    let mut gvfs_bigger = gvfs_a.clone();
    gvfs_bigger.size = MetadataValue::Known(2048);
    let mirror = |_: &str| Some(PathBuf::from("/run/user/1000/gvfs/smb-share/photo.png"));
    assert_ne!(
        classify_with(&gvfs_a, mirror).0.expect("gvfs key"),
        classify_with(&gvfs_bigger, mirror).0.expect("gvfs resized"),
    );
}

#[test]
fn trash_and_gio_mirror_classification_distinguish_entries_and_stl() {
    let trash_1 = trash_entry(
        Location::uri("trash:///photo.png"),
        "photo.png",
        Some(PathBuf::from("/home/u/.local/share/Trash/files/photo.png")),
    );
    let trash_2 = trash_entry(
        Location::uri("trash:///photo.png.2"),
        "photo.png",
        Some(PathBuf::from(
            "/home/u/.local/share/Trash/files/photo.png.2",
        )),
    );
    let native = entry_at(
        Location::local("/home/u/.local/share/Trash/files/photo.png"),
        "photo.png",
    );

    let k1 = classify(&trash_1).0.expect("trash 1 key");
    let k2 = classify(&trash_2).0.expect("trash 2 key");
    let kn = classify(&native).0.expect("native key");
    assert_ne!(k1, k2);
    assert_ne!(k1, kn);

    let trash_stl = trash_entry(
        Location::uri("trash:///part.stl.2"),
        "part.stl",
        Some(PathBuf::from("/home/u/.local/share/Trash/files/part.stl.2")),
    );
    let (stl_key, rendered_model) = classify(&trash_stl);
    assert!(stl_key.is_some() && rendered_model);

    let directory = tempfile::tempdir().expect("tempdir");
    let mirror_png = directory.path().join("remote.png");
    let mirror_stl = directory.path().join("remote.stl");
    std::fs::write(&mirror_png, b"fixture").expect("png fixture");
    std::fs::write(&mirror_stl, b"fixture").expect("stl fixture");
    let uri_png = entry_at(
        Location::uri(gio::File::for_path(&mirror_png).uri().to_string()),
        "remote.png",
    );
    let uri_stl = entry_at(
        Location::uri(gio::File::for_path(&mirror_stl).uri().to_string()),
        "remote.stl",
    );
    assert!(classify(&uri_png).0.is_some());
    assert!(classify(&uri_stl).0.is_none());
}

#[test]
fn camera_jobs_skip_disk_cache_reads_and_respect_cancellation() {
    let mut pool = Pool::default();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    pool.enqueue(Job {
        target: Target {
            source: Source::Camera("gphoto2://camera/DCIM/cancelled.JPG".into()),
            kind: Kind::Camera,
        },
        edge: 64,
        cancellation: cancelled,
        done: Box::new(|_| {}),
    });
    pool.enqueue(Job {
        target: Target {
            source: Source::Camera("gphoto2://camera/DCIM/live.JPG".into()),
            kind: Kind::Camera,
        },
        edge: 64,
        cancellation: Cancellation::default(),
        done: Box::new(|_| {}),
    });
    assert!(pool.reads.is_empty());
    assert_eq!(pool.renders.len(), 2);

    let Some(Start::Render(started)) = pool.next(2) else {
        panic!("expected live camera job to start as render");
    };
    assert_eq!(
        started.job.target.source,
        Source::Camera("gphoto2://camera/DCIM/live.JPG".into())
    );
    assert_eq!(pool.running, 1);
    assert_eq!(pool.heavy, 0);
    assert!(pool.next(2).is_none());
}

fn write_cached_png(path: &Path) {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([40, 160, 210, 255]));
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    std::fs::write(path, &png).expect("write png");
    let mtime = std::fs::metadata(path).expect("metadata").mtime();
    strata_fs::adapters::thumbnail_cache::store(path, mtime, &png);
}

fn run_job(target: Target, edge: u32, cancellation: Cancellation) -> Made {
    let context = glib::MainContext::default();
    let _owner = context.acquire().expect("own default main context");
    let result: Rc<RefCell<Option<Made>>> = Rc::new(RefCell::new(None));
    let capture = result.clone();
    submit(Job {
        target,
        edge,
        cancellation,
        done: Box::new(move |made| {
            *capture.borrow_mut() = Some(made);
        }),
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while result.borrow().is_none() {
        assert!(Instant::now() < deadline, "thumbnail job timed out");
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let taken = result.borrow_mut().take();
    taken.expect("job delivered result")
}

#[test]
fn trash_and_gvfs_mirror_jobs_dispatch_and_camera_without_daemon_falls_back() {
    let cache = tempfile::tempdir().expect("cache dir");
    crate::test_support::in_own_process(
        "thumbnails::tests::non_native::trash_and_gvfs_mirror_jobs_dispatch_and_camera_without_daemon_falls_back",
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            let folder = tempfile::tempdir().expect("fixture dir");

            let trashed = folder.path().join("photo.png.2");
            write_cached_png(&trashed);
            let trash = trash_entry(
                Location::uri("trash:///photo.png.2"),
                "photo.png",
                Some(trashed),
            );
            let trash_made = run_job(
                target(&trash).expect("trash target"),
                32,
                Cancellation::default(),
            );
            assert!(matches!(trash_made.outcome, Outcome::Ready { .. }));

            let mirror_path = folder.path().join("mirror.png");
            write_cached_png(&mirror_path);
            let gvfs = entry_at(
                Location::uri(gio::File::for_path(&mirror_path).uri().to_string()),
                "mirror.png",
            );
            let gvfs_made = run_job(
                target(&gvfs).expect("gvfs mirror target"),
                32,
                Cancellation::default(),
            );
            assert!(matches!(gvfs_made.outcome, Outcome::Ready { .. }));

            let camera = entry_at(
                Location::uri("gphoto2://missing-camera/DCIM/IMG_0001.JPG"),
                "IMG_0001.JPG",
            );
            let camera_made = run_job(
                target(&camera).expect("camera target"),
                32,
                Cancellation::default(),
            );
            assert_eq!(camera_made.outcome, Outcome::Failed);
            assert!(camera_made.metadata.is_none());
        },
    );
}
