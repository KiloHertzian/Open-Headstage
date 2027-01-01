"""Makes the files that let the two Cologne studios stand still while the listener turns the head.

    python3 tools/make_turn_rooms.py --out FOLDER            both studios
    python3 tools/make_turn_rooms.py --out FOLDER CR1        only Control Room 1

Needs what tools/make_rooms.py needs, and uses the same downloads. For each room it writes
`<ROOM>-turn.wav` and `<ROOM>-turn.json`. The WAV file has the four channels of the room file (left
speaker to left ear, left to right, right to left, right to right). It holds the first part of the
sound for each of 360 head directions, one direction after another: straight ahead first, then in
steps of one degree to the left. Level and cut are those of the room file, so direction 0 is the
start of that file, sample for sample.

The recordings are the "WDR control rooms", see tools/make_rooms.py. The files made here are
adaptations. If you pass one on, license it CC BY-SA 4.0 with the credit in LICENSES.md.
"""

import argparse
import json
import sys
from pathlib import Path

import make_rooms as rooms
import numpy as np
from scipy.io import wavfile

SAMPLES = 2048


def every_direction(paths):
    """(speaker, ear, head direction, samples), cut and level matched like the room file."""
    heard = [rooms.every_direction(path) for path in paths]
    length = min(side.shape[-1] for side in heard)
    heard = np.stack([side[..., :length] for side in heard]).transpose(0, 2, 1, 3)
    # The same cut and gain as in make_rooms.make, for all directions.
    front = heard[:, :, 0]
    envelope = np.abs(front).max((0, 1))
    start = max(0, int(np.argmax(envelope > 0.1 * envelope.max())) - rooms.LEAD)
    heard = heard[..., start:]
    heard *= rooms.level(front[..., start:])
    if not np.array_equal(heard[:, :, 0], rooms.make(paths)):
        sys.exit("The front direction is not the room that make_rooms.py makes.")
    # Head turned left: the right ear is nearer to both front speakers.
    for side, name in zip(heard, ("left", "right")):
        left, right = rooms.first_arrival(side[:, 90])
        if not right < left:
            sys.exit(f"At head direction 90 the {name} speaker does not reach the right ear first.")
    return heard


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rooms", nargs="*", metavar="CR1|CR7", help="which rooms; both if left out")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=SAMPLES, help="per head direction")
    parser.add_argument(
        "--downloads", type=Path, default=rooms.data_home() / "open-headstage/rooms/wdr")
    args = parser.parse_args()
    for room in args.rooms:
        if room not in rooms.FILES:
            parser.error(f"there is no room {room}; choose from {', '.join(rooms.FILES)}")
    args.out.mkdir(parents=True, exist_ok=True)
    args.downloads.mkdir(parents=True, exist_ok=True)

    for room in args.rooms or rooms.FILES:
        paths = [rooms.fetch(name, md5, args.downloads) for name, md5 in rooms.FILES[room].items()]
        made = every_direction(paths)
        if not 0 < args.samples <= made.shape[-1]:
            sys.exit(f"--samples must be from 1 to {made.shape[-1]} for {room}.")
        made = made[..., : args.samples]
        target = args.out / f"{room}-turn.wav"
        wavfile.write(target, rooms.RATE, made.reshape(4, -1).T.astype(np.float32))
        facts = json.loads((rooms.INFO / f"{room}.json").read_text())
        info = {
            "room": room,
            "sample_rate": rooms.RATE,
            "directions": made.shape[2],
            "degrees_per_step": 1,
            "samples_per_direction": args.samples,
            "positive": "head turned to the left",
            "credit": facts["credit"].replace(
                "Converted room files:",
                "Changed: head directions put one after another, the first "
                f"{1000 * args.samples / rooms.RATE:.0f} ms of each, silence at the start cut, "
                "level matched. Converted room files:"),
        }
        target.with_suffix(".json").write_text(
            json.dumps(info, indent=2, ensure_ascii=False) + "\n")
        print(f"{target}  {made.shape[2]} directions, {args.samples} samples each")


if __name__ == "__main__":
    main()
