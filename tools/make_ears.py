"""Makes the ears of crates/headstage-ears from published measurements.

    python3 tools/make_ears.py --sadie FOLDER --surrey FOLDER [--count 6] [--out FILE]

Needs Python 3 with numpy, scipy and h5py. Nothing is downloaded. FOLDER holds:

--sadie   the files <subject>_48K_24bit_256tap_FIR_SOFA.sofa of the SADIE II database, in any
          subfolder, for the dummy heads D1 (KU100) and D2 (KEMAR) and for the people H4 to H20.
          https://www.york.ac.uk/sadie-project/database.html
--surrey  the files UniS_Room_<A|B|C|D>_BRIR_48k.sofa.
          https://github.com/IoSR-Surrey/RealRoomBRIRs

What is stored for each head is what its outer ear does to sound from one direction at ear height,
compared with its own average over all directions, in dB on a scale of 1/12 octave steps, smoothed
over a third of an octave; and the time between the two ears. The left and the right ear are
averaged as mirror images, so that nobody's lopsided ears pull a centred voice to one side.

The Surrey rooms were measured with a Cortex Mk.2, for which there is no free set of ear
measurements. Its side comes from the first 5 ms of the Surrey recordings, before the first
reflection, with the loudspeaker standing at 19 angles in front. The average over those angles takes
the loudspeaker out. Two things are borrowed from the mean of the 18 SADIE heads. One is the level at
200 to 400 Hz at each angle, where heads hardly differ: the source scaled every angle to the same
peak. The other is the difference between an average over the front and one over all directions.

The people offered are the ones that differ most from each other: of all groups of --count people,
the one whose two most similar members are the furthest apart. See `apart`.

The tool prints the choice, how far apart the ears are and how well the Surrey rooms agree.
"""

import argparse
import hashlib
import itertools
import struct
import sys
from pathlib import Path

try:
    import h5py
    import numpy as np
    from scipy.signal import butter, correlate, resample_poly, sosfiltfilt
    from scipy.spatial import cKDTree
except ImportError as error:
    sys.exit(f"{error}. Install numpy, scipy and h5py for Python 3 first.")

RATE = 48000
SIZE = 8192
HZ = np.fft.rfftfreq(SIZE, 1 / RATE)
# 200 Hz to 16 kHz.
GRID = 200 * 2 ** (np.arange(77) / 12)
# Direction from the ear's own side: +90 straight into the ear, -90 at the other ear, 0 in front.
SIDES = np.arange(-170, 181, 10)
TURNS = np.arange(0, 181, 10)
FRONT = np.abs(SIDES) <= 90
STEP = 0.25  # dB for one unit of the file
MISSING = -128
MAGIC = b"OHEARS1\0"
DUMMIES = ("D1", "D2")
PEOPLE = tuple(f"H{n}" for n in range(4, 21) if n != 16)
SADIE_LICENCE = "Licensed under the Apache License, Version 2.0"
# One unit of `apart`: a barely heard difference of tone in dB, or of time in microseconds.
DB, MICROSECONDS = 1.0, 20.0


def smooth(power):
    """Power on GRID, averaged over a third of an octave."""
    bands = [(HZ >= f * 2 ** (-1 / 6)) & (HZ <= f * 2 ** (1 / 6)) for f in GRID]
    return np.stack([power[..., band].mean(-1) for band in bands], -1)


def between_ears(pair):
    """How much later sound below 1.5 kHz reaches the right ear, in microseconds."""
    band = butter(2, [200, 1500], "bandpass", fs=RATE, output="sos")
    low = sosfiltfilt(band, np.pad(pair, ((0, 0), (400, 400))))
    left, right = resample_poly(low, 16, 1, axis=1)
    match = correlate(right, left)
    zero, reach = len(left) - 1, 16 * 48
    return (int(np.argmax(match[zero - reach : zero + reach + 1])) - reach) / 16 / RATE * 1e6


def turn(angle):
    return (angle + 180) % 360 - 180


def mirrored(power, time):
    """Joins both ears of a ring given as functions of the azimuth, left positive."""
    ears = np.stack([
        10 * np.log10(power(side)[0]) / 2 + 10 * np.log10(power(turn(-side))[1]) / 2
        for side in SIDES if power(side) is not None])
    times = np.array([(time(t) - time(turn(-t))) / 2 for t in TURNS if time(t) is not None])
    return ears, times


def sadie(folder, name):
    """(dB on SIDES x GRID against the mean over all directions, microseconds on TURNS)."""
    path = find(folder, f"{name}_48K_24bit_256tap_FIR_SOFA.sofa")
    with h5py.File(path, "r") as file:
        licence = file.attrs["License"]
        licence = licence.decode() if isinstance(licence, bytes) else str(licence)
        if SADIE_LICENCE not in licence or "University of York" not in licence:
            sys.exit(f"{path.name} does not carry the expected licence: {licence}")
        if float(np.ravel(file["Data.SamplingRate"])[0]) != RATE or np.any(file["Data.Delay"]):
            sys.exit(f"{path.name} is not at 48 kHz without delays.")
        place = np.asarray(file["SourcePosition"])
        sound = np.asarray(file["Data.IR"], dtype=float)
    power = np.abs(np.fft.rfft(sound, SIZE)) ** 2

    # Each measured direction counts as much as the part of the sphere it is nearest to.
    azimuth, height = np.radians(place[:, 0]), np.radians(place[:, 1])
    points = np.stack(
        [np.cos(height) * np.cos(azimuth), np.cos(height) * np.sin(azimuth), np.sin(height)], 1)
    n = 40000
    z = 1 - (2 * np.arange(n) + 1) / n
    around = np.pi * (1 + 5**0.5) * np.arange(n)
    even = np.stack([np.sqrt(1 - z * z) * np.cos(around), np.sqrt(1 - z * z) * np.sin(around), z], 1)
    weight = np.bincount(cKDTree(points).query(even)[1], minlength=len(points)) / n
    diffuse = smooth(np.einsum("d,def->ef", weight, power))

    level = np.flatnonzero(np.abs(place[:, 1]) < 0.1)
    ring = turn(place[level, 0])
    order = np.argsort(ring)
    ring, level = ring[order], level[order]
    gap = np.diff(np.append(ring, ring[0] + 360)).max()
    if gap > 11:
        sys.exit(f"{path.name} has a gap of {gap} degrees at ear height.")
    curves = 10 * np.log10(smooth(power[level]) / diffuse)
    times = np.array([between_ears(sound[i]) for i in level])
    three = np.concatenate([ring - 360, ring, ring + 360])

    def at(values, angle):
        i = int(np.clip(np.searchsorted(three, angle), 1, len(three) - 1))
        part = (angle - three[i - 1]) / (three[i] - three[i - 1])
        return values[(i - 1) % len(ring)] * (1 - part) + values[i % len(ring)] * part

    return mirrored(lambda a: 10 ** (at(curves, a) / 10), lambda t: at(times, t)), path


def low_level(ears, sides, angle):
    """The level of both ears together at 200 to 400 Hz for a source at an angle, in dB."""
    rows = [int(np.flatnonzero(sides == side)[0]) for side in (angle, -angle)]
    return float(ears[rows][:, GRID <= 400].mean())


def surrey(folder, room, people):
    """The same in front of the listener, against the mean over the front. `people` is the mean of
    the heads measured in all directions."""
    path = find(folder, f"UniS_Room_{room}_BRIR_48k.sofa")
    with h5py.File(path, "r") as file:
        if float(np.ravel(file["Data.SamplingRate"])[0]) != RATE:
            sys.exit(f"{path.name} is not at 48 kHz.")
        # These files count the azimuth clockwise.
        ring = turn(-np.asarray(file["SourcePosition"])[:, 0])
        sound = np.asarray(file["Data.IR"][..., :6000], dtype=float)
    heard = {}
    for angle in SIDES[FRONT]:
        i = int(np.argmin(np.abs(ring - angle)))
        if abs(ring[i] - angle) > 0.1:
            sys.exit(f"{path.name} has no loudspeaker at {angle} degrees.")
        # 5 ms from the first arrival. The first reflection is 8.7 ms behind or later.
        loud = np.abs(sound[i]).max(0)
        start = max(0, int(np.argmax(loud > 0.1 * loud.max())) - 24)
        piece = sound[i, :, start : start + 24 + 5 * 48].copy()
        piece[:, -48:] *= np.cos(np.linspace(0, np.pi / 2, 48)) ** 2
        power = smooth(np.abs(np.fft.rfft(piece, SIZE)) ** 2)
        # Every angle of these files has the same peak, so its real level is lost.
        low = 10 * np.log10(power[:, GRID <= 400]).mean()
        power *= 10 ** ((low_level(people, SIDES, angle) - low) / 10)
        heard[int(angle)] = power, between_ears(piece)
    ears, times = mirrored(
        lambda a: heard[int(a)][0] if int(a) in heard else None,
        lambda t: heard[int(t)][1] if int(t) in heard else None)
    return (ears - front_mean(ears), times), path


def front_mean(ears):
    return 10 * np.log10((10 ** (ears / 10)).mean(0))


def find(folder, name):
    found = sorted(folder.rglob(name))
    if not found:
        sys.exit(f"There is no {name} in {folder}.")
    return found[0]


def apart(a, b):
    """How different two people's ears are for a pair of speakers at 30 degrees: the root mean
    square difference in dB over 500 Hz to 16 kHz and both ears, joined with the difference of the
    time between the ears, 20 microseconds counting as much as 1 dB."""
    rows = [int(np.flatnonzero(SIDES == side)[0]) for side in (30, -30)]
    tone = np.sqrt(np.mean((a[0][rows][:, GRID >= 500] - b[0][rows][:, GRID >= 500]) ** 2))
    time = a[1][3] - b[1][3]
    return float(np.hypot(tone / DB, time / MICROSECONDS))


def choose(heads, count):
    far = np.array([[apart(heads[a], heads[b]) for b in PEOPLE] for a in PEOPLE])

    def nearest(group):
        pairs = sorted(far[a, b] for a, b in itertools.combinations(group, 2))
        return pairs

    groups = itertools.combinations(range(len(PEOPLE)), count)
    best = max(groups, key=nearest)
    return [PEOPLE[i] for i in best], nearest(best)


def record(name, ears, times):
    stored = np.full((len(SIDES), len(GRID)), MISSING, dtype=np.int8)
    full = len(ears) == len(SIDES)
    stored[slice(None) if full else FRONT] = np.clip(np.round(ears / STEP), -127, 127)
    late = np.full(len(TURNS), -32768, dtype="<i2")
    late[: len(times)] = np.round(times)
    return name.encode().ljust(8, b"\0") + late.tobytes() + stored.tobytes()


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--sadie", type=Path, required=True)
    parser.add_argument("--surrey", type=Path, required=True)
    parser.add_argument("--count", type=int, default=6, choices=(6, 7, 8))
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent.parent
                        / "crates/headstage-ears/data/ears.bin")
    args = parser.parse_args()

    heads, files = {}, []
    for name in DUMMIES + PEOPLE:
        heads[name], path = sadie(args.sadie, name)
        files.append(path)

    offsets = np.array([front_mean(ears[FRONT]) for ears, _ in heads.values()])
    people = np.mean([ears for ears, _ in heads.values()], 0)
    rooms = []
    for room in "ABCD":
        found, path = surrey(args.surrey, room, people)
        rooms.append(found)
        files.append(path)
    curves = np.array([ears for ears, _ in rooms])
    times = np.array([time for _, time in rooms])
    cortex = curves.mean(0) + offsets.mean(0), times.mean(0)
    rows = [int(np.flatnonzero(SIDES[FRONT] == side)[0]) for side in (30, -30)]
    print("Cortex Mk.2 from four rooms. Standard deviation between the rooms at 30 degrees: "
          f"{curves.std(0, ddof=1)[rows].mean():.1f} dB on average, "
          f"{times.std(0, ddof=1)[3]:.0f} us. Front mean against the mean of all directions: "
          f"standard deviation between the 18 heads {offsets.std(0, ddof=1).mean():.1f} dB.")

    for count in (6, 7, 8):
        group, pairs = choose(heads, count)
        print(f"{count} people: {' '.join(group)}; nearest two {pairs[0]:.2f} apart")
    everyone = [apart(heads[a], heads[b]) for a, b in itertools.combinations(PEOPLE, 2)]
    print(f"All 16 people: nearest two {min(everyone):.2f} apart, median {np.median(everyone):.2f}")
    chosen, _ = choose(heads, args.count)
    # From the ones most like the KU100 to the ones least like it.
    chosen.sort(key=lambda name: apart(heads[name], heads["D1"]))
    for name in ("D2", *chosen):
        ears, late = heads[name]
        print(f"{name:4} from the KU100: {apart(heads[name], heads['D1']):.1f}; "
              f"time between the ears at 30 degrees {late[3]:.0f} us")
    print(f"D1 {heads['D1'][1][3]:.0f} us, Cortex Mk.2 {cortex[1][3]:.0f} us")

    # The same detour with the KU100 and KEMAR, whose real curves are known, says what it costs.
    for name in DUMMIES:
        others = np.mean([front_mean(heads[n][0][FRONT]) for n in heads if n != name], 0)
        ears = heads[name][0][FRONT]
        error = (ears - front_mean(ears) + others - ears)[0]
        print(f"{name} by way of the front: off by {np.sqrt(np.mean(error**2)):.1f} dB (rms), "
              f"at most {np.abs(error).max():.1f} dB")

    out = MAGIC + struct.pack("<4B", 3 + len(chosen), len(GRID), len(SIDES), len(TURNS))
    out += record("D1", *heads["D1"]) + record("D2", *heads["D2"]) + record("CORTEX", *cortex)
    for name in chosen:
        out += record(name, *heads[name])
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_bytes(out)
    print(f"{args.out.name}: {len(out)} bytes. Made from (SHA-256):")
    for path in files:
        print(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}")


if __name__ == "__main__":
    main()
