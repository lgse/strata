// SPDX-License-Identifier: MIT

use gio::glib;

const GVFS_BRACKETED_SCHEMES: [&str; 3] = ["mtp", "gphoto2", "obex"];
pub(crate) const GVFS_PLACEHOLDER_HOST: &str = "strata-gvfs-host.invalid";

/// Byte span `(start, end)` of the authority's host component in a `scheme://` URI.
pub(crate) fn authority_host_span(uri: &str) -> Option<(usize, usize)> {
    let scheme_end = uri.find("://")?;
    let auth_start = scheme_end + 3;
    let auth_end = uri[auth_start..]
        .find(['/', '?', '#'])
        .map_or(uri.len(), |offset| auth_start + offset);
    let authority = &uri[auth_start..auth_end];
    let hostport_offset = authority.rfind('@').map_or(0, |at| at + 1);
    let hostport_start = auth_start + hostport_offset;
    let hostport = &uri[hostport_start..auth_end];
    if hostport.is_empty() {
        return None;
    }
    if let Some(after_open) = hostport.strip_prefix('[') {
        let close_offset = after_open.find(']')?;
        let close_len = close_offset + 2;
        let rest = &hostport[close_len..];
        if !rest.is_empty() && !rest.starts_with(':') {
            return None;
        }
        Some((hostport_start, hostport_start + close_len))
    } else {
        let host_len = hostport.find(':').unwrap_or(hostport.len());
        (host_len > 0).then_some((hostport_start, hostport_start + host_len))
    }
}

/// Host text (authority minus user-info and port) of a `scheme://` URI, verbatim.
pub fn authority_host_text(uri: &str) -> Option<&str> {
    let (start, end) = authority_host_span(uri)?;
    Some(&uri[start..end])
}

/// Replaces the authority host in `rendered` with `input`'s verbatim host when both exist.
/// Keeps GVfs bracketed device hosts (`[usb:001,002]`) and non-ASCII hosts intact instead of
/// placeholder or IDNA-encoded forms.
pub fn restore_authority_host(input: &str, mut rendered: String) -> String {
    let Some(raw_host) = authority_host_text(input) else {
        return rendered;
    };
    let Some((start, end)) = authority_host_span(&rendered) else {
        return rendered;
    };
    if &rendered[start..end] != raw_host {
        rendered.replace_range(start..end, raw_host);
    }
    rendered
}

pub fn format_gio_uri_preserving_host(
    input: &str,
    uri: &glib::Uri,
    hide: glib::UriHideFlags,
) -> String {
    restore_authority_host(input, uri.to_string_partial(hide).to_string())
}

/// Returns the parsed host, restoring the original bracketed GVfs host when `parse_gio_uri`
/// substituted the internal placeholder.
pub fn uri_host(input: &str, parsed: &glib::Uri) -> Option<String> {
    let host = parsed.host().filter(|host| !host.is_empty())?;
    if host.as_str() == GVFS_PLACEHOLDER_HOST
        && let Some(raw_host) = authority_host_text(input)
    {
        return Some(raw_host.to_owned());
    }
    Some(host.to_string())
}

fn gvfs_bracketed_host_span(uri: &str) -> Option<(usize, usize)> {
    let scheme_end = uri.find("://")?;
    let scheme = &uri[..scheme_end];
    if !GVFS_BRACKETED_SCHEMES
        .iter()
        .any(|candidate| scheme.eq_ignore_ascii_case(candidate))
    {
        return None;
    }
    let (start, end) = authority_host_span(uri)?;
    let host = &uri[start..end];
    let inner = host.strip_prefix('[')?.strip_suffix(']')?;
    let valid = !inner.is_empty()
        && inner.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b':' | b',' | b'-' | b'_' | b'.')
        });
    valid.then_some((start, end))
}

/// Parses `input` with `glib::Uri::parse`, accepting GVfs bracketed device hosts (such as
/// `mtp://[usb:001,002]/`) that GLib rejects as invalid IPv6 literals.
pub fn parse_gio_uri(input: &str, flags: glib::UriFlags) -> Result<glib::Uri, glib::Error> {
    match glib::Uri::parse(input, flags) {
        Ok(uri) => Ok(uri),
        Err(error) if error.matches(glib::UriError::BadHost) => {
            let Some((start, end)) = gvfs_bracketed_host_span(input) else {
                return Err(error);
            };
            let mut rewritten =
                String::with_capacity(input.len() - (end - start) + GVFS_PLACEHOLDER_HOST.len());
            rewritten.push_str(&input[..start]);
            rewritten.push_str(GVFS_PLACEHOLDER_HOST);
            rewritten.push_str(&input[end..]);
            glib::Uri::parse(&rewritten, flags)
        }
        Err(error) => Err(error),
    }
}
