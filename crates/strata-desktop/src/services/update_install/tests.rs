// SPDX-License-Identifier: MIT

use std::{
    fs,
    io::{Read as _, Write as _},
    net::TcpListener,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::{
    super::Provider, APPLICATION_ICON, DESKTOP_ENTRY, InstallCancel, InstallRequest, InstallStop,
    UpdateMethod, aur_repository_version_from_response, desktop_entry_with_exec,
    desktop_entry_with_existing, download_to_file_bounded, is_old_instance,
    package_repository_version_for, parse_package_version, refresh_desktop_metadata,
    repository_database_version, restore_rollback, retire_old_instances, stage_rollback,
    update_method_for, verified_download_url, verify_staged_binary,
};

const PACKAGED_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Strata\nExec=strata %U\nIcon=io.github.lgse.Strata\nMimeType=inode/directory;application/zip;\n";

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).expect("ok");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("ok");
}

fn serve_http(headers: &str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("ok");
    let port = listener.local_addr().expect("ok").port();
    let headers = headers.to_owned();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let (mut head, mut buf) = (Vec::new(), [0_u8; 1024]);
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => head.extend_from_slice(&buf[..n]),
            }
        }
        if stream.write_all(headers.as_bytes()).is_ok() {
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}/strata.tar.gz")
}

#[test]
fn desktop_entry_refresh_preserves_user_mime_types_and_adds_release_types() {
    let template = "[Desktop Entry]\nExec=strata %U\nMimeType=inode/directory;application/zip;application/x-tar;\n";
    let existing = "[Desktop Entry]\nExec=/old/strata %U\nMimeType=inode/directory;application/x-custom;application/zip;text/x-note;text/x-note;\n";
    let updated = desktop_entry_with_existing(template, existing, Path::new("/new/strata"));
    assert!(updated.contains("Exec=/new/strata %U\n"));
    assert!(updated.contains(
        "MimeType=inode/directory;application/x-custom;application/zip;text/x-note;application/x-tar;\n"
    ));
    assert_eq!(
        desktop_entry_with_existing(
            "[Desktop Entry]\nExec=strata %U\n",
            existing,
            Path::new("/new/strata")
        ),
        desktop_entry_with_exec(
            "[Desktop Entry]\nExec=strata %U\n",
            Path::new("/new/strata")
        )
    );
}

#[test]
fn old_instance_retirement_versions_and_methods() {
    let root = tempfile::tempdir().expect("ok");
    let (bin, other) = (root.path().join("old"), root.path().join("other"));
    fs::write(&bin, b"old").expect("ok");
    fs::write(&other, b"other").expect("ok");
    let old = fs::metadata(&bin).expect("ok");
    let proc_entry = root.path().join("12345");
    fs::create_dir(&proc_entry).expect("ok");
    symlink(&bin, proc_entry.join("exe")).expect("ok");
    for (args, want) in [
        (b"strata\0".as_slice(), true),
        (b"strata\0--portal\0", true),
        (b"strata\0--browser-worker\0", false),
        (b"strata\0--preview-helper\0", false),
    ] {
        fs::write(proc_entry.join("cmdline"), args).expect("ok");
        assert_eq!(is_old_instance(&proc_entry, &bin, &old), want);
    }
    fs::write(proc_entry.join("cmdline"), b"strata\0--portal\0").expect("ok");
    fs::remove_file(proc_entry.join("exe")).expect("ok");
    symlink(&other, proc_entry.join("exe")).expect("ok");
    assert!(!is_old_instance(&proc_entry, &bin, &old));
    fs::remove_file(proc_entry.join("exe")).expect("ok");
    let deleted = root.path().join("old (deleted)");
    fs::write(&deleted, b"older").expect("ok");
    symlink(&deleted, proc_entry.join("exe")).expect("ok");
    assert!(is_old_instance(&proc_entry, &bin, &old));

    let sleep = crate::trusted_command::resolve("sleep").expect("ok");
    let proc_dir = tempfile::tempdir().expect("ok");
    let mut child = std::process::Command::new(&sleep)
        .arg("30")
        .spawn()
        .expect("ok");
    let pid = child.id().to_string();
    symlink(format!("/proc/{pid}"), proc_dir.path().join(&pid)).expect("ok");
    let meta = fs::metadata(&sleep).expect("ok");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !is_old_instance(&proc_dir.path().join(&pid), &sleep, &meta) && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    retire_old_instances(proc_dir.path(), &sleep, &meta);
    let status = child.try_wait().expect("ok");
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert!(status.is_some());

    for (raw, want) in [
        ("0.8.1-1", Some("0.8.1")),
        ("2:0.9.0-rc.1-3.1", Some("0.9.0-rc.1")),
        ("0.8.1", None),
        ("bad-1", None),
    ] {
        assert_eq!(
            parse_package_version(raw).map(|v| v.to_string()).as_deref(),
            want
        );
    }
    let aur = r#"{"resultcount":2,"results":[{"Name":"other","Version":"9.0.0-1"},{"Name":"strata-rc-bin","Version":"2:0.10.0rc.2-1"}]}"#;
    assert_eq!(
        aur_repository_version_from_response(aur, "strata-rc-bin")
            .expect("ok")
            .to_string(),
        "0.10.0-rc.2"
    );
    assert!(aur_repository_version_from_response(aur, "strata-bin").is_err());

    let probe = root.path().join("pacman-sync");
    write_exec(
        &probe,
        "#!/bin/sh\nprintf '%s\\n' 'dep 9.8.7-1' 'strata 0.8.1-1'\n",
    );
    assert_eq!(
        package_repository_version_for(&probe, "strata")
            .expect("ok")
            .to_string(),
        "0.8.1"
    );

    let desc = b"%NAME%\nstrata\n\n%VERSION%\n0.8.1-2\n";
    let mut tar_buf = Vec::new();
    {
        let mut b = tar::Builder::new(&mut tar_buf);
        let mut h = tar::Header::new_gnu();
        h.set_size(desc.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "strata-0.8.1-2/desc", &desc[..])
            .expect("ok");
        b.finish().expect("ok");
    }
    let db = zstd::stream::encode_all(&tar_buf[..], 0).expect("ok");
    assert_eq!(
        repository_database_version(&db, "strata")
            .expect("ok")
            .to_string(),
        "0.8.1"
    );

    let (own, unown) = (root.path().join("own"), root.path().join("unown"));
    write_exec(&own, "#!/bin/sh\nexit 0\n");
    write_exec(&unown, "#!/bin/sh\nexit 1\n");
    let (omarchy, arch) = (root.path().join("omarchy"), root.path().join("arch"));
    fs::write(&omarchy, "ID=omarchy\nID_LIKE=arch\n").expect("ok");
    fs::write(&arch, "ID=arch\n").expect("ok");
    assert_eq!(
        update_method_for(Path::new("/usr/bin/strata"), &own, &omarchy),
        UpdateMethod::Omarchy
    );
    assert_eq!(
        update_method_for(Path::new("/usr/bin/strata"), root.path(), &omarchy),
        UpdateMethod::Omarchy
    );
    assert_eq!(
        update_method_for(Path::new("/usr/bin/strata"), &own, &arch),
        UpdateMethod::Pacman
    );
    assert_eq!(
        update_method_for(
            Path::new("/home/u/.local/bin/strata"),
            &unown,
            &root.path().join("no")
        ),
        UpdateMethod::InPlace
    );
}

// Only an AUR package is ever looked up in the AUR.
#[test]
fn a_marker_provider_picks_the_update_method() {
    for (provider, method) in [
        (Provider::Aur, UpdateMethod::Aur),
        (Provider::Nix, UpdateMethod::Notify),
        (Provider::Other, UpdateMethod::Notify),
    ] {
        assert_eq!(UpdateMethod::for_provider(provider), method);
    }
}

#[test]
fn desktop_entry_launch_metadata_url_validation_rollback_and_bounds() {
    for (path, enc) in [
        ("/opt/my apps/strata", "\"/opt/my apps/strata\""),
        ("/opt/%U%f%%/strata", "/opt/%%U%%f%%%%/strata"),
        (
            "/opt/it's \"q\" `$HOME\\strata",
            r#""/opt/it's \\"q\\" \\`\\$HOME\\\\strata""#,
        ),
        ("/opt/a\nb\tc\rd/strata", r#""/opt/a\nb\tc\rd/strata""#),
    ] {
        assert!(
            desktop_entry_with_exec(PACKAGED_ENTRY, Path::new(path))
                .contains(&format!("Exec={enc} %U\n"))
        );
    }

    use gio::prelude::AppInfoExt;
    let dir = tempfile::tempdir().expect("ok");
    let exe = dir.path().join("strata ' \" `$\\");
    write_exec(
        &exe,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"${0%/*}/arguments\"\n",
    );
    let kf = glib::KeyFile::new();
    kf.load_from_data(
        &desktop_entry_with_exec(PACKAGED_ENTRY, &exe),
        glib::KeyFileFlags::NONE,
    )
    .expect("ok");
    let uris = ["https://example.org/one%20two", "https://example.org/%25U"];
    gio_unix::DesktopAppInfo::from_keyfile(&kf)
        .expect("ok")
        .launch_uris(&uris, None::<&gio::AppLaunchContext>)
        .expect("ok");
    let want = format!("{}\n", uris.join("\n"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::read_to_string(dir.path().join("arguments"))
        .ok()
        .as_deref()
        != Some(&want)
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }

    let pkg = dir.path().join("pkg");
    fs::create_dir_all(&pkg).expect("ok");
    fs::write(pkg.join(DESKTOP_ENTRY), PACKAGED_ENTRY).expect("ok");
    fs::write(pkg.join(APPLICATION_ICON), b"<svg/>").expect("ok");
    let (data, bin) = (dir.path().join("share"), dir.path().join("bin/strata"));
    let (apps, icon) = (
        data.join("applications"),
        data.join("icons/hicolor/scalable/apps")
            .join(APPLICATION_ICON),
    );
    refresh_desktop_metadata(&pkg, &bin, &data);
    assert!(!apps.join(DESKTOP_ENTRY).exists() && !icon.exists());
    fs::create_dir_all(&apps).expect("ok");
    fs::write(
        apps.join(DESKTOP_ENTRY),
        "[Desktop Entry]\nExec=strata %U\nMimeType=application/x-custom;application/zip;\n",
    )
    .expect("ok");
    refresh_desktop_metadata(&pkg, &bin, &data);
    let updated = fs::read_to_string(apps.join(DESKTOP_ENTRY)).expect("ok");
    assert!(
        updated.contains("Icon=io.github.lgse.Strata\n")
            && updated.contains("MimeType=application/x-custom;application/zip;inode/directory;\n")
            && fs::read(&icon).expect("ok") == b"<svg/>"
    );

    let tag = "v0.11.2";
    let asset = super::super::update_check::archive_name("0.11.2");
    let url =
        |t: &str, a: &str| format!("https://github.com/lgse/strata/releases/download/{t}/{a}");
    let req = |t: &str, a: &str, u: String| InstallRequest {
        tag: t.into(),
        asset_name: a.into(),
        advertised_url: u,
    };
    let expected = url(tag, &asset);
    assert_eq!(
        verified_download_url(&req(tag, &asset, expected.clone())).expect("ok"),
        expected
    );
    for bad in [
        req(
            tag,
            &asset,
            expected.replace("github.com", "example.invalid"),
        ),
        req(
            tag,
            &asset,
            expected.replace("lgse/strata", "attacker/strata"),
        ),
        req(tag, &asset, expected.replace("https://", "http://")),
        req(tag, &asset, url("v0.11.1", &asset)),
        req(tag, &asset, url(tag, "unexpected.debug")),
        req(
            tag,
            &asset,
            expected.replace("https://", "https://user:token@"),
        ),
        req(
            "v0.11.2/../../../a/s/releases/download/v1",
            &asset,
            url("v0.11.2/../../../a/s/releases/download/v1", &asset),
        ),
        req(tag, "../../../a.tar.gz", url(tag, "../../../a.tar.gz")),
    ] {
        assert!(
            verified_download_url(&bad).is_err(),
            "{}",
            bad.advertised_url
        );
    }

    let installed = dir.path().join("strata");
    fs::write(&installed, b"prev").expect("ok");
    let rb = stage_rollback(&installed, dir.path()).expect("ok");
    fs::write(&installed, b"broken").expect("ok");
    restore_rollback(&rb, &installed).expect("ok");
    assert!(fs::read(&installed).expect("ok") == b"prev" && !rb.exists());
    let staged = dir.path().join("staged");
    write_exec(&staged, "#!/bin/sh\nexit 1\n");
    assert!(verify_staged_binary(&staged).is_err());
    write_exec(&staged, "#!/bin/sh\nexit 0\n");
    assert!(verify_staged_binary(&staged).is_ok());

    let hdr = |len: usize| {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
    };
    let dl = |u: &str, name: &str, lim: u64, c: &InstallCancel| {
        let (tx, _rx) = mpsc::channel();
        download_to_file_bounded(u, &dir.path().join(name), lim, c, &tx)
    };
    let u404 = serve_http(
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        vec![],
    );
    assert!(
        matches!(super::fetch_update_metadata(&u404, 8192, &InstallCancel::new()), Err(InstallStop::Failed(m)) if m.contains("no signed update manifest"))
    );
    let body = b"{ \"schema\": 1 }\n".to_vec();
    assert_eq!(
        super::fetch_update_metadata(
            &serve_http(&hdr(body.len()), body.clone()),
            body.len() as u64,
            &InstallCancel::new()
        )
        .expect("ok"),
        body
    );

    assert!(
        dl(
            &serve_http(&hdr(2048), vec![b'x'; 2048]),
            "ok.tar.gz",
            4096,
            &InstallCancel::new()
        )
        .is_ok()
    );
    assert!(
        matches!(dl(&serve_http(&hdr(65536), vec![]), "hdr.tar.gz", 4096, &InstallCancel::new()), Err(InstallStop::Failed(m)) if m.contains("larger than expected"))
    );
    assert!(!dir.path().join("hdr.tar.gz").exists());
    assert!(
        matches!(dl(&serve_http("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n", vec![b'x'; 65536]), "stream.tar.gz", 4096, &InstallCancel::new()), Err(InstallStop::Failed(m)) if m.contains("larger than expected"))
    );
    let precancel = InstallCancel::new();
    precancel.cancel();
    assert!(matches!(
        dl(
            &serve_http(&hdr(1024), vec![b'x'; 1024]),
            "can.tar.gz",
            4096,
            &precancel
        ),
        Err(InstallStop::Cancelled)
    ));
}
