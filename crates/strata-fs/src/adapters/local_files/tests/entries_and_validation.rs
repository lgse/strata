// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    io::ErrorKind,
    os::unix::{ffi::OsStrExt, fs::symlink},
};

use super::*;

fn browse_info(ft: gio::FileType, target: Option<&str>, attrs: &str) -> gio::FileInfo {
    let info = gio::FileInfo::new();
    info.set_name("share-alias");
    info.set_display_name("Documents");
    info.set_file_type(ft);
    if let Some(t) = target {
        info.set_attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI, t);
    }
    let m = gio::FileAttributeMatcher::new(attrs);
    for a in info.list_attributes(None) {
        if !m.matches(&a) {
            info.remove_attribute(&a);
        }
    }
    info
}

fn target_info(name: &str, size: u64, modified: u64) -> gio::FileInfo {
    let info = gio::FileInfo::new();
    info.set_name(name);
    info.set_display_name(name);
    info.set_file_type(gio::FileType::Regular);
    info.set_size(size as i64);
    info.set_attribute_uint64(gio::FILE_ATTRIBUTE_TIME_MODIFIED, modified);
    info
}

fn recent_info(target: &str, recent_modified: i64) -> gio::FileInfo {
    let info = target_info("recent-item", 999, 999);
    info.set_attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI, target);
    info.set_attribute_int64(gio::FILE_ATTRIBUTE_RECENT_MODIFIED, recent_modified);
    info
}

#[test]
fn entry_mapping_recent_trash_thumbnails_validation_and_log_privacy() -> Result<(), Box<dyn Error>>
{
    use crate::adapters::{FsOp, FsQuirks, Quirks};

    // Shortcut/Mountable target URIs resolve; bad targets & non-shortcut entries keep original location.
    let exp = location_for_file(&gio::File::for_uri("smb://server/Shared%20Documents")).expect("v");
    let e = entry_from_info(
        Location::uri("network:///share-alias"),
        browse_info(
            gio::FileType::Shortcut,
            Some("smb://server/Shared%20Documents"),
            LIST_ATTRIBUTES,
        ),
    );
    assert!(e.location == exp && e.is_directory() && e.size == MetadataValue::Unknown);
    let loc = Location::uri("smb://server/share-alias");
    assert_eq!(
        entry_from_info(
            loc.clone(),
            browse_info(gio::FileType::Mountable, Some("not-a-uri"), LIST_ATTRIBUTES)
        )
        .location,
        loc
    );
    let trash_loc = Location::uri("trash:///share-alias");
    assert_eq!(
        entry_from_info(
            trash_loc.clone(),
            browse_info(
                gio::FileType::Regular,
                Some("file:///fixture/target"),
                FULL_ATTRIBUTES
            )
        )
        .location,
        trash_loc
    );

    // Non-UTF-8 URI children preserve native bytes and percent-encoded URIs.
    let info = gio::FileInfo::new();
    info.set_name(OsStr::from_bytes(b"\xff name"));
    info.set_display_name("x");
    info.set_file_type(gio::FileType::Regular);
    let listed = listed_entry(
        RequestId(1),
        &Location::uri("sftp://host/share"),
        &gio::File::for_uri("sftp://host/share"),
        info,
    )
    .expect("listed");
    assert!(
        listed.location == Location::uri("sftp://host/share/%FF%20name")
            && listed.native_name.as_bytes() == b"\xff name"
    );

    // Recent entries resolve targets, separate recency, reject recent:// loops & stale targets, classify symlinks.
    let rec = recent_info("file:///fixture/target.txt", 42);
    let e = recent_entry_from_target(
        &rec,
        "recent:///1".into(),
        entry_from_info(
            recent_target_location(&rec).expect("t"),
            target_info("target.txt", 7, 123),
        ),
    )
    .expect("e");
    assert!(
        e.location == Location::local("/fixture/target.txt")
            && e.size == MetadataValue::Known(7)
            && e.modified_unix_seconds == MetadataValue::Known(123)
            && e.recent_unix_seconds == MetadataValue::Known(42)
    );
    assert_eq!(
        recent_target_location(&recent_info("recent:///loop", 42)),
        None
    );
    let loop_t = target_info("link", 7, 123);
    loop_t.set_file_type(gio::FileType::Shortcut);
    loop_t.set_attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI, "recent:///loop");
    assert!(
        recent_entry_from_target(
            &rec,
            "recent:///3".into(),
            entry_from_info(Location::local("/fixture/link"), loop_t)
        )
        .is_none()
    );

    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("d"))?;
    fs::write(dir.path().join("a.zip"), b"x")?;
    {
        let _s = serial();
        let deadline = Instant::now() + Duration::from_secs(10);
        let stale = glib::MainContext::default().block_on(resolve_recent_entry(
            recent_info("file:///fixture/missing-recent-target", 42),
            "recent:///m".into(),
            false,
            deadline,
        ));
        assert!(matches!(stale, RecentEntryResolution::Stale));
        for (link, target, kind) in [
            ("fl.zip", "a.zip", EntryKind::FileSymbolicLink),
            ("dl", "d", EntryKind::DirectorySymbolicLink),
            ("bl", "missing", EntryKind::SymbolicLink),
        ] {
            let p = dir.path().join(link);
            symlink(target, &p)?;
            let uri = gio::File::for_path(&p).uri();
            let res = glib::MainContext::default().block_on(resolve_recent_entry(
                recent_info(&uri, 42),
                uri.to_string(),
                false,
                deadline,
            ));
            assert!(
                matches!(res, RecentEntryResolution::Entry(entry) if entry.kind == kind),
                "{link}"
            );
        }
    }

    // Streamed vs full creation-time metadata & trash thumbnail separation (including raw non-UTF-8).
    let loc = Location::uri("smb://server/folder/file");
    let info = browse_info(gio::FileType::Regular, None, LIST_ATTRIBUTES);
    assert_eq!(
        entry_from_info(loc.clone(), info.clone()).created_unix_seconds,
        MetadataValue::Unknown
    );
    info.set_attribute_uint64(gio::FILE_ATTRIBUTE_TIME_CREATED, 123);
    assert_eq!(
        update_from_info(&info, &loc).0.created_unix_seconds,
        MetadataValue::Known(123)
    );
    info.remove_attribute(gio::FILE_ATTRIBUTE_TIME_CREATED);
    assert_eq!(
        update_from_info(&info, &loc).0.created_unix_seconds,
        MetadataValue::Unavailable
    );

    let img = |target: Option<&str>| {
        let i = target_info("photo.png.2", 42, 123);
        if let Some(t) = target {
            i.set_attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI, t);
        }
        i
    };
    let raw_path = PathBuf::from(OsString::from_vec(
        b"/fixture/Trash/files/photo-\xff.png".to_vec(),
    ));
    let te = entry_from_info(
        Location::uri("trash:///photo"),
        img(Some(&gio::File::for_path(&raw_path).uri())),
    );
    assert!(
        te.local_thumbnail_path() == Some(raw_path.as_path())
            && te.location.native_path().is_none()
    );
    for bad in [None, Some("smb://h/s/p.png"), Some("file://host/p.png")] {
        assert_eq!(
            entry_from_info(Location::uri("trash:///p"), img(bad)).local_thumbnail_path(),
            None
        );
    }
    assert_eq!(
        entry_from_info(
            Location::uri("smb://h/s/p.png"),
            img(Some("file:///fixture/t.png"))
        )
        .local_thumbnail_path(),
        None
    );

    // Sync & async local/URI validation (including off-main-thread execution).
    let denied = || glib::Error::new(gio::IOErrorEnum::PermissionDenied, "Permission denied");
    assert_eq!(
        uri_validation_result(&Location::uri("admin:///root"), Err(denied())),
        Err(LocationValidationError::NotAuthorized)
    );
    assert!(matches!(
        uri_validation_result(&Location::uri("sftp://host/root"), Err(denied())),
        Err(LocationValidationError::Unavailable(_))
    ));
    assert_eq!(
        LocationValidationError::from(std::io::Error::from(ErrorKind::PermissionDenied)),
        LocationValidationError::Inaccessible
    );

    let file = dir.path().join("file.txt");
    fs::write(&file, b"fixture")?;
    assert_eq!(
        LocalFileSource.validate_location(&Location::local(dir.path())),
        Ok(())
    );
    assert_eq!(
        LocalFileSource.validate_location(&Location::local(&file)),
        Err(LocationValidationError::NotDirectory)
    );
    assert_eq!(
        LocalFileSource.validate_location(&Location::local(dir.path().join("missing"))),
        Err(LocationValidationError::Missing)
    );

    {
        let _s = serial();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder)?;
        let gate = Gate::default();
        let _sc = FsQuirks::install(
            dir.path(),
            Quirks {
                before: vec![(FsOp::FolderStamp, "folder", 0, gate.racer())],
                ..Quirks::default()
            },
        );
        let (ans, ticked) = (Rc::new(RefCell::new(None)), Rc::new(Cell::new(false)));
        let (slot, tick) = (ans.clone(), ticked.clone());
        glib::timeout_add_local_once(Duration::from_millis(10), move || tick.set(true));
        let _v = LocalFileSource.validate_location_async(
            Location::local(&folder),
            Rc::new(move |r| {
                slot.replace(Some(r));
            }),
        );
        drain_until(|| gate.reached() && ticked.get());
        assert!(ans.borrow().is_none());
        gate.release();
        drain_until(|| ans.borrow().is_some());
        assert_eq!(ans.take(), Some(Ok(())));
    }

    // INFO vs DEBUG privacy & credential/query/fragment redaction across load, validation, and monitor errors.
    let native_path = "/home/alice/sentinel-private";
    let remote =
        Location::uri("sftp://alice:password;key=secret@example.com/private?token=secret#frag");
    let logs = capture_logs(|| {
        log_directory_load_started(RequestId(42), &Location::local(native_path));
        log_directory_load_started(RequestId(43), &remote);
    });
    for (id, msg, lvl, show, hide) in [
        (
            42,
            "directory load started",
            "INFO",
            "backend=native",
            native_path,
        ),
        (
            42,
            "directory load location",
            "DEBUG",
            native_path,
            "password",
        ),
        (
            43,
            "directory load started",
            "INFO",
            "backend=sftp",
            "example.com",
        ),
        (
            43,
            "directory load location",
            "DEBUG",
            "sftp://example.com/private",
            "secret",
        ),
    ] {
        let line = logs
            .lines()
            .find(|l| l.contains(msg) && l.contains(&format!("request_id={id}")))
            .expect("line");
        assert!(
            line.split_whitespace().next() == Some(lvl)
                && line.contains(show)
                && !line.contains(hide),
            "{line}"
        );
    }

    let loc = Location::uri("sftp://alice@host.example/private");
    let err = glib::Error::new(
        gio::IOErrorEnum::Failed,
        "Unable to read sftp://alice:secret@host.example/private?token=hidden#frag",
    );
    let Err(LocationValidationError::Unavailable(vmsg)) =
        uri_validation_result(&loc, Err(err.clone()))
    else {
        panic!("unavailable")
    };
    let DirectoryEvent::Failed { message: emsg, .. } =
        remote_directory_failure(RequestId(42), &loc, &err)
    else {
        panic!("failed")
    };
    let diag = capture_logs(|| log_monitor_metadata_error(&loc, &err));
    assert!(
        diag.contains("sftp://host.example/private")
            && vmsg == crate::services::UNEXPECTED_SYSTEM_ERROR
            && emsg == crate::services::UNEXPECTED_SYSTEM_ERROR
    );
    assert!(
        ["alice", "secret", "token", "hidden", "frag"]
            .iter()
            .all(|h| !vmsg.contains(h) && !emsg.contains(h) && !diag.contains(h))
    );
    Ok(())
}

#[test]
fn entry_gio_could_not_stat_maps_without_criticals() {
    let mut entry = None;
    let criticals = gio_criticals(|| {
        entry = Some(entry_from_info(
            Location::local("/locked/inside.txt"),
            unstatted_info("inside.txt"),
        ));
    });
    let entry = entry.expect("entry");
    assert_eq!(
        (entry.kind, entry.size, criticals),
        (
            EntryKind::Other,
            MetadataValue::Unknown,
            Vec::<String>::new()
        )
    );
}
