#!/usr/bin/env python3
"""Offline check of the app's rendered sound against numpy. Plays nothing.

check_render.py <folder of room files> <render example binary> <scratch folder>
"""

import struct
import subprocess
import sys
from pathlib import Path

import numpy as np

RATE = 48_000
HEADROOM = np.float32(10 ** (-7 / 20))
DELAY = 72  # frames, the limiter's look-ahead
LEAD = 1000  # silence first, past the fade-in


def read_room(path):
    data = path.read_bytes()
    at = 12
    while at + 8 <= len(data):
        size = struct.unpack("<I", data[at + 4 : at + 8])[0]
        if data[at : at + 4] == b"data":
            return np.frombuffer(data[at + 8 : at + 8 + size], "<f4").reshape(-1, 4).astype(float)
        at += 8 + size + (size & 1)
    raise ValueError(f"{path}: no data")


def k_weight(x):
    """ITU-R BS.1770 pre-filter, applied in the frequency domain (48 kHz coefficients)."""
    n = 2 * len(x)
    z = np.exp(-2j * np.pi * np.fft.rfftfreq(n))
    h = 1
    for b, a in (
        ((1.53512485958697, -2.69169618940638, 1.19839281085285), (1, -1.69065929318241, 0.73248077421585)),
        ((1.0, -2.0, 1.0), (1, -1.99004745483398, 0.99007225036621)),
    ):
        h = h * np.polyval(b[::-1], z) / np.polyval(a[::-1], z)
    return np.fft.irfft(np.fft.rfft(x, n, axis=0) * h[:, None], n, axis=0)[: len(x)]


def match_gain(room):
    # The engine's size (src/dsp/level.rs): never shorter than the room.
    size = max(65536, 1 << (len(room) - 1).bit_length())
    spectrum = np.fft.rfft(room, size, axis=0)
    ll, lr, rl, rr = spectrum.T
    z = np.exp(-2j * np.pi * np.arange(size // 2 + 1) / size)
    k = 1
    for b, a in (
        ((1.53512485958697, -2.69169618940638, 1.19839281085285), (1, -1.69065929318241, 0.73248077421585)),
        ((1.0, -2.0, 1.0), (1, -1.99004745483398, 0.99007225036621)),
    ):
        k = k * np.abs(np.polyval(b[::-1], z) / np.polyval(a[::-1], z)) ** 2
    first, last = int(np.ceil(20 * size / RATE)), int(20_000 * size / RATE)
    bins = np.arange(first, last + 1)
    weight = k[bins] / bins
    same = np.abs(ll + rl) ** 2 + np.abs(lr + rr) ** 2
    apart = sum(np.abs(p) ** 2 for p in (ll, lr, rl, rr))
    return np.sqrt(2 * weight.sum() / (weight * (same[bins] + apart[bins]) / 2).sum())


def convolve(x, h):
    n = 1 << int(np.ceil(np.log2(len(x) + len(h))))
    return np.fft.irfft(np.fft.rfft(x, n) * np.fft.rfft(h, n), n)[: len(x)]


def late(x):
    """`x` as it leaves the limiter when nothing is over the ceiling."""
    return np.concatenate([np.zeros((DELAY, 2)), x[:-DELAY]])


def pink(n, seed):
    spectrum = np.fft.rfft(np.random.default_rng(seed).standard_normal(n))
    spectrum[1:] /= np.sqrt(np.arange(1, len(spectrum)))
    spectrum[: int(20 * n / RATE)] = 0
    x = np.fft.irfft(spectrum, n)
    return x * 0.08 / x.std()


def db(x):
    return 10 * np.log10(x)


def main():
    rooms, render, scratch = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
    scratch.mkdir(parents=True, exist_ok=True)
    n = RATE * 6
    left, right = pink(n, 1), pink(n, 2)
    side = pink(n, 3)
    material = {
        "unrelated": np.stack([left, right], 1),
        "same": np.stack([left, left], 1),
        "mixed": np.stack([left + 0.5 * side, left - 0.5 * side], 1) / np.sqrt(1.25),
    }
    failed = False
    for name, stereo in material.items():
        x = np.vstack([np.zeros((LEAD, 2)), stereo]).astype("<f4")
        x.tofile(scratch / "in.f32")

        def run(room, mode):
            subprocess.run([render, str(room), mode, scratch / "in.f32", scratch / "out.f32"], check=True)
            return np.fromfile(scratch / "out.f32", "<f4").reshape(-1, 2).astype(float)

        dry = late(x.astype(float) * HEADROOM)
        for path in [None, *sorted(rooms.glob("*.wav"))]:
            label = path.stem if path else "No room"
            if path:
                room = read_room(path)
                ll, lr, rl, rr = (room * match_gain(room)).astype(np.float32).astype(float).T
                want = np.stack(
                    [convolve(dry[:, 0], ll) + convolve(dry[:, 1], rl), convolve(dry[:, 0], lr) + convolve(dry[:, 1], rr)], 1
                )
                # Delaying the input or the output is the same to a convolution.
            else:
                want = dry
            got = run(path or "-", "room")
            error = db(np.sum((got - want) ** 2) / np.sum(want**2))
            bypass = run(path or "-", "bypass")
            bypass_error = db(np.sum((bypass - dry) ** 2) / np.sum(dry**2))
            tail = slice(LEAD + RATE, None)
            loudness = db(np.mean(k_weight(got)[tail] ** 2) / np.mean(k_weight(bypass)[tail] ** 2))
            ok = error < -100 and bypass_error < -100 and abs(loudness) < 1
            failed |= not ok
            print(
                f"{name:9} {label:10} room error {error:7.1f} dB  bypass error {bypass_error:7.1f} dB"
                f"  room minus bypass {loudness:+.2f} LU  peak {np.abs(got).max():.3f}  {'ok' if ok else 'FAIL'}"
            )
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
