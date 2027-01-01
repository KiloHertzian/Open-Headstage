"""Acceptance tests for the built plugin: from host audio in to both ears out.

Run with `python3 tests/clap/test_plugin.py [path/to/plugin.so] [name filter]`.
Needs numpy, scipy and h5py. References are read straight from the SOFA file with h5py, so
nothing here shares code with the plugin or libmysofa.

Contract these tests fix:
- State: params `az_l el_l az_r el_r out_gain bypass eq_enable`, field `sofa-path`.
- Angles are degrees; negative azimuth is left of centre, positive elevation is up.
- `lr` below means left speaker to right ear.
- No SOFA file, or one that fails to load: the sound passes through unchanged.
- Bypass turns off the speaker simulation only. Output gain and headphone EQ stay on.
- The simulation is level-matched to bypass: K-weighted pink noise, averaged over the
  same-in-both-channels and the independent-channels case.
"""

import os
import subprocess
import sys
import tempfile
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import h5py
import numpy as np
from scipy import signal

sys.path.insert(0, str(Path(__file__).parent))
from host import Plugin  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SOFA = str(ROOT / "data/hrtf/subject_003.sofa")
SO = str(ROOT / "target/release/libopen_headstage.so")
SOFA_RATE = 44100
AZ = {"L": "L Azimuth", "R": "R Azimuth"}


def plugin(rate=SOFA_RATE, sofa=SOFA, max_block=1024, **params):
    kinds = {"bypass": "bool", "eq_enable": "bool"}
    state = {
        "params": {k: {kinds.get(k, "f32"): v} for k, v in params.items()},
        "fields": {"sofa-path": sofa},
    }
    return Plugin(SO, rate, max_block, state)


def reference(azimuth, elevation):
    """(left ear, right ear) from the raw file, for an app angle. Must be a measured point."""
    with h5py.File(SOFA) as f:
        pos = f["SourcePosition"][:]
        az, el = np.radians(pos[:, 0]), np.radians(pos[:, 1])
        dirs = np.stack([np.cos(el) * np.cos(az), np.cos(el) * np.sin(az), np.sin(el)], 1)
        a, e = np.radians(-azimuth), np.radians(elevation)
        want = np.array([np.cos(e) * np.cos(a), np.cos(e) * np.sin(a), np.sin(e)])
        i = int(np.argmax(dirs @ want))
        assert dirs[i] @ want > 1 - 1e-7, "angle is not a measured point"
        return f["Data.IR"][i].astype(np.float64)


def impulses(p, n=4000, rate_gap=2000):
    """The four responses [speaker][ear], measured one speaker at a time."""
    out = []
    for speaker in range(2):
        x = np.zeros((2, n + rate_gap))
        x[speaker, 0] = 1.0
        out.append(p.run(x)[:, :n])
    out = np.array(out, dtype=np.float64)
    assert np.abs(out).max() > 0.01, "silent"
    return out


def pad(ir, n):
    return np.pad(ir, [(0, 0)] * (ir.ndim - 1) + [(0, n - ir.shape[-1])])


def residual_db(got, want):
    """Error left after the one best common gain, relative to the signal."""
    gain = np.sum(got * want) / np.sum(want * want)
    assert gain > 0, f"gain {gain}"
    return 10 * np.log10(np.sum((got - gain * want) ** 2) / np.sum((gain * want) ** 2) + 1e-20)


def level_db(x):
    return 10 * np.log10(np.sum(x * x))


def delay_us(a, b, rate):
    """How much later `b` arrives than `a`, from the cross-correlation below 1.5 kHz."""
    sos = signal.butter(4, 1500, fs=rate, output="sos")
    a, b = (signal.resample_poly(signal.sosfilt(sos, pad(v, len(v) + 500)), 16, 1) for v in (a, b))
    corr = signal.correlate(b, a)
    return (np.argmax(corr) - (len(a) - 1)) / (16 * rate) * 1e6


def pink(n, seed):
    spectrum = np.fft.rfft(np.random.default_rng(seed).standard_normal(n))
    f = np.arange(len(spectrum), dtype=float)
    f[0] = 1
    out = np.fft.irfft(spectrum / np.sqrt(f), n)
    return 0.05 * out / np.std(out)


def k_level(x, rate):
    """K-weighted level (ITU-R BS.1770 filters at 48 kHz), both ears summed."""
    assert rate == 48000
    shelf = ([1.53512485958697, -2.69169618940638, 1.19839281085285],
             [1.0, -1.69065929318241, 0.73248077421585])
    high = ([1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621])
    for b, a in (shelf, high):
        x = signal.lfilter(b, a, x, axis=1)
    return 10 * np.log10(np.mean(x[:, rate // 2 :] ** 2))


def settle(p, seconds=1.0, x=None):
    """Lets background work finish while the host keeps calling `process`."""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        p.block(np.zeros((2, 256)) if x is None else x)
        time.sleep(0.002)


# --- the path from file to ear -------------------------------------------------------------


def test_reports_no_latency():
    p = plugin()
    assert p.id == b"com.opensource.open-headstage"
    assert p.latency() == 0
    p.close()


def test_measured_angles_reach_the_right_ears():
    """Each speaker lands on its own measured point, from the very first sample."""
    for left, right in [((-30, 0), (30, 0)), ((-45, 0), (10, 0)), ((20, 0), (-80, 0)), ((0, 0), (0, 0))]:
        p = plugin(az_l=float(left[0]), el_l=float(left[1]), az_r=float(right[0]), el_r=float(right[1]))
        got = impulses(p)
        want = np.array([reference(*left), reference(*right)])
        err = residual_db(got, pad(want, got.shape[-1]))
        assert err < -40, f"{left} {right}: error {err:.1f} dB"
        p.close()


def test_elevation_is_up_and_per_speaker():
    with h5py.File(SOFA) as f:
        pos = f["SourcePosition"][:]
    points = []
    for up in (1, -1):
        for side in (1, -1):
            az = (pos[:, 0] + 180) % 360 - 180
            ok = (up * pos[:, 1] > 15) & (np.abs(pos[:, 1]) < 44) & (side * az > 15) & (np.abs(az) < 80)
            i = np.where(ok)[0][0]
            points.append((float(-az[i]), float(pos[i, 1])))
    for left, right in [(points[0], points[3]), (points[2], points[1])]:
        p = plugin(az_l=left[0], el_l=left[1], az_r=right[0], el_r=right[1])
        got = impulses(p)
        want = np.array([reference(*left), reference(*right)])
        err = residual_db(got, pad(want, got.shape[-1]))
        assert err < -30, f"{left} {right}: error {err:.1f} dB"
        p.close()


def test_level_and_time_differences_at_other_rates():
    for rate in (48000, 96000):
        p = plugin(rate=rate, az_l=-30.0, az_r=30.0)
        got = impulses(p)
        for speaker, azimuth in enumerate((-30, 30)):
            ref = reference(azimuth, 0)
            ild = level_db(got[speaker][0]) - level_db(got[speaker][1])
            want_ild = level_db(ref[0]) - level_db(ref[1])
            itd = delay_us(got[speaker][0], got[speaker][1], rate)
            want_itd = delay_us(ref[0], ref[1], SOFA_RATE)
            assert abs(want_ild) > 5 and abs(want_itd) > 150, "reference check"
            assert abs(ild - want_ild) < 0.5, f"{rate}: level {ild:.2f} dB, want {want_ild:.2f}"
            assert abs(itd - want_itd) < 12, f"{rate}: time {itd:.0f} us, want {want_itd:.0f}"
        p.close()


def test_delays_in_the_file_are_applied():
    """Whole and fractional sample delays, stored apart from the filters."""
    with tempfile.TemporaryDirectory() as tmp:
        for delays in ((0.0, 20.0), (33.0, 21.5)):
            path = Path(tmp) / f"d{delays[1]}.sofa"
            path.write_bytes(Path(SOFA).read_bytes())
            with h5py.File(path, "r+") as f:
                f["Data.Delay"][:] = [delays]
            for rate in (SOFA_RATE, 96000):
                ears = []
                for file in (SOFA, str(path)):
                    p = plugin(rate=rate, sofa=file, az_l=-30.0, az_r=30.0)
                    ears.append(impulses(p))
                    p.close()
                for speaker in range(2):
                    for ear in range(2):
                        got = delay_us(ears[0][speaker][ear], ears[1][speaker][ear], rate)
                        want = delays[ear] / SOFA_RATE * 1e6
                        assert abs(got - want) < 3, f"{rate} {delays}: {got:.1f} us, want {want:.1f}"
                        change = level_db(ears[1][speaker][ear]) - level_db(ears[0][speaker][ear])
                        assert abs(change) < 0.3, f"delay changed the level by {change:.2f} dB"


# --- behaviour in a host -------------------------------------------------------------------


def test_block_sizes_do_not_change_the_sound():
    x = np.random.default_rng(1).standard_normal((2, 40000)) * 0.1
    runs = []
    for blocks in (512, 64, 1024, [1, 300, 7, 480, 1024, 33]):
        p = plugin(eq_enable=True, out_gain=0.5)
        runs.append(p.run(x, blocks))
        p.close()
    for other in runs[1:]:
        assert np.abs(other - runs[0]).max() < 1e-5
    p = plugin(eq_enable=True, out_gain=0.5)
    assert np.abs(p.run(x, 512, in_place=True) - runs[0]).max() < 1e-6
    p.block(np.zeros((2, 0)))
    p.close()


def test_no_file_or_a_bad_file_passes_sound_through():
    x = np.random.default_rng(2).standard_normal((2, 8000)) * 0.1
    with tempfile.TemporaryDirectory() as tmp:
        junk = Path(tmp) / "junk.sofa"
        junk.write_bytes(b"not a sofa file" * 100)
        for sofa in ("", "/nonexistent/file.sofa", str(junk), tmp):
            p = plugin(sofa=sofa)
            assert np.abs(p.run(x) - x).max() < 1e-6, repr(sofa)
            p.close()


def test_state_survives_a_round_trip():
    p = plugin(az_l=-41.0, el_r=12.0, bypass=True)
    saved = p.save()
    assert saved["fields"]["sofa-path"] == f'"{SOFA}"'
    assert abs(saved["params"]["az_l"]["f32"] + 41) < 1e-3
    assert abs(saved["params"]["el_r"]["f32"] - 12) < 1e-3
    assert saved["params"]["bypass"]["bool"] is True
    p.close()


def test_moving_a_speaker_while_playing():
    """New angles arrive, without a click, and end exactly where a fresh start would."""
    rate = SOFA_RATE
    p = plugin(az_l=-30.0, az_r=30.0)
    t = np.arange(rate * 2) / rate
    tone = 0.2 * np.sin(2 * np.pi * 200 * t)
    x = np.stack([tone, tone])
    out, at = [], 0
    while at + 256 <= x.shape[1]:
        events = [p.event(AZ["L"], (-80 + 90) / 180, time=100)] if at == 256 * 60 else []
        out.append(p.block(x[:, at : at + 256], events))
        time.sleep(0.001)
        at += 256
    y = np.concatenate(out, axis=1).astype(np.float64)
    bend = np.abs(np.diff(y, 2, axis=1))
    steady = max(bend[:, 4000:12000].max(), bend[:, -8000:].max())
    assert bend[:, 4000:].max() < 2 * steady, f"click: {bend[:, 4000:].max() / steady:.1f}x"
    settle(p)
    want = plugin(az_l=-80.0, az_r=30.0)
    assert np.abs(impulses(p) - impulses(want)).max() < 1e-4
    p.close()
    want.close()


def test_the_last_of_many_moves_wins():
    p = plugin()
    rng = np.random.default_rng(3)
    for i in range(600):
        name = AZ["LR"[i % 2]]
        p.block(np.zeros((2, 64)), [p.event(name, rng.random(), time=int(rng.integers(64)))])
        if i % 50 == 0:
            time.sleep(0.005)
    p.block(np.zeros((2, 64)), [p.event(AZ["L"], (-55 + 90) / 180), p.event(AZ["R"], (65 + 90) / 180)])
    settle(p)
    want = plugin(az_l=-55.0, az_r=65.0)
    assert np.abs(impulses(p) - impulses(want)).max() < 1e-4
    p.close()
    want.close()


def test_state_loads_while_active():
    p = plugin(sofa="")
    p.run(np.zeros((2, 2000)))
    p.load({"fields": {"sofa-path": SOFA}, "params": {"az_l": {"f32": -45.0}}})
    settle(p)
    want = plugin(az_l=-45.0)
    assert np.abs(impulses(p) - impulses(want)).max() < 1e-4
    p.load({"fields": {"sofa-path": ""}})
    settle(p)
    x = np.random.default_rng(4).standard_normal((2, 4000)) * 0.1
    assert np.abs(p.run(x) - x).max() < 1e-6
    p.close()
    want.close()


def test_a_new_sample_rate_reloads_the_filters():
    p = plugin(rate=44100)
    p.run(np.zeros((2, 1000)))
    p.deactivate()
    p.activate(96000)
    want = plugin(rate=96000)
    assert np.abs(impulses(p) - impulses(want)).max() < 1e-4
    # A move after the change must be prepared at the new rate too.
    for q in (p, want):
        q.block(np.zeros((2, 64)), [q.event(AZ["L"], (-60 + 90) / 180)])
        settle(q)
    fresh = plugin(rate=96000, az_l=-60.0)
    ref = impulses(fresh)
    assert np.abs(impulses(p) - ref).max() < 1e-4
    assert np.abs(impulses(want) - ref).max() < 1e-4
    for q in (p, want, fresh):
        q.close()


def test_reset_forgets_the_sound():
    p = plugin()
    assert np.abs(p.run(np.random.default_rng(5).standard_normal((2, 5000)))).max() > 0.01
    p.reset()
    assert np.abs(p.run(np.zeros((2, 5000)))).max() == 0
    p.close()


# --- bypass and gain -----------------------------------------------------------------------


def test_bypass_is_level_matched():
    rate, n = 48000, 48000 * 6
    a, b = pink(n, 6), pink(n, 7)
    cases = {"same": np.stack([a, a]), "independent": np.stack([a, b])}
    for left, right in ((-30.0, 30.0), (-80.0, 80.0), (-10.0, 60.0)):
        diffs = {}
        for name, x in cases.items():
            on = plugin(rate=rate, az_l=left, az_r=right)
            off = plugin(rate=rate, az_l=left, az_r=right, bypass=True)
            diffs[name] = k_level(on.run(x), rate) - k_level(off.run(x), rate)
            on.close()
            off.close()
        powers = np.mean([10 ** (d / 10) for d in diffs.values()])
        assert abs(10 * np.log10(powers)) < 0.3, f"{left}/{right}: {diffs}"


def test_bypass_keeps_gain_and_is_otherwise_untouched():
    x = np.random.default_rng(8).standard_normal((2, 8000)) * 0.1
    p = plugin(bypass=True, out_gain=0.5)
    assert np.abs(p.run(x) - 0.5 * x).max() < 1e-6
    p.close()


def test_output_gain_scales_the_simulation():
    x = np.random.default_rng(9).standard_normal((2, 8000)) * 0.1
    full, half = plugin(out_gain=1.0), plugin(out_gain=0.5)
    loud = full.run(x)
    assert np.abs(loud).max() > 0.01
    assert np.abs(0.5 * loud - half.run(x)).max() < 1e-6
    full.close()
    half.close()


def test_bypass_and_gain_switch_without_a_click():
    rate = SOFA_RATE
    t = np.arange(rate) / rate
    tone = 0.2 * np.sin(2 * np.pi * 200 * t)
    x = np.stack([tone, tone])
    for name, frm, to in (("Bypass", 0.0, 1.0), ("Output Gain", 1.0, 0.2)):
        p = plugin()
        out, at, i = [], 0, 0
        while at + 256 <= x.shape[1]:
            events = {40: [p.event(name, to, time=37)], 90: [p.event(name, frm, time=200)]}.get(i, [])
            out.append(p.block(x[:, at : at + 256], events))
            at += 256
            i += 1
        y = np.concatenate(out, axis=1).astype(np.float64)
        bend = np.abs(np.diff(y, 2, axis=1))
        steady = max(bend[:, 4000:9000].max(), bend[:, 16000:22000].max())
        assert bend[:, 4000:].max() < 2 * steady, f"{name}: {bend[:, 4000:].max() / steady:.1f}x"
        p.close()


def band(i, kind, freq, q, gain):
    return {f"en_{i}": ("bool", True), f"type_{i}": ("i32", kind), f"fc_{i}": ("f32", freq),
            f"q_{i}": ("f32", q), f"gain_{i}": ("f32", gain)}  # fmt: skip


def with_bands(rate, sofa, bands, **params):
    p = plugin(rate=rate, sofa=sofa, eq_enable=True, **params)
    p.load({"params": {k: {t: v} for b in bands for k, (t, v) in b.items()}})
    return p


def test_equaliser_curve():
    """Two peaking bands against the audio EQ cookbook formula, with and without bypass."""
    rate, bands = 48000, [(1, 1000.0, 1.0, 6.0), (10, 5000.0, 2.0, -9.0)]
    x = np.zeros((2, 16384))
    x[:, 0] = 1
    freqs = np.array([100, 500, 1000, 2000, 4000, 5000, 8000, 15000.0])
    want = np.ones(len(freqs), dtype=complex)
    for _, f0, q, gain in bands:
        a, w = 10 ** (gain / 40), 2 * np.pi * f0 / rate
        alpha = np.sin(w) / (2 * q)
        b_, a_ = [1 + alpha * a, -2 * np.cos(w), 1 - alpha * a], [1 + alpha / a, -2 * np.cos(w), 1 - alpha / a]
        want *= signal.freqz(b_, a_, freqs, fs=rate)[1]
    for bypass in (False, True):
        p = with_bands(rate, "", [band(i, 0, f, q, g) for i, f, q, g in bands], bypass=bypass)
        p.run(np.zeros((2, rate // 2)))
        y = p.run(x)
        for ear in y:
            got = signal.freqz(ear.astype(float), 1, freqs, fs=rate)[1]
            err = np.abs(20 * np.log10(np.abs(got) / np.abs(want))).max()
            assert err < 0.1, f"bypass {bypass}: {err:.2f} dB off"
        p.close()


def test_equaliser_extremes_do_not_crash():
    x = np.random.default_rng(10).standard_normal((2, 4000)) * 0.1
    for rate in (8000, 22050, 44100, 192000):
        for kind in range(8):
            for freq, q, gain in ((20.0, 0.1, 16.0), (20000.0, 10.0, -16.0), (20000.0, 0.1, 16.0)):
                p = with_bands(rate, "", [band(i, kind, freq, q, gain) for i in (1, 2)])
                y = p.run(x)
                assert np.isfinite(y).all(), f"{rate} type {kind} {freq} {q} {gain}"
                p.close()


# --- lifetime ------------------------------------------------------------------------------


def test_many_instances():
    """Open and close, some mid-move; two live instances do not share anything."""
    a, b = plugin(az_l=-30.0), plugin(az_l=-80.0)
    for _ in range(25):
        p = plugin()
        p.block(np.zeros((2, 64)), [p.event(AZ["L"], np.random.random())])
        p.close()
    ia, ib = impulses(a), impulses(b)
    assert residual_db(ia[0], pad(reference(-30, 0), ia.shape[-1])) < -40
    assert residual_db(ib[0], pad(reference(-80, 0), ib.shape[-1])) < -40
    a.close()
    b.close()


def test_loading_the_plugin_touches_no_audio_device():
    code = (
        f"import sys; sys.path.insert(0, {str(Path(__file__).parent)!r}); from host import Plugin; "
        f"p = Plugin({SO!r}, 48000); p.close()"
    )
    cmd = ["strace", "-f", "-e", "trace=open,openat", sys.executable, "-c", code]
    run = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
    assert run.returncode == 0, run.stderr[-500:]
    assert "libopen_headstage" in run.stderr, "trace is empty"
    bad = [s for s in run.stderr.splitlines() if "/dev/snd" in s or "/dev/dsp" in s or "alsa.conf" in s]
    assert not bad, bad[0]


def run_one(name):
    """Each test runs in its own process, so a crash in the plugin fails only that test."""
    cmd = [sys.executable, __file__, SO, "--only", name]
    try:
        run = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=300)
    except subprocess.TimeoutExpired:
        return name, False, "timed out"
    lines = [s for s in run.stdout.splitlines() if s.startswith("RESULT ")]
    if lines:
        return name, run.returncode == 0, lines[-1][7:]
    panic = [s for s in run.stderr.splitlines() if "panic" in s or "alloc" in s]
    return name, False, f"process died ({run.returncode}): {' | '.join(panic)[:400]}"


def only(name):
    try:
        globals()[name]()
    except Exception as error:
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        print(f"\nRESULT line {line}: {error}", flush=True)
        os._exit(1)
    print("\nRESULT ok", flush=True)


if __name__ == "__main__":
    args = sys.argv[1:]
    if args and args[0].endswith(".so"):
        SO = os.path.abspath(args.pop(0))
    if args and args[0] == "--only":
        only(args[1])
        sys.exit(0)
    wanted = args[0] if args else ""
    names = [n for n in globals() if n.startswith("test_") and wanted in n]
    with ThreadPoolExecutor(max_workers=6) as pool:
        results = list(pool.map(run_one, names))
    for name, good, note in results:
        print(f"{'ok   ' if good else 'FAIL '} {name}{'' if good else ': ' + note}")
    failed = sum(not good for _, good, _ in results)
    print(f"{len(results) - failed} passed, {failed} failed")
    sys.exit(1 if failed or not results else 0)
