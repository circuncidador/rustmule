#!/usr/bin/env python3
"""Tiny fake eD2k server for trying the UI without the real network.

    python3 scripts/fake_server.py            # listens on 127.0.0.1:4661
    RUSTMULE_SERVERS=127.0.0.1:4661 cargo run -p rustmuled

It accepts a login, sends a welcome message, answers searches with made-up
results and GetSources with made-up sources.
"""

import asyncio
import hashlib
import random
import struct
import sys

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 4661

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
    ("LibreOffice_25.8_Win_x86-64.msi", 352_321_536, "Pro"),
    ("public-domain-books-collection.zip", 1_288_490_188, "Arc"),
]

def results_for(query: str) -> bytes:
    words = [w for w in query.lower().split() if len(w) > 1]
    hits = [c for c in CATALOG if not words or any(w in c[0].lower() for w in words)] or CATALOG[:4]
    body = struct.pack("<I", len(hits))
    for name, size, ftype in hits:
        body += hashlib.md5(name.encode()).digest()
        body += struct.pack("<IH", 0, 0)
        tags = [
            tag_str(0x01, name),
            tag_u32(0x02, size & 0xFFFFFFFF),
            tag_str(0x03, ftype),
            tag_u32(0x15, random.randint(1, 250)),
            tag_u32(0x30, random.randint(0, 40)),
        ]
        if size >> 32:
            tags.append(tag_u32(0x3A, size >> 32))
        if ftype == "Audio":
            tags += [tag_str(0xD0, "Kevin MacLeod"), tag_u32(0xD3, 213), tag_u32(0xD4, 320)]
        body += struct.pack("<I", len(tags)) + b"".join(tags)
    return body + b"\x00"

def search_text(payload: bytes) -> str:
    # Find the first keyword term (0x01 + u16 len + text).
    i = 0
    while i < len(payload):
        if payload[i] == 0x01 and i + 3 <= len(payload):
            n = struct.unpack_from("<H", payload, i + 1)[0]
            return payload[i + 3 : i + 3 + n].decode(errors="replace")
        i += 1
    return ""

async def handle(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
    peer = writer.get_extra_info("peername")
    print("client", peer)
    try:
        while True:
            header = await reader.readexactly(6)
            _proto, size, opcode = struct.unpack("<BIB", header)
            payload = await reader.readexactly(size - 1)
            if opcode == 0x01:  # login
                writer.write(packet(0x38, s16("Bienvenido al servidor de pruebas de rustmule")))
                writer.write(packet(0x38, s16("server version 17.15 (fake)")))
                ident = b"\x00" * 16 + bytes([127, 0, 0, 1]) + struct.pack("<H", PORT)
                ident += struct.pack("<I", 2) + tag_str(0x01, "rustmule test server") + tag_str(0x0B, "Servidor falso local")
                writer.write(packet(0x41, ident))
                client_id = struct.unpack("<I", bytes([88, 12, 34, 56]))[0]
                writer.write(packet(0x40, struct.pack("<II", client_id, 0)))
                writer.write(packet(0x34, struct.pack("<II", 412_337, 98_765_432)))
            elif opcode == 0x16:  # search
                q = search_text(payload)
                print("search", q)
                await asyncio.sleep(0.4)
                writer.write(packet(0x33, results_for(q)))
            elif opcode == 0x19:  # get sources
                h = payload[:16]
                n = random.randint(3, 25)
                body = h + bytes([n])
                for _ in range(n):
                    ip = bytes([random.randint(1, 223), random.randint(0, 255), random.randint(0, 255), random.randint(1, 254)])
                    body += ip + struct.pack("<H", 4662)
                writer.write(packet(0x42, body))
            elif opcode == 0x14:  # server list
                body = bytes([2]) + bytes([10, 0, 0, 5]) + struct.pack("<H", 4661) + bytes([10, 0, 0, 6]) + struct.pack("<H", 4242)
                writer.write(packet(0x32, body))
            await writer.drain()
    except (asyncio.IncompleteReadError, ConnectionResetError):
        print("client left", peer)

async def main() -> None:
    server = await asyncio.start_server(handle, "127.0.0.1", PORT)
    print(f"fake eD2k server on 127.0.0.1:{PORT}")
    async with server:
        await server.serve_forever()

if __name__ == "__main__":
    asyncio.run(main())
