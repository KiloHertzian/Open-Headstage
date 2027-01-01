"""Writes the test files of crates/headstage-eq: invented headphones in AutoEq's file format.

Run `python3 tools/eq_fixtures.py`. The same files come out every time.

Nothing here was measured. The curves are built from the formulas below, and the reference response
of each correction is computed here with the biquad formulas of the RBJ Audio EQ Cookbook, so that
the tests do not check the Rust code against itself.

For each headphone:

- `<name>.csv`: the invented measurement, columns "frequency" and "raw"
- `<name>_ParametricEQ.txt`: an invented correction of ten filters
- `<name>_response.csv`: the gain of that correction, preamp included, at 48 kHz
"""

import cmath
import math
import random
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "crates/headstage-eq/tests/fixtures"
RATE = 48_000.0
# AutoEq's grid: from 20 Hz in steps of 1 %, up to 20 kHz.
GRID = [20.0 * 1.01**i for i in range(695)]


def octaves(f, centre):
    return math.log2(f / centre)


def peak(f, centre, width, db):
    """A bell over logarithmic frequency, `width` in octaves."""
    return db * math.exp(-((octaves(f, centre) / width) ** 2))


def low_shelf(f, corner, db):
    return db / (1.0 + (f / corner) ** 3)


def high_shelf(f, corner, db):
    return db / (1.0 + (corner / f) ** 3)


def ripple(seed, below, above):
    """Small waves over logarithmic frequency: `below` dB in the bass, `above` dB in the treble."""
    rng = random.Random(seed)
    waves = [(2.0 + 5.0 * rng.random(), 2.0 * math.pi * rng.random()) for _ in range(5)]

    def at(f):
        treble = min(max(octaves(f, 2000.0) / 2.0, 0.0), 1.0)
        size = below + (above - below) * treble
        return size * sum(math.sin(rate * math.log2(f) + phase) for rate, phase in waves) / 2.5

    return at


# name: (seed, ripple below and above, the smooth shape, the correction)
# A correction is a list of (kind, frequency in Hz, gain in dB, Q).
HEADPHONES = {
    # An open headphone with little deep bass: a fit wants more boost there than it may give.
    "made-up-over-ear-a": (
        11,
        (0.15, 1.1),
        [
            (low_shelf, 48.0, -13.0),
            (peak, 140.0, 1.1, 2.5),
            (peak, 1500.0, 0.6, -2.0),
            (peak, 3100.0, 0.8, 6.0),
            (peak, 5300.0, 0.3, 4.0),
            (peak, 12000.0, 0.5, -3.5),
        ],
        [
            ("LSC", 105, 5.8, 0.70),
            ("PK", 7600, 3.7, 1.60),
            ("PK", 135, -2.6, 0.55),
            ("PK", 1450, 1.9, 1.20),
            ("PK", 5250, -3.8, 3.40),
            ("HSC", 10000, -1.7, 0.70),
            ("PK", 3050, -1.4, 2.10),
            ("PK", 41, 1.1, 2.80),
            ("PK", 11800, 2.3, 1.90),
            ("PK", 610, -0.6, 1.70),
        ],
    ),
    # A closed headphone with an uneven upper bass.
    "made-up-over-ear-b": (
        23,
        (0.2, 1.0),
        [
            (peak, 85.0, 0.9, 3.5),
            (peak, 240.0, 0.6, -4.0),
            (peak, 900.0, 0.9, 1.5),
            (peak, 2700.0, 0.8, 9.5),
            (peak, 4700.0, 0.35, -4.5),
            (high_shelf, 11000.0, -5.0),
        ],
        [
            ("LSC", 105, -1.9, 0.70),
            ("PK", 225, 3.6, 1.90),
            ("PK", 82, -2.8, 1.15),
            ("PK", 4650, 4.4, 3.10),
            ("PK", 2450, -2.2, 2.30),
            ("HSC", 10000, 2.9, 0.70),
            ("PK", 930, -1.3, 1.45),
            ("PK", 6900, -2.5, 4.20),
            ("PK", 33, 0.9, 1.30),
            ("PK", 13500, 1.2, 0.95),
        ],
    ),
    # Far too much bass.
    "made-up-over-ear-c": (
        37,
        (0.2, 1.2),
        [
            (low_shelf, 190.0, 8.5),
            (peak, 400.0, 0.5, -2.5),
            (peak, 1900.0, 0.7, -3.0),
            (peak, 3400.0, 0.6, 5.0),
            (peak, 6400.0, 0.3, -5.0),
            (peak, 10000.0, 0.4, 4.0),
        ],
        [
            ("LSC", 105, -6.7, 0.70),
            ("PK", 1850, 4.1, 1.35),
            ("PK", 175, -3.3, 0.85),
            ("PK", 6350, 4.7, 3.70),
            ("PK", 3500, -1.8, 2.60),
            ("HSC", 10000, -2.4, 0.70),
            ("PK", 395, 2.0, 1.55),
            ("PK", 10100, -3.1, 2.90),
            ("PK", 24, 1.6, 0.90),
            ("PK", 840, -0.7, 2.20),
        ],
    ),
    # A bright headphone with thin bass.
    "made-up-over-ear-d": (
        41,
        (0.2, 1.1),
        [
            (low_shelf, 75.0, -7.0),
            (peak, 130.0, 0.8, 4.5),
            (peak, 1100.0, 0.7, 2.5),
            (peak, 2400.0, 0.5, 3.0),
            (peak, 5600.0, 0.45, 8.0),
            (peak, 9400.0, 0.25, 6.0),
        ],
        [
            ("LSC", 105, 4.3, 0.70),
            ("PK", 5550, -6.2, 2.40),
            ("PK", 128, -4.6, 1.25),
            ("PK", 1080, -2.1, 1.65),
            ("PK", 9300, -3.9, 3.30),
            ("HSC", 10000, -0.8, 0.70),
            ("PK", 3150, 2.7, 1.75),
            ("PK", 260, 1.4, 1.05),
            ("PK", 52, 0.8, 2.50),
            ("PK", 7300, 1.5, 4.60),
        ],
    ),
    # An in-ear with much bass and a sharp dip in the treble.
    "made-up-in-ear-a": (
        53,
        (0.15, 1.0),
        [
            (low_shelf, 170.0, 7.0),
            (peak, 650.0, 0.9, -1.5),
            (peak, 2900.0, 0.7, 10.0),
            (peak, 5500.0, 0.3, -6.5),
            (peak, 8300.0, 0.3, 5.5),
            (high_shelf, 14000.0, -7.0),
        ],
        [
            ("LSC", 105, -2.9, 0.70),
            ("PK", 5450, 5.3, 3.00),
            ("PK", 190, -2.4, 0.65),
            ("PK", 8250, -3.4, 3.90),
            ("PK", 2350, -1.6, 1.85),
            ("HSC", 10000, 3.2, 0.70),
            ("PK", 660, 1.7, 1.40),
            ("PK", 1350, -0.9, 2.70),
            ("PK", 29, 1.3, 1.10),
            ("PK", 15500, 2.1, 0.75),
        ],
    ),
}


def measurement(seed, sizes, shape):
    waves = ripple(seed, *sizes)

    def level(f):
        return sum(part[0](f, *part[1:]) for part in shape) + waves(f)

    zero = level(1000.0)
    return [level(f) - zero for f in GRID]


def biquad(kind, f0, db, q):
    """Coefficients (b, a) from the RBJ Audio EQ Cookbook."""
    a = 10.0 ** (db / 40.0)
    w0 = 2.0 * math.pi * f0 / RATE
    cos = math.cos(w0)
    alpha = math.sin(w0) / (2.0 * q)
    root = 2.0 * math.sqrt(a) * alpha
    if kind == "PK":
        return (
            (1 + alpha * a, -2 * cos, 1 - alpha * a),
            (1 + alpha / a, -2 * cos, 1 - alpha / a),
        )
    if kind == "LSC":
        return (
            (
                a * ((a + 1) - (a - 1) * cos + root),
                2 * a * ((a - 1) - (a + 1) * cos),
                a * ((a + 1) - (a - 1) * cos - root),
            ),
            (
                (a + 1) + (a - 1) * cos + root,
                -2 * ((a - 1) + (a + 1) * cos),
                (a + 1) + (a - 1) * cos - root,
            ),
        )
    assert kind == "HSC", kind
    return (
        (
            a * ((a + 1) + (a - 1) * cos + root),
            -2 * a * ((a - 1) + (a + 1) * cos),
            a * ((a + 1) + (a - 1) * cos - root),
        ),
        (
            (a + 1) - (a - 1) * cos + root,
            2 * ((a - 1) - (a + 1) * cos),
            (a + 1) - (a - 1) * cos - root,
        ),
    )


def gain_db(bands, f):
    """The gain of all filters together at `f`."""
    z = cmath.exp(-2j * math.pi * f / RATE)
    total = 0.0
    for band in bands:
        b, a = biquad(*band)
        top = b[0] + b[1] * z + b[2] * z * z
        bottom = a[0] + a[1] * z + a[2] * z * z
        total += 20.0 * math.log10(abs(top / bottom))
    return total


def write(name, lines):
    (OUT / name).write_text("".join(line + "\n" for line in lines), encoding="utf-8", newline="\n")


def table(column, values, places):
    rows = [f"{f:.2f},{round(v, places) + 0.0:.{places}f}" for f, v in zip(GRID, values)]
    return [f"frequency,{column}"] + rows


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name, (seed, sizes, shape, bands) in HEADPHONES.items():
        assert len(bands) == 10, name
        # As AutoEq does: take back the largest boost and a tenth of a dB more.
        boost = max(gain_db(bands, f) for f in GRID)
        preamp = -math.ceil((boost + 0.1) * 10.0) / 10.0
        assert -20.0 < preamp < 0.0, (name, preamp)
        lines = [f"Preamp: {preamp:.1f} dB"]
        lines += [
            f"Filter {i}: ON {kind} Fc {fc} Hz Gain {db:.1f} dB Q {q:.2f}"
            for i, (kind, fc, db, q) in enumerate(bands, 1)
        ]
        # The store's tests change the preamp by replacing its text.
        assert "\n".join(lines).count(f"{preamp:.1f}") == 1, (name, preamp)
        write(f"{name}_ParametricEQ.txt", lines)
        write(f"{name}.csv", table("raw", measurement(seed, sizes, shape), 2))
        response = [preamp + gain_db(bands, f) for f in GRID]
        write(f"{name}_response.csv", table("response", response, 4))
        print(name, f"preamp {preamp:.1f} dB")


main()
