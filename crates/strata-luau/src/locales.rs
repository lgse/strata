// SPDX-License-Identifier: MIT

//! Reads the translations a plugin ships in its `locales/` directory.

use std::{fs, io::Read as _, path::Path};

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
