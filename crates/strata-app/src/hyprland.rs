// SPDX-License-Identifier: MIT

//! Hyprland's IPC sockets: one request at a time, and the event stream.

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(test)]
mod tests;

const REQUEST_SOCKET: &str = ".socket.sock";
const EVENT_SOCKET: &str = ".socket2.sock";
const MAX_OPTION_BYTES: u64 = 8192;

/// The running instance's request socket, or `None` outside Hyprland.
pub(crate) fn request_socket() -> Option<PathBuf> {
    instance_socket(REQUEST_SOCKET)
}

/// The running instance's event socket, or `None` outside Hyprland.
pub(crate) fn event_socket() -> Option<PathBuf> {
    instance_socket(EVENT_SOCKET)
}

fn instance_socket(name: &str) -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    named_socket(Path::new(&runtime), &signature, name)
}

#[cfg(test)]
pub(crate) fn socket_path(runtime: &Path, signature: &str) -> Option<PathBuf> {
    named_socket(runtime, signature, REQUEST_SOCKET)
}

fn named_socket(runtime: &Path, signature: &str, name: &str) -> Option<PathBuf> {
    let valid = is_instance_signature(signature) && runtime.is_absolute();
    valid.then(|| runtime.join("hypr").join(signature).join(name))
}

/// A Hyprland instance signature: a path component of letters, digits, `_` and `-` only.
fn is_instance_signature(signature: &str) -> bool {
    !signature.is_empty()
        && signature
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Sends `command` and reads the whole reply, or `None` when it fails or is over the limit.
pub(crate) fn request(
    socket: &Path,
    command: &[u8],
    max_reply_bytes: u64,
    timeout: Duration,
) -> Option<Vec<u8>> {
    let mut stream = UnixStream::connect(socket).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    stream.write_all(command).ok()?;
    let mut reply = Vec::new();
    stream
        .take(max_reply_bytes + 1)
        .read_to_end(&mut reply)
        .ok()?;
    (reply.len() as u64 <= max_reply_bytes).then_some(reply)
}

/// The window corner radius in effect, whichever of the theme, the user's config, or a toggle
/// set it.
pub(crate) fn window_rounding(socket: &Path, timeout: Duration) -> Option<u32> {
    let reply = request(
        socket,
        b"j/getoption decoration:rounding",
        MAX_OPTION_BYTES,
        timeout,
    )?;
    let option: serde_json::Value = serde_json::from_slice(&reply).ok()?;
    u32::try_from(option.get("int")?.as_u64()?).ok()
}

/// Calls `reloaded` for each config reload on `events` until the stream ends. Hyprland
/// announces a reload once the new values are in effect.
pub(crate) fn for_each_reload(events: UnixStream, mut reloaded: impl FnMut()) {
    let mut events = BufReader::new(events);
    // Window titles pass through here too, so a line need not be UTF-8.
    let mut line = Vec::new();
    while events
        .read_until(b'\n', &mut line)
        .is_ok_and(|read| read > 0)
    {
        if line.starts_with(b"configreloaded>>") {
            reloaded();
        }
        line.clear();
    }
}
