"""A minimal Minecraft Java client for the Soulshale UI test server.

Joins an offline-mode server, answers the configuration handshake, and logs what the UI
core sends: the resource pack, boss bars (HUD rows), titles, action bar, tab list, sounds,
scoreboard sidebar changes, container menus, native dialogs and map canvases. Special
`--commands` entries act as the player:

  @click <slot> [button] [input]   click a slot of the open container menu
  @rename <text>                   type into the anvil's name field
  @dialog <action> [k=v ...]       click a dialog button with the inputs (text, 1/0, floats)
  @closecontainer                  close the open container menu

Example:
  python tools/mcclient.py --mode load --seconds 30 \
    --commands "3:gallery menu,6:@click 26,9:@click 18,12:@click 15,15:@click 22,18:gallery dialog,21:@dialog apply title=Hello loud=1 color=aqua seconds=2"
"""

import argparse
import hashlib
import re
import socket
import struct
import sys
import time
import zlib

PROTOCOL = 778
HOST, PORT = "127.0.0.1", 25565
NAME = "TestBot"

# Packet ids from the server's packet tables (crates/soulshale-test goldens).
S_LOGIN_HELLO, S_LOGIN_ACK, S_LOGIN_OPTIONS_APPLIED = 0, 3, 5
C_LOGIN_KEY, C_LOGIN_FINISHED, C_LOGIN_COMPRESSION, C_LOGIN_OPTIONS = 1, 2, 3, 6
S_CFG_CLIENT_INFO, S_CFG_FINISH, S_CFG_KEEPALIVE, S_CFG_PONG, S_CFG_PACK = 0, 3, 4, 5, 6
S_CFG_KNOWN = 7
S_CFG_ACCEPT_CONDUCT = 9
C_CFG_FINISH, C_CFG_KEEPALIVE, C_CFG_PING, C_CFG_PACK, C_CFG_KNOWN = 3, 4, 5, 9, 15
C_CFG_CONDUCT, C_CFG_DISCONNECT = 20, 2

S_PLAY_KEEPALIVE, S_PLAY_PACK = 28, 50
S_PLAY_CHAT_COMMAND = 7
C_PLAY_BOSS, C_PLAY_PACK, C_PLAY_ACTIONBAR, C_PLAY_CHAT = 10, 83, 90, 125
C_PLAY_LOGIN, C_PLAY_DISCONNECT, C_PLAY_KEEPALIVE = 51, 33, 46

# Container, dialog, scoreboard and map packets.
C_PLAY_CONTAINER_CLOSE = 18
C_PLAY_CONTAINER_CONTENT = 19
C_PLAY_CONTAINER_SLOT = 21
C_PLAY_PARTICLES = 49
C_PLAY_MAP_DATA = 53
C_PLAY_OPEN_SCREEN = 61
C_PLAY_SCOREBOARD = {101: "DISPLAY_OBJECTIVE", 109: "OBJECTIVE", 110: "OBJECTIVE_REMOVE", 112: "TEAM", 113: "SCORE", 114: "RESET_SCORE"}
C_PLAY_SUBTITLE = 115
C_PLAY_TITLE = 117
C_PLAY_TITLES_ANIM = 118
C_PLAY_SOUND = 120
C_PLAY_TABLIST = 126
C_PLAY_CLEAR_DIALOG = 143
C_PLAY_SHOW_DIALOG = 144

S_PLAY_CLIENT_COMMAND = 12
S_PLAY_CONTAINER_CLICK = 18
S_PLAY_CONTAINER_CLOSE = 19
S_PLAY_RENAME_ITEM = 49
S_PLAY_CUSTOM_CLICK = 68

# ResourcePackAction ids.
LOADED, DECLINED, FAILED, ACCEPTED, DOWNLOADED, INVALID, FAILED_RELOAD, DISCARDED = range(8)

REPLIES = {
    "load": [(ACCEPTED, 0.0), (DOWNLOADED, 0.1), (LOADED, 0.6)],
    "decline": [(DECLINED, 0.0)],
    "discard": [(DISCARDED, 0.0)],
}


def varint(n):
    out = b""
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out += bytes([b | 0x80])
        else:
            return out + bytes([b])


def read_varint(buf, i=0):
    n = shift = 0
    while True:
        b = buf[i]
        i += 1
        n |= (b & 0x7F) << shift
        if not b & 0x80:
            return n, i
        shift += 7


def string(s):
    b = s.encode()
    return varint(len(b)) + b


def offline_uuid(name):
    digest = bytearray(hashlib.md5(("OfflinePlayer:" + name).encode()).digest())
    digest[6] = (digest[6] & 0x0F) | 0x30
    digest[8] = (digest[8] & 0x3F) | 0x80
    return bytes(digest)


def readable(data):
    runs = re.findall(rb"[\x20-\x7e\xc2-\xf4][\x20-\x7e\x80-\xbf]*", data)
    out = []
    for run in runs:
        text = run.decode("utf-8", "ignore").strip()
        if len(text) >= 3 and any(c.isalnum() for c in text):
            out.append(text)
    return out


def log(*args):
    print(time.strftime("%H:%M:%S"), *args, flush=True)


def parse_string(buf, i):
    n, i = read_varint(buf, i)
    return buf[i : i + n].decode("utf-8", "replace"), i + n


def parse_push(body):
    uuid = body[:16]
    url, i = parse_string(body, 16)
    sha, i = parse_string(body, i)
    required = body[i]
    return uuid, url, sha, bool(required)


# --- network NBT (for skipping text components and writing dialog payloads) -----------------

def nbt_payload_end(buf, i, tag):
    """Index right after the payload of `tag` starting at `i`."""
    if tag == 1:  # byte
        return i + 1
    if tag == 2:  # short
        return i + 2
    if tag == 3:  # int
        return i + 4
    if tag == 4:  # long
        return i + 8
    if tag == 5:  # float
        return i + 4
    if tag == 6:  # double
        return i + 8
    if tag == 7:  # byte array
        n = struct.unpack_from(">i", buf, i)[0]
        return i + 4 + n
    if tag == 8:  # string
        n = struct.unpack_from(">H", buf, i)[0]
        return i + 2 + n
    if tag == 9:  # list
        inner = buf[i]
        n = struct.unpack_from(">i", buf, i + 1)[0]
        j = i + 5
        for _ in range(n):
            j = nbt_payload_end(buf, j, inner)
        return j
    if tag == 10:  # compound
        j = i
        while True:
            t = buf[j]
            j += 1
            if t == 0:
                return j
            n = struct.unpack_from(">H", buf, j)[0]
            j += 2 + n
            j = nbt_payload_end(buf, j, t)
    if tag == 11:  # int array
        n = struct.unpack_from(">i", buf, i)[0]
        return i + 4 + 4 * n
    if tag == 12:  # long array
        n = struct.unpack_from(">i", buf, i)[0]
        return i + 4 + 8 * n
    raise ValueError(f"unknown NBT tag {tag}")


def nbt_network_compound(items):
    """Encodes {name: (kind, value)} as a network NBT compound (0x0A, entries, 0x00)."""
    out = bytearray(b"\x0a")
    for name, (kind, value) in items.items():
        nb = name.encode()
        if kind == "str":
            vb = str(value).encode()
            payload = b"\x08" + struct.pack(">H", len(vb)) + vb
        elif kind == "byte":
            payload = b"\x01" + struct.pack(">b", 1 if value else 0)
        elif kind == "int":
            payload = b"\x03" + struct.pack(">i", int(value))
        elif kind == "float":
            payload = b"\x05" + struct.pack(">f", float(value))
        else:
            raise ValueError(kind)
        # NBT compound entry: tag type, name (u16 len + bytes), payload.
        out += payload[:1] + struct.pack(">H", len(nb)) + nb + payload[1:]
    out.append(0)
    return bytes(out)


def extract_dialog_session(body):
    """Finds `session:"N"` inside the inline dialog NBT of a show_dialog packet."""
    i = body.find(b"session")
    while i != -1:
        # The key "session" (u16 len + name) is followed by a String tag's payload: u16 len + value.
        j = i + 7
        if j + 2 <= len(body):
            n = struct.unpack_from(">H", body, j)[0]
            if 1 <= n <= 19 and j + 2 + n <= len(body):
                value = body[j + 2 : j + 2 + n].decode("utf-8", "replace")
                if value.isdigit():
                    return value
        i = body.find(b"session", i + 1)
    return None


class Client:
    def __init__(self, host, port):
        self.s = socket.create_connection((host, port), timeout=30)
        self.in_threshold = -1
        self.out_threshold = -1

    def exact(self, n):
        buf = b""
        while len(buf) < n:
            part = self.s.recv(n - len(buf))
            if not part:
                raise EOFError("connection closed")
            buf += part
        return buf

    def send(self, pid, payload=b""):
        data = varint(pid) + payload
        if self.out_threshold >= 0:
            if len(data) >= self.out_threshold:
                body = varint(len(data)) + zlib.compress(data)
            else:
                body = varint(0) + data
        else:
            body = data
        self.s.sendall(varint(len(body)) + body)

    def recv(self):
        head = b""
        while True:
            b = self.exact(1)
            head += b
            if not b[0] & 0x80:
                break
        length, _ = read_varint(head)
        body = self.exact(length)
        if self.in_threshold >= 0:
            data_len, i = read_varint(body)
            if data_len:
                try:
                    body = zlib.decompress(body[i:])
                except zlib.error:
                    print("FRAME DEBUG len", len(body), "data_len", data_len, "hex", body[:24].hex(), flush=True)
                    raise
            else:
                body = body[i:]
        pid, i = read_varint(body)
        return pid, body[i:]


class State:
    def __init__(self):
        self.window = None
        self.state_id = 0
        self.dialog_session = None
        self.dialog_body = b""
        self.last_map = None


def handle_server_packet(c, st, pid, body):
    if pid == C_PLAY_KEEPALIVE:
        c.send(S_PLAY_KEEPALIVE, body)
    elif pid == C_PLAY_PACK:
        uuid, url, sha, required = parse_push(body)
        log("PACK PUSH", url, "required" if required else "")
        for action, delay in REPLIES[c.mode]:
            if delay:
                time.sleep(delay)
            c.send(S_PLAY_PACK, uuid + varint(action))
        log("PACK REPLIED", c.mode)
    elif pid == C_PLAY_BOSS:
        uuid = body[:16].hex()
        action, i = read_varint(body, 16)
        names = {0: "ADD", 1: "REMOVE", 2: "PROGRESS", 3: "NAME", 4: "STYLE", 5: "FLAGS"}.get(action, str(action))
        text = readable(body[i:]) if action in (0, 3) else []
        log(f"BOSSBAR {names}", uuid[:12], " | ".join(text))
    elif pid == C_PLAY_ACTIONBAR:
        log("ACTIONBAR", " | ".join(readable(body)))
    elif pid == C_PLAY_CHAT:
        overlay = body[-1]
        log("CHAT", "(actionbar)" if overlay else "", " | ".join(readable(body[:-1])))
    elif pid == C_PLAY_TITLE:
        log("TITLE", " | ".join(readable(body)))
    elif pid == C_PLAY_SUBTITLE:
        log("SUBTITLE", " | ".join(readable(body)))
    elif pid == C_PLAY_TITLES_ANIM:
        if len(body) >= 12:
            log("TITLES_ANIM fade_in/stay/fade_out =", struct.unpack_from(">iii", body, 0))
    elif pid == C_PLAY_TABLIST:
        log("TABLIST", " | ".join(readable(body)))
    elif pid == C_PLAY_SOUND:
        # Holder<SoundEvent>: 0 then an inline identifier, optional fixed range, source, pos...
        holder, i = read_varint(body, 0)
        if holder == 0:
            sid, i = parse_string(body, i)
            has_range = body[i]
            i += 1 + (4 if has_range else 0)
        else:
            sid = f"registry#{holder - 1}"
        source, i = read_varint(body, i)
        x, y, z = struct.unpack_from(">iii", body, i)
        vol, pitch = struct.unpack_from(">ff", body, i + 12)
        log(f"SOUND {sid} source={source} volume={vol:.2f} pitch={pitch:.2f} pos=({x},{y},{z})")
    elif pid == C_PLAY_PARTICLES:
        log("PARTICLES bytes", len(body))
    elif pid == C_PLAY_OPEN_SCREEN:
        # window id, menu type registry id, title component (NBT)
        window, i = read_varint(body, 0)
        _, i = read_varint(body, i)
        st.window = window
        log(f"OPEN_SCREEN window={window}", " | ".join(readable(body[i:])))
    elif pid == C_PLAY_CONTAINER_CONTENT:
        window, i = read_varint(body, 0)
        state_id, i = read_varint(body, i)
        count, i = read_varint(body, i)
        if st.window is None:
            st.window = window
        st.state_id = state_id
        log(f"CONTAINER_CONTENT window={window} state={state_id} slots={count}", " | ".join(readable(body[i:])[:8]))
    elif pid == C_PLAY_CONTAINER_SLOT:
        window, i = read_varint(body, 0)
        state_id, i = read_varint(body, i)
        slot = struct.unpack_from(">h", body, i)[0]
        st.state_id = state_id
        log(f"CONTAINER_SLOT window={window} state={state_id} slot={slot}", " | ".join(readable(body[i + 2 :])[:3]))
    elif pid == C_PLAY_CONTAINER_CLOSE:
        window, _ = read_varint(body, 0)
        log(f"CONTAINER_CLOSE window={window}")
    elif pid == C_PLAY_SHOW_DIALOG:
        # DialogRef: 0 = inline NBT dialog, else a registered dialog id + 1.
        kind, _ = read_varint(body, 0)
        st.dialog_body = body
        st.dialog_session = extract_dialog_session(body)
        log(f"SHOW_DIALOG inline={kind == 0} session={st.dialog_session}", " | ".join(readable(body)[:24]))
    elif pid == C_PLAY_CLEAR_DIALOG:
        log("CLEAR_DIALOG")
    elif pid == C_PLAY_MAP_DATA:
        map_id, i = read_varint(body, 0)
        scale = struct.unpack_from(">b", body, i)[0]
        locked = body[i + 1]
        i += 2
        has_decor = body[i]
        i += 1
        decor = []
        if has_decor:
            n, i = read_varint(body, i)
            for _ in range(n):
                kind, i = read_varint(body, i)
                dx, dz, rot = struct.unpack_from(">bbb", body, i)
                i += 3
                has_name = body[i]
                i += 1
                if has_name:
                    # Component encode = network NBT: a tag type byte, then its payload.
                    i = nbt_payload_end(body, i + 1, body[i])
                decor.append((dx, dz, rot))
        width = body[i]
        i += 1
        patch = None
        if width > 0:
            height = body[i]
            sx = body[i + 1]
            sy = body[i + 2]
            i += 3
            colors, _ = read_varint(body, i)
            patch = (width, height, sx, sy, colors)
        st.last_map = map_id
        patch_text = f"{patch[0]}x{patch[1]}@{patch[2]},{patch[3]} colors={patch[4]}" if patch else "none"
        log(f"MAP id={map_id} scale={scale} locked={locked} decor={decor} patch={patch_text}")
    elif pid in C_PLAY_SCOREBOARD:
        log(f"SCOREBOARD {C_PLAY_SCOREBOARD[pid]}", " | ".join(readable(body)[:8]))
    elif pid == C_PLAY_LOGIN:
        log("PLAY login (joined)")
    elif pid == C_PLAY_DISCONNECT:
        log("PLAY KICK", readable(body))
        return False
    return True


def special_action(c, st, text):
    """Handles the @click/@rename/@dialog/@closecontainer pseudo commands."""
    parts = text.split()
    head = parts[0]
    if head == "@click" and len(parts) >= 2:
        slot = int(parts[1])
        button = int(parts[2]) if len(parts) >= 3 else 0
        mode = int(parts[3]) if len(parts) >= 4 else 0
        if st.window is None:
            log("CLICK skipped: no open container")
            return
        payload = (
            varint(st.window)
            + varint(st.state_id)
            + struct.pack(">h", slot)
            + struct.pack(">b", button)
            + varint(mode)
            + varint(0)  # no predicted changes
            + b"\x00"  # empty carried stack (HashedStack::None)
        )
        c.send(S_PLAY_CONTAINER_CLICK, payload)
        log(f"SENT CLICK window={st.window} state={st.state_id} slot={slot} button={button} mode={mode}")
    elif head == "@rename" and len(parts) >= 2:
        c.send(S_PLAY_RENAME_ITEM, string(text.split(" ", 1)[1]))
        log("SENT RENAME", text.split(" ", 1)[1])
    elif head == "@closecontainer":
        if st.window is not None:
            c.send(S_PLAY_CONTAINER_CLOSE, varint(st.window))
            log(f"SENT CLOSE window={st.window}")
    elif head == "@dialog" and len(parts) >= 2:
        action = parts[1]
        session = st.dialog_session
        if session is None:
            log("DIALOG skipped: no dialog session")
            return
        fields = {"session": ("str", session), "action": ("str", action)}
        for item in parts[2:]:
            key, _, value = item.partition("=")
            if key == "loud":
                fields[key] = ("byte", value not in ("0", "false", ""))
            elif key == "seconds":
                fields[key] = ("float", float(value))
            elif key.isdigit() or key in ("count",):
                fields[key] = ("int", int(value))
            else:
                fields[key] = ("str", value)
        payload_nbt = nbt_network_compound(fields)
        c.send(S_PLAY_CUSTOM_CLICK, string("soulshale-ui:dialog") + varint(len(payload_nbt)) + payload_nbt)
        log(f"SENT DIALOG action={action} session={session} fields={list(fields)}")
    else:
        log("UNKNOWN special action", text)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--mode", choices=REPLIES, default="load")
    ap.add_argument("--seconds", type=float, default=45)
    ap.add_argument(
        "--commands",
        default="",
        help="comma-separated delay:command (chat command, or @click/@rename/@dialog/@closecontainer)",
    )
    args = ap.parse_args()
    schedule = []
    for item in filter(None, args.commands.split(",")):
        delay, command = item.split(":", 1)
        schedule.append((float(delay), command))

    c = Client(HOST, PORT)
    c.mode = args.mode
    st = State()
    c.send(0, varint(PROTOCOL) + string(HOST) + struct.pack(">H", PORT) + varint(2))
    c.send(S_LOGIN_HELLO, string(NAME) + offline_uuid(NAME))

    threshold = -1
    while True:
        pid, body = c.recv()
        if pid == C_LOGIN_COMPRESSION:
            threshold, _ = read_varint(body)
            log("LOGIN compression threshold", threshold)
        elif pid == C_LOGIN_OPTIONS:
            c.send(S_LOGIN_OPTIONS_APPLIED)
        elif pid == C_LOGIN_FINISHED:
            c.send(S_LOGIN_ACK)
            # The compression layer starts after the acknowledgement, in both directions.
            if threshold >= 0:
                c.in_threshold = threshold
                c.out_threshold = threshold
            break
        elif pid == C_LOGIN_KEY:
            log("LOGIN server asked for encryption: set online-mode=false")
            return 1
        else:
            log("LOGIN other packet", pid, readable(body))
            if pid == 0:
                return 1

    info = (
        string("en_us")
        + struct.pack("b", 2)  # view distance
        + varint(0)  # chat visibility: full
        + b"\x01"  # chat colors
        + b"\x00"  # skin parts
        + varint(1)  # main hand: right
        + b"\x00\x00"  # text filtering, allows listing
        + varint(0)  # particle status: all
    )
    c.send(S_CFG_CLIENT_INFO, info)
    while True:
        pid, body = c.recv()
        log("CONFIG recv", pid, len(body), body[:16].hex())
        if pid == C_CFG_KNOWN:
            packs, i = read_varint(body)
            out = varint(packs)
            for _ in range(packs):
                ns, i = parse_string(body, i)
                path, i = parse_string(body, i)
                version, i = parse_string(body, i)
                out += string(ns) + string(path) + string(version)
            c.send(S_CFG_KNOWN, out)
        elif pid == C_CFG_KEEPALIVE:
            c.send(S_CFG_KEEPALIVE, body)
        elif pid == C_CFG_PING:
            c.send(S_CFG_PONG, body)
        elif pid == C_CFG_CONDUCT:
            c.send(S_CFG_ACCEPT_CONDUCT)
        elif pid == C_CFG_PACK:
            uuid, url, sha, _ = parse_push(body)
            log("CONFIG PACK PUSH", url)
            for action, _ in REPLIES[args.mode]:
                c.send(S_CFG_PACK, uuid + varint(action))
        elif pid == C_CFG_FINISH:
            c.send(S_CFG_FINISH)
            break
        elif pid == C_CFG_DISCONNECT:
            log("CONFIG KICK", readable(body))
            log("CONFIG KICK hex", body.hex())
            return 1
    log("PLAY entered")
    # Leave the death screen if a previous run of this bot was killed (client_command: respawn).
    c.send(S_PLAY_CLIENT_COMMAND, varint(0))

    start = time.time()
    while time.time() - start < args.seconds:
        for due, command in list(schedule):
            if time.time() - start >= due:
                if command.startswith("@"):
                    special_action(c, st, command)
                else:
                    c.send(S_PLAY_CHAT_COMMAND, string(command))
                    log("SENT COMMAND", command)
                schedule.remove((due, command))
        try:
            pid, body = c.recv()
        except (EOFError, socket.timeout, ConnectionError) as e:
            log("PLAY ended:", e)
            break
        if not handle_server_packet(c, st, pid, body):
            break
    c.s.close()
    log("CLIENT DONE")
    return 0


if __name__ == "__main__":
    sys.exit(main())
