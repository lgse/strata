// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use super::{
    InstallSource, ManagedInstall, Provider, ensure_self_managed, marker_path_for_executable,
    replaced_executable_path,
};
use crate::services::Channel;

fn load(contents: &str) -> InstallSource {
    let dir = tempfile::tempdir().expect("ok");
    let path = dir.path().join("install-source.toml");
    std::fs::write(&path, contents).expect("ok");
    InstallSource::load(&path)
}

// A provider other than the AUR is never offered an AUR helper, whatever else it lists.
#[test]
fn a_marker_provider_picks_the_instruction_and_the_aur_target() {
    for (marker, provider, instruction) in [
        (
            "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            Provider::Aur,
            "Update Strata with: yay -Syu strata-bin",
        ),
        (
            "provider = \"nix\"\nmanager = \"Nix\"\npackage = \"strata\"\naur_helpers = [\"yay\"]\n",
            Provider::Nix,
            "Update the Strata flake input and rebuild.",
        ),
        (
            "provider = \"copr\"\nmanager = \"dnf\"\npackage = \"strata\"\naur_helpers = [\"yay\"]\n",
            Provider::Other,
            "Update Strata through dnf.",
        ),
    ] {
        let source = load(marker);
        let managed = source.managed().expect("ok");
        assert_eq!(
            (
                managed.provider(),
                managed.update_instruction_with(|_| true).as_str(),
                managed.aur_update_target_with(|_| true).is_some()
            ),
            (provider, instruction, provider == Provider::Aur)
        );
    }
}

#[test]
fn install_source_parsing_guards_and_executable_paths() {
    assert_eq!(
        InstallSource::from_marker_path(None),
        InstallSource::SelfManaged
    );
    assert_eq!(ensure_self_managed(&InstallSource::SelfManaged), Ok(()));

    let src = load(
        "manager = \"pacman\"\npackage = \"strata-bin\"\nchannel = \"stable\"\naur_helpers = [\"yay\", \"paru\"]\nalternate_package = \"strata-rc-bin\"\n",
    );
    let m = src.managed().expect("ok");
    assert_eq!(
        (
            m.manager().as_str(),
            m.package(),
            m.channel(),
            m.alternate_package()
        ),
        (
            "pacman",
            Some("strata-bin"),
            Some("stable"),
            Some("strata-rc-bin")
        )
    );
    assert_eq!(
        m.update_instruction_with(|h| h == "paru"),
        "Update Strata with: paru -Syu strata-bin"
    );
    assert_eq!(
        m.aur_update_target_with(|h| h == "paru"),
        Some(("paru", "strata-bin"))
    );
    assert_eq!(m.aur_update_target_with(|_| false), None);

    let explicit = load(
        "manager = \"apt\"\npackage = \"strata\"\nupdate_command = \"sudo apt install --only-upgrade strata\"\naur_helpers = [\"yay\"]\n",
    );
    assert!(
        ensure_self_managed(&explicit)
            .is_err_and(|e| e.contains("sudo apt install --only-upgrade strata"))
    );

    for (ch, want) in [
        ("rc", Some(Channel::Preview)),
        ("stable", Some(Channel::Stable)),
        ("nightly", Some(Channel::Nightly)),
        ("other", None),
    ] {
        assert_eq!(
            load(&format!("channel = \"{ch}\""))
                .managed()
                .expect("ok")
                .tracked_channel(),
            want
        );
    }
    assert_eq!(
        load("not toml"),
        InstallSource::Managed(ManagedInstall::default())
    );
    let bs = load("manager = \"  \"\npackage = \"\"\naur_helpers = [\"\"]\n");
    let bm = bs.managed().expect("ok");
    assert_eq!(
        (
            bm.manager().as_str(),
            bm.package(),
            bm.alternate_instruction()
        ),
        ("your package manager", None, None)
    );

    assert_eq!(
        marker_path_for_executable(Path::new("/usr/bin/strata")),
        Some(PathBuf::from("/usr/share/strata/install-source.toml"))
    );
    assert_eq!(marker_path_for_executable(Path::new("strata")), None);

    let dir = tempfile::tempdir().expect("ok");
    let (inst, del) = (
        dir.path().join("strata"),
        dir.path().join("strata (deleted)"),
    );
    assert_eq!(replaced_executable_path(&del), del);
    std::fs::write(&inst, b"").expect("ok");
    assert_eq!(replaced_executable_path(&del), inst);
    std::fs::write(&del, b"").expect("ok");
    assert_eq!(replaced_executable_path(&del), del);
    std::fs::remove_file(&del).expect("ok");
    std::fs::remove_file(&inst).expect("ok");
    std::fs::create_dir(&inst).expect("ok");
    assert_eq!(replaced_executable_path(&del), del);

    let non_utf8 = dir.path().join(OsStr::from_bytes(b"strata-\xff"));
    std::fs::write(&non_utf8, b"").expect("ok");
    assert_eq!(
        replaced_executable_path(&dir.path().join(OsStr::from_bytes(b"strata-\xff (deleted)"))),
        non_utf8
    );
}
