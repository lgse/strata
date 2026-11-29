// SPDX-License-Identifier: MIT

//! CLI passthrough for Rune's native headless/tooling flags (`strata --rune ...`).

use std::{env, ffi::OsString, fmt::Write as _, process::ExitCode, time::Duration};

use rune::tooling::{FlagSpec, FlagValue};
use strata_core::model::Location;

use crate::{
    application::Opening,
    host::windowed::{self, RuneToolLaunch},
    launch,
    settings::Saved,
    startup,
};

pub(crate) const USAGE: &str = "usage: strata --rune [DIRECTORY|--plain] [--no-wait-ready] [--wait-ready-ms MS] [--] <rune-flags...>";

const OPTION: &str = "--rune";
const PLAIN: &str = "--plain";
const NO_WAIT_READY: &str = "--no-wait-ready";
const WAIT_READY_MS: &str = "--wait-ready-ms";
const WAIT_READY_MS_PREFIX: &str = "--wait-ready-ms=";
const DEFAULT_WAIT_READY_MS: u64 = 10_000;
const MAX_WAIT_READY_MS: u64 = 600_000;
const PINNED_THEME_ENV: &str = "STRATA_RUNE_PINNED_THEME";

const ALWAYS_HEADLESS_FLAGS: &[&str] = &[
    "--snap",
    "--tree",
    "--html",
    "--video",
    "--strip",
    "--list-scenes",
    "--first-pixels",
    "--list-windows",
    "--desktop",
    "--snap-on-patch",
];

const NON_NATIVE_HEADLESS_FLAGS: &[&str] = &["--script", "--frames", "--duration", "--out"];

#[derive(Debug, PartialEq, Eq)]
enum Target {
    CurrentDir,
    Plain,
    Directory(OsString),
}

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    target: Target,
    wait_ready: Option<Duration>,
    system_dark: Option<bool>,
    rune_args: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Run(Invocation),
}

#[derive(Debug, PartialEq, Eq)]
enum ParseError {
    Empty,
    Usage(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct InspectedFlags {
    has_always_headless: bool,
    has_non_native_headless: bool,
    has_trace: bool,
    has_native: bool,
    has_window_script: bool,
    wants_help: bool,
    system_dark: Option<bool>,
}

impl InspectedFlags {
    fn allows_launch(&self) -> bool {
        let headless = self.has_always_headless
            || (!self.has_native && (self.has_non_native_headless || self.has_trace));
        let windowed_tooling = self.has_window_script || (self.has_native && self.has_trace);
        headless || windowed_tooling
    }
}

/// Runs Rune's native tooling mode when the arguments start with `--rune`. `None` otherwise.
pub(crate) fn launch(arguments: &[OsString]) -> Option<ExitCode> {
    if arguments.get(1).is_none_or(|option| option != OPTION) {
        return None;
    }
    Some(match parse(&arguments[2..]) {
        Ok(Action::Help) => {
            print!("{}", format_help());
            ExitCode::SUCCESS
        }
        Ok(Action::Run(invocation)) => match execute(invocation) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("strata: {error}");
                ExitCode::FAILURE
            }
        },
        Err(ParseError::Empty) => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        Err(ParseError::Usage(error)) => {
            eprintln!("strata: {error}\n{USAGE}");
            ExitCode::from(2)
        }
    })
}

fn execute(invocation: Invocation) -> Result<(), String> {
    let settings = startup::initialize_process();
    let initial = resolve_initial(invocation.target, &settings)?;
    let ui = startup::UiThread::claim()?;
    let pinned_theme = theme_pinned_from_env();
    let system_dark = effective_system_dark(invocation.system_dark, pinned_theme);
    windowed::run_rune_tool(RuneToolLaunch {
        ui,
        settings,
        initial,
        rune_args: invocation.rune_args,
        wait_ready: invocation.wait_ready,
        system_dark,
    })
}

fn theme_pinned_from_env() -> bool {
    env::var_os(PINNED_THEME_ENV).is_some_and(|value| !value.is_empty() && value != "0")
}

fn effective_system_dark(requested: Option<bool>, pinned: bool) -> Option<bool> {
    if pinned { None } else { requested }
}

fn resolve_initial(target: Target, settings: &Saved) -> Result<launch::Initial, String> {
    match target {
        Target::Plain => Ok(launch::initial_for(Opening::Plain, settings)),
        Target::CurrentDir => env::current_dir()
            .map(|dir| launch::Initial::Explicit(Location::local(dir)))
            .map_err(|error| format!("unable to read current directory: {error}")),
        Target::Directory(directory) => launch::location(Some(&directory))
            .map(launch::Initial::Explicit)
            .ok_or_else(|| "the argument is not a location".to_owned()),
    }
}

fn parse(arguments: &[OsString]) -> Result<Action, ParseError> {
    let Some(first) = arguments.first() else {
        return Err(ParseError::Empty);
    };
    if first == "--help" || first == "-h" {
        return Ok(Action::Help);
    }
    let (target, wait_ready, rest) = parse_leading(arguments)?;
    let rune_args = decode_rune_args(&arguments[rest..])?;
    let inspected = inspect_rune_args(&rune_args);
    if inspected.wants_help {
        return Ok(Action::Help);
    }
    if !inspected.allows_launch() {
        return Err(ParseError::Usage(
            "pass a headless Rune flag such as --snap, --tree, --trace, --video, --strip, \
             --script, or --list-scenes (or --native --trace / --window-script for a window)"
                .to_owned(),
        ));
    }
    Ok(Action::Run(Invocation {
        target,
        wait_ready,
        system_dark: inspected.system_dark,
        rune_args,
    }))
}

enum LeadStep {
    Advance(usize),
    Separator,
    Stop,
}

struct LeadState {
    target: Option<Target>,
    wait_ready: Option<Duration>,
}

fn parse_leading(arguments: &[OsString]) -> Result<(Target, Option<Duration>, usize), ParseError> {
    let mut state = LeadState {
        target: None,
        wait_ready: Some(Duration::from_millis(DEFAULT_WAIT_READY_MS)),
    };
    let mut index = 0;
    while index < arguments.len() {
        match step_leading(arguments, index, &mut state)? {
            LeadStep::Advance(step) => index += step,
            LeadStep::Separator => {
                index += 1;
                break;
            }
            LeadStep::Stop => break,
        }
    }
    Ok((
        state.target.unwrap_or(Target::CurrentDir),
        state.wait_ready,
        index,
    ))
}

fn step_leading(
    arguments: &[OsString],
    index: usize,
    state: &mut LeadState,
) -> Result<LeadStep, ParseError> {
    let arg = &arguments[index];
    if let Some(step) = step_leading_flag(arguments, index, state)? {
        return Ok(step);
    }
    let is_flag = arg
        .to_str()
        .is_some_and(|text| text.starts_with('-') && text != "-");
    if is_flag || state.target.is_some() {
        return Ok(LeadStep::Stop);
    }
    state.target = Some(Target::Directory(arg.clone()));
    Ok(LeadStep::Advance(1))
}

fn step_leading_flag(
    arguments: &[OsString],
    index: usize,
    state: &mut LeadState,
) -> Result<Option<LeadStep>, ParseError> {
    match arguments[index].to_str() {
        Some("--") => Ok(Some(LeadStep::Separator)),
        Some(PLAIN) => {
            if state.target.is_some() {
                return Err(ParseError::Usage(
                    "--plain cannot be combined with a directory".to_owned(),
                ));
            }
            state.target = Some(Target::Plain);
            Ok(Some(LeadStep::Advance(1)))
        }
        Some(NO_WAIT_READY) => {
            state.wait_ready = None;
            Ok(Some(LeadStep::Advance(1)))
        }
        Some(WAIT_READY_MS) => {
            state.wait_ready = Some(parse_wait_ms(arguments.get(index + 1))?);
            Ok(Some(LeadStep::Advance(2)))
        }
        Some(raw) if raw.starts_with(WAIT_READY_MS_PREFIX) => {
            let value = &raw[WAIT_READY_MS_PREFIX.len()..];
            state.wait_ready = Some(parse_wait_ms_str(value)?);
            Ok(Some(LeadStep::Advance(1)))
        }
        _ => Ok(None),
    }
}

fn parse_wait_ms(value: Option<&OsString>) -> Result<Duration, ParseError> {
    let raw = value
        .and_then(|v| v.to_str())
        .ok_or_else(|| ParseError::Usage(format!("{WAIT_READY_MS} needs a positive integer")))?;
    parse_wait_ms_str(raw)
}

fn parse_wait_ms_str(raw: &str) -> Result<Duration, ParseError> {
    let millis: u64 = raw.parse().map_err(|_| {
        ParseError::Usage(format!(
            "{WAIT_READY_MS} needs a positive integer, got {raw:?}"
        ))
    })?;
    if millis == 0 || millis > MAX_WAIT_READY_MS {
        return Err(ParseError::Usage(format!(
            "{WAIT_READY_MS} must be in 1..={MAX_WAIT_READY_MS}, got {millis}"
        )));
    }
    Ok(Duration::from_millis(millis))
}

fn decode_rune_args(arguments: &[OsString]) -> Result<Vec<String>, ParseError> {
    arguments
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(str::to_owned)
                .ok_or_else(|| ParseError::Usage("Rune flags must be valid UTF-8".to_owned()))
        })
        .collect()
}

fn find_flag(token: &str) -> Option<&'static FlagSpec> {
    rune::tooling::flags()
        .iter()
        .find(|flag| flag.name == token || flag.short == Some(token))
}

fn flag_step(flag: &FlagSpec, next: Option<&str>) -> usize {
    match flag.value {
        FlagValue::None => 1,
        FlagValue::Required(_) => 2,
        FlagValue::Optional(_) if next.is_some_and(|value| !value.starts_with('-')) => 2,
        _ => 1,
    }
}

fn record_flag(flag: &FlagSpec, next: Option<&str>, inspected: &mut InspectedFlags) {
    match flag.name {
        "--help" => inspected.wants_help = true,
        "--trace" => inspected.has_trace = true,
        "--native" => inspected.has_native = true,
        "--window-script" => inspected.has_window_script = true,
        "--theme" => {
            inspected.system_dark = match next {
                Some("dark") => Some(true),
                Some("light") => Some(false),
                _ => inspected.system_dark,
            };
        }
        name if ALWAYS_HEADLESS_FLAGS.contains(&name) => inspected.has_always_headless = true,
        name if NON_NATIVE_HEADLESS_FLAGS.contains(&name) => {
            inspected.has_non_native_headless = true;
        }
        _ => {}
    }
}

fn inspect_rune_args(args: &[String]) -> InspectedFlags {
    let mut inspected = InspectedFlags::default();
    let mut index = 0;
    while let Some(token) = args.get(index) {
        if let Some(flag) = find_flag(token) {
            let next = args.get(index + 1).map(String::as_str);
            record_flag(flag, next, &mut inspected);
            index += flag_step(flag, next);
        } else {
            index += 1;
        }
    }
    inspected
}

pub(crate) fn format_help() -> String {
    let mut out = format!(
        "{USAGE}\n\n\
         Strata options:\n  \
         {PLAIN:<28} open a plain launch instead of the current directory\n  \
         {NO_WAIT_READY:<28} skip waiting for the initial folder listing before frame 0\n  \
         {:<28} wait budget in ms for the initial folder listing (default {DEFAULT_WAIT_READY_MS})\n\n\
         Rune tooling flags:\n",
        "--wait-ready-ms MS"
    );
    for flag in rune::tooling::flags() {
        let name = match flag.short {
            Some(short) => format!("{}, {short}", flag.name),
            None => flag.name.to_owned(),
        };
        let spec = match flag.value {
            FlagValue::None => name,
            FlagValue::Required(value) => format!("{name} {value}"),
            FlagValue::Optional(value) => format!("{name} [{value}]"),
            _ => name,
        };
        let _ = writeln!(out, "  {spec:<28} {}", flag.description);
    }
    out
}

#[cfg(test)]
mod tests;
