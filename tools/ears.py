"""Turns a SOFA file with ear responses into the ear file that the tool `write_room` reads.

Run `python3 tools/ears.py ears.sofa ears.wav ["who made it, and where it is"]`. The third part goes
in front of the credit that the file itself gives. Needs numpy, scipy and h5py. Writes two files:
`ears.wav`, two channels (left ear, right ear) with the responses of all directions one after
another, and `ears.json` with their length, the directions in degrees (azimuth positive to the
left) and the credit. Do not add either to this repository unless the data's licence allows it.
"""

import json
import sys
from pathlib import Path

import h5py
import numpy as np
from scipy.io import wavfile


def text(value):
    return value.decode("utf-8", "replace") if isinstance(value, bytes) else str(value)


def main(source, target, maker=""):
    with h5py.File(source, "r") as sofa:
        kind = text(sofa.attrs["SOFAConventions"])
        if kind != "SimpleFreeFieldHRIR":
            sys.exit(f"This is a SOFA file of the kind {kind}, not SimpleFreeFieldHRIR.")
        position = sofa["SourcePosition"]
        if not text(position.attrs["Type"]).startswith("spherical"):
            sys.exit("The directions are not stored as angles.")
        if np.any(sofa["Data.Delay"][:]):
            sys.exit("Delays stored apart from the responses are not supported.")
        directions = position[:, :2]
        responses = sofa["Data.IR"][:].astype(np.float32)
        rate = int(sofa["Data.SamplingRate"][0])
        facts = {k: text(sofa.attrs[k]) for k in ("Title", "Organization", "License", "Comment")}
    count, ears, taps = responses.shape
    assert ears == 2
    credit = (
        f"Ears: {maker + '. ' if maker else ''}{facts['Title']}, {facts['Organization']}. {facts['Comment']}. "
        f"Licence stated in the file: {facts['License']}"
    )
    target = Path(target)
    wavfile.write(target, rate, responses.transpose(0, 2, 1).reshape(count * taps, 2))
    info = {
        "taps": taps,
        "directions": np.round(directions, 4).tolist(),
        "credit": credit,
    }
    target.with_suffix(".json").write_text(json.dumps(info) + "\n")
    print(f"{target}: {count} directions, {taps} samples each, {rate} Hz")


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__)
    main(*sys.argv[1:])
