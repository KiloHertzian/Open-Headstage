"""Compares a PROBE recording of the app with the noise that the test source
plays (see testsource/). Used by check_capture.py; needs numpy."""

import numpy as np

RATE = 48000
BLOCK = 4096
STEP = 31000  # between two stretches; the app changes its speed every 24000 frames
FINE = 32


def noise(rate=RATE, channels=2):
    """The two second loop of Source.kt, at 48 kHz and FINE times that."""
    out = np.empty(rate * 2 * channels)
    state = 1
    for i in range(len(out)):
        state = (state * 1664525 + 1013904223) & 0xFFFFFFFF
        out[i] = 0.25 * (np.float32(state) / np.float32(2147483648.0) - 1)
    out = out.reshape(-1, channels)
    out[1:] += out[:-1].copy()
    return [upsample(out[:, c % channels], 2 * RATE * FINE) for c in (0, 1)]


def upsample(x, length):
    return np.fft.irfft(np.fft.rfft(x), length) * (length / len(x))


def align(got, fine):
    """Fits a gain, a position and a slightly different speed, as the app bends
    the rate a little to follow the output's clock. Returns the position in the
    loop in frames, the gain in dB, and what is left after the fit, in dB below
    the sound; all below 16 kHz."""
    best = fit(got, fine, None)
    # The search for the speed can miss when it is far from 1: the app bends it
    # by up to 0.3 %.
    for speed in (0.997, 0.998, 0.999, 1.001, 1.002, 1.003):
        if best[2] < -60:
            break
        best = min(best, fit(got, fine, speed), key=lambda f: f[2])
    return best


def fit(got, fine, speed):
    n = len(got)
    loop = fine[::FINE]

    def find(part):
        padded = np.concatenate([part, np.zeros(len(loop) - len(part))])
        return int(np.argmax(np.fft.irfft(np.fft.rfft(loop) * np.conj(np.fft.rfft(padded)), len(loop))))

    def expected(where, speed):
        at = (where + speed * np.arange(n)) * FINE
        whole = np.floor(at).astype(int)
        a, b = fine[whole % len(fine)], fine[(whole + 1) % len(fine)]
        return a + (b - a) * (at - whole)

    where = find(got[: n // 4])
    later = find(got[-(n // 4) :])
    speed = speed or 1 + ((later - where - (n - n // 4) + RATE) % (2 * RATE) - RATE) / (n - n // 4)
    window = np.hanning(n)
    for _ in range(12):
        y = expected(where, speed)
        slope = (expected(where + 0.05, speed) - expected(where - 0.05, speed)) / 0.1
        parts = np.stack([y, slope, slope * np.arange(n)], 1) * window[:, None]
        (gain, shift, bend), *_ = np.linalg.lstsq(parts, got * window, rcond=None)
        where, speed = where + np.clip(shift / gain, -1, 1), speed + np.clip(bend / gain, -1e-3, 1e-3)
    keep = np.fft.rfftfreq(n, 1 / RATE) < 16000
    x, y = (np.fft.rfft(v * window)[keep] for v in (got, expected(where, speed)))
    gain = np.vdot(y, x).real / np.vdot(y, y).real
    rest = np.sum(np.abs(x - gain * y) ** 2) / np.sum(np.abs(x) ** 2)
    return where, 20 * np.log10(abs(gain) + 1e-12), 10 * np.log10(rest + 1e-15)


def report(samples, times, starts, loop):
    """For each stretch: gain and residue of input left, input right and output
    left, and how much later than the original the ear hears it, in ms."""
    frames, heard = times[:, 0], times[:, 1]
    # Frames against time is a straight line; the fit removes the jitter.
    slope, base = np.polyfit(frames - frames[0], heard - heard[0], 1)
    rows = []
    for at in range(RATE // 2, len(samples) - BLOCK, STEP):
        block = samples[at : at + BLOCK].astype(float)
        where, gain, rest = align(block[:, 0], loop[0])
        _, right, right_rest = align(block[:, 1], loop[1])
        _, out, out_rest = align(block[:, 2], loop[0])
        ear = heard[0] + base + slope * (at - frames[0])
        late = (ear - np.median(starts) - where * 1e9 / RATE) / 1e6 % 2000
        rows.append((gain, rest, right, right_rest, out, out_rest, late))
    return np.array(rows)
