// SPDX-License-Identifier: MIT

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
};

use super::{
    LinkPolicy, MAX_LINK_HOPS, atomic_write, atomic_write_config, atomic_write_with,
    is_path_read_only, resolve_override_path,
};

#[test]
fn atomic_write_handles_failures_modes_and_strict_rejections() -> io::Result<()> {
    for (policy, linked) in [
        (LinkPolicy::Reject, false),
        (LinkPolicy::FollowUserOwned, true),
    ] {
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join("s.toml");
        let target = if linked {
            fs::create_dir(dir.path().join("dot"))?;
            let t = dir.path().join("dot/s.toml");
            symlink(&t, &dest)?;
            t
        } else {
            dest.clone()
        };
        fs::write(&target, b"ok")?;
        let res = atomic_write_with(&dest, policy, |f| {
            f.write_all(b"part")?;
            Err(io::Error::other("fail"))
        });
        assert!(res.is_err() && fs::read(&target)? == b"ok");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1 + usize::from(linked));
    }

    let dir = tempfile::tempdir()?;
    let long = dir.path().join(format!("{}.toml", "a".repeat(240)));
    atomic_write(&long, b"v1")?;
    assert_eq!(fs::metadata(&long)?.mode() & 0o777, 0o600);
    fs::set_permissions(&long, fs::Permissions::from_mode(0o644))?;
    atomic_write(&long, b"v2")?;
    assert_eq!(fs::metadata(&long)?.mode() & 0o777, 0o600);

    let (tgt, lnk, sub) = (
        dir.path().join("t"),
        dir.path().join("l"),
        dir.path().join("d"),
    );
    fs::write(&tgt, b"v")?;
    symlink(&tgt, &lnk)?;
    fs::create_dir(&sub)?;
    assert!(atomic_write(&lnk, b"x").is_err() && fs::read(&tgt)? == b"v");
    assert!(atomic_write(&sub, b"x").is_err() && sub.is_dir());
    Ok(())
}

#[test]
fn config_write_follows_chained_links_preserves_mode_and_rejects_unsafe_links() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    for n in ["a", "b", "c"] {
        fs::create_dir(dir.path().join(n))?;
    }
    let (tgt, hop, lnk) = (
        dir.path().join("c/real.toml"),
        dir.path().join("b/hop"),
        dir.path().join("a/s.toml"),
    );
    fs::write(&tgt, b"v")?;
    fs::set_permissions(&tgt, fs::Permissions::from_mode(0o644))?;
    symlink("../c/real.toml", &hop)?;
    symlink("../b/hop", &lnk)?;
    atomic_write_config(&lnk, b"new")?;
    assert_eq!(
        (fs::read(&tgt)?, fs::metadata(&tgt)?.mode() & 0o777),
        (b"new".to_vec(), 0o644)
    );
    assert_eq!(
        (fs::read_link(&lnk)?, fs::read_link(&hop)?),
        (PathBuf::from("../b/hop"), PathBuf::from("../c/real.toml"))
    );
    let fresh = dir.path().join("fresh.toml");
    atomic_write_config(&fresh, b"new")?;
    assert_eq!(fs::metadata(&fresh)?.mode() & 0o777, 0o600);

    for (kind, target, exp_kind, msg) in [
        ("dangling", "missing.toml", io::ErrorKind::NotFound, None),
        (
            "dir",
            "folder",
            io::ErrorKind::InvalidInput,
            Some("non-regular"),
        ),
        (
            "loop",
            "other",
            io::ErrorKind::InvalidInput,
            Some("too many levels"),
        ),
    ] {
        let d = tempfile::tempdir()?;
        let l = d.path().join("s.toml");
        if kind == "dir" {
            fs::create_dir(d.path().join("folder"))?;
        }
        if kind == "loop" {
            symlink("s.toml", d.path().join("other"))?;
        }
        symlink(target, &l)?;
        let err = atomic_write_config(&l, b"x").expect_err("err");
        assert_eq!(err.kind(), exp_kind);
        if let Some(m) = msg {
            assert!(err.to_string().contains(m));
        }
        let err_msg = format!(
            "The symlink “{}” points to a missing target “{}”",
            l.display(),
            d.path().join("missing.toml").display()
        );
        if kind == "dangling" {
            assert_eq!(crate::error_text::io_error_message(&err), err_msg);
        }
    }

    for (hops, ok) in [(MAX_LINK_HOPS, true), (MAX_LINK_HOPS + 1, false)] {
        let d = tempfile::tempdir()?;
        let t = d.path().join("real.toml");
        fs::write(&t, b"v")?;
        for h in (0..hops).rev() {
            let next = if h + 1 == hops {
                "real.toml".into()
            } else {
                format!("l-{}", h + 1)
            };
            symlink(next, d.path().join(format!("l-{h}")))?;
        }
        assert_eq!(
            atomic_write_config(&d.path().join("l-0"), b"new").is_ok(),
            ok
        );
        assert_eq!(fs::read(&t)?, if ok { b"new".as_slice() } else { b"v" });
    }

    if !rustix::process::geteuid().is_root() {
        for (target, kind) in [("/proc/version", "file"), ("/proc/self", "symlink")] {
            let d = tempfile::tempdir()?;
            let l = d.path().join("s.toml");
            symlink(target, &l)?;
            let err = atomic_write_config(&l, b"x").expect_err("err");
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
            assert!(
                err.to_string()
                    .contains(&format!("{kind} {target} owned by another user"))
            );
        }
        let d = tempfile::tempdir()?;
        let ro = d.path().join("ro");
        fs::create_dir(&ro)?;
        let (t, l) = (ro.join("s.toml"), d.path().join("s.toml"));
        fs::write(&t, b"v")?;
        symlink(&t, &l)?;
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555))?;
        let res = atomic_write_config(&l, b"x");
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755))?;
        let err = res.expect_err("err");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            err.to_string()
                .starts_with(&format!("symlink target {}: ", t.display()))
        );
    }
    Ok(())
}

#[test]
fn path_override_resolution_and_read_only_detection() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let rel = resolve_override_path(PathBuf::from("settings.toml"));
    assert!(rel.is_absolute() && rel.ends_with("settings.toml"));
    let abs = dir.path().join("settings.toml");
    assert_eq!(resolve_override_path(abs.clone()), abs);

    fs::write(&abs, b"browser_mode = \"columns\"\n")?;
    assert!(!is_path_read_only(&abs));

    fs::set_permissions(&abs, fs::Permissions::from_mode(0o444))?;
    assert!(is_path_read_only(&abs));
    fs::set_permissions(&abs, fs::Permissions::from_mode(0o644))?;

    let ro_dir = dir.path().join("ro-store");
    fs::create_dir(&ro_dir)?;
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555))?;
    let missing_inside_ro = ro_dir.join("missing.toml");
    let ro_missing = is_path_read_only(&missing_inside_ro);
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755))?;
    assert!(ro_missing);
    Ok(())
}
