// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    io,
    os::unix::{ffi::OsStrExt as _, fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::Deserialize;

use crate::services::Channel;

const MARKER_RELATIVE_PATH: &str = "share/strata/install-source.toml";

const UNNAMED_MANAGER: &str = "your package manager";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum InstallSource {
    #[default]
    SelfManaged,
    Managed(ManagedInstall),
}

/// Who ships the package, which decides where Strata looks for an update and what it offers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    /// Also a marker without the field: the AUR packages wrote markers before it existed.
    Aur,
    Nix,
    Other,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
pub struct ManagedInstall {
    provider: Option<String>,
    manager: Option<String>,
    package: Option<String>,
    channel: Option<String>,
    update_command: Option<String>,
    #[serde(default)]
    aur_helpers: Vec<String>,
    alternate_package: Option<String>,
    #[serde(skip)]
    installed_aur_helper: OnceLock<Option<String>>,
}

static DETECTED: OnceLock<InstallSource> = OnceLock::new();

impl InstallSource {
    pub fn detect() -> &'static Self {
        DETECTED.get_or_init(|| {
            #[cfg(not(any(test, feature = "test-support")))]
            crate::util::ui_thread::assert_off();
            Self::from_marker_path(marker_path())
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_detected_for_test() -> bool {
        DETECTED.get().is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_for_test(marker: &str) {
        let managed = toml::from_str::<ManagedInstall>(marker).expect("install marker");
        assert!(
            DETECTED.set(Self::Managed(managed.normalized())).is_ok(),
            "the install source was already detected"
        );
    }

    fn from_marker_path(marker: Option<PathBuf>) -> Self {
        match marker {
            Some(path) => Self::load(&path),
            None => Self::SelfManaged,
        }
    }

    fn load(marker: &Path) -> Self {
        let contents = match std::fs::read_to_string(marker) {
            Ok(contents) => contents,
            Err(error) => {
                tracing::warn!("could not read {}: {error}", marker.display());
                return Self::Managed(ManagedInstall::default());
            }
        };
        match toml::from_str::<ManagedInstall>(&contents) {
            Ok(managed) => Self::Managed(managed.normalized()),
            Err(error) => {
                tracing::warn!("could not parse {}: {error}", marker.display());
                Self::Managed(ManagedInstall::default())
            }
        }
    }

    pub fn managed(&self) -> Option<&ManagedInstall> {
        match self {
            Self::SelfManaged => None,
            Self::Managed(managed) => Some(managed),
        }
    }

    pub fn is_managed(&self) -> bool {
        self.managed().is_some()
    }
}

impl ManagedInstall {
    pub fn provider(&self) -> Provider {
        match self.provider.as_deref() {
            None | Some("aur") => Provider::Aur,
            Some("nix") => Provider::Nix,
            Some(_) => Provider::Other,
        }
    }

    pub fn manager(&self) -> String {
        self.manager
            .clone()
            .unwrap_or_else(|| crate::i18n::tr(UNNAMED_MANAGER))
    }

    pub fn package(&self) -> Option<&str> {
        self.package.as_deref()
    }

    pub fn channel(&self) -> Option<&str> {
        self.channel.as_deref()
    }

    pub fn alternate_package(&self) -> Option<&str> {
        self.alternate_package.as_deref()
    }

    pub fn ownership_summary(&self) -> String {
        match self.package() {
            Some(package) => rust_i18n::t!(
                "Installed by %{manager} as %{package}.",
                manager = self.manager(),
                package = package
            )
            .into_owned(),
            None => {
                rust_i18n::t!("Installed by %{manager}.", manager = self.manager()).into_owned()
            }
        }
    }

    pub fn update_instruction(&self) -> String {
        self.update_instruction_with(|helper| self.is_installed_aur_helper(helper))
    }

    pub fn aur_update_target(&self) -> Option<(&str, &str)> {
        self.aur_update_target_with(|helper| self.is_installed_aur_helper(helper))
    }

    pub fn find_installed_aur_helper(&self) {
        self.installed_aur_helper.get_or_init(|| {
            self.aur_helpers
                .iter()
                .find(|helper| on_path(helper))
                .cloned()
        });
    }

    fn is_installed_aur_helper(&self, helper: &str) -> bool {
        self.installed_aur_helper.get().and_then(Option::as_deref) == Some(helper)
    }

    fn aur_update_target_with(&self, available: impl Fn(&str) -> bool) -> Option<(&str, &str)> {
        if self.provider() != Provider::Aur {
            return None;
        }
        let package = self.package()?;
        let helper = self.aur_helpers.iter().find(|helper| available(helper))?;
        Some((helper, package))
    }

    fn update_instruction_with(&self, available: impl Fn(&str) -> bool + Copy) -> String {
        if let Some(command) = self.update_command.as_deref() {
            return rust_i18n::t!("Update Strata with: %{command}", command = command).into_owned();
        }
        match self.provider() {
            Provider::Aur => self.aur_update_instruction(available),
            Provider::Nix => crate::i18n::tr("Update the Strata flake input and rebuild."),
            Provider::Other => self.manager_update_instruction(),
        }
    }

    fn aur_update_instruction(&self, available: impl Fn(&str) -> bool) -> String {
        if let Some((helper, package)) = self.aur_update_target_with(available) {
            return rust_i18n::t!(
                "Update Strata with: %{command}",
                command = format!("{helper} -Syu {package}")
            )
            .into_owned();
        }
        if let (Some(helper), Some(package)) = (self.aur_helpers.first(), self.package()) {
            return rust_i18n::t!(
                "Update Strata with an AUR helper, for example: %{command}",
                command = format!("{helper} -Syu {package}")
            )
            .into_owned();
        }
        self.manager_update_instruction()
    }

    fn manager_update_instruction(&self) -> String {
        rust_i18n::t!(
            "Update Strata through %{manager}.",
            manager = self.manager()
        )
        .into_owned()
    }

    pub fn tracked_channel(&self) -> Option<Channel> {
        match self.channel()? {
            "stable" => Some(Channel::Stable),
            "rc" | "preview" => Some(Channel::Preview),
            "nightly" => Some(Channel::Nightly),
            _ => None,
        }
    }

    pub fn alternate_instruction(&self) -> Option<String> {
        let alternate = self.alternate_package()?;
        Some(
            rust_i18n::t!(
                "Other release channels are published as %{package}.",
                package = alternate
            )
            .into_owned(),
        )
    }

    fn normalized(self) -> Self {
        fn present(value: Option<String>) -> Option<String> {
            value.filter(|value| !value.trim().is_empty())
        }

        Self {
            provider: present(self.provider),
            manager: present(self.manager),
            package: present(self.package),
            channel: present(self.channel),
            update_command: present(self.update_command),
            aur_helpers: self
                .aur_helpers
                .into_iter()
                .filter(|helper| !helper.trim().is_empty())
                .collect(),
            alternate_package: present(self.alternate_package),
            installed_aur_helper: self.installed_aur_helper,
        }
    }
}

pub fn installed_executable() -> io::Result<PathBuf> {
    std::env::current_exe().map(|path| replaced_executable_path(&path))
}

// Linux appends " (deleted)" to /proc/self/exe after the installed binary is replaced.
fn replaced_executable_path(executable: &Path) -> PathBuf {
    if !executable.exists()
        && let Some(original) = executable
            .as_os_str()
            .as_bytes()
            .strip_suffix(b" (deleted)")
            .map(|original| Path::new(OsStr::from_bytes(original)))
        && original.is_file()
    {
        return original.to_path_buf();
    }
    executable.to_path_buf()
}

fn marker_path() -> Option<PathBuf> {
    installed_executable()
        .ok()
        .as_deref()
        .and_then(marker_path_for_executable)
        .filter(|path| path.is_file())
}

fn on_path(program: &str) -> bool {
    crate::util::ui_thread::assert_off();
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|directory| {
        directory
            .join(program)
            .metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    })
}

fn marker_path_for_executable(executable: &Path) -> Option<PathBuf> {
    Some(executable.parent()?.parent()?.join(MARKER_RELATIVE_PATH))
}

pub fn ensure_self_managed(source: &InstallSource) -> Result<(), String> {
    match source.managed() {
        None => Ok(()),
        Some(managed) => Err(crate::i18n::join_sentences(
            &managed.ownership_summary(),
            &managed.update_instruction(),
        )),
    }
}

#[cfg(test)]
mod tests;
