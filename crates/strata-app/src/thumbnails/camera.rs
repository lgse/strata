// SPDX-License-Identifier: MIT

use std::{io::Write, time::Duration};

use gio::prelude::*;
use strata_fs::adapters::gio_close;
use strata_preview::sandbox::Cancellation;

use super::kind::{self, Kind};

const MAX_ICON_BYTES: usize = 1024 * 1024;
const ICON_TIMEOUT: Duration = Duration::from_secs(15);
const CANCEL_POLL: Duration = Duration::from_millis(20);

pub(super) async fn render(uri: &str, cancellation: &Cancellation) -> Result<Vec<u8>, String> {
    if cancellation.is_cancelled() {
        return Err("Camera thumbnail cancelled".into());
    }
    let file = gio::File::for_uri(uri);
    let bytes = fetch_icon_bytes(&file, cancellation).await?;
    decode_in_sandbox(bytes, cancellation.clone()).await
}

async fn fetch_icon_bytes(
    file: &gio::File,
    cancellation: &Cancellation,
) -> Result<Vec<u8>, String> {
    glib::future_with_timeout(
        ICON_TIMEOUT,
        futures_lite::future::race(download_icon(file), wait_cancelled(cancellation)),
    )
    .await
    .map_err(|_| "Camera thumbnail timed out".to_owned())?
}

async fn wait_cancelled(cancellation: &Cancellation) -> Result<Vec<u8>, String> {
    loop {
        if cancellation.is_cancelled() {
            return Err("Camera thumbnail cancelled".to_owned());
        }
        glib::timeout_future(CANCEL_POLL).await;
    }
}

async fn download_icon(file: &gio::File) -> Result<Vec<u8>, String> {
    let info = file
        .query_info_future(
            "preview::icon",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
        .map_err(|error| error.to_string())?;
    let icon = info
        .attribute_object("preview::icon")
        .and_then(|object| object.downcast::<gio::LoadableIcon>().ok())
        .ok_or("The camera did not provide a thumbnail")?;
    let stream = gio_close::load_icon_stream(&icon)
        .await
        .map_err(|error| error.to_string())?;
    let bytes = read_icon(&*stream, MAX_ICON_BYTES).await?;
    stream
        .close_future(glib::Priority::DEFAULT)
        .await
        .map_err(|error| error.to_string())?;
    if bytes.is_empty() {
        return Err("The camera returned an empty thumbnail".into());
    }
    Ok(bytes)
}

async fn read_icon(stream: &impl IsA<gio::InputStream>, limit: usize) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    loop {
        let remaining = limit - output.len();
        let bytes = stream
            .read_bytes_future(8192.min(remaining + 1), glib::Priority::DEFAULT)
            .await
            .map_err(|error| error.to_string())?;
        if bytes.is_empty() {
            return Ok(output);
        }
        if bytes.len() > remaining {
            return Err("Camera thumbnail exceeds the size limit".into());
        }
        output.extend_from_slice(&bytes);
    }
}

async fn decode_in_sandbox(bytes: Vec<u8>, cancellation: Cancellation) -> Result<Vec<u8>, String> {
    // Camera preview icons are compressed, untrusted inputs too. Only the
    // sandbox's normalized PNG is decoded for display, never the raw icon bytes.
    gio::spawn_blocking(move || {
        if cancellation.is_cancelled() {
            return Err("Camera thumbnail cancelled".into());
        }
        let mut input = tempfile::Builder::new()
            .prefix("strata-camera-thumbnail-")
            .tempfile()
            .map_err(|error| error.to_string())?;
        input.write_all(&bytes).map_err(|error| error.to_string())?;
        kind::render(input.path(), Kind::Image, &cancellation).map(|thumbnail| thumbnail.png)
    })
    .await
    .map_err(|_| "Camera thumbnail worker failed".to_owned())?
}

#[cfg(test)]
mod tests;
