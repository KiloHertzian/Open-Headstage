#!/usr/bin/env python3
"""On an emulator: sound from other apps goes through the app, once and at the
right level, and the original comes back whenever the app stops.

It plays noise from the test source apps (see the README), so it refuses a
real phone. Needs numpy, and an emulator without a screen lock.

check_capture.py <adb> <emulator serial> [name of one check]
"""

import re
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ElementTree

import numpy as np

import capture_signal

PKG = "org.openheadstage.app"
FILES = f"/sdcard/Android/data/{PKG}/files"
SOURCE = "org.openheadstage.testsource"
HEADROOM = 7  # dB that the app takes off, so that a room cannot overload


class Phone:
    def __init__(self, adb, serial):
        if not serial.startswith("emulator-"):
            sys.exit("emulators only")
        self.adb = [adb, "-s", serial]

    def run(self, *args):
        return subprocess.run(self.adb + list(args), capture_output=True, text=True).stdout

    def shell(self, command):
        return self.run("shell", command)

    # The screen

    def nodes(self):
        self.shell("uiautomator dump /data/local/tmp/ui.xml")
        try:
            return list(ElementTree.fromstring(self.shell("cat /data/local/tmp/ui.xml")).iter("node"))
        except ElementTree.ParseError:
            return []

    def text(self):
        return "\n".join(n.get("text") for n in self.nodes() if n.get("text"))

    def tap(self, label, seconds=10):
        end = time.time() + seconds
        while time.time() < end:
            for n in self.nodes():
                if label.lower() in ((n.get("text") or "").lower(), (n.get("content-desc") or "").lower()):
                    x0, y0, x1, y1 = map(int, re.findall(r"\d+", n.get("bounds")))
                    self.shell(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
                    return
            time.sleep(0.5)
        raise RuntimeError(f"no button {label!r}")

    def open_app(self):
        self.shell(f"am start -n {PKG}/.MainActivity")
        time.sleep(1.5)

    def capture(self):
        self.open_app()
        self.tap("Bypass")  # a room would change the known sound
        self.tap("Other apps")
        self.tap("Share screen")
        time.sleep(1)

    def status(self):
        """What the app says about the sound, on the main screen and on the Details sheet."""
        self.open_app()
        main = self.text()
        return main + "\n" + self.details()

    def details(self):
        """The figures and messages on the Details sheet."""
        self.open_app()
        self.tap("Details")
        time.sleep(0.5)
        sheet = self.text()
        self.tap("Close")
        time.sleep(0.5)
        return sheet

    def tune(self):
        self.tap("More")
        self.tap("Play the test tune")

    def button(self):
        """Where the play button is."""
        return next((n.get("bounds") for n in self.nodes() if (n.get("content-desc") or "").lower() in ("play", "pause")), "no button")

    def running(self):
        """The app's threads that feed or capture."""
        lines = self.shell(f"ps -T -p $(pidof {PKG}) -o CMD").split()
        return sorted(name for name in lines if name.startswith(("feed", "capture")))

    def delay(self):
        found = re.search(r"to your ears: (\d+) ms", self.details())
        return int(found.group(1)) if found else None

    # The sources

    def source(self, command, which="allow"):
        self.shell(f"am start-foreground-service -n {SOURCE}.{which}/{SOURCE}.Source -a {command}")

    def quiet(self):
        self.shell(f"am force-stop {PKG}")
        for which in ("allow", "other", "refuse"):
            self.shell(f"am force-stop {SOURCE}.{which}")
        time.sleep(0.5)
        self.source("meter", "refuse")
        time.sleep(1)

    # The level of everything that the device plays, in dB

    def levels(self, seconds):
        self.run("logcat", "-c")
        time.sleep(seconds)
        log = self.run("logcat", "-d", "-s", "TestSource")
        return np.array([[float(v) for v in m] for m in re.findall(r"level (\d+) peak (-?\d+) rms (-?\d+)", log)]) / [1e9, 100, 100]

    def level(self, seconds=1.5):
        return float(np.median(self.levels(seconds)[:, 2]))

    # What enters and leaves the engine

    def probe(self, seconds=6, rate=48000):
        self.run("logcat", "-c")
        self.shell(f"am start -n {PKG}/.MeasureStart -a {PKG}.PROBE --ei seconds {seconds}")
        time.sleep(seconds + 2)
        with tempfile.TemporaryDirectory() as folder:
            self.run("pull", f"{FILES}/headstage-probe.f32", folder)
            self.run("pull", f"{FILES}/headstage-probe.txt", folder)
            samples = np.fromfile(f"{folder}/headstage-probe.f32", "<f4").reshape(-1, 4)
            times = np.loadtxt(f"{folder}/headstage-probe.txt")
        self.shell(f"rm -f {FILES}/headstage-probe.f32 {FILES}/headstage-probe.txt")
        starts = [int(v) for v in re.findall(r"start (\d+)", self.run("logcat", "-d", "-s", "TestSource"))]
        return samples, times, np.array(starts or [0])


failed = []


def expect(what, ok, got):
    print(f"  {'ok  ' if ok else 'FAIL'} {what}: {got}", flush=True)
    if not ok:
        failed.append(what)


def near(a, b, by=0.7):
    return abs(a - b) <= by


def start(phone, sound="tone", extra=""):
    """Plays from the test source and captures it. Returns its own level."""
    phone.quiet()
    phone.source(f"play --es sound {sound} {extra}")
    time.sleep(1)
    level = phone.level()
    phone.capture()
    time.sleep(4)
    return level


def check_signal(phone):
    """Every kind of track arrives unchanged, except for the app's own volume."""
    for extra, rate, channels, want in (
        ("", 48000, 2, 0),
        ("--ei channels 1", 48000, 1, 0),
        ("--ei rate 44100", 44100, 2, 0),
        ("--ef volume 0.5", 48000, 2, -6),
    ):
        plain = start(phone, "noise", extra)
        time.sleep(4)  # until the lane has found its length
        total, shown = phone.level(), phone.delay()
        rows = capture_signal.report(*phone.probe(), capture_signal.noise(rate, channels))
        name = extra or "48 kHz stereo"
        # About one stretch in six holds a change of speed, which the fit does
        # not know, so the middle one counts.
        left, rest_left, right, rest_right, out, rest_out, _ = np.median(rows, 0)
        expect(f"{name}: level into the engine", near(left, want, 0.1) and near(right, want, 0.1), f"left {left:.2f}, right {right:.2f} dB")
        expect(f"{name}: level out", near(out, want - HEADROOM, 0.1), f"{out:.2f} dB")
        rest = max(rest_left, rest_right, rest_out)
        clean = int(np.sum(rows[:, 5] < -60))
        expect(f"{name}: what does not belong", rest < -60, f"{rest:.1f} dB; {clean} of {len(rows)} stretches clean")
        # Both together would be 1.5 dB above the original alone.
        expect(f"{name}: only one of the two is heard", near(total, plain - HEADROOM), f"original {plain:.1f} dB, now {total:.1f} dB")
        late = float(np.median(rows[:, 6]))
        expect(f"{name}: delay", late < shown + 20, f"{late:.0f} ms later than the original, the app shows {shown} ms")


def ends(phone, name, act, back=6, again=None, tune=False, most=0.6):
    """The original must come back at its level, without anything louder."""
    plain = start(phone)
    during = phone.level()
    phone.run("logcat", "-c")
    act()
    time.sleep(back)
    log = phone.run("logcat", "-d", "-s", "TestSource")
    peak = max(int(v) for v in re.findall(r"peak (-?\d+)", log)) / 100
    after = phone.level()
    expect(f"{name}: silenced before", near(during, plain - HEADROOM), f"{plain:.1f} dB, then {during:.1f} dB")
    expect(f"{name}: original is back", near(after, plain), f"{after:.1f} dB")
    if not tune:
        expect(f"{name}: nothing louder", peak < plain + 3 + most, f"peak {peak:.1f} dB, a sine of {plain:.1f} dB has {plain + 3:.1f}")
    if again:
        again()


def says(phone, text):
    status = phone.status()
    expect("  the app says so", text in status, status.replace("\n", " | "))


def check_ends(phone):
    def nothing_plays(text):
        return lambda: says(phone, text)

    def swipe():
        task = re.search(rf"taskId=(\d+): {PKG}", phone.shell("am stack list")).group(1)
        phone.shell(f"am stack remove {task}")

    def withdraw():
        phone.shell("input keyevent HOME")
        time.sleep(1.5)
        phone.shell("input tap 200 35")  # the mark in the status bar
        phone.tap("Stop sharing")

    def kill_and_open():
        phone.shell(f"am force-stop {PKG}")
        time.sleep(1)
        phone.open_app()

    # When there is no time to wait, the last 0.1 s of both can overlap: at most
    # 0 dB and -7 dB together, which is 3.2 dB.
    ends(phone, "pause", lambda: phone.tap("Pause"), again=nothing_plays("Other apps\nPaused"))
    ends(phone, "test tune chosen, then paused", lambda: (phone.tune(), phone.tap("Pause")), tune=True)
    ends(phone, "consent withdrawn", withdraw, most=3.3, again=nothing_plays("The capture was ended"))
    ends(phone, "swiped away", swipe, back=2, most=3.3)
    ends(phone, "crash", lambda: phone.shell(f"am crash {PKG}"), most=3.3, again=nothing_plays("No files chosen"))
    ends(phone, "force-stopped and opened again", kill_and_open, again=nothing_plays("No files chosen"))


def check_apps(phone):
    """What is heard when an app refuses, or changes what it plays."""

    def both(name, want, text):
        got = phone.level()
        expect(name, near(got, want), f"{got:.1f} dB, expected {want:.1f}")
        says(phone, text)

    plain = start(phone)
    room = "Through the room: Test source"
    both("one app", plain - HEADROOM, room)

    phone.source("volume --ef volume 0.25")
    time.sleep(2)
    both("it turns itself down", plain - 12 - HEADROOM, room)
    phone.source("volume --ef volume 1")
    time.sleep(2)
    both("and up again", plain - HEADROOM, room)

    phone.source("pause")
    time.sleep(2)
    got = phone.level()
    expect("it pauses", got < -90, f"{got:.1f} dB")
    phone.run("logcat", "-c")
    phone.source("resume")
    time.sleep(3)
    log = phone.run("logcat", "-d", "-s", "TestSource")
    peak = max(int(v) for v in re.findall(r"peak (-?\d+)", log)) / 100
    both("and goes on", plain - HEADROOM, room)
    expect("  without the original in between", peak < plain + 2, f"peak {peak:.1f} dB, the original has {plain + 3:.1f}")

    phone.source("stop")
    phone.source("play --es sound tone")
    time.sleep(3)
    both("a new player of the same app", plain - HEADROOM, room)

    # The original alone while the app is paused, then the media volume.
    for _ in range(2):
        phone.shell("input keyevent VOLUME_DOWN")
    time.sleep(2)
    lower = phone.level()
    expect("the volume keys work", lower < plain - 5, f"{lower:.1f} dB, before {plain - HEADROOM:.1f}")
    for _ in range(2):
        phone.shell("input keyevent VOLUME_UP")
    time.sleep(2)

    phone.source("play --es sound tone --ez refuse true")
    time.sleep(5)
    says(phone, "Part of the sound of Test source")

    start_refusing(phone)
    both("an app that refuses", plain, "Refusing source: no sound arrives")

    phone.source("play --es sound silence")
    time.sleep(5)
    both("and beside it one that plays silence", plain, "Test source: no sound arrives")

    plain = start(phone)
    phone.tap("Pause")
    time.sleep(1)
    session = max(int(v) for v in re.findall(r"piid:.*USAGE_MEDIA.*sessionId:(\d+)", phone.shell("dumpsys audio | grep 'state:started'")))
    phone.source(f"equalizer --ei session {session}", "refuse")
    time.sleep(3)
    plain = phone.level()  # its effects change the level by themselves
    phone.tap("Play")
    time.sleep(5)
    both("an equalizer app holds the session", plain, "does not let Open Headstage silence")


def check_muted(phone):
    """One player of an app is muted: it must not be heard through the room."""
    plain = start(phone)
    phone.run("logcat", "-c")
    phone.source("play --es sound noise --ef volume 0")
    time.sleep(3)
    log = phone.run("logcat", "-d", "-s", "TestSource")
    peak = max(int(v) for v in re.findall(r"peak (-?\d+)", log)) / 100
    got = phone.level()
    expect("a muted player starts beside another", near(got, plain, 0.3), f"{got:.1f} dB, expected {plain:.1f}")
    # Handing over can let both sound together for a moment (see README).
    expect("  nothing louder", peak < plain + 3 + 3.3, f"peak {peak:.1f} dB, a sine of {plain:.1f} dB has {plain + 3:.1f}")
    says(phone, "Test source: one of its players is muted")
    phone.source("volume --ef volume 1")
    time.sleep(3)
    got = phone.level()
    says(phone, "Through the room: Test source")
    phone.source("volume --ef volume 0")
    time.sleep(3)
    muted = phone.level()
    expect("both muted", muted < -90, f"{muted:.1f} dB")
    phone.source("volume --ef volume 1")
    phone.tap("Pause")
    time.sleep(1.5)
    want = phone.level() - HEADROOM
    expect("both heard", near(got, want), f"{got:.1f} dB, expected {want:.1f}")


def check_pauses(phone):
    """Pause and Play in quick turns: the last one counts, and Pause ends the capture."""
    play, pause = "input keyevent 126", "input keyevent 127"
    plain = start(phone, "noise")
    time.sleep(4)
    place = phone.button()
    late = phone.delay()
    for gap in (0, 0.05, 0.1, 0.2, 0.3):
        left, off = [], []
        for _ in range(3):
            phone.shell(f"; sleep {gap}; ".join([pause, play] * 3 + [pause]))
            time.sleep(3)
            left += phone.running()
            off.append(phone.level() - plain)
            phone.shell(play)
            time.sleep(1)
        expect(f"{gap} s apart: Pause ends the capture", not left, f"threads left {left}")
        expect(f"{gap} s apart: the original is back", max(map(abs, off)) < 0.7, f"off by {max(map(abs, off)):.1f} dB")
    time.sleep(8)
    expect("then Play: one capture", len(phone.running()) == 2, phone.running())
    got = phone.level()
    expect("then Play: level", near(got, plain - HEADROOM), f"{got:.1f} dB, expected {plain - HEADROOM:.1f}")
    now = phone.delay()
    expect("then Play: delay", now is not None and now < late + 60, f"{now} ms, before {late} ms")
    phone.open_app()
    places = [phone.button()]
    for button in ("Pause", "Play", "Pause", "Test tune", "Pause"):
        if button == "Test tune":
            phone.tune()
        else:
            phone.tap(button)
        time.sleep(1)
        places.append(phone.button())
    expect("the play button stays where it is", set(places) == {place}, f"{place}, then {sorted(set(places))}")


def check_two(phone):
    """Two apps at once, and the figures while they play."""
    phone.quiet()
    phone.source("play --es sound noise")
    phone.source("play --es sound tone", "other")
    time.sleep(1)
    plain = phone.level()
    phone.capture()
    time.sleep(4)
    got = phone.level()
    expect("two apps", near(got, plain - HEADROOM), f"{got:.1f} dB, expected {plain - HEADROOM:.1f}")
    says(phone, "Through the room: Test source, Other source")
    phone.source("stop", "other")
    alone = start(phone, "noise") - HEADROOM
    phone.source("play --es sound tone", "other")
    time.sleep(3)
    phone.source("stop", "other")
    time.sleep(2)
    got = phone.level()
    expect("one of them ends", near(got, alone), f"{got:.1f} dB, expected {alone:.1f}")
    phone.tap("Pause")
    time.sleep(2)
    got = phone.level()
    expect("the other gets its sound back", near(got, alone + HEADROOM), f"{got:.1f} dB, expected {alone + HEADROOM:.1f}")


def check_measure(phone):
    """Measuring every room and bypass on captured sound."""
    start(phone, "noise")
    phone.shell(f"rm -f {FILES}/headstage-measure.txt")
    phone.shell(f"am start -n {PKG}/.MeasureStart -a {PKG}.MEASURE --ei seconds 5")
    text = ""
    for _ in range(60):
        time.sleep(3)
        text = phone.shell(f"cat {FILES}/headstage-measure.txt 2>/dev/null")
        if "Bypass" in text:
            break
    print("    " + text.replace("\n", "\n    "))
    gaps = sum(map(int, re.findall(r"gaps in the feed (\d+)", text)))
    expect("the report", "Sound: Other apps" in text and "Bypass" in text and "no sound arrived" not in text, f"{text.count('engine ')} modes")
    expect("the capture keeps up", gaps <= 2, f"{gaps} gaps")  # a busy computer can cause one
    says(phone, "Through the room: Test source")


def check_long(phone):
    """Six minutes with the screen off, then another app starts."""
    phone.quiet()
    phone.source("play --es sound tone", "other")
    time.sleep(1)
    tone = phone.level()
    plain = start(phone, "noise")
    phone.shell("input keyevent SLEEP")
    time.sleep(300)
    phone.shell(f"rm -f {FILES}/headstage-measure.txt")
    phone.shell("input keyevent WAKEUP")
    phone.shell("wm dismiss-keyguard")
    phone.shell(f"am start -n {PKG}/.MeasureStart -a {PKG}.MEASURE --ei seconds 8")
    time.sleep(1)
    phone.shell("input keyevent SLEEP")
    end = time.time() + 300  # one mode after the other, and none may still run below
    while "Bypass" not in phone.shell(f"cat {FILES}/headstage-measure.txt") and time.time() < end:
        time.sleep(5)
    time.sleep(5)
    print("    " + phone.shell(f"cat {FILES}/headstage-measure.txt").replace("\n", "\n    "))
    got = phone.level()
    expect("after minutes", near(got, plain - HEADROOM), f"{got:.1f} dB, expected {plain - HEADROOM:.1f}")
    phone.source("stop")
    phone.source("play --es sound tone", "other")
    time.sleep(5)
    got = phone.level()
    expect("an app that starts only now", near(got, tone - HEADROOM), f"{got:.1f} dB, expected {tone - HEADROOM:.1f}")
    phone.shell("input keyevent WAKEUP")
    phone.shell("wm dismiss-keyguard")
    says(phone, "Other source")
    print("    " + phone.details().split("Missed")[1].split("A percent")[0].replace("\n", " | "))


def check_setup(phone):
    """Without the permission the app says what to do, and plays nothing."""
    phone.quiet()
    phone.shell(f"pm revoke {PKG} android.permission.DUMP")
    phone.open_app()
    phone.tap("Other apps")
    time.sleep(1)
    text = phone.text()
    expect("the command is shown", f"adb shell pm grant {PKG} android.permission.DUMP" in text, text.split("\n")[0])
    phone.shell(f"pm grant {PKG} android.permission.DUMP")
    phone.tap("Close")
    phone.capture()
    says(phone, "Listening. Start the sound in the other app.")


def start_refusing(phone):
    phone.quiet()
    phone.source("play --es sound tone", "refuse")
    time.sleep(1)
    phone.capture()
    time.sleep(6)


def check_calls(phone):
    """A call ends the sound of other apps, and it comes back by itself."""
    plain = start(phone)
    phone.run("emu", "gsm", "call", "5551234")
    try:
        time.sleep(4)
        phone.open_app()
        # Only the main screen: Android puts a hint over the Details sheet during a call.
        shown = phone.text()
        expect("  the app says so", "Other apps\nPaused" in shown, shown.replace("\n", " | "))
        got = phone.level()
        expect("during the call", got < -90, f"{got:.1f} dB")
    finally:
        phone.run("emu", "gsm", "cancel", "5551234")
    time.sleep(5)
    got = phone.level()
    expect("after the call", near(got, plain - HEADROOM), f"{got:.1f} dB, expected {plain - HEADROOM:.1f}")


def check_lock(phone):
    """The sound goes on behind the lock screen."""
    phone.shell("locksettings set-pin 1234")
    try:
        plain = start(phone)
        phone.shell("input keyevent SLEEP")
        time.sleep(20)
        locked = "mDreamingLockscreen=true" in phone.shell("dumpsys window") or "showing=true" in phone.shell("dumpsys window policy")
        got = phone.level()
        expect("locked", locked and near(got, plain - HEADROOM), f"lock screen {locked}, {got:.1f} dB, expected {plain - HEADROOM:.1f}")
        phone.source("stop")
        phone.source("play --es sound tone")
        time.sleep(4)
        got = phone.level()
        expect("a new player behind the lock screen", near(got, plain - HEADROOM), f"{got:.1f} dB, expected {plain - HEADROOM:.1f}")
    finally:
        phone.shell("input keyevent WAKEUP")
        phone.shell("input swipe 500 1800 500 400")
        time.sleep(1)
        phone.shell("input text 1234")
        phone.shell("input keyevent ENTER")
        time.sleep(1)
        phone.shell("locksettings clear --old 1234")


def main():
    phone = Phone(sys.argv[1], sys.argv[2])
    phone.shell("settings put system sound_effects_enabled 0")  # taps would count as sound
    checks = {name[6:]: check for name, check in globals().items() if name.startswith("check_")}
    for name, check in checks.items():
        if sys.argv[3:] in ([], [name]):
            print(name)
            check(phone)
    phone.quiet()
    phone.shell(f"am force-stop {SOURCE}.refuse")
    phone.shell("settings put system sound_effects_enabled 1")
    print(f"{len(failed)} failed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
