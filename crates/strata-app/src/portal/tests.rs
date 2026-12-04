// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    future::Future,
    os::unix::ffi::OsStringExt as _,
    path::Path,
};

use strata_core::model::{EntryKind, FileEntry};
use strata_test_support::PrivateContext;

use super::*;
use crate::test_support::remote::remote_file_entry;

fn run_async<T>(f: impl Future<Output = T>) -> T {
    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| ctx.block_on(f)).unwrap()
}

fn entry(path: &Path, dir: bool) -> FileEntry {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut e = remote_file_entry(Location::local(path), &name);
    if dir {
        e.kind = EntryKind::Directory;
    }
    e.native_name = path.file_name().unwrap_or_default().to_owned();
    e
}

fn filter(label: &str, rules: Vec<FilterRule>) -> PortalFileFilter {
    PortalFileFilter {
        label: label.to_owned(),
        rules,
    }
}

fn bool_choice(id: &str) -> PortalChoice {
    PortalChoice {
        id: id.to_owned(),
        label: "C".into(),
        pairs: Vec::new(),
        initial_selection: "false".into(),
    }
}

#[test]
fn save_file_suggestion_precedence_and_fallbacks() {
    let (cur, ign) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (cp, ip) = (cur.path().to_path_buf(), ign.path().to_path_buf());

    for hint in [
        None,
        Some(PathBuf::from("relative")),
        Some(cp.join("missing")),
        Some(cp.clone()),
    ] {
        let want = if hint.as_ref() == Some(&cp) {
            cp.clone()
        } else {
            default_save_folder()
        };
        assert_eq!(run_async(accessible_folder(hint.clone(), Vec::new())), want);
        assert_eq!(
            run_async(save_file_suggestion(
                None,
                hint,
                Some("report.txt".into()),
                Vec::new()
            )),
            (want, Some(OsString::from("report.txt")))
        );
    }

    // Remembered folders come after the caller's own hint and skip inaccessible entries.
    let remembered = vec![cp.join("gone"), ip.clone()];
    assert_eq!(
        run_async(accessible_folder(Some(cp.clone()), remembered.clone())),
        cp
    );
    assert_eq!(
        run_async(accessible_folder(
            Some(cp.join("missing")),
            remembered.clone()
        )),
        ip
    );
    assert_eq!(
        run_async(save_file_suggestion(
            Some(cp.join("missing/new.txt")),
            None,
            None,
            remembered.clone()
        )),
        (ip.clone(), None)
    );
    assert_eq!(
        run_async(save_file_suggestion(
            None,
            None,
            Some("notes.txt".into()),
            remembered
        )),
        (ip.clone(), Some(OsString::from("notes.txt")))
    );

    let raw = OsString::from_vec(vec![b'n', 0xff]);
    std::fs::write(cp.join(&raw), b"data").unwrap();
    for (name, exists) in [
        (raw, true),
        (OsString::from("packing list 格式(2).xls"), false),
        (OsString::from_vec(vec![b'm', 0xfe]), false),
    ] {
        let f = cp.join(&name);
        assert_eq!(
            run_async(save_file_suggestion(
                Some(f.clone()),
                Some(ip.clone()),
                Some("ign.txt".into()),
                vec![ip.clone()]
            )),
            (cp.clone(), Some(name))
        );
        assert_eq!(f.exists(), exists);
    }

    for bad in [
        cp.clone(),
        cp.join("missing/new.txt"),
        PathBuf::from("relative/missing.txt"),
    ] {
        assert_eq!(
            run_async(save_file_suggestion(
                Some(bad),
                Some(ip.clone()),
                Some("ign.txt".into()),
                Vec::new()
            )),
            (default_save_folder(), None)
        );
    }
}

#[test]
fn local_uris_filenames_destination_safety_and_open_selection() {
    let raw = PathBuf::from("/tmp").join(OsString::from_vec(vec![b'n', 0xff]));
    let uri = local_uri(&raw).unwrap();
    assert!(uri.starts_with("file://") && uri.to_ascii_uppercase().contains("%FF"));
    assert!(matches!(
        local_uri(Path::new("relative")),
        Err(PortalError::InvalidArgument(_))
    ));

    assert!(
        safe_filename(OsStr::new("report.png"))
            && safe_filename(&OsString::from_vec(vec![b'n', 0xff]))
    );
    for bad in ["", ".", "..", "a/b", "a\0b"] {
        assert!(!safe_filename(OsStr::new(bad)));
    }
    assert!(validate_save_filenames(&[OsString::from("report.txt")]).is_ok());
    for names in [
        Vec::new(),
        vec![OsString::from("../bad")],
        vec![OsString::from("f"); MAX_SAVE_FILES + 1],
        vec![OsString::from("x".repeat(MAX_FILENAME_BYTES + 1))],
    ] {
        assert!(validate_save_filenames(&names).is_err());
    }

    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("second"), b"x").unwrap();
    std::fs::create_dir(p.join("reserved")).unwrap();
    std::os::unix::fs::symlink(p.join("reserved"), p.join("linked")).unwrap();

    let checked = run_async(check_destinations(
        p,
        &[OsString::from("first"), OsString::from("second")],
    ))
    .unwrap();
    assert_eq!(
        (checked.paths, checked.existing),
        (
            vec![p.join("first"), p.join("second")],
            vec![p.join("second")]
        )
    );
    for name in ["reserved", "linked"] {
        assert!(
            run_async(check_destinations(p, &[OsString::from(name)]))
                .unwrap_err()
                .contains(name)
        );
    }
    assert!(
        run_async(check_destinations(
            Path::new("relative"),
            &[OsString::from("a")]
        ))
        .is_err()
    );

    let cur = Location::local("/tmp");
    let (file, folder) = (
        entry(Path::new("/tmp/file"), false),
        entry(Path::new("/tmp/folder"), true),
    );
    let remote = FileEntry {
        location: Location::uri("smb://s/share/f"),
        ..entry(Path::new("/tmp/r"), true)
    };
    let ok = |p: &str| Ok(vec![PathBuf::from(p)]);
    for (entries, dir, mult, want) in [
        (vec![file.clone()], false, false, ok("/tmp/file")),
        (
            vec![file.clone(), folder],
            false,
            true,
            Err("Choose files only"),
        ),
        (
            vec![file.clone(), file.clone()],
            false,
            false,
            Err("Choose one item"),
        ),
        (vec![], false, false, Err("Choose a file")),
        (vec![], true, false, ok("/tmp")),
        (vec![file], true, false, Err("Choose folders only")),
        (vec![remote], true, false, Err("Choose local items only")),
    ] {
        assert_eq!(open_selection(&entries, &cur, dir, mult), want);
    }
}

#[test]
fn request_tracker_bounds_and_idle_shutdown() {
    let t = Arc::new(RequestTracker::default());
    let first = t.begin("same".into()).unwrap();
    let stale = first.cancelled.clone();
    assert!(t.begin("same".into()).is_err());
    assert_eq!(
        (
            [t.cancel("same"), t.cancel("same")],
            first.cancelled.load(Ordering::SeqCst)
        ),
        ([true, false], true)
    );
    drop(first);

    let rep = t.begin("same".into()).unwrap();
    t.finish("same", &stale);
    assert!(
        t.begin("same".into()).is_err() && t.cancel("same") && rep.cancelled.load(Ordering::SeqCst)
    );
    drop(rep);

    let reqs: Vec<_> = (0..MAX_ACTIVE_REQUESTS)
        .map(|i| t.begin(format!("r{i}")).unwrap())
        .collect();
    assert!(matches!(
        t.begin("extra".into()),
        Err(PortalError::Failed(_))
    ));
    assert!(matches!(
        t.begin("x".repeat(MAX_STRING_BYTES + 1)),
        Err(PortalError::InvalidArgument(_))
    ));

    let age = || {
        t.state.lock().unwrap().last_activity =
            Instant::now() - IDLE_TIMEOUT - Duration::from_secs(1)
    };
    age();
    assert!(!t.begin_shutdown_if_idle(Instant::now()));
    drop(reqs);
    assert!(!t.begin_shutdown_if_idle(Instant::now()));
    age();
    let fresh = t.begin("fresh".into()).unwrap();
    assert!(!t.begin_shutdown_if_idle(Instant::now()));
    drop(fresh);
    age();
    assert!(t.begin_shutdown_if_idle(Instant::now()));
    assert!(matches!(
        t.begin("late".into()),
        Err(PortalError::Failed(_))
    ));
}

#[test]
fn untrusted_request_filters_choices_and_hyprland_geometry() {
    let long = "x".repeat(MAX_STRING_BYTES + 1);
    let glob = |p: &str| filter("F", vec![FilterRule::Pattern(p.to_owned())]);
    let crowded = |n: usize| PortalChoice {
        pairs: (0..n).map(|i| (format!("o{i}"), "O".into())).collect(),
        ..bool_choice("c")
    };
    let many_choices: Vec<_> = (0..=MAX_CHOICES)
        .map(|i| bool_choice(&format!("c{i}")))
        .collect();
    let spread =
        vec![crowded(MAX_CHOICE_OPTIONS); MAX_TOTAL_CHOICE_OPTIONS / MAX_CHOICE_OPTIONS + 1];
    let many_filters: Vec<_> = (0..256)
        .map(|i| {
            filter(
                &format!("F{i}"),
                vec![FilterRule::MimeType(format!("application/x-{i}"))],
            )
        })
        .collect();
    let bulky = filter(
        "B",
        (0..=FILTER_RULE_WARNING_THRESHOLD)
            .map(|i| FilterRule::MimeType(format!("application/x-{i}")))
            .collect(),
    );

    for (ok, want) in [
        (
            validate_common_request(&long, None, None, &[]).is_ok(),
            false,
        ),
        (
            validate_common_request("T", Some(&long), None, &[]).is_ok(),
            false,
        ),
        (
            validate_common_request("T\0", None, None, &[]).is_ok(),
            false,
        ),
        (
            validate_filename(&"x".repeat(MAX_FILENAME_BYTES + 1)).is_ok(),
            false,
        ),
        (validate_path(Some(Path::new(&long)), "p").is_ok(), false),
        (validate_choices(&many_choices).is_ok(), false),
        (
            validate_choices(&[crowded(MAX_CHOICE_OPTIONS + 1)]).is_ok(),
            false,
        ),
        (validate_choices(&spread).is_ok(), false),
        (
            validate_choices(&[crowded(MAX_CHOICE_OPTIONS)]).is_ok(),
            true,
        ),
        (validate_filters(&many_filters, None).is_ok(), true),
        (validate_filters(&[bulky], None).is_ok(), true),
        (validate_filters(&[glob("*a**.txt")], None).is_ok(), true),
        (validate_filters(&[glob("*a*a*a*z")], None).is_ok(), false),
        (
            validate_filters(&[glob(&"a".repeat(MAX_GLOB_BYTES + 1))], None).is_ok(),
            false,
        ),
        (validate_filters(&[], Some(&glob("*a*b*c"))).is_ok(), false),
    ] {
        assert_eq!(ok, want);
    }

    let rt = Path::new("/run/user/1000");
    assert_eq!(
        window_geometry::socket_path(rt, "abc_12-x"),
        Some(rt.join("hypr/abc_12-x/.socket.sock"))
    );
    for (dir, sig) in [
        ("/run/user/1000", "../bad"),
        ("/run/user/1000", ""),
        ("run/user/1000", "abc"),
    ] {
        assert_eq!(window_geometry::socket_path(Path::new(dir), sig), None);
    }

    for (raw, app, want) in [
        (&br#"[{"class":"zen","initialClass":"zen","mapped":true,"hidden":false,"size":[960,1000]}]"#[..], "ZEN", Some((960, 1000))),
        (br#"[{"class":"other","initialClass":"Zen","mapped":true,"hidden":false,"size":[800,600]}]"#, "zen", Some((800, 600))),
        (br#"[{"class":"zen","initialClass":"zen","mapped":true,"hidden":false,"size":[960,1000]},{"class":"zen","initialClass":"zen","mapped":true,"hidden":false,"size":[800,600]}]"#, "zen", None),
        (br#"[{"class":"zen","initialClass":"zen","mapped":true,"hidden":true,"size":[960,1000]}]"#, "zen", None),
        (br#"[{"class":"zen","initialClass":"zen","mapped":true,"hidden":false,"size":[0,1000]}]"#, "zen", None),
        (br#"{"class":"zen"}"#, "zen", None),
    ] {
        assert_eq!(window_geometry::application_window_size(raw, app), want);
    }

    for (raw, want) in [
        (&br#"[{"width":1920,"height":1080,"scale":1.0,"transform":0,"focused":false,"disabled":false,"reserved":[0,0,0,0]},{"width":3840,"height":2160,"scale":1.5,"transform":0,"focused":true,"disabled":false,"reserved":[0,40,0,0]}]"#[..], Some((2560, 1400))),
        (br#"[{"width":2560,"height":1440,"scale":2.0,"transform":1,"focused":true,"reserved":[10,20,10,0]}]"#, Some((700, 1260))),
        (br#"[{"width":1920,"height":1080,"scale":1.0,"focused":true,"disabled":true}]"#, None),
        (br#"[{"width":1920,"height":1080,"scale":1.0,"focused":true},{"width":2560,"height":1440,"scale":1.0,"focused":true}]"#, None),
        (br#"[{"width":1920,"height":1080,"scale":0.0,"focused":true}]"#, None),
        (br#"[{"width":800,"height":600,"scale":1.0,"focused":true,"reserved":[400,0,400,0]}]"#, None),
        (br#"{"width":800}"#, None),
    ] {
        assert_eq!(window_geometry::focused_monitor_size(raw), want);
    }
}
