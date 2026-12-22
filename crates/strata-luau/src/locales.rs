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
///
/// A symbolic link is never followed, whether it is `locales` or a file in it: it could lead
/// out of the plugin's directory, which the plugin's scripts may not leave either, and
/// `strata.i18n.tr` would then read the file it names.
pub(crate) fn read(plugin_dir: &Path) -> ExtraMessages {
    let mut messages = ExtraMessages::default();
    let directory = plugin_dir.join(LOCALES_DIR);
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            tracing::warn!(
                path = %directory.display(),
                "ignored plugin translations that are not a directory"
            );
            return messages;
        }
        Err(_) => return messages,
    }
    let Ok(entries) = fs::read_dir(&directory) else {
        return messages;
    };
    let mut files = entries.filter_map(Result::ok).filter_map(|entry| {
        let locale = locale_of_file(entry.file_name().to_str()?)?.to_owned();
        Some((locale, entry))
    });
    for (locale, entry) in files.by_ref().take(MAX_LOCALE_FILES) {
        let added = read_bounded(&entry).and_then(|json| messages.insert(&locale, &json));
        if let Err(error) = added {
            tracing::warn!(path = %entry.path().display(), %error, "ignored a plugin translation file");
        }
    }
    if files.next().is_some() {
        tracing::warn!(
            path = %directory.display(),
            "ignored the plugin translation files beyond the first {MAX_LOCALE_FILES}"
        );
    }
    messages
}

/// Every file in `locales/` that [`read`] would leave out, for `strata --check-plugin`.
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
    ExtraMessages::default().insert(locale, &read_bounded(file)?)
}

fn read_bounded(entry: &fs::DirEntry) -> Result<Vec<u8>, String> {
    // Opening a FIFO would block, so the kind is checked first, without following a link.
    if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
        return Err("not a regular file".to_owned());
    }
    let mut json = Vec::new();
    fs::File::open(entry.path())
        .and_then(|file| {
            file.take(MAX_LOCALE_FILE_BYTES as u64 + 1)
                .read_to_end(&mut json)
        })
        .map_err(|error| error.to_string())?;
    Ok(json)
}

#[cfg(test)]
mod tests;
