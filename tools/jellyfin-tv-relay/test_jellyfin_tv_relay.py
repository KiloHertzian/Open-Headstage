#!/usr/bin/env python3
"""Unit tests for Open Headstage Jellyfin TV 7.1 Surround Companion Relay."""
from __future__ import annotations

import http.client
import json
import struct
import sys
import tempfile
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import jellyfin_tv_relay as relay


class JellyfinTvRelayTests(unittest.TestCase):
    def test_ip_allowlist_defaults_to_private_vpn_and_loopback_only(self) -> None:
        cgnat_peer = ".".join(("100", "90", "10", "20"))
        self.assertTrue(relay.is_allowed_ip("127.0.0.1"))
        self.assertTrue(relay.is_allowed_ip(cgnat_peer))
        self.assertTrue(relay.is_allowed_ip("::1"))
        self.assertFalse(relay.is_allowed_ip("8.8.8.8"))
        self.assertFalse(relay.is_allowed_ip("10.1.2.3"))
        self.assertTrue(relay.is_allowed_ip("10.1.2.3", allow_private_lan=True))

    def test_container_to_host_path_mapping_and_root_containment(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            media_root = Path(tmp) / "media"
            (media_root / "movies").mkdir(parents=True)
            mkv = media_root / "movies" / "demo.mkv"
            mkv.write_bytes(b"fake")
            outside = Path(tmp) / "secret.txt"
            outside.write_bytes(b"nope")

            resolved = relay.resolve_host_media_path(
                "/media/movies/demo.mkv",
                [("/media", str(media_root))],
                [media_root],
            )
            self.assertEqual(resolved, mkv.resolve())

            # Traversal outside allowed_roots must be rejected
            rejected = relay.resolve_host_media_path(
                "/media/../secret.txt",
                [("/media", str(media_root))],
                [media_root],
            )
            self.assertIsNone(rejected)

    def test_audio_stream_ordinal_maps_jellyfin_index_to_ffmpeg_audio_ordinal(self) -> None:
        # Mirrors real Jellyfin MKVs where Index=1 is HEVC video, Index=2 is EAC3 5.1, Index=5 is commentary
        streams = [
            {"Index": 1, "Type": "Video", "Codec": "hevc"},
            {"Index": 2, "Type": "Audio", "Codec": "eac3", "Channels": 6},
            {"Index": 3, "Type": "Subtitle", "Codec": "subrip"},
            {"Index": 5, "Type": "Audio", "Codec": "truehd", "Channels": 8},
        ]
        ord0, codec0, ch0 = relay.select_audio_ordinal_and_meta(streams, 2)
        self.assertEqual((ord0, codec0, ch0), (0, "EAC3", 6))
        ord1, codec1, ch1 = relay.select_audio_ordinal_and_meta(streams, 5)
        self.assertEqual((ord1, codec1, ch1), (1, "TRUEHD", 8))

    def test_checkin_timestamp_and_monotonic_clock_filter(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mkv = root / "film.mkv"
            mkv.write_bytes(b"x")
            tracker = relay.JellyfinSessionTracker("http://127.0.0.1:8096", "k", [], [root])
            # PositionTicks = 100.0 s at 2026-12-31T01:00:00.0000000Z; wall_utc is +0.600 s later -> 100.600 s!
            t_checkin = relay.parse_iso_utc("2026-12-31T01:00:00.0000000Z")
            assert t_checkin is not None
            sessions = [
                {
                    "Id": "s1",
                    "Client": "Jellyfin for Android TV",
                    "DeviceName": "TV",
                    "LastPlaybackCheckIn": "2026-12-31T01:00:00.0000000Z",
                    "NowPlayingItem": {
                        "SeriesName": "Black Mirror",
                        "Name": "Nosedive",
                        "Path": str(mkv),
                        "MediaStreams": [{"Index": 2, "Type": "Audio", "Codec": "truehd", "Channels": 8}],
                    },
                    "PlayState": {"PositionTicks": 1_000_000_000, "AudioStreamIndex": 2, "IsPaused": False},
                }
            ]
            snap = tracker.update_from_sessions(sessions, wall_utc=t_checkin + 0.6, mono_now=50.0)
            assert snap is not None
            self.assertAlmostEqual(snap.position_s, 100.6, places=3)
            # 1.4 seconds later on monotonic clock -> 102.0 s even if PositionTicks hasn't updated yet!
            snap_same = tracker.update_from_sessions(sessions, wall_utc=t_checkin + 2.0, mono_now=51.4)
            assert snap_same is not None
            self.assertAlmostEqual(snap_same.live_position_s(51.4), 102.0, places=3)

    def test_timeline_buffer_and_http_8ch_wav_and_offset_api(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            tracker = relay.JellyfinSessionTracker("http://127.0.0.1:8096", "", [], [root])
            engine = relay.TvSyncEngine(tracker, initial_lead_ms=260, state_file=root / "state.json")
            server = ThreadingHTTPServer(("127.0.0.1", 0), relay.make_handler(engine))
            port = server.server_address[1]
            t = threading.Thread(target=server.serve_forever, daemon=True)
            t.start()
            try:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
                conn.request("POST", "/offset", body=json.dumps({"delta_ms": 40}), headers={"Content-Type": "application/json"})
                resp = conn.getresponse()
                self.assertEqual(resp.status, 200)
                data = json.loads(resp.read().decode())
                self.assertEqual(data["lead_ms"], 300)
                conn.close()

                sconn = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
                sconn.request("GET", "/stream")
                sresp = sconn.getresponse()
                self.assertEqual(sresp.status, 200)
                self.assertEqual(sresp.getheader("X-Headstage-Lead-Ms"), "300")
                hdr = sresp.fp.read(44)
                self.assertEqual(hdr[:4], b"RIFF")
                channels, rate = struct.unpack_from("<HI", hdr, 22)
                self.assertEqual(channels, 8)
                self.assertEqual(rate, 48_000)
                first_chunk = sresp.fp.read(relay.CHUNK_BYTES)
                self.assertEqual(len(first_chunk), relay.CHUNK_BYTES)
                sconn.close()
            finally:
                engine.stop()
                server.shutdown()
                server.server_close()


if __name__ == "__main__":
    unittest.main()
