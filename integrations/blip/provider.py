#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""Blip destinations in Strata's Send to… menu (external provider protocol 1).

Unofficial; not affiliated with Blip Studio Inc. How to read Blip's state (the
local socket, state.dat and their field numbers) follows tarax28/omarchy-blip;
the contact flag follows SahilUX/cli-for-blip.
Blip does not document it, so a Blip update can break the list.
"""

from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import time
import unicodedata

LIMIT = 5
STATE = Path.home() / ".local/share/net.blip.Blip/state.dat"
SOCKET = Path.home() / ".cache/net.blip.Blip/sock"
# Fixed locations, not PATH: the unofficial cli-for-blip is also called `blip`.
BINARIES = (Path.home() / ".local/opt/blip/bin/blip", Path("/usr/bin/blip"),
            Path("/usr/local/bin/blip"), Path("/opt/blip/bin/blip"))
MAX_STATE = 32 * 1024 * 1024
MAX_FRAME = 1024 * 1024


# --- Blip state (protobuf wire format) ---------------------------------------

def varint(buf, i):
    result = shift = 0
    while True:
        byte = buf[i]
        i += 1
        result |= (byte & 0x7F) << shift
        shift += 7
        if byte < 0x80:
            return result, i
        if shift > 63:
            raise ValueError("bad varint")


def fields(buf):
    if not isinstance(buf, bytes):
        return
    i = 0
    while i < len(buf):
        key, i = varint(buf, i)
        number, wire = key >> 3, key & 7
        if wire == 0:
            value, i = varint(buf, i)
        else:
            if wire == 2:
                length, i = varint(buf, i)
            elif wire in (1, 5):
                length = 8 if wire == 1 else 4
            else:
                raise ValueError("unsupported wire type")
            if i + length > len(buf):
                raise ValueError("truncated field")
            value, i = buf[i:i + length], i + length
        yield number, value


def first(buf, number, default=None):
    return next((v for f, v in fields(buf) if f == number), default)


def every(buf, number):
    return [v for f, v in fields(buf) if f == number]


def text(value):
    return value.decode("utf-8", "replace").strip() if isinstance(value, bytes) else ""


def seconds(stamp):
    value = first(stamp, 1, 0)
    return value if isinstance(value, int) and 0 < value < 1 << 40 else 0


def destinations(state, limit=LIMIT, stats=None):
    """Your top `limit` devices by use, then your top `limit` contacts by use."""
    auth = first(state, 201, b"")
    me, this_device = text(first(auth, 202, b"")), text(first(auth, 204, b""))
    if not me:
        return []

    sent, received, last = Counter(), Counter(), Counter()
    for entry in every(state, 600):
        transfer = first(entry, 2, b"")
        direction = first(transfer, 700, 0)
        if direction not in (1, 2):
            continue
        peer = first(transfer, 200, b"")
        user, device = text(first(peer, 1, b"")), text(first(peer, 2, b""))
        # Your devices are counted one by one; a contact is one person.
        key = user + ":" + (device if user == me else "")
        (sent if direction == 2 else received)[key] += 1
        last[key] = max(last[key], seconds(first(transfer, 1300)))

    found, people, accepted = {}, set(), set()
    for block in every(state, 500):
        for contact in every(block, 1):
            user = text(first(contact, 1, b""))
            info = first(contact, 2, b"")
            if not user:
                continue
            if user != me:
                key = user + ":"
                people.add(user)
                # Blip also keeps old search results here. List contacts (flag 9, an
                # inferred meaning) and anyone you have exchanged files with.
                flagged = first(info, 9, 0) == 1 and first(info, 10, 0) != 1
                if flagged:
                    accepted.add(user)
                if flagged or key in last:
                    email = text(first(info, 1, b""))
                    name = text(first(info, 2, b"")) or email or "Contact"
                    found[key] = dict(peer=key, name=name, detail=email, kind="contact", seen=0)
                continue
            for item in every(info, 7):
                device = first(item, 2, b"")
                ident = text(first(device, 1, b""))
                if not ident or ident == this_device or first(device, 6, 0) == 1:
                    continue
                name = text(first(device, 3, b"")) or "Device"
                phone = first(device, 2, 0) in (1, 2) or any(
                    word in name.lower() for word in ("phone", "pixel", "galaxy", "android", "ipad"))
                key = me + ":" + ident
                found[key] = dict(peer=key, name=name, detail="", seen=seconds(first(device, 5)),
                                  kind="phone" if phone else "computer")

    ranked = sorted(found.values(), key=lambda d: (
        -sent[d["peer"]], -received[d["peer"]], -last[d["peer"]], -d["seen"],
        d["name"].casefold(), d["peer"]))
    devices = [d for d in ranked if d["kind"] != "contact"]
    contacts = [d for d in ranked if d["kind"] == "contact"]
    if stats is not None:
        # Counts only, so --check output shows why a list is short without naming anyone.
        stats.update(devices=len(devices), people=len(people), flagged=len(accepted),
                     with_history=sum(d["peer"] in last for d in contacts),
                     transfers=sum(sent.values()) + sum(received.values()))
    ranked = devices[:limit] + contacts[:limit]
    for d in ranked:
        d["sent"], d["received"] = sent[d["peer"]], received[d["peer"]]
    return ranked


def recv_exact(sock, size):
    data = bytearray()
    while len(data) < size:
        chunk = sock.recv(min(65536, size - len(data)))
        if not chunk:
            raise OSError("Blip closed the connection")
        data += chunk
    return bytes(data)


def recv_varint(sock):
    result = shift = 0
    while shift <= 63:
        byte = recv_exact(sock, 1)[0]
        result |= (byte & 0x7F) << shift
        shift += 7
        if byte < 0x80:
            return result
    raise ValueError("bad varint")


def live_state(path=None):
    """One read-only GetState call to the running Blip app."""
    def frame(kind, message, data):
        # Every payload sent here is shorter than 128 bytes.
        return bytes([kind << 1 | 1, 1, message, len(data)]) + data

    deadline = time.monotonic() + 2
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(1)
        sock.connect(str(path or SOCKET))
        sock.sendall(frame(1, 1, b"/rpc.Service/GetState") + frame(2, 2, b"") + frame(6, 3, b""))
        reply = bytearray()
        while time.monotonic() < deadline:
            control = recv_exact(sock, 1)[0]
            recv_varint(sock)
            recv_varint(sock)
            size = recv_varint(sock)
            if len(reply) + size > MAX_STATE:
                break
            data = recv_exact(sock, size)
            kind = control >> 1 & 0x3F
            if kind == 2:
                reply += data
                if control & 1:
                    return first(bytes(reply), 2, b"")
            elif kind in (3, 5):
                break
    raise OSError("no state from Blip")


def load(stats=None):
    """(destinations, source). Live state if Blip is running, else its saved file."""
    try:
        return destinations(live_state(), stats=stats), "running app"
    except (OSError, ValueError, IndexError):
        pass
    try:
        if STATE.stat().st_size <= MAX_STATE:
            return destinations(STATE.read_bytes(), stats=stats), "saved state file"
    except (OSError, ValueError, IndexError):
        pass
    return [], "unavailable"


# --- Sending ------------------------------------------------------------------

def find_blip():
    return next((str(p) for p in BINARIES if p.is_file() and os.access(p, os.X_OK)), None)


class SendError(Exception):
    pass


def send(peer, paths, startup=1.5):
    binary = find_blip()
    if binary is None:
        raise SendError("Blip was not found.")
    try:
        # Its own session, so Blip survives when Strata stops this provider.
        child = subprocess.Popen(
            [binary, "--peer=" + peer, *("--file=" + p for p in paths)], cwd="/",
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            start_new_session=True)
        code = child.wait(startup)
    except subprocess.TimeoutExpired:
        return child  # still running: it is the app itself
    except OSError as error:
        raise SendError("Blip could not be started.") from error
    if code != 0:
        raise SendError("Blip reported an error. Open Blip and check that you are signed in.")
    return child


# --- Strata protocol ----------------------------------------------------------

def clean(value, limit=100):
    value = "".join(c for c in value if unicodedata.category(c) != "Cc").strip() or "Unnamed"
    return value.encode()[:limit].decode("utf-8", "ignore")


def labels(items):
    counts = Counter(clean(d["name"]) for d in items)
    for d in items:
        name = clean(d["name"])
        if counts[name] > 1:
            extra = d["detail"] or hashlib.sha256(d["peer"].encode()).hexdigest()[:6]
            name = clean(f"{clean(name, 60)} ({extra})", 128)
        yield d, name


def action_id(peer):
    return "send-" + hashlib.sha256(peer.encode()).hexdigest()[:48]


def identities(paths):
    result = []
    for path in paths:
        if os.path.islink(path) or not (os.path.isfile(path) or os.path.isdir(path)):
            raise ValueError("not a regular file or folder")
        if not os.access(path, os.R_OK):
            raise ValueError("unreadable")
        s = os.stat(path)
        result.append((s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns))
    return tuple(result)


class Provider:
    def __init__(self, load=load, send=send, find=find_blip):
        self.load, self.send, self.find = load, send, find
        self.tickets = {}  # token -> (peer, name, paths, identities, expiry)
        self.children = []

    def menu(self, paths, background):
        if background or self.find() is None:
            return []
        try:
            found = identities(paths)
        except (OSError, ValueError):
            return []
        now = time.monotonic()
        self.tickets = {k: v for k, v in list(self.tickets.items())[-256:] if v[4] > now}
        actions = []
        for item, name in labels(self.load()[0]):
            key = (item["peer"], name, tuple(paths), found)
            # Keep the token stable while the menu refreshes.
            token = next((t for t, v in self.tickets.items() if v[:4] == key), None)
            token = token or secrets.token_hex(24)
            self.tickets[token] = (*key, now + 120)
            actions.append({"id": action_id(item["peer"]), "label": name, "icon": item["kind"],
                            "placement": "send-to", "context": token})
        return actions

    def activate(self, request):
        paths = request["paths"]

        def result(ok, message):
            return {"message": message,
                    "outcome": {"status": "accepted" if ok else "rejected",
                                "accepted": len(paths) if ok else 0, "total": len(paths)},
                    **({"feedback": "notice"} if ok else {})}

        # pop: one ticket can never send twice.
        ticket = self.tickets.pop(request.get("context"), None)
        if (ticket is None or request.get("background") or ticket[2] != tuple(paths)
                or request.get("action") != action_id(ticket[0]) or ticket[4] < time.monotonic()):
            return result(False, "This menu expired. Right-click again.")
        peer, name = ticket[:2]
        try:
            if identities(paths) != ticket[3]:
                return result(False, "The selection changed. Right-click again.")
        except (OSError, ValueError):
            return result(False, "The selected items are no longer available.")
        try:
            self.children = [c for c in self.children if c.poll() is None]
            child = self.send(peer, paths)
            if child is not None:
                self.children.append(child)
        except SendError as error:
            return result(False, str(error))
        return result(True, f"Handed to Blip for {name}. Follow progress in Blip.")

    def handle(self, request):
        reply = {"version": 1, "id": request.get("id", 0)}
        paths = request.get("paths")
        if (request.get("version") != 1 or type(request.get("id")) is not int
                or not isinstance(paths, list) or not 1 <= len(paths) <= 200
                or not all(isinstance(p, str) and p.startswith("/") and "\0" not in p for p in paths)):
            return {**reply, "error": "invalid-request"}
        method = request.get("method")
        if method == "query":
            return {**reply, "decorations": []}
        if method == "menu":
            return {**reply, "actions": self.menu(paths, request.get("background"))}
        if method == "activate":
            return {**reply, **self.activate(request)}
        return {**reply, "error": "unsupported-method"}


def check():
    stats = {}
    items, source = load(stats)
    print("Blip program:", find_blip() or "NOT FOUND")
    print("Blip state:  ", source)
    for n, d in enumerate(items, 1):
        print(f"  {n}. {d['name']} [{d['kind']}] sent {d['sent']}, received {d['received']}")
    if not items:
        print("  nothing to list")
    if stats:
        print("Found: {devices} devices, {people} other people, {flagged} marked as contacts, "
              "{with_history} with transfer history, {transfers} transfers counted".format(**stats))


def main():
    if "--check" in sys.argv[1:]:
        return check()
    provider = Provider()
    try:
        while True:
            frame = sys.stdin.buffer.readline(MAX_FRAME + 1)
            if not frame.endswith(b"\n"):
                return
            try:
                request = json.loads(frame)
                if not isinstance(request, dict):
                    return
            except ValueError:
                return
            print(json.dumps(provider.handle(request)), flush=True)
    except (BrokenPipeError, KeyboardInterrupt):
        pass


if __name__ == "__main__":
    main()
