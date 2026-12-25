# FTP and WebDAV locations

Strata reaches `ftp://`, `ftps://`, `dav://` and `davs://` locations through
GIO/GVfs, like every other remote scheme. This page covers the transport
security policy Strata applies on top of the backends.

## Addresses

| Address | Transport |
| --- | --- |
| `ftp://host/path` | FTP, unencrypted |
| `ftps://host/path` | FTP over TLS |
| `dav://host/path` | WebDAV over HTTP, unencrypted |
| `davs://host/path` | WebDAV over HTTPS |

`https://` typed in the address bar (<kbd>Ctrl</kbd>+<kbd>L</kbd>) is a web
address, not a file location: Strata reports the scheme as unsupported rather
than treating it as WebDAV. Type `davs://` for a WebDAV share served over HTTPS.

As with every scheme, a password typed in the address is stripped, used once
for that connection and never saved, and a query or fragment is dropped.

## Unencrypted connections

Before the first connection to an `ftp://` or `dav://` endpoint, Strata asks
**Connect without encryption?** and names the endpoint by scheme, host and
non-default port only, never the username, path or query. Nothing is sent to
the server until you choose **Connect Anyway**. The safe choice, **Cancel**, has
focus when the dialog opens. Cancelling, or pressing <kbd>Escape</kbd>, returns
to the previous location without an error or a history entry.

Your answer covers that endpoint until Strata quits. It is kept in memory
only, so no remote address is written to disk for it. Accepting
`ftp://files.example` does not cover another port, another host, or
`dav://files.example`.

This warning is only about transport encryption. It never applies to
`ftps://` or `davs://`, and accepting it never accepts a certificate.

## Certificates

Strata never turns off TLS validation for `ftps://` or `davs://`. When the
backend cannot verify a server's certificate and asks whether to continue,
Strata shows its **Verify server certificate** dialog with the backend's
certificate details, any credentials in them removed. The rejecting choice has
focus, and a two-choice question whose second choice Strata cannot recognize
as a rejection still treats it as one, so the dialog never accepts a
certificate for you. Declining, or closing the dialog, returns to the previous
location quietly.

A certificate failure the backend reports without asking is shown as its own
message, never retried as a sign-in failure:

| Failure | Message |
| --- | --- |
| Untrusted or invalid certificate | The server’s certificate couldn’t be verified… |
| Client certificate required | The server requires a client certificate… |
| Other TLS failure | A secure connection couldn’t be established… |

## Other failures

Missing backends, name-resolution failures, refused connections, timeouts and
unreachable hosts use the same messages as [SFTP](remote-sftp.md#failures). A
missing WebDAV backend names `gvfs-dnssd` (Arch) or `gvfs-backends` (Debian and
Ubuntu). Logs follow the SFTP rules: `INFO` records only the backend name and
outcome.

## Manual matrix

End-to-end mounting needs a live GVfs session, which the headless tests do not
have. Check these against FTP and WebDAV servers you control, with and without
TLS. Disposable fixtures for them are not part of the repository yet.

| Case | How | Expected |
| --- | --- | --- |
| Plaintext warning | Open `ftp://host/` or `dav://host/` for the first time | Warning dialog naming only the endpoint; nothing connects yet |
| Declined warning | Cancel or <kbd>Escape</kbd> | Previous location, no error, no history entry |
| Accepted warning | **Connect Anyway** | Sign-in prompt or listing; reopening that endpoint does not ask again |
| TLS schemes | Open `ftps://host/` or `davs://host/` | No plaintext warning |
| Self-signed certificate | Serve TLS with a self-signed certificate | **Verify server certificate** dialog with **No** focused |
| Declined certificate | Answer **No** | Previous location, no sign-in retry |
| Bad credentials | Enter a wrong password | Prompt reopens with the retry message |
| `https://` | Type it with <kbd>Ctrl</kbd>+<kbd>L</kbd> | "The https:// scheme isn't supported…" |
