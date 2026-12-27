#!/usr/bin/env python3
"""Fake eD2k server for trying rustmule without the real network.

    python3 scripts/fake_server.py                      # 127.0.0.1:4661, obfuscated
    RUSTMULE_SERVERS=127.0.0.1:4661 RUSTMULE_ALLOW_PRIVATE_PEERS=true cargo run -p rustmuled

It speaks eMule's protocol obfuscation (Diffie-Hellman + RC4) like a modern
eserver, accepts a login, sends a welcome message, answers searches with
made-up results and GetSources with made-up sources.

To test real transfers, point it at a real client (e.g. aMule) as a source:

    python3 scripts/fake_server.py --source 127.0.0.1:14700:<USERHASH_HEX> \\
        --file "<ed2k link of a file that client shares>"

Options:
    --port N          TCP port (UDP status replies on N+4)
    --plain           accept only unobfuscated connections (old servers)
    --source A:P:H    answer every GetSources with this obfuscated source
    --file LINK       also return this file in every search
"""

import argparse
import asyncio
import hashlib
import os
import random
import struct
import urllib.parse

# --- eMule obfuscation (see crates/ed2k-proto/src/obfuscation.rs) ----------

DH768_P = int.from_bytes(bytes.fromhex(
    "F2BF52C55F587ADD5371A936E886EB3C6217A33EC34CB40DC73A41A643AFFCE7"
    "21FC286366535BDBCE259F2286DA4A91B207CBAA5255D4F61CCEAED45AD5E074"
    "7DF7781828105F340F762387F88B289142FB42688F05150F548B5F436AF70DF3"), "big")
MAGIC_SYNC = 0x835E6FC4
PROTOCOL_BYTES = (0xE3, 0xC5, 0xD4)


class RC4:
    def __init__(self, key: bytes):
        s = list(range(256))
        j = 0
        for i in range(256):
            j = (j + s[i] + key[i % len(key)]) & 0xFF
            s[i], s[j] = s[j], s[i]
        self.s, self.i, self.j = s, 0, 0
        self.crypt(bytes(1024))  # discard

    def crypt(self, data: bytes) -> bytes:
        s, i, j = self.s, self.i, self.j
        out = bytearray(len(data))
        for n, b in enumerate(data):
            i = (i + 1) & 0xFF
            j = (j + s[i]) & 0xFF
            s[i], s[j] = s[j], s[i]
            out[n] = b ^ s[(s[i] + s[j]) & 0xFF]
        self.i, self.j = i, j
        return bytes(out)


class Stream:
    """Reader/writer pair with optional RC4 in each direction."""

    def __init__(self, reader, writer, recv=None, send=None, prefix=b""):
        self.r, self.w, self.recv, self.send, self.buf = reader, writer, recv, send, prefix

    async def read(self, n: int) -> bytes:
        while len(self.buf) < n:
            chunk = await self.r.read(65536)
            if not chunk:
                raise asyncio.IncompleteReadError(self.buf, n)
            self.buf += self.recv.crypt(chunk) if self.recv else chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def write(self, data: bytes):
        self.w.write(self.send.crypt(data) if self.send else data)

    async def drain(self):
        await self.w.drain()


async def accept_obfuscated(reader, writer, allow_plain: bool) -> Stream:
    first = await reader.readexactly(1)
    if first[0] in PROTOCOL_BYTES:
        if not allow_plain:
            raise ConnectionError("plain connection refused")
        return Stream(reader, writer, prefix=first)
    client_pub = int.from_bytes(await reader.readexactly(96), "big")
    padlen = (await reader.readexactly(1))[0]
    await reader.readexactly(padlen)
    if not 1 < client_pub < DH768_P - 1:
        raise ConnectionError("degenerate DH value")
    b = int.from_bytes(os.urandom(16), "big")
    writer.write(pow(2, b, DH768_P).to_bytes(96, "big"))
    shared = pow(client_pub, b, DH768_P).to_bytes(96, "big")
    send = RC4(hashlib.md5(shared + bytes([203])).digest())
    recv = RC4(hashlib.md5(shared + bytes([34])).digest())
    pad = os.urandom(random.randint(0, 15))
    writer.write(send.crypt(struct.pack("<IBBB", MAGIC_SYNC, 0, 0, len(pad)) + pad))
    await writer.drain()
    head = recv.crypt(await reader.readexactly(6))
    if struct.unpack_from("<I", head)[0] != MAGIC_SYNC:
        raise ConnectionError("bad magic from client")
    recv.crypt(await reader.readexactly(head[5]))
    return Stream(reader, writer, recv=recv, send=send)


# --- eD2k messages -----------------------------------------------------------

def packet(opcode: int, payload: bytes) -> bytes:
    return struct.pack("<BIB", 0xE3, len(payload) + 1, opcode) + payload


def s16(text: str) -> bytes:
    raw = text.encode()
    return struct.pack("<H", len(raw)) + raw


def tag_str(tid: int, value: str) -> bytes:
    return b"\x02" + struct.pack("<H", 1) + bytes([tid]) + s16(value)


def tag_u32(tid: int, value: int) -> bytes:
    return b"\x03" + struct.pack("<H", 1) + bytes([tid]) + struct.pack("<I", value)


CATALOG = [
    ("debian-13.2.0-amd64-netinst.iso", 754_974_720, "Iso"),
    ("ubuntu-26.04-desktop-amd64.iso", 6_234_112_000, "Iso"),
    ("Big Buck Bunny (2008) 1080p.mkv", 928_670_754, "Video"),
    ("Sintel (2010) 4K.mkv", 4_351_000_000, "Video"),
    ("Kevin MacLeod - Local Forecast.mp3", 7_340_032, "Audio"),
    ("Blender 4.5 manual.pdf", 48_234_496, "Doc"),
    ("public-domain-books-collection.zip", 1_288_490_188, "Arc"),
    ("Sintel (2010) 4K ESPAÑOL COMPLETA.exe", 2_097_152, "Pro"),
]

# Extra tags some results carry, as eservers send them: media information
# and the users' rating (eMule reads it as the low nibble divided by 3).
EXTRA_TAGS = {
    "Kevin MacLeod - Local Forecast.mp3": [
        ("str", 0xD0, "Kevin MacLeod"), ("str", 0xD1, "Royalty Free"), ("str", 0xD2, "Local Forecast"),
        ("u32", 0xD3, 263), ("u32", 0xD4, 320), ("str", 0xD5, "mp3"), ("u32", 0xF7, 15),
    ],
    "Sintel (2010) 4K.mkv": [("u32", 0xD3, 888), ("u32", 0xD4, 12_000), ("str", 0xD5, "h264"), ("u32", 0xF7, 12)],
    "Big Buck Bunny (2008) 1080p.mkv": [("u32", 0xD3, 596), ("str", 0xD5, "h264")],
    "Sintel (2010) 4K ESPAÑOL COMPLETA.exe": [("u32", 0xF7, 3)],
}


def results_for(query: str, extra):
    words = [w for w in query.lower().split() if len(w) > 1]
    hits = [(hashlib.md5(n.encode()).digest(), n, s, t) for n, s, t in CATALOG
            if not words or any(w in n.lower() for w in words)] or \
           [(hashlib.md5(n.encode()).digest(), n, s, t) for n, s, t in CATALOG[:3]]
    if extra:
        hits.insert(0, extra)
    body = struct.pack("<I", len(hits))
    for h, name, size, ftype in hits:
        body += h + struct.pack("<IH", 0, 0)
        tags = [tag_str(0x01, name), tag_u32(0x02, size & 0xFFFFFFFF), tag_str(0x03, ftype),
                tag_u32(0x15, random.randint(1, 250)), tag_u32(0x30, random.randint(0, 40))]
        if size >> 32:
            tags.append(tag_u32(0x3A, size >> 32))
        for kind, tid, value in EXTRA_TAGS.get(name, []):
            tags.append(tag_str(tid, value) if kind == "str" else tag_u32(tid, value))
        body += struct.pack("<I", len(tags)) + b"".join(tags)
    return body + b"\x00"


def search_text(payload: bytes) -> str:
    i = 0
    while i < len(payload):
        if payload[i] == 0x01 and i + 3 <= len(payload):
            n = struct.unpack_from("<H", payload, i + 1)[0]
            return payload[i + 3: i + 3 + n].decode(errors="replace")
        i += 1
    return ""


def parse_link(link: str):
    parts = link.strip().split("|")
    name = urllib.parse.unquote(parts[2])
    return bytes.fromhex(parts[4]), name, int(parts[3]), "Pro"


class Server:
    def __init__(self, args):
        self.args = args
        self.extra = parse_link(args.file) if args.file else None
        self.source = None
        if args.source:
            ip, port, uh = args.source.split(":")
            self.source = (bytes(int(x) for x in ip.split(".")), int(port), bytes.fromhex(uh))

    async def handle(self, reader, writer):
        peer = writer.get_extra_info("peername")
        try:
            s = await accept_obfuscated(reader, writer, allow_plain=self.args.plain)
            print("client", peer, "obfuscated" if s.send else "plain")
            while True:
                _proto, size, opcode = struct.unpack("<BIB", await s.read(6))
                payload = await s.read(size - 1)
                if opcode == 0x01:  # login
                    s.write(packet(0x38, s16("Bienvenido al servidor de pruebas de rustmule")))
                    ident = b"\x00" * 16 + bytes([127, 0, 0, 1]) + struct.pack("<H", self.args.port)
                    ident += struct.pack("<I", 2) + tag_str(0x01, "rustmule test server") + tag_str(0x0B, "Servidor falso local")
                    s.write(packet(0x41, ident))
                    client_id = struct.unpack("<I", bytes([88, 12, 34, 56]))[0]
                    s.write(packet(0x40, struct.pack("<IIIII", client_id, 0x0400, self.args.port, client_id, self.args.port)))
                    s.write(packet(0x34, struct.pack("<II", 412_337, 98_765_432)))
                elif opcode == 0x16:
                    q = search_text(payload)
                    print("search", q)
                    await asyncio.sleep(0.3)
                    s.write(packet(0x33, results_for(q, self.extra)))
                elif opcode == 0x19:  # plain get sources: no crypt data, like real servers
                    h = payload[:16]
                    if self.source:
                        ip, port, _uh = self.source
                        s.write(packet(0x42, h + bytes([1]) + ip + struct.pack("<H", port)))
                elif opcode == 0x23:  # get sources obfu: crypt options + user hash
                    h = payload[:16]
                    if self.source:
                        ip, port, uh = self.source
                        body = h + bytes([1]) + ip + struct.pack("<H", port) + bytes([0x87]) + uh
                        s.write(packet(0x44, body))
                        print("sources for", h.hex(), "->", self.args.source)
                    else:
                        n = random.randint(3, 25)
                        body = h + bytes([n])
                        for _ in range(n):
                            ip = bytes([random.randint(1, 223), random.randint(0, 255),
                                        random.randint(0, 255), random.randint(1, 254)])
                            body += ip + struct.pack("<H", 4662) + bytes([0x87]) + os.urandom(16)
                        s.write(packet(0x44, body))
                elif opcode == 0x14:
                    s.write(packet(0x32, bytes([1]) + bytes([45, 82, 80, 155]) + struct.pack("<H", 5687)))
                await s.drain()
        except (asyncio.IncompleteReadError, ConnectionError) as e:
            print("client left", peer, e)

    async def udp(self):
        loop = asyncio.get_running_loop()
        port = self.args.port

        class Proto(asyncio.DatagramProtocol):
            def connection_made(self, transport):
                self.t = transport

            def datagram_received(self, data, addr):
                if len(data) >= 6 and data[:2] == b"\xe3\x96":
                    r = b"\xe3\x97" + data[2:6] + struct.pack("<7I", 412_337, 98_765_432, 500_000, 0, 0, 0x0400, 0)
                    r += struct.pack("<HHI", 0, port, 0)
                    self.t.sendto(r, addr)

        await loop.create_datagram_endpoint(Proto, local_addr=("127.0.0.1", port + 4))


async def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--port", type=int, default=4661)
    ap.add_argument("--plain", action="store_true")
    ap.add_argument("--source")
    ap.add_argument("--file")
    args = ap.parse_args()
    srv = Server(args)
    server = await asyncio.start_server(srv.handle, "127.0.0.1", args.port)
    await srv.udp()
    print(f"fake eD2k server on 127.0.0.1:{args.port} ({'plain' if args.plain else 'obfuscated'})")
    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    asyncio.run(main())
