"""A private X display, and reading and clicking what the window shows."""

import os
import shutil
import subprocess
import time

from rig import Failure, check

TITLE = "Open Headstage"
TOOLS = ("Xvfb", "xdotool", "tesseract", "magick", "import")


def display(rig):
    """Starts an X server that only this test sees."""
    for tool in TOOLS:
        check(shutil.which(tool), f"this test needs {tool}")
    read, write = os.pipe()
    argv = ["Xvfb", "-displayfd", str(write), "-screen", "0", "1280x900x24", "-nolisten", "tcp"]
    rig.spawn(argv, "xvfb.log", pass_fds=(write,))
    os.close(write)
    with os.fdopen(read) as f:
        number = f.readline().strip()
    check(number, "Xvfb did not start")
    return ":" + number


def env(rig, name):
    return dict(rig.env, DISPLAY=name, LIBGL_ALWAYS_SOFTWARE="1")


def _run(rig, name, *argv):
    return subprocess.run(argv, env=env(rig, name), capture_output=True, text=True, timeout=30)


def windows(rig, name):
    return _run(rig, name, "xdotool", "search", "--onlyvisible", "--name", f"^{TITLE}$").stdout.split()


def wait_open(rig, name):
    rig.wait_until(lambda: windows(rig, name), 10, "a window")
    time.sleep(1.0)


def _plain(word):
    return "".join(c for c in word if c.isalnum())


def size(rig, name):
    ids = windows(rig, name)
    check(ids, "no window")
    out = _run(rig, name, "xdotool", "getwindowgeometry", ids[0]).stdout
    return tuple(int(n) for n in out.split("Geometry:")[1].strip().split("x"))


def lines(rig, name):
    """Text in the window as lists of (word, left, top, width, height). Read
    twice, as is and inverted: light and dark lettering both occur. The top
    right corner is read on its own too, or the switch there is missed."""
    shot, scaled = rig.path("screen.png"), rig.path("scaled.png")
    r = _run(rig, name, "import", "-window", "root", shot)
    check(r.returncode == 0, f"no screenshot: {r.stderr.strip()}")
    # The black screen around the window would upset the reading.
    w, h = size(rig, name)
    found = []
    for wide, high, x0 in ((w, h, 0), (220, 60, w - 220)):
        crop = "%dx%d+%d+0" % (wide, high, x0)
        for extra in ([], ["-negate"]):
            _run(rig, name, "magick", shot, "-crop", crop, "+repage", "-colorspace", "Gray", "-resize", "300%", *extra, scaled)
            tsv = _run(rig, name, "tesseract", scaled, "stdout", "--psm", "11", "tsv").stdout
            grouped = {}
            for row in tsv.splitlines()[1:]:
                cells = row.split("\t")
                if len(cells) == 12 and cells[0] == "5" and _plain(cells[11]):
                    left, top, wd, ht = (int(c) // 3 for c in cells[6:10])
                    grouped.setdefault(tuple(cells[1:5]), []).append((_plain(cells[11]), left + x0, top, wd, ht))
            found += grouped.values()
    return found


def find(rig, name, label, left_of=10**6):
    """Centre of `label` on the screen, or None. Capitals count; a line that
    is the label and nothing else wins over one that only contains it."""
    want = [_plain(w) for w in label.split()]
    best = None
    for line in lines(rig, name):
        words = [w[0] for w in line]
        for i in range(len(words) - len(want) + 1):
            if words[i : i + len(want)] == want and line[i][1] < left_of:
                part = line[i : i + len(want)]
                left = part[0][1]
                right = part[-1][1] + part[-1][3]
                middle = part[0][2] + part[0][4] // 2
                if len(words) == len(want):
                    return (left + right) // 2, middle, left
                best = best or ((left + right) // 2, middle, left)
    return best


def shows(rig, name, label):
    return find(rig, name, label) is not None


def wait_for(rig, name, label, timeout=8):
    end = time.monotonic() + timeout
    while not shows(rig, name, label):
        if time.monotonic() > end:
            seen = " | ".join(" ".join(w[0] for w in line) for line in lines(rig, name))
            raise Failure(f"the window does not say {label!r}; it reads: {seen}")
        time.sleep(0.3)


def click(rig, name, x, y):
    _run(rig, name, "xdotool", "mousemove", str(x), str(y))
    time.sleep(0.2)
    _run(rig, name, "xdotool", "mousedown", "1")
    time.sleep(0.1)
    _run(rig, name, "xdotool", "mouseup", "1")
    time.sleep(0.2)
    # Out of the way, so that no hint covers what is read next.
    _run(rig, name, "xdotool", "mousemove", "1270", "890")
    time.sleep(0.6)


def press(rig, name, label):
    wait_for(rig, name, label)
    x, y, _ = find(rig, name, label)
    click(rig, name, x, y)


def open_rules(rig, name, label):
    if not shows(rig, name, label):
        press(rig, name, "When the room plays")
    wait_for(rig, name, label)


def pick_headphones(rig, name, output, took):
    """Picks `output` in the list under "Only with these headphones"."""
    open_rules(rig, name, "Only with these headphones")
    # The list is over the picture; the output panel on the right names it too.
    spot = find(rig, name, output, left_of=size(rig, name)[0] // 2)
    check(spot, f"{output} is not in the list of headphones")
    click(rig, name, spot[0], spot[1])
    check(took(), f"clicking {output} in the list of headphones saves nothing")


def switch_on(rig, name, label, took):
    """Turns on the option called `label` in "When the room plays". `took` says
    whether it did; the label is tried first, then both ends of its row."""
    open_rules(rig, name, label)
    x, y, left = find(rig, name, label)
    for spot in ((x, y), (left - 18, y), (size(rig, name)[0] - 40, y)):
        click(rig, name, *spot)
        if took():
            return
    raise Failure(f"clicking {label!r} or its row turns nothing on")
