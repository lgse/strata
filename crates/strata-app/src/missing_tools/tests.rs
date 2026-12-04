// SPDX-License-Identifier: MIT

use strata_desktop::services::package_manager::PackageManager;

use super::*;

#[test]
fn install_guidance_uses_caller_package_mappings_or_falls_back() {
    const PKGS: &[(PackageManager, &str)] = &[
        (PackageManager::Pacman, "ntfsprogs"),
        (PackageManager::Dnf, "ntfsprogs"),
    ];
    let tools = [
        MissingTool {
            name: "mkfs.ntfs or mkntfs",
            packages: PKGS,
        },
        MissingTool {
            name: "ntfslabel",
            packages: PKGS,
        },
    ];
    for (pm, expected) in [
        (
            Some(PackageManager::Pacman),
            Some("sudo pacman -S --needed ntfsprogs"),
        ),
        (
            Some(PackageManager::Dnf),
            Some("sudo dnf install ntfsprogs"),
        ),
        (Some(PackageManager::Apt), None),
        (None, None),
    ] {
        assert_eq!(install_command(pm, &tools).as_deref(), expected);
    }
}
