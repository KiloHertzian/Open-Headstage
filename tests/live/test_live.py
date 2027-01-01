#!/usr/bin/env python3
"""Acceptance tests for headstage-live, written from its contract alone.

    python3 tests/live/test_live.py [path to headstage-live] [name filter]

Every test starts its own private PipeWire server with two null sinks
(test_out, test_out2). Nothing is played on hardware. HS_KEEP=1 keeps each
test's temporary directory (logs and recordings). The window tests need Xvfb,
xdotool, tesseract and ImageMagick.
"""

import ctypes
import json
import os
import shutil
import signal
import site
import stat
import sys
import tempfile
import time
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))


def enter_private_session():
    """Re-runs this script under its own D-Bus, with a scrubbed environment."""
    base = tempfile.mkdtemp(prefix="hs-bus-", dir="/tmp")
    conf = os.path.join(base, "dbus.conf")
    with open(conf, "w") as f:
        f.write(
            "<busconfig><type>session</type><listen>unix:tmpdir=%s</listen>"
            '<policy context="default"><allow send_destination="*" eavesdrop="true"/>'
            '<allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' % base
        )
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LANG": "C.UTF-8",
        "XDG_RUNTIME_DIR": base,
        "PIPEWIRE_RUNTIME_DIR": base,
        "PYTHONUSERBASE": site.getuserbase(),
        "PYTHONDONTWRITEBYTECODE": "1",
        "HS_PRIVATE": base,
    }
    for key in ("HS_KEEP", "TMPDIR"):
        if key in os.environ:
            env[key] = os.environ[key]
    os.execvpe(
        "dbus-run-session",
        ["dbus-run-session", f"--config-file={conf}", "--", sys.executable, os.path.abspath(__file__), *sys.argv[1:]],
        env,
    )


if __name__ == "__main__" and "HS_PRIVATE" not in os.environ:
    enter_private_session()

import numpy as np  # noqa: E402

import analysis as an  # noqa: E402
import window  # noqa: E402
from rig import FILM_CHANNELS, FILM_OUT, FILM_SINK, OUT, OURS, SINK, Failure, Rig, Unsafe, check  # noqa: E402

TESTS = []
S = 48000
D = an.limiter_delay(S)  # the only delay the program may add
H = an.HEADROOM
# Room for the difference between the program's loudness estimate and ours.
# equal_loudness holds it to the contract's 0.5 dB.
LEVEL_DB = 0.7


def test(fn=None, **options):
    """Registers a test; `options` go to its Rig."""
    if fn is None:
        return lambda fn: test(fn, **options)
    fn.options = options
    TESTS.append(fn)
    return fn


def preset(rig, name, irs, rate=S, dtype=np.float32):
    return an.write_preset(rig.path(name + ".wav"), irs, rate, dtype)


def same_as(rec, irs, what, tap="test_out", limit=-60.0, maxlag=4096, rate=S):
    """The recorded sink holds the reference rendered by `irs` (None: the
    original): the headroom below it, the limiter's delay late and no more."""
    want = an.rendered(rec["ref"], irs, rate)
    lag = an.best_lag(rec[tap], want, maxlag)
    gain, db = an.fit(rec[tap], an.shift(want, lag))
    check(db < limit, f"{what}: differs from the expected rendering by {db:.1f} dB (limit {limit}), lag {lag}")
    check(abs(gain) < LEVEL_DB, f"{what}: {gain:+.2f} dB from the level it must have")
    exact_lag(lag, what, rate)
    return lag


def exact_lag(lag, what, rate=S):
    """`lag` is what is left once the limiter's delay has been allowed for."""
    delay = an.limiter_delay(rate)
    check(lag == 0, f"{what}: delayed {delay + lag} samples against a direct link, not {delay}")


def expected_peak(rec, irs, tap="test_out"):
    """The highest sample `rec` should hold, at the program's own loudness estimate."""
    want = an.rendered(rec["ref"], irs)
    gain, _ = an.fit(rec[tap], want)
    check(abs(gain) < LEVEL_DB, f"level is {gain:+.2f} dB from what it must be")
    return np.abs(want).max() * 10 ** (gain / 20)


def silent(x, what):
    check(np.abs(x).max() < 1e-4, f"{what}: should be silent, peak {np.abs(x).max():.4f}")


def at_rest(rec, extra=0):
    """The stretch where a continuous stimulus is certainly in the output."""
    return slice(rec["on"] + extra, rec["off"] - 200)


def no_click(x, steady, what, start):
    step, at = an.max_step(x)
    check(
        step <= 2 * steady,
        f"{what}: click, sample-to-sample jump {step:.4f} where the steady signal moves at most {steady:.4f}"
        f" (at {(start + at) / S:.3f} s in the recording)",
    )


# -- command line and protocol -------------------------------------------------


@test
def list_outputs(rig):
    app = rig.app("--list-outputs", ready=False)
    try:
        code = app.proc.wait(10)
    except Exception:
        raise Failure("--list-outputs did not exit")
    app.thread.join(2)
    text = []
    while not app.lines.empty():
        line = app.lines.get()
        if line is not None:
            text.append(line)
    text = "\n".join(text)
    check(code == 0, f"exit code {code}; stderr: {app.stderr()}")
    check("test_out2" in text and text.count("test_out") >= 2, f"both outputs not listed: {text!r}")
    check(SINK not in text, "lists its own sink as an output")


@test
def nodes_and_status(rig):
    room = preset(rig, "made-up-room", an.room())
    app = rig.app("--room", room)
    nodes = rig.nodes()
    check(SINK in nodes and OUT in nodes, f"ready printed but nodes missing: {sorted(map(str, nodes))}")
    props = nodes[SINK]["info"]["props"]
    check(props.get("media.class") == "Audio/Sink", f"media.class {props.get('media.class')}")
    check(props.get("node.description") == "Open Headstage", f"description {props.get('node.description')!r}")
    for node, direction in ((SINK, "input"), (OUT, "output")):
        rig.wait_ports(node, direction, 2)
        count = len(rig.ports(node, direction))
        check(count == 2, f"{node} has {count} {direction} ports, not stereo")
    rig.wait_target("test_out")
    rig.play(an.noise(1.0))
    st = app.status()
    missing = [k for k in ("rate", "quantum", "room", "bypass", "volume_db", "output", "late_blocks", "limited") if k not in st]
    check(not missing, f"status lacks {missing}: {st}")
    check(st["rate"] == 48000 and st["quantum"] == 1024, f"rate/quantum wrong: {st}")
    check("made-up-room" in str(st["room"]), f"room does not name the preset: {st['room']!r}")
    check(st["bypass"] is False, f"bypass {st['bypass']!r}")
    check(-60 <= st["volume_db"] <= 0, f"volume_db {st['volume_db']!r}")
    check(st["output"] == "test_out", f"output {st['output']!r}")
    check(type(st["late_blocks"]) is int and type(st["limited"]) is int, f"counters not integers: {st}")
    check(st["limited"] == 0, f"limited counts on quiet material: {st['limited']}")
    new = {k: st.get(k) for k in ("headroom_db", "delay_samples", "room_on", "reason")}
    check(new["headroom_db"] is not None and abs(new["headroom_db"] - 7) < 1e-3, f"headroom_db: {new}")
    check(new["delay_samples"] == D, f"delay_samples at 48 kHz: {new}")
    check(new["room_on"] is True and new["reason"] == "on", f"with a room and no rule: {new}")


@test
def protocol(rig):
    app = rig.app()
    lines = ["status", "frobnicate", "volume -10", "volume loud", "bypass on", "bypass sideways", "bypass off", "status"]
    for line in lines:
        app.send(line)
    got = [app.reply() for _ in lines]
    want = [True, False, True, False, True, False, True, True]
    for line, value, ok in zip(lines, got, want):
        check(value.get("ok") is ok, f"{line!r} answered {value}")
        if not ok:
            check(isinstance(value.get("error"), str) and value["error"], f"{line!r}: no error text")
    check(got[-1].get("volume_db") == -10, f"volume not kept: {got[-1]}")
    for line in ("off-for-steam maybe", "off-for-steam", "only-with"):
        value = app.cmd(line, ok=False)
        check(isinstance(value.get("error"), str) and value["error"], f"{line!r}: no error text")
    for line in ("only-with test_out2", "only-with off", "off-for-steam on", "off-for-steam off"):
        app.cmd(line)
    time.sleep(0.5)
    check(app.lines.empty(), "more than one line per command on stdout")
    app.proc.stdin.close()
    time.sleep(1.5)
    check(app.proc.poll() is None, "end of stdin made it quit")
    check(OURS <= set(rig.nodes()), "end of stdin removed its nodes")


# -- signal --------------------------------------------------------------------


@test
def passthrough_without_room(rig):
    app = rig.app()
    rig.wait_target("test_out")
    stim = an.noise(3.0)
    stim[S:2 * S, 1] = 0  # any crossfeed shows while the right side is silent
    rec = rig.play(stim)
    same_as(rec, None, "without a room", limit=-90)
    check(app.status()["room"] in (None, "", "none"), "status names a room although none was given")


@test
def convolution_four_paths(rig):
    irs = an.room()
    rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    stim = an.noise(6.0)
    stim[: 2 * S, 1] = 0  # left speaker alone
    stim[2 * S : 4 * S, 0] = 0  # right speaker alone
    rec = rig.play(stim)
    want = an.rendered(rec["ref"], irs)
    lag = an.best_lag(rec["test_out"], want)
    exact_lag(lag, "with a room")
    gain, _ = an.fit(rec["test_out"], want)
    check(abs(gain) < LEVEL_DB, f"{gain:+.2f} dB from the level it must have")
    want = want * 10 ** (gain / 20)
    on = rec["on"] + D
    failed = []
    # Each segment starts once the other speaker's tail has ended.
    for index, (start, ear) in enumerate(((0.0, 0), (0.0, 1), (2.3, 0), (2.3, 1))):
        a, b = on + int(start * S), on + int((start + 1.6) * S)
        db = an.err_db(rec["test_out"][a:b, ear], want[a:b, ear])
        if db >= -90:
            failed.append(f"{an.PATHS[index]} {db:.1f} dB")
    check(not failed, f"wrong rendering (lag {lag}): " + "; ".join(failed))
    db = an.err_db(rec["test_out"], want)
    check(db < -90, f"both speakers together: {db:.1f} dB")


@test
def exact_delay(rig):
    at = 480  # the room's one tap: a whole number of samples at all three rates
    path = preset(rig, "one-tap", an.deltas((at, 0.8), None, None, (at, 0.8)))
    app = rig.app("--room", path)
    rig.wait_target("test_out")

    def verify(rate, room_delay, what):
        rec = rig.play(an.noise(2.0, rate=rate), rate=rate)
        want = an.shift(rec["ref"], room_delay + an.limiter_delay(rate))
        lag = an.best_lag(rec["test_out"], want)
        exact_lag(lag, f"{what} at {rate} Hz", rate)

    for rate in (48000, 96000, 44100):
        rig.force("rate", rate)
        time.sleep(2.0)
        verify(rate, at * rate // S, "with a room")
        # Read after sound has run: an idle graph keeps its old rate.
        st = app.status()
        check(st["rate"] == rate, f"graph did not change to {rate}: {st}")
        check(st.get("delay_samples") == an.limiter_delay(rate), f"delay_samples at {rate}: {st.get('delay_samples')}")
        app.cmd("bypass on")
        time.sleep(0.5)
        verify(rate, 0, "bypassed")
        app.cmd("bypass off")
        app.cmd("room none")
        time.sleep(0.5)
        verify(rate, 0, "with no room")
        app.cmd("room " + path)
        time.sleep(0.5)


@test
def hot_input_held_under_ceiling(rig):
    """Far over full scale: turned down, not clipped, never above -1 dBFS."""
    control = an.control_room()
    app = rig.app()
    rig.wait_target("test_out")
    for what, irs in (("without a room", None), ("in a room", control)):
        if irs is not None:
            app.cmd("room " + preset(rig, "control", irs))
            time.sleep(0.5)
        for freq in (997, 60):
            # 6 dB over the ceiling if nothing held it.
            unit = an.sine(3.0, freq, amp=1.0)
            amp = 1.8 / np.abs(an.rendered(unit, irs)).max()
            stim = an.sine(3.0, freq, amp=amp)
            before = app.status().get("limited", 0)
            rec = rig.play(stim)
            name = f"{freq} Hz {what}"
            check(np.abs(rec["ref"]).max() > 0.99 * amp, "harness: the hot stimulus did not arrive")
            steady = rec["test_out"][rec["on"] + S // 2 : rec["off"] - S // 2]
            thd = an.distortion(steady, freq)
            check(thd < 0.01, f"{name}: distortion {thd:.1%}")
            peak = np.abs(rec["test_out"]).max()
            check(peak <= an.CEILING * 1.00001, f"{name}: peak {an.peak_db(rec['test_out']):+.2f} dBFS, above -1")
            check(peak >= 0.98 * an.CEILING, f"{name}: turned down too far, peak {an.peak_db(steady):+.2f} dBFS")
            acted = app.status()["limited"] - before
            check(0 < acted <= len(stim) + S // 2, f"{name}: limited counts {acted} of {len(stim)} frames")
        if irs is None:
            # Just under the ceiling, and hot input turned down by the volume
            # before the limiter: neither is touched.
            for amp, volume in ((1.9, 0), (4.0, -12)):
                time.sleep(1.0)  # the limiter releases
                app.cmd(f"volume {volume}")
                time.sleep(0.3)
                before = app.status()["limited"]
                rec = rig.play(an.sine(2.0, 440, amp=amp))
                want = an.shift(rec["ref"] * H * 10 ** (volume / 20), D)
                db = an.err_db(rec["test_out"], want)
                check(db < -90, f"amplitude {amp} at volume {volume} was not left alone: {db:.1f} dB")
                check(app.status()["limited"] == before, f"limited counts below the ceiling: {app.status()}")
            app.cmd("volume 0")


@test
def loud_music_in_a_room_stays_clean(rig):
    irs = an.control_room()
    app = rig.app("--room", preset(rig, "control", irs))
    rig.wait_target("test_out")
    stim = an.music(8.0)
    rec = rig.play(stim)
    out = rec["test_out"]
    want = an.rendered(rec["ref"], irs)
    lag = an.best_lag(out, want)
    gain, db = an.fit(out, an.shift(want, lag))
    check(db < -40, f"loud music is distorted: {db:.1f} dB away from the clean rendering")
    check(np.abs(out).max() <= an.CEILING * 1.00001, f"peak {an.peak_db(out):+.2f} dBFS, above -1")
    share = app.status()["limited"] / len(stim)
    check(share < 0.005, f"limiter acted on {share:.2%} of the frames (limit 0.5 %)")
    check(abs(gain) < LEVEL_DB, f"{gain:+.2f} dB from the level it must have")
    exact_lag(lag, "loud music")


@test
def equal_loudness(rig):
    """A room, the original under bypass and no room are all equally loud."""
    app = rig.app()
    rig.wait_target("test_out")
    stim = an.pink(4.0)

    def level():
        rec = rig.play(stim)
        s = at_rest(rec, 4000)
        return an.loudness_db(rec["test_out"][s]) - an.loudness_db(rec["ref"][s])

    none = level()
    check(abs(none + 7) < 0.3, f"no room: {none:+.2f} dB against the original, not -7")
    rooms = {
        "control room": an.control_room(),
        "asymmetric": an.room(),
        "flat": an.deltas((10, 0.4), (30, 0.25), (50, 0.2), (70, 0.35)),
    }
    failed = []
    for name, irs in rooms.items():
        app.cmd("room " + preset(rig, name, irs))
        time.sleep(0.5)
        on = level()
        app.cmd("bypass on")
        time.sleep(0.5)
        off = level()
        app.cmd("bypass off")
        if abs(on - off) >= 0.5 or abs(off + 7) >= 0.3 or abs(on + 7) >= LEVEL_DB:
            failed.append(f"{name}: room {on:+.2f}, bypass {off:+.2f} dB against the original (want -7 and -7)")
    check(not failed, "; ".join(failed))


@test
def preset_96k_converted(rig):
    irs = an.bandpass_room(96000)
    # A filter's samples scale with the rate ratio when converted.
    from scipy.signal import resample_poly

    want_irs = resample_poly(irs, 1, 2, axis=1) * 2
    rig.app("--room", preset(rig, "fast-room", irs, rate=96000))
    rig.wait_target("test_out")
    converted(rig.play(an.noise(4.0)), want_irs, S, "96 kHz preset at 48 kHz")


def converted(rec, irs, rate, what):
    """Like `same_as` for a resampled room: a fraction of a sample may remain."""
    out = an.lowpass(rec["test_out"], rate)
    want = an.lowpass(an.rendered(rec["ref"], irs, rate), rate)
    gain, _ = an.fit(out, an.shift(want, an.best_lag(out, want)))
    lag, db = an.aligned_fine(out, want * 10 ** (gain / 20))
    check(abs(lag) <= 4, f"{what}: timing off by {lag:.2f} samples (error {db:.1f} dB)")
    check(db < -30, f"{what}: tone wrong: {db:.1f} dB from the expected response")
    check(abs(gain) < LEVEL_DB + 0.1, f"{what}: {gain:+.2f} dB from the level it must have")


@test
def graph_rate_change(rig):
    irs = an.bandpass_room(48000)
    from scipy.signal import resample_poly

    irs96 = resample_poly(irs, 2, 1, axis=1) / 2
    app = rig.app("--room", preset(rig, "band", irs))
    rig.wait_target("test_out")

    def verify(rate, want_irs, what):
        rec = rig.play(an.noise(4.0, rate=rate), rate=rate)
        st = app.status()
        check(st["rate"] == rate, f"{what}: status rate {st['rate']}")
        check(st.get("delay_samples") == an.limiter_delay(rate), f"{what}: delay_samples {st.get('delay_samples')}")
        converted(rec, want_irs, rate, what)

    verify(48000, irs, "at 48 kHz")
    rig.run("pw-metadata", "-n", "settings", "0", "clock.force-rate", "96000")
    time.sleep(2.0)
    verify(96000, irs96, "after the graph went to 96 kHz")
    rig.run("pw-metadata", "-n", "settings", "0", "clock.force-rate", "0")
    time.sleep(2.0)
    verify(48000, irs, "back at 48 kHz")


# -- bypass, volume, rooms -----------------------------------------------------


@test
def bypass_matched_loudness(rig):
    irs = an.deltas((10, 0.4), (30, 0.25), (50, 0.2), (70, 0.35))
    app = rig.app("--room", preset(rig, "flat", irs))
    rig.wait_target("test_out")
    rec = rig.play(an.pink(10.0), events=[(3.0, lambda: app.cmd("bypass on")), (6.5, lambda: app.cmd("bypass off"))])

    def part(x, a, b):
        return x[rec["on"] + int(a * S) : rec["on"] + int(b * S)]

    out, ref = rec["test_out"], rec["ref"]
    processed = an.loudness_db(part(out, 1.0, 2.5)) - an.loudness_db(part(ref, 1.0, 2.5))
    bypassed = an.loudness_db(part(out, 4.0, 6.0)) - an.loudness_db(part(ref, 4.0, 6.0))
    check(abs(processed - bypassed) < 0.5, f"bypass is {bypassed - processed:+.2f} dB against the room (limit 0.5)")
    check(abs(bypassed + 7) < 0.3, f"bypass is {bypassed:+.2f} dB against the original, not -7")
    db = an.err_db(part(out, 4.0, 6.0), part(an.rendered(ref), 4.0, 6.0))
    check(db < -90, f"bypass is not the original sound, {D} samples late: {db:.1f} dB")
    gain, db = an.fit(part(out, 7.5, 9.5), part(an.rendered(ref, irs), 7.5, 9.5))
    check(db < -60, f"room not restored after bypass off: {db:.1f} dB")
    check(abs(gain) < LEVEL_DB, f"room after bypass off: {gain:+.2f} dB from the level it must have")


@test
def bypass_no_click(rig):
    # A half-period delay at 200 Hz: room and bypass are in opposite phase.
    irs = an.deltas((120, 0.6), None, None, (120, 0.6))
    app = rig.app("--room", preset(rig, "opposite", irs))
    rig.wait_target("test_out")
    events = [(1.0 + 0.83 * i, lambda s=s: app.cmd("bypass " + s)) for i, s in enumerate(("on", "off") * 3)]
    rec = rig.play(an.sine(7.0, 200), events=events)
    span = at_rest(rec, 2000)
    out, ref = rec["test_out"][span], an.shift(rec["ref"], D)[span]
    signs = np.sign([np.sum(out[i : i + 2400] * ref[i : i + 2400]) for i in range(0, len(out) - 2400, 2400)])
    check(signs.min() < 0 < signs.max(), "bypass on/off made no audible difference")
    no_click(out, 0.3 * H * 2 * np.sin(np.pi * 200 / S), "toggling bypass", span.start)
    check(np.abs(out).max() <= 1.05 * 0.3 * H, f"toggling bypass raises the peak to {np.abs(out).max():.3f}")


@test
def volume_steps(rig):
    app = rig.app()
    rig.wait_target("test_out")
    steps = [-6, -20, -3, -60, 0]
    events = [(1.0 + i, lambda v=v: app.cmd(f"volume {v}")) for i, v in enumerate(steps)]
    rec = rig.play(an.sine(7.0, 200), events=events)
    out, ref = rec["test_out"], rec["ref"]
    for i, v in enumerate([0, *steps]):
        a, b = rec["on"] + int((i + 0.4) * S), rec["on"] + int((i + 0.8) * S)
        got = an.level_db(out[a:b]) - an.level_db(ref[a:b])
        check(abs(got - (v - 7)) <= 0.2, f"volume {v} dB gives {got:.2f} dB against the original, not {v - 7}")
    span = at_rest(rec, 2000)
    no_click(out[span], 0.3 * H * 2 * np.sin(np.pi * 200 / S), "volume steps", span.start)
    for bad in ("volume 12", "volume -90", "volume nan"):
        app.cmd(bad, ok=None)
        v = app.status()["volume_db"]
        check(isinstance(v, (int, float)) and -60 <= v <= 0, f"after {bad!r} volume_db is {v!r}")
    app.cmd("volume 0")
    time.sleep(0.3)
    same_as(rig.play(an.noise(2.0)), None, "0 dB after out-of-range values", limit=-90)


@test
def room_change_no_click_no_gap(rig):
    # B is A a quarter period later in phase, and 200 ms later in time: a jump
    # between them clicks, and an emptied history leaves 200 ms of silence.
    a = an.deltas((10, 0.6), None, None, (10, 0.6))
    b = an.deltas((10 + 60 + 240 * 40, 0.6), None, None, (10 + 60 + 240 * 40, 0.6))
    pa, pb = preset(rig, "room-a", a), preset(rig, "room-b", b)
    app = rig.app("--room", pa)
    rig.wait_target("test_out")
    events = [(t, lambda p=p: app.cmd("room " + p)) for t, p in ((2.0, pb), (3.7, pa), (5.4, pb))]
    rec = rig.play(an.sine(8.0, 200), events=events)
    check("room-b" in str(app.status()["room"]), "status does not name the new room")
    on = rec["on"]
    out, ref = rec["test_out"], rec["ref"]
    for irs, start, name in ((a, 1.0, "A"), (b, 2.8, "B"), (a, 4.5, "A again"), (b, 6.3, "B again")):
        s = slice(on + int(start * S), on + int((start + 0.7) * S))
        db = an.err_db(out[s], an.rendered(ref, irs)[s])
        check(db < -40, f"room {name} is not what is heard ({db:.1f} dB)")
    span = at_rest(rec, 12000)
    steady = 0.3 * H * 2 * np.sin(np.pi * 200 / S)
    no_click(out[span], steady, "changing room", span.start)
    low, at = an.quietest(out[span], 240)
    normal = 0.3 * H / np.sqrt(2)
    check(
        low > 0.5 * normal,
        f"gap: level falls to {low / normal:.0%} at {(span.start + at) / S:.3f} s in the recording",
    )


@test
def rapid_room_changes(rig):
    a, b = an.room(seed=11), an.room(seed=12, n=40000)
    pa, pb = preset(rig, "small room", a), preset(rig, "big room", b)
    app = rig.app("--room", pa)
    rig.wait_target("test_out")

    def burst():
        lines = ["room " + p for p in (pb, pa, pb, pa, pa, pb)]
        for line in lines:
            app.send(line)
        for line in lines:
            value = app.reply()
            check(value.get("ok") is True, f"{line!r} answered {value}")

    rec = rig.play(an.noise(6.0), events=[(1.5, burst)])
    s = slice(rec["on"] + 4 * S, rec["off"])
    want = an.rendered(rec["ref"], b)[s]
    exact_lag(an.best_lag(rec["test_out"][s], want), "after the room changes")
    gain, db = an.fit(rec["test_out"][s], want)
    check(abs(gain) < LEVEL_DB, f"the last room is {gain:+.2f} dB from the level it must have")
    check(db < -60, f"the last room asked for is not the one heard ({db:.1f} dB)")
    check("big room" in str(app.status()["room"]), "status does not name the last room")


@test
def bad_presets_refused(rig):
    irs = an.room()
    good = preset(rig, "good", irs)
    other = an.room(seed=99)
    bad = {
        "missing file": rig.path("nope.wav"),
        "not a WAV": rig.path("junk.wav"),
        "empty file": rig.path("empty.wav"),
        "2 channels": preset(rig, "stereo", other[:2]),
        "16-bit": preset(rig, "int16", other, dtype=np.int16),
        "truncated": rig.path("cut.wav"),
        "a folder": rig.dir,
        "zero length": preset(rig, "none", np.zeros((4, 0))),
        "all zeros": preset(rig, "zeros", np.zeros((4, 500))),
        "NaN": preset(rig, "nan", an.deltas((0, 0.5), None, None, (9, np.nan))),
        "infinite": preset(rig, "inf", an.deltas((0, 0.5), None, None, (9, -np.inf))),
        "huge": preset(rig, "huge", an.deltas((0, 3e38), None, None, (0, 3e38))),
        "gain of 20": preset(rig, "g20", an.deltas((0, 20.0), None, None, (0, 20.0))),
        "79 dB of bass": preset(rig, "bass", np.ones((4, 9000))),
        "next to silent": preset(rig, "faint", an.deltas((0, 1e-16), None, None, (0, 1e-16))),
    }
    with open(bad["not a WAV"], "wb") as f:
        f.write(np.random.default_rng(0).bytes(4096))
    open(bad["empty file"], "wb").close()
    with open(good, "rb") as src, open(bad["truncated"], "wb") as dst:
        dst.write(src.read(30))
    app = rig.app("--room", good)
    rig.wait_target("test_out")

    def try_all():
        for what, path in bad.items():
            value = app.cmd("room " + path, ok=None)
            check(value.get("ok") is False, f"{what} accepted: {value}")
            check(isinstance(value.get("error"), str) and len(value["error"]) > 5, f"{what}: no clear message: {value}")

    rec = rig.play(an.noise(5.0), events=[(1.5, try_all)])
    same_as(rec, irs, "sound while bad presets were refused")
    peak, normal = np.abs(rec["test_out"]).max(), expected_peak(rec, irs)
    check(peak <= 1.01 * normal, f"burst while bad presets were refused: peak {peak:.3f}, normally {normal:.3f}")
    check("good" in str(app.status()["room"]), "status lost the good room")


# -- outputs -------------------------------------------------------------------


@test
def output_option(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs), "--output", "test_out2")
    rig.wait_target("test_out2")

    def verify(what):
        rec = rig.play(an.noise(2.0), taps=("test_out", "test_out2"))
        same_as(rec, irs, what, tap="test_out2")
        silent(rec["test_out"], what + ", the default output")

    verify("--output test_out2")
    check(app.status()["output"] == "test_out2", f"status output {app.status()['output']!r}")
    rig.set_default("test_out")
    time.sleep(0.8)
    verify("after the default was set elsewhere")


@test
def follows_default_never_itself(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    rig.set_default("test_out2")
    rig.wait_target("test_out2")
    rec = rig.play(an.noise(2.0), taps=("test_out", "test_out2"))
    same_as(rec, irs, "after the default moved", tap="test_out2")
    silent(rec["test_out"], "old default")

    rig.set_default(SINK)
    rig.wait_until(lambda: rig.default_sink() == SINK, 5, "Open Headstage to become the default")
    time.sleep(1.5)
    rig.wait_target("test_out2")  # the last real output, not merely the best one
    check(app.status()["output"] == "test_out2", f"status output {app.status()['output']!r}")
    # An ordinary player with no target now lands in Open Headstage.
    rec = rig.play(an.noise(3.0), taps=("test_out", "test_out2"), target=None)
    check(not any(frm == SINK for frm, _ in rig.links()), "its sink's monitor got linked somewhere")
    same_as(rec, irs, "with Open Headstage as default", tap="test_out2")
    silent(rec["test_out"], "with Open Headstage as default, the other output")

    rig.set_default("test_out")
    rig.wait_target("test_out")
    rec = rig.play(an.noise(2.0))
    same_as(rec, irs, "back on the first output")


@test
def output_disappears_and_returns(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    rig.destroy("test_out")
    time.sleep(1.0)
    check(app.proc.poll() is None, f"died with its output: {app.stderr()}")
    rig.wait_target("test_out2")
    same_as(rig.play(an.noise(2.0), taps=("test_out2",)), irs, "on the remaining output", tap="test_out2")
    rig.create_sink("test_out")
    rig.wait_target("test_out")
    same_as(rig.play(an.noise(2.0)), irs, "after the output came back")
    app.cmd("status")


@test
def chosen_output_disappears_and_returns(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs), "--output", "test_out")
    rig.wait_target("test_out")
    rig.destroy("test_out")
    time.sleep(1.5)
    check(app.proc.poll() is None, f"died with its output: {app.stderr()}")
    app.cmd("status")
    check(SINK in rig.nodes() and OUT in rig.nodes(), "its nodes vanished with the output")
    rig.create_sink("test_out")
    rig.wait_target("test_out")
    same_as(rig.play(an.noise(2.0)), irs, "after the chosen output came back")


# -- lifetime ------------------------------------------------------------------


def clean_exit(rig, how):
    rig.set_default("test_out2")
    rig.wait_until(lambda: rig.default_sink() == "test_out2", 5, "default test_out2")
    long = rig.path("bystander.wav")
    an.write_preset(long, an.noise(40.0).T)
    rig.spawn(["pw-play", "-P", '{ node.name = "bystander" }', "--target", "test_out", long], "bystander.log")
    rig.wait_until(lambda: ("bystander", "test_out") in rig.links(), 5, "bystander stream")
    time.sleep(0.3)

    def snapshot():
        return (
            rig.metadata("default"),
            rig.metadata("settings"),
            {(a, b) for a, b in rig.links() if a == "bystander"},
            sorted(map(str, rig.nodes())),
        )

    before = snapshot()
    app = rig.app("--room", preset(rig, "asym", an.room()))
    rig.wait_target("test_out2")
    time.sleep(0.7)
    during = snapshot()
    check(rig.default_sink() == "test_out2", f"default became {rig.default_sink()} while running")
    check(during[1] == before[1], f"settings changed while running: {during[1]} vs {before[1]}")
    check(during[2] == before[2], f"another program's stream was moved: {during[2]}")
    if how == "quit":
        app.send("quit")
        check(app.reply().get("ok") is True, "quit not acknowledged")
    else:
        app.proc.send_signal(how)
    try:
        code = app.proc.wait(5)
    except Exception:
        raise Failure("still running 5 s later")
    if how == "quit":
        check(code == 0, f"exit code {code}")
    rig.wait_until(lambda: not OURS & set(rig.nodes()), 3, "its nodes to disappear")
    time.sleep(0.5)
    after = snapshot()
    for name, x, y in zip(("default metadata", "settings", "other streams", "node list"), before, after):
        check(x == y, f"{name} differs after exit: before {x}, after {y}")


@test
def exit_on_quit(rig):
    clean_exit(rig, "quit")


@test
def exit_on_sigint(rig):
    clean_exit(rig, signal.SIGINT)


@test
def exit_on_sigterm(rig):
    clean_exit(rig, signal.SIGTERM)


@test
def sixty_seconds_long_room(rig):
    irs = an.room(n=96000, seed=21)
    app = rig.app("--room", preset(rig, "long", irs))
    rig.wait_target("test_out")
    rec = rig.play(an.noise(60.0))
    want = an.rendered(rec["ref"], irs)
    lag = an.best_lag(rec["test_out"], want)
    exact_lag(lag, "a long room")
    gain, _ = an.fit(rec["test_out"], want)
    check(abs(gain) < LEVEL_DB, f"{gain:+.2f} dB from the level it must have")
    want = want * 10 ** (gain / 20)
    worst = []
    for a in range(rec["on"], rec["off"] - S, S):
        db = an.err_db(rec["test_out"][a : a + S], want[a : a + S])
        if db >= -90:
            worst.append(f"second {(a - rec['on']) // S}: {db:.1f} dB")
    check(not worst, f"lost or wrong samples (lag {lag}): " + "; ".join(worst[:5]))
    st = app.status()
    check(st["late_blocks"] == 0, f"late_blocks={st['late_blocks']}")


# -- what a desktop does to it -------------------------------------------------


def middle_db(rec, tap, a, b):
    return an.level_db(rec[tap][rec["on"] + int(a * S) : rec["on"] + int(b * S)])


@test(memory=True)
def volume_survives_a_restart(rig):
    app = rig.app()
    rig.wait_target("test_out")
    rig.set_default(SINK)
    rig.wait_until(lambda: rig.default_sink() == SINK, 5, "Open Headstage to become the default")
    rig.run("wpctl", "set-volume", str(rig.nodes()[SINK]["id"]), "20%")
    rig.wait_until(lambda: max(rig.volume(SINK)) < 0.01, 3, "the volume to be 20%")
    time.sleep(2.0)  # the session manager saves with a delay
    app.leave()
    time.sleep(0.5)
    rig.app()
    rig.wait_target("test_out")
    rig.wait_until(lambda: rig.default_sink() == SINK, 5, "Open Headstage to be the default again")
    rec = rig.play(an.noise(2.0), target=None)
    loss = middle_db(rec, "ref", 0.5, 1.5) - middle_db(rec, "test_out", 0.5, 1.5)
    check(abs(loss - 48.9) < 1.0, f"20% before the restart plays at {-loss:.1f} dB after it, not -48.9 dB (20% and the -7 dB headroom)")


@test(memory=True)
def killed_as_the_default(rig):
    irs = an.room()
    path = preset(rig, "asym", irs)
    before = rig.metadata("settings"), sorted(map(str, rig.nodes()))
    app = rig.app("--room", path)
    rig.wait_target("test_out")
    rig.set_default(SINK)
    rig.wait_until(lambda: rig.default_sink() == SINK, 5, "Open Headstage to become the default")
    rec = rig.play(an.noise(5.0), target=None, events=[(1.5, app.proc.kill)])
    # The player goes on, now straight to the real output.
    change = middle_db(rec, "test_out", 3.0, 4.5) - middle_db(rec, "ref", 3.0, 4.5)
    check(abs(change) < 0.1, f"the player is not on the real output: {change:.1f} dB")
    check(rig.default_sink() == "test_out", f"default is {rig.default_sink()}")
    time.sleep(0.5)
    after = rig.metadata("settings"), sorted(map(str, rig.nodes()))
    check(before == after, f"left behind: before {before}, after {after}")
    left = [k for k in rig.metadata("default") if k[1] == "target.object"]
    check(not left, f"left target entries behind: {left}")
    rig.app("--room", path)
    rig.wait_target("test_out")
    check(same_as(rig.play(an.noise(2.0)), irs, "after a new start") == 0, "late after a new start")


@test
def suspend_and_resume(rig):
    irs = an.room()
    rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")

    def suspend(name):
        rig.run("pw-cli", "send-command", str(rig.nodes()[name]["id"]), "Suspend", "{}")

    names = (SINK, OUT, "test_out")
    same_as(rig.play(an.noise(2.0)), irs, "before")
    for name in names:
        suspend(name)
    time.sleep(1.0)
    check(same_as(rig.play(an.noise(2.0)), irs, "after a suspend") == 0, "late after a suspend")
    rec = rig.play(an.noise(5.0), events=[(1 + i, lambda n=n: suspend(n)) for i, n in enumerate(names)])
    peak, normal = np.abs(rec["test_out"]).max(), np.abs(an.rendered(rec["ref"], irs)).max()
    check(peak <= 1.2 * normal, f"burst at a suspend while playing: peak {peak:.3f}, normally {normal:.3f}")
    check(same_as(rig.play(an.noise(2.0)), irs, "after suspends while playing") == 0, "late after suspends")


def sound_take(rig, stim, tries=8):
    """A recording, up to the first sample that `ref` lost; at least 0.5 s.

    At 1.3 ms per cycle the test's own player and recorder can lose a cycle.
    `ref` shows it, as it never passes through the program under test."""
    for _ in range(tries):
        rec = rig.play(stim)
        ref = rec["ref"][rec["on"] : rec["on"] + len(stim)]
        lost = np.flatnonzero(np.abs(ref - stim[: len(ref)]).max(axis=1) > 1e-6)
        good = lost[0] if len(lost) else len(ref)
        if good >= S // 2:
            return {tap: rec[tap][: rec["on"] + good] for tap in ("ref", "test_out")}
    raise Failure(f"harness: no usable recording in {tries} tries; is the machine busy?")


@test(quantum=(64, 8192))
def quantum_changes(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    sizes = (64, 333, 2048, 8192)
    for size in sizes:
        rig.force("quantum", size)
        time.sleep(0.5)
        lag = same_as(sound_take(rig, an.noise(2.0)), irs, f"quantum {size}")
        check(lag == 0, f"{lag} samples late at quantum {size}")
        check(app.status()["quantum"] == size, f"status quantum {app.status()['quantum']}, not {size}")
    changes = [(1 + i, lambda q=q: rig.force("quantum", q)) for i, q in enumerate((64, 8192, 256, 2048, 1024))]
    # Player and recorder lose pieces at each change, on the reference path too.
    rec = rig.play(an.noise(7.0), events=changes, heard=0.5)
    peak, normal = np.abs(rec["test_out"]).max(), np.abs(an.rendered(rec["ref"], irs)).max()
    check(peak <= 1.2 * normal, f"burst at a quantum change: peak {peak:.3f}, normally {normal:.3f}")
    check(same_as(sound_take(rig, an.noise(2.0)), irs, "after live changes") == 0, "late after live changes")


@test
def feedback_loop_is_muted(rig):
    app = rig.app("--room", preset(rig, "asym", an.room()))
    rig.wait_target("test_out")

    def loop():
        for src, dst in zip(rig.ports("test_out", "output", monitor=True), rig.ports(SINK, "input")):
            rig.link(src, dst)

    rec = rig.play(an.noise(4.0, rms=0.01), events=[(1.0, loop)])
    level = middle_db(rec, "test_out", 2.0, 3.5)
    check(level < -100, f"not muted: {level:.1f} dBFS")
    check(np.abs(rec["test_out"]).max() < 0.5, f"howled up to {np.abs(rec['test_out']).max():.2f} before the mute")
    check(app.status()["feedback"] is True, "status does not report the loop")


@test
def two_starts_at_once(rig):
    # Both wait for a line, so that they really start within the same moment.
    with open(rig.path("held"), "w") as f:
        f.write(f'#!/bin/sh\nread go\nexec "{rig.binary}" "$@"\n')
    os.chmod(rig.path("held"), 0o700)
    rig.binary = rig.path("held")
    for _ in range(8):
        apps = [rig.app(ready=False) for _ in range(2)]
        for app in apps:
            app.send("go")
        first = [app.reply(timeout=15) for app in apps]
        ready = [app for app, line in zip(apps, first) if line.get("event") == "ready"]
        check(len(ready) == 1, f"{len(ready)} of two copies run: {first}")
        other = next(app for app in apps if app is not ready[0])
        check(other.proc.wait(5) != 0, "the second copy left without an error code")
        check("already running" in str(first), f"no clear message: {first}")
        time.sleep(0.5)
        check(ready[0].cmd("status")["output"] == "test_out", "the first copy lost its output")
        sinks = [o for o in rig.dump() if (o.get("info") or {}).get("props", {}).get("node.name") == SINK]
        check(len(sinks) == 1, f"{len(sinks)} sinks")
        ready[0].leave()


@test(data_loops=4)
def one_audio_thread(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    check(same_as(rig.play(an.noise(2.0)), irs, "with four data loops") == 0, "late with four data loops")
    busy = []
    tasks = f"/proc/{app.proc.pid}/task"
    for task in os.listdir(tasks):
        with open(f"{tasks}/{task}/comm") as f:
            name = f.read().strip()
        with open(f"{tasks}/{task}/schedstat") as f:
            runs = int(f.read().split()[2])
        if name.startswith("data-loop") and runs > 50:
            busy.append(name)
    check(len(busy) == 1, f"audio runs on {busy}")


@test
def missed_cycles_are_counted(rig):
    app = rig.app()
    rig.wait_target("test_out")
    rig.play(an.noise(2.0))
    before = app.status()["missed_blocks"]

    def freeze():
        app.proc.send_signal(signal.SIGSTOP)
        time.sleep(0.3)
        app.proc.send_signal(signal.SIGCONT)

    rig.play(an.noise(3.0), events=[(1.0, freeze)])
    after = app.status()["missed_blocks"]
    check(after > before, f"0.3 s without the program went unnoticed: {app.status()}")


@test
def long_room_at_a_higher_rate(rig):
    # 6 s: more than the engine holds at 96 kHz. The end may go, not the room.
    irs = np.zeros((4, 6 * S))
    irs[0, 480] = irs[3, 480] = 0.5
    irs[1, 9600] = irs[2, 9600] = 0.4
    irs[:, -1] = 0.01
    app = rig.app("--room", preset(rig, "long", irs))
    rig.wait_target("test_out")
    rig.force("rate", 96000)
    time.sleep(3.0)
    stim = an.noise(3.0, rate=96000)
    stim[:, 1] = 0
    rec = rig.play(stim, rate=96000)
    check(app.status()["rate"] == 96000, f"graph did not change rate: {app.status()}")
    left, right = (an.level_db(rec["test_out"][rec["on"] + 96000 : rec["off"], ear]) for ear in (0, 1))
    check(abs(left - right - 20 * np.log10(0.5 / 0.4)) < 0.5, f"the room is gone: left ear {left:.1f}, right {right:.1f} dB")


def press_close(display, title):
    """Asks a window to close, as a click on its close button does."""
    x = ctypes.CDLL("libX11.so.6")
    ulong, ptr = ctypes.c_ulong, ctypes.c_void_p

    class Message(ctypes.Structure):
        _fields_ = [
            ("type", ctypes.c_int), ("serial", ulong), ("send_event", ctypes.c_int), ("display", ptr),
            ("window", ulong), ("message_type", ulong), ("format", ctypes.c_int), ("data", ctypes.c_long * 5),
            ("pad", ctypes.c_long * 24),
        ]  # fmt: skip

    x.XOpenDisplay.restype = ptr
    x.XDefaultRootWindow.restype = x.XInternAtom.restype = ulong
    x.XDefaultRootWindow.argtypes = x.XCloseDisplay.argtypes = x.XFree.argtypes = [ptr]
    x.XInternAtom.argtypes = [ptr, ctypes.c_char_p, ctypes.c_int]
    x.XQueryTree.argtypes = [ptr, ulong, ptr, ptr, ptr, ptr]
    x.XFetchName.argtypes = [ptr, ulong, ptr]
    x.XSendEvent.argtypes = [ptr, ulong, ctypes.c_int, ctypes.c_long, ptr]
    d = x.XOpenDisplay(display.encode())
    check(d, "cannot open the test display")
    root, parent, kids, count = ulong(), ulong(), ctypes.POINTER(ulong)(), ctypes.c_uint()
    x.XQueryTree(d, x.XDefaultRootWindow(d), *map(ctypes.byref, (root, parent, kids, count)))
    found = False
    for window in kids[: count.value]:
        name = ctypes.c_char_p()
        x.XFetchName(d, window, ctypes.byref(name))
        if name.value == title.encode():
            found = True
            message = Message(type=33, window=window, format=32)  # ClientMessage
            message.message_type = x.XInternAtom(d, b"WM_PROTOCOLS", 0)
            message.data[0] = x.XInternAtom(d, b"WM_DELETE_WINDOW", 0)
            x.XSendEvent(d, window, 0, 0, ctypes.byref(message))
    x.XCloseDisplay(d)
    check(found, f"no window named {title!r}")


@test
def window_close(rig):
    check(shutil.which("Xvfb"), "this test needs Xvfb")
    read, write = os.pipe()
    argv = ["Xvfb", "-displayfd", str(write), "-screen", "0", "800x800x24", "-nolisten", "tcp"]
    rig.spawn(argv, "xvfb.log", pass_fds=(write,))
    os.close(write)
    with os.fdopen(read) as f:
        display = ":" + f.readline().strip()
    check(display != ":", "Xvfb did not start")
    irs = an.room()
    env = dict(rig.env, DISPLAY=display, LIBGL_ALWAYS_SOFTWARE="1")
    rig.guard()
    app = rig.spawn([rig.binary, "--room", preset(rig, "asym", irs)], "window.log", env=env)
    rig.wait_target("test_out", timeout=15)
    same_as(rig.play(an.noise(2.0)), irs, "with a window")
    press_close(display, "Open Headstage")
    try:
        code = app.wait(5)
    except Exception:
        raise Failure("still running 5 s after its window was closed")
    check(code == 0, f"exit code {code}")
    rig.wait_until(lambda: not OURS & set(rig.nodes()), 3, "its nodes to disappear")


# -- when the room plays -------------------------------------------------------


def state(app):
    st = app.status()
    return st.get("room_on"), st.get("reason")


def expect_state(app, room_on, reason, what):
    got = state(app)
    check(got == (room_on, reason), f"{what}: room_on {got[0]!r}, reason {got[1]!r}; not {room_on}, {reason!r}")


def wait_state(app, room_on, reason, what, timeout=6.0):
    end = time.monotonic() + timeout
    while state(app) != (room_on, reason) and time.monotonic() < end:
        time.sleep(0.2)
    expect_state(app, room_on, reason, what)


def holds(app, room_on, reason, what, seconds=4.5):
    """Still so after the program has looked twice more."""
    time.sleep(seconds)
    expect_state(app, room_on, reason, what)


def hear(rig, irs, what, tap="test_out", others=()):
    """`tap` plays the room `irs`, or with None the original."""
    time.sleep(0.3)
    rec = rig.play(an.noise(1.5), taps=(tap, *others))
    same_as(rec, irs, what, tap=tap)
    for other in others:
        silent(rec[other], f"{what}, {other}")


@test
def rule_steam(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    # Names that are not Steam, and a process that ended before it was read.
    for pid, name in enumerate(("Steam", "steam.sh", "steamwebhelper", "steamcmd", "notsteam"), 100):
        rig.start_process(pid, name)
    os.mkdir(os.path.join(rig.env["HEADSTAGE_PROC"], "200"))
    app.cmd("off-for-steam on")
    holds(app, True, "on", "no process is named exactly steam")
    rig.start_process(4242, "steam")
    wait_state(app, False, "steam", "Steam opened")
    hear(rig, None, "with Steam open")
    rig.start_process(4243, "steam")
    rig.end_process(4242)
    holds(app, False, "steam", "one of two Steam processes ended")
    rig.end_process(4243)
    wait_state(app, True, "on", "Steam closed")
    hear(rig, irs, "after Steam closed")
    rig.start_process(4244, "steam")
    wait_state(app, False, "steam", "Steam opened again")
    app.cmd("off-for-steam off")
    wait_state(app, True, "on", "the rule switched off while Steam is open")
    hear(rig, irs, "rule off, Steam open")
    app.cmd("off-for-steam on")
    wait_state(app, False, "steam", "the rule switched on while Steam is open")


@test
def rule_headphones(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")
    app.cmd("only-with test_out2")
    wait_state(app, False, "headphones", "the sound goes to another output")
    rig.wait_target("test_out")  # the rule does not move the sound
    hear(rig, None, "not on the headphones", others=("test_out2",))

    rig.set_default("test_out2")
    rig.wait_target("test_out2")
    wait_state(app, True, "on", "the sound goes to the headphones")
    hear(rig, irs, "on the headphones", tap="test_out2", others=("test_out",))

    rec = rig.play(an.noise(6.0), events=[(1.5, lambda: rig.destroy("test_out2"))])
    want = an.rendered(rec["ref"])
    peak, normal = np.abs(rec["test_out"]).max(), np.abs(want).max()
    check(peak <= 1.3 * normal, f"burst on the other output at unplug: peak {peak:.3f}, original {normal:.3f}")
    s = slice(rec["on"] + 4 * S, rec["off"])
    db = an.err_db(rec["test_out"][s], want[s])
    check(db < -60, f"unplugged, the other output does not get the original: {db:.1f} dB")
    wait_state(app, False, "headphones", "headphones unplugged")

    rig.create_sink("test_out2")
    rig.wait_target("test_out2")
    wait_state(app, True, "on", "headphones plugged in again, no restart")
    hear(rig, irs, "plugged in again", tap="test_out2")

    app.cmd("only-with off")
    rig.set_default("test_out")
    rig.wait_target("test_out")
    holds(app, True, "on", "no rule, another output", seconds=1.0)
    hear(rig, irs, "rule off")
    app.cmd("only-with no-such-output")
    wait_state(app, False, "headphones", "headphones that are not there")
    hear(rig, None, "headphones that are not there")

    rig.start_process(7, "steam")
    app.cmd("off-for-steam on")
    time.sleep(3.0)
    on, reason = state(app)
    check(on is False and reason in ("headphones", "steam"), f"both rules: room_on {on}, reason {reason!r}")
    rig.end_process(7)
    wait_state(app, False, "headphones", "Steam closed, headphones still away")


@test
def rule_picked_headphones(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs), "--output", "test_out2")
    rig.wait_target("test_out2")
    app.cmd("only-with test_out2")
    wait_state(app, True, "on", "picked output is the headphones, default is not")
    hear(rig, irs, "picked headphones", tap="test_out2", others=("test_out",))
    rig.destroy("test_out2")
    rig.wait_target("test_out")
    wait_state(app, False, "headphones", "picked headphones unplugged")
    hear(rig, None, "picked headphones unplugged")
    rig.create_sink("test_out2")
    rig.wait_target("test_out2")
    wait_state(app, True, "on", "picked headphones plugged in again")
    hear(rig, irs, "picked headphones again", tap="test_out2", others=("test_out",))


@test
def switch_by_hand_wins_until_the_next_change(rig):
    irs = an.room()
    app = rig.app("--room", preset(rig, "asym", irs))
    rig.wait_target("test_out")

    # No rule: as before. Nothing that happens brings the room back.
    app.cmd("bypass on")
    wait_state(app, False, "manual", "switched off by hand")
    rig.start_process(1, "steam")
    rig.set_default("test_out2")
    rig.wait_target("test_out2")
    holds(app, False, "manual", "no rule set, Steam opened and the output changed")
    rig.set_default("test_out")
    rig.wait_target("test_out")
    rig.end_process(1)
    app.cmd("bypass off")
    wait_state(app, True, "on", "switched on by hand")

    app.cmd("off-for-steam on")
    holds(app, True, "on", "Steam rule, no Steam", seconds=2.5)
    app.cmd("bypass on")
    app.cmd("volume -3")
    holds(app, False, "manual", "off by hand, nothing changed")
    app.cmd("volume 0")
    hear(rig, None, "off by hand")
    rig.start_process(2, "steam")
    wait_state(app, False, "steam", "Steam opened after the switch by hand")
    app.cmd("bypass off")
    rig.start_process(3, "steam")
    holds(app, True, "on", "on by hand while Steam is open")
    hear(rig, irs, "on by hand while Steam is open")
    rig.end_process(2)
    rig.end_process(3)
    wait_state(app, True, "on", "Steam closed")
    time.sleep(2.5)
    rig.start_process(4, "steam")
    wait_state(app, False, "steam", "the next time Steam opens the rule acts again")
    app.cmd("off-for-steam off")

    app.cmd("only-with test_out2")
    wait_state(app, False, "headphones", "headphones not in use")
    app.cmd("bypass off")
    holds(app, True, "on", "on by hand without the headphones", seconds=2.5)
    hear(rig, irs, "on by hand without the headphones")
    rig.set_default("test_out2")
    rig.wait_target("test_out2")
    wait_state(app, True, "on", "headphones in")
    app.cmd("bypass on")
    holds(app, False, "manual", "off by hand on the headphones; the Steam rule is off", seconds=2.5)
    rig.end_process(4)
    holds(app, False, "manual", "Steam closed, but its rule is off")
    rig.set_default("test_out")
    rig.wait_target("test_out")
    wait_state(app, False, "headphones", "headphones out")
    rig.set_default("test_out2")
    rig.wait_target("test_out2")
    wait_state(app, True, "on", "headphones back in: the rule acts again")


@test
def a_rule_acts_without_click_or_jump(rig):
    # Half a period at 200 Hz: room and original are in opposite phase.
    app = rig.app("--room", preset(rig, "opposite", an.deltas((120, 1.0), None, None, (120, 1.0))))
    rig.wait_target("test_out")
    app.cmd("off-for-steam on")
    events = [
        (1.0, lambda: rig.start_process(9, "steam")),
        (3.8, lambda: rig.end_process(9)),
        (6.8, lambda: app.cmd("only-with no-such-output")),
        (8.0, lambda: app.cmd("only-with off")),
    ]
    rec = rig.play(an.sine(10.0, 200), events=events)
    ref = an.shift(rec["ref"], D) * H
    out = rec["test_out"]
    for start, dry, what in ((0.4, False, "before"), (3.3, True, "Steam open"), (6.1, False, "Steam closed"),
                             (7.3, True, "headphones away"), (8.7, False, "rule off")):
        s = slice(rec["on"] + int(start * S), rec["on"] + int((start + 0.4) * S))
        gain, db = an.fit(out[s], ref[s])
        check(abs(gain) < 0.3, f"{what}: level jumps, {gain:+.2f} dB against the rest")
        same = np.sum(out[s] * ref[s]) > 0
        check(same == dry, f"{what}: the {'original' if same else 'room'} is heard")
    span = at_rest(rec, 12000)
    no_click(out[span], 0.3 * H * 2 * np.sin(np.pi * 200 / S), "a rule acting", span.start)
    check(np.abs(out).max() <= 1.05 * 0.3 * H, f"a rule raises the peak to {np.abs(out).max():.3f}")

    # The same on noise through a room that colours the sound.
    app.cmd("off-for-steam off")
    app.cmd("room " + preset(rig, "control", an.control_room()))
    time.sleep(0.5)
    events = [(1.5, lambda: app.cmd("only-with no-such-output")), (3.0, lambda: app.cmd("only-with off"))]
    rec = rig.play(an.pink(4.5), events=events)
    worst = 0.0
    for a in range(rec["on"] + S // 4, rec["off"] - S // 2, S // 10):
        s = slice(a, a + 2 * S // 5)
        jump = an.loudness_db(rec["test_out"][s]) - an.loudness_db(rec["ref"][s]) + 7
        worst = max(worst, jump, key=abs)
    check(abs(worst) < 1.5, f"level jumps by {worst:+.1f} dB around a rule acting")
    check(np.abs(rec["test_out"]).max() < 2 * H * np.abs(rec["ref"]).max(), "burst when a rule acted")


# -- the window ----------------------------------------------------------------


def saved_settings(rig):
    path = os.path.join(rig.env["XDG_CONFIG_HOME"], "open-headstage", "live.json")
    try:
        with open(path) as f:
            return json.load(f)
    except FileNotFoundError:
        return {}


def open_window(rig, screen, *args):
    rig.guard()
    app = rig.spawn([rig.binary, *args], "window.log", env=window.env(rig, screen))
    rig.wait_target("test_out", timeout=15)
    window.wait_open(rig, screen)
    return app


def close_window(rig, screen, app):
    press_close(screen, window.TITLE)
    try:
        app.wait(5)
    except Exception:
        raise Failure("still running 5 s after its window was closed")
    rig.wait_until(lambda: not OURS & set(rig.nodes()), 3, "its nodes to disappear")


@test
def window_switch_by_hand_is_remembered(rig):
    irs = an.room()
    path = preset(rig, "asym", irs)
    screen = window.display(rig)
    app = open_window(rig, screen, "--room", path)
    window.press(rig, screen, "Bypass")
    window.wait_for(rig, screen, "Off: you turned it off")
    time.sleep(1.5)
    check(saved_settings(rig).get("bypass") is True, f"bypass by hand not saved: {saved_settings(rig)}")
    close_window(rig, screen, app)
    open_window(rig, screen, "--room", path)
    window.wait_for(rig, screen, "Off: you turned it off")
    hear(rig, None, "after a restart, bypass chosen by hand")
    window.press(rig, screen, "Room")
    hear(rig, irs, "Room chosen again")


@test
def window_keeps_steam_rule_not_its_bypass(rig):
    irs = an.room()
    path = preset(rig, "asym", irs)
    screen = window.display(rig)
    app = open_window(rig, screen, "--room", path)
    rig.start_process(4242, "steam")
    window.switch_on(
        rig, screen, "Off while Steam is open", lambda: time.sleep(2.5) or window.shows(rig, screen, "Off: Steam is open")
    )
    hear(rig, None, "Steam open, rule set in the window")
    # Any change of the user's own makes it save while the rule holds the room off.
    window.press(rig, screen, "Plan")
    time.sleep(1.5)
    saved = saved_settings(rig)
    check(saved, "nothing was saved")
    check(saved.get("bypass") is False, f"the rule's bypass was saved as the user's choice: {saved}")
    close_window(rig, screen, app)

    open_window(rig, screen, "--room", path)
    window.wait_for(rig, screen, "Off: Steam is open")
    hear(rig, None, "rule remembered after a restart")
    rig.end_process(4242)
    time.sleep(3.0)
    hear(rig, irs, "Steam closed after a restart")


@test
def window_keeps_headphones_rule(rig):
    irs = an.room()
    path = preset(rig, "asym", irs)
    screen = window.display(rig)
    app = open_window(rig, screen, "--room", path)
    window.pick_headphones(
        rig, screen, "test_out", lambda: time.sleep(1.5) or "test_out" in json.dumps(
            {k: v for k, v in saved_settings(rig).items() if k != "output"}
        )
    )
    hear(rig, irs, "the headphones in use")
    rig.destroy("test_out")
    rig.wait_target("test_out2")
    window.wait_for(rig, screen, "Off: headphones not plugged in")
    hear(rig, None, "headphones unplugged", tap="test_out2")
    check(saved_settings(rig).get("bypass", False) is False, f"the rule's bypass was saved: {saved_settings(rig)}")
    close_window(rig, screen, app)

    rig.guard()
    rig.spawn([rig.binary, "--room", path], "window.log", env=window.env(rig, screen))
    rig.wait_target("test_out2", timeout=15)
    hear(rig, None, "started without the headphones", tap="test_out2")
    rig.create_sink("test_out")
    rig.wait_target("test_out")
    time.sleep(1.0)
    hear(rig, irs, "headphones plugged in after the start")


# -- in the background ---------------------------------------------------------


def sockets(folder):
    found = {}
    for where, _, files in os.walk(folder):
        for name in files:
            mode = os.lstat(os.path.join(where, name)).st_mode
            if stat.S_ISSOCK(mode):
                found[os.path.join(where, name)] = stat.S_IMODE(mode)
    return found


def not_audio_seconds(pid):
    """Processor time of every thread but the audio one."""
    total = 0
    for task in os.listdir(f"/proc/{pid}/task"):
        with open(f"/proc/{pid}/task/{task}/stat") as f:
            text = f.read()
        if "(data-loop" not in text:
            fields = text.rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])
    return total / os.sysconf("SC_CLK_TCK")


@test
def background_needs_no_display(rig):
    irs = an.room()
    argv = [rig.binary, "--background", "--room", preset(rig, "asym", irs)]
    before = sockets(rig.env["XDG_RUNTIME_DIR"])
    for turn in ("first start", "start after it was killed"):
        rig.guard()
        app = rig.spawn(argv, "background.log")
        rig.wait_target("test_out", timeout=15)
        hear(rig, irs, f"{turn}, no display")
        check(app.poll() is None, f"{turn}: it left")
        made = {k: v for k, v in sockets(rig.env["XDG_RUNTIME_DIR"]).items() if k not in before}
        check(made, f"{turn}: no private socket in XDG_RUNTIME_DIR")
        check(set(made.values()) == {0o600}, f"{turn}: socket modes {[oct(m) for m in made.values()]}, not 0600")
        app.kill()
        app.wait()
        rig.wait_until(lambda: not OURS & set(rig.nodes()), 3, "its nodes to disappear")


@test
def background_window_opens_closes_and_quits(rig):
    irs = an.room()
    screen = window.display(rig)
    env = window.env(rig, screen)
    rig.guard()
    app = rig.spawn([rig.binary, "--background", "--room", preset(rig, "asym", irs)], "background.log", env=env)
    rig.wait_target("test_out", timeout=15)
    time.sleep(3.0)
    check(not window.windows(rig, screen), "--background opened a window")

    def start_again():
        second = rig.spawn([rig.binary], "second.log", env=env)
        try:
            code = second.wait(10)
        except Exception:
            raise Failure("the second start did not exit")
        check(code == 0, f"the second start exited with {code}")
        window.wait_open(rig, screen)
        check(app.poll() is None, "the second start stopped the first")
        sinks = [o for o in rig.dump() if (o.get("info") or {}).get("props", {}).get("node.name") == SINK]
        check(len(sinks) == 1, f"{len(sinks)} sinks")

    start_again()
    press_close(screen, window.TITLE)
    rig.wait_until(lambda: not window.windows(rig, screen), 5, "the window to close")
    time.sleep(1.5)
    check(app.poll() is None, "closing the window stopped it")
    hear(rig, irs, "after the window was closed")
    before = not_audio_seconds(app.pid)
    time.sleep(5.0)
    used = not_audio_seconds(app.pid) - before
    check(used < 0.15, f"{used:.2f} s of processor in 5 s with no window, apart from the sound")

    start_again()
    window.press(rig, screen, "Quit")
    try:
        code = app.wait(8)
    except Exception:
        raise Failure("still running 8 s after Quit")
    check(code == 0, f"exit code {code}")
    rig.wait_until(lambda: not OURS & set(rig.nodes()), 3, "its nodes to disappear")


# -- films ---------------------------------------------------------------------


def film_room(rig, name, irs):
    return an.write_preset(rig.path(name + ".wav"), irs)


def film_as(rec, irs, what, tap="test_out", limit=-85.0, music=None, span=slice(None)):
    """The recorded sink holds the film rendered by `irs`, or with None mixed down, and
    `music` on top of it if that is given."""
    want = an.film_rendered(rec["ref"], irs)
    rest = 0 if music is None else an.rendered(rec["music"], music)
    lag = an.best_lag(rec[tap][span], (want + rest)[span])
    exact_lag(lag, what)
    gain, _ = an.fit((rec[tap] - rest)[span], want[span])
    check(abs(gain) < (0.05 if irs is None else LEVEL_DB), f"{what}: {gain:+.2f} dB from the level it must have")
    db = an.err_db(rec[tap][span], (want * 10 ** (gain / 20) + rest)[span])
    check(db < limit, f"{what}: differs from the expected rendering by {db:.1f} dB (limit {limit})")


def one_by_one(channels, seconds=0.8, gap=0.4, rms=0.05):
    """Noise in one channel after the other. Returns it and where each one starts."""
    part, step = int(seconds * S), int((seconds + gap) * S)
    sound = np.zeros((step * len(channels), len(channels)), np.float32)
    for i in range(len(channels)):
        sound[i * step :, i][:part] = an.noise(seconds, seed=i + 1, rms=rms)[:, 0]
    return sound, [(name, i * step, (i + 1) * step) for i, name in enumerate(channels)]


@test
def film_output_is_there_and_never_the_default(rig):
    app = rig.app()
    nodes = rig.nodes()
    check(OURS <= set(nodes), f"ready printed but nodes missing: {sorted(map(str, nodes))}")
    props = nodes[FILM_SINK]["info"]["props"]
    check(props.get("media.class") == "Audio/Sink", f"media.class {props.get('media.class')}")
    check(props.get("node.description") == "Open Headstage films (7.1)", f"{props.get('node.description')!r}")
    for node, direction, count in ((FILM_SINK, "input", 8), (FILM_OUT, "output", 2)):
        rig.wait_ports(node, direction, count)
        check(len(rig.ports(node, direction)) == count, f"{node} has {len(rig.ports(node, direction))} ports")
    named = [o["info"]["props"].get("audio.channel") for o in rig.dump()
             if o["type"].endswith(":Port") and o["info"]["direction"] == "input"
             and o["info"]["props"].get("node.id") == nodes[FILM_SINK]["id"]]
    check(sorted(named) == sorted(FILM_CHANNELS), f"channels {named}")
    rig.wait_target("test_out", output=FILM_OUT)
    check(rig.default_sink() == "test_out", f"default is {rig.default_sink()}")
    films = app.status()["films"]
    check(films["room"] is None and films["player"] is None, f"nothing plays, and there is no room: {films}")

    # The real outputs go one after the other: what is left takes over, never one of ours.
    rig.destroy("test_out")
    rig.wait_target("test_out2", output=FILM_OUT)
    rig.destroy("test_out2")
    rig.wait_until(lambda: rig.default_sink() == "test_ref", 5, "the last real output to be the default")
    rig.wait_target("test_ref", output=FILM_OUT)
    app.cmd("only-with " + FILM_SINK, ok=False)
    app.leave()
    listed = rig.run(rig.binary, "--list-outputs")
    check(FILM_SINK not in listed, f"listed as an output: {listed!r}")


@test
def film_channels_arrive_at_the_right_ears(rig):
    irs = an.film_room()
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", irs))
    layouts = {
        "7.1": FILM_CHANNELS,
        "5.1 with side speakers": ("FL", "FR", "FC", "LFE", "SL", "SR"),
        "5.1 with back speakers": ("FL", "FR", "FC", "LFE", "RL", "RR"),
        "stereo": ("FL", "FR"),
    }
    for name, channels in layouts.items():
        sound, parts = one_by_one(channels)
        rec = rig.play_film(sound, channels)
        sent = np.zeros((rec["off"] - rec["on"], 8))
        sent[:, [FILM_CHANNELS.index(c) for c in channels]] = sound[: len(sent)]
        db = an.err_db(rec["ref"][rec["on"] : rec["off"]], sent)
        check(db < -90, f"{name}: the server mixes the channels on the way: {db:.1f} dB")
        film_as(rec, irs, name)
        for channel, a, b in parts:
            film_as(rec, irs, f"{name}, {channel}", span=slice(rec["on"] + a, rec["on"] + b))
        films = app.status()["films"]
        heard = [peak > 0.1 for peak in films["peaks"]]
        order = ("FL", "FR", "FC", "SL", "SR", "RL", "RR", "LFE")
        check(heard == [c in channels for c in order], f"{name}: peaks {films['peaks']}")
        check("cinema" in str(films["room"]), f"status names the film room {films['room']!r}")
    rec = rig.play_film(np.column_stack([an.noise(3.0, seed=i, rms=0.03) for i in range(4)]))
    film_as(rec, irs, "all channels at once")


@test
def film_names_its_player(rig):
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    seen = {}
    channels = FILM_CHANNELS[:6]
    events = [(1.0, lambda: seen.update(app.status()["films"]))]
    rig.play_film(np.tile(an.noise(2.0), 3), channels, events=events)
    check(seen["player"] == "pw-play" and seen["channels"] == 6, f"while a 5.1 film plays: {seen}")
    time.sleep(0.5)
    after = app.status()["films"]
    check(after["player"] is None, f"after the film: {after}")
    rig.play(an.noise(1.0), events=[(0.5, lambda: seen.update(app.status()["films"]))])
    check(seen["player"] is None, f"while music plays: {seen}")


@test
def film_bypass_and_rule(rig):
    irs = an.film_room()
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    sound, _ = one_by_one(FILM_CHANNELS, seconds=0.4, gap=0.1)
    film_as(rig.play_film(sound), None, "without a film room")
    app.cmd("film-room " + film_room(rig, "cinema", irs))
    time.sleep(0.5)
    film_as(rig.play_film(sound), irs, "in the film room")
    for on, off, what in (
        ("bypass on", "bypass off", "bypassed"),
        ("only-with test_out2", "only-with off", "with other headphones"),
    ):
        app.cmd(on)
        time.sleep(0.5)
        film_as(rig.play_film(sound), None, what)
        app.cmd(off)
        time.sleep(0.5)
        film_as(rig.play_film(sound), irs, f"no longer {what}")
    app.cmd("volume -12")
    time.sleep(0.3)
    rec = rig.play_film(sound)
    gain, _ = an.fit(rec["test_out"], an.film_rendered(rec["ref"], irs))
    check(abs(gain + 12) < LEVEL_DB, f"volume -12 plays at {gain:+.2f} dB")
    app.cmd("volume 0")
    app.cmd("film-room none")
    time.sleep(0.5)
    film_as(rig.play_film(sound), None, "after leaving the film room")


@test
def film_changes_without_a_click(rig):
    # Half a period apart at 200 Hz, and much later in time.
    def cinema(delay):
        irs = np.zeros((14, delay + 1))
        irs[[0, 3], delay] = 0.6
        irs[4:6, delay] = 0.4
        irs[[6, 9, 10, 13], delay] = 0.4
        return irs

    a, b = cinema(10), cinema(10 + 120 + 240 * 20)
    pa, pb = film_room(rig, "film-a", a), film_room(rig, "film-b", b)
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + pa)
    time.sleep(0.5)
    lines = ("film-room " + pb, "film-room " + pa, "bypass on", "bypass off", "film-room none", "film-room " + pb)
    events = [(1.0 + i, lambda line=line: app.cmd(line)) for i, line in enumerate(lines)]
    tone = an.sine(8.0, 200, amp=0.1)[:, :1]
    sound = np.tile(tone, 8)
    sound[:, 3] = 0
    rec = rig.play_film(sound, events=events)
    out = rec["test_out"]
    for i, irs in enumerate((a, b, a, None, a, None, b)):
        film_as(rec, irs, f"part {i}", limit=-60, span=slice(rec["on"] + int((i + 0.6) * S), rec["on"] + int((i + 0.95) * S)))
    span = at_rest(rec, 12000)
    level = max(np.abs(an.film_rendered(rec["ref"], irs)[span]).max() for irs in (a, b, None))
    no_click(out[span], level * 2 * np.sin(np.pi * 200 / S), "changing", span.start)


@test
def film_far_too_loud_is_turned_down(rig):
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    full = np.tile(an.sine(2.0, 997, amp=1.0)[:, :1], 8)
    for what in ("mixed down", "in the film room"):
        rec = rig.play_film(full)
        peak = np.abs(rec["test_out"]).max()
        check(0.9 * an.CEILING < peak <= an.CEILING * 1.00001, f"{what}: peak {an.peak_db(rec['test_out']):+.2f} dBFS")
        thd = an.distortion(rec["test_out"][rec["on"] + S // 2 : rec["off"] - S // 2], 997)
        check(thd < 0.01, f"{what}: distortion {thd:.1%}")
        app.cmd("film-room " + film_room(rig, "cinema", an.film_room()))
        time.sleep(0.5)
    check(app.status()["films"]["limited"] > 0 and app.status()["limited"] == 0, f"{app.status()}")


@test
def film_and_music_at_once(rig):
    music, cinema = an.room(), an.film_room()
    app = rig.app("--room", preset(rig, "asym", music))
    rig.wait_target("test_out")
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", cinema))
    time.sleep(0.5)
    sound = np.column_stack([an.noise(3.0, seed=i + 3, rms=0.03) for i in range(4)])
    rec = rig.play_film(sound, music=an.noise(3.0, seed=2, rms=0.03))
    film_as(rec, cinema, "with music at the same time", music=music)
    st = app.status()
    check(st["late_blocks"] == 0 and st["films"]["late_blocks"] == 0, f"late: {st}")


@test
def film_rests_while_music_plays(rig):
    """And the other way round. Nothing records here: a program that listens to the output
    itself, such as a level meter, keeps all that is linked to it awake."""
    app = rig.app("--room", preset(rig, "asym", an.room()))
    rig.wait_target("test_out")
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", an.film_room()))
    sound = an.write_preset(rig.path("sound.wav"), an.noise(3.0).T)
    pairs = {SINK: (SINK, OUT), FILM_SINK: (FILM_SINK, FILM_OUT)}
    for sink, resting in ((SINK, FILM_SINK), (FILM_SINK, SINK), (SINK, FILM_SINK)):
        player = rig.spawn(["pw-play", "--target", sink, sound], "play.log")
        time.sleep(1.5)
        nodes = rig.nodes()
        states = {name: nodes[name]["info"]["state"] for name in sorted(OURS)}
        check(all(states[name] == "running" for name in pairs[sink]), f"sound into {sink}: {states}")
        check(all(states[name] != "running" for name in pairs[resting]), f"sound into {sink}: {states}")
        player.wait(10)
        time.sleep(0.5)


@test
def film_players_come_and_go(rig):
    """The program looks at every player, and must not stumble when one leaves."""
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    sound = an.write_preset(rig.path("sound.wav"), np.tile(an.noise(0.3), 3).T)
    for i in range(25):
        player = rig.spawn(["pw-play", "--target", FILM_SINK, sound], "play.log")
        if i % 3:
            player.wait(10)
        else:
            time.sleep(0.03 * (i % 7))
            player.kill()
    time.sleep(1.0)
    check(app.status()["films"]["player"] is None, f"still named: {app.status()['films']}")
    check(app.stderr() == "", f"complains: {app.stderr()}")


@test
def film_output_as_the_default(rig):
    irs = an.film_room()
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", irs))
    rig.set_default("test_out2")
    for output in (OUT, FILM_OUT):
        rig.wait_target("test_out2", output=output)
    rig.set_default(FILM_SINK)
    rig.wait_until(lambda: rig.default_sink() == FILM_SINK, 5, "the film output to become the default")
    time.sleep(1.5)
    for output in (OUT, FILM_OUT):
        rig.wait_target("test_out2", output=output)
    check(app.status()["output"] == "test_out2", f"status output {app.status()['output']!r}")
    rec = rig.play(an.noise(2.0), taps=("test_out2",), target=None)
    film = dict(rec, ref=np.pad(rec["ref"], ((0, 0), (0, 6))))
    film_as(film, irs, "a stereo player with the film output as default", tap="test_out2")


@test
def film_feedback_loop_is_muted(rig):
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", an.film_room()))

    def loop():
        for src, dst in zip(rig.ports("test_out", "output", monitor=True), rig.ports(FILM_SINK, "input")):
            rig.link(src, dst)

    rec = rig.play_film(np.tile(an.noise(4.0, rms=0.01), 4), events=[(1.0, loop)])
    level = middle_db(rec, "test_out", 2.0, 3.5)
    check(level < -100, f"not muted: {level:.1f} dBFS")
    check(np.abs(rec["test_out"]).max() < 0.5, f"howled up to {np.abs(rec['test_out']).max():.2f} before the mute")
    check(app.status()["feedback"] is True, "status does not report the loop")


@test
def film_at_another_rate(rig):
    irs = np.zeros((14, 481))
    irs[range(14), [480 - 24 * i for i in range(14)]] = 0.3
    app = rig.app()
    rig.wait_target("test_out", output=FILM_OUT)
    app.cmd("film-room " + film_room(rig, "cinema", irs))
    rig.force("rate", 96000)
    time.sleep(1.0)
    sound = np.zeros((2 * S, 8), np.float32)
    for i in range(8):
        sound[:, i] = an.sine(2.0, 300 + 100 * i, amp=0.05)[:, 0]
    rec = rig.play_film(sound)
    check(app.status()["films"]["rate"] == 96000, f"graph did not change rate: {app.status()['films']}")
    span = slice(rec["on"] + S // 2, rec["off"] - S // 2)
    t = 2 * np.pi * np.arange(span.stop - span.start) / S
    basis = np.column_stack([f(t * (300 + 100 * i)) for i in range(8) for f in (np.sin, np.cos)])
    want = an.film_rendered(rec["ref"], irs)
    for ear in (0, 1):
        got, right = (np.linalg.lstsq(basis, x[span, ear], rcond=None)[0].reshape(8, 2) for x in (rec["test_out"], want))
        off = 20 * np.log10(np.linalg.norm(got, axis=1) / np.linalg.norm(right, axis=1))
        check(np.abs(off).max() < LEVEL_DB, f"ear {ear}: {np.round(off, 2)} dB from the levels at 48 kHz")


def install_film_rooms(rig, **rooms):
    """Puts them where the program looks when it is not told another place."""
    folder = os.path.join(rig.env["XDG_DATA_HOME"], "open-headstage", "rooms", "presets", "film")
    os.makedirs(folder, exist_ok=True)
    for name, irs in rooms.items():
        an.write_preset(os.path.join(folder, name + ".wav"), irs)


@test
def film_rooms_come_from_their_folder(rig):
    """Also without a window. The usual one is CR1, or else the first."""
    one, other = an.film_room(seed=1), an.film_room(seed=2)
    sound, _ = one_by_one(FILM_CHANNELS, seconds=0.4, gap=0.1)
    for rooms, plays, what in (
        ({}, None, "no film rooms"),
        ({"Bb": other, "Cc": one}, other, "without CR1 the first"),
        ({"CR1": one}, one, "CR1 before the others"),
    ):
        install_film_rooms(rig, **rooms)
        app = rig.app()
        rig.wait_target("test_out", output=FILM_OUT)
        film_as(rig.play_film(sound), plays, what)
        if plays is one:
            app.cmd("film-room Bb")
            time.sleep(0.5)
            film_as(rig.play_film(sound), other, "a room called by its name")
            app.cmd("film-room Nowhere", ok=False)
        app.leave()


@test
def window_film_room_is_chosen_and_remembered(rig):
    one, other = an.film_room(seed=1), an.film_room(seed=2)
    sound, _ = one_by_one(FILM_CHANNELS, seconds=0.4, gap=0.1)
    screen = window.display(rig)
    app = open_window(rig, screen)
    window.press(rig, screen, "Films")
    window.wait_for(rig, screen, "No film rooms: films play as a plain stereo mix")
    close_window(rig, screen, app)

    install_film_rooms(rig, CR1=one, Warehouse=other)
    app = open_window(rig, screen)
    rig.wait_target("test_out", output=FILM_OUT)
    film_as(rig.play_film(sound), one, "the usual film room")
    window.press(rig, screen, "Films")
    window.wait_for(rig, screen, "Nothing is playing here yet")
    before = not_audio_seconds(app.pid)
    time.sleep(5.0)
    used = not_audio_seconds(app.pid) - before
    check(used < 0.25, f"{used:.2f} s of processor in 5 s with the page open and no film")
    window.press(rig, screen, "Warehouse")
    time.sleep(1.5)
    check(saved_settings(rig).get("film_room") == "Warehouse.wav", f"not saved: {saved_settings(rig)}")
    seen = [(2.0, lambda: window.wait_for(rig, screen, "pw-play is playing, 8 channels"))]
    film_as(rig.play_film(np.concatenate([sound] * 3), events=seen), other, "the room chosen on the page")
    close_window(rig, screen, app)

    open_window(rig, screen)
    rig.wait_target("test_out", output=FILM_OUT)
    film_as(rig.play_film(sound), other, "the chosen room after a restart")


def main():
    args = sys.argv[1:]
    binary = os.path.abspath(args[0] if args else os.path.join(HERE, "../../target/release/headstage-live"))
    wanted = args[1] if len(args) > 1 else ""
    if not os.access(binary, os.X_OK):
        sys.exit(f"not an executable: {binary}")
    failed = []
    ran = 0
    try:
        for fn in TESTS:
            if wanted not in fn.__name__:
                continue
            ran += 1
            start = time.monotonic()
            try:
                with Rig(binary, **fn.options) as rig:
                    fn(rig)
                print(f"PASS {fn.__name__} ({time.monotonic() - start:.1f} s)", flush=True)
            except Unsafe:
                raise
            except Exception as e:
                failed.append(fn.__name__)
                text = str(e) if isinstance(e, Failure) else traceback.format_exc()
                print(f"FAIL {fn.__name__} ({time.monotonic() - start:.1f} s): {text}", flush=True)
    finally:
        base = os.environ["HS_PRIVATE"]
        if os.path.basename(base).startswith("hs-bus-"):
            shutil.rmtree(base, ignore_errors=True)
    print(f"{ran - len(failed)} passed, {len(failed)} failed" + (": " + " ".join(failed) if failed else ""))
    sys.exit(1 if failed or not ran else 0)


if __name__ == "__main__":
    main()
