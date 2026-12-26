// SPDX-License-Identifier: MIT

use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo::rerun-if-changed=../../integrations");
    write_bundle("integrations", "integrations.rs");
    println!("cargo::rerun-if-changed=../../data/plugins");
    write_bundle("data/plugins", "bundled_plugins.rs");

    println!("cargo::rustc-check-cfg=cfg(strata_updater_disabled)");
    println!("cargo::rerun-if-env-changed=STRATA_UPDATER");
    configure_updater();

    println!("cargo::rustc-check-cfg=cfg(strata_integrations_package)");
    println!("cargo::rerun-if-env-changed=STRATA_INTEGRATIONS");
    configure_integrations();

    println!("cargo::rerun-if-changed=../../Cargo.toml");
    let version = application_version();
    println!("cargo::rustc-env=STRATA_APP_VERSION={version}");

    println!("cargo::rerun-if-env-changed=STRATA_BUILD_COMMIT");
    track_git_metadata();

    let commit = env::var("STRATA_BUILD_COMMIT")
        .ok()
        .and_then(|value| value.lines().next().map(str::trim).map(str::to_owned))
        .filter(|value| !value.is_empty())
        .or_else(git_commit)
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=STRATA_BUILD_COMMIT={commit}");

    println!("cargo::rerun-if-env-changed=STRATA_RELEASE_TAG");
    println!("cargo::rerun-if-env-changed=STRATA_BUILD_KIND");

    println!("cargo::rustc-check-cfg=cfg(strata_release_stamped)");
    let stamped_tag = env::var("STRATA_RELEASE_TAG")
        .ok()
        .and_then(|value| value.lines().next().map(str::trim).map(str::to_owned))
        .filter(|value| !value.is_empty());
    // A stable release and a later build of the same checkout share the Cargo version, so only
    // the tag a release is built with tells them apart.
    if stamped_tag.is_some() {
        println!("cargo::rustc-cfg=strata_release_stamped");
    }
    let release_tag = stamped_tag.unwrap_or_else(|| format!("v{version}"));
    println!("cargo::rustc-env=STRATA_RELEASE_TAG={release_tag}");

    let build_kind = env::var("STRATA_BUILD_KIND")
        .ok()
        .and_then(|value| value.lines().next().map(str::trim).map(str::to_owned))
        .filter(|value| {
            matches!(
                value.as_str(),
                "stable" | "alpha" | "beta" | "rc" | "nightly"
            )
        })
        .unwrap_or_else(|| "stable".to_owned());
    println!("cargo::rustc-env=STRATA_BUILD_KIND={build_kind}");
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn application_version() -> String {
    let manifest =
        fs::read_to_string(workspace_root().join("Cargo.toml")).expect("read the root manifest");
    manifest
        .lines()
        .skip_while(|line| line.trim() != "[package]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let value = line
                .strip_prefix("version")?
                .trim_start()
                .strip_prefix('=')?;
            Some(value.trim().trim_matches('"').to_owned())
        })
        .expect("the root package declares its version")
}

fn configure_updater() {
    let Some(value) = env::var_os("STRATA_UPDATER") else {
        return;
    };
    match value.to_str().map(str::trim) {
        Some("" | "enabled") => {}
        Some("disabled") => println!("cargo::rustc-cfg=strata_updater_disabled"),
        _ => panic!("STRATA_UPDATER must be \"enabled\" or \"disabled\", not {value:?}"),
    }
}

fn configure_integrations() {
    let Some(value) = env::var_os("STRATA_INTEGRATIONS") else {
        return;
    };
    match value.to_str().map(str::trim) {
        Some("" | "runtime") => {}
        Some("package") => println!("cargo::rustc-cfg=strata_integrations_package"),
        _ => panic!("STRATA_INTEGRATIONS must be \"runtime\" or \"package\", not {value:?}"),
    }
}

/// Embeds each directory under `directory` with its files and those in its `locales`, as
/// `BUNDLED` in `output`.
fn write_bundle(directory: &str, output: &str) {
    let root = workspace_root().join(directory);
    let mut directories: Vec<PathBuf> = fs::read_dir(&root)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default();
    directories.sort();
    let mut source = String::from("pub(crate) static BUNDLED: &[super::BundledEntry] = &[\n");
    for directory in directories {
        let id = directory
            .file_name()
            .and_then(|name| name.to_str())
            .expect("bundled directory name");
        if id.starts_with(['.', '_']) {
            continue;
        }
        let mut files: Vec<PathBuf> = [directory.clone(), directory.join("locales")]
            .iter()
            .filter(|directory| directory.is_dir())
            .flat_map(|directory| fs::read_dir(directory).expect("read bundled directory"))
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        files.sort();
        writeln!(source, "({id:?}, &[").expect("format bundle");
        for file in files {
            let name = file
                .strip_prefix(&directory)
                .ok()
                .and_then(Path::to_str)
                .expect("bundled file name");
            let base = name.rsplit('/').next().expect("bundled file name");
            if base.starts_with('.') || base == "README.md" {
                continue;
            }
            writeln!(
                source,
                "({name:?}, include_bytes!({:?})),",
                file.display().to_string()
            )
            .expect("format bundle");
        }
        source.push_str("]),\n");
    }
    source.push_str("];\n");
    let output = Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR")).join(output);
    fs::write(output, source).expect("write bundle");
}

fn git_commit() -> Option<String> {
    if !is_project_checkout() {
        return None;
    }

    let output = git_command()
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let commit = String::from_utf8(output.stdout).ok()?;
    let commit = commit.trim();
    (!commit.is_empty()).then(|| commit.to_owned())
}

fn track_git_metadata() {
    if !is_project_checkout() {
        return;
    }

    track_git_path("HEAD");
    track_git_path("packed-refs");

    if let Some(reference) = git_output(&["symbolic-ref", "-q", "HEAD"]) {
        track_git_path(reference.trim());
    }
}

fn track_git_path(path: &str) {
    if let Some(path) = git_output(&["rev-parse", "--git-path", path]) {
        let path = PathBuf::from(path.trim());
        if path.exists() {
            println!("cargo::rerun-if-changed={}", path.display());
        }
    }
}

fn is_project_checkout() -> bool {
    let Some(root) = git_output(&["rev-parse", "--show-toplevel"]) else {
        return false;
    };
    let Ok(root) = PathBuf::from(root.trim()).canonicalize() else {
        return false;
    };
    let Ok(workspace) = workspace_root().canonicalize() else {
        return false;
    };
    root == workspace
}

fn git_output(arguments: &[&str]) -> Option<String> {
    let output = git_command().args(arguments).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).ok())
        .flatten()
}

fn git_command() -> Command {
    let mut command = Command::new("git");
    command.current_dir(workspace_root());
    command
}
