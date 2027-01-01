"""Downloads the recordings of two real studios and turns them into rooms for Open Headstage.

    python3 tools/make_rooms.py            both studios, about 210 MB to download
    python3 tools/make_rooms.py CR1        only Control Room 1, about 86 MB
    python3 tools/make_rooms.py --film     the 7.1 film rooms, from the same downloads

Needs Python 3 with numpy, scipy and h5py. The rooms go where the plug-in and the Linux app look for
them, ~/.local/share/open-headstage/rooms/presets, or to the folder given with --out. The downloads
are kept, so a second run needs no network; --downloads says where.

A film room has seven speakers, made from the two that were measured: a speaker heard with the head
turned stands somewhere else. The room turns with the head, so this is an approximation. Film rooms
go into the folder film inside the rooms folder.

The recordings are the "WDR control rooms" by Philipp Stade, Benjamin Bernschütz and Maximilian
Rühl (TH Köln, with Westdeutscher Rundfunk), https://zenodo.org/records/3930833. The rooms made here
are adaptations. If you pass one on, license it CC BY-SA 4.0 with the credit in LICENSES.md.
"""

import argparse
import hashlib
import math
import os
import shutil
import sys
import urllib.request
from pathlib import Path

try:
    import h5py
    import numpy as np
    from scipy.io import wavfile
    from scipy.signal import butter, correlate, fftconvolve, lfilter, resample_poly, sosfiltfilt
except ImportError as error:
    sys.exit(f"{error}. Install numpy, scipy and h5py for Python 3 first.")

RECORD = "https://zenodo.org/api/records/3930833/files/{}/content"
# Checksums as the record lists them.
FILES = {
    "CR1": {
        "BRIR_CR1_KU_MICS_L.sofa": "19c07f2fee6176dfacee115a4ddc31b8",
        "BRIR_CR1_KU_MICS_R.sofa": "2dc9af02e9c4eeed8e2073242e532323",
    },
    "CR7": {
        "BRIR_CR7_KU_MICS_L.sofa": "924a77423d3fe75d26585cd386643e51",
        "BRIR_CR7_KU_MICS_R.sofa": "f3fe00a137a85d1f23fc43227e17f467",
    },
}
INFO = Path(__file__).resolve().parent / "room-info"
RATE = 48000
LEAD = RATE // 2000  # half a millisecond is kept before the first arrival
MS = RATE // 1000
# The speakers of a film room in the order of its channels: name, the measured speaker it is made
# from (0 left, 1 right), and the angle it is to stand at, in degrees, left positive.
FILM = (
    ("FL", 0, 30), ("FR", 1, -30), ("FC", 0, 0), ("SL", 0, 100), ("SR", 1, -100),
    ("BL", 0, 145), ("BR", 1, -145))


def data_home():
    return Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")


def intact(path, md5):
    if not path.is_file():
        return False
    digest = hashlib.md5()
    with path.open("rb") as file:
        while block := file.read(1 << 20):
            digest.update(block)
    return digest.hexdigest() == md5


def fetch(name, md5, folder):
    path = folder / name
    if intact(path, md5):
        return path
    print(f"Downloading {name} from Zenodo ...", flush=True)
    part = folder / f"{name}.part"
    with urllib.request.urlopen(RECORD.format(name), timeout=60) as source, part.open("wb") as file:
        shutil.copyfileobj(source, file, 1 << 20)
    if not intact(part, md5):
        part.unlink()
        sys.exit(f"{name} arrived damaged. Run the command again.")
    part.replace(path)
    return path


def responses(path, which):
    with h5py.File(path, "r") as file:
        if float(np.ravel(file["Data.SamplingRate"])[0]) != RATE:
            sys.exit(f"{path.name} is not at 48 kHz.")
        return np.asarray(file["Data.IR"][which], dtype=float)


def forward_response(path):
    """The two ears' responses for the head facing forward: (ear, samples)."""
    return responses(path, 0).reshape(2, -1)


def every_direction(path):
    """(head direction in steps of 1 degree, ear, samples)."""
    with h5py.File(path, "r") as file:
        turned = np.asarray(file["ListenerView"])[:, 0]
    if len(turned) != 360 or not np.allclose(turned, np.arange(360), atol=0.01):
        sys.exit(f"{path.name} does not hold 360 head directions in steps of 1 degree.")
    return responses(path, slice(None))[:, :, 0]


def loudness(sound):
    """Loudness as in ITU-R BS.1770, without its gate, at 48 kHz."""
    y = lfilter(
        [1.53512485958697, -2.69169618940638, 1.19839281085285],
        [1, -1.69065929318241, 0.73248077421585], sound, axis=0)
    y = lfilter([1, -2, 1], [1, -1.99004745483398, 0.99007225036621], y, axis=0)
    return -0.691 + 10 * math.log10((y**2).mean(0).sum())


def make(paths):
    """(speaker, ear, samples), cut and level matched."""
    sides = [forward_response(path) for path in paths]
    length = min(side.shape[1] for side in sides)
    room = np.stack([side[:, :length] for side in sides])
    # One cut for all four paths, so the time between them stays.
    envelope = np.abs(room).max((0, 1))
    room = room[..., max(0, int(np.argmax(envelope > 0.1 * envelope.max())) - LEAD):]
    return room * level(room)


def level(room):
    """The gain for two speakers, as (speaker, ear, samples)."""
    # Noise from both speakers comes out as loud as it went in, so every room is equally loud.
    noise = np.random.default_rng(2).normal(0, 0.1, (4 * RATE, 2))
    heard = np.stack(
        [sum(fftconvolve(noise[:, s], room[s, e]) for s in (0, 1)) for e in (0, 1)], 1)
    return 10 ** ((loudness(noise) - loudness(heard[: len(noise)])) / 20)


def first_arrival(response):
    """For each ear, the first sample within 20 dB of that ear's peak."""
    loud = np.abs(response)
    return np.argmax(loud > 0.1 * loud.max(-1, keepdims=True), -1)


def direct_sound(response):
    """Of the sound before the room answers: how many samples later it reaches the right ear, how
    much louder it is at the left one in dB, and its treble against its middle in dB."""
    onset = int(first_arrival(response).min())
    piece = response[:, max(0, onset - MS) : onset + 3 * MS]
    sound = np.zeros((2, 2048))
    sound[:, : piece.shape[1]] = piece
    sound[:, piece.shape[1] - MS : piece.shape[1]] *= np.cos(np.linspace(0, np.pi / 2, MS)) ** 2
    louder = 10 * math.log10((sound[0] ** 2).sum() / (sound[1] ** 2).sum())

    # The time, to a sixteenth of a sample, from where the two ears match best below 3 kHz.
    low = sosfiltfilt(butter(4, 3000, fs=RATE, output="sos"), sound)
    left, right = resample_poly(low, 16, 1, axis=1)
    match = correlate(right, left)
    zero, reach = len(left) - 1, 16 * MS
    best = zero - reach + int(np.argmax(match[zero - reach : zero + reach + 1]))
    before, at, after = match[best - 1 : best + 2]
    later = (best + 0.5 * (before - after) / (before - 2 * at + after) - zero) / 16

    power = np.abs(np.fft.rfft(sound)) ** 2
    hz = np.fft.rfftfreq(2048, 1 / RATE)
    treble = power[:, (hz > 6000) & (hz < 16000)].sum()
    middle = power[:, (hz > 500) & (hz < 2000)].sum()
    return later, louder, 10 * math.log10(treble / middle)


def crossings(values):
    """The head directions, between the whole degrees, at which `values` passes through zero."""
    found = []
    for t in range(360):
        a, b = values[t], values[(t + 1) % 360]
        if (a < 0) != (b < 0) and abs(a - b) < 10:
            found.append(t + a / (a - b))
    return found


def half_turn(angle):
    """The same direction, from -180 to 180 degrees."""
    return (angle + 180) % 360 - 180


def facing(heard, name):
    """The head directions that face one speaker and turn the back to it, by the time between the
    ears, then the one that faces it by their level. Also the time between the ears at direction 0."""
    time, loud, treble = np.array([direct_sound(response) for response in heard]).T
    found = crossings(time)
    if len(found) != 2:
        sys.exit(f"{name}: expected two head directions with no time between the ears, got {found}.")
    # The outer ears dull what comes from behind.
    front, back = sorted(found, key=lambda t: -treble[round(t) % 360])
    level_front = min(crossings(loud), key=lambda t: abs(half_turn(t - front)))
    return front, back, level_front, time[0]


def make_film(paths):
    """(speaker, ear, samples) for the speakers in FILM, cut and level matched."""
    heard = [every_direction(path) for path in paths]
    seen = [facing(side, path.name) for side, path in zip(heard, paths)]
    # The left speaker reaches the left ear first, and turning towards it is turning left.
    if not seen[0][3] > 0 > seen[1][3]:
        sys.exit("The left and right speakers, or ears, are not where they should be.")
    sense = 1 if half_turn(seen[0][0]) > 0 else -1
    angles = [sense * half_turn(front) for front, *_ in seen]
    if not angles[0] > 0 > angles[1]:
        sys.exit(f"The speakers were measured at {angles} degrees, which cannot be.")
    print(f"Head direction numbers grow as the head turns {'left' if sense > 0 else 'right'}.")
    for side, angle, (front, back, by_level, _) in zip(("Left", "Right"), angles, seen):
        print(
            f"{side} speaker at {angle:+.1f} degrees (by level {sense * half_turn(by_level):+.1f}); "
            f"faced at head direction {front:.1f}, behind at {back:.1f}.")

    chosen = []
    for name, side, wanted in FILM:
        t = round(sense * (angles[side] - wanted)) % 360
        print(f"  {name} at {wanted:+4d}: {('left', 'right')[side]} speaker, head direction {t}")
        chosen.append(heard[side][t])

    # A film studio delays its speakers so that all arrive together: here the mean of the two ears.
    # Each speaker is cut as a whole, so the time between its ears stays.
    first = np.array([first_arrival(response) for response in chosen])
    middle = first.mean(1)
    arrival = LEAD + math.ceil((middle - first.min(1)).max())
    starts = np.floor(middle - arrival + 0.5).astype(int)
    if starts.min() < 0:
        sys.exit("The recordings begin too late to line the speakers up.")
    length = min(response.shape[1] - start for response, start in zip(chosen, starts))
    film = np.stack([r[:, s : s + length] for r, s in zip(chosen, starts)])
    film *= level(film[:2])
    # The centre gets the energy of a front speaker.
    energy = (film**2).sum((1, 2))
    film[2] *= math.sqrt(energy[:2].mean() / energy[2])
    return film


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rooms", nargs="*", metavar="CR1|CR7", help="which rooms; both if left out")
    parser.add_argument(
        "--film", action="store_true", help="make the 7.1 film rooms, in the folder film of --out")
    parser.add_argument("--out", type=Path, default=data_home() / "open-headstage/rooms/presets")
    parser.add_argument("--downloads", type=Path, default=data_home() / "open-headstage/rooms/wdr")
    args = parser.parse_args()
    for room in args.rooms:
        if room not in FILES:
            parser.error(f"there is no room {room}; choose from {', '.join(FILES)}")
    out, info = (args.out / "film", INFO / "film") if args.film else (args.out, INFO)
    out.mkdir(parents=True, exist_ok=True)
    args.downloads.mkdir(parents=True, exist_ok=True)

    for room in args.rooms or FILES:
        paths = [fetch(name, md5, args.downloads) for name, md5 in FILES[room].items()]
        made = make_film(paths) if args.film else make(paths)
        target = out / f"{room}.wav"
        wavfile.write(target, RATE, made.reshape(-1, made.shape[-1]).T.astype(np.float32))
        shutil.copyfile(info / f"{room}.json", target.with_suffix(".json"))
        print(f"{target}  {made.shape[-1] / RATE:.2f} s")
    changes = (
        "two front speakers heard at seven head directions to stand for seven, "
        "cut to arrive together, level matched, centre level adjusted."
        if args.film else
        "the two front speakers and the forward head direction only, "
        "silence at the start cut, level matched.")
    print(
        f"Changed from the originals: {changes}\n"
        "Recordings: Philipp Stade, Benjamin Bernschütz and Maximilian Rühl, "
        "https://zenodo.org/records/3930833. These rooms: CC BY-SA 4.0, see LICENSES.md.")


if __name__ == "__main__":
    main()
