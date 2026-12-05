// SPDX-License-Identifier: MIT

use std::{
    ffi::OsString,
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

#[cfg(test)]
mod tests;

const PATH_VARIABLE: &str = "STRATA_SANDBOX_PATH";
const ROOT_VARIABLE: &str = "STRATA_SANDBOX_ROOT";
pub(super) const PRLIMIT_VARIABLE: &str = "STRATA_SANDBOX_PRLIMIT";
const GDK_PIXBUF_MODULE_FILE_VARIABLE: &str = "STRATA_SANDBOX_GDK_PIXBUF_MODULE_FILE";

const DEFAULT_PATH: &str = "/usr/bin";
const DEFAULT_ROOT: &str = "/usr";
const DEFAULT_PRLIMIT: &str = "/usr/bin/prlimit";

const STORE_ROOTS: &[&str] = &["/nix/store", "/gnu/store"];
const ALLOWED_RUNTIME_ROOTS: &[&str] = &["/usr", "/nix/store", "/gnu/store"];

/// External helpers executed by name inside the preview sandbox.
const WORKER_TOOLS: &[&str] = &[
    "ffmpeg",
    "ffprobe",
    "ffmpegthumbnailer",
    "magick",
    "convert",
    "dcraw",
    "simple_dcraw",
    "raw-identify",
    "unsquashfs",
    "fc-list",
];

#[derive(Debug, Clone, Copy, Default)]
struct BuildConfig<'a> {
    path: Option<&'a str>,
    root: Option<&'a str>,
    prlimit: Option<&'a str>,
    gdk_pixbuf_module_file: Option<&'a str>,
}

impl BuildConfig<'static> {
    fn embedded() -> Self {
        Self {
            path: option_env!("STRATA_SANDBOX_PATH"),
            root: option_env!("STRATA_SANDBOX_ROOT"),
            prlimit: option_env!("STRATA_SANDBOX_PRLIMIT"),
            gdk_pixbuf_module_file: option_env!("STRATA_SANDBOX_GDK_PIXBUF_MODULE_FILE"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    pub(crate) path: String,
    pub(crate) root: String,
    pub prlimit: String,
    pub(crate) gdk_pixbuf_module_file: Option<String>,
}

impl Runtime {
    #[cfg(test)]
    fn embedded() -> Self {
        let build = BuildConfig::embedded();
        Self {
            path: build.path.unwrap_or(DEFAULT_PATH).to_owned(),
            root: build.root.unwrap_or(DEFAULT_ROOT).to_owned(),
            prlimit: build.prlimit.unwrap_or(DEFAULT_PRLIMIT).to_owned(),
            gdk_pixbuf_module_file: build.gdk_pixbuf_module_file.map(str::to_owned),
        }
    }

    pub fn tool_directories(&self) -> impl Iterator<Item = &Path> {
        self.path
            .split(':')
            .filter(|directory| !directory.is_empty())
            .map(Path::new)
    }
}

pub fn current() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let executable = std::env::current_exe()
            .ok()
            .map(|path| path.canonicalize().unwrap_or(path));
        resolve(
            BuildConfig::embedded(),
            |name| std::env::var_os(name),
            executable.as_deref(),
            resolve_host_tool,
        )
    })
}

fn resolve_host_tool(name: &str) -> Option<PathBuf> {
    crate::trusted_command::resolve(name)
        .ok()
        .and_then(|path| path.canonicalize().ok())
}

fn resolve(
    build: BuildConfig<'_>,
    lookup: impl Fn(&str) -> Option<OsString>,
    executable: Option<&Path>,
    resolve_tool: impl Fn(&str) -> Option<PathBuf>,
) -> Runtime {
    let launch_root = override_value(&lookup, ROOT_VARIABLE, is_allowed_root);
    let launch_path = override_value(&lookup, PATH_VARIABLE, is_search_path);
    let launch_prlimit = override_value(&lookup, PRLIMIT_VARIABLE, is_plain_absolute_path);
    let launch_loaders = override_value(
        &lookup,
        GDK_PIXBUF_MODULE_FILE_VARIABLE,
        is_plain_absolute_path,
    );

    let inferred_store = if launch_root.is_none() && build.root.is_none() {
        executable.and_then(store_prefix)
    } else {
        None
    };

    let root = launch_root
        .or_else(|| build.root.map(str::to_owned))
        .or_else(|| inferred_store.map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_ROOT.to_owned());

    let path = launch_path
        .or_else(|| build.path.map(str::to_owned))
        .or_else(|| inferred_store.and_then(|store| inferred_tool_path(store, &resolve_tool)))
        .unwrap_or_else(|| DEFAULT_PATH.to_owned());

    let prlimit = launch_prlimit
        .or_else(|| build.prlimit.map(str::to_owned))
        .or_else(|| {
            inferred_store.and_then(|store| inferred_store_tool(store, "prlimit", &resolve_tool))
        })
        .unwrap_or_else(|| DEFAULT_PRLIMIT.to_owned());

    let gdk_pixbuf_module_file =
        launch_loaders.or_else(|| build.gdk_pixbuf_module_file.map(str::to_owned));

    Runtime {
        path,
        root,
        prlimit,
        gdk_pixbuf_module_file,
    }
}

fn store_prefix(path: &Path) -> Option<&'static str> {
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::RootDir)) {
        return None;
    }
    let root = match (components.next(), components.next()) {
        (Some(Component::Normal(first)), Some(Component::Normal(second)))
            if first == "nix" && second == "store" =>
        {
            STORE_ROOTS[0]
        }
        (Some(Component::Normal(first)), Some(Component::Normal(second)))
            if first == "gnu" && second == "store" =>
        {
            STORE_ROOTS[1]
        }
        _ => return None,
    };
    let mut has_entry = false;
    for component in components {
        match component {
            Component::Normal(_) => has_entry = true,
            _ => return None,
        }
    }
    has_entry.then_some(root)
}

fn inferred_store_tool(
    store_root: &str,
    name: &str,
    resolve_tool: &impl Fn(&str) -> Option<PathBuf>,
) -> Option<String> {
    let path = resolve_tool(name)?;
    if store_prefix(&path) != Some(store_root) {
        return None;
    }
    let value = path.to_str()?;
    is_plain_absolute_path(value).then(|| value.to_owned())
}

fn inferred_tool_path(
    store_root: &str,
    resolve_tool: &impl Fn(&str) -> Option<PathBuf>,
) -> Option<String> {
    let mut directories = Vec::new();
    for tool in WORKER_TOOLS {
        let Some(executable) = resolve_tool(tool) else {
            continue;
        };
        if store_prefix(&executable) != Some(store_root) {
            continue;
        }
        let Some(directory) = executable.parent().and_then(Path::to_str) else {
            continue;
        };
        if is_plain_absolute_path(directory)
            && !directory.contains(':')
            && Path::new(directory).starts_with(store_root)
            && !directories.iter().any(|existing| existing == directory)
        {
            directories.push(directory.to_owned());
        }
    }
    (!directories.is_empty()).then(|| directories.join(":"))
}

fn override_value(
    lookup: &impl Fn(&str) -> Option<OsString>,
    variable: &str,
    accepts: fn(&str) -> bool,
) -> Option<String> {
    let value = lookup(variable)?;
    match value.into_string() {
        Ok(value) if accepts(&value) => Some(value),
        Ok(value) => {
            tracing::warn!(
                variable,
                value,
                "ignoring an invalid launch-time sandbox override"
            );
            None
        }
        Err(_) => {
            tracing::warn!(
                variable,
                "ignoring a launch-time sandbox override that is not valid UTF-8"
            );
            None
        }
    }
}

fn is_search_path(value: &str) -> bool {
    !value.is_empty() && value.split(':').all(is_plain_absolute_path)
}

fn is_allowed_root(value: &str) -> bool {
    is_plain_absolute_path(value)
        && ALLOWED_RUNTIME_ROOTS
            .iter()
            .any(|allowed| Path::new(value).starts_with(allowed))
}

/// Absolute, with no `..` component that could escape the root prefix check.
fn is_plain_absolute_path(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && !value.contains('\0')
        && path
            .components()
            .all(|component| matches!(component, Component::RootDir | Component::Normal(_)))
}
