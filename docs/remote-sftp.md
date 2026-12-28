# SFTP locations

Strata reaches `sftp://` locations through GIO/GVfs, the same URI-native path it
uses for every other remote scheme. This page covers what the client supports
and how to exercise it against a disposable server.

## Addresses

| Address | Meaning |
| --- | --- |
| `sftp://host/path` | Connect as the local user on port 22 |
| `sftp://user@host/path` | Connect as `user` |
| `sftp://user@host:2222/path` | Connect as `user` on port 2222 |

Passwords are never accepted in the address bar. A password typed there is
stripped from the URI, used once for the connection, and never saved.

A typed address also drops any query (`?…`) or fragment (`#…`). GVfs would fold
them into the mount it looks up, so the folder would never list; a literal `?`
or `#` in a name is typed as `%3F` or `%23`.

## Authentication

The SFTP backend decides which credentials it needs and asks Strata for them:

- **Password** — the backend requests a username and password. Strata shows a
  sign-in dialog with only the fields the backend asked for, so SMB's domain and
  anonymous options do not appear on an SFTP prompt.
- **SSH key** — the agent or an unencrypted key answers without any prompt.
- **Encrypted key** — `ssh-add` can unlock it in your agent before connecting.
  If GVfs asks Strata for the key's passphrase, Strata labels that field
  "Passphrase" rather than "Password". Not every GVfs/OpenSSH configuration
  sends a key-passphrase request to Strata.

Wrong credentials reopen the prompt with a message naming only the fields the
prompt is showing. Cancelling returns to the previous location without recording
history.

## Host keys

When GVfs asks about an unrecognized or changed host key, Strata's themed trust
dialog presents the backend's question and choices without answering for you.
The accepting choice has focus, so <kbd>Enter</kbd> trusts the key.
The backend may not supply a fingerprint (it can report `???`); verify the
server's SSH host key through a trusted channel before choosing to continue.
If you decline, the prior location remains active and no credential retry is
offered. A changed key may indicate interception; verify it with the server
administrator before accepting.

## Failures

Missing backends, name-resolution failures, refused connections, timeouts,
unreachable hosts, rejected host keys and a session that ends during sign-in,
such as when the server stops before a password reply, each map to their own
actionable message. Backend text that reaches a dialog has any URI user-info stripped first.

Logs never carry a host, path, username, or secret at the default level. `INFO`
records only the backend name and outcome; the location is logged at `DEBUG`,
already redacted of user-info, query and fragment.

## Remote terminal

**Open in Terminal** (`Ctrl+Alt+T`, the context menu, or `;` then `t` in 10xer
mode) on an SFTP folder opens your terminal running `ssh` to the same host,
user and port, starting a login shell in that folder:

```sh
ssh -t [-p PORT] -- [user@]host "cd '/remote/path' && exec \"\$SHELL\" -l"
```

The address's password is never passed on; `ssh` authenticates with your keys,
agent, `~/.ssh/config`, or a prompt inside the terminal. A user or host that
starts with `-`, or that contains whitespace or control characters, and a path
with control characters are refused, so the address cannot inject `ssh`
options. Without `ssh` on `PATH`, Strata reports the missing client instead of
opening a terminal. An SFTP-only account without shell access shows the
server's refusal in the terminal.

## Disconnecting

A mounted share appears under Devices as a network row, like SMB, FTP and
WebDAV shares. Its **Disconnect** first moves every window and tab browsing
inside the share to Home, then unmounts it. If the share stays mounted because
the unmount failed or was cancelled, each window and tab returns to where it
was, unless you have moved it since.

## Dropped connections

When a share's mount goes away on its own, because the server stopped answering
or something outside Strata unmounted it, every window and tab showing a folder
inside it keeps the last listing, dimmed, under a **Disconnected** banner. File
operations and opening items are refused there until the share is back. Pins
inside the share and its entry on the Network screen carry a red alert badge.

**Refresh** (`F5`) or **Retry** reconnects the share and reloads every open
folder inside it. A failed attempt is reported and leaves the folders as they
were. A share that is mounted again by other means recovers on its own. The
same applies to SMB, FTP and WebDAV shares.

## Disposable test server

`scripts/sftp-fixture.sh` runs an OpenSSH server on `127.0.0.1` whose host key,
client keys, `authorized_keys`, and served files all live in one temporary
directory that is deleted when the server stops. Nothing is written to `~/.ssh`.

```console
$ ./scripts/sftp-fixture.sh --port 2222
Disposable SFTP fixture is listening on 127.0.0.1:2222

  Open in Strata:   sftp://you@127.0.0.1:2222/tmp/strata-sftp-XXXXXX/served
  Client key:       /tmp/strata-sftp-XXXXXX/client_ed25519
  Encrypted key:    /tmp/strata-sftp-XXXXXX/client_ed25519_encrypted (passphrase: strata)
```

Options: `--port`, `--root DIR` to serve an existing directory, and `--keep` to
leave the fixture in place. `STRATA_SFTP_PASSPHRASE` changes the encrypted key's
passphrase. Password authentication stays off unless `STRATA_SFTP_PASSWORD` is
set, because `sshd` can only check a password against a real system account.

### Manual matrix

Run these against the fixture. OpenSSH may bypass host-key checks for
`127.0.0.1`; use a locally restricted non-loopback relay and isolated
`known_hosts` for trust cases, never an unrestricted LAN listener. Each row is
a user-visible behaviour that is verified manually here, because end-to-end
SFTP mounting through GVfs requires a live session bus and an OpenSSH server
outside the headless unit-test environment.

| Case | How | Expected |
| --- | --- | --- |
| Unknown host key | Connect for the first time | Themed host-key dialog with backend question and choices; no automatic acceptance |
| Declined host key | Answer Cancel | Returns to the previous location, no sign-in prompt |
| Accepted host key | Verify the fingerprint outside Strata if the backend omits it, then answer the accepting choice | Connection continues |
| Key authentication | `ssh-add` the client key, reconnect | Browses with no prompt |
| Encrypted key via SSH agent | `ssh-add` the encrypted key, then reconnect | `ssh-add` asks for the passphrase; Strata browses without an additional prompt |
| Backend key-passphrase request | If your GVfs/OpenSSH setup emits one | Strata labels the field "Passphrase" (not observed with this fixture in the isolated local probe) |
| Wrong backend passphrase | If GVfs requests a passphrase, answer incorrectly | Prompt reopens with the retry message |
| Cancelled sign-in | Escape the prompt | Previous location, no history entry |
| Non-default port | Use `sftp://user@127.0.0.1:PORT/path` | Browses normally |
| Changed host key | Restart the fixture, reconnect | Themed trust dialog or a `known_hosts` error; verify the new fingerprint before proceeding |
| Connection refused | Stop the fixture, reconnect | "The host refused the connection…" |
| Server gone at sign-in | With `STRATA_SFTP_PASSWORD` set, stop the fixture while the password prompt is open, then submit | "The connection to the host failed…" |
| Host not found | Use a name that does not resolve | "That host couldn't be found…" |
| Navigation | Breadcrumbs, history, Miller descent, hover peek | Behave as on local paths |
| Export | Copy, drag out, and open a remote file | Handled by the default application |
