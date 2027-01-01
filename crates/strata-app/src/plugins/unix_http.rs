// SPDX-License-Identifier: MIT

//! Read-only HTTP/1.1 `GET` client over manifest-allowlisted Unix domain sockets.
//!
//! Fails closed without a bound policy. The leaf is opened with `O_PATH | O_NOFOLLOW` and
//! connected through `/proc/self/fd/<fd>`, so the inode that was checked is the one connected
//! to. One monotonic deadline covers connect, write and read; cancellation is polled in 50 ms
//! `poll(2)` slices. Headers, trailers and the body (4 MiB) are byte-capped.

use std::ffi::CString;
use std::fs;
use std::io;
use std::mem::{MaybeUninit, offset_of};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::time::{Duration, Instant};

use strata_luau::{HostError, HostResult, UnixHttpGetRequest, UnixHttpResponse};
use strata_plugin_ir::{
    MAX_UNIX_HTTP_BODY_BYTES, encode_unix_http_query, validate_unix_http_host,
    validate_unix_http_path, validate_unix_http_socket_path,
};
use strata_preview::sandbox::Cancellation;

use super::bridge::{UnixHttpPolicyContext, trim_incomplete_utf8_tail};

#[cfg(test)]
mod tests;

pub(crate) const DEFAULT_UNIX_HTTP_TIMEOUT_MS: u64 = 2_000;
pub(crate) const MAX_UNIX_HTTP_TIMEOUT_MS: u64 = 5_000;
pub(crate) const MAX_UNIX_HTTP_HEADER_BYTES: usize = 32 * 1024;
pub(crate) const MAX_UNIX_HTTP_HEADERS: usize = 64;
pub(crate) const MAX_UNIX_HTTP_TRAILER_BYTES: usize = 8 * 1024;
const MAX_CHUNK_LINE_BYTES: usize = 4 * 1024;
const MAX_INTERIM_RESPONSES: usize = 2;
const POLL_SLICE_MS: i32 = 50;
const READ_CHUNK_SIZE: usize = 16 * 1024;

pub(crate) fn execute_get(
    policy: Option<&UnixHttpPolicyContext>,
    req: &UnixHttpGetRequest,
    cancel: &Cancellation,
) -> HostResult<UnixHttpResponse> {
    let policy = policy.ok_or_else(|| {
        HostError::Denied("no active [unix_http] policy bound for plugin".to_owned())
    })?;
    let ValidRequest { host, query } = validate_request(policy, req)?;
    let timeout_ms = req
        .timeout_ms
        .unwrap_or(DEFAULT_UNIX_HTTP_TIMEOUT_MS)
        .clamp(1, MAX_UNIX_HTTP_TIMEOUT_MS);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);

    let sock = connect_unix_socket(&req.socket, deadline, cancel)?;
    let request_bytes = format!(
        "GET {}{query} HTTP/1.1\r\nHost: {host}\r\nAccept-Encoding: identity\r\nConnection: close\r\nUser-Agent: Strata-Plugin\r\n\r\n",
        req.path
    );
    write_all_nonblocking(sock.as_raw_fd(), request_bytes.as_bytes(), deadline, cancel)?;

    let mut reader = BufferedSocket::new(sock);
    let head = read_final_response_head(&mut reader, deadline, cancel)?;
    if matches!(head.status, 204 | 304) {
        return Ok(UnixHttpResponse {
            status: head.status,
            body: String::new(),
            truncated: false,
        });
    }

    let (mut body_bytes, truncated) = match head.framing {
        BodyFraming::Chunked => read_chunked_body(&mut reader, deadline, cancel)?,
        BodyFraming::ContentLength(len) => read_fixed_body(&mut reader, len, deadline, cancel)?,
        BodyFraming::CloseDelimited => read_to_eof_body(&mut reader, deadline, cancel)?,
    };
    if truncated {
        trim_incomplete_utf8_tail(&mut body_bytes);
    }
    Ok(UnixHttpResponse {
        status: head.status,
        body: String::from_utf8_lossy(&body_bytes).into_owned(),
        truncated,
    })
}

struct ValidRequest<'a> {
    host: &'a str,
    /// Percent-encoded `?k=v&...`, or empty.
    query: String,
}

/// The allowlist is matched against `path` alone; the query is appended only after that match.
fn validate_request<'a>(
    policy: &UnixHttpPolicyContext,
    req: &'a UnixHttpGetRequest,
) -> HostResult<ValidRequest<'a>> {
    validate_unix_http_socket_path(&req.socket).map_err(HostError::InvalidArgument)?;
    if !policy.allowed_sockets.iter().any(|s| s == &req.socket) {
        return Err(HostError::Denied(format!(
            "socket '{}' is not permitted by manifest [unix_http].allowed_sockets",
            req.socket
        )));
    }
    validate_unix_http_path(&req.path).map_err(HostError::InvalidArgument)?;
    if !policy.allowed_paths.iter().any(|p| p == &req.path) {
        return Err(HostError::Denied(format!(
            "path '{}' is not permitted by manifest [unix_http].allowed_paths",
            req.path
        )));
    }
    let query = encode_unix_http_query(&req.query).map_err(HostError::InvalidArgument)?;
    let host = req.host.as_deref().unwrap_or("localhost");
    validate_unix_http_host(host).map_err(HostError::InvalidArgument)?;
    Ok(ValidRequest { host, query })
}

fn connect_unix_socket(
    socket_path: &str,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<OwnedFd> {
    let path = Path::new(socket_path);
    let parent = path
        .parent()
        .ok_or_else(|| HostError::InvalidArgument("socket path has no parent".to_owned()))?;
    let leaf = path
        .file_name()
        .ok_or_else(|| HostError::InvalidArgument("socket path has no filename".to_owned()))?;

    let canon_parent = fs::canonicalize(parent).map_err(map_connect_io_error)?;
    let canon_full = canon_parent.join(leaf);
    let canon_str = canon_full
        .to_str()
        .ok_or_else(|| HostError::Denied("canonical socket path is not valid UTF-8".to_owned()))?;
    validate_unix_http_socket_path(canon_str).map_err(HostError::Denied)?;

    let parent_fd = open_directory_fd(&canon_parent)?;
    let leaf_fd = open_socket_leaf_fd(&parent_fd, leaf)?;
    assert_is_socket(&leaf_fd)?;

    let sock_fd = create_nonblocking_unix_socket()?;
    connect_via_proc_fd(&sock_fd, &leaf_fd, deadline, cancel)?;
    drop(leaf_fd);
    Ok(sock_fd)
}

#[expect(
    unsafe_code,
    reason = "O_DIRECTORY open(2) required for TOCTOU-free openat(2) socket validation"
)]
fn open_directory_fd(dir: &Path) -> HostResult<OwnedFd> {
    let c_dir = CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| HostError::InvalidArgument("socket parent path contains NUL".to_owned()))?;
    // SAFETY: `c_dir` is a valid NUL-terminated path and `O_RDONLY | O_DIRECTORY | O_CLOEXEC`
    // takes no mode argument.
    let raw = unsafe {
        libc::open(
            c_dir.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(map_errno(last_errno(), "opening socket parent directory"));
    }
    // SAFETY: `raw` is a newly opened valid file descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

#[expect(
    unsafe_code,
    reason = "O_PATH | O_NOFOLLOW openat(2) atomically rejects leaf symlinks"
)]
fn open_socket_leaf_fd(parent_fd: &OwnedFd, leaf: &std::ffi::OsStr) -> HostResult<OwnedFd> {
    let c_leaf = CString::new(leaf.as_bytes())
        .map_err(|_| HostError::InvalidArgument("socket filename contains NUL".to_owned()))?;
    // SAFETY: `parent_fd` is a valid open directory fd and `c_leaf` is NUL-terminated.
    let raw = unsafe {
        libc::openat(
            parent_fd.as_raw_fd(),
            c_leaf.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        let err = last_errno();
        if err == libc::ELOOP {
            return Err(HostError::Denied(
                "Unix socket leaf path must not be a symbolic link".to_owned(),
            ));
        }
        return Err(map_errno(err, "opening Unix socket path"));
    }
    // SAFETY: `raw` is a newly opened valid file descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

#[expect(
    unsafe_code,
    reason = "fstat(2) on O_PATH fd asserts target inode is S_IFSOCK"
)]
fn assert_is_socket(leaf_fd: &OwnedFd) -> HostResult<()> {
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `leaf_fd` is open and `st` points to writable `libc::stat` storage.
    let rc = unsafe { libc::fstat(leaf_fd.as_raw_fd(), st.as_mut_ptr()) };
    if rc < 0 {
        return Err(map_errno(last_errno(), "statting Unix socket"));
    }
    // SAFETY: `fstat` succeeded and initialized `st`.
    let st = unsafe { st.assume_init() };
    if (st.st_mode & libc::S_IFMT) != libc::S_IFSOCK {
        return Err(HostError::Denied(
            "target path is not a Unix domain socket".to_owned(),
        ));
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "socket(2) with SOCK_NONBLOCK | SOCK_CLOEXEC for non-blocking Unix connect"
)]
fn create_nonblocking_unix_socket() -> HostResult<OwnedFd> {
    // SAFETY: Standard Linux `socket(2)` syscall with constant flags.
    let raw = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if raw < 0 {
        return Err(map_errno(last_errno(), "creating Unix socket"));
    }
    // SAFETY: `raw` is a newly created valid socket descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

#[expect(
    unsafe_code,
    reason = "AF_UNIX connect(2) to /proc/self/fd/<leaf_fd> pins validated socket inode"
)]
fn connect_via_proc_fd(
    sock_fd: &OwnedFd,
    leaf_fd: &OwnedFd,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<()> {
    let proc_path = format!("/proc/self/fd/{}", leaf_fd.as_raw_fd());
    let path_bytes = proc_path.as_bytes();
    // SAFETY: `libc::sockaddr_un` is a plain C struct of integer/char fields; all-zeroes is valid.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    if path_bytes.len() >= addr.sun_path.len() {
        return Err(HostError::OperationFailed(
            "internal /proc/self/fd path exceeds sockaddr_un capacity".to_owned(),
        ));
    }
    for (dst, &src) in addr.sun_path.iter_mut().zip(path_bytes.iter()) {
        *dst = src as libc::c_char;
    }
    let addr_len =
        (offset_of!(libc::sockaddr_un, sun_path) + path_bytes.len() + 1) as libc::socklen_t;

    loop {
        if cancel.is_cancelled() {
            return Err(HostError::Cancelled);
        }
        // SAFETY: `sock_fd` is a valid AF_UNIX socket, `addr` is properly initialized for `addr_len`
        // bytes, and `leaf_fd` remains open for the entire duration of `connect`.
        let rc = unsafe {
            libc::connect(
                sock_fd.as_raw_fd(),
                (&raw const addr).cast::<libc::sockaddr>(),
                addr_len,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = last_errno();
        if err == libc::EINTR {
            continue;
        }
        if err == libc::EAGAIN {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HostError::OperationFailed(
                    "unix_http connect timed out".to_owned(),
                ));
            }
            std::thread::sleep(remaining.min(Duration::from_millis(5)));
            continue;
        }
        if err == libc::EINPROGRESS {
            poll_fd(sock_fd.as_raw_fd(), libc::POLLOUT, deadline, cancel)?;
            return check_socket_error(sock_fd.as_raw_fd());
        }
        return Err(map_errno(err, "connecting to Unix socket"));
    }
}

#[expect(
    unsafe_code,
    reason = "getsockopt(SO_ERROR) verifies async non-blocking connect completion"
)]
fn check_socket_error(fd: RawFd) -> HostResult<()> {
    let mut so_error: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `so_error` and `len` are valid writable pointers for `SO_ERROR`.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&raw mut so_error).cast::<libc::c_void>(),
            &raw mut len,
        )
    };
    if rc < 0 {
        return Err(map_errno(
            last_errno(),
            "checking Unix socket connect status",
        ));
    }
    if so_error != 0 {
        return Err(map_errno(so_error, "connecting to Unix socket"));
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "poll(2) enforces <= 50ms slices for cooperative cancellation and single deadline"
)]
fn poll_fd(
    fd: RawFd,
    events: libc::c_short,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<()> {
    loop {
        if cancel.is_cancelled() {
            return Err(HostError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(HostError::OperationFailed(
                "unix_http request timed out".to_owned(),
            ));
        }
        let slice_ms = remaining.as_millis().min(POLL_SLICE_MS as u128).max(1) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        // SAFETY: `pfd` points to a single valid `libc::pollfd`.
        let rc = unsafe { libc::poll(&raw mut pfd, 1, slice_ms) };
        if rc > 0 {
            if (pfd.revents & libc::POLLNVAL) != 0 {
                return Err(HostError::OperationFailed(
                    "invalid Unix socket descriptor".to_owned(),
                ));
            }
            return Ok(());
        }
        if rc < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(map_errno(err, "polling Unix socket"));
        }
    }
}

#[expect(
    unsafe_code,
    reason = "non-blocking send(2) with MSG_NOSIGNAL avoids SIGPIPE and respects deadline"
)]
fn write_all_nonblocking(
    fd: RawFd,
    mut data: &[u8],
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<()> {
    while !data.is_empty() {
        if cancel.is_cancelled() {
            return Err(HostError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(HostError::OperationFailed(
                "unix_http write timed out".to_owned(),
            ));
        }
        // SAFETY: `fd` is a valid non-blocking socket and `data` is readable for `data.len()`.
        let n = unsafe {
            libc::send(
                fd,
                data.as_ptr().cast::<libc::c_void>(),
                data.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        if n > 0 {
            data = &data[n as usize..];
            continue;
        }
        if n == 0 {
            return Err(HostError::OperationFailed(
                "Unix socket closed while sending request".to_owned(),
            ));
        }
        let err = last_errno();
        if err == libc::EINTR {
            continue;
        }
        if err == libc::EAGAIN || err == libc::EWOULDBLOCK {
            poll_fd(fd, libc::POLLOUT, deadline, cancel)?;
            continue;
        }
        return Err(map_errno(err, "writing HTTP request to Unix socket"));
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "non-blocking recv(2) cooperates with poll(2) deadline and cancellation"
)]
fn read_some_nonblocking(
    fd: RawFd,
    buf: &mut [u8],
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<usize> {
    loop {
        if cancel.is_cancelled() {
            return Err(HostError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(HostError::OperationFailed(
                "unix_http read timed out".to_owned(),
            ));
        }
        // SAFETY: `fd` is a valid non-blocking socket and `buf` is writable for `buf.len()`.
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len(), 0) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let err = last_errno();
        if err == libc::EINTR {
            continue;
        }
        if err == libc::EAGAIN || err == libc::EWOULDBLOCK {
            poll_fd(fd, libc::POLLIN, deadline, cancel)?;
            continue;
        }
        return Err(map_errno(err, "reading HTTP response from Unix socket"));
    }
}

struct BufferedSocket {
    fd: OwnedFd,
    buf: Vec<u8>,
    pos: usize,
}

impl BufferedSocket {
    fn new(fd: OwnedFd) -> Self {
        Self {
            fd,
            buf: Vec::with_capacity(4096),
            pos: 0,
        }
    }

    fn available(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    fn consume(&mut self, n: usize) {
        self.pos += n;
        if self.pos >= self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
    }

    fn compact(&mut self) {
        if self.pos > 0 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
    }

    fn read_more(
        &mut self,
        max_total_buffered: usize,
        deadline: Instant,
        cancel: &Cancellation,
    ) -> HostResult<usize> {
        self.compact();
        let remaining_cap = max_total_buffered.saturating_sub(self.buf.len());
        if remaining_cap == 0 {
            return Ok(0);
        }
        let to_read = remaining_cap.min(READ_CHUNK_SIZE);
        let mut tmp = [0u8; READ_CHUNK_SIZE];
        let n = read_some_nonblocking(self.fd.as_raw_fd(), &mut tmp[..to_read], deadline, cancel)?;
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(n)
    }

    fn read_exact_into(
        &mut self,
        out: &mut Vec<u8>,
        mut remaining: usize,
        deadline: Instant,
        cancel: &Cancellation,
    ) -> HostResult<()> {
        while remaining > 0 {
            let avail = self.available();
            if !avail.is_empty() {
                let take = avail.len().min(remaining);
                out.extend_from_slice(&avail[..take]);
                self.consume(take);
                remaining -= take;
                continue;
            }
            let n = self.read_more(READ_CHUNK_SIZE, deadline, cancel)?;
            if n == 0 {
                return Err(HostError::OperationFailed(
                    "unexpected EOF while reading HTTP response body".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn read_crlf(&mut self, deadline: Instant, cancel: &Cancellation) -> HostResult<()> {
        let mut pair = Vec::with_capacity(2);
        self.read_exact_into(&mut pair, 2, deadline, cancel)?;
        if pair != b"\r\n" {
            return Err(HostError::OperationFailed(
                "missing CRLF after chunk payload".to_owned(),
            ));
        }
        Ok(())
    }

    fn read_line_crlf(
        &mut self,
        max_bytes: usize,
        deadline: Instant,
        cancel: &Cancellation,
    ) -> HostResult<Vec<u8>> {
        loop {
            if let Some(idx) = find_crlf(self.available()) {
                if idx + 2 > max_bytes {
                    return Err(HostError::OperationFailed(
                        "HTTP line exceeded maximum allowed length".to_owned(),
                    ));
                }
                let line = self.available()[..idx].to_vec();
                self.consume(idx + 2);
                return Ok(line);
            }
            if self.available().len() >= max_bytes {
                return Err(HostError::OperationFailed(
                    "HTTP line exceeded maximum allowed length".to_owned(),
                ));
            }
            let n = self.read_more(max_bytes, deadline, cancel)?;
            if n == 0 {
                return Err(HostError::OperationFailed(
                    "unexpected EOF while reading HTTP line".to_owned(),
                ));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyFraming {
    Chunked,
    ContentLength(u64),
    CloseDelimited,
}

struct ResponseHead {
    status: u16,
    framing: BodyFraming,
}

fn read_final_response_head(
    reader: &mut BufferedSocket,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<ResponseHead> {
    let mut interim_count = 0usize;
    loop {
        let raw_head = read_header_block(reader, deadline, cancel)?;
        let head = parse_response_head(&raw_head)?;
        if (100..200).contains(&head.status) {
            if head.status == 101 {
                return Err(HostError::OperationFailed(
                    "HTTP 101 Switching Protocols is not permitted".to_owned(),
                ));
            }
            interim_count += 1;
            if interim_count > MAX_INTERIM_RESPONSES {
                return Err(HostError::OperationFailed(
                    "too many interim 1xx HTTP responses".to_owned(),
                ));
            }
            continue;
        }
        return Ok(head);
    }
}

fn read_header_block(
    reader: &mut BufferedSocket,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<Vec<u8>> {
    loop {
        if let Some(end_idx) = find_header_end(reader.available()) {
            let block = reader.available()[..end_idx].to_vec();
            reader.consume(end_idx + 4);
            return Ok(block);
        }
        if reader.available().len() >= MAX_UNIX_HTTP_HEADER_BYTES {
            return Err(HostError::OperationFailed(format!(
                "HTTP response headers exceeded {MAX_UNIX_HTTP_HEADER_BYTES} byte limit"
            )));
        }
        let n = reader.read_more(MAX_UNIX_HTTP_HEADER_BYTES, deadline, cancel)?;
        if n == 0 {
            return Err(HostError::OperationFailed(
                "unexpected EOF while reading HTTP response headers".to_owned(),
            ));
        }
    }
}

fn parse_response_head(raw: &[u8]) -> HostResult<ResponseHead> {
    let text = std::str::from_utf8(raw).map_err(|_| {
        HostError::OperationFailed("HTTP response headers are not valid UTF-8".to_owned())
    })?;
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| HostError::OperationFailed("empty HTTP response".to_owned()))?;
    let status = parse_status_line(status_line)?;
    let framing = parse_headers(lines)?;
    Ok(ResponseHead { status, framing })
}

fn parse_status_line(line: &str) -> HostResult<u16> {
    let rest = line
        .strip_prefix("HTTP/1.1 ")
        .or_else(|| line.strip_prefix("HTTP/1.0 "))
        .ok_or_else(|| {
            HostError::OperationFailed("unsupported or malformed HTTP status line".to_owned())
        })?;
    // Checked as bytes: the line is only known to be UTF-8, and byte 3 may fall inside a character.
    let Some(code) = rest.as_bytes().get(..3) else {
        return Err(HostError::OperationFailed(
            "malformed HTTP status code".to_owned(),
        ));
    };
    if !code.iter().all(u8::is_ascii_digit) {
        return Err(HostError::OperationFailed(
            "non-numeric HTTP status code".to_owned(),
        ));
    }
    let (code_str, tail) = rest.split_at(3);
    if !tail.is_empty() && !tail.starts_with(' ') {
        return Err(HostError::OperationFailed(
            "malformed HTTP status line delimiter".to_owned(),
        ));
    }
    code_str
        .parse::<u16>()
        .map_err(|_| HostError::OperationFailed("invalid HTTP status code".to_owned()))
}

fn parse_headers<'a>(lines: impl Iterator<Item = &'a str>) -> HostResult<BodyFraming> {
    let mut count = 0usize;
    let mut chunked = false;
    let mut content_length: Option<u64> = None;

    for line in lines {
        count += 1;
        if count > MAX_UNIX_HTTP_HEADERS {
            return Err(HostError::OperationFailed(format!(
                "HTTP response exceeded {MAX_UNIX_HTTP_HEADERS} header limit"
            )));
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(HostError::OperationFailed(
                "obsolete folded HTTP header lines are not permitted".to_owned(),
            ));
        }
        let (name, raw_val) = line.split_once(':').ok_or_else(|| {
            HostError::OperationFailed("malformed HTTP response header line".to_owned())
        })?;
        let val = trim_http_ows(raw_val);
        if name.eq_ignore_ascii_case("content-length") {
            let parsed = parse_content_length(val)?;
            if let Some(prev) = content_length
                && prev != parsed
            {
                return Err(HostError::OperationFailed(
                    "conflicting duplicate Content-Length headers".to_owned(),
                ));
            }
            content_length = Some(parsed);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            if !val.eq_ignore_ascii_case("chunked") {
                return Err(HostError::OperationFailed(format!(
                    "unsupported Transfer-Encoding '{val}'"
                )));
            }
            chunked = true;
        }
    }

    if chunked && content_length.is_some() {
        return Err(HostError::OperationFailed(
            "HTTP response must not combine Transfer-Encoding and Content-Length".to_owned(),
        ));
    }
    if chunked {
        Ok(BodyFraming::Chunked)
    } else if let Some(len) = content_length {
        Ok(BodyFraming::ContentLength(len))
    } else {
        Ok(BodyFraming::CloseDelimited)
    }
}

fn parse_content_length(val: &str) -> HostResult<u64> {
    if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HostError::OperationFailed(
            "Content-Length must contain only ASCII digits".to_owned(),
        ));
    }
    val.parse::<u64>()
        .map_err(|_| HostError::OperationFailed("Content-Length value out of range".to_owned()))
}

fn read_fixed_body(
    reader: &mut BufferedSocket,
    len: u64,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<(Vec<u8>, bool)> {
    let cap = MAX_UNIX_HTTP_BODY_BYTES as u64;
    let truncated = len > cap;
    let to_read = len.min(cap) as usize;
    let mut out = Vec::with_capacity(to_read.min(64 * 1024));
    reader.read_exact_into(&mut out, to_read, deadline, cancel)?;
    Ok((out, truncated))
}

fn read_to_eof_body(
    reader: &mut BufferedSocket,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut truncated = false;
    loop {
        if !reader.available().is_empty() {
            let remaining = MAX_UNIX_HTTP_BODY_BYTES.saturating_sub(out.len());
            if reader.available().len() > remaining {
                out.extend_from_slice(&reader.available()[..remaining]);
                truncated = true;
                break;
            }
            out.extend_from_slice(reader.available());
            let len = reader.available().len();
            reader.consume(len);
            continue;
        }
        let n = reader.read_more(READ_CHUNK_SIZE, deadline, cancel)?;
        if n == 0 {
            break;
        }
    }
    Ok((out, truncated))
}

fn read_chunked_body(
    reader: &mut BufferedSocket,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut truncated = false;
    loop {
        let size_line = reader.read_line_crlf(MAX_CHUNK_LINE_BYTES, deadline, cancel)?;
        let chunk_size = parse_chunk_size_line(&size_line)?;
        if chunk_size == 0 {
            consume_chunked_trailers(reader, deadline, cancel)?;
            break;
        }
        let remaining = MAX_UNIX_HTTP_BODY_BYTES.saturating_sub(out.len());
        if chunk_size > remaining {
            if remaining > 0 {
                reader.read_exact_into(&mut out, remaining, deadline, cancel)?;
            }
            truncated = true;
            break;
        }
        reader.read_exact_into(&mut out, chunk_size, deadline, cancel)?;
        reader.read_crlf(deadline, cancel)?;
    }
    Ok((out, truncated))
}

fn parse_chunk_size_line(raw_line: &[u8]) -> HostResult<usize> {
    let line = std::str::from_utf8(raw_line).map_err(|_| {
        HostError::OperationFailed("invalid UTF-8 in HTTP chunk size line".to_owned())
    })?;
    let size_part = match line.split_once(';') {
        Some((size, _ext)) => size,
        None => line,
    };
    let trimmed = trim_http_ows(size_part);
    if trimmed.is_empty() || trimmed.len() > 16 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HostError::OperationFailed(
            "malformed HTTP chunk size".to_owned(),
        ));
    }
    let parsed = u64::from_str_radix(trimmed, 16)
        .map_err(|_| HostError::OperationFailed("HTTP chunk size overflow".to_owned()))?;
    usize::try_from(parsed)
        .map_err(|_| HostError::OperationFailed("HTTP chunk size exceeds address space".to_owned()))
}

fn consume_chunked_trailers(
    reader: &mut BufferedSocket,
    deadline: Instant,
    cancel: &Cancellation,
) -> HostResult<()> {
    let mut consumed = 0usize;
    loop {
        let remaining = MAX_UNIX_HTTP_TRAILER_BYTES.saturating_sub(consumed);
        if remaining < 2 {
            return Err(HostError::OperationFailed(format!(
                "HTTP chunked trailers exceeded {MAX_UNIX_HTTP_TRAILER_BYTES} byte limit"
            )));
        }
        let line = reader.read_line_crlf(remaining, deadline, cancel)?;
        consumed = consumed.saturating_add(line.len() + 2);
        if consumed > MAX_UNIX_HTTP_TRAILER_BYTES {
            return Err(HostError::OperationFailed(format!(
                "HTTP chunked trailers exceeded {MAX_UNIX_HTTP_TRAILER_BYTES} byte limit"
            )));
        }
        if line.is_empty() {
            return Ok(());
        }
    }
}

fn trim_http_ows(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t'))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

fn last_errno() -> libc::c_int {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn map_connect_io_error(err: io::Error) -> HostError {
    match err.kind() {
        io::ErrorKind::NotFound => HostError::NotFound(err.to_string()),
        io::ErrorKind::PermissionDenied => HostError::Denied(err.to_string()),
        _ => HostError::OperationFailed(err.to_string()),
    }
}

fn map_errno(errno: libc::c_int, context: &str) -> HostError {
    let err = io::Error::from_raw_os_error(errno);
    match errno {
        libc::ENOENT | libc::ENOTDIR => HostError::NotFound(format!("{context}: {err}")),
        libc::EACCES | libc::EPERM => HostError::Denied(format!("{context}: {err}")),
        _ => HostError::OperationFailed(format!("{context}: {err}")),
    }
}
