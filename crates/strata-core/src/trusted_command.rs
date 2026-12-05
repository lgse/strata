// SPDX-License-Identifier: MIT

use std::{
    fs::{self, Metadata},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    process::Command,
};

// NixOS setuid wrappers must take precedence over store symlinks.
pub const SEARCH_ROOTS: &[&str] = &[
    "/run/wrappers/bin",
    "/usr/bin",
    "/usr/sbin",
    "/bin",
    "/sbin",
    "/run/current-system/sw/bin",
    "/run/current-system/profile/bin",
];

// NixOS wrappers are regular files, not store symlinks.
pub const TRUST_ROOTS: &[&str] = &[
    "/usr/bin",
    "/usr/sbin",
    "/bin",
    "/sbin",
    "/run/wrappers/bin",
    "/nix/store",
    "/gnu/store",
];

const PER_USER_PROFILES_ROOT: &str = "/etc/profiles/per-user";

const CONFIGURED_SEARCH_PATH: &str = match option_env!("STRATA_TRUSTED_COMMAND_PATH") {
    Some(path) => path,
    None => "",
};

#[cfg(test)]
mod tests;

pub fn resolve(name: &str) -> Result<PathBuf, String> {
    resolve_system(name, false)
}

pub fn resolve_unprivileged(name: &str) -> Result<PathBuf, String> {
    resolve_system(name, true)
}

fn resolve_system(name: &str, unprivileged: bool) -> Result<PathBuf, String> {
    let trust: Vec<&Path> = TRUST_ROOTS.iter().copied().map(Path::new).collect();
    let search = system_search_roots(&trust);
    let search: Vec<&Path> = search.iter().map(PathBuf::as_path).collect();
    resolve_matching(name, &search, &trust, unprivileged)
}

pub fn resolve_installed(name: &str) -> Result<PathBuf, String> {
    let trust: Vec<&Path> = TRUST_ROOTS.iter().copied().map(Path::new).collect();
    let search = system_search_roots(&trust);
    let search: Vec<&Path> = search.iter().map(PathBuf::as_path).collect();
    resolve_in(name, &search, &trust).or_else(|error| {
        resolve_owned_in(name, &search, Path::new("/"), |metadata| {
            metadata.uid() == 0
        })
        .ok_or(error)
    })
}

fn system_search_roots(trust_roots: &[&Path]) -> Vec<PathBuf> {
    let per_user = per_user_profile_bin(
        Path::new(PER_USER_PROFILES_ROOT),
        effective_username().as_deref(),
    );
    search_roots(
        SEARCH_ROOTS,
        CONFIGURED_SEARCH_PATH,
        per_user.as_deref(),
        trust_roots,
    )
}

fn per_user_profile_bin(profiles_root: &Path, username: Option<&str>) -> Option<PathBuf> {
    let username = username.filter(|name| is_single_basename(name))?;
    Some(profiles_root.join(username).join("bin"))
}

fn effective_username() -> Option<String> {
    username_for_uid(rustix::process::geteuid().as_raw())
}

#[expect(unsafe_code, reason = "rustix has no getpwuid_r wrapper")]
fn username_for_uid(uid: u32) -> Option<String> {
    use std::{ffi::CStr, mem::MaybeUninit, ptr};

    const INITIAL_BUF_LEN: usize = 1024;
    const MAX_BUF_LEN: usize = 64 * 1024;

    let mut pwd = MaybeUninit::<libc::passwd>::zeroed();
    let mut buf = vec![0u8; INITIAL_BUF_LEN];
    let mut result = ptr::null_mut();

    loop {
        // SAFETY: `pwd` and `buf` are valid writable buffers for the duration of the call,
        // and `result` receives either a pointer to `pwd` or null.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                pwd.as_mut_ptr(),
                buf.as_mut_ptr().cast::<libc::c_char>(),
                buf.len(),
                &mut result,
            )
        };
        if rc == 0 {
            break;
        }
        if rc != libc::ERANGE || buf.len() >= MAX_BUF_LEN {
            return None;
        }
        buf.resize((buf.len() * 2).min(MAX_BUF_LEN), 0);
    }

    if result.is_null() {
        return None;
    }
    // SAFETY: `getpwuid_r` returned 0 with non-null `result` pointing to initialized `pwd`.
    let name_ptr = unsafe { (*result).pw_name };
    if name_ptr.is_null() {
        return None;
    }
    // SAFETY: `pw_name` is a NUL-terminated string backed by `buf`, which is still alive.
    let name = unsafe { CStr::from_ptr(name_ptr) };
    name.to_str().ok().map(str::to_owned)
}

fn resolve_owned_in(
    name: &str,
    search_roots: &[&Path],
    top: &Path,
    trusted_owner: impl Fn(&Metadata) -> bool,
) -> Option<PathBuf> {
    if !is_single_basename(name) {
        return None;
    }
    search_roots
        .iter()
        .map(|dir| dir.join(name))
        .filter(|candidate| candidate.is_file())
        .filter_map(|candidate| candidate.canonicalize().ok())
        .find(|target| owned_up_to(target, top, &trusted_owner))
}

fn owned_up_to(path: &Path, top: &Path, trusted_owner: impl Fn(&Metadata) -> bool) -> bool {
    path.starts_with(top)
        && path
            .ancestors()
            .take_while(|ancestor| ancestor.starts_with(top))
            .all(|ancestor| {
                fs::metadata(ancestor)
                    .is_ok_and(|metadata| trusted_owner(&metadata) && metadata.mode() & 0o022 == 0)
            })
}

fn search_roots(
    fixed: &[&str],
    configured: &str,
    per_user_bin: Option<&Path>,
    trust_roots: &[&Path],
) -> Vec<PathBuf> {
    fixed
        .iter()
        .map(PathBuf::from)
        .chain(
            configured
                .split(':')
                .map(Path::new)
                .filter(|directory| directory.is_absolute())
                .filter(|directory| {
                    directory
                        .canonicalize()
                        .is_ok_and(|canonical| sits_under(&canonical, trust_roots))
                })
                .map(Path::to_path_buf),
        )
        .chain(per_user_bin.map(Path::to_path_buf))
        .collect()
}

pub fn command(name: &str) -> Result<Command, String> {
    Ok(Command::new(resolve(name)?))
}

pub fn resolve_in(
    name: &str,
    search_roots: &[&Path],
    trust_roots: &[&Path],
) -> Result<PathBuf, String> {
    resolve_matching(name, search_roots, trust_roots, false)
}

fn resolve_matching(
    name: &str,
    search_roots: &[&Path],
    trust_roots: &[&Path],
    unprivileged: bool,
) -> Result<PathBuf, String> {
    if !is_single_basename(name) {
        return Err("helper name must be a single basename".to_owned());
    }

    for dir in search_roots {
        let candidate = dir.join(name);
        if !candidate.is_file() {
            continue;
        }
        let Ok(canonical) = candidate.canonicalize() else {
            continue;
        };
        let mode_allowed = !unprivileged
            || fs::metadata(&canonical).is_ok_and(|metadata| metadata.mode() & 0o6000 == 0);
        if mode_allowed && sits_under(&canonical, trust_roots) {
            // Preserve argv0 for multicall binaries and profile wrappers.
            return Ok(found_path(candidate));
        }
    }

    Err(format!(
        "{name} was not found in a trusted system directory"
    ))
}

fn is_single_basename(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || name.contains('\0') {
        return false;
    }
    matches!(
        Path::new(name).components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(part)] if *part == name
    )
}

fn sits_under(canonical: &Path, trust_roots: &[&Path]) -> bool {
    trust_roots.iter().any(|root| {
        let root = match root.canonicalize() {
            Ok(path) => path,
            Err(_) if root.is_absolute() => (*root).to_path_buf(),
            Err(_) => return false,
        };
        canonical.starts_with(root)
    })
}

fn found_path(candidate: PathBuf) -> PathBuf {
    if candidate.is_absolute() {
        candidate
    } else {
        std::path::absolute(&candidate).unwrap_or(candidate)
    }
}
