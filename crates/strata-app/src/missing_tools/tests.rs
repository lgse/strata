// SPDX-License-Identifier: MIT

use strata_desktop::services::package_manager::PackageManager;

use super::*;

#[test]
fn install_guidance_uses_caller_package_mappings_or_falls_back() {
    let tools = [
        MissingTool {
            name: "mkfs.ntfs or mkntfs",
            packages: &[
                (PackageManager::Pacman, "ntfsprogs"),
                (PackageManager::Dnf, "ntfsprogs"),
            ],
        },
        MissingTool {
            name: "ntfslabel",
            packages: &[
                (PackageManager::Pacman, "ntfsprogs"),
                (PackageManager::Dnf, "ntfsprogs"),
            ],
        },
    ];
    assert_eq!(
        install_command(Some(PackageManager::Pacman), &tools).as_deref(),
        Some("sudo pacman -S --needed ntfsprogs")
    );
    assert_eq!(
        install_command(Some(PackageManager::Dnf), &tools).as_deref(),
        Some("sudo dnf install ntfsprogs")
    );
    assert_eq!(install_command(Some(PackageManager::Apt), &tools), None);
    assert_eq!(install_command(None, &tools), None);
}
