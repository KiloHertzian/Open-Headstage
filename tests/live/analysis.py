"""Stimuli, made-up room presets and the measurements. No PipeWire here.

Responses are arrays of shape (4, taps) in the preset file's channel order:
left speaker to left ear, left to right ear, right to left ear, right to right.
"""

import numpy as np
from scipy import signal
from scipy.io import wavfile

PATHS = ("left speaker to left ear", "left speaker to right ear", "right speaker to left ear", "right speaker to right ear")


def write_preset(path, irs, rate=48000, dtype=np.float32):
    data = np.asarray(irs).T
    if dtype == np.int16:
        data = np.round(data * 32767)
    wavfile.write(path, rate, data.astype(dtype))
    return path


def deltas(*taps):
    """One (delay, gain) per path; None for a silent path."""
    n = 1 + max(t[0] for t in taps if t)
    irs = np.zeros((4, n))
    for i, t in enumerate(taps):
        if t:
            irs[i, t[0]] = t[1]
    return irs


def room(n=12000, seed=7):
    """Four unlike responses: a swapped ear, side or file order is audible."""
    rng = np.random.default_rng(seed)
    irs = np.zeros((4, n))
    for i, (delay, gain) in enumerate(((3, 0.45), (41, 0.22), (67, 0.18), (11, 0.38))):
        tail = rng.standard_normal(n) * np.exp(-np.arange(n) / (n / (5 + i)))
        tail[: delay + 30] = 0
        irs[i] = tail * (0.4 * gain / np.linalg.norm(tail))
        irs[i, delay] = gain
    return irs


def bandpass_room(rate):
    """Band-limited paths with long, unlike delays, designed at `rate`."""
    ms = rate // 1000
    paths = ((400, 3000, 20, 0.5), (1000, 5000, 33, 0.3), (600, 2000, 41, 0.25), (2000, 6000, 57, 0.45))
    irs = np.zeros((4, 57 * ms + 8 * ms + 1))
    for i, (lo, hi, delay, gain) in enumerate(paths):
        taps = signal.firwin(8 * ms + 1, (lo, hi), pass_zero=False, fs=rate) * gain
        irs[i, delay * ms : delay * ms + len(taps)] = taps
    return irs


def noise(seconds, rate=48000, seed=1, rms=0.08):
    rng = np.random.default_rng(seed)
    x = np.clip(rng.standard_normal((int(seconds * rate), 2)) * rms, -4 * rms, 4 * rms)
    return x.astype(np.float32)


def sine(seconds, freq, amp=0.3, rate=48000, ramp=0.2):
    t = np.arange(int(seconds * rate)) / rate
    x = amp * np.sin(2 * np.pi * freq * t)
    n = int(ramp * rate)
    env = np.ones_like(x)
    env[:n] = 0.5 - 0.5 * np.cos(np.pi * np.arange(n) / n)
    env[-n:] = env[:n][::-1]
    return np.column_stack([x * env, x * env]).astype(np.float32)


def convolve(x, irs):
    """What the engine should render for input x (N, 2), same length."""
    ll, lr, rl, rr = irs
    n = len(x)
    left = signal.oaconvolve(x[:, 0], ll)[:n] + signal.oaconvolve(x[:, 1], rl)[:n]
    right = signal.oaconvolve(x[:, 0], lr)[:n] + signal.oaconvolve(x[:, 1], rr)[:n]
    return np.column_stack([left, right])


def shift(x, lag):
    """x delayed by `lag` samples (advanced if negative), same length."""
    out = np.zeros_like(x)
    if lag >= 0:
        out[lag:] = x[: len(x) - lag]
    else:
        out[:lag] = x[-lag:]
    return out


def best_lag(out, want, maxlag=8192):
    """The lag for which out[n] is closest to want[n - lag]."""
    n = min(len(out), 10 * 96000)
    corr = sum(signal.correlate(out[:n, c], want[:n, c], mode="full", method="fft") for c in range(out.shape[1]))
    mid = n - 1
    window = corr[mid - maxlag : mid + maxlag + 1]
    return int(np.argmax(window)) - maxlag


def err_db(got, want):
    num = np.sum((got - want) ** 2)
    den = np.sum(want**2)
    if den == 0:
        return np.inf
    return float(10 * np.log10(num / den + 1e-20))


def aligned(out, want, maxlag=8192):
    """(lag, error in dB) of `out` against `want` at the best lag."""
    lag = best_lag(out, want, maxlag)
    return lag, err_db(out, shift(want, lag))


def aligned_fine(out, want, maxlag=8192):
    """Like `aligned`, to a twentieth of a sample: a rate converter may legally
    leave a fraction of a sample behind."""
    coarse = best_lag(out, want, maxlag)
    pad = len(want) + 64
    spectrum = np.fft.rfft(want, pad, axis=0)
    turns = -2j * np.pi * np.fft.rfftfreq(pad)[:, None]
    best = (np.inf, coarse)
    for lag in coarse + np.arange(-1.0, 1.001, 0.05):
        moved = np.fft.irfft(spectrum * np.exp(turns * lag), pad, axis=0)[: len(want)]
        inner = slice(int(abs(lag)) + 1, len(want) - int(abs(lag)) - 1)
        best = min(best, (err_db(out[inner], moved[inner]), float(lag)))
    return best[1], best[0]


def level_db(x):
    return float(10 * np.log10(np.mean(x**2) + 1e-20))


def lowpass(x, rate):
    taps = signal.firwin(511, 18000, fs=rate)
    return signal.oaconvolve(x, taps[:, None], mode="full", axes=0)[255 : 255 + len(x)]


def max_step(x):
    """Largest jump between neighbouring samples, and where."""
    d = np.abs(np.diff(x, axis=0)).max(axis=1)
    at = int(np.argmax(d))
    return float(d[at]), at


def quietest(x, window):
    """Lowest RMS over any stretch of `window` samples, and where."""
    power = np.mean(x**2, axis=1)
    sums = np.cumsum(np.concatenate([[0.0], power]))
    rms = np.sqrt(np.maximum(sums[window:] - sums[:-window], 0) / window)
    at = int(np.argmin(rms))
    return float(rms[at]), at


# -- the level the output must have --------------------------------------------
# Written here from ITU-R BS.1770 and the contract, not taken from the program.

HEADROOM = 10 ** (-7 / 20)
CEILING = 10 ** (-1 / 20)

# The two K-weighting stages as BS.1770 prints them, for 48 kHz.
K_WEIGHTING = (
    ((1.53512485958697, -2.69169618940638, 1.19839281085285), (1.0, -1.69065929318241, 0.73248077421585)),
    ((1.0, -2.0, 1.0), (1.0, -1.99004745483398, 0.99007225036621)),
)


def limiter_delay(rate):
    """The look-ahead of the limiter, 1.5 ms: the only delay the program may add."""
    return int(round(rate * 0.0015))


def k_power(freqs):
    """Power gain of the K-weighting from 20 Hz to 20 kHz, nothing outside."""
    out = np.zeros_like(freqs)
    band = (freqs >= 20) & (freqs <= 20000)
    gain = np.ones(np.count_nonzero(band))
    for b, a in K_WEIGHTING:
        gain *= np.abs(signal.freqz(b, a, worN=freqs[band], fs=48000)[1]) ** 2
    out[band] = gain
    return out


def loudness_gain(irs, rate=48000):
    """How much louder than the original a room plays K-weighted pink noise:
    both ears summed, the mean of "same in both channels" and "unrelated"."""
    n = 1 << 20
    freqs = np.fft.rfftfreq(n, 1 / rate)
    weight = k_power(freqs) / np.maximum(freqs, 1)
    ll, lr, rl, rr = (np.fft.rfft(h, n) for h in irs)
    room = sum(np.abs(a) ** 2 + np.abs(b) ** 2 + np.real(a * np.conj(b)) for a, b in ((ll, rl), (lr, rr)))
    return float(np.sqrt(np.sum(weight * room) / np.sum(weight * 2)))


def loudness_db(x, rate=48000):
    """K-weighted level of a stereo stretch, both ears summed, 20 Hz to 20 kHz."""
    spectrum = np.fft.rfft(x, axis=0)
    weight = k_power(np.fft.rfftfreq(len(x), 1 / rate))
    return float(10 * np.log10(2 * np.sum(weight[:, None] * np.abs(spectrum) ** 2) / len(x) ** 2 + 1e-20))


def pink(seconds, rate=48000, seed=1, rms=0.08):
    """Pink noise from 20 Hz to 20 kHz, the two channels half alike: the mean
    of "same in both channels" and "unrelated"."""
    rng = np.random.default_rng(seed)
    n = int(seconds * rate)
    freqs = np.fft.rfftfreq(n, 1 / rate)
    shape = np.where((freqs >= 20) & (freqs <= 20000), 1 / np.sqrt(np.maximum(freqs, 20)), 0)
    parts = np.fft.irfft(np.fft.rfft(rng.standard_normal((3, n))) * shape, n)
    parts /= parts.std(axis=1, keepdims=True)
    x = np.stack([parts[0] + parts[1], parts[0] + parts[2]], axis=1) * (rms / np.sqrt(2))
    return x.astype(np.float32)


def rendered(x, irs=None, rate=48000, volume_db=0.0):
    """What must come out for input x while the limiter has nothing to do:
    volume x headroom x (the room at the original's loudness, or the original),
    the limiter's delay late."""
    y = x.astype(np.float64) if irs is None else convolve(x, irs) / loudness_gain(irs, rate)
    return shift(y * HEADROOM * 10 ** (volume_db / 20), limiter_delay(rate))


# -- films ---------------------------------------------------------------------
# Sound comes as (N, 8) in the order FL FR FC LFE RL RR SL SR. A film room is an
# array (14, taps) in the order of its file: FL FR FC SL SR BL BR, each to the
# left ear and then to the right.

FILM_SPEAKERS = (0, 1, 2, 6, 7, 4, 5)  # where each speaker of a room is in the sound
BASS = 10 ** (4 / 20)  # what the bass channel gets, in each of the two front speakers
HALF = np.sqrt(0.5)
MIXED_DOWN = np.array([[1, 0], [0, 1], [HALF, HALF], [HALF, 0], [0, HALF], [HALF, 0], [0, HALF]])


def film_room(n=9000, seed=17):
    """Fourteen unlike responses."""
    rng = np.random.default_rng(seed)
    irs = np.zeros((14, n))
    for i in range(14):
        delay, gain = 5 + 13 * ((5 * i) % 14), 0.15 + 0.025 * ((9 * i) % 14)
        tail = rng.standard_normal(n) * np.exp(-np.arange(n) / (n / 6))
        tail[: delay + 30] = 0
        irs[i] = tail * (0.4 * gain / np.linalg.norm(tail))
        irs[i, delay] = gain
    return irs


def film_loudness_gain(irs, rate=48000):
    """How much louder than the film mixed down the room plays K-weighted pink noise from
    all seven speakers: left and right partners half alike, the rest unrelated."""
    n = 1 << 20
    freqs = np.fft.rfftfreq(n, 1 / rate)
    weight = k_power(freqs) / np.maximum(freqs, 1)
    alike = np.eye(7)
    for a, b in ((0, 1), (3, 4), (5, 6)):
        alike[a, b] = alike[b, a] = 0.5
    paths = np.fft.rfft(irs, n, axis=1).reshape(7, 2, -1)
    room = sum(np.einsum("ik,ij,jk->k", p, alike, p.conj()).real for p in (paths[:, 0], paths[:, 1]))
    plain = sum(m @ alike @ m for m in MIXED_DOWN.T)
    return float(np.sqrt(np.sum(weight * room) / np.sum(weight * plain)))


def film_rendered(x, irs=None, rate=48000, volume_db=0.0):
    """Like `rendered` for a film: in the room, or mixed down without its bass channel."""
    sound = x.astype(np.float64)
    speakers = sound[:, FILM_SPEAKERS]
    if irs is None:
        y = speakers @ MIXED_DOWN
    else:
        speakers[:, :2] += BASS * sound[:, 3:4]
        ears = (sum(signal.oaconvolve(speakers[:, s], irs[2 * s + e])[: len(x)] for s in range(7)) for e in (0, 1))
        y = np.column_stack(list(ears)) / film_loudness_gain(irs, rate)
    return shift(y * HEADROOM * 10 ** (volume_db / 20), limiter_delay(rate))


def fit(got, want):
    """(gain in dB, what is left in dB) of `got` against `want` at its best gain."""
    k = float(np.sum(got * want) / max(np.sum(want**2), 1e-30))
    return float(20 * np.log10(max(abs(k), 1e-10))), err_db(got, k * want)


def peak_db(x):
    return float(20 * np.log10(np.abs(x).max() + 1e-10))


def distortion(x, freq, rate=48000):
    """Everything that is not the tone, against the tone, as a fraction."""
    t = 2 * np.pi * freq * np.arange(len(x)) / rate
    basis = np.column_stack([np.sin(t), np.cos(t), np.ones_like(t)])
    worst = 0.0
    for ear in range(x.shape[1]):
        coef = np.linalg.lstsq(basis, x[:, ear], rcond=None)[0]
        tone = basis[:, :2] @ coef[:2]
        worst = max(worst, float(np.sqrt(np.mean((x[:, ear] - basis @ coef) ** 2) / np.mean(tone**2))))
    return worst


def control_room(rate=48000, seed=5):
    """A made-up response shaped like a measured control room: a strong direct
    sound, a weaker and later one at the other ear, a few early reflections and
    a tail that has died after a quarter of a second. Like such a room it plays
    music about 3 dB louder than the original."""
    rng = np.random.default_rng(seed)
    n = int(0.3 * rate)
    t = np.arange(n) / rate
    irs = np.zeros((4, n))
    for i, cross in enumerate((False, True, True, False)):
        start = 45 if cross else 30
        direct = signal.firwin(33, 6000 if cross else 16000, fs=rate) * (0.2 if cross else 1.0)
        irs[i, start - 16 : start + 17] += direct
        for ms, gain in ((2.3, 0.3), (5.1, -0.22), (9.7, 0.18), (14.0, -0.14), (21.0, 0.1)):
            at = start + int((ms + 0.4 * i) * rate / 1000)
            irs[i, at - 16 : at + 17] += direct * gain / 2
        tail = rng.standard_normal(n) * np.exp(-t * 6.9 / 0.25)
        tail = signal.lfilter([0.3], [1, -0.7], tail)
        tail[: start + rate // 200] = 0
        irs[i] += tail * ((0.12 if cross else 0.2) / np.linalg.norm(tail))
    return irs * (10 ** (2.9 / 20) / loudness_gain(irs, rate))


def music(seconds, rate=48000, seed=3):
    """Loud dense programme: peak -0.2 dBFS, RMS about -7 dBFS."""
    rng = np.random.default_rng(seed)
    n = int(seconds * rate)
    t = np.arange(n) / rate
    freqs = np.fft.rfftfreq(n, 1 / rate)
    p = np.fft.irfft(np.fft.rfft(rng.standard_normal((2, n))) / np.sqrt(np.maximum(freqs, 30)), n)
    p /= p.std()
    kick = np.sin(2 * np.pi * 55 * t) * np.exp(-((t % 0.5) / 0.12))
    tones = (110, 138.6, 164.8, 220, 440, 554, 659)
    chord = sum(np.sin(2 * np.pi * f * t + i) for i, f in enumerate(tones)) / len(tones)
    mid = 0.12 * p[0] + 0.45 * kick + 0.4 * chord
    side = 0.05 * p[1]
    x = np.stack([mid + side, mid - side], axis=1)
    x = np.tanh(3 * x / np.abs(x).max())
    x *= 10 ** (-0.2 / 20) / np.abs(x).max()
    ramp = np.minimum(1, np.minimum(np.arange(n), np.arange(n)[::-1]) / (0.01 * rate))
    return (x * ramp[:, None]).astype(np.float32)
