// SPDX-License-Identifier: MIT

//! The command line, and the windows a launch opens.

mod check;
mod gvfs;
mod setup;

use std::{
    env,
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use strata_core::model::Location;
use strata_desktop::{
    build_info, portal_setup,
    tabs_session::{self, RestoredSession},
};
use strata_fs::adapters::list_archive_entries_direct;
#[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
use strata_fs::adapters::location_for_commandline_arg;
use strata_platform::single_instance::{Activation, Claim, Launch};
use strata_preview::sandbox_helper;

use crate::{
    application::{self, Opening, UNLOCK_VOLUME, unlock_inline_operand},
    host,
    settings::Saved,
    sidebar::unlock_argument::UnlockTarget,
    startup,
};

const USAGE: &str = "usage: strata [--config FILE] [--themes-dir DIR] [PATH...|--unlock-volume DEVICE|--portal|--version]";
const CONFIG_FLAG: &str = "--config";
const THEMES_DIR_FLAG: &str = "--themes-dir";
/// How D-Bus activation starts the process: no window until the call that started it arrives.
const SERVICE: &str = "--gapplication-service";
const SERVICE_IDLE: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Open(Vec<OsString>),
    Unlock,
    Service,
    /// Run the XDG Desktop Portal `FileChooser` D-Bus service.
    Portal,
    Version,
    Help,
}

fn valid_unlock_operand(operand: Option<&str>) -> bool {
    operand.and_then(UnlockTarget::parse).is_some()
}

#[derive(Default)]
struct ParsedOptions {
    paths: Vec<OsString>,
    portals: usize,
    unlock: Option<Option<String>>,
    service: bool,
}

enum OptionStep {
    Continue,
    Immediate(Command),
}

fn apply_option(
    option: &str,
    arguments: &mut impl Iterator<Item = OsString>,
    parsed: &mut ParsedOptions,
) -> Result<OptionStep, String> {
    match option {
        "--help" | "-h" => Ok(OptionStep::Immediate(Command::Help)),
        "--portal" => {
            parsed.portals += 1;
            Ok(OptionStep::Continue)
        }
        SERVICE => {
            parsed.service = true;
            Ok(OptionStep::Continue)
        }
        UNLOCK_VOLUME => {
            let operand = arguments
                .next()
                .ok_or_else(|| format!("invalid {UNLOCK_VOLUME} operand"))?;
            parsed.unlock = Some(operand.to_str().map(str::to_owned));
            Ok(OptionStep::Continue)
        }
        unknown => Err(format!("unknown option {unknown}")),
    }
}

fn finish_parse(parsed: ParsedOptions) -> Result<Command, String> {
    let has_paths = !parsed.paths.is_empty();
    match (parsed.portals, parsed.unlock, parsed.service, has_paths) {
        (0, None, false, _) => Ok(Command::Open(parsed.paths)),
        (0, Some(operand), false, false) => valid_unlock_operand(operand.as_deref())
            .then_some(Command::Unlock)
            .ok_or_else(|| format!("invalid {UNLOCK_VOLUME} operand")),
        (0, Some(_), false, true) => Err(format!(
            "cannot combine {UNLOCK_VOLUME} with file arguments"
        )),
        (0, None, true, false) => Ok(Command::Service),
        (1, None, false, false) => Ok(Command::Portal),
        (0, None, true, true) => Err(format!("{SERVICE} takes no directory")),
        (0, Some(_), true, _) => Err(format!("cannot combine {UNLOCK_VOLUME} with {SERVICE}")),
        _ => Err("--portal cannot be combined with a directory".to_owned()),
    }
}

/// Byte-safe: non-UTF-8 arguments are paths unless they carry a `--unlock-volume=` prefix before `--`.
/// Matches `main`'s `launch_mode`: `--version`/`-V` only applies as `argv[1]`; a later occurrence
/// before `--` is rejected as an unknown option.
fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let mut arguments = arguments.into_iter().peekable();
    if arguments
        .peek()
        .and_then(|argument| argument.to_str())
        .is_some_and(|option| matches!(option, "--version" | "-V"))
    {
        return Ok(Command::Version);
    }
    let mut parsed = ParsedOptions::default();
    let mut options_ended = false;
    while let Some(argument) = arguments.next() {
        if !options_ended && let Some(operand) = unlock_inline_operand(&argument) {
            parsed.unlock = Some(operand.map(str::to_owned));
            continue;
        }
        let option = (!options_ended)
            .then(|| argument.to_str())
            .flatten()
            .filter(|text| text.starts_with('-') && *text != "-");
        match option {
            Some("--") => options_ended = true,
            Some(text) => {
                if let OptionStep::Immediate(command) =
                    apply_option(text, &mut arguments, &mut parsed)?
                {
                    return Ok(command);
                }
            }
            None => parsed.paths.push(argument),
        }
    }
    finish_parse(parsed)
}

#[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
pub(crate) fn location(argument: Option<&OsStr>) -> Option<Location> {
    match argument {
        Some(argument) => location_for_commandline_arg(argument, None),
        None => Some(Location::local(home_directory())),
    }
}

pub(crate) fn home_directory() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The launch folder may sit on a volume the user later wants to unmount.
pub(crate) fn leave_launch_folder() {
    if let Err(error) = env::set_current_dir("/") {
        tracing::warn!(%error, "unable to leave the launch folder");
    }
}

pub(crate) enum Initial {
    /// A test's, QA run's, or `--rune` run's folder: opens that folder in one tab and leaves `tabs.toml` alone.
    #[cfg_attr(
        not(any(test, feature = "qa", feature = "rune-tooling")),
        expect(
            dead_code,
            reason = "only tests, QA runs, and Rune tooling runs open a folder this way"
        )
    )]
    Explicit(Location),
    Plain(Option<RestoredSession>),
    Present,
    Argument(Location),
    Unavailable(String),
    Reveal(strata_fs::adapters::RevealRequest),
    Unlock(UnlockTarget),
}

/// What a test launch opens: a plain launch without `directory`, that folder with one.
#[cfg(test)]
pub(crate) fn initial(directory: Option<&OsStr>, settings: &Saved) -> Result<Initial, String> {
    match directory {
        Some(argument) => location(Some(argument))
            .map(Initial::Explicit)
            .ok_or_else(|| "the argument is not a location".to_owned()),
        None => Ok(initial_for(Opening::Plain, settings)),
    }
}

pub(crate) fn initial_for(opening: Opening, settings: &Saved) -> Initial {
    match opening {
        Opening::Plain => {
            let restored = settings
                .preferences()
                .restore_tabs
                .then(tabs_session::load_restorable)
                .flatten();
            Initial::Plain(restored)
        }
        Opening::Present => Initial::Present,
        Opening::Argument(location) => Initial::Argument(location),
        Opening::Unavailable(target) => Initial::Unavailable(target),
        Opening::Reveal(request) => Initial::Reveal(request),
        Opening::Unlock(target) => Initial::Unlock(target),
    }
}

/// Waits, as a D-Bus-activated service, for the call that started the process.
fn await_first_request() {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + SERVICE_IDLE;
    while !application::has_asked() && Instant::now() < deadline {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Refreshes a stale per-user file chooser portal backend off the UI thread at browser startup.
fn spawn_stale_portal_refresh() {
    let _ = spawn_stale_portal_refresh_with(portal_setup::refresh_stale_portal);
}

fn spawn_stale_portal_refresh_with(
    refresh: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    match std::thread::Builder::new()
        .name("portal-stale-refresh".to_owned())
        .spawn(move || {
            if let Err(error) = refresh() {
                tracing::warn!(%error, "could not refresh the stale Strata portal");
            }
        }) {
        Ok(handle) => Some(handle),
        Err(error) => {
            tracing::warn!(%error, "could not spawn stale portal refresh thread");
            None
        }
    }
}

pub(crate) fn configure_open_settings(settings: Saved, service: bool) -> Saved {
    if service {
        settings.set_async_system_appearance();
    }
    settings
}

/// Takes the first asked opening for the initial window and re-queues any remaining ones at the
/// front so they preserve their order and activation tokens.
fn take_initial_asked() -> Option<application::Asked> {
    let mut asked = application::take_asked().into_iter();
    let first = asked.next()?;
    application::queue_first(asked);
    Some(first)
}

fn open(arguments: Vec<OsString>, service: bool) -> Result<i32, String> {
    gvfs::restart_with_local_vfs_if_unresponsive();
    let launch = Launch {
        args: arguments,
        cwd: env::current_dir().ok(),
        activation: Activation::from_env(),
    };
    let (primary, unclaimed) = match application::claim(launch, service) {
        Claim::Forwarded(status) => return Ok(status),
        Claim::Primary(primary) => (primary, None),
        Claim::Standalone(primary, why) => (primary, Some(why)),
    };
    let settings = configure_open_settings(startup::initialize_process(), service);
    gvfs::load_default_vfs();
    if let Some(why) = unclaimed {
        tracing::debug!(?why, "running alone, not as the session's one instance");
    }
    leave_launch_folder();
    spawn_stale_portal_refresh();
    let ui = startup::UiThread::claim()?;
    #[cfg(feature = "plugins")]
    crate::plugins::start(settings.preferences().plugins_enabled);
    crate::settings_dialog::schedule_rollback_cleanup();
    application::attach(primary);
    if service {
        await_first_request();
    }
    let Some(application::Asked { opening, token }) = take_initial_asked() else {
        return Ok(0);
    };
    let initial = initial_for(opening, &settings);
    host::windowed::run(ui, settings, initial, token)?;
    Ok(0)
}

fn portal() -> Result<(), String> {
    gvfs::restart_with_local_vfs_if_unresponsive();
    let settings = startup::initialize_process();
    gvfs::load_default_vfs();
    leave_launch_folder();
    let ui = startup::UiThread::claim()?;
    #[cfg(feature = "plugins")]
    crate::plugins::start(settings.preferences().plugins_enabled);
    host::portal::run(ui, settings)
}

const BROWSER_WORKER: &str = "--browser-worker";

fn is_browser_worker(arguments: &[OsString]) -> bool {
    arguments
        .get(1)
        .is_some_and(|argument| argument == BROWSER_WORKER)
}

fn browser_worker() -> ExitCode {
    match strata_preview::sandbox::browser::run(sandbox_helper::browser_render) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Browser helper failed: {error}");
            ExitCode::FAILURE
        }
    }
}

const PREVIEW_HELPER: &str = "--preview-helper";

fn is_preview_helper(arguments: &[OsString]) -> bool {
    arguments
        .get(1)
        .is_some_and(|argument| argument == PREVIEW_HELPER)
}

fn run_preview_helper(arguments: &[OsString]) -> Result<(), String> {
    let arguments = arguments
        .iter()
        .map(|argument| {
            argument
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "Invalid UTF-8 in preview helper arguments".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    sandbox_helper::install_archive_lister(list_archive_entries_direct);
    sandbox_helper::run(&arguments)
}

fn preview_helper(arguments: &[OsString]) -> ExitCode {
    match run_preview_helper(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Preview helper failed: {error}");
            ExitCode::FAILURE
        }
    }
}

struct ParsedPathOverrides {
    remaining: Vec<OsString>,
    config_path: Option<PathBuf>,
    themes_dir: Option<PathBuf>,
}

/// Byte-safe: matches `--flag=<bytes>` on raw `OsStr` bytes so non-UTF-8 paths are parsed as
/// flag values rather than falling through as positional arguments.
fn strip_inline_path_flag(argument: &OsStr, flag: &str) -> Result<Option<PathBuf>, String> {
    let Some(rest) = argument
        .as_encoded_bytes()
        .strip_prefix(flag.as_bytes())
        .and_then(|rest| rest.strip_prefix(b"="))
    else {
        return Ok(None);
    };
    if rest.is_empty() {
        return Err(format!("missing path after {flag}"));
    }
    Ok(Some(PathBuf::from(OsString::from_vec(rest.to_vec()))))
}

fn take_path_value(
    iter: &mut impl Iterator<Item = OsString>,
    flag: &str,
) -> Result<PathBuf, String> {
    iter.next()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("missing path after {flag}"))
}

/// Strips `--config <FILE>` and `--themes-dir <DIR>` (and `=VALUE` forms) before `--`,
/// returning the remaining argv and parsed overrides.
fn extract_path_overrides(arguments: Vec<OsString>) -> Result<ParsedPathOverrides, String> {
    let mut iter = arguments.into_iter();
    let mut remaining = Vec::new();
    if let Some(program) = iter.next() {
        remaining.push(program);
    }
    let mut config_path = None;
    let mut themes_dir = None;
    let mut options_ended = false;
    while let Some(argument) = iter.next() {
        if !options_ended {
            if argument == "--" {
                options_ended = true;
            } else if argument == CONFIG_FLAG {
                config_path = Some(take_path_value(&mut iter, CONFIG_FLAG)?);
                continue;
            } else if argument == THEMES_DIR_FLAG {
                themes_dir = Some(take_path_value(&mut iter, THEMES_DIR_FLAG)?);
                continue;
            } else if let Some(path) = strip_inline_path_flag(&argument, CONFIG_FLAG)? {
                config_path = Some(path);
                continue;
            } else if let Some(path) = strip_inline_path_flag(&argument, THEMES_DIR_FLAG)? {
                themes_dir = Some(path);
                continue;
            }
        }
        remaining.push(argument);
    }
    Ok(ParsedPathOverrides {
        remaining,
        config_path,
        themes_dir,
    })
}

pub fn run(arguments: impl IntoIterator<Item = OsString>) -> ExitCode {
    let arguments: Vec<OsString> = arguments.into_iter().collect();
    // Before anything else starts: a worker sets up no logging, settings or window.
    if is_browser_worker(&arguments) {
        return browser_worker();
    }
    if is_preview_helper(&arguments) {
        return preview_helper(&arguments[2..]);
    }
    let parsed = match extract_path_overrides(arguments) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("strata: {error}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let arguments = parsed.remaining;
    if let Some(path) = parsed.config_path {
        strata_core::storage::set_config_path_override(path);
    }
    if let Some(dir) = parsed.themes_dir {
        strata_core::storage::set_themes_dir_override(dir);
    }
    strata_core::storage::resolve_env_path_overrides();
    if let Some(code) = setup::run(&arguments) {
        return code;
    }
    if let Some(code) = check::run(&arguments) {
        return code;
    }
    #[cfg(feature = "qa")]
    if let Some(code) = crate::qa::launch(&arguments) {
        return code;
    }
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    if let Some(code) = crate::rune_tool::launch(&arguments) {
        return code;
    }
    match parse(arguments.iter().skip(1).cloned()) {
        Ok(Command::Help) => {
            println!(
                "{USAGE}\n       {}",
                check::USAGE.trim_start_matches("usage: ")
            );
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("strata {}", build_info::displayed_version());
            ExitCode::SUCCESS
        }
        Ok(Command::Portal) => match portal() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("strata: {error}");
                ExitCode::FAILURE
            }
        },
        Ok(command @ (Command::Open(_) | Command::Unlock | Command::Service)) => {
            match open(arguments, command == Command::Service) {
                Ok(status) => ExitCode::from(u8::try_from(status).unwrap_or(1)),
                Err(error) => {
                    eprintln!("strata: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(error) => {
            eprintln!("strata: {error}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
