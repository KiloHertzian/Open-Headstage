"""Takes the dummy head's and the loudspeaker's colour out of three bright Surrey rooms.

    python3 tools/soften_rooms.py --surrey FOLDER --rooms FOLDER --out FOLDER

Needs Python 3 with numpy, scipy and h5py. Nothing is downloaded or overwritten.

--surrey  the files UniS_Room_<A|B|D>_BRIR_48k.sofa.
          https://github.com/IoSR-Surrey/RealRoomBRIRs
--rooms   the rooms Surrey-office, Surrey-classroom and Surrey-seminar made from them (.wav, .json)
--out     where the changed rooms go: a folder that does not hold them yet

The three rooms are 5 to 11 dB louder at 2 to 5 kHz than at 500 Hz. The sound that arrives before
the first reflection already has all of it, so it is not the room. About half is what the ears of
this head do to sound from the front. The rest is missing sound at 250 to 800 Hz, the same from all
directions, so it is the loudspeaker or the way it was measured.

One filter goes on all four paths of all three rooms, so the differences between the ears and all
timing stay as they are. It is the inverse of the mean power of the first 5 ms over all angles and
both ears, smoothed over a third of an octave, relative to 500 Hz to 2 kHz, 0 dB below 150 Hz, held
above 16 kHz, within -18 and +8 dB, with minimum phase and 1024 taps. The three TU Berlin rooms were
treated the same way. The loudness is matched afterwards.
"""

import argparse
import json
import math
import sys
from pathlib import Path

try:
    import h5py
    import numpy as np
    from scipy.io import wavfile
    from scipy.signal import fftconvolve, lfilter
except ImportError as error:
    sys.exit(f"{error}. Install numpy, scipy and h5py for Python 3 first.")

RATE = 48000
SIZE = 1 << 14
HZ = np.fft.rfftfreq(SIZE, 1 / RATE)
ROOMS = {"Surrey-office": "A", "Surrey-classroom": "B", "Surrey-seminar": "D"}
BANDS = [250, 315, 400, 500, 1000, 2000, 2700, 3500, 5000, 8000, 10000, 12500]
OLD_NOTE = "no equalisation"
NOTE = ("Equalised: one filter for the office, the classroom and the seminar room removes the mean "
        "colour of dummy head and loudspeaker, estimated from the first 5 ms over all directions. "
        "It is the same for both ears.")


def direct_power(folder, room):
    """Mean power of the direct sound over all angles and both ears."""
    path = folder / f"UniS_Room_{room}_BRIR_48k.sofa"
    if not path.is_file():
        sys.exit(f"There is no {path.name} in {folder}.")
    with h5py.File(path, "r") as file:
        if float(np.ravel(file["Data.SamplingRate"])[0]) != RATE:
            sys.exit(f"{path.name} is not at 48 kHz.")
        sound = np.asarray(file["Data.IR"][..., :6000], dtype=float)
    middle = (HZ >= 500) & (HZ <= 2000)
    total = 0
    for pair in sound:
        loud = np.abs(pair).max(0)
        start = max(0, int(np.argmax(loud > 0.1 * loud.max())) - 24)
        piece = pair[:, start : start + 24 + 5 * 48].copy()
        piece[:, -48:] *= np.linspace(1, 0, 48)
        power = (np.abs(np.fft.rfft(piece, SIZE)) ** 2).mean(0)
        # Every angle of these files has the same peak, not its real level.
        total = total + power / power[middle].mean()
    return total / len(sound)


def make_filter(power):
    smooth = np.array([
        power[(HZ >= f * 2 ** (-1 / 6)) & (HZ <= f * 2 ** (1 / 6))].mean() if f >= 20
        else power[1:8].mean() for f in HZ])
    gain = 10 * np.log10(smooth[(HZ >= 500) & (HZ <= 2000)].mean() / smooth)
    gain[HZ < 150] = 0
    gain[HZ > 16000] = gain[np.searchsorted(HZ, 16000)]
    gain = np.clip(gain, -18, 8)
    cepstrum = np.fft.irfft(gain * math.log(10) / 20, SIZE)
    cepstrum[1 : SIZE // 2] *= 2
    cepstrum[SIZE // 2 + 1 :] = 0
    taps = np.fft.irfft(np.exp(np.fft.rfft(cepstrum)), SIZE)[:1024]
    taps[-128:] *= np.linspace(1, 0, 128)
    return taps


def loudness(room):
    """Loudness of steady noise through the room, ITU-R BS.1770 without gating, as in make_rooms.py."""
    noise = np.random.default_rng(2).normal(0, 0.1, (4 * RATE, 2))
    out = np.stack([sum(fftconvolve(noise[:, s], room[:, 2 * s + e]) for s in (0, 1))
                    for e in (0, 1)], 1)[: len(noise)]
    out = lfilter([1.53512485958697, -2.69169618940638, 1.19839281085285],
                  [1, -1.69065929318241, 0.73248077421585], out, axis=0)
    out = lfilter([1, -2, 1], [1, -1.99004745483398, 0.99007225036621], out, axis=0)
    return 10 * math.log10((out**2).mean(0).sum())


def balance(room):
    """dB in third octaves of the whole room, relative to 500 Hz."""
    size = 1 << 16
    hz = np.fft.rfftfreq(size, 1 / RATE)
    power = (np.abs(np.fft.rfft(room, size, axis=0)) ** 2).sum(1)
    level = np.array([10 * np.log10(power[(hz > f / 2 ** (1 / 6)) & (hz < f * 2 ** (1 / 6))].mean())
                      for f in BANDS])
    return level - level[BANDS.index(500)]


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for option in ("--surrey", "--rooms", "--out"):
        parser.add_argument(option, type=Path, required=True)
    args = parser.parse_args()
    if any((args.out / f"{name}{end}").exists() for name in ROOMS for end in (".wav", ".json")):
        sys.exit(f"{args.out} already holds some of these rooms. Give another folder.")

    taps = make_filter(sum(direct_power(args.surrey, room) for room in ROOMS.values()) / len(ROOMS))
    response = 20 * np.log10(np.abs(np.fft.rfft(taps, SIZE)))
    print(f"{'dB at Hz':27}", *(f"{f:6}" for f in BANDS))
    print(f"{'the filter':27}", *(f"{np.interp(f, HZ, response):6.1f}" for f in BANDS))
    made = {}
    for name in ROOMS:
        rate, room = wavfile.read(args.rooms / f"{name}.wav")
        info = json.loads((args.rooms / f"{name}.json").read_text(encoding="utf-8"))
        if rate != RATE or room.ndim != 2 or room.shape[1] != 4 or room.dtype != np.float32:
            sys.exit(f"{name}.wav is not a room for two speakers at 48 kHz in 32-bit float.")
        if OLD_NOTE not in info.get("notes", ""):
            sys.exit(f"{name}.json does not say that the room is without equalisation.")
        new = fftconvolve(room.astype(float), taps[:, None], axes=0)[: len(room)]
        new *= 10 ** ((loudness(room.astype(float)) - loudness(new)) / 20)
        info["notes"] = info["notes"].replace(OLD_NOTE, "equalised") + " " + NOTE
        made[name] = new.astype(np.float32), info
        print(f"{name + ' before':27}", *(f"{v:6.1f}" for v in balance(room)))
        print(f"{name + ' after':27}", *(f"{v:6.1f}" for v in balance(new)))
    args.out.mkdir(parents=True, exist_ok=True)
    for name, (room, info) in made.items():
        wavfile.write(args.out / f"{name}.wav", RATE, room)
        (args.out / f"{name}.json").write_text(
            json.dumps(info, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
