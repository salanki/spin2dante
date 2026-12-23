#!/usr/bin/env python3
"""Send a scheduled 1 kHz tone and change gain while audio is buffered."""

import asyncio
import json
import math
from pathlib import Path
import struct
import time

import websockets

SAMPLE_RATE = 48_000
CHUNK_FRAMES = 480
CHUNK_US = 10_000
LEAD_US = 400_000
TARGET_VOLUME = 50
START = Path("/shared/start_audio")


def now_us():
    return time.monotonic_ns() // 1000


def message(kind, payload):
    return json.dumps({"type": kind, "payload": payload})


def tone():
    # Ten complete periods per chunk, identical signed 24-bit stereo channels.
    pcm = bytearray()
    for i in range(CHUNK_FRAMES):
        sample = int(0x3FFFFF * math.sin(2 * math.pi * 1000 * i / SAMPLE_RATE))
        pcm.extend(struct.pack("<i", sample)[:3] * 2)
    return pcm


async def serve_clock(ws, ready):
    exchanges = 0
    async for raw in ws:
        msg = json.loads(raw)
        if msg["type"] == "client/time":
            await ws.send(message("server/time", {
                "client_transmitted": msg["payload"]["client_transmitted"],
                "server_received": now_us(),
                "server_transmitted": now_us(),
            }))
            exchanges += 1
            if exchanges >= 4:
                ready.set()


async def handle_client(ws):
    await ws.recv()  # client/hello
    await ws.send(message("server/hello", {
        "server_id": "volume-test",
        "name": "Volume Test Server",
        "version": 1,
        "active_roles": ["player@v1"],
        "connection_reason": "playback",
    }))
    ready = asyncio.Event()
    async with asyncio.TaskGroup() as tasks:
        tasks.create_task(serve_clock(ws, ready))
        await asyncio.wait_for(ready.wait(), timeout=10)
        while not START.exists():
            await asyncio.sleep(0.1)

        await ws.send(message("stream/start", {
            "player": {"codec": "pcm", "sample_rate": SAMPLE_RATE, "channels": 2, "bit_depth": 24}
        }))
        pcm = tone()
        start = now_us() + LEAD_US
        for i in range(800):
            timestamp = start + i * CHUNK_US
            await asyncio.sleep((timestamp - LEAD_US - now_us()) / 1_000_000)
            if i == 400:
                command_us = now_us() - start
                await ws.send(message("server/command", {
                    "player": {"command": "volume", "volume": TARGET_VOLUME}
                }))
            await ws.send(struct.pack(">Bq", 4, timestamp) + pcm)

        Path("/shared/volume.json").write_text(json.dumps({
            "command_us": command_us, "volume": TARGET_VOLUME,
        }))
        # Keep serving client/time until the validator finishes the capture.


async def main():
    async with websockets.serve(handle_client, "0.0.0.0", 8927):
        await asyncio.Future()


if __name__ == "__main__":
    asyncio.run(main())
