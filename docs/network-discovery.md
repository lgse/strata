# Network discovery

**Network** in the sidebar opens `network:///`, where GVfs lists the devices and
shares that advertise themselves. Opening one connects to it like any typed
address; see [SFTP](remote-sftp.md) and [FTP and WebDAV](remote-ftp-webdav.md).

GVfs reports a missing discovery backend or a stopped discovery service as an
empty folder, so Strata checks for them when the folder is empty.

| Page or dialog | Cause |
| --- | --- |
| **No devices found**: Some servers don’t advertise themselves… | Discovery works, and nothing answered |
| **No devices found**: Finding devices… needs a GVfs backend that isn’t installed… | Neither `dns-sd` nor `wsdd` is among GVfs's schemes. `gvfs-smb` alone finds only SMB1 workgroups |
| **Network discovery is off**: The Avahi service isn’t running… | The DNS-SD backend is installed, but nothing owns `org.freedesktop.Avahi` on the system bus |
| Network discovery isn’t available because GVfs’s network backend isn’t installed or running… | GVfs cannot open `network:///` |
| Network discovery failed or was blocked… | The folder failed to load, or gave no answer in time |

Each one names the shortcut for the address bar, which works without discovery.
The pages also have **Retry**. The first three are cards, and the second and third
offer a command to copy:

- The missing backend is `gvfs-dnssd` on Arch and `gvfs-backends` on Debian, Ubuntu
  and openSUSE; Fedora's `gvfs` includes it. On other distributions the card only
  names the packages. GVfs looks for backends when it starts, so a new one works
  after logging out and back in, not after **Retry**.
- Avahi starts with `sudo systemctl enable --now avahi-daemon`, and **Retry** then
  finds devices. Without systemd the card only names the service.

A firewall that drops discovery traffic cannot be told apart from a network without
devices, so the first message mentions it.

GVfs answers the first read before any device has replied. Strata keeps an empty
folder loading for up to 1.5 seconds while it looks again; devices that answer
later appear on their own. Strata only asks the system bus whether Avahi is
running, and never starts it.

When a location takes more than a second to open, **Connecting to location…** shows
over the files until it opens. **Cancel** stops the connection and leaves the current
folder open. Connect to Server shows its progress in its own dialog.

[Disconnecting](remote-sftp.md#disconnecting) and
[dropped connections](remote-sftp.md#dropped-connections) work the same for
every network share.

## Connected and recent servers

**Network** lists servers above the devices it finds, in every view:

- **Connected** holds the network shares that are mounted now, whichever program
  mounted them. The button at the end of a row disconnects that server.
- **Recent servers** holds the last ten servers that connected, newest first,
  without the ones listed as connected. Pressing one connects to it again, its
  **×** removes it, and **Clear** empties the list.
- **Available** holds the devices that advertise themselves.

Neither list shows while the folder is filtered or in the file chooser.
**Connect to server…**, in the context menu of **Network** in the sidebar, lists
the recent servers too, connected or not.

A server joins the recent ones however it was opened: from the dialog, a pin, a
link, a restored tab or **Network**. Failed and cancelled connections do not. SMB
and AFP list each share on its own, and the other schemes each combination of
user, host and port. An address entered in the dialog replaces the one listed for
the same server, while a folder opened elsewhere only moves its server to the top.
A connected server opens at its recent address, or at the top of the share
without one.

The list is kept in `$XDG_STATE_HOME/strata/recent-servers.toml` (normally
`~/.local/state/strata/recent-servers.toml`), not in `settings.toml`. It holds
addresses, including usernames, and never passwords.
