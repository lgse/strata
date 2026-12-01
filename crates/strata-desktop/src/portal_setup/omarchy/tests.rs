// SPDX-License-Identifier: MIT

use super::*;

fn installed(major: u8) -> String {
    let installer = include_str!("../../../../../install.sh");
    let prefix = if major == 4 { "--" } else { "#" };
    let (start, end) = (
        format!("{prefix} strata-installer: file-manager start"),
        format!("{prefix} strata-installer: file-manager end"),
    );
    let from = installer.find(&start).expect("ok");
    let to = installer[from..].find(&end).expect("ok") + from + end.len();
    let block = installer[from..to]
        .replace("$BIN_PATH", "/home/test/.local/bin/strata")
        .replace("\\$", "$");
    format!("unrelated-before\n{block}\nunrelated-after\n")
}

#[test]
fn install_restore_validation_version_selection_and_rollback() {
    let exe = Path::new("/home/test/strata/target/debug/strata");
    for major in [3, 4] {
        let block = installed(major);
        assert!(shortcuts_configured_in(&block, major) && !shortcuts_configured_in("", major));
        let restored = restored_bindings(&block, major).expect("ok").expect("ok");
        assert!(
            !shortcuts_configured_in(&restored, major)
                && restored.starts_with("unrelated-before\n")
                && restored.ends_with("\nunrelated-after\n")
                && restored.matches("nautilus --new-window").count() == 2
                && restored.contains("$(omarchy-cmd-terminal-cwd)")
        );
        assert_eq!(restored_bindings(&restored, major).expect("ok"), None);

        let custom = block.replace("File manager (cwd)", "Custom shortcut");
        assert!(
            !shortcuts_configured_in(&custom, major)
                && restored_bindings(&custom, major).is_err()
                && installed_bindings(&custom, major, exe).is_err()
        );
        assert!(restored_bindings(&format!("{block}{block}"), major).is_err());

        for orig in [String::new(), "unrelated\n".into(), block, restored] {
            let cfg = installed_bindings(&orig, major, exe).expect("ok");
            assert!(
                shortcuts_configured_in(&cfg, major)
                    && cfg.matches(exe.to_str().expect("ok")).count() == 2
            );
            assert_eq!(installed_bindings(&cfg, major, exe).expect("ok"), cfg);
            assert!(!shortcuts_configured_in(
                &restored_bindings(&cfg, major).expect("ok").expect("ok"),
                major
            ));
        }
        for bad in [
            "/home/test/my strata",
            "/home/test/$strata",
            "/home/test/strata;touch",
            "/home/test/strata\ncmd",
        ] {
            assert!(installed_bindings("", major, Path::new(bad)).is_err());
        }
    }
    for (v, want) in [
        ("3.1.0", Some(3)),
        ("4.0.0", Some(4)),
        ("Omarchy v4.0.0\n", Some(4)),
        ("5.0", None),
        ("", None),
        ("13.0", None),
    ] {
        assert_eq!(major_version(v), want);
    }

    // Rollback with backup on regular file & symlink preservation.
    let dir = tempfile::tempdir().expect("ok");
    let orig = installed(4);
    let updated = restored_bindings(&orig, 4).expect("ok").expect("ok");
    let path = dir.path().join("bindings.lua");
    fs::write(&path, &orig).expect("ok");
    assert!(replace_bindings(&path, &orig, &updated, || Err("reload failure".into())).is_err());
    assert_eq!(fs::read_to_string(&path).expect("ok"), orig);
    let backups: Vec<_> = fs::read_dir(dir.path())
        .expect("ok")
        .map(|e| e.expect("ok").path())
        .filter(|p| {
            p.file_name()
                .expect("ok")
                .to_string_lossy()
                .starts_with("strata-keybind-backup-")
        })
        .collect();
    assert!(backups.len() == 1 && fs::read_to_string(&backups[0]).expect("ok") == orig);
    replace_bindings(&path, &orig, &updated, || Ok(())).expect("ok");
    assert_eq!(fs::read_to_string(&path).expect("ok"), updated);

    let (dot, hypr) = (dir.path().join("dotfiles"), dir.path().join("hypr"));
    fs::create_dir(&dot).expect("ok");
    fs::create_dir(&hypr).expect("ok");
    let (target, link) = (dot.join("bindings.lua"), hypr.join("bindings.lua"));
    fs::write(&target, &orig).expect("ok");
    std::os::unix::fs::symlink(&target, &link).expect("ok");
    assert!(
        replace_bindings(&link, &orig, &updated, || Err("reload failure".into()))
            .expect_err("err")
            .starts_with("reload failure")
    );
    assert!(
        fs::read_to_string(&target).expect("ok") == orig
            && fs::read_link(&link).expect("ok") == target
    );
    replace_bindings(&link, &orig, &updated, || Ok(())).expect("ok");
    assert!(
        fs::read_to_string(&target).expect("ok") == updated
            && fs::read_link(&link).expect("ok") == target
    );
}
