// SPDX-License-Identifier: MIT

//! Launch modes named by the first argument that run without the interface: what the
//! installer, the updater and udiskie call.

use std::{ffi::OsString, os::unix::process::CommandExt, process::ExitCode};

use strata_core::i18n;
use strata_desktop::portal_setup::{self, udiskie};

use crate::application::UNLOCK_VOLUME;

pub(super) const GVFS_PROBE: &str = "--gvfs-probe";

pub(super) fn run(arguments: &[OsString]) -> Option<ExitCode> {
    let mode = arguments.get(1)?.to_str()?;
    Some(match mode {
        GVFS_PROBE => {
            let _vfs = gio::Vfs::default();
            let _volumes = gio::VolumeMonitor::get();
            ExitCode::SUCCESS
        }
        "--install-portal" => finish(portal_setup::install()),
        "--dismiss-portal-prompt" => finish(portal_setup::dismiss_prompt()),
        "--uninstall-portal" => finish(portal_setup::uninstall()),
        "--install-udiskie-unlock" => {
            finish_localized(|| udiskie::install().map(udiskie::UdiskieChange::report))
        }
        "--uninstall-udiskie-unlock" => {
            finish_localized(|| udiskie::uninstall().map(udiskie::UdiskieChange::report))
        }
        "--udiskie-hook" => udiskie_hook(&arguments[2..]),
        _ => return None,
    })
}

/// Terminal setup output follows the system locale, as the installer that runs it does.
fn finish_localized(setup: fn() -> Result<String, String>) -> ExitCode {
    rust_i18n::set_locale(i18n::detected_locale());
    finish(setup())
}

fn finish(result: Result<String, String>) -> ExitCode {
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The device a udiskie `device_added` event names when it is an encrypted one.
pub(super) fn hooked_device(arguments: &[OsString]) -> Option<&str> {
    let [event, id_usage, device_file, id_uuid, ..] = arguments else {
        return None;
    };
    let (event, id_usage) = (event.to_str()?, id_usage.to_str()?);
    let (device_file, id_uuid) = (device_file.to_str()?, id_uuid.to_str()?);
    if event != "device_added" || id_usage != "crypto" {
        return None;
    }
    [device_file, id_uuid]
        .into_iter()
        .find(|operand| !operand.is_empty())
}

fn udiskie_hook(arguments: &[OsString]) -> ExitCode {
    let Some(operand) = hooked_device(arguments) else {
        return ExitCode::SUCCESS;
    };
    let Ok(executable) = std::env::current_exe() else {
        eprintln!("Unable to locate the Strata executable");
        return ExitCode::FAILURE;
    };
    let error = std::process::Command::new(executable)
        .arg(UNLOCK_VOLUME)
        .arg(operand)
        .exec();
    eprintln!("Unable to start {UNLOCK_VOLUME}: {error}");
    ExitCode::FAILURE
}
