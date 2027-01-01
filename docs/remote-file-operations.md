# File operations on network locations

What Strata does when a copy, move, rename or delete touches a location only GVfs can reach:
`smb://`, `sftp://`, `ftp://`, `ftps://`, `dav://`, `davs://` and `mtp://`. Shares the kernel
mounts are local paths; see [Filesystem compatibility](filesystem-compatibility.md).

## What is offered

Strata asks the server about a folder when it lists it, and offers only what the server allows:

| Server says | Strata |
| --- | --- |
| The folder takes no changes | Hides New Folder, New File, Rename, Duplicate, Cut and Delete, disables Paste and refuses drops. A shortcut explains that the location is read-only |
| Nothing about changes | Offers everything; a refused operation shows the server's error |
| It keeps a Trash | Offers **Move to Trash** |
| It keeps no Trash, or nothing about one | Offers only **Delete without Trash**, which always asks first |

Few servers answer for folders. SFTP does for folders the signed-in account owns, unless that
account is root, which mode bits do not stop; SMB, FTP and WebDAV do not. A drop on a folder that is
not open is not checked beforehand either.

**Copy to…** and **Move to…** open on the current network folder and accept one as the
destination. They show the files already there dimmed, and only folders can be chosen. Applications that ask Strata for a file still get local folders only.

## Copies and moves

- A file arrives under a hidden `.strata-copy-…` name and takes its own name once it is complete,
  so a cancelled or interrupted transfer never leaves part of a file under the real name. Files
  inside a folder being uploaded are written under their own names, and cancelling removes the
  folder.
- A download is compared with the size the server listed. GVfs reports a WebDAV download that lost
  its connection as complete, so without this a partial file would pass for a whole one, and a move
  would then delete the source.
- A move deletes its source only after the copy is complete. On one server it is a rename.
- It deletes only what it copied. Items added to the source folder during the move, and files whose
  size or modification time changed after Strata began to copy them, stay where they are, and Strata
  names them. Servers give the time in seconds, and FTP often in minutes, so an edit that keeps the
  size and falls within the same second or minute is not noticed. Nor is an edit on an FTP server
  once Strata has begun to delete the files of that folder.
- When a connection is lost during an upload, the hidden partial file stays on the server, as
  nothing can remove it.
- Cancelling an SFTP upload of a file that others may not read can leave a hidden `.giosave…` file
  beside it. GVfs makes that file and does not remove it.

## Replace and Merge

GVfs replaces a file by deleting the original first, which would lose it if the next step failed.
Strata instead uploads the new item beside the original, renames the original to a hidden name,
renames the new one into place, and only then deletes the original. If the second rename fails,
the original gets its name back; if that fails too, the error names where the original is.

- The replaced item is deleted, not moved to Trash, and the prompt says so.
- **Merge** does this for each file, so every file is either the old or the new one. Cancelling
  keeps the files already replaced.
- Where the server says an item cannot be renamed, only **Keep Both** and **Skip** are offered. A
  server that refuses the rename without having said so leaves the original where it was.
- A file never replaces a folder, or a folder a file.
- One folder can have several addresses, through a link on the server or another name for the server.
  A move that would replace or merge an item with itself is refused, as it would end by deleting it.

## Testing against real servers

`scripts/test-remote.py` runs the ignored `live_remote` tests of `strata-fs` against disposable
servers on `127.0.0.1`: copies and moves in every direction with each answer to a collision, moves
of an item onto itself through another address, sources that change during a move, cancelled
transfers, connections lost halfway and read-only folders. Results are checked in the served
directory itself, not through GVfs.

```console
$ ./scripts/test-remote.py                          # every protocol
$ ./scripts/test-remote.py smb sftp --case transfers
```

Each protocol and case has its own server, D-Bus session, `HOME` and runtime directory, so the
desktop's mounts, keyring and `~/.ssh` are not used. It needs Samba's `smbd` and `pdbedit`,
OpenSSH's server, [uv](https://docs.astral.sh/uv/), `dbus-run-session` and the GVfs backend of each
protocol. `GVFS_MOUNTABLE_DIR` is passed on, to test a backend that is not installed system-wide.
CI does not run these tests.

The servers can also be started by hand: `scripts/smb-fixture.sh`,
[`scripts/sftp-fixture.sh`](remote-sftp.md#disposable-test-server) and
[`scripts/ftp-webdav-fixture.py`](remote-ftp-webdav.md#disposable-test-servers).

```console
$ ./scripts/smb-fixture.sh
Disposable SMB fixture is listening on 127.0.0.1:4445

  Open in Strata:   smb://user@127.0.0.1:4445/strata
  Read-only share:  smb://user@127.0.0.1:4445/strata-read-only
  Password:         strata
```
