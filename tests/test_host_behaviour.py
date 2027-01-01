"""Regression tests for the built plugin in a running host: state loads, offline renders, closing.

Run with `python3 tests/test_host_behaviour.py [path/to/plugin.so]`. Linux only.
Uses the CLAP host in `tests/clap/host.py`; needs numpy.
"""

import ctypes as C
import os
import shutil
import sys
import tempfile
import threading
import time
import traceback
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests/clap"))
from host import Plugin  # noqa: E402

SOFA = str(ROOT / "data/hrtf/subject_003.sofa")
SO = str(ROOT / "target/release/libopen_headstage.so")


class RenderExt(C.Structure):
    _fields_ = [
        ("has_hard_realtime_requirement", C.CFUNCTYPE(C.c_bool, C.c_void_p)),
        ("set", C.CFUNCTYPE(C.c_bool, C.c_void_p, C.c_int32)),
    ]


def plugin(rate=48000, **params):
    state = {"params": {k: {"f32": v} for k, v in params.items()}, "fields": {"sofa-path": SOFA}}
    return Plugin(SO, rate, 1024, state)


def play_during(p, rate, action, seconds=1.0, block=256):
    """Plays a 200 Hz tone in real time on its own thread, runs `action` half way.

    Returns the sound and the longest `process` call in milliseconds, after a warm-up.
    """
    total = int(rate * seconds) // block
    out, worst, half = [], [0.0], threading.Event()

    def audio():
        start = time.perf_counter()
        for i in range(total):
            t = np.arange(i * block, (i + 1) * block) / rate
            x = np.tile(0.2 * np.sin(2 * np.pi * 200 * t), (2, 1))
            before = time.perf_counter()
            out.append(p.block(x))
            if i > 20:
                worst[0] = max(worst[0], (time.perf_counter() - before) * 1000)
            if i == total // 2:
                half.set()
            time.sleep(max(0.0, start + (i + 1) * block / rate - time.perf_counter()))

    thread = threading.Thread(target=audio)
    thread.start()
    half.wait()
    action()
    thread.join()
    return np.concatenate(out, axis=1).astype(np.float64), worst[0]


def test_state_loads_do_not_stop_the_sound():
    """The wrapper re-initializes the plugin on every state load, with the audio thread waiting."""
    sys.setswitchinterval(0.0002)
    with tempfile.TemporaryDirectory() as tmp:
        copy = str(Path(tmp) / "copy.sofa")
        shutil.copy(SOFA, copy)
        changes = {
            "nothing": {},
            "angle": {"params": {"az_l": {"f32": -60.0}}},
            "file": {"fields": {"sofa-path": copy}},
        }
        for rate in (44100, 96000):
            for name, change in changes.items():
                p = plugin(rate, az_l=-30.0, az_r=30.0)
                y, worst = play_during(p, rate, lambda: p.load(change))
                bend = np.abs(np.diff(y, 2, axis=1))
                quarter = bend.shape[1] // 4
                steady = max(bend[:, 4000:quarter].max(), bend[:, -quarter:].max())
                jump = bend[:, 4000:].max() / steady
                print(f"{rate} {name}: longest process call {worst:.1f} ms, jump {jump:.1f}x")
                assert worst < 25, f"{rate} {name}: a process call took {worst:.0f} ms"
                assert jump < 2, f"{rate} {name}: click, {jump:.0f}x"
                p.close()


def test_offline_renders_are_repeatable():
    """Offline, a speaker move arrives with the block it belongs to, however fast the render."""
    rate, block, at = 48000, 512, 50
    x = np.random.default_rng(1).standard_normal((2, block * 200)) * 0.1

    def render(move, **params):
        p = plugin(rate, **params)
        p.deactivate()
        assert p._ext(b"clap.render", RenderExt).set(p.ptr, 1)
        p.activate(rate)
        out = []
        for i in range(x.shape[1] // block):
            events = [p.event("L Azimuth", (-80 + 90) / 180, time=100)] if move and i == at else []
            out.append(p.block(x[:, i * block : (i + 1) * block], events))
        p.close()
        return np.concatenate(out, axis=1)

    first, second = render(True, az_l=-30.0), render(True, az_l=-30.0)
    target = render(False, az_l=-80.0)
    late = np.nonzero(np.abs(first - target).max(axis=0) > 1e-5)[0][-1] - (at * block + 100)
    print(f"move complete after {late / rate * 1000:.1f} ms")
    assert np.array_equal(first, second), "two renders differ"
    assert 0 < late < 0.05 * rate, f"move complete after {late / rate * 1000:.0f} ms"


def test_closed_instances_are_freed():
    """nih-plug's worker thread ends with the last instance, so it shows whether any is left."""
    for _ in range(5):
        p = plugin()
        p.block(np.zeros((2, 64)), [p.event("L Azimuth", 0.1)])
        p.close()
    names = [Path(t, "comm").read_text().strip() for t in Path("/proc/self/task").iterdir()]
    assert "bg-worker" not in names, "a closed instance is still alive"


if __name__ == "__main__":
    if len(sys.argv) > 1:
        SO = os.path.abspath(sys.argv[1])
    failed = 0
    # The leak test comes first: an instance another test leaves open would fail it.
    tests = [test_closed_instances_are_freed, test_offline_renders_are_repeatable,
             test_state_loads_do_not_stop_the_sound]  # fmt: skip
    for test in tests:
        try:
            test()
            print(f"ok    {test.__name__}")
        except Exception as error:
            failed += 1
            line = traceback.extract_tb(error.__traceback__)[-1].lineno
            print(f"FAIL  {test.__name__}: line {line}: {error}")
    print(f"{len(tests) - failed} passed, {failed} failed")
    sys.exit(1 if failed else 0)
