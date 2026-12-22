// SPDX-License-Identifier: MIT

//! Reads the translations a plugin ships in its `locales/` directory.

use std::{
    fs::{self, DirEntry},
    io::{ErrorKind, Read as _},
    path::Path,
};

use strata_plugin_ir::{
    ExtraMessages, LOCALES_DIR, MAX_LOCALE_FILE_BYTES, MAX_LOCALE_FILES, locale_of_file,
};

/// A file that cannot be used is logged and left out: the plugin still loads, and shows its
/// text in English.
pub(crate) fn read(plugin_dir: &Path) -> ExtraMessages {
    let mut messages = ExtraMessages::default();
    let Ok(entries) = fs::read_dir(plugin_dir.join(LOCALES_DIR)) else {
        return messages;
    };
    for entry in entries.filter_map(Result::ok).take(MAX_LOCALE_FILES) {
        let name = entry.file_name();
        let Some(locale) = name.to_str().and_then(locale_of_file) else {
            continue;
        };
        let path = entry.path();
        let added = read_bounded(&path).and_then(|json| messages.insert(locale, &json));
        if let Err(error) = added {
            tracing::warn!(path = %path.display(), %error, "ignored a plugin translation file");
        }
    }
    messages
}

/// Every file in `locales/` that [`read`] would leave out, for `strata --check-plugin`. A link is
/// one here, since the directory may come from an untrusted pull request.
pub(crate) fn problems(plugin_dir: &Path) -> Vec<String> {
    let locales = plugin_dir.join(LOCALES_DIR);
    match fs::symlink_metadata(&locales) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return vec![format!("{LOCALES_DIR} is not a directory")],
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(error) => return vec![format!("{LOCALES_DIR}: {error}")],
    }
    let entries = match fs::read_dir(&locales) {
        Ok(entries) => entries,
        Err(error) => return vec![format!("{LOCALES_DIR}: {error}")],
    };
    let mut files: Vec<DirEntry> = entries.filter_map(Result::ok).collect();
    files.sort_by_key(DirEntry::file_name);
    let mut problems = Vec::new();
    if files.len() > MAX_LOCALE_FILES {
        problems.push(format!("{LOCALES_DIR}: more than {MAX_LOCALE_FILES} files"));
    }
    for file in files.iter().take(MAX_LOCALE_FILES) {
        if let Err(problem) = check(file) {
            let name = file.file_name();
            problems.push(format!("{LOCALES_DIR}/{}: {problem}", name.display()));
        }
    }
    problems
}

fn check(file: &DirEntry) -> Result<(), String> {
    let name = file.file_name();
    let locale = name
        .to_str()
        .and_then(locale_of_file)
        .ok_or("not named <language>.json")?;
    if !file.file_type().is_ok_and(|kind| kind.is_file()) {
        return Err("not a regular file".to_owned());
    }
    ExtraMessages::default().insert(locale, &read_bounded(&file.path())?)
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    // Opening a FIFO would block, so the kind is checked first.
    if !path.is_file() {
        return Err("not a regular file".to_owned());
    }
    let mut json = Vec::new();
    fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_LOCALE_FILE_BYTES as u64 + 1)
                .read_to_end(&mut json)
        })
        .map_err(|error| error.to_string())?;
    Ok(json)
}

#[cfg(test)]
mod tests;
