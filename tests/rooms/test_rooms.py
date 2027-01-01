"""Tests of measured rooms in the built plugin: from host audio in to both ears out.

Run with `python3 tests/rooms/test_rooms.py [path/to/plugin.so] [name filter]`.
Needs numpy and scipy, and h5py for the ear file reference in `tests/clap/test_plugin.py`.
The rooms are made here, in a temporary folder. Real rooms in the user's own folder are compared
too, if there are any. No sound is played.
"""

import json
import os
import shutil
import sys
import tempfile
import threading
import traceback
from pathlib import Path

import numpy as np
from scipy import signal
from scipy.io import wavfile

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tests/clap"), str(ROOT / "tests")]
import test_host_behaviour as behaviour  # noqa: E402
import test_plugin as basics  # noqa: E402
from host import Plugin  # noqa: E402

SO = str(ROOT / "target/release/libopen_headstage.so")
DATA = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
REAL = Path(os.environ.get("OPEN_HEADSTAGE_ROOMS") or DATA / "open-headstage/rooms/presets")
RATE = 48000


class Instance(Plugin):
    """Loads states as written by hosts, with or without the "room" field."""

    without_room = False

    def save(self):
        state = super().save()
        if self.without_room:
            del state["fields"]["room"]
        return state


def plugin(room=None, rate=RATE, sofa=basics.SOFA, **params):
    kinds = {"bypass": "bool"}
    fields = {"sofa-path": sofa} | ({} if room is None else {"room": room})
    params = {k: {kinds.get(k, "f32"): v} for k, v in params.items()}
    return Instance(SO, rate, 1024, {"params": params, "fields": fields})


def make_room(folder, name, seed, seconds=0.4):
    """Decaying noise after a click, for each speaker and ear. Returns (4, samples)."""
    rng = np.random.default_rng(seed)
    n = int(seconds * RATE)
    t = np.arange(n) / RATE
    room = np.zeros((4, n))
    for path, (start, gain) in enumerate([(120, 0.8), (133, 0.35), (134, 0.3), (121, 0.75)]):
        tail = rng.standard_normal(n) * 0.03 * np.exp(-t / (seconds / 8))
        room[path, start:] = tail[: n - start]
        room[path, start] += gain
    room = (room * np.hanning(2 * n)[n:]).astype(np.float32)
    wavfile.write(folder / name, RATE, room.T)
    return room


def convolved(x, room):
    """What the ears hear: `room` is left to left, left to right, right to left, right to right."""
    ll, lr, rl, rr = room.astype(np.float64)
    ears = [[ll, rl], [lr, rr]]
    conv = lambda s, ir: signal.fftconvolve(s, ir)[: x.shape[1]]  # noqa: E731
    return np.array([conv(x[0], left) + conv(x[1], right) for left, right in ears])


def noise(rate, seconds=2.0, seed=1):
    return (np.random.default_rng(seed).standard_normal((2, int(rate * seconds))) * 0.05).astype(np.float32)


def rooms_to_compare(folder):
    yield folder, "one.wav", ONE
    found = sorted(REAL.glob("*.wav"))
    if not found:
        print("      no real rooms on this machine, only the made one is compared")
    for path in found:
        rate, samples = wavfile.read(path)
        assert rate == RATE, path.name
        yield REAL, path.name, samples.T


def in_folder(folder, *args, **params):
    """The plugin reads the variable when it is created."""
    before = os.environ["OPEN_HEADSTAGE_ROOMS"]
    os.environ["OPEN_HEADSTAGE_ROOMS"] = str(folder)
    try:
        return plugin(*args, **params)
    finally:
        os.environ["OPEN_HEADSTAGE_ROOMS"] = before


def same_response(p, q):
    """Compares the four responses, without the sound heard before."""
    p.reset()
    q.reset()
    off = np.abs(basics.impulses(p, 20000) - basics.impulses(q, 20000)).max()
    assert off < 1e-6, off


def test_a_room_is_convolved_exactly():
    x = noise(RATE)
    for folder, name, room in rooms_to_compare(ROOMS):
        p = in_folder(folder, name)
        error = basics.residual_db(p.run(x, blocks=[512, 64, 999]), convolved(x, room))
        print(f"      {name}: error {error:.0f} dB")
        assert error < -100, f"{name}: {error:.1f} dB"
        assert p.latency() == 0
        p.close()


def test_a_room_is_converted_to_96_khz():
    """Tolerance -75 dB: both converters ring faintly near 24 kHz, each in its own way, and that
    ringing is cut off at the first and last sample, which leaves a little at all frequencies."""
    rate = 96000
    # Below 20 kHz only. Above, the two filters may differ: that is where they end.
    low_pass = signal.firwin(2001, 20000, fs=rate, window=("kaiser", 14))
    x = signal.fftconvolve(noise(rate), low_pass[None], mode="same").astype(np.float32)
    converter = signal.firwin(801, 23000, fs=rate, window=("kaiser", 12))
    for folder, name, room in rooms_to_compare(ROOMS):
        want = signal.resample_poly(room.astype(np.float64), 2, 1, axis=1, window=converter)
        p = in_folder(folder, name, rate=rate)
        error = basics.residual_db(p.run(x), convolved(x, want))
        print(f"      {name}: error {error:.0f} dB")
        assert error < -75, f"{name}: {error:.1f} dB"
        p.close()


def test_the_rate_does_not_change_the_sound():
    """Level of each path in octave-wide steps, against 48 kHz."""
    levels = {}
    for rate in (48000, 44100, 88200, 96000, 192000):
        p = plugin("one.wav", rate)
        heard = basics.impulses(p, n=rate // 2, rate_gap=0)
        power = np.abs(np.fft.rfft(heard, n=rate)) ** 2
        edges = [30, 60, 125, 250, 500, 1000, 2000, 4000, 8000, 16000, 20000]
        levels[rate] = 10 * np.log10([power[:, :, a:b].sum(-1) for a, b in zip(edges, edges[1:])])
        off = np.abs(levels[rate] - levels[48000]).max()
        print(f"      {rate} Hz: {off:.3f} dB")
        assert off < 0.05, f"{rate} Hz: {off:.2f} dB"
        p.close()


def test_a_room_is_as_loud_as_bypass():
    n = RATE * 6
    a, b = basics.pink(n, 6), basics.pink(n, 7)
    for folder, name, _ in rooms_to_compare(ROOMS):
        for kind, x in {"same": np.stack([a, a]), "independent": np.stack([a, b])}.items():
            on, off = in_folder(folder, name), in_folder(folder, name, bypass=True)
            db = basics.k_level(on.run(x), RATE) - basics.k_level(off.run(x), RATE)
            print(f"      {name}, {kind} noise: {db:+.2f} dB")
            assert abs(db) < 1, f"{name}, {kind}: {db:.2f} dB"
            on.close()
            off.close()


def test_angles_do_not_change_a_room():
    x = noise(RATE, 1.0)
    p, q = plugin("one.wav"), plugin("one.wav", az_l=-70.0, el_r=20.0)
    want = p.run(x)
    assert np.array_equal(q.run(x), want)
    q.reset()
    q.block(np.zeros((2, 64)), [q.event("L Azimuth", 0.9)])
    basics.settle(q, 0.3)
    assert np.abs(q.run(x) - want).max() < 1e-6
    p.close()
    q.close()


def test_switching_rooms_while_playing_does_not_click():
    sys.setswitchinterval(0.0002)
    for name, start, end in (("room to room", "one.wav", "two.wav"), ("room to ear file", "one.wav", ""),
                             ("ear file to room", "", "two.wav")):  # fmt: skip
        p = plugin(start)
        y, worst = behaviour.play_during(p, RATE, lambda: p.load({"fields": {"room": end}}), 2.0)
        n = y.shape[1]
        jump = lambda z: np.abs(np.diff(z, 2, axis=1))  # noqa: E731
        steady = max(jump(y[:, n // 4 : n // 2 - 2000]).max(), jump(y[:, -n // 4 :]).max())
        ratio = jump(y[:, n // 4 :]).max() / steady
        # The same change without a crossfade, to know that the measure would notice.
        hard = jump(np.concatenate([y[:, n // 4 : n // 4 + 1000], y[:, -950:]], axis=1)).max() / steady
        print(f"      {name}: jump {ratio:.2f}x, uncut {hard:.0f}x, longest call {worst:.1f} ms")
        assert hard > 50, "the check is blind"
        # A straight 20 ms fade between two equally loud tones bends by up to 4x, at its corners.
        assert ratio < 4, f"{name}: click, {ratio:.1f}x"
        assert worst < 25, f"{name}: a process call took {worst:.0f} ms"
        # And the new sound is the wanted one.
        want = plugin(end)
        same_response(p, want)
        p.close()
        want.close()


def test_the_last_of_many_choices_wins():
    p, want = plugin(), plugin("two.wav")
    for room in ["one.wav", "", "two.wav", "gone.wav"] * 5 + ["two.wav"]:
        p.load({"fields": {"room": room}})
        p.block(np.zeros((2, 64)))
    basics.settle(p)
    same_response(p, want)
    p.close()
    want.close()


def test_offline_renders_wait_for_the_room():
    x = noise(RATE, 1.0)

    def render():
        p = plugin("")
        p.deactivate()
        assert p._ext(b"clap.render", behaviour.RenderExt).set(p.ptr, 1)
        p.activate(RATE)
        p.run(x[:, :5120])
        p.load({"fields": {"room": "one.wav"}})
        out = p.run(x)
        p.close()
        return out

    first, second = render(), render()
    assert np.array_equal(first, second), "two renders differ"
    fresh = plugin("one.wav")
    # Once the fade is over and the old sound has died away.
    late = np.abs(first - fresh.run(x))[:, RATE * 7 // 10 :].max()
    assert late < 1e-5, late
    fresh.close()


def test_projects_from_before_rooms_sound_the_same():
    x = noise(RATE, 1.0)
    old = plugin()
    assert old.save()["fields"]["room"] == json.dumps("")
    want = old.run(x)
    with_field = plugin("")
    assert np.array_equal(with_field.run(x), want)
    # The ear file itself, straight from the SOFA file.
    at_file_rate = plugin(rate=basics.SOFA_RATE)
    got = basics.impulses(at_file_rate)
    ears = np.array([basics.reference(-30, 0), basics.reference(30, 0)])
    assert basics.residual_db(got, basics.pad(ears, got.shape[-1])) < -80

    # Loaded while a room plays: the room must go.
    p = plugin("one.wav")
    p.without_room = True
    p.load({})
    p.without_room = False
    assert p.save()["fields"]["room"] == json.dumps("")
    basics.settle(p)
    same_response(p, old)
    for q in (old, with_field, at_file_rate, p):
        q.close()


def test_the_room_is_saved():
    p = plugin("one.wav")
    q = Instance(SO, RATE, 1024, {"fields": {k: json.loads(v) for k, v in p.save()["fields"].items()}})
    x = noise(RATE, 0.5)
    assert np.array_equal(p.run(x), q.run(x))
    p.close()
    q.close()


def test_unusable_rooms_fall_back_to_the_ear_file():
    good = ONE.T
    bad = good.copy()
    bad[100, 2] = np.nan
    wavfile.write(ROOMS / "nan.wav", RATE, bad)
    wavfile.write(ROOMS / "stereo.wav", RATE, good[:, :2])
    wavfile.write(ROOMS / "mono.wav", RATE, good[:, 0])
    wavfile.write(ROOMS / "silent.wav", RATE, good * 0)
    wavfile.write(ROOMS / "long.wav", RATE, np.tile(good, (26, 1)))
    (ROOMS / "text.wav").write_text("not a sound")
    (ROOMS / "cut.wav").write_bytes((ROOMS / "one.wav").read_bytes()[:3000])
    x = noise(RATE, 0.5)
    ear_file = plugin("")
    want = ear_file.run(x)
    assert np.abs(want).max() > 0.01
    names = ["gone.wav", "../one.wav", "nan.wav", "stereo.wav", "mono.wav", "silent.wav", "long.wav",
             "text.wav", "cut.wav"]  # fmt: skip
    for name in names:
        p = plugin(name)
        assert np.array_equal(p.run(x), want), name
        # The choice stays in the project, for when the file is back.
        assert p.save()["fields"]["room"] == json.dumps(name)
        p.close()
    # Without an ear file either, the sound passes through.
    p = plugin("gone.wav", sofa="")
    assert np.abs(p.run(x) - x).max() < 1e-6
    p.close()
    ear_file.close()


def test_closed_instances_are_freed():
    for _ in range(3):
        p = plugin("one.wav")
        p.load({"fields": {"room": "two.wav"}})
        p.block(np.zeros((2, 64)))
        p.close()
    names = [Path(t, "comm").read_text().strip() for t in Path("/proc/self/task").iterdir()]
    assert "bg-worker" not in names, "a closed instance is still alive"


if __name__ == "__main__":
    args = sys.argv[1:]
    if args and args[0].endswith(".so"):
        SO = os.path.abspath(args.pop(0))
    wanted = args[0] if args else ""
    tests = [(n, f) for n, f in list(globals().items()) if n.startswith("test_") and wanted in n]
    # The leak test comes first: an instance another test leaves open would fail it.
    tests.sort(key=lambda t: t[0] != "test_closed_instances_are_freed")
    failed = 0
    with tempfile.TemporaryDirectory() as tmp:
        ROOMS = Path(tmp) / "rooms"
        ROOMS.mkdir()
        os.environ["OPEN_HEADSTAGE_ROOMS"] = str(ROOMS)
        # The plugin looks for settings of the standalone program here.
        os.environ["XDG_CONFIG_HOME"] = str(Path(tmp) / "config")
        ONE = make_room(ROOMS, "one.wav", 1)
        make_room(ROOMS, "two.wav", 2, 0.25)
        for name, test in tests:
            try:
                test()
                print(f"ok    {name}", flush=True)
            except Exception as error:
                failed += 1
                line = traceback.extract_tb(error.__traceback__)[-1].lineno
                print(f"FAIL  {name}: line {line}: {error}", flush=True)
    print(f"{len(tests) - failed} passed, {failed} failed")
    sys.exit(1 if failed or not tests else 0)
