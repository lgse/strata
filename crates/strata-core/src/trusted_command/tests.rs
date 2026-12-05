// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use super::{
    PER_USER_PROFILES_ROOT, SEARCH_ROOTS, TRUST_ROOTS, command, effective_username,
    per_user_profile_bin, resolve, resolve_in, resolve_matching, resolve_owned_in, search_roots,
    username_for_uid,
};

fn helper(dir: &Path, name: &str) {
    fs::create_dir_all(dir).expect("ok");
    fs::write(dir.join(name), b"").expect("ok");
}

#[test]
fn trusted_command_resolution_enforces_allowlist_trust_roots_ownership_and_unprivileged() {
    let root = tempfile::tempdir().expect("ok");
    let (trusted, outside, profile) = (
        root.path().join("trusted"),
        root.path().join("outside"),
        root.path().join("sw/bin"),
    );
    let store_root = root.path().join("nix/store");
    let store = store_root.join("hash-bwrap/bin");
    helper(&trusted, "tar");
    helper(&outside, "bwrap");
    helper(&store, "bwrap");
    fs::create_dir_all(&profile).expect("ok");
    symlink(outside.join("bwrap"), trusted.join("bwrap")).expect("ok");
    symlink(store.join("bwrap"), profile.join("bwrap")).expect("ok");

    assert_eq!(
        resolve_in("tar", &[trusted.as_path()], &[trusted.as_path()]).expect("ok"),
        trusted.join("tar")
    );
    for bad in ["", "..", "usr/bin/bwrap", "missing", "bwrap"] {
        assert!(resolve_in(bad, &[trusted.as_path()], &[trusted.as_path()]).is_err());
    }
    let nix = resolve_in("bwrap", &[profile.as_path()], &[store_root.as_path()]).expect("ok");
    assert!(nix == profile.join("bwrap") && nix != store.join("bwrap").canonicalize().expect("ok"));

    if let Ok(path) = resolve("sh") {
        let can = path.canonicalize().expect("ok");
        assert!(path.is_absolute() && SEARCH_ROOTS.iter().any(|r| path.starts_with(r)));
        assert!(
            TRUST_ROOTS
                .iter()
                .any(|r| can.starts_with(Path::new(r).canonicalize().unwrap_or_else(|_| r.into())))
        );
        assert_eq!(command("sh").expect("ok").get_program(), path.as_os_str());
    }
    assert!(command("strata-missing-trusted-helper").is_err());

    symlink(outside.join("bwrap"), store.join("evil")).expect("ok");
    let cfg = format!(
        "{}::rel/bin:{}:{}",
        outside.display(),
        store.display(),
        store_root.join("absent").display()
    );
    let searched = search_roots(
        &[profile.to_str().expect("ok")],
        &cfg,
        None,
        &[store_root.as_path()],
    );
    assert_eq!(searched, [profile.clone(), store.clone()]);
    assert!(search_roots(&[], "", None, &[store_root.as_path()]).is_empty());
    let dirs: Vec<&Path> = searched.iter().map(PathBuf::as_path).collect();
    assert_eq!(
        resolve_in("bwrap", &dirs, &[store_root.as_path()]).expect("ok"),
        profile.join("bwrap")
    );
    assert!(resolve_in("evil", &dirs, &[store_root.as_path()]).is_err());

    let (bin, pkg) = (root.path().join("usr/bin"), root.path().join("opt/app"));
    helper(&pkg, "app_bin");
    fs::create_dir_all(&bin).expect("ok");
    for p in [
        root.path().join("usr"),
        bin.clone(),
        root.path().join("opt"),
        pkg.clone(),
        pkg.join("app_bin"),
    ] {
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("ok");
    }
    symlink("../../opt/app/app_bin", bin.join("app")).expect("ok");
    let uid = fs::metadata(root.path()).expect("ok").uid();
    let owned = |m: &fs::Metadata| m.uid() == uid;
    assert_eq!(
        resolve_owned_in("app", &[bin.as_path()], root.path(), owned),
        Some(pkg.join("app_bin").canonicalize().expect("ok"))
    );
    assert!(resolve_owned_in("app", &[bin.as_path()], root.path(), |_| false).is_none());
    assert!(resolve_owned_in("../opt/app/app_bin", &[bin.as_path()], root.path(), owned).is_none());
    assert!(resolve_owned_in("app", &[bin.as_path()], &bin, owned).is_none());
    fs::set_permissions(&pkg, fs::Permissions::from_mode(0o775)).expect("ok");
    assert!(resolve_owned_in("app", &[bin.as_path()], root.path(), owned).is_none());
    fs::set_permissions(&pkg, fs::Permissions::from_mode(0o755)).expect("ok");
    fs::set_permissions(pkg.join("app_bin"), fs::Permissions::from_mode(0o757)).expect("ok");
    assert!(resolve_owned_in("app", &[bin.as_path()], root.path(), owned).is_none());

    let (wrap, ok_dir) = (root.path().join("wrap"), root.path().join("ok"));
    helper(&wrap, "bwrap");
    helper(&ok_dir, "bwrap");
    let sd = [wrap.as_path(), ok_dir.as_path()];
    for mode in [0o4755, 0o2755] {
        fs::set_permissions(wrap.join("bwrap"), fs::Permissions::from_mode(mode)).expect("ok");
        assert_eq!(
            resolve_in("bwrap", &sd, &sd).expect("ok"),
            wrap.join("bwrap")
        );
        assert_eq!(
            resolve_matching("bwrap", &sd, &sd, true).expect("ok"),
            ok_dir.join("bwrap")
        );
        assert!(resolve_matching("bwrap", &[wrap.as_path()], &sd, true).is_err());
    }
    fs::remove_file(ok_dir.join("bwrap")).expect("ok");
    symlink(outside.join("bwrap"), ok_dir.join("bwrap")).expect("ok");
    assert!(resolve_matching("bwrap", &sd, &sd, true).is_err());
}

#[test]
fn per_user_profile_lookup_uses_effective_uid_precedence_and_trust_checks() {
    let root = tempfile::tempdir().expect("ok");
    let profiles = root.path().join("etc/profiles/per-user");
    let store_root = root.path().join("nix/store");
    let store_bwrap = store_root.join("hash-bwrap/bin");
    let store_cfg = store_root.join("hash-cfg/bin");
    let fixed_dir = root.path().join("sw/bin");
    let outside = root.path().join("outside");

    helper(&store_bwrap, "bwrap");
    helper(&store_bwrap, "prlimit");
    helper(&store_cfg, "configured_helper");
    helper(&store_bwrap, "configured_helper");
    helper(&outside, "evil");

    let user_bin = per_user_profile_bin(&profiles, Some("alice")).expect("valid user");
    assert_eq!(user_bin, profiles.join("alice/bin"));
    for bad in [
        None,
        Some(""),
        Some("."),
        Some(".."),
        Some("../root"),
        Some("a/b"),
    ] {
        assert_eq!(per_user_profile_bin(&profiles, bad), None, "{bad:?}");
    }
    assert_eq!(
        per_user_profile_bin(Path::new(PER_USER_PROFILES_ROOT), Some("alice")),
        Some(PathBuf::from("/etc/profiles/per-user/alice/bin"))
    );
    assert_eq!(username_for_uid(0).as_deref(), Some("root"));
    if let Some(name) = effective_username() {
        assert!(per_user_profile_bin(Path::new(PER_USER_PROFILES_ROOT), Some(&name)).is_some());
    }

    fs::create_dir_all(&user_bin).expect("ok");
    fs::create_dir_all(&fixed_dir).expect("ok");
    symlink(store_bwrap.join("bwrap"), user_bin.join("bwrap")).expect("ok");
    symlink(store_bwrap.join("prlimit"), user_bin.join("prlimit")).expect("ok");
    symlink(
        store_bwrap.join("configured_helper"),
        user_bin.join("configured_helper"),
    )
    .expect("ok");
    symlink(outside.join("evil"), user_bin.join("evil")).expect("ok");

    // Per-user profile resolves eligible store symlinks after fixed and configured roots.
    let searched = search_roots(
        &[fixed_dir.to_str().expect("ok")],
        store_cfg.to_str().expect("ok"),
        Some(&user_bin),
        &[store_root.as_path()],
    );
    assert_eq!(
        searched,
        [fixed_dir.clone(), store_cfg.clone(), user_bin.clone()]
    );
    let dirs: Vec<&Path> = searched.iter().map(PathBuf::as_path).collect();
    assert_eq!(
        resolve_matching("bwrap", &dirs, &[store_root.as_path()], true).expect("ok"),
        user_bin.join("bwrap")
    );
    assert_eq!(
        resolve_in("prlimit", &dirs, &[store_root.as_path()]).expect("ok"),
        user_bin.join("prlimit")
    );
    // Configured search directories keep precedence over per-user profiles.
    assert_eq!(
        resolve_in("configured_helper", &dirs, &[store_root.as_path()]).expect("ok"),
        store_cfg.join("configured_helper")
    );
    // Profile helpers resolving outside trusted roots are rejected.
    assert!(resolve_in("evil", &dirs, &[store_root.as_path()]).is_err());
    assert!(resolve_matching("evil", &dirs, &[store_root.as_path()], true).is_err());

    // Setuid helpers linked through the per-user profile remain rejected for unprivileged lookup.
    fs::set_permissions(
        store_bwrap.join("bwrap"),
        fs::Permissions::from_mode(0o4755),
    )
    .expect("ok");
    assert!(resolve_matching("bwrap", &dirs, &[store_root.as_path()], true).is_err());
    assert_eq!(
        resolve_in("bwrap", &dirs, &[store_root.as_path()]).expect("ok"),
        user_bin.join("bwrap")
    );
}
