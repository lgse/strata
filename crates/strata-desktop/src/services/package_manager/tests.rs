// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn os_release_detection_and_safe_install_commands() {
    for (release, want) in [
        ("ID=omarchy\nID_LIKE=arch\n", Some(PackageManager::Pacman)),
        ("ID=ubuntu\nID_LIKE=debian\n", Some(PackageManager::Apt)),
        ("ID=fedora\nID_LIKE=debian\n", Some(PackageManager::Dnf)),
        (
            "ID=opensuse-tumbleweed\nID_LIKE=\"suse opensuse\"\n",
            Some(PackageManager::Zypper),
        ),
        (
            "ID=custom\nID_LIKE='unknown debian'\n",
            Some(PackageManager::Apt),
        ),
        ("# ID=arch\nID=custom\nID_LIKE=other\n", None),
    ] {
        assert_eq!(PackageManager::from_os_release(release), want, "{release}");
    }
    for (mgr, want) in [
        (
            PackageManager::Pacman,
            "sudo pacman -S --needed dosfstools ntfs-3g",
        ),
        (PackageManager::Apt, "sudo apt install dosfstools ntfs-3g"),
        (PackageManager::Dnf, "sudo dnf install dosfstools ntfs-3g"),
        (
            PackageManager::Zypper,
            "sudo zypper install dosfstools ntfs-3g",
        ),
    ] {
        assert_eq!(
            mgr.install_command(&["dosfstools", "ntfs-3g", "dosfstools"])
                .as_deref(),
            Some(want)
        );
        assert!(mgr.install_command(&[]).is_none());
        for bad in ["", "--help", "a;reboot", "$(reboot)", "a\nb"] {
            assert!(mgr.install_command(&[bad]).is_none(), "{bad}");
        }
    }
}
