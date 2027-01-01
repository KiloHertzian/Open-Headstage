#!/usr/bin/env python3
"""Make short test films with 5.1 and 7.1 sound, and check a recording of them.

One tone per speaker plays in turn, then all tones together, so a recording
shows which channels a media player actually sends.
Usage: film_test.py make OUT_FOLDER
       film_test.py check RECORDING.wav LAYOUT   (LAYOUT, e.g. FL,FR,FC,LFE,BL,BR)
"""
import argparse
import os
import struct
import subprocess
import sys
import tempfile

import numpy as np

SR = 48000
PEAK = 0.1                        # tone peak level, -20 dBFS
FADE = int(0.020 * SR)            # 20 ms linear fade at tone edges
TONE_ORDER = ["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"]
FREQS = {"FL": 440, "FR": 554, "FC": 659, "LFE": 60,
         "BL": 880, "BR": 988, "SL": 1109, "SR": 1319}
ORDER = {"5.1": ["FL", "FR", "FC", "LFE", "BL", "BR"],
         "7.1": ["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"]}
MISSING_DB = -70.0                # below this everywhere: tone missing
NEAR_DB = 40.0                    # within this of the loudest: tone present
FLOOR_DB = -140.0                 # display floor for silence


def tone(freq, length):
    """Sine of PEAK with a 20 ms linear fade in and out."""
    sig = PEAK * np.sin(2 * np.pi * freq * np.arange(length) / SR)
    ramp = np.linspace(0.0, 1.0, FADE)
    sig[:FADE] *= ramp
    sig[-FADE:] *= ramp[::-1]
    return sig


def build_audio(layout):
    """Film sound: 1 s silence, per channel 1.5 s tone + 0.5 s silence,
    then all channels play their own tone together for 3 s."""
    chans = ORDER[layout]
    nch = len(chans)
    seg = int(1.5 * SR)
    total = int(SR) + nch * (seg + int(0.5 * SR)) + int(3 * SR)
    out = np.zeros((total, nch), dtype=np.float32)
    pos = SR
    for i, ch in enumerate(chans):
        out[pos:pos + seg, i] = tone(FREQS[ch], seg)
        pos += seg + int(0.5 * SR)
    for i, ch in enumerate(chans):
        out[pos:pos + int(3 * SR), i] += tone(FREQS[ch], int(3 * SR))
    return out


def ffmpeg_layout_option():
    """-ch_layout on ffmpeg 7 and later, -channel_layout before that."""
    try:
        text = subprocess.run(["ffmpeg", "-version"],
                              capture_output=True, text=True).stdout
    except OSError:
        sys.stderr.write("error: ffmpeg not found\n")
        sys.exit(1)
    for word in text.split()[:3]:
        word = word.lstrip("n")
        if word[:1].isdigit():
            return "-ch_layout" if int(word.split(".")[0]) >= 7 else "-channel_layout"
    return "-channel_layout"


def run_ffmpeg(args):
    """Run ffmpeg, print its own error text and exit 1 on failure."""
    proc = subprocess.run(args, capture_output=True, text=True)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        sys.exit(1)


def cmd_make(folder):
    os.makedirs(folder, exist_ok=True)
    layout_opt = ffmpeg_layout_option()
    jobs = [("5.1", "ac3", ["-c:a", "ac3", "-b:a", "640k"]),
            ("5.1", "flac", ["-c:a", "flac"]),
            ("7.1", "flac", ["-c:a", "flac"]),
            ("7.1", "pcm", ["-c:a", "pcm_s24le"])]
    with tempfile.TemporaryDirectory() as tmp:
        for layout, tag, acodec in jobs:
            chans = ORDER[layout]
            raw = os.path.join(tmp, layout + ".f32")
            build_audio(layout).tofile(raw)
            out = os.path.join(folder, "film-%s-%s.mkv" % (layout.replace(".", ""), tag))
            run_ffmpeg(["ffmpeg", "-y",
                        "-f", "f32le", "-ar", str(SR), "-ac", str(len(chans)),
                        layout_opt, layout, "-i", raw,
                        "-f", "lavfi", "-i", "color=c=black:s=640x360:r=24",
                        "-c:v", "libx264", "-preset", "veryfast",
                        "-pix_fmt", "yuv420p", "-shortest",
                        *acodec, out])
            print(out)


def read_wav(path):
    """Parse a WAV file by hand: PCM 16/24/32-bit or 32-bit float,
    WAVE_FORMAT_EXTENSIBLE included. Returns float array, channels last."""
    with open(path, "rb") as fh:
        blob = fh.read()
    if len(blob) < 12 or blob[:4] != b"RIFF" or blob[8:12] != b"WAVE":
        sys.stderr.write("error: not a RIFF/WAVE file\n")
        sys.exit(2)
    fmt = data = None
    pos = 12
    while pos + 8 <= len(blob):
        cid = blob[pos:pos + 4]
        size = int.from_bytes(blob[pos + 4:pos + 8], "little")
        body = blob[pos + 8:pos + 8 + size]
        if cid == b"fmt ":
            fmt = body
        elif cid == b"data":
            data = body[:size]
            break
        pos += 8 + size + (size % 2)
    if fmt is None or data is None:
        sys.stderr.write("error: missing fmt or data chunk\n")
        sys.exit(2)
    tag = int.from_bytes(fmt[0:2], "little")
    nch = int.from_bytes(fmt[2:4], "little")
    sr = int.from_bytes(fmt[4:8], "little")
    bits = int.from_bytes(fmt[14:16], "little")
    if tag == 0xFFFE:  # extensible: real tag sits in the subformat GUID
        tag = int.from_bytes(fmt[24:26], "little")
    if sr != SR:
        sys.stderr.write("error: sample rate %d, expected %d\n" % (sr, SR))
        sys.exit(2)
    if tag == 3:
        x = np.frombuffer(data, dtype="<f4")
    elif tag == 1:
        if bits == 16:
            x = np.frombuffer(data, dtype="<i2").astype(np.float64) / 32768.0
        elif bits == 32:
            x = np.frombuffer(data, dtype="<i4").astype(np.float64) / 2147483648.0
        elif bits == 24:
            u = np.frombuffer(data, dtype=np.uint8)
            n = len(u) // 3
            u = u[:n * 3].reshape(n, 3)
            u = np.concatenate([np.zeros((n, 1), np.uint8), u], axis=1)
            v = u.view("<i4").ravel() >> 8
            x = v.astype(np.float64) / 8388608.0
        else:
            sys.stderr.write("error: unsupported %d-bit PCM\n" % bits)
            sys.exit(2)
    else:
        sys.stderr.write("error: unsupported WAV format %d\n" % tag)
        sys.exit(2)
    return x[:len(x) // nch * nch].reshape(-1, nch)


def measure(data):
    """For every channel and tone: strongest peak dBFS over 0.5 s pieces.

    Each piece is correlated with sine and cosine of the tone under a Hann
    window; the window gain is divided out, so a steady sine of peak 0.1
    reads -20 dBFS.
    """
    n, nch = data.shape
    piece = int(0.5 * SR)
    npieces = max(1, n // piece)
    if n < npieces * piece:
        data = np.vstack([data, np.zeros((npieces * piece - n, nch))])
    win = np.hanning(piece)
    wsum = win.sum()
    t = np.arange(piece) / SR
    levels = np.zeros((nch, len(TONE_ORDER)))
    for j, name in enumerate(TONE_ORDER):
        s = np.sin(2 * np.pi * FREQS[name] * t)
        c = np.cos(2 * np.pi * FREQS[name] * t)
        for ch in range(nch):
            best = 0.0
            for k in range(npieces):
                x = data[k * piece:(k + 1) * piece, ch] * win
                amp = 2.0 * float(np.hypot(x @ s, x @ c)) / wsum
                if amp > best:
                    best = amp
            levels[ch, j] = best
    return levels


def cmd_check(recording, layout):
    names = [p.strip() for p in layout.split(",") if p.strip()]
    data = read_wav(recording)
    if len(names) != data.shape[1]:
        sys.stderr.write("error: %d layout names, recording has %d channels\n"
                         % (len(names), data.shape[1]))
        sys.exit(2)
    levels = measure(data)
    db = 20 * np.log10(np.maximum(levels, 10 ** (FLOOR_DB / 20)))
    print("channel".ljust(8) + "".join(t.rjust(6) for t in TONE_ORDER))
    for i, name in enumerate(names):
        print(name.ljust(8) + "".join("%6d" % round(v) for v in db[i]))
    ok = True
    for j, tone_name in enumerate(TONE_ORDER):
        col_db = db[:, j]
        if col_db.max() < MISSING_DB:
            print("%s: missing" % tone_name)
            continue
        hot = [names[i] for i in range(len(names))
               if col_db[i] >= col_db.max() - NEAR_DB]
        if tone_name in names and hot == [tone_name]:
            print("%s: only in %s" % (tone_name, tone_name))
        else:
            ok = False
            print("%s: in %s" % (tone_name, ", ".join(hot)))
    sys.exit(0 if ok else 1)


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p_make = sub.add_parser("make", help="write the four test films")
    p_make.add_argument("out_folder")
    p_check = sub.add_parser("check", help="measure a recording of the films")
    p_check.add_argument("recording", help="WAV recording, 16/24/32-bit or float")
    p_check.add_argument("layout", help="comma list of recorded channel names")
    args = ap.parse_args()
    if args.cmd == "make":
        cmd_make(args.out_folder)
    else:
        cmd_check(args.recording, args.layout)


if __name__ == "__main__":
    main()