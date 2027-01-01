#!/usr/bin/env python3
"""Low-latency Jellyfin TV 7.1 Surround Companion WAV Relay for Open Headstage.

Watches active playback on a local Jellyfin server (`/Sessions`), maps the playing
container media path to a verified local media root, decodes the active surround
audio track (`TrueHD 7.1`, `DTS-HD MA 7.1`, `E-AC-3 5.1`, `AC-3`, `FLAC`, `AAC`) via
`ffmpeg` into 8-channel (`7.1`: `FL, FR, FC, LFE, SL, SR, BL, BR`) 48 kHz s16le PCM,
maintains a 4-second (`-2.0 s .. +2.0 s`) timeline ring buffer, and serves
`GET /stream` synchronized to the TV's live playback clock PLUS a user-adjustable
**Read-Ahead Lip-Sync Offset (`lead_ms`)**.

Key properties:
- **Zero idle overhead**: Polls Jellyfin and spawns `ffmpeg` ONLY while at least one
  headphone client is connected to `/stream` (or within `idle_hold_sec` after disconnect).
- **Negative-lag ("Read-Ahead") lip-sync**: Reading `+lead_ms` ahead of the TV's
  `PositionTicks` + `LastPlaybackCheckIn` monotonic clock cancels Wi-Fi, anti-jitter
  buffer, Android AAudio, and wired/Bluetooth headphone latency so sound reaches the
  listener's ears at the exact millisecond the video frame appears on the TV.
- **Instant click-free lip-sync nudges (`POST /offset`)**: Adjusting `lead_ms` shifts
  the read cursor inside the 4-second PCM timeline buffer with a 10 ms raised-cosine
  crossfade — zero `ffmpeg` restart and zero HTTP reconnect required for nudges within
  the buffered window.
- **Pause / Resume / Seek follow**: Pauses fade smoothly to 1.0x real-time 20 ms silence
  chunks so the phone stays connected and resumes instantaneously on unpause.
"""
from __future__ import annotations

import argparse
import collections
import datetime
import ipaddress
import json
import math
import os
import queue
import socket
import struct
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

RATE = 48_000
CHANNELS = 8  # Open Headstage 7.1 order: FL, FR, FC, LFE, SL, SR, BL, BR
SAMPLE_BYTES = 2
FRAME_BYTES = CHANNELS * SAMPLE_BYTES  # 16 bytes/frame
BYTES_PER_S = RATE * FRAME_BYTES  # 768,000 B/s (6.144 Mbps)
CHUNK_FRAMES = 960  # exact 20 ms @ 48 kHz
CHUNK_S = CHUNK_FRAMES / RATE  # 0.020 s
CHUNK_BYTES = CHUNK_FRAMES * FRAME_BYTES  # 15,360 bytes
SILENCE_CHUNK = b"\x00" * CHUNK_BYTES

# 4.4-second timeline ring buffer (220 chunks of 20 ms: ~2.0 s history + ~2.4 s lookahead)
TIMELINE_MAX_CHUNKS = 220
LOOKAHEAD_TARGET_S = 1.85
SEEK_JUMP_S = 1.25
DRIFT_SLIP_S = 0.045  # 45 ms threshold before nudging 1 chunk (20 ms) with crossfade

ALLOWED_V4 = (
    ipaddress.IPv4Network((0x7F000000, 8)),   # RFC 1122 loopback /8
    ipaddress.IPv4Network((0x64400000, 10)),  # RFC 6598 shared CGNAT /10
)
ALLOWED_V6 = (
    ipaddress.ip_network("::1/128"),
    ipaddress.ip_network("fd00::/8"),  # RFC 4193 IPv6 ULA (private VPN)
)


def parse_cidrs(items: list[str] | tuple[str, ...]) -> tuple[ipaddress.IPv4Network | ipaddress.IPv6Network, ...]:
    nets: list[ipaddress.IPv4Network | ipaddress.IPv6Network] = []
    for raw in items:
        for part in raw.split(","):
            s = part.strip()
            if s:
                nets.append(ipaddress.ip_network(s, strict=False))
    return tuple(nets)


def is_allowed_ip(
    raw_ip: str,
    allow_private_lan: bool = False,
    extra_nets: tuple[ipaddress.IPv4Network | ipaddress.IPv6Network, ...] = (),
) -> bool:
    clean = raw_ip.split("%", 1)[0]
    if clean.startswith("::ffff:"):
        clean = clean[7:]
    try:
        addr = ipaddress.ip_address(clean)
    except ValueError:
        return False
    if isinstance(addr, ipaddress.IPv4Address):
        if any(addr in net for net in ALLOWED_V4):
            return True
        if allow_private_lan and addr.is_private:
            return True
        return any(isinstance(net, ipaddress.IPv4Network) and addr in net for net in extra_nets)
    if any(addr in net for net in ALLOWED_V6):
        return True
    if allow_private_lan and addr.is_private:
        return True
    return any(isinstance(net, ipaddress.IPv6Network) and addr in net for net in extra_nets)


def wav_stream_header(rate: int = RATE, channels: int = CHANNELS, bits: int = 16) -> bytes:
    """Builds a streaming RIFF/WAVE header (standard PCM or WAVE_FORMAT_EXTENSIBLE-compatible)."""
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


def crossfade_chunks(prev_chunk: bytes, next_chunk: bytes, channels: int = CHANNELS) -> bytes:
    """10 ms raised-cosine crossfade across the first half of a 20 ms s16le chunk."""
    if len(prev_chunk) != len(next_chunk) or not prev_chunk:
        return next_chunk
    frame_bytes = channels * 2
    frames = len(next_chunk) // frame_bytes
    fade_frames = min(frames, RATE // 100)  # 480 frames = 10 ms
    if fade_frames <= 0:
        return next_chunk
    a = struct.unpack(f"<{fade_frames * channels}h", prev_chunk[: fade_frames * frame_bytes])
    b = struct.unpack(f"<{fade_frames * channels}h", next_chunk[: fade_frames * frame_bytes])
    out = [0] * (fade_frames * channels)
    for f in range(fade_frames):
        w = 0.5 * (1.0 - math.cos(math.pi * (f + 1) / fade_frames))
        inv = 1.0 - w
        base = f * channels
        for c in range(channels):
            v = int(round(a[base + c] * inv + b[base + c] * w))
            out[base + c] = -32768 if v < -32768 else (32767 if v > 32767 else v)
    blended = struct.pack(f"<{fade_frames * channels}h", *out)
    return blended + next_chunk[fade_frames * frame_bytes :]


def fade_to_silence(prev_chunk: bytes, channels: int = CHANNELS) -> bytes:
    return crossfade_chunks(prev_chunk, b"\x00" * len(prev_chunk), channels=channels)


def fade_from_silence(next_chunk: bytes, channels: int = CHANNELS) -> bytes:
    return crossfade_chunks(b"\x00" * len(next_chunk), next_chunk, channels=channels)


def parse_iso_utc(ts: str | None) -> float | None:
    """Parses Jellyfin ISO-8601 UTC timestamp (including 7-digit .NET ticks) to Unix epoch seconds."""
    if not ts or not isinstance(ts, str):
        return None
    s = ts.strip()
    if not s:
        return None
    if s.endswith("Z"):
        s = s[:-1] + "+00:00"
    # Python 3.11+ handles arbitrary fractional seconds, normalize 7-digit .NET fractions just in case
    if "." in s:
        head, tail = s.split(".", 1)
        tz_pos = max(tail.find("+"), tail.find("-"))
        if tz_pos > 0:
            frac, tz = tail[:tz_pos], tail[tz_pos:]
        else:
            frac, tz = tail, ""
        frac = (frac + "000000")[:6]
        s = f"{head}.{frac}{tz}"
    try:
        dt = datetime.datetime.fromisoformat(s)
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=datetime.timezone.utc)
        return dt.timestamp()
    except ValueError:
        return None


def resolve_host_media_path(
    container_path: str,
    path_maps: list[tuple[str, str]],
    allowed_roots: list[Path],
) -> Path | None:
    """Translates a Jellyfin container path to a host path and verifies containment in allowed_roots."""
    if not container_path:
        return None
    candidate_str = container_path
    for src_prefix, dst_prefix in path_maps:
        src_clean = src_prefix.rstrip("/")
        dst_clean = dst_prefix.rstrip("/")
        if candidate_str == src_clean or candidate_str.startswith(src_clean + "/"):
            candidate_str = dst_clean + candidate_str[len(src_clean) :]
            break
    try:
        resolved = Path(candidate_str).resolve(strict=True)
    except OSError:
        return None
    if not resolved.is_file():
        return None
    if not allowed_roots:
        return resolved
    for root in allowed_roots:
        try:
            resolved.relative_to(root.resolve())
            return resolved
        except ValueError:
            continue
    return None


def select_audio_ordinal_and_meta(media_streams: list[dict], audio_stream_index: int | None) -> tuple[int, str, int]:
    """Maps Jellyfin's global `PlayState.AudioStreamIndex` to FFmpeg's 0-based audio ordinal `0:a:<k>`."""
    audio_streams = [ms for ms in (media_streams or []) if isinstance(ms, dict) and ms.get("Type") == "Audio"]
    if not audio_streams:
        return 0, "unknown", 2
    chosen_ord = 0
    if audio_stream_index is not None:
        for idx, ms in enumerate(audio_streams):
            if ms.get("Index") == audio_stream_index:
                chosen_ord = idx
                break
    chosen = audio_streams[chosen_ord]
    codec = str(chosen.get("Codec") or "audio").upper()
    ch = int(chosen.get("Channels") or 2)
    return chosen_ord, codec, max(1, ch)


def ffmpeg_71_filter_for_channels(input_channels: int) -> str:
    """Builds the deterministic FFmpeg filter producing Open Headstage 7.1 order:
    c0=FL, c1=FR, c2=FC, c3=LFE, c4=SL, c5=SR, c6=BL, c7=BR @ 48 kHz.
    """
    if input_channels >= 7:
        return "aresample=48000,pan=8c|c0=FL|c1=FR|c2=FC|c3=LFE|c4=SL|c5=SR|c6=BL|c7=BR"
    if input_channels >= 3:
        # Covers 3.0, 4.0, 5.0, 5.1, and 5.1(side): routes either SL/SR or BL/BR 5.1 surrounds to ±105° SL/SR
        return "aresample=48000,pan=8c|c0=FL|c1=FR|c2=FC|c3=LFE|c4=SL+BL|c5=SR+BR"
    if input_channels == 2:
        return "aresample=48000,pan=8c|c0=FL|c1=FR"
    return "aresample=48000,pan=8c|c2=c0"


@dataclass
class TvPlaybackSnapshot:
    session_id: str
    device_name: str
    client_name: str
    title: str
    host_path: Path
    audio_ordinal: int
    audio_codec: str
    audio_channels: int
    is_paused: bool
    position_s: float  # estimated live TV playback timestamp at `observed_mono`
    observed_mono: float

    def live_position_s(self, mono_now: float) -> float:
        if self.is_paused:
            return max(0.0, self.position_s)
        return max(0.0, self.position_s + max(0.0, mono_now - self.observed_mono))


class PcmTimelineBuffer:
    """Thread-safe indexed 20 ms chunk timeline (`chunk_index * 0.020 s` relative to media start).

    Enables instant `-2.0 s .. +2.0 s` lip-sync `lead_ms` adjustments without restarting `ffmpeg`.
    """

    def __init__(self, max_chunks: int = TIMELINE_MAX_CHUNKS) -> None:
        self._lock = threading.Lock()
        self._max_chunks = max_chunks
        self._track_key: tuple[str, int] | None = None
        self._start_idx: int = 0
        self._chunks: collections.deque[bytes] = collections.deque()

    def reset(self, track_key: tuple[str, int] | None, start_idx: int) -> None:
        with self._lock:
            self._track_key = track_key
            self._start_idx = start_idx
            self._chunks.clear()

    def span(self) -> tuple[tuple[str, int] | None, int, int]:
        """Returns `(track_key, start_idx, end_idx_exclusive)`."""
        with self._lock:
            return self._track_key, self._start_idx, self._start_idx + len(self._chunks)

    def append(self, track_key: tuple[str, int], chunk: bytes) -> int:
        """Appends a 20 ms chunk; drops oldest history when exceeding `max_chunks`. Returns new end_idx."""
        with self._lock:
            if self._track_key != track_key:
                return self._start_idx
            self._chunks.append(chunk)
            while len(self._chunks) > self._max_chunks:
                self._chunks.popleft()
                self._start_idx += 1
            return self._start_idx + len(self._chunks)

    def get_chunk(self, track_key: tuple[str, int], idx: int) -> bytes | None:
        with self._lock:
            if self._track_key != track_key:
                return None
            offset = idx - self._start_idx
            if 0 <= offset < len(self._chunks):
                return self._chunks[offset]
            return None


class JellyfinSessionTracker:
    """Polls Jellyfin `/Sessions` and maintains a jitter-filtered monotonic TV playback clock."""

    def __init__(
        self,
        jellyfin_url: str,
        api_key: str,
        path_maps: list[tuple[str, str]],
        allowed_roots: list[Path],
        device_filter: str = "",
    ) -> None:
        self.jellyfin_url = jellyfin_url.rstrip("/")
        self.api_key = api_key
        self.path_maps = path_maps
        self.allowed_roots = allowed_roots
        self.device_filter = device_filter.strip().lower()
        self._lock = threading.Lock()
        self._snapshot: TvPlaybackSnapshot | None = None
        self._last_raw_ticks: int | None = None
        self._last_track_key: tuple[str, int] | None = None

    def current(self) -> TvPlaybackSnapshot | None:
        with self._lock:
            return self._snapshot

    def fetch_sessions(self) -> list[dict]:
        if not self.api_key:
            return []
        req = urllib.request.Request(
            f"{self.jellyfin_url}/Sessions",
            headers={"Authorization": f'MediaBrowser Token="{self.api_key}"'},
        )
        with urllib.request.urlopen(req, timeout=2.0) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        return data if isinstance(data, list) else []

    def update_from_sessions(self, sessions: list[dict], wall_utc: float | None = None, mono_now: float | None = None) -> TvPlaybackSnapshot | None:
        wall = time.time() if wall_utc is None else wall_utc
        mono = time.monotonic() if mono_now is None else mono_now

        # Pick best active video/audio session (preferring living-room Android TV / media box or matching device_filter)
        candidates: list[tuple[int, dict]] = []
        for s in sessions or []:
            if not isinstance(s, dict):
                continue
            item = s.get("NowPlayingItem")
            if not isinstance(item, dict) or not item.get("Path"):
                continue
            dev = str(s.get("DeviceName") or "")
            cli = str(s.get("Client") or "")
            if self.device_filter and self.device_filter not in dev.lower() and self.device_filter not in cli.lower():
                continue
            ps = s.get("PlayState") or {}
            score = 0
            if not ps.get("IsPaused"):
                score += 100
            if "android tv" in cli.lower() or "tv" in dev.lower():
                score += 50
            candidates.append((score, s))

        if not candidates:
            with self._lock:
                self._snapshot = None
                self._last_raw_ticks = None
                self._last_track_key = None
            return None

        candidates.sort(key=lambda pair: pair[0], reverse=True)
        chosen = candidates[0][1]
        item = chosen["NowPlayingItem"]
        ps = chosen.get("PlayState") or {}
        host_path = resolve_host_media_path(str(item.get("Path") or ""), self.path_maps, self.allowed_roots)
        if host_path is None:
            with self._lock:
                self._snapshot = None
            return None

        audio_ord, codec, ch = select_audio_ordinal_and_meta(
            item.get("MediaStreams") or [],
            ps.get("AudioStreamIndex"),
        )
        raw_ticks = int(ps.get("PositionTicks") or 0)
        raw_pos_s = max(0.0, raw_ticks / 10_000_000.0)
        is_paused = bool(ps.get("IsPaused"))
        checkin_utc = parse_iso_utc(chosen.get("LastPlaybackCheckIn"))

        # Estimate true TV position at `mono`:
        if not is_paused and checkin_utc is not None:
            elapsed_since_checkin = wall - checkin_utc
            if -0.5 <= elapsed_since_checkin <= 15.0:
                est_pos_s = raw_pos_s + max(0.0, elapsed_since_checkin)
            else:
                est_pos_s = raw_pos_s
        else:
            est_pos_s = raw_pos_s

        series = str(item.get("SeriesName") or "").strip()
        name = str(item.get("Name") or host_path.stem).strip()
        title = f"{series} — {name}" if series else name
        track_key = (str(host_path), audio_ord)

        with self._lock:
            prev = self._snapshot
            if (
                prev is not None
                and self._last_track_key == track_key
                and prev.is_paused == is_paused
                and raw_ticks == self._last_raw_ticks
            ):
                # Jellyfin hasn't received a fresh progress report yet: keep our smooth monotonic anchor untouched!
                return prev

            if (
                prev is not None
                and self._last_track_key == track_key
                and not is_paused
                and not prev.is_paused
            ):
                predicted = prev.live_position_s(mono)
                err = est_pos_s - predicted
                if abs(err) <= SEEK_JUMP_S:
                    # Smooth out small network/report jitter (25% blend) without jumping
                    est_pos_s = predicted + 0.25 * err

            snap = TvPlaybackSnapshot(
                session_id=str(chosen.get("Id") or ""),
                device_name=str(chosen.get("DeviceName") or "TV"),
                client_name=str(chosen.get("Client") or "Jellyfin"),
                title=title,
                host_path=host_path,
                audio_ordinal=audio_ord,
                audio_codec=codec,
                audio_channels=ch,
                is_paused=is_paused,
                position_s=est_pos_s,
                observed_mono=mono,
            )
            self._snapshot = snap
            self._last_raw_ticks = raw_ticks
            self._last_track_key = track_key
            return snap


class TvSyncEngine:
    """Coordinates Jellyfin polling, FFmpeg 8ch lookahead decoding, and paced 20 ms client fan-out."""

    def __init__(
        self,
        tracker: JellyfinSessionTracker,
        initial_lead_ms: int = 260,
        state_file: Path | None = None,
    ) -> None:
        self.tracker = tracker
        self._state_file = state_file
        self._lock = threading.Lock()
        self._lead_ms = self._load_saved_lead_ms(initial_lead_ms)
        self._clients: set[queue.Queue[bytes]] = set()
        self.timeline = PcmTimelineBuffer()
        self._stop = threading.Event()
        self._wake = threading.Event()
        self._proc_lock = threading.Lock()
        self._ffmpeg_proc: subprocess.Popen | None = None
        self._decoder_target: tuple[tuple[str, int], int] | None = None
        self._decoding_key: tuple[str, int] | None = None
        self._decoding_start_idx: int = 0
        self._decoding_started_mono: float = 0.0
        self.chunks_out = 0
        self.resyncs = 0

    def _load_saved_lead_ms(self, fallback: int) -> int:
        if self._state_file and self._state_file.is_file():
            try:
                data = json.loads(self._state_file.read_text(encoding="utf-8"))
                val = int(data.get("lead_ms", fallback))
                return max(-1500, min(2500, val))
            except (OSError, ValueError, TypeError):
                pass
        return max(-1500, min(2500, int(fallback)))

    def lead_ms(self) -> int:
        with self._lock:
            return self._lead_ms

    def set_lead_ms(self, ms: int) -> int:
        clamped = max(-1500, min(2500, int(ms)))
        with self._lock:
            self._lead_ms = clamped
        if self._state_file:
            try:
                self._state_file.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
                tmp = self._state_file.with_suffix(".tmp")
                tmp.write_text(json.dumps({"lead_ms": clamped}) + "\n", encoding="utf-8")
                tmp.replace(self._state_file)
            except OSError:
                pass
        self._wake.set()
        return clamped

    def subscribe(self) -> queue.Queue[bytes]:
        q: queue.Queue[bytes] = queue.Queue(maxsize=60)
        # Immediate 60 ms silence primer so WAV header + initial audio flush right away
        for _ in range(3):
            q.put_nowait(SILENCE_CHUNK)
        with self._lock:
            self._clients.add(q)
        self._wake.set()
        return q

    def unsubscribe(self, q: queue.Queue[bytes]) -> None:
        with self._lock:
            self._clients.discard(q)

    def client_count(self) -> int:
        with self._lock:
            return len(self._clients)

    def _broadcast(self, chunk: bytes) -> None:
        self.chunks_out += 1
        with self._lock:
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

    def status_dict(self) -> dict:
        snap = self.tracker.current()
        mono = time.monotonic()
        lead = self.lead_ms()
        t_key, s_idx, e_idx = self.timeline.span()
        if snap is None:
            return {
                "ok": True,
                "playing": False,
                "paused": False,
                "title": "",
                "device": "",
                "audio_codec": "",
                "audio_channels": 0,
                "stream_channels": CHANNELS,
                "rate": RATE,
                "tv_position_s": 0.0,
                "lead_ms": lead,
                "clients": self.client_count(),
                "buffered_ms": 0,
            }
        tv_pos = snap.live_position_s(mono)
        buf_ms = max(0, int((e_idx - s_idx) * CHUNK_S * 1000)) if t_key == (str(snap.host_path), snap.audio_ordinal) else 0
        return {
            "ok": True,
            "playing": not snap.is_paused,
            "paused": snap.is_paused,
            "title": snap.title,
            "device": snap.device_name,
            "audio_codec": snap.audio_codec,
            "audio_channels": snap.audio_channels,
            "stream_channels": CHANNELS,
            "rate": RATE,
            "tv_position_s": round(tv_pos, 3),
            "lead_ms": lead,
            "clients": self.client_count(),
            "buffered_ms": buf_ms,
        }

    def start(self) -> None:
        threading.Thread(target=self._poll_loop, name="jellyfin-poller", daemon=True).start()
        threading.Thread(target=self._decode_loop, name="ffmpeg-71-decoder", daemon=True).start()
        threading.Thread(target=self._pace_loop, name="tv-71-pacer", daemon=True).start()

    def stop(self) -> None:
        self._stop.set()
        self._wake.set()
        self._kill_ffmpeg()

    def _kill_ffmpeg(self) -> None:
        with self._proc_lock:
            proc = self._ffmpeg_proc
            self._ffmpeg_proc = None
        if proc is not None:
            try:
                proc.kill()
                proc.wait(timeout=1.0)
            except Exception:
                pass

    def _poll_loop(self) -> None:
        idle_ticks = 0
        while not self._stop.is_set():
            if self.client_count() == 0:
                idle_ticks += 1
                if idle_ticks > 20:  # 5s after last phone disconnects, stop polling & ffmpeg
                    self._kill_ffmpeg()
                    self._wake.wait(timeout=2.0)
                    self._wake.clear()
                    continue
            else:
                idle_ticks = 0
            try:
                sessions = self.tracker.fetch_sessions()
                self.tracker.update_from_sessions(sessions)
            except Exception:
                pass
            time.sleep(0.25)

    def _request_decode_from(self, track_key: tuple[str, int], start_idx: int) -> None:
        with self._proc_lock:
            self._decoder_target = (track_key, max(0, start_idx))
            proc = self._ffmpeg_proc
            self._ffmpeg_proc = None
        self.resyncs += 1
        if proc is not None:
            try:
                proc.kill()
            except Exception:
                pass

    def _decode_loop(self) -> None:
        while not self._stop.is_set():
            if self.client_count() == 0:
                time.sleep(0.1)
                continue
            snap = self.tracker.current()
            if snap is None or snap.is_paused:
                self._kill_ffmpeg()
                time.sleep(0.05)
                continue

            with self._proc_lock:
                target = self._decoder_target
                self._decoder_target = None

            track_key = (str(snap.host_path), snap.audio_ordinal)
            cur_key, s_idx, e_idx = self.timeline.span()
            desired_now_idx = max(0, int(round((snap.live_position_s(time.monotonic()) + self.lead_ms() / 1000.0) / CHUNK_S)))

            if target is not None and target[0] == track_key:
                start_idx = target[1]
            elif cur_key != track_key or e_idx <= s_idx or desired_now_idx < s_idx or desired_now_idx > e_idx + 25:
                # Start decoding 0.35 s earlier than desired_now_idx so immediate -350 ms nudges are already cached!
                start_idx = max(0, desired_now_idx - 18)
            else:
                time.sleep(0.05)
                continue

            self.timeline.reset(track_key, start_idx)
            start_sec = start_idx * CHUNK_S
            af = ffmpeg_71_filter_for_channels(snap.audio_channels)
            cmd = [
                "ffmpeg",
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-ss",
                f"{start_sec:.3f}",
                "-i",
                str(snap.host_path),
                "-map",
                f"0:a:{snap.audio_ordinal}",
                "-vn",
                "-sn",
                "-dn",
                "-af",
                af,
                "-f",
                "s16le",
                "-ac",
                str(CHANNELS),
                "-ar",
                str(RATE),
                "-",
            ]
            try:
                proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=CHUNK_BYTES * 4)
            except OSError:
                time.sleep(0.5)
                continue

            with self._proc_lock:
                self._ffmpeg_proc = proc
                self._decoding_key = track_key
                self._decoding_start_idx = start_idx
                self._decoding_started_mono = time.monotonic()

            buf = bytearray()
            try:
                assert proc.stdout is not None
                while not self._stop.is_set() and self.client_count() > 0:
                    with self._proc_lock:
                        if self._ffmpeg_proc is not proc or self._decoder_target is not None:
                            break
                    snap_now = self.tracker.current()
                    if snap_now is None or snap_now.is_paused or (str(snap_now.host_path), snap_now.audio_ordinal) != track_key:
                        break
                    # Throttle ffmpeg when lookahead exceeds ~1.85 s ahead of live play cursor
                    _, _, cur_end = self.timeline.span()
                    live_idx = int(round((snap_now.live_position_s(time.monotonic()) + self.lead_ms() / 1000.0) / CHUNK_S))
                    if (cur_end - live_idx) * CHUNK_S >= LOOKAHEAD_TARGET_S:
                        time.sleep(0.025)
                        continue

                    raw = proc.stdout.read(CHUNK_BYTES - len(buf))
                    if not raw:
                        break
                    buf.extend(raw)
                    if len(buf) == CHUNK_BYTES:
                        self.timeline.append(track_key, bytes(buf))
                        buf.clear()
            finally:
                try:
                    proc.kill()
                    proc.wait(timeout=0.5)
                except Exception:
                    pass
                with self._proc_lock:
                    if self._ffmpeg_proc is proc:
                        self._ffmpeg_proc = None
                        self._decoding_key = None

    def _pace_loop(self) -> None:
        """Emits exact 20 ms 8-channel chunks on a monotonic 50 Hz clock with smooth crossfades."""
        next_due = time.monotonic()
        play_idx: int | None = None
        active_key: tuple[str, int] | None = None
        prev_chunk = SILENCE_CHUNK
        was_silent = True

        while not self._stop.is_set():
            now = time.monotonic()
            if next_due < now - 0.120:
                next_due = now
            sleep_s = next_due - now
            if sleep_s > 0:
                time.sleep(sleep_s)
            tick_mono = time.monotonic()
            next_due += CHUNK_S

            if self.client_count() == 0:
                play_idx = None
                prev_chunk = SILENCE_CHUNK
                was_silent = True
                continue

            snap = self.tracker.current()
            if snap is None or snap.is_paused:
                out = SILENCE_CHUNK if was_silent else fade_to_silence(prev_chunk)
                prev_chunk = SILENCE_CHUNK
                was_silent = True
                play_idx = None
                self._broadcast(out)
                continue

            track_key = (str(snap.host_path), snap.audio_ordinal)
            target_s = max(0.0, snap.live_position_s(tick_mono) + self.lead_ms() / 1000.0)
            target_idx = int(round(target_s / CHUNK_S))

            need_crossfade = False
            if active_key != track_key or play_idx is None:
                active_key = track_key
                play_idx = target_idx
                need_crossfade = True
            else:
                drift_chunks = target_idx - play_idx
                if abs(drift_chunks) * CHUNK_S >= DRIFT_SLIP_S:
                    # Either user tapped Lip-Sync +/- ms, or TV player seeked, or clock drifted > 45 ms:
                    play_idx = target_idx
                    need_crossfade = True

            chunk = self.timeline.get_chunk(track_key, play_idx)
            if chunk is None:
                # Only ask decoder to jump if no active ffmpeg is already catching up toward play_idx!
                _, s_idx, e_idx = self.timeline.span()
                with self._proc_lock:
                    running = self._ffmpeg_proc is not None and self._decoding_key == track_key
                    dec_start = self._decoding_start_idx
                    dec_age = tick_mono - self._decoding_started_mono
                    pending_target = self._decoder_target is not None
                head_idx = e_idx if e_idx > s_idx else dec_start
                if not pending_target and (
                    not running
                    or play_idx < (s_idx if e_idx > s_idx else dec_start)
                    or play_idx > head_idx + 150
                    or (e_idx == s_idx and dec_age > 3.0)
                ):
                    self._request_decode_from(track_key, max(0, play_idx - 15))
                out = SILENCE_CHUNK if was_silent else fade_to_silence(prev_chunk)
                prev_chunk = SILENCE_CHUNK
                was_silent = True
                self._broadcast(out)
                continue

            play_idx += 1
            if was_silent:
                out = fade_from_silence(chunk)
            elif need_crossfade:
                out = crossfade_chunks(prev_chunk, chunk)
            else:
                out = chunk
            prev_chunk = chunk
            was_silent = False
            self._broadcast(out)


def make_handler(
    engine: TvSyncEngine,
    allow_private_lan: bool = False,
    extra_nets: tuple[ipaddress.IPv4Network | ipaddress.IPv6Network, ...] = (),
):
    header = wav_stream_header()

    class Handler(BaseHTTPRequestHandler):
        server_version = "open-headstage-jellyfin-71/1.1"
        protocol_version = "HTTP/1.0"

        def log_message(self, fmt: str, *args) -> None:
            print(f"[{time.strftime('%Y-%m-%dT%H:%M:%S%z')}] http {fmt % args}", flush=True)

        def _check_access(self) -> bool:
            if not is_allowed_ip(self.client_address[0], allow_private_lan=allow_private_lan, extra_nets=extra_nets):
                self.send_error(403, "Allowed LAN, private VPN, or loopback required")
                return False
            return True

        def _send_json(self, code: int, obj: dict) -> None:
            payload = json.dumps(obj).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "no-cache, no-store")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def do_GET(self) -> None:  # noqa: N802
            if not self._check_access():
                return
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            qs = urllib.parse.parse_qs(parsed.query)

            if "lead_ms" in qs:
                try:
                    engine.set_lead_ms(int(qs["lead_ms"][0]))
                except (ValueError, IndexError):
                    pass

            if path in ("/healthz", "/status"):
                # Trigger an immediate fresh Jellyfin check if currently idle so the UI sees what's playing on TV
                if engine.client_count() == 0:
                    try:
                        engine.tracker.update_from_sessions(engine.tracker.fetch_sessions())
                    except Exception:
                        pass
                self._send_json(200, engine.status_dict())
                return

            if path != "/stream":
                self.send_error(404)
                return

            try:
                self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 524288)
                self.connection.setsockopt(socket.IPPROTO_IP, socket.IP_TOS, 0xA0)
            except OSError:
                pass

            if engine.client_count() == 0:
                try:
                    engine.tracker.update_from_sessions(engine.tracker.fetch_sessions())
                except Exception:
                    pass

            st = engine.status_dict()
            raw_title = str(st.get("title") or "").replace("\u2014", "-").replace("\u2013", "-").replace("\r", " ").replace("\n", " ")
            safe_title = raw_title.encode("latin-1", "replace").decode("latin-1")
            label = f"Jellyfin TV 7.1 ({safe_title})" if safe_title else "Jellyfin TV 7.1 Companion"
            q = engine.subscribe()
            try:
                self.send_response(200)
                self.send_header("Content-Type", f"audio/wav;rate={RATE};channels={CHANNELS}")
                self.send_header("Cache-Control", "no-cache, no-store")
                self.send_header("Connection", "close")
                self.send_header("X-Stream-Title", label)
                self.send_header("X-Headstage-Speaker-Isolation", "tv-companion-7.1")
                self.send_header("X-Headstage-Lead-Ms", str(engine.lead_ms()))
                self.end_headers()
                self.wfile.write(header)
                self.wfile.flush()

                while True:
                    try:
                        chunk = q.get(timeout=0.5)
                    except queue.Empty:
                        # Single-clock discipline: _pace_loop broadcasts every 20 ms tick (real audio or silence);
                        # never splice out-of-band silence chunks in the HTTP writer thread.
                        continue
                    if not chunk:
                        break
                    if not q.empty():
                        batch = bytearray(chunk)
                        while True:
                            try:
                                batch.extend(q.get_nowait())
                            except queue.Empty:
                                break
                        self.wfile.write(batch)
                    else:
                        self.wfile.write(chunk)
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError, OSError):
                pass
            finally:
                engine.unsubscribe(q)

        def do_POST(self) -> None:  # noqa: N802
            if not self._check_access():
                return
            path = self.path.split("?", 1)[0]
            if path != "/offset":
                self.send_error(404)
                return
            length = int(self.headers.get("Content-Length") or "0")
            if length <= 0 or length > 4096:
                self.send_error(400, "Invalid JSON body length")
                return
            try:
                body = json.loads(self.rfile.read(length).decode("utf-8"))
                if "delta_ms" in body:
                    updated = engine.set_lead_ms(engine.lead_ms() + int(body["delta_ms"]))
                else:
                    updated = engine.set_lead_ms(int(body["lead_ms"]))
            except (ValueError, KeyError, TypeError):
                self.send_error(400, "Expected {'lead_ms': int} or {'delta_ms': int}")
                return
            self._send_json(200, {"ok": True, "lead_ms": updated, "status": engine.status_dict()})

    return Handler


class ReusableHTTPServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def server_bind(self) -> None:
        try:
            self.socket.setsockopt(socket.SOL_IP, 15, 1)
        except OSError:
            pass
        super().server_bind()


def load_jellyfin_api_key(seerr_settings: str) -> str:
    env_key = os.environ.get("JELLYFIN_API_KEY", "").strip()
    if env_key:
        return env_key
    if seerr_settings:
        try:
            cfg = json.loads(Path(seerr_settings).expanduser().read_text(encoding="utf-8"))
            return str((cfg.get("jellyfin") or {}).get("apiKey") or "").strip()
        except (OSError, ValueError):
            pass
    return ""


def parse_path_maps(items: list[str]) -> list[tuple[str, str]]:
    out: list[tuple[str, str]] = []
    for raw in items:
        if ":" in raw:
            src, dst = raw.split(":", 1)
            if src.strip() and dst.strip():
                out.append((src.strip(), dst.strip()))
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description="Open Headstage Jellyfin TV 7.1 Surround Companion Relay")
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=39532)
    parser.add_argument("--jellyfin-url", default="http://127.0.0.1:8096")
    parser.add_argument("--seerr-settings", default="", help="Optional Seerr settings.json holding jellyfin.apiKey")
    parser.add_argument(
        "--path-map",
        action="append",
        default=[],
        help="Container-to-host prefix mapping SRC:DST (may be passed multiple times)",
    )
    parser.add_argument(
        "--allowed-root",
        action="append",
        default=[],
        help="Allowed host media root directory (may be passed multiple times)",
    )
    parser.add_argument("--device-filter", default="", help="Optional substring filter on Jellyfin DeviceName/Client")
    parser.add_argument("--lead-ms", type=int, default=260, help="Initial read-ahead lip-sync offset in milliseconds")
    parser.add_argument(
        "--state-file",
        default=str(Path.home() / ".local" / "state" / "open-headstage-jellyfin" / "state.json"),
    )
    parser.add_argument("--allow-private-lan", action="store_true")
    parser.add_argument("--allow-cidr", action="append", default=[], help="Additional allowed caller CIDR (e.g. 10.0.0.0/24)")
    args = parser.parse_args()

    extra_nets = parse_cidrs(args.allow_cidr)
    bind_hosts = [h.strip() for h in args.bind.split(",") if h.strip()] or ["127.0.0.1"]

    api_key = load_jellyfin_api_key(args.seerr_settings)
    path_maps = parse_path_maps(args.path_map)
    allowed_roots = [Path(p).expanduser() for p in args.allowed_root if p.strip()]
    tracker = JellyfinSessionTracker(
        jellyfin_url=args.jellyfin_url,
        api_key=api_key,
        path_maps=path_maps,
        allowed_roots=allowed_roots,
        device_filter=args.device_filter,
    )
    engine = TvSyncEngine(
        tracker=tracker,
        initial_lead_ms=args.lead_ms,
        state_file=Path(args.state_file).expanduser() if args.state_file else None,
    )
    engine.start()
    handler_cls = make_handler(engine, allow_private_lan=args.allow_private_lan, extra_nets=extra_nets)
    servers = [ReusableHTTPServer((host, args.port), handler_cls) for host in bind_hosts]
    for host in bind_hosts:
        print(f"Open Headstage Jellyfin 7.1 TV relay listening on http://{host}:{args.port}/stream", flush=True)
    for srv in servers[1:]:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        servers[0].serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        engine.stop()
        for srv in servers:
            srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
