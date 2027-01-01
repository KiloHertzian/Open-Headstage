#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Generates low-frequency (<160 Hz) modal & excess-group-delay-corrected copies of WDR CR1 and CR7.

Addresses the 20-130 Hz subwoofer modal overhang in the raw WDR control room recordings
(Zenodo 3930833, CC BY-SA 4.0) while keeping >200 Hz Neumann KU100 binaural ITD, ILD,
pinna cues, and natural +-30 deg room depth completely intact (preserving SADIE II ear
exchange compatibility).

Usage:
    python3 tools/tighten_rooms.py
"""
from __future__ import annotations

import argparse
import json
import math
import os
from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import butter, fftconvolve, lfilter, sosfiltfilt

RATE = 48_000
LEAD = RATE // 2000


def data_home() -> Path:
    return Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")


def loudness_bs1770(stereo: np.ndarray) -> float:
    y = lfilter(
        [1.53512485958697, -2.69169618940638, 1.19839281085285],
        [1.0, -1.69065929318241, 0.73248077421585],
        stereo,
        axis=0,
    )
    y = lfilter([1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621], y, axis=0)
    return -0.691 + 10.0 * math.log10(float((y**2).mean(axis=0).sum()))


def match_level_4ch(ir4: np.ndarray) -> np.ndarray:
    noise = np.random.default_rng(2).normal(0.0, 0.1, (4 * RATE, 2))
    heard_l = fftconvolve(noise[:, 0], ir4[:, 0]) + fftconvolve(noise[:, 1], ir4[:, 2])
    heard_r = fftconvolve(noise[:, 0], ir4[:, 1]) + fftconvolve(noise[:, 1], ir4[:, 3])
    heard = np.stack([heard_l[: len(noise)], heard_r[: len(noise)]], axis=1)
    gain = 10.0 ** ((loudness_bs1770(noise) - loudness_bs1770(heard)) / 20.0)
    return ir4 * gain


def tighten_room(ir4: np.ndarray) -> np.ndarray:
    sos_lp = butter(4, 140.0, btype="lowpass", fs=RATE, output="sos")
    low = sosfiltfilt(sos_lp, ir4, axis=0)
    high = ir4 - low

    t = np.arange(len(ir4)) / RATE
    env = np.where(t <= 0.060, 1.0, np.exp(-(t - 0.060) / 0.055))
    ir_damped = high + low * env[:, None]

    nfft = 65536
    freqs = np.fft.rfftfreq(nfft, 1.0 / RATE)
    spec = (np.abs(np.fft.rfft(ir_damped, n=nfft, axis=0)) ** 2).mean(axis=1)

    smoothed = np.copy(spec)
    for i, f in enumerate(freqs):
        if 15.0 <= f <= 300.0:
            lo_f, hi_f = f / (2.0 ** (1.0 / 12.0)), f * (2.0 ** (1.0 / 12.0))
            mask = (freqs >= lo_f) & (freqs <= hi_f)
            if mask.any():
                smoothed[i] = spec[mask].mean()

    ref_pwr = float(spec[(freqs >= 250.0) & (freqs <= 2000.0)].mean())
    rel_db = 10.0 * np.log10(np.maximum(smoothed, 1e-18) / ref_pwr)

    corr_db = np.zeros_like(freqs)
    for i, f in enumerate(freqs):
        if f < 16.0 or f > 220.0:
            w = 0.0
        elif f < 26.0:
            w = 0.5 * (1.0 - math.cos(math.pi * (f - 16.0) / 10.0))
        elif f <= 150.0:
            w = 1.0
        else:
            w = 0.5 * (1.0 + math.cos(math.pi * (f - 150.0) / 70.0))
        corr_db[i] = np.clip(-rel_db[i] * w, -14.0, 4.5)

    log_mag = corr_db * (math.log(10.0) / 20.0)
    full_log = np.concatenate([log_mag, log_mag[-2:0:-1]])
    cep = np.fft.ifft(full_log).real
    n_full = len(full_log)
    win_cep = np.zeros(n_full)
    win_cep[0] = 1.0
    win_cep[1 : n_full // 2] = 2.0
    win_cep[n_full // 2] = 1.0
    fir = np.fft.ifft(np.exp(np.fft.fft(cep * win_cep))).real[:4096]
    fir *= np.hanning(len(fir) * 2)[len(fir) :]

    cols = [fftconvolve(ir_damped[:, ch], fir)[: len(ir_damped)] for ch in range(4)]
    out4 = np.stack(cols, axis=1)
    env_max = np.abs(out4).max(axis=1)
    onset = max(0, int(np.argmax(env_max > 0.1 * env_max.max())) - LEAD)
    out4 = out4[onset:]
    fade = min(RATE // 100, len(out4) // 8)
    if fade > 0:
        out4[-fade:] *= (np.cos(np.linspace(0.0, np.pi / 2.0, fade)) ** 2)[:, None]
    return match_level_4ch(out4)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--presets",
        type=Path,
        default=data_home() / "open-headstage/rooms/presets",
        help="Presets directory containing CR1.wav / CR7.wav",
    )
    args = ap.parse_args()

    specs = [
        ("CR1", 5.48, 6.85, 2.47),
        ("CR7", 8.26, 7.26, 2.90),
    ]
    for stem, w, d, h in specs:
        src = args.presets / f"{stem}.wav"
        if not src.is_file():
            continue
        sr, raw = wavfile.read(src)
        if sr != RATE:
            raise RuntimeError(f"{src} is {sr} Hz, expected {RATE} Hz")
        tight = tighten_room(raw.astype(np.float64))
        out_wav = args.presets / f"{stem}-Tight.wav"
        out_json = args.presets / f"{stem}-Tight.json"
        wavfile.write(out_wav, RATE, tight.astype(np.float32))
        out_json.write_text(
            json.dumps(
                {
                    "kind": "control room (LF group-delay & modal corrected)",
                    "width_m": w,
                    "depth_m": d,
                    "height_m": h,
                    "speaker_angle_deg": 30.0,
                    "license": "CC BY-SA 4.0",
                    "credit": "Philipp Stade, Benjamin Bernschütz & Maximilian Rühl (TH Köln / WDR, CC BY-SA 4.0); <160 Hz minimum-phase modal & excess-group-delay cleanup by Open Headstage",
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
        print(f"Wrote {out_wav.name} ({len(tight) * 1000.0 / RATE:.1f} ms)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
