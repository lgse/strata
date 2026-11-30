// SPDX-License-Identifier: MIT

use std::borrow::Cow;

/// Non-credential GVfs device schemes whose authority may use bracketed host
/// identifiers (such as `gphoto2://[usb:001,003]/`, `mtp://[usb:001,002]/`,
/// `afc://[usb:001,004]/`, or `obex://[AA:BB:CC:DD:EE:FF]/`) that GLib's
/// RFC 3986 URI parser rejects as invalid IPv6 literals or ports.
const BRACKETED_DEVICE_SCHEMES: &[&str] = &["gphoto2", "mtp", "afc", "obex"];
const PLACEHOLDER_HOST: &str = "strata-bracketed-device";

pub struct BracketedDeviceUri<'a> {
    pub scheme: &'a str,
    pub authority: &'a str,
    pub tail: &'a str,
}

impl<'a> BracketedDeviceUri<'a> {
    /// Splits `uri` when it uses a non-credential GVfs device scheme with a raw
    /// (`[...]`) or percent-encoded (`%5B...%5D`) bracketed host and no user-info.
    pub fn parse(uri: &'a str) -> Option<Self> {
        let (scheme, rest) = uri.split_once("://")?;
        if !BRACKETED_DEVICE_SCHEMES
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
        {
            return None;
        }
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let inner = bracketed_inner(authority)?;
        if inner.is_empty() || !is_valid_bracketed_inner(inner) {
            return None;
        }
        Some(Self {
            scheme,
            authority,
            tail: &rest[authority_end..],
        })
    }

    pub fn with_placeholder_host(&self) -> String {
        format!("{}://{PLACEHOLDER_HOST}{}", self.scheme, self.tail)
    }

    /// Placeholder URI guaranteed to have a path separator after the host, so
    /// GLib's fallback `GDummyFile` joins children and relative paths cleanly.
    pub fn with_placeholder_base(&self) -> String {
        if self.tail.is_empty() {
            format!("{}://{PLACEHOLDER_HOST}/", self.scheme)
        } else {
            self.with_placeholder_host()
        }
    }

    pub fn with_placeholder_root_prefix(&self) -> String {
        format!("{}://{PLACEHOLDER_HOST}", self.scheme)
    }

    pub fn same_device(&self, other: &Self) -> bool {
        self.scheme.eq_ignore_ascii_case(other.scheme)
            && self.decoded_host() == other.decoded_host()
    }

    pub fn restore_authority(&self, serialized: String) -> String {
        let Some(scheme_end) = serialized.find("://") else {
            return serialized;
        };
        let host_start = scheme_end + 3;
        let Some(after) = serialized[host_start..].strip_prefix(PLACEHOLDER_HOST) else {
            return serialized;
        };
        let mut restored = String::with_capacity(host_start + self.authority.len() + after.len());
        restored.push_str(&serialized[..host_start]);
        restored.push_str(self.authority);
        restored.push_str(after);
        restored
    }

    pub fn decoded_host(&self) -> Cow<'a, str> {
        gio::glib::Uri::unescape_bytes(self.authority, None)
            .map_or(Cow::Borrowed(self.authority), |bytes| {
                Cow::Owned(String::from_utf8_lossy(&bytes).into_owned())
            })
    }
}

fn bracketed_inner(authority: &str) -> Option<&str> {
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.strip_suffix(']');
    }
    let bytes = authority.as_bytes();
    if bytes.len() >= 6
        && bytes[..3].eq_ignore_ascii_case(b"%5B")
        && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b"%5D")
    {
        return Some(&authority[3..authority.len() - 3]);
    }
    None
}

fn is_valid_bracketed_inner(inner: &str) -> bool {
    let bytes = inner.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte <= 0x20
            || byte == 0x7f
            || matches!(byte, b'[' | b']' | b'@' | b'/' | b'?' | b'#' | b'\\')
        {
            return false;
        }
        if byte == b'%' {
            let valid_hex = index + 2 < bytes.len()
                && bytes[index + 1].is_ascii_hexdigit()
                && bytes[index + 2].is_ascii_hexdigit();
            if !valid_hex {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}
