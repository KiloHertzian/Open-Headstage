#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Self-hosted Personal Stream Relay for Open Headstage (Linux, macOS, Windows).

For personal acoustic experimentation and private, non-commercial listening:
streams unencrypted PCM/WAV audio from a virtual audio sink on YOUR OWN computer
over home Wi-Fi LAN or your own private VPN into the Open Headstage Android
app — with zero central servers or third-party cloud hops.

Features:
- Strict private-network guard: accepts connections ONLY from loopback, RFC 1918
  private LAN (10/8, 172.16/12, 192.168/16), link-local/ULA IPv6, or RFC 6598 CGNAT VPN.
  Public internet addresses receive HTTP 403.
- Anti-jitter streaming: frames exact 20 ms stereo blocks, sets `TCP_NODELAY` to
  eliminate Nagle + delayed-ACK micro-stutters, and bursts a 280 ms pre-roll ring
  buffer on connect so Android starts with an instant Wi-Fi jitter cushion.

Examples:
  # Auto-capture default desktop/virtual monitor on Linux (PipeWire/PulseAudio) or macOS (BlackHole via ffmpeg):
  python3 tools/personal_stream_relay.py --auto

  # Read raw 44.1 kHz stereo s16le PCM from a named FIFO or stdin pipe (e.g. librespot / ffmpeg):
  python3 tools/personal_stream_relay.py --fifo /tmp/headstage-audio.fifo
  ffmpeg -loglevel quiet -i ... -f s16le -ar 44100 -ac 2 - | python3 tools/personal_stream_relay.py --stdin
"""
from __future__ import annotations

import argparse
import collections
import ipaddress
import json
import os
import platform
import queue
import shutil
import socket
import struct
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import BinaryIO

RATE = 44_100
CHANNELS = 2
SAMPLE_BYTES = 2
FRAME_BYTES = CHANNELS * SAMPLE_BYTES
BYTES_PER_S = RATE * FRAME_BYTES  # 176,400 B/s
CHUNK_S = 0.020  # 20 ms = 882 stereo frames = 3,528 bytes
CHUNK_BYTES = (int(BYTES_PER_S * CHUNK_S) // FRAME_BYTES) * FRAME_BYTES
PREROLL_CHUNKS = 14  # 280 ms instant anti-jitter cushion on connect
MAX_CLIENT_CHUNKS = 75  # 1.5 s max client backlog


def is_private_client(raw_ip: str) -> bool:
    """Allow loopback, RFC 1918 private LAN, IPv6 ULA/link-local, and RFC 6598 CGNAT (private VPN)."""
    clean = raw_ip.split("%", 1)[0]
    if clean.startswith("::ffff:"):
        clean = clean[7:]
    try:
        addr = ipaddress.ip_address(clean)
    except ValueError:
        return False
    if isinstance(addr, ipaddress.IPv4Address):
        octets = addr.packed
        a, b = octets[0], octets[1]
        return (
            a == 127
            or a == 10
            or (a == 172 and 16 <= b <= 31)
            or (a == 192 and b == 168)
            or (a == 100 and 64 <= b <= 127)
        )
    return addr.is_loopback or addr.is_private or addr.is_link_local


def wav_stream_header(rate: int = RATE, channels: int = CHANNELS, bits: int = 16) -> bytes:
    byte_rate = rate * channels * (bits // 8)
    block_align = channels * (bits // 8)
    stream_len = 0x7FFF_FFFF
    return struct.pack(
        "<4sI4s4sIHHIIHH4sI",
        b"RIFF",
        stream_len,
        b"WAVE",
        b"fmt ",
        16,
        1,
        channels,
        rate,
        byte_rate,
        block_align,
        bits,
        b"data",
        stream_len,
    )


class LiveBroadcaster:
    def __init__(self, preroll_chunks: int = PREROLL_CHUNKS, max_chunks: int = MAX_CLIENT_CHUNKS) -> None:
        self._lock = threading.Lock()
        self._clients: set[queue.Queue[bytes]] = set()
        self._preroll: collections.deque[bytes] = collections.deque(maxlen=preroll_chunks)
        self._max_chunks = max_chunks
        self.bytes_in = 0
        self.frames_in = 0

    def subscribe(self) -> queue.Queue[bytes]:
        q: queue.Queue[bytes] = queue.Queue(maxsize=self._max_chunks)
        with self._lock:
            if self._preroll:
                for blk in self._preroll:
                    try:
                        q.put_nowait(blk)
                    except queue.Full:
                        break
            else:
                silence = b"\x00" * CHUNK_BYTES
                for _ in range(self._preroll.maxlen or PREROLL_CHUNKS):
                    q.put_nowait(silence)
            self._clients.add(q)
        return q

    def unsubscribe(self, q: queue.Queue[bytes]) -> None:
        with self._lock:
            self._clients.discard(q)

    def client_count(self) -> int:
        with self._lock:
            return len(self._clients)

    def publish(self, chunk: bytes) -> None:
        if not chunk:
            return
        self.bytes_in += len(chunk)
        self.frames_in += len(chunk) // FRAME_BYTES
        with self._lock:
            self._preroll.append(chunk)
            clients = list(self._clients)
        for q in clients:
            try:
                q.put_nowait(chunk)
            except queue.Full:
                try:
                    q.get_nowait()
                except queue.Empty:
                    pass
                try:
                    q.put_nowait(chunk)
                except queue.Full:
                    pass


class ChunkFramer:
    def __init__(self, chunk_bytes: int = CHUNK_BYTES) -> None:
        self._buf = bytearray()
        self._chunk_bytes = chunk_bytes

    def push(self, raw: bytes) -> list[bytes]:
        if not raw:
            return []
        self._buf.extend(raw)
        out: list[bytes] = []
        while len(self._buf) >= self._chunk_bytes:
            out.append(bytes(self._buf[: self._chunk_bytes]))
            del self._buf[: self._chunk_bytes]
        return out


def stream_reader_loop(stream: BinaryIO, bc: LiveBroadcaster, stop: threading.Event, pace: bool) -> None:
    framer = ChunkFramer(CHUNK_BYTES)
    due = time.monotonic()
    while not stop.is_set():
        raw = stream.read(CHUNK_BYTES)
        if not raw:
            time.sleep(0.01)
            continue
        for blk in framer.push(raw):
            if pace:
                now = time.monotonic()
                if due < now - 0.150 or due < now:
                    due = now
                due += len(blk) / BYTES_PER_S
                delay = due - time.monotonic() - 0.040
                if delay > 0:
                    time.sleep(delay)
            bc.publish(blk)


def ensure_isolated_null_sink(sink_name: str = "open_headstage_relay") -> str:
    """Creates a silent PipeWire/PulseAudio virtual null sink so routed apps never play on PC speakers."""
    if not shutil.which("pactl"):
        raise RuntimeError("`pactl` is required for --isolated-sink on Linux")
    orig_default = subprocess.run(["pactl", "get-default-sink"], capture_output=True, text=True).stdout.strip()
    sinks = subprocess.run(["pactl", "list", "short", "sinks"], capture_output=True, text=True).stdout
    existing = [line.split()[1] for line in sinks.splitlines() if len(line.split()) >= 2]
    if sink_name not in existing:
        subprocess.run(
            [
                "pactl",
                "load-module",
                "module-null-sink",
                f"sink_name={sink_name}",
                "format=s16le",
                f"rate={RATE}",
                f"channels={CHANNELS}",
                "sink_properties=device.description=Open_Headstage_Silent_Relay",
            ],
            check=True,
            capture_output=True,
        )
    if orig_default and orig_default != sink_name:
        subprocess.run(["pactl", "set-default-sink", orig_default], capture_output=True)
    subprocess.run(["pactl", "set-sink-mute", sink_name, "0"], capture_output=True)
    subprocess.run(["pactl", "set-sink-volume", sink_name, "100%"], capture_output=True)
    return f"{sink_name}.monitor"


def start_auto_capture_process(device: str, isolated_sink: bool = False) -> tuple[subprocess.Popen[bytes], bool]:
    sys_name = platform.system().lower()
    if sys_name == "linux":
        if shutil.which("parec"):
            cmd = ["parec", "--format=s16le", f"--rate={RATE}", f"--channels={CHANNELS}", "--raw", "--latency-msec=40"]
            if isolated_sink and not device:
                mon = ensure_isolated_null_sink()
                cmd.append(f"--device={mon}")
                return subprocess.Popen(cmd, stdout=subprocess.PIPE), True
            if device:
                cmd.append(f"--device={device}")
                is_silent = "null" in device.lower() or "headstage" in device.lower()
                return subprocess.Popen(cmd, stdout=subprocess.PIPE), is_silent
            else:
                # Try default sink monitor automatically via pactl
                if shutil.which("pactl"):
                    res = subprocess.run(["pactl", "get-default-sink"], capture_output=True, text=True)
                    sink = res.stdout.strip()
                    if sink:
                        cmd.append(f"--device={sink}.monitor")
            return subprocess.Popen(cmd, stdout=subprocess.PIPE), False
    if sys_name == "darwin" and shutil.which("ffmpeg"):
        src = device or ":BlackHole 2ch"
        cmd = [
            "ffmpeg", "-nostdin", "-loglevel", "error",
            "-f", "avfoundation", "-i", src,
            "-f", "s16le", "-ar", str(RATE), "-ac", str(CHANNELS), "-",
        ]
        return subprocess.Popen(cmd, stdout=subprocess.PIPE), "blackhole" in src.lower()
    if sys_name == "windows" and shutil.which("ffmpeg"):
        if not device:
            raise RuntimeError("On Windows, pass --device 'audio=CABLE Output (VB-Audio Virtual Cable)' (or pipe via --stdin)")
        cmd = [
            "ffmpeg", "-nostdin", "-loglevel", "error",
            "-f", "dshow", "-i", device,
            "-f", "s16le", "-ar", str(RATE), "-ac", str(CHANNELS), "-",
        ]
        return subprocess.Popen(cmd, stdout=subprocess.PIPE), "cable" in device.lower()
    raise RuntimeError(
        "Could not start automatic desktop capture (install PipeWire/PulseAudio `parec` on Linux, "
        "or `ffmpeg` + BlackHole/VB-Cable on macOS/Windows, or pipe PCM via `--stdin` / `--fifo`)."
    )


def discover_local_urls(port: int) -> list[str]:
    urls = [f"http://127.0.0.1:{port}/stream"]
    seen = {"127.0.0.1"}
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ip = info[4][0]
            if ip not in seen and is_private_client(ip):
                seen.add(ip)
                urls.append(f"http://{ip}:{port}/stream")
    except OSError:
        pass
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("192.0.2.1", 80))
        ip = s.getsockname()[0]
        s.close()
        if ip not in seen and is_private_client(ip):
            seen.add(ip)
            urls.append(f"http://{ip}:{port}/stream")
    except OSError:
        pass
    if shutil.which("ip"):
        res = subprocess.run(["ip", "-4", "-o", "addr", "show"], capture_output=True, text=True)
        for line in res.stdout.splitlines():
            parts = line.split()
            for idx, tok in enumerate(parts):
                if tok == "inet" and idx + 1 < len(parts):
                    ip = parts[idx + 1].split("/", 1)[0].strip()
                    if ip and ip != "127.0.0.1" and ip not in seen and is_private_client(ip):
                        seen.add(ip)
                        urls.append(f"http://{ip}:{port}/stream")
    return urls


def make_handler(bc: LiveBroadcaster, title: str, silent_sink: bool = False):
    header = wav_stream_header()

    class Handler(BaseHTTPRequestHandler):
        server_version = "open-headstage-personal-relay/1.0"
        protocol_version = "HTTP/1.0"

        def do_GET(self) -> None:  # noqa: N802
            if not is_private_client(self.client_address[0]):
                self.send_error(403, "Private LAN, private VPN, or loopback required")
                return
            path = self.path.split("?", 1)[0]
            if path == "/healthz":
                body = json.dumps(
                    {
                        "ok": True,
                        "clients": bc.client_count(),
                        "frames_in": bc.frames_in,
                        "rate": RATE,
                        "channels": CHANNELS,
                        "preroll_ms": int(PREROLL_CHUNKS * CHUNK_S * 1000),
                        "speaker_isolation": "silent-virtual-sink" if silent_sink else "shared-monitor",
                    }
                ).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if path != "/stream":
                self.send_error(404)
                return

            try:
                self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 262144)
            except OSError:
                pass

            q = bc.subscribe()
            try:
                self.send_response(200)
                self.send_header("Content-Type", "audio/wav")
                self.send_header("Cache-Control", "no-cache, no-store")
                self.send_header("Connection", "close")
                self.send_header("X-Stream-Title", title)
                if silent_sink:
                    self.send_header("X-Headstage-Speaker-Isolation", "silent-virtual-sink")
                self.end_headers()
                self.wfile.write(header)
                burst = bytearray()
                while True:
                    try:
                        burst.extend(q.get_nowait())
                    except queue.Empty:
                        break
                if burst:
                    self.wfile.write(burst)
                self.wfile.flush()

                while True:
                    try:
                        chunk = q.get(timeout=1.0)
                    except queue.Empty:
                        chunk = b"\x00" * CHUNK_BYTES
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError, OSError):
                pass
            finally:
                bc.unsubscribe(q)

    return Handler


class ReusableHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def main() -> int:
    ap = argparse.ArgumentParser(description="Self-hosted personal WAV stream relay for Open Headstage Android")
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--auto", action="store_true", help="Auto-capture computer audio (PipeWire/PulseAudio or ffmpeg+BlackHole)")
    src.add_argument("--fifo", help="Read 44.1 kHz stereo s16le PCM from a named FIFO path")
    src.add_argument("--stdin", action="store_true", help="Read 44.1 kHz stereo s16le PCM from standard input")
    ap.add_argument("--device", default="", help="Optional capture device/monitor name for --auto")
    ap.add_argument("--isolated-sink", action="store_true", help="Create/capture a silent virtual null sink on Linux so audio never plays on PC speakers")
    ap.add_argument("--bind", default="0.0.0.0", help="Bind address (default 0.0.0.0; public IPs are still blocked by private-IP guard)")
    ap.add_argument("--port", type=int, default=47902, help="TCP port (default 47902)")
    ap.add_argument("--title", default="Personal Relay", help="Stream label shown in Open Headstage")
    ap.add_argument("--pace", action="store_true", help="Pace faster-than-realtime FIFO decoders (e.g. librespot pipe)")
    args = ap.parse_args()

    bc = LiveBroadcaster()
    stop = threading.Event()
    proc: subprocess.Popen[bytes] | None = None
    fifo_fd: int | None = None

    silent_sink = False
    try:
        if args.auto:
            proc, silent_sink = start_auto_capture_process(args.device, args.isolated_sink)
            assert proc.stdout is not None
            reader_stream: BinaryIO = proc.stdout
            pace = False
        elif args.stdin:
            reader_stream = sys.stdin.buffer
            pace = args.pace
            silent_sink = True
        else:
            p = Path(args.fifo)
            p.parent.mkdir(parents=True, exist_ok=True)
            if not p.exists():
                os.mkfifo(p, 0o600)
            fifo_fd = os.open(p, os.O_RDWR)
            reader_stream = os.fdopen(fifo_fd, "rb", buffering=0)
            fifo_fd = None
            pace = args.pace
            silent_sink = True

        t = threading.Thread(target=stream_reader_loop, args=(reader_stream, bc, stop, pace), daemon=True)
        t.start()

        server = ReusableHTTPServer((args.bind, args.port), make_handler(bc, args.title, silent_sink))
        print("=== Open Headstage Personal Stream Relay (Self-Hosted) ===", flush=True)
        print("Paste one of these private URLs into Open Headstage -> More -> Live stream:", flush=True)
        for u in discover_local_urls(args.port):
            print(f"  {u}", flush=True)
        print("(Only private Wi-Fi LAN, private VPN, and localhost connections are permitted.)", flush=True)
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        stop.set()
        if proc is not None:
            proc.terminate()
        if fifo_fd is not None:
            os.close(fifo_fd)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
