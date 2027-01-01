"""A minimal offline CLAP host: loads the built plugin the way a DAW does, without audio hardware."""

import ctypes as C
import json
import struct

import numpy as np


class Version(C.Structure):
    _fields_ = [("major", C.c_uint32), ("minor", C.c_uint32), ("revision", C.c_uint32)]


class Entry(C.Structure):
    _fields_ = [
        ("version", Version),
        ("init", C.CFUNCTYPE(C.c_bool, C.c_char_p)),
        ("deinit", C.CFUNCTYPE(None)),
        ("get_factory", C.CFUNCTYPE(C.c_void_p, C.c_char_p)),
    ]


class Descriptor(C.Structure):
    _fields_ = [("version", Version), ("id", C.c_char_p), ("name", C.c_char_p)]


class Factory(C.Structure):
    _fields_ = [
        ("count", C.CFUNCTYPE(C.c_uint32, C.c_void_p)),
        ("descriptor", C.CFUNCTYPE(C.POINTER(Descriptor), C.c_void_p, C.c_uint32)),
        ("create", C.CFUNCTYPE(C.c_void_p, C.c_void_p, C.c_void_p, C.c_char_p)),
    ]


HOST_EXT = C.CFUNCTYPE(C.c_void_p, C.c_void_p, C.c_char_p)
HOST_CB = C.CFUNCTYPE(None, C.c_void_p)


class HostStruct(C.Structure):
    _fields_ = [
        ("version", Version),
        ("data", C.c_void_p),
        ("name", C.c_char_p),
        ("vendor", C.c_char_p),
        ("url", C.c_char_p),
        ("host_version", C.c_char_p),
        ("get_extension", HOST_EXT),
        ("request_restart", HOST_CB),
        ("request_process", HOST_CB),
        ("request_callback", HOST_CB),
    ]


class PluginStruct(C.Structure):
    _fields_ = [
        ("desc", C.c_void_p),
        ("data", C.c_void_p),
        ("init", C.CFUNCTYPE(C.c_bool, C.c_void_p)),
        ("destroy", C.CFUNCTYPE(None, C.c_void_p)),
        ("activate", C.CFUNCTYPE(C.c_bool, C.c_void_p, C.c_double, C.c_uint32, C.c_uint32)),
        ("deactivate", C.CFUNCTYPE(None, C.c_void_p)),
        ("start_processing", C.CFUNCTYPE(C.c_bool, C.c_void_p)),
        ("stop_processing", C.CFUNCTYPE(None, C.c_void_p)),
        ("reset", C.CFUNCTYPE(None, C.c_void_p)),
        ("process", C.CFUNCTYPE(C.c_int32, C.c_void_p, C.c_void_p)),
        ("get_extension", C.CFUNCTYPE(C.c_void_p, C.c_void_p, C.c_char_p)),
        ("on_main_thread", C.CFUNCTYPE(None, C.c_void_p)),
    ]


class AudioBuffer(C.Structure):
    _fields_ = [
        ("data32", C.POINTER(C.POINTER(C.c_float))),
        ("data64", C.c_void_p),
        ("channels", C.c_uint32),
        ("latency", C.c_uint32),
        ("constant_mask", C.c_uint64),
    ]


class EventHeader(C.Structure):
    _fields_ = [
        ("size", C.c_uint32),
        ("time", C.c_uint32),
        ("space", C.c_uint16),
        ("type", C.c_uint16),
        ("flags", C.c_uint32),
    ]


class ParamEvent(C.Structure):
    _fields_ = [
        ("header", EventHeader),
        ("param_id", C.c_uint32),
        ("cookie", C.c_void_p),
        ("note_id", C.c_int32),
        ("port", C.c_int16),
        ("channel", C.c_int16),
        ("key", C.c_int16),
        ("value", C.c_double),
    ]


EV_SIZE = C.CFUNCTYPE(C.c_uint32, C.c_void_p)
EV_GET = C.CFUNCTYPE(C.c_void_p, C.c_void_p, C.c_uint32)
EV_PUSH = C.CFUNCTYPE(C.c_bool, C.c_void_p, C.c_void_p)


class InEvents(C.Structure):
    _fields_ = [("ctx", C.c_void_p), ("size", EV_SIZE), ("get", EV_GET)]


class OutEvents(C.Structure):
    _fields_ = [("ctx", C.c_void_p), ("push", EV_PUSH)]


class Process(C.Structure):
    _fields_ = [
        ("steady_time", C.c_int64),
        ("frames", C.c_uint32),
        ("transport", C.c_void_p),
        ("inputs", C.POINTER(AudioBuffer)),
        ("outputs", C.POINTER(AudioBuffer)),
        ("n_in", C.c_uint32),
        ("n_out", C.c_uint32),
        ("in_events", C.POINTER(InEvents)),
        ("out_events", C.POINTER(OutEvents)),
    ]


class ParamInfo(C.Structure):
    _fields_ = [
        ("id", C.c_uint32),
        ("flags", C.c_uint32),
        ("cookie", C.c_void_p),
        ("name", C.c_char * 256),
        ("module", C.c_char * 1024),
        ("min", C.c_double),
        ("max", C.c_double),
        ("default", C.c_double),
    ]


class ParamsExt(C.Structure):
    _fields_ = [
        ("count", C.CFUNCTYPE(C.c_uint32, C.c_void_p)),
        ("info", C.CFUNCTYPE(C.c_bool, C.c_void_p, C.c_uint32, C.POINTER(ParamInfo))),
    ]


STREAM = C.CFUNCTYPE(C.c_int64, C.c_void_p, C.c_void_p, C.c_uint64)


class Stream(C.Structure):
    _fields_ = [("ctx", C.c_void_p), ("io", STREAM)]


class StateExt(C.Structure):
    _fields_ = [
        ("save", C.CFUNCTYPE(C.c_bool, C.c_void_p, C.POINTER(Stream))),
        ("load", C.CFUNCTYPE(C.c_bool, C.c_void_p, C.POINTER(Stream))),
    ]


class LatencyExt(C.Structure):
    _fields_ = [("get", C.CFUNCTYPE(C.c_uint32, C.c_void_p))]


_ENTRIES = {}


def _entry(path):
    if path not in _ENTRIES:
        lib = C.CDLL(path)
        entry = Entry.in_dll(lib, "clap_entry")
        assert entry.init(path.encode())
        _ENTRIES[path] = (lib, entry)
    return _ENTRIES[path][1]


class Plugin:
    """One plugin instance. Angles and gains go in as plain values through `set`."""

    def __init__(self, path, rate=48000, max_block=1024, state=None):
        entry = _entry(path)
        fptr = entry.get_factory(b"clap.plugin-factory")
        factory = C.cast(fptr, C.POINTER(Factory)).contents
        self.id = factory.descriptor(fptr, 0).contents.id
        self._callback_wanted = False
        self._cbs = (
            HOST_EXT(lambda h, i: None),
            HOST_CB(lambda h: None),
            HOST_CB(lambda h: None),
            HOST_CB(self._want_callback),
        )
        self._host = HostStruct(
            Version(1, 2, 2), None, b"acceptance", b"", b"", b"1", *self._cbs
        )
        self.ptr = factory.create(fptr, C.addressof(self._host), self.id)
        self.p = C.cast(self.ptr, C.POINTER(PluginStruct)).contents
        assert self.p.init(self.ptr)
        self.max_block = max_block
        self.params = self._read_params()
        self._size = EV_SIZE(lambda _: len(self._events))
        self._get = EV_GET(lambda _, i: C.addressof(self._events[i]))
        self._push = EV_PUSH(lambda *_: True)
        self._events = []
        self._in_ev = InEvents(None, self._size, self._get)
        self._out_ev = OutEvents(None, self._push)
        self.active = False
        if state is not None:
            self.load(state)
        self.activate(rate)

    def _want_callback(self, _):
        self._callback_wanted = True

    def pump(self):
        if self._callback_wanted:
            self._callback_wanted = False
            self.p.on_main_thread(self.ptr)

    def _ext(self, name, kind):
        ptr = self.p.get_extension(self.ptr, name)
        assert ptr, name
        return C.cast(ptr, C.POINTER(kind)).contents

    def _read_params(self):
        ext, out = self._ext(b"clap.params", ParamsExt), {}
        for i in range(ext.count(self.ptr)):
            info = ParamInfo()
            assert ext.info(self.ptr, i, C.byref(info))
            out[(info.module.decode(), info.name.decode())] = (info.id, info.min, info.max)
        return out

    def activate(self, rate):
        assert self.p.activate(self.ptr, float(rate), 1, self.max_block)
        assert self.p.start_processing(self.ptr)
        self.active = True

    def deactivate(self):
        if self.active:
            self.p.stop_processing(self.ptr)
            self.p.deactivate(self.ptr)
            self.active = False

    def close(self):
        self.deactivate()
        self.p.destroy(self.ptr)

    def reset(self):
        self.p.reset(self.ptr)

    def latency(self):
        return self._ext(b"clap.latency", LatencyExt).get(self.ptr)

    def save(self):
        chunks = []

        def write(_, buf, n):
            chunks.append(C.string_at(buf, n))
            return n

        stream = Stream(None, STREAM(write))
        assert self._ext(b"clap.state", StateExt).save(self.ptr, C.byref(stream))
        return json.loads(b"".join(chunks)[8:])

    def load(self, changes):
        """Loads the current state with `changes`: {"params": {...}, "fields": {...}} (plain values)."""
        state = self.save()
        state["params"].update(changes.get("params", {}))
        for key, value in changes.get("fields", {}).items():
            state["fields"][key] = json.dumps(value)
        body = json.dumps(state).encode()
        data, at = struct.pack("<Q", len(body)) + body, [0]

        def read(_, buf, n):
            part = data[at[0] : at[0] + n]
            C.memmove(buf, part, len(part))
            at[0] += len(part)
            return len(part)

        stream = Stream(None, STREAM(read))
        assert self._ext(b"clap.state", StateExt).load(self.ptr, C.byref(stream))
        self.pump()

    def event(self, name, fraction, time=0, module=""):
        """A parameter event; `fraction` runs from 0 to 1 over the parameter's range."""
        pid, lo, hi = self.params[(module, name)]
        header = EventHeader(C.sizeof(ParamEvent), time, 0, 5, 0)
        return ParamEvent(header, pid, None, -1, -1, -1, -1, lo + fraction * (hi - lo))

    def block(self, x, events=(), in_place=False):
        """Runs one host block. `x` is (2, frames). Returns (2, frames)."""
        n = x.shape[1]
        assert n <= self.max_block
        src = np.ascontiguousarray(x, dtype=np.float32).copy()
        dst = src if in_place else np.full((2, max(n, 1)), 7.0, dtype=np.float32)
        fp = C.POINTER(C.c_float)
        ins = (fp * 2)(*[src[c].ctypes.data_as(fp) for c in range(2)])
        outs = (fp * 2)(*[dst[c].ctypes.data_as(fp) for c in range(2)])
        a = AudioBuffer(C.cast(ins, C.POINTER(fp)), None, 2, 0, 0)
        b = AudioBuffer(C.cast(outs, C.POINTER(fp)), None, 2, 0, 0)
        self._events = list(events)
        proc = Process(
            -1, n, None, C.pointer(a), C.pointer(b), 1, 1,
            C.pointer(self._in_ev), C.pointer(self._out_ev),
        )
        status = self.p.process(self.ptr, C.addressof(proc))
        assert status != 0, "process returned an error"
        self.pump()
        return dst[:, :n].copy()

    def run(self, x, blocks=512, in_place=False):
        """Runs all of `x`. `blocks` is a size, or a list of sizes used in turn."""
        sizes = [blocks] if isinstance(blocks, int) else blocks
        out, at, i = [], 0, 0
        while at < x.shape[1]:
            n = min(sizes[i % len(sizes)], x.shape[1] - at)
            out.append(self.block(x[:, at : at + n], in_place=in_place))
            at += n
            i += 1
        return np.concatenate(out, axis=1)
