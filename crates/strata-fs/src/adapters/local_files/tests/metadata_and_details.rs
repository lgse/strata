// SPDX-License-Identifier: MIT

use std::{os::unix::fs::symlink, process::Command, sync::mpsc};

use super::*;

const COMPLETE: Option<MetadataOutcome> = Some(MetadataOutcome::Complete);

fn encode_clip(path: &Path, seconds: u32) {
    let args = format!(
        "-nostdin -y -v error -f lavfi -i testsrc2=size=16x16:rate=1:duration={seconds} -c:v ffv1 -threads 1"
    );
    assert!(
        Command::new("ffmpeg")
            .args(args.split(' '))
            .arg(path)
            .status()
            .expect("ffmpeg")
            .success()
    );
}

fn last_update(events: &[DirectoryEvent]) -> Option<&MetadataUpdate> {
    events.iter().rev().find_map(|e| match e {
        DirectoryEvent::MetadataFilled { updates, .. } => updates.first(),
        _ => None,
    })
}

fn icon_req(id: u64, path: &Path) -> MetadataRequest {
    MetadataRequest {
        id: RequestId(id),
        include_icon_details: true,
        ..metadata_request(vec![Location::local(path)])
    }
}

#[test]
fn metadata_of_an_entry_gio_could_not_stat_is_unavailable() {
    let info = unstatted_info("inside.txt");
    let location = Location::local("/locked/inside.txt");
    let mut update = None;
    let criticals = gio_criticals(|| {
        let (mut filled, _) = update_from_info(&info, &location);
        fill_icon_details_with_probe(
            &mut filled,
            &info,
            &location,
            &gio::Cancellable::new(),
            Instant::now() + Duration::from_secs(10),
            |_, _, _| panic!("an entry of unknown type has no media to probe"),
        );
        update = Some(filled);
    });
    let update = update.expect("update");
    assert_eq!(
        (
            update.size,
            update.modified_unix_seconds,
            update.mode,
            update.child_count,
            criticals
        ),
        (
            MetadataValue::Unavailable,
            MetadataValue::Unavailable,
            MetadataValue::Unavailable,
            MetadataValue::Unavailable,
            Vec::<String>::new()
        )
    );
}

#[test]
fn metadata_fill_outcomes_permissions_streaming_and_symlinks() -> Result<(), Box<dyn Error>> {
    let gone = tempfile::tempdir()?;
    let admin = Location::uri("admin:///root/secret");
    assert!(
        !LocalFileSource.supports_metadata_fill(&admin)
            && LocalFileSource.supports_metadata_fill(&Location::local("/tmp/f"))
    );
    for (req, expected) in [
        (
            MetadataRequest {
                full: true,
                ..metadata_request(vec![])
            },
            COMPLETE,
        ),
        (
            MetadataRequest {
                time_budget: Duration::ZERO,
                ..metadata_request(vec![Location::local("/fixture/f")])
            },
            Some(MetadataOutcome::Truncated),
        ),
        (
            MetadataRequest {
                full: true,
                ..metadata_request(vec![Location::local(gone.path().join("a"))])
            },
            Some(MetadataOutcome::Failed),
        ),
        (
            metadata_request(vec![Location::uri("sftp://host/share/p.jpg")]),
            Some(MetadataOutcome::Failed),
        ),
        (
            metadata_request(vec![admin]),
            Some(MetadataOutcome::Unsupported),
        ),
    ] {
        assert_eq!(fill_outcome(&run_fill(req)), expected);
    }

    // Locked vs open listable parity, live mode/size, symlink target following, and multi-chunk streaming.
    let dir = tempfile::tempdir()?;
    let (locked, open, file) = (
        dir.path().join("locked"),
        dir.path().join("open"),
        dir.path().join("file.txt"),
    );
    fs::create_dir(&locked)?;
    fs::create_dir(&open)?;
    fs::write(&file, b"content")?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640))?;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
    let (link, dlink) = (dir.path().join("link.txt"), dir.path().join("dlink"));
    symlink(&file, &link)?;
    symlink(&open, &dlink)?;

    let scanned = run_enumerate(DirectoryRequest {
        include_metadata: true,
        ..directory_request(Location::local(dir.path()))
    });
    let filled = run_fill(MetadataRequest {
        full: true,
        ..metadata_request(
            [&locked, &open, &file, &link, &dlink]
                .map(Location::local)
                .to_vec(),
        )
    });
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))?;
    let locked_ok = MetadataValue::Known(rustix::process::geteuid().is_root());
    let scan_map: HashMap<_, _> = batched_entries(&scanned)
        .into_iter()
        .map(|e| (e.location, e.listable))
        .collect();
    let fill_map: HashMap<_, _> = filled_updates(&filled)
        .map(|u| (u.location.clone(), u.clone()))
        .collect();
    assert!(
        scan_map[&Location::local(&locked)] == locked_ok
            && fill_map[&Location::local(&locked)].listable == locked_ok
    );
    assert!(fill_map[&Location::local(&open)].listable == MetadataValue::Known(true));
    assert!(
        fill_map[&Location::local(&file)].size == MetadataValue::Known(7)
            && fill_map[&Location::local(&file)].mode == MetadataValue::Known(0o100640)
    );
    assert!(
        fill_map[&Location::local(&link)].size == MetadataValue::Known(7)
            && fill_map[&Location::local(&dlink)].size == MetadataValue::Unknown
    );

    let many = tempfile::tempdir()?;
    let paths: Vec<_> = (0..20)
        .map(|i| {
            let p = many.path().join(format!("f-{i}.txt"));
            fs::write(&p, b"c").expect("w");
            Location::local(p)
        })
        .collect();
    let ev = run_fill(metadata_request(paths));
    assert!(
        fill_outcome(&ev) == COMPLETE
            && ev
                .iter()
                .filter(|e| matches!(e, DirectoryEvent::MetadataFilled { .. }))
                .count()
                > 1
    );
    Ok(())
}

#[test]
fn icon_details_cache_probes_fences_and_staged_publishing() -> Result<(), Box<dyn Error>> {
    // LRU & revisit history bounding.
    let mut cache = IconDetailsCache::default();
    let fp = IconDetailsFingerprint {
        size: 1,
        modified_seconds: 1,
        modified_nanoseconds: 0,
        changed_seconds: 1,
        changed_nanoseconds: 0,
    };
    let det = IconDetails {
        image_dimensions: MetadataValue::Known((1, 1)),
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
    };
    for i in 0..MAX_ICON_DETAILS_CACHE_ENTRIES {
        cache.insert(PathBuf::from(i.to_string()), fp, det.clone());
    }
    for _ in 0..MAX_ICON_DETAILS_CACHE_ENTRIES * 5 {
        assert!(cache.get(Path::new("0"), fp).is_some());
    }
    assert!(cache.recent.len() <= MAX_ICON_DETAILS_CACHE_ENTRIES * 4);
    cache.insert(PathBuf::from("new"), fp, det);
    assert!(cache.get(Path::new("0"), fp).is_some() && cache.get(Path::new("1"), fp).is_none());

    // Image dimensions, fake-media skip, ffmpeg duration caching, and fenced child count (direct & symlink alias).
    let dir = tempfile::tempdir()?;
    let (png, fake_mp4, clip) = (
        dir.path().join("p.png"),
        dir.path().join("c.mp4"),
        dir.path().join("c.mkv"),
    );
    let mut png_bytes = Vec::new();
    cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)?.write_to_png(&mut png_bytes)?;
    fs::write(&png, png_bytes)?;
    fs::write(&fake_mp4, "export const x = 1;\n")?;
    encode_clip(&clip, 2);
    assert_eq!(
        last_update(&run_fill(icon_req(1, &png))).map(|u| u.image_dimensions.clone()),
        Some(MetadataValue::Known((1, 1)))
    );
    assert!(
        last_update(&run_fill(icon_req(1, &fake_mp4))).map(|u| u.duration_seconds.clone())
            == Some(MetadataValue::Unavailable)
            && media_metadata_probe_count(&fake_mp4) == 0
    );
    assert_eq!(
        last_update(&run_fill(icon_req(1, &clip))).map(|u| u.duration_seconds.clone()),
        Some(MetadataValue::Known(2))
    );
    assert!(
        last_update(&run_fill(icon_req(2, &clip))).map(|u| u.duration_seconds.clone())
            == Some(MetadataValue::Known(2))
            && media_metadata_probe_count(&clip) == 1
    );

    let counted = dir.path().join("counted");
    fs::create_dir(&counted)?;
    fs::write(counted.join("1"), b"1")?;
    let alias = dir.path().join("alias");
    symlink(&counted, &alias)?;
    let activity = file_activity::begin(file_activity::OperationScope::default());
    let real = counted.canonicalize()?;
    for folder in [counted.as_path(), alias.as_path()] {
        let fence = activity.fence([real.clone()]);
        assert_eq!(
            last_update(&run_fill(icon_req(1, folder))).map(|u| u.child_count.clone()),
            Some(MetadataValue::Unknown)
        );
        drop(fence);
        assert_eq!(
            last_update(&run_fill(icon_req(2, folder))).map(|u| u.child_count.clone()),
            Some(MetadataValue::Known(1))
        );
    }

    // Cancelled/held media probes never poison cache; cheap metadata publishes before slow detail probes.
    let jpg = dir.path().join("photo.jpg");
    fs::write(&jpg, b"\xff\xd8\xff\xe0\0\x10JFIF\0")?;
    let jpg_loc = Location::local(&jpg);
    let jpg_info = gio::File::for_path(&jpg).query_info(
        METADATA_ATTRIBUTES,
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    )?;
    for (cancels, err, filled) in [
        (true, "cancelled", false),
        (false, file_activity::HELD_FOR_OPERATION, true),
    ] {
        let cancel = gio::Cancellable::new();
        let (mut u, _) = update_from_info(&jpg_info, &jpg_loc);
        let probed = fill_icon_details_with_probe(
            &mut u,
            &jpg_info,
            &jpg_loc,
            &cancel,
            Instant::now() + Duration::from_secs(10),
            |_, _, c| {
                if cancels {
                    c.cancel();
                }
                Err(err.into())
            },
        );
        assert!(
            probed == filled
                && u.image_dimensions == MetadataValue::Unknown
                && cached_icon_details_for_revisit(&jpg).is_none()
        );
    }

    let _serial = serial();
    let (p1, p2) = (dir.path().join("a.jpg"), dir.path().join("b.jpg"));
    fs::write(&p1, b"content")?;
    fs::write(&p2, b"content")?;
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    glib::MainContext::default().block_on(async move {
        let (done_tx, done_rx) = futures_channel::oneshot::channel();
        let done_tx = RefCell::new(Some(done_tx));
        let handle = fill_parallel_with(
            1,
            RequestId(2),
            vec![Location::local(&p1)],
            false,
            Duration::from_secs(10),
            Rc::new(move |e| {
                if let DirectoryEvent::MetadataFinished { outcome, .. } = e {
                    assert_eq!(outcome, MetadataOutcome::Complete);
                    let _ = done_tx.borrow_mut().take().map(|tx| tx.send(()));
                }
            }),
        );
        done_rx.await.expect("done");
        drop(handle);

        let (done_tx, done_rx) = futures_channel::oneshot::channel();
        let done_tx = RefCell::new(Some(done_tx));
        let (cheap, details) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
        let (c2, d2) = (cheap.clone(), details.clone());
        let handle = fill_parallel_with_details(
            1,
            RequestId(1),
            vec![Location::local(p1), Location::local(p2)],
            true,
            Duration::from_secs(10),
            Rc::new(move |e| match e {
                DirectoryEvent::MetadataFilled { updates, .. } => {
                    for u in &updates {
                        if u.image_dimensions == MetadataValue::Unknown {
                            c2.set(c2.get() + 1);
                            if c2.get() == 2 {
                                release.send(()).expect("r1");
                            }
                        } else {
                            assert!(
                                c2.get() == 2
                                    && u.image_dimensions == MetadataValue::Known((20, 30))
                            );
                            d2.set(d2.get() + 1);
                            if d2.get() == 1 {
                                release.send(()).expect("r2");
                            }
                        }
                    }
                }
                DirectoryEvent::MetadataFinished { outcome, .. } => {
                    assert_eq!(outcome, MetadataOutcome::Complete);
                    done_tx
                        .borrow_mut()
                        .take()
                        .expect("once")
                        .send(())
                        .expect("send");
                }
                _ => {}
            }),
            move |u, _, _, _, _| {
                wait.lock()
                    .expect("l")
                    .recv_timeout(Duration::from_secs(5))
                    .expect("wait");
                u.image_dimensions = MetadataValue::Known((20, 30));
                true
            },
        );
        done_rx.await.expect("done");
        assert_eq!((cheap.get(), details.get()), (2, 2));
        drop(handle);
    });
    Ok(())
}

#[test]
fn a_folder_of_root_is_never_reported_read_only() {
    for (uid, can_write, expected) in [
        (Some(1000), Some(false), Some(false)),
        (Some(1000), Some(true), Some(true)),
        (Some(1000), None, None),
        (Some(0), Some(false), None),
        (Some(0), Some(true), Some(true)),
        (None, Some(false), Some(false)),
    ] {
        let info = gio::FileInfo::new();
        if let Some(uid) = uid {
            info.set_attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_UID, uid);
        }
        if let Some(can_write) = can_write {
            info.set_attribute_boolean(gio::FILE_ATTRIBUTE_ACCESS_CAN_WRITE, can_write);
        }
        assert_eq!(info_can_write(&info), expected, "{uid:?} {can_write:?}");
    }
}
