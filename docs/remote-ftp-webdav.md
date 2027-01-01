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
the server until you choose **Connect Anyway**, which has focus when the dialog
opens, so <kbd>Enter</kbd> connects. If the address included a password, it is sent
then without another prompt. Cancelling, or pressing <kbd>Escape</kbd>, returns to
the previous location without an error or a history entry.

Your answer covers that endpoint until Strata quits. It is kept in memory
only; the list of [recent servers](network-discovery.md#connected-and-recent-servers) does not
record it. Accepting
`ftp://files.example` does not cover another port, another host, or
`dav://files.example`.

This warning is only about transport encryption. It never applies to
`ftps://` or `davs://`, and accepting it never accepts a certificate.

## Certificates

Strata never turns off TLS validation for `ftps://` or `davs://`. When the
backend cannot verify a server's certificate and asks whether to continue,
Strata shows its **Verify server certificate** dialog with the backend's
certificate details, any credentials in them removed. The accepting choice has
focus, so <kbd>Enter</kbd> accepts the certificate; check the details first. A
two-choice question whose second choice Strata cannot recognize as a rejection
still treats it as one. Declining, or closing the dialog, returns to the previous
location quietly.

GVfs's certificate check looks only at which choice was made, not at whether the
question was dismissed, and an operation starts out on the first choice, **Yes**.
Strata therefore selects the rejecting choice as soon as the question arrives, so
<kbd>Escape</kbd>, a closed window or an abandoned connection all reject.

A certificate failure the backend reports without asking is shown as its own
message, never retried as a sign-in failure:

| Failure | Message |
| --- | --- |
| Untrusted or invalid certificate | The server’s certificate couldn’t be verified… |
| Client certificate required | The server requires a client certificate… |
| Other TLS failure, including an FTP server without TLS | A secure connection couldn’t be established… |

## Other failures

Missing backends, name-resolution failures, refused connections, timeouts and
unreachable hosts use the same messages as [SFTP](remote-sftp.md#failures). A
missing WebDAV backend names `gvfs-dnssd` (Arch) or `gvfs-backends` (Debian and
Ubuntu). Logs follow the SFTP rules: `INFO` records only the backend name and
outcome.

## Disposable test servers

`scripts/ftp-webdav-fixture.py` serves the same files over all four schemes on
`127.0.0.1`. It needs [uv](https://docs.astral.sh/uv/), which fetches the pinned
Python servers into its own cache. Certificates, logs and sample files live in one
temporary directory that is deleted when the script stops.

```console
$ ./scripts/ftp-webdav-fixture.py
Disposable FTP and WebDAV fixture is listening on 127.0.0.1

  ftp:             ftp://strata@127.0.0.1:2121/
  ftps:            ftps://strata@127.0.0.1:2122/
  dav:             dav://strata@127.0.0.1:2123/
  davs:            davs://strata@127.0.0.1:2124/
  Password:        strata
  Certificate:     valid
  CA certificate:  /tmp/strata-ftp-webdav-XXXXXXXX/ca/ca.pem
```

While it runs, type `stop davs` to drop a server and `start davs` to bring it back
on the same port with the same certificate; the other names work the same way.

Options: `--port` sets the first of the four ports, `--root DIR` serves an existing
directory read-only, `--keep` leaves the fixture directory in place, and `--cert`
picks the certificate for `ftps` and `davs`: `valid`, `expired` or `wrong-host`.
`STRATA_FTP_WEBDAV_USER` and `STRATA_FTP_WEBDAV_PASSWORD` change the account.

### Trusting the fixture's certificate authority

Every run makes a new certificate authority, so each certificate is untrusted until
that authority is trusted. To test a trusted connection without changing the system,
start a separate session bus with the authority mounted over the anchors directory,
here Arch Linux's:

```sh
bwrap --dev-bind / / \
  --ro-bind /tmp/strata-ftp-webdav-XXXXXXXX/ca /etc/ca-certificates/trust-source/anchors \
  dbus-run-session -- target/debug/strata
```

GVfs has to start inside that bus, which is why trusting the authority for Strata
alone is not enough.

### Manual matrix

End-to-end mounting needs a live GVfs session, which the headless tests do not
have. Check these against the fixture. WebDAV also needs the GVfs backend named
under [Other failures](#other-failures).

| Case | How | Expected |
| --- | --- | --- |
| Plaintext warning | Open the `ftp://` or `dav://` address for the first time | Warning dialog naming only the endpoint; nothing connects yet |
| Declined warning | Cancel or <kbd>Escape</kbd> | Previous location, no error, no history entry |
| Accepted warning | **Connect Anyway** | Sign-in prompt or listing; reopening that endpoint does not ask again |
| Trusted certificate | Trust the authority, open `ftps://` or `davs://` | No plaintext warning and no certificate question, only the sign-in prompt |
| Untrusted certificate | Open `ftps://` or `davs://` without trusting the authority | **Verify server certificate** dialog with **Yes** focused |
| Expired certificate or wrong host | Trust the authority, run with `--cert expired` or `--cert wrong-host` | The same dialog, naming that reason |
| Declined certificate | Answer **No**, press <kbd>Escape</kbd>, or close the dialog | Previous location; no sign-in prompt follows |
| Accepted certificate | Answer **Yes** | Sign-in prompt, then the listing |
| Bad credentials | Enter a wrong password, then the right one | Prompt reopens with the retry message, then the listing |
| Dropped server | `stop davs`, <kbd>F5</kbd>, then `start davs`, <kbd>F5</kbd> | An error with **Retry**, then the listing again. `ftps` asks to sign in again |
| Connection refused | `stop dav`, then open the `dav://` address | "The host refused the connection…" |
| Host not found | Open `davs://` on a name that does not resolve | "That host couldn’t be found…" |
| Server without TLS | Open the `ftp` port as `ftps://`, or the `dav` port as `davs://` | "A secure connection couldn’t be established…" |
| Missing backend | Open `davs://` without the WebDAV backend installed | Names the package to install |
| `https://` | Type it with <kbd>Ctrl</kbd>+<kbd>L</kbd> | "The https:// scheme isn't supported…" |
