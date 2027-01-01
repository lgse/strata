# Network discovery

**Network** in the sidebar opens `network:///`, where GVfs lists the devices and
shares that advertise themselves. Opening one connects to it like any typed
address; see [SFTP](remote-sftp.md) and [FTP and WebDAV](remote-ftp-webdav.md).

GVfs reports a missing discovery backend or a stopped discovery service as an
empty folder, so Strata checks for them when the folder is empty.

| Page or dialog | Cause |
| --- | --- |
| No network devices were found. Some servers don’t advertise themselves… | Discovery works, and nothing answered |
| No network devices were found. Finding devices… requires GVfs’s DNS-SD backend… | Neither `dns-sd` nor `wsdd` is among GVfs's schemes. `gvfs-smb` alone finds only SMB1 workgroups |
| Network discovery is off because the Avahi service isn’t running… | The DNS-SD backend is installed, but nothing owns `org.freedesktop.Avahi` on the system bus |
| Network discovery isn’t available because GVfs’s network backend isn’t installed or running… | GVfs cannot open `network:///` |
| Network discovery failed or was blocked… | The folder failed to load, or gave no answer in time |

Each one names the shortcut for the address bar, which works without discovery.
The pages also have **Retry**. A firewall that drops discovery traffic cannot be
told apart from a network without devices, so the first message mentions it.

GVfs answers the first read before any device has replied. Strata keeps an empty
folder loading for up to 1.5 seconds while it looks again; devices that answer
later appear on their own. Strata only asks the system bus whether Avahi is
running, and never starts it.

## Connecting

A location that takes more than a second to open shows **Connecting to location…**
over the files, from any view and however it was opened. The folder underneath stays
usable, and **Cancel** stops the connection and stays there.

[Disconnecting](remote-sftp.md#disconnecting) and
[dropped connections](remote-sftp.md#dropped-connections) work the same for
every network share.
