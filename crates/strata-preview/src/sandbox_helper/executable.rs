// SPDX-License-Identifier: MIT
//! The icon and details a Windows program carries, read from its bytes alone.

mod icon;
mod pe;
mod version;

use std::{fs::File, io::BufReader, path::Path, time::SystemTime};

use pe::PortableExecutable;

use crate::sandbox::executable_metadata::ExecutableMetadata;

const RT_VERSION: u32 = 16;

fn open(input: &Path) -> Result<PortableExecutable<BufReader<File>>, String> {
    let file = File::open(input).map_err(|error| error.to_string())?;
    PortableExecutable::open(BufReader::new(file))
        .ok_or_else(|| "Not a Windows executable".to_owned())
}

pub(super) fn render(input: &Path, size: i32) -> Result<Vec<u8>, String> {
    icon::render(&mut open(input)?, size)
}

pub(super) fn metadata(input: &Path) -> Result<Vec<u8>, String> {
    let mut executable = open(input)?;
    let version = executable
        .resource(RT_VERSION, None)
        .map(|bytes| version::parse(&bytes))
        .unwrap_or_default();
    let metadata = ExecutableMetadata {
        pe32_plus: executable.pe32_plus,
        machine: executable.machine,
        subsystem: executable.subsystem,
        dll: executable.dll,
        built: link_time(&mut executable),
        product_name: version.product_name,
        file_description: version.file_description,
        file_version: version.file_version,
        company_name: version.company_name,
    };
    serde_json::to_vec(&metadata).map_err(|error| error.to_string())
}

/// Reproducible builds store a content hash in place of the time.
fn link_time(executable: &mut PortableExecutable<BufReader<File>>) -> Option<i64> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let stamp = executable.timestamp;
    (stamp != 0 && u64::from(stamp) <= now && !executable.is_reproducible())
        .then_some(i64::from(stamp))
}

#[cfg(test)]
mod tests;
