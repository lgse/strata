// SPDX-License-Identifier: MIT

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::metadata::{MAX_METADATA_BYTES, display_text};

/// What a Windows program or library says about itself. Nothing here comes from running it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableMetadata {
    pub pe32_plus: bool,
    pub machine: u16,
    pub subsystem: u16,
    pub dll: bool,
    /// Link time in Unix seconds.
    pub built: Option<i64>,
    pub product_name: Option<String>,
    pub file_description: Option<String>,
    pub file_version: Option<String>,
    pub company_name: Option<String>,
}

impl ExecutableMetadata {
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_METADATA_BYTES {
            return Err("Executable metadata exceeds the size limit".into());
        }
        let mut metadata: Self =
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        for text in [
            &mut metadata.product_name,
            &mut metadata.file_description,
            &mut metadata.file_version,
            &mut metadata.company_name,
        ] {
            *text = text.as_deref().and_then(display_text);
        }
        Ok(metadata)
    }

    pub fn format(&self) -> &'static str {
        if self.pe32_plus { "PE32+" } else { "PE32" }
    }

    pub fn architecture(&self) -> String {
        match self.machine {
            0x014c => "x86".into(),
            0x8664 => "x86-64".into(),
            0xaa64 => "ARM64".into(),
            0x01c0 | 0x01c2 | 0x01c4 => "ARM".into(),
            0x0200 => "Itanium".into(),
            0x5032 => "RISC-V 32".into(),
            0x5064 => "RISC-V 64".into(),
            other => format!("0x{other:04x}"),
        }
    }
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|extension| {
        extensions
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Names a Windows program, whose icon stands for it.
pub fn is_program(path: &Path) -> bool {
    has_extension(path, &["exe"])
}

/// Names a file whose details [`ExecutableMetadata`] can describe.
pub fn is_portable_executable(path: &Path) -> bool {
    has_extension(path, &["exe", "dll"])
}

#[cfg(test)]
mod tests;
