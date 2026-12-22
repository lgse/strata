// SPDX-License-Identifier: MIT

//! `strata --check-plugin DIR...` and `strata --check-integration DIR...`: validate plugin
//! and integration directories with the parsers Strata loads them with, without opening a
//! window, so authors and the strata-extras CI see what Strata would reject.

use std::{
    borrow::Cow,
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
};

use strata_desktop::services::integration_catalog;

const CHECK_PLUGIN: &str = "--check-plugin";
const CHECK_INTEGRATION: &str = "--check-integration";
const JSON: &str = "--json";
const LOAD: &str = "--load";
pub(super) const USAGE: &str = "usage: strata --check-plugin [--load] [--json] [--] DIRECTORY...
       strata --check-integration [--json] [--] DIRECTORY...";
/// Exit status for a usage error, distinct from directories that fail the check.
const USAGE_ERROR: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plugin {
        /// Also run the plugin's code, as far as Strata does to load it.
        load: bool,
    },
    Integration,
}

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    kind: Kind,
    json: bool,
    directories: Vec<PathBuf>,
}

/// What `strata` runs when the first argument names a check; `None` for any other launch.
pub(super) fn run(arguments: &[OsString]) -> Option<ExitCode> {
    let invocation = match parse(arguments)? {
        Ok(invocation) => invocation,
        Err(error) => {
            eprintln!("strata: {error}\n{USAGE}");
            return Some(ExitCode::from(USAGE_ERROR));
        }
    };
    let results: Vec<(PathBuf, Vec<String>)> = invocation
        .directories
        .into_iter()
        .map(|directory| {
            let problems = check(invocation.kind, &directory);
            (directory, problems)
        })
        .collect();
    println!("{}", report(&results, invocation.json));
    let failed = results.iter().any(|(_, problems)| !problems.is_empty());
    Some(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn parse(arguments: &[OsString]) -> Option<Result<Invocation, String>> {
    let mut kind = match arguments.get(1)?.to_str()? {
        CHECK_PLUGIN => Kind::Plugin { load: false },
        CHECK_INTEGRATION => Kind::Integration,
        _ => return None,
    };
    let mut json = false;
    let mut options_ended = false;
    let mut directories = Vec::new();
    for argument in &arguments[2..] {
        match argument.to_str() {
            Some("--") if !options_ended => options_ended = true,
            Some(JSON) if !options_ended => json = true,
            Some(LOAD) if !options_ended && matches!(kind, Kind::Plugin { .. }) => {
                kind = Kind::Plugin { load: true };
            }
            Some(option) if !options_ended && option.starts_with('-') && option != "-" => {
                return Some(Err(format!("unknown option {option}")));
            }
            _ => directories.push(PathBuf::from(argument)),
        }
    }
    if directories.is_empty() {
        return Some(Err("name at least one directory".to_owned()));
    }
    Some(Ok(Invocation {
        kind,
        json,
        directories,
    }))
}

fn check(kind: Kind, directory: &Path) -> Vec<String> {
    match kind {
        Kind::Plugin { load: false } => strata_luau::check_plugin_dir(directory),
        Kind::Plugin { load: true } => strata_luau::check_plugin_load(directory),
        Kind::Integration => check_integration(directory),
    }
}

fn check_integration(directory: &Path) -> Vec<String> {
    if !directory.is_dir() {
        return vec!["not a directory".to_owned()];
    }
    // An entry's id is its directory's name, which a path such as `.` does not spell out.
    let named = match directory.file_name() {
        Some(_) => Cow::Borrowed(directory),
        None => match directory.canonicalize() {
            Ok(resolved) => Cow::Owned(resolved),
            Err(error) => return vec![error.to_string()],
        },
    };
    integration_catalog::read_directory(&named)
        .err()
        .map(|problem| problem.trim_end().to_owned())
        .into_iter()
        .collect()
}

/// `DIRECTORY: ok`, or `DIRECTORY: PROBLEM` for each problem, with any further lines of a
/// problem indented; with `json`, an array of `{"path", "ok", "problems"}` objects.
fn report(results: &[(PathBuf, Vec<String>)], json: bool) -> String {
    if json {
        let entries: Vec<serde_json::Value> = results
            .iter()
            .map(|(path, problems)| {
                serde_json::json!({
                    "path": path.to_string_lossy(),
                    "ok": problems.is_empty(),
                    "problems": problems,
                })
            })
            .collect();
        return serde_json::Value::Array(entries).to_string();
    }
    results
        .iter()
        .flat_map(|(path, problems)| {
            let path = printable(&path.display().to_string());
            if problems.is_empty() {
                vec![format!("{path}: ok")]
            } else {
                problems
                    .iter()
                    .map(|problem| {
                        let lines: Vec<String> = problem.split('\n').map(printable).collect();
                        format!("{path}: {}", lines.join("\n    "))
                    })
                    .collect()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with its control characters escaped. A problem quotes the entry, which may come from
/// an untrusted pull request, and such a character could redraw the terminal or start a line of
/// its own in the log the report is read in.
fn printable(text: &str) -> String {
    let mut printable = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() && character != '\t' {
            printable.extend(character.escape_default());
        } else {
            printable.push(character);
        }
    }
    printable
}

#[cfg(test)]
mod tests;
