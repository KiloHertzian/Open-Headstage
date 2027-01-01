"""Loads the built plugin in REAPER, renders offline, and compares the file with the SOFA data and
with a measured room. Then opens the window, checks that choosing a view, a look and a room there
marks the project as changed, closes it and opens it again. Opens and closes it a few times more,
which must not take more and more memory. Last, opens it on a screen without OpenGL, which REAPER
must survive.

Run with `python3 tests/reaper/test_reaper.py [path/to/plugin.so] [--picture window.png]`.
Needs reaper, xvfb-run, xdotool, numpy, scipy and h5py.

The picture shows the first room of the user's own folder, or the one made here if there is none.

No sound: REAPER runs with its dummy audio device, a throwaway home and settings folder, and no
way to reach the sound server.
"""

import base64
import json
import os
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time
import warnings
from pathlib import Path

import numpy as np
from scipy.io import wavfile

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tests/clap"), str(ROOT / "tests/rooms")]
import test_plugin as clap  # noqa: E402
import test_rooms as rooms  # noqa: E402

RATE = clap.SOFA_RATE
warnings.filterwarnings("ignore", category=wavfile.WavFileWarning)  # REAPER's extra WAV chunks
FORMAT = base64.b64encode(b"evaw\x20\x00\x01").decode()  # WAV, 32-bit float

SCRIPT = r"""
local out = io.open("@DIR@/log.txt", "w")
local function say(...) out:write(table.concat({...}, "\t"), "\n"); out:flush() end
local function main()
  reaper.GetSetProjectInfo(0, "PROJECT_SRATE", @RATE@, true)
  reaper.GetSetProjectInfo(0, "PROJECT_SRATE_USE", 1, true)
  reaper.InsertTrackAtIndex(0, false)
  local track = reaper.GetTrack(0, 0)
  reaper.SetOnlyTrackSelected(track)
  reaper.SetEditCurPos(0, false, false)
  reaper.InsertMedia("@DIR@/in.wav", 0)
  local item = reaper.GetTrackMediaItem(track, 0)
  for _, k in ipairs({"D_FADEINLEN", "D_FADEOUTLEN", "D_FADEINLEN_AUTO", "D_FADEOUTLEN_AUTO"}) do
    reaper.SetMediaItemInfo_Value(item, k, 0)
  end
  local fx = reaper.TrackFX_AddByName(track, "CLAP: Open Headstage", false, 1)
  say("fx", fx)
  if fx < 0 then return end
  say("name", select(2, reaper.TrackFX_GetFXName(track, fx)))
  say("state", tostring(reaper.TrackFX_SetNamedConfigParm(track, fx, "clap_chunk", "@STATE@")))
  say("latency", select(2, reaper.TrackFX_GetNamedConfigParm(track, fx, "pdc")))
  local left
  for i = 0, reaper.TrackFX_GetNumParams(track, fx) - 1 do
    local _, name = reaper.TrackFX_GetParamName(track, fx, i)
    if name:find("L Azimuth") then left = i end
  end
  say("azimuth", select(2, reaper.TrackFX_GetFormattedParamValue(track, fx, left)))
  local function render(file)
    reaper.GetSetProjectInfo_String(0, "RENDER_FILE", "@DIR@", true)
    reaper.GetSetProjectInfo_String(0, "RENDER_PATTERN", file, true)
    reaper.GetSetProjectInfo_String(0, "RENDER_FORMAT", "@FORMAT@", true)
    reaper.GetSetProjectInfo(0, "RENDER_SRATE", @RATE@, true)
    reaper.GetSetProjectInfo(0, "RENDER_CHANNELS", 2, true)
    reaper.GetSetProjectInfo(0, "RENDER_BOUNDSFLAG", 1, true)
    reaper.GetSetProjectInfo(0, "RENDER_TAILFLAG", 0, true)
    reaper.GetSetProjectInfo(0, "RENDER_SETTINGS", 0, true)
    reaper.Main_OnCommand(42230, 0)
    say("rendered", file)
  end
  render("still")
  -- The left speaker jumps from -30 to +80 degrees at 1 s.
  say("range", reaper.TrackFX_GetParam(track, fx, left))
  local env = reaper.GetFXEnvelope(track, fx, left, true)
  local _, low, high = reaper.TrackFX_GetParam(track, fx, left)
  local function at(deg) return low + (deg + 90) / 180 * (high - low) end
  reaper.InsertEnvelopePoint(env, 0, at(-30), 1, 0, false, true)
  reaper.InsertEnvelopePoint(env, 1, at(80), 1, 0, false, true)
  reaper.Envelope_SortPoints(env)
  for _, t in ipairs({0.5, 1.05}) do
    local _, v = reaper.Envelope_Evaluate(env, t, @RATE@, 0)
    say("automation", t, v, select(2, reaper.TrackFX_FormatParamValue(track, fx, left, v)))
  end
  render("move1"); render("move2")
  say("room state", tostring(reaper.TrackFX_SetNamedConfigParm(track, fx, "clap_chunk", "@ROOM_STATE@")))
  render("room")
  reaper.TrackFX_SetNamedConfigParm(track, fx, "clap_chunk", "@SHOWN_STATE@")
  reaper.Main_SaveProjectEx(0, "@DIR@/saved.rpp", 0)
  reaper.Main_openProject("noprompt:@DIR@/saved.rpp")
end
local ok, problem = pcall(main)
local function track() return reaper.GetTrack(0, 0) end
local function show(how) return function() reaper.TrackFX_Show(track(), 0, how) end end
local function window() say("window", tostring(reaper.TrackFX_GetOpen(track(), 0))) end
local function dirty(when) return function() say("dirty", when, reaper.IsProjectDirty(0)) end end
local function save() reaper.Main_SaveProject(0, false) end
-- Clicks at a place in the plugin window, on the private screen of this test.
local function click(x, y)
  return function()
    os.execute("(w=$(xdotool search --name 'egui window' | head -n 1); xdotool mousemove --window $w "
      .. x .. " " .. y .. "; sleep 0.2; xdotool mousedown 1; sleep 0.1; xdotool mouseup 1) &")
  end
end
-- One step each second.
local wait = function() end
local steps = {
  wait, wait, dirty("opened"), show(3), wait, window, dirty("shown"),
  click(543, 30), wait, dirty("view"), save, dirty("saved"),
  click(1122, 672), wait, dirty("look"), save, dirty("saved"),
  click(230, 30), wait, dirty("list"), click(400, 150), wait, dirty("room"), save, dirty("saved"),
  function() reaper.TrackFX_SetNamedConfigParm(track(), 0, "clap_chunk", "@SHOWN_STATE@") end,
  show(2), wait, window, show(3), wait, window,
}
local i, due = 0, 0
local function next_step()
  if reaper.time_precise() < due then return reaper.defer(next_step) end
  i, due = i + 1, reaper.time_precise() + 1
  if not steps[i] then return say("done", "true") end
  steps[i]()
  reaper.defer(next_step)
end
if ok then next_step() else say("done", "false", tostring(problem)) end
"""

# Opens the window and says so four seconds later, if REAPER is still there.
WITHOUT_OPENGL = r"""
reaper.InsertTrackAtIndex(0, false)
local track = reaper.GetTrack(0, 0)
local fx = reaper.TrackFX_AddByName(track, "CLAP: Open Headstage", false, 1)
reaper.TrackFX_Show(track, fx, 3)
local due = reaper.time_precise() + 4
local function wait()
  if reaper.time_precise() < due then return reaper.defer(wait) end
  local out = io.open("@DIR@/log.txt", "w")
  out:write("done\t", tostring(fx >= 0), "\n")
  out:close()
end
wait()
"""

# Opens and closes the window eight times, and logs the memory of REAPER after each time.
AGAIN = r"""
reaper.InsertTrackAtIndex(0, false)
local track = reaper.GetTrack(0, 0)
local fx = reaper.TrackFX_AddByName(track, "CLAP: Open Headstage", false, 1)
local out = io.open("@DIR@/log.txt", "w")
local step, due = 0, 0
local function go_on()
  if reaper.time_precise() < due then return reaper.defer(go_on) end
  if step > 0 and step % 2 == 0 then
    for line in io.lines("/proc/self/status") do
      if line:find("VmRSS") then out:write("memory\t", line:match("%d+"), "\n") end
    end
  end
  if step == 16 then
    out:write("done\t", tostring(fx >= 0), "\n")
    return out:close()
  end
  reaper.TrackFX_Show(track, fx, step % 2 == 0 and 3 or 2)
  step, due = step + 1, reaper.time_precise() + 1
  reaper.defer(go_on)
end
go_on()
"""


def set_up_rooms(folder):
    """Makes a room at the rate of the project, and copies the user's own ones with the facts that
    come with this repo. Returns the made room and the file name of the one to show."""
    folder.mkdir()
    rng = np.random.default_rng(5)
    n = RATE // 4
    room = rng.standard_normal((4, n)) * 0.02 * np.exp(-np.arange(n) / RATE * 30)
    for path, (start, gain) in enumerate([(100, 0.8), (112, 0.3), (113, 0.25), (101, 0.7)]):
        room[path, :start] = 0
        room[path, start] += gain
    room = room.astype(np.float32)
    wavfile.write(folder / "made.wav", RATE, room.T)
    facts = {"name": "Made room", "width_m": 5.0, "depth_m": 6.0, "speaker_angle_deg": 30.0}
    (folder / "made.json").write_text(json.dumps(facts))
    own = sorted(rooms.REAL.glob("*.wav"))
    for path in own:
        shutil.copyfile(path, folder / path.name)
        info = ROOT / f"tools/room-info/{path.stem}.json"
        if info.exists():
            shutil.copyfile(info, folder / info.name)
    return room, own[0].name if own else "made.wav"


def run(folder, picture, shown):
    home, cfg = folder / "home", folder / "cfg"
    (home / ".clap").mkdir()
    cfg.mkdir()
    (home / ".clap/Open Headstage.clap").symlink_to(Path(clap.SO).resolve())
    (cfg / "reaper.ini").write_text(f"[REAPER]\nlinux_audio_mode=4\nsrate={RATE}\nSpls=512\nautosaveint=0\n")
    state = {
        "version": "0.1.0",
        "params": {"az_l": {"f32": -30.0}, "az_r": {"f32": 30.0}, "el_l": {"f32": 0.0}, "el_r": {"f32": 0.0}},
        "fields": {"sofa-path": json.dumps(clap.SOFA)},
    }
    p = clap.Plugin(clap.SO, RATE)
    full = p.save()
    p.close()
    full["params"].update(state["params"])
    full["fields"].update(state["fields"])

    def chunk(**fields):
        changed = full["fields"] | {key: json.dumps(value) for key, value in fields.items()}
        body = json.dumps(full | {"fields": changed}).encode()
        return base64.b64encode(struct.pack("<Q", len(body)) + body).decode()

    values = {
        "DIR": folder, "RATE": RATE, "FORMAT": FORMAT, "STATE": chunk(),
        "ROOM_STATE": chunk(room="made.wav"), "SHOWN_STATE": chunk(room=shown),
    }
    return start(folder, SCRIPT, values, picture)


def start(folder, text, values, picture=None, screen=""):
    """Runs a script in REAPER on a private screen, and returns what it logged."""
    home, cfg = folder / "home", folder / "cfg"
    for key, value in values.items():
        text = text.replace(f"@{key}@", str(value))
    (folder / "test.lua").write_text(text)
    log = folder / "log.txt"
    log.unlink(missing_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("PULSE", "PIPEWIRE", "WAYLAND", "DBUS", "XDG"))}
    env |= {"HOME": str(home), "XDG_RUNTIME_DIR": str(folder), "PULSE_SERVER": "unix:/nonexistent",
            "OPEN_HEADSTAGE_ROOMS": str(home / "rooms")}
    command = ["reaper", "-cfgfile", str(cfg / "reaper.ini"), "-nosplash", "-newinst", "-new", str(folder / "test.lua")]
    if picture:
        # The wait below ends when `picture` exists: it must be new and complete.
        picture.unlink(missing_ok=True)
        part = folder / "picture"
        command = ["sh", "-c", f"\"$@\" & sleep 45; import -window root 'png:{part}' && mv '{part}' '{picture}'; wait", "sh", *command]
    # REAPER shows its evaluation notice and stays open, so this stops the copy started here.
    with open(folder / "host.txt", "w") as said:
        host = subprocess.Popen(["xvfb-run", "-a", "-s", f"-screen 0 1400x1000x24{screen}", *command], env=env,
                                stdout=said, stderr=said, start_new_session=True)
    end = time.monotonic() + 90
    try:
        while time.monotonic() < end and host.poll() is None and not (log.exists() and "done" in log.read_text()):
            time.sleep(0.2)
        while picture and time.monotonic() < end and not picture.exists():
            time.sleep(0.2)
    finally:
        if host.poll() is None:
            os.killpg(host.pid, signal.SIGTERM)
        host.wait(20)
    return log.read_text() if log.exists() else "nothing"


def main():
    args = sys.argv[1:]
    picture = Path(args.pop(args.index("--picture") + 1)).resolve() if "--picture" in args else None
    args = [a for a in args if a != "--picture"]
    clap.SO = args[0] if args else clap.SO
    n = 2 * RATE
    x = np.zeros((n, 2), np.float32)
    left, right, late = RATE // 4, RATE // 2, RATE + RATE // 10
    x[left, 0] = x[right, 1] = x[late, 0] = 0.5
    with tempfile.TemporaryDirectory(prefix="headstage-reaper-") as tmp:
        folder = Path(tmp)
        wavfile.write(folder / "in.wav", RATE, x)
        (folder / "home").mkdir()
        room, shown = set_up_rooms(folder / "home/rooms")
        log = run(folder, picture, shown)
        print(log)
        assert "done\ttrue" in log and "rendered\tmove2" in log
        got = {}
        for name in ("still", "move1", "move2", "room"):
            rate, y = wavfile.read(folder / f"{name}.wav")
            assert rate == RATE
            got[name] = y.astype(np.float64).T
        said = (folder / "host.txt").read_text(errors="replace")
        again = start(folder, AGAIN, {"DIR": folder})
        no_opengl = start(folder, WITHOUT_OPENGL, {"DIR": folder}, screen=" -extension GLX")
        said_then = (folder / "host.txt").read_text(errors="replace")

    def check(label, y, at, azimuth):
        want = clap.reference(azimuth, 0)
        err = clap.residual_db(y[:, at : at + 1000], clap.pad(want, 1000))
        print(f"{label}: error {err:.1f} dB")
        assert err < -40, label

    check("left speaker, -30 degrees", got["still"], left, -30)
    check("right speaker, +30 degrees", got["still"], right, 30)
    check("left speaker before the move", got["move1"], left, -30)
    check("left speaker 0.1 s after moving to +80", got["move1"], late, 80)
    assert np.array_equal(got["move1"], got["move2"]), "two renders of one project differ"
    print("two renders of the moving speaker are identical")

    err = clap.residual_db(got["room"][:, :n], rooms.convolved(x.T, room))
    print(f"room chosen in the project: error {err:.1f} dB")
    assert err < -100, "room"
    states = [line.split("\t")[1] for line in log.splitlines() if line.startswith("window")]
    assert states == ["true", "false", "true"], f"window: {states}"
    assert "panicked" not in said, said
    print("the window opened, closed and opened again")

    marks = [line.split("\t")[1:] for line in log.splitlines() if line.startswith("dirty")]
    calm = {"opened", "shown", "saved", "list"}
    assert {when for when, _ in marks} == calm | {"view", "look", "room"}, marks
    for when, mark in marks:
        assert (float(mark) == 0) == (when in calm), f"project changed, {when}: {mark}"
    print("a view, a look and a room chosen in the window mark the project as changed")

    assert "done\ttrue" in again, again
    memory = [int(line.split("\t")[1]) / 1024 for line in again.splitlines() if line.startswith("memory")]
    # The first two openings load the OpenGL driver and fill its stores.
    growth = memory[-1] - memory[1]
    print(f"memory after each closing: {', '.join(f'{m:.0f}' for m in memory)} MB")
    assert len(memory) == 8 and growth < 100, f"{growth:.0f} MB more after six openings"

    assert no_opengl == "done\ttrue\n", f"without OpenGL: {no_opengl}\n{said_then}"
    assert "window cannot be opened" in said_then, said_then
    print("without OpenGL there is no window, and REAPER goes on\npassed")


if __name__ == "__main__":
    main()
