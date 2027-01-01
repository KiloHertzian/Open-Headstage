"""A private PipeWire server, the app under test, and sample-aligned play/record.

Nothing here talks to the desktop's sound server: every process gets an
environment built from scratch, pointing at a temporary runtime directory.
"""

import ctypes
import json
import os
import queue
import secrets
import shutil
import signal
import subprocess
import tempfile
import threading
import time
import warnings

import numpy as np
from scipy.io import wavfile

warnings.filterwarnings("ignore", category=wavfile.WavFileWarning)  # libsndfile adds a PEAK chunk

SINK = "open_headstage_sink"
OUT = "open_headstage_output"
FILM_SINK = "open_headstage_films_sink"
FILM_OUT = "open_headstage_films_output"
OURS = {SINK, OUT, FILM_SINK, FILM_OUT}
FILM_CHANNELS = ("FL", "FR", "FC", "LFE", "RL", "RR", "SL", "SR")
HARDWARE = ("api.alsa", "api.bluez", "api.v4l2", "api.libcamera")


class Failure(AssertionError):
    pass


class Unsafe(RuntimeError):
    """Stops the whole run."""


def check(cond, message):
    if not cond:
        raise Failure(message)


def _die_with_parent():
    ctypes.CDLL(None).prctl(1, signal.SIGKILL)  # PR_SET_PDEATHSIG


PIPEWIRE_CONF = """
context.properties = {
    core.daemon = true
    core.name = pipewire-0
    headstage.test.token = "%(token)s"
    default.clock.rate = 48000
    default.clock.allowed-rates = [ 44100 48000 96000 ]
    default.clock.quantum = 1024
    default.clock.min-quantum = %(min_quantum)d
    default.clock.max-quantum = %(max_quantum)d
    settings.check-rate = true
}
context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-rt args = { nice.level = -11 } flags = [ ifexists nofail ] }
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-client-device }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
]
context.objects = [
    { factory = spa-node-factory
      args = { factory.name = support.node.driver node.name = Dummy-Driver
               node.group = pipewire.dummy priority.driver = 200000 } }
%(sinks)s
]
"""

SINK_PROPS = (
    "factory.name = support.null-audio-sink node.name = %s node.description = %s "
    "media.class = Audio/Sink object.linger = true audio.position = [ FL FR ] "
    "priority.session = %d priority.driver = %d"
)
# test_ref only carries the reference; it must never look like a good default.
SINKS = {"test_out": 2000, "test_out2": 1000, "test_ref": 10}

# No hardware monitor of any kind; nothing remembered between runs.
WIREPLUMBER_CONF = """
wireplumber.profiles = {
    policy = {
        hardware.audio = disabled
        hardware.bluetooth = disabled
        hardware.video-capture = disabled
        monitor.alsa = disabled
        monitor.alsa-midi = disabled
        monitor.bluez = disabled
        monitor.bluez-midi = disabled
        monitor.v4l2 = disabled
        monitor.libcamera = disabled
        support.reserve-device = disabled
        support.logind = disabled
        support.portal-permissionstore = disabled
        script.client.access-portal = disabled
        hooks.stream.state = %(memory)s
    }
}
"""


class Rig:
    def __init__(self, binary, memory=False, quantum=(1024, 1024), data_loops=None):
        """`memory`: the session manager restores volumes, as on a desktop.
        `quantum`: smallest and largest buffer the graph may use.
        `data_loops`: number of audio threads in each client."""
        self.binary = binary
        self.memory = memory
        self.quantum = quantum
        self.data_loops = data_loops
        self.procs = []
        self.apps = []
        self.count = 0
        self.dir = tempfile.mkdtemp(prefix="hs-")
        if len(self.dir) > 70:  # unix socket paths are short
            os.rmdir(self.dir)
            self.dir = tempfile.mkdtemp(prefix="hs-", dir="/tmp")
        paths = {k: os.path.join(self.dir, k) for k in ("run", "cfg", "data", "state", "cache", "home")}
        for path in paths.values():
            os.mkdir(path, 0o700)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "LANG": "C.UTF-8",
            "HOME": paths["home"],
            "XDG_RUNTIME_DIR": paths["run"],
            "PIPEWIRE_RUNTIME_DIR": paths["run"],
            "XDG_CONFIG_HOME": paths["cfg"],
            "XDG_DATA_HOME": paths["data"],
            "XDG_STATE_HOME": paths["state"],
            "XDG_CACHE_HOME": paths["cache"],
            "ALSA_CONFIG_PATH": "/dev/null",
            "PULSE_SERVER": "unix:/nonexistent",
            "DBUS_SESSION_BUS_ADDRESS": os.environ["DBUS_SESSION_BUS_ADDRESS"],
            # Where the program looks for Steam: never this machine's /proc.
            "HEADSTAGE_PROC": os.path.join(self.dir, "proc"),
        }
        os.mkdir(self.env["HEADSTAGE_PROC"])
        if "PYTHONUSERBASE" in os.environ:
            self.env["PYTHONUSERBASE"] = os.environ["PYTHONUSERBASE"]
        self.token = "t" + secrets.token_hex(8)  # pw-dump prints 12e34 as a number

    def path(self, name):
        return os.path.join(self.dir, name)

    # -- processes ---------------------------------------------------------

    def spawn(self, argv, log, env=None, **kw):
        err = open(self.path(log), "ab")
        kw.setdefault("stdout", err)
        kw.setdefault("stdin", subprocess.DEVNULL)
        proc = subprocess.Popen(argv, env=env or self.env, stderr=err, preexec_fn=_die_with_parent, **kw)
        err.close()
        self.procs.append(proc)
        return proc

    def run(self, *argv):
        r = subprocess.run(argv, env=self.env, capture_output=True, text=True, timeout=15)
        if r.returncode:
            raise Failure(f"{' '.join(argv)}: exit {r.returncode}: {r.stderr.strip()}")
        return r.stdout

    def __enter__(self):
        sinks = "\n".join(
            "    { factory = adapter args = { %s } }" % (SINK_PROPS % (n, n, p, p)) for n, p in SINKS.items()
        )
        with open(self.path("pipewire.conf"), "w") as f:
            low, high = self.quantum
            values = {"token": self.token, "sinks": sinks, "min_quantum": low, "max_quantum": high}
            f.write(PIPEWIRE_CONF % values)
        if self.data_loops:
            conf = os.path.join(self.env["XDG_CONFIG_HOME"], "pipewire", "client.conf.d")
            os.makedirs(conf)
            with open(os.path.join(conf, "99-test.conf"), "w") as f:
                f.write("context.properties = { context.num-data-loops = %d }\n" % self.data_loops)
        conf = os.path.join(self.env["XDG_CONFIG_HOME"], "wireplumber", "wireplumber.conf.d")
        os.makedirs(conf)
        with open(os.path.join(conf, "99-test.conf"), "w") as f:
            f.write(WIREPLUMBER_CONF % {"memory": "required" if self.memory else "disabled"})
        try:
            self.spawn(["pipewire", "-c", self.path("pipewire.conf")], "pipewire.log")
            self.wait_until(lambda: os.path.exists(self.path("run/pipewire-0")), 5, "private server socket")
            # The system bus would let the session manager reach bluetooth and logind.
            wp_env = dict(self.env, DBUS_SYSTEM_BUS_ADDRESS="unix:path=/nonexistent")
            self.spawn(["wireplumber", "-p", "policy"], "wireplumber.log", env=wp_env)
            self.wait_until(lambda: self.default_sink() == "test_out", 8, "session manager default = test_out")
            self.guard()
        except BaseException:
            self.__exit__(None, None, None)
            raise
        return self

    def __exit__(self, *exc):
        for proc in reversed(self.procs):
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(3)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
        if os.environ.get("HS_KEEP"):
            print(f"  kept {self.dir}")
        else:
            shutil.rmtree(self.dir, ignore_errors=True)

    def guard(self):
        """Refuses to go on unless this is our server, with no hardware in it."""
        dump = self.dump()
        cores = [o for o in dump if o["type"].endswith(":Core")]
        if not cores or cores[0]["info"]["props"].get("headstage.test.token") != self.token:
            raise Unsafe("not connected to the private test server")
        for o in dump:
            if not o["type"].endswith((":Node", ":Device")):
                continue
            props = (o.get("info") or {}).get("props") or {}
            name = str(props.get("node.name") or props.get("device.name") or "")
            api = str(props.get("factory.name", "")) + " " + str(props.get("device.api", ""))
            if name.startswith(("alsa", "bluez", "v4l2", "libcamera")) or any(h in api for h in HARDWARE):
                raise Unsafe(f"hardware node in the test server: {name}")

    def wait_until(self, cond, timeout, what):
        end = time.monotonic() + timeout
        while True:
            try:
                if cond():
                    return
            except (Failure, ValueError):
                pass
            if time.monotonic() > end:
                raise Failure(f"timed out after {timeout}s waiting for {what}")
            time.sleep(0.05)

    def start_process(self, pid, name):
        """A pretend process in the folder the program is told to search."""
        made = self.path(f"starting-{pid}")
        os.mkdir(made)
        uid = os.getuid()
        for file, text in (("comm", f"{name}\n"), ("status", f"Name:\t{name}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")):
            with open(os.path.join(made, file), "w") as f:
                f.write(text)
        os.rename(made, os.path.join(self.env["HEADSTAGE_PROC"], str(pid)))

    def end_process(self, pid):
        gone = self.path(f"ended-{pid}-{secrets.token_hex(4)}")
        os.rename(os.path.join(self.env["HEADSTAGE_PROC"], str(pid)), gone)

    # -- graph -------------------------------------------------------------

    def dump(self):
        for _ in range(3):  # pw-dump can emit a second array if the graph moves
            text = self.run("pw-dump", "--no-colors")
            try:
                return json.loads(text)
            except ValueError:
                time.sleep(0.1)
        raise Failure("pw-dump output is not one JSON document")

    def nodes(self, dump=None):
        out = {}
        for o in dump or self.dump():
            if o["type"].endswith(":Node"):
                out[o["info"]["props"].get("node.name")] = o
        return out

    def ports(self, node, direction, monitor=False):
        dump = self.dump()
        nodes = self.nodes(dump)
        if node not in nodes:
            return []
        found = []
        for o in dump:
            if not o["type"].endswith(":Port"):
                continue
            info = o["info"]
            props = info["props"]
            if props.get("node.id") != nodes[node]["id"] or info["direction"] != direction:
                continue
            if str(props.get("port.monitor", "false")).lower() != str(monitor).lower():
                continue
            found.append((int(props.get("port.id", 0)), o["id"]))
        return [pid for _, pid in sorted(found)]

    def wait_ports(self, node, direction, count, monitor=False, timeout=8):
        self.wait_until(
            lambda: len(self.ports(node, direction, monitor)) >= count, timeout, f"{count} {direction} ports on {node}"
        )
        return self.ports(node, direction, monitor)

    def link(self, out_port, in_port):
        r = subprocess.run(["pw-link", str(out_port), str(in_port)], env=self.env, capture_output=True, text=True)
        if r.returncode and "File exists" not in r.stderr:
            raise Failure(f"pw-link failed: {r.stderr.strip()}")

    def links(self):
        """Set of (from node name, to node name)."""
        dump = self.dump()
        names = {o["id"]: n for n, o in self.nodes(dump).items()}
        return {
            (names.get(o["info"]["output-node-id"]), names.get(o["info"]["input-node-id"]))
            for o in dump
            if o["type"].endswith(":Link")
        }

    def output_targets(self, output=OUT):
        return {to for frm, to in self.links() if frm == output}

    def wait_target(self, sink, timeout=6, output=OUT):
        try:
            self.wait_until(lambda: self.output_targets(output) == {sink}, timeout, "")
        except Failure:
            raise Failure(f"{output} should feed {sink}; it feeds {sorted(map(str, self.output_targets(output)))}")
        time.sleep(0.3)

    def metadata(self, which):
        for o in self.dump():
            if o["type"].endswith(":Metadata") and o.get("props", {}).get("metadata.name") == which:
                return {(e["subject"], e["key"]): e["value"] for e in o.get("metadata", [])}
        return {}

    def default_sink(self):
        value = self.metadata("default").get((0, "default.audio.sink"))
        return value.get("name") if isinstance(value, dict) else None

    def set_default(self, sink):
        self.run(
            "pw-metadata", "-n", "default", "0", "default.configured.audio.sink",
            json.dumps({"name": sink}), "Spa:String:JSON",
        )

    def force(self, key, value):
        """Sets clock.force-rate or clock.force-quantum of the private server."""
        self.run("pw-metadata", "-n", "settings", "0", f"clock.force-{key}", str(value))

    def volume(self, node):
        """Linear volume of a node's channels, as mixers see it."""
        for props in self.nodes()[node]["info"]["params"].get("Props", []):
            if props.get("channelVolumes"):
                return props["channelVolumes"]
        return []

    def destroy(self, node):
        self.run("pw-cli", "destroy", str(self.nodes()[node]["id"]))
        self.wait_until(lambda: node not in self.nodes(), 5, f"{node} to disappear")

    def create_sink(self, name):
        prio = SINKS[name]
        self.run("pw-cli", "create-node", "adapter", "{ %s }" % (SINK_PROPS % (name, name, prio, prio)))
        self.wait_ports(name, "input", 2)

    # -- app ---------------------------------------------------------------

    def app(self, *args, ready=True):
        app = App(self, list(args))
        self.apps.append(app)
        if ready:
            app.wait_ready()
        return app

    # -- audio -------------------------------------------------------------

    def play(self, stim, rate=48000, taps=("test_out",), target=SINK, events=(), lead=1.0, tail=0.6, heard=0.9):
        """Plays `stim` (N, 2) and records each sink monitor in `taps`, plus
        `ref`: the same player linked straight to the null sink test_ref, in the
        same graph. A lag of 0 against `ref` means no delay beyond a plain link.

        `events` are (seconds after the stimulus starts, callable).
        `target=None` lets the session manager send the player to the default.
        `heard` is the part of the stimulus that must reach `ref`.
        """
        self.count += 1
        tag = f"hs-{self.count}"
        full = np.zeros((int(lead * rate) + len(stim) + int(tail * rate), 2), np.float32)
        full[int(lead * rate) :][: len(stim)] = stim
        wavfile.write(self.path(f"{tag}-in.wav"), rate, full)

        names = ["ref", *taps]
        width = 2 * len(names)
        rec = self.spawn(
            [
                "pw-record", "--target", "0", "--rate", str(rate), "--format", "f32",
                "--channels", str(width), "--channel-map", ",".join(f"AUX{i}" for i in range(width)),
                "-P", '{ node.name = "%s-rec" }' % tag, self.path(f"{tag}-rec.wav"),
            ],
            "record.log",
        )
        rec_in = self.wait_ports(f"{tag}-rec", "input", width)
        for i, sink in enumerate(["test_ref", *taps]):
            for src, dst in zip(self.wait_ports(sink, "output", 2, monitor=True), rec_in[2 * i : 2 * i + 2]):
                self.link(src, dst)
        argv = ["pw-play", "-P", '{ node.name = "%s-play" }' % tag]
        if target is not None:
            argv += ["--target", "0"]
        player = self.spawn(argv + [self.path(f"{tag}-in.wav")], "play.log")
        outs = self.wait_ports(f"{tag}-play", "output", 2)
        for sink in ["test_ref"] + ([target] if target else []):
            for src, dst in zip(outs, self.wait_ports(sink, "input", 2)):
                self.link(src, dst)
        start = time.monotonic()
        for at, action in sorted(events, key=lambda e: e[0]):
            time.sleep(max(0.0, start + lead + at - time.monotonic()))
            action()
        try:
            player.wait(len(full) / rate + 15)
        except subprocess.TimeoutExpired:
            raise Failure("player never finished: the graph is not running")
        time.sleep(0.5)
        rec.send_signal(signal.SIGINT)
        rec.wait(10)
        got_rate, data = wavfile.read(self.path(f"{tag}-rec.wav"))
        check(got_rate == rate, f"recorded at {got_rate} Hz")
        data = data.astype(np.float64)
        result = {n: data[:, 2 * i : 2 * i + 2] for i, n in enumerate(names)}
        there = np.flatnonzero(np.abs(result["ref"]).max(axis=1) > 1e-4)
        check(len(there) > heard * np.count_nonzero(np.abs(stim).max(axis=1) > 1e-4), "harness: reference not recorded")
        result["on"], result["off"] = int(there[0]), int(there[-1]) + 1
        return result


    def play_film(self, stim, channels=FILM_CHANNELS, music=None, taps=("test_out",), events=(), lead=2.0, tail=1.2):
        """Plays `stim` (N, len(channels)) into the film output as a player does: the server
        links it by the names of its channels. `music` (N, 2) goes into the other output at
        the same time. Records each sink in `taps`, and in the same graph `ref`: what the
        player sent, as (N, 8) in the order of FILM_CHANNELS, and `music`, all at 48 kHz. As
        in `play` a lag of 0 against them means no delay beyond a plain link."""
        self.count += 1
        tag, rate = f"hs-{self.count}", 48000
        sounds = {"play": (FILM_SINK, channels, stim)}
        if music is not None:
            sounds["music"] = (SINK, FILM_CHANNELS[:2], music)
        if "test_film_ref" not in self.nodes():
            props = SINK_PROPS.replace("FL FR", " ".join(FILM_CHANNELS)) % ("test_film_ref", "test_film_ref", 5, 5)
            self.run("pw-cli", "create-node", "adapter", "{ %s }" % props)
        refs = {"play": ("test_film_ref", len(FILM_CHANNELS)), "music": ("test_ref", 2)}
        recorded = [(sink, 2) for sink in taps] + [refs[name] for name in sounds]
        width = sum(count for _, count in recorded)
        rec = self.spawn(
            [
                "pw-record", "--target", "0", "--rate", str(rate), "--format", "f32",
                "--channels", str(width), "--channel-map", ",".join(f"AUX{i}" for i in range(width)),
                "-P", '{ node.name = "%s-rec" }' % tag, self.path(f"{tag}-rec.wav"),
            ],
            "record.log",
        )
        rec_in = self.wait_ports(f"{tag}-rec", "input", width)
        free = iter(rec_in)
        for sink, count in recorded:
            for src in self.wait_ports(sink, "output", count, monitor=True):
                self.link(src, next(free))
        players = []
        for name, (sink, names, sound) in sounds.items():
            full = np.zeros((int((lead + tail) * rate) + len(sound), len(names)), np.float32)
            full[int(lead * rate) :][: len(sound)] = sound
            wavfile.write(self.path(f"{tag}-{name}.wav"), rate, full)
            argv = ["pw-play", "-P", '{ node.name = "%s-%s" }' % (tag, name), "--target", sink]
            argv += ["--channel-map", ",".join(names), self.path(f"{tag}-{name}.wav")]
            players.append(self.spawn(argv, "play.log"))
            ref, count = refs[name]
            # The server gives the player the channels of the output it plays into.
            for src, dst in zip(self.wait_ports(f"{tag}-{name}", "output", count), self.wait_ports(ref, "input", count)):
                self.link(src, dst)
        start = time.monotonic()
        for at, action in sorted(events, key=lambda e: e[0]):
            time.sleep(max(0.0, start + lead + at - time.monotonic()))
            action()
        for player in players:
            try:
                player.wait(len(stim) / rate + 20)
            except subprocess.TimeoutExpired:
                raise Failure("player never finished: the graph is not running")
        time.sleep(0.5)
        rec.send_signal(signal.SIGINT)
        rec.wait(10)
        data = wavfile.read(self.path(f"{tag}-rec.wav"))[1].astype(np.float64)
        parts = np.split(data, np.cumsum([count for _, count in recorded])[:-1], axis=1)
        result = dict(zip((*taps, "ref", "music"), parts))
        there = np.flatnonzero(np.abs(result["ref"]).max(axis=1) > 1e-4)
        check(len(there) > 0.9 * np.count_nonzero(np.abs(stim).max(axis=1) > 1e-4), "harness: reference not recorded")
        result["on"], result["off"] = int(there[0]), int(there[-1]) + 1
        return result


class App:
    """The program under test, driven over stdin in --no-window mode."""

    def __init__(self, rig, args):
        rig.guard()
        self.rig = rig
        rig.count += 1
        self.log = f"app-{rig.count}.log"
        self.proc = rig.spawn(
            [rig.binary, "--no-window", *args], self.log, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.lines = queue.Queue()
        self.thread = threading.Thread(target=self._read, daemon=True)
        self.thread.start()

    def _read(self):
        for line in self.proc.stdout:
            self.lines.put(line.decode("utf-8", "replace").strip())
        self.lines.put(None)

    def stderr(self):
        with open(self.rig.path(self.log), errors="replace") as f:
            return f.read()[-1500:]

    def reply(self, timeout=5):
        try:
            line = self.lines.get(timeout=timeout)
        except queue.Empty:
            raise Failure(f"no reply within {timeout}s; stderr: {self.stderr()}")
        check(line is not None, f"app exited (code {self.proc.poll()}); stderr: {self.stderr()}")
        try:
            value = json.loads(line)
        except ValueError:
            raise Failure(f"stdout line is not JSON: {line!r}")
        check(isinstance(value, dict), f"stdout line is not a JSON object: {line!r}")
        return value

    def leave(self):
        self.send("quit")
        self.proc.wait(5)
        self.rig.wait_until(lambda: not OURS & set(self.rig.nodes()), 3, "its nodes to disappear")

    def wait_ready(self):
        first = self.reply(timeout=15)
        check(first.get("event") == "ready", f"first line is not the ready event: {first}")
        return first

    def send(self, line):
        try:
            self.proc.stdin.write((line + "\n").encode())
            self.proc.stdin.flush()
        except (BrokenPipeError, ValueError):
            raise Failure(f"app is gone (code {self.proc.poll()}); stderr: {self.stderr()}")

    def cmd(self, line, ok=True):
        self.send(line)
        value = self.reply()
        if ok is not None:
            check(value.get("ok") is ok, f"{line!r} answered {value}")
        return value

    def status(self):
        return self.cmd("status")
