# Open Headstage Tracker

A small head tracker for your headphones. With it, the virtual loudspeakers can stay where they
are when you turn your head. It plugs into USB and shows up as a MIDI device called
"Open Headstage Tracker", which Linux and Android open without extra rights.

**Not tested on hardware.** The program compiles and its logic has tests, but it has not run on a
board yet. No Open Headstage app uses the tracker yet either.

There is also a [wireless version](../head-tracker-wireless/README.md) with a battery on the
headband and a USB dongle.

## Parts

| Part | Which one |
| :--- | :--- |
| Sensor board | [SparkFun 6DoF IMU Breakout, LSM6DSV16X (Qwiic), SEN-21325](https://www.sparkfun.com/sparkfun-6dof-imu-breakout-lsm6dsv16x-qwiic.html) |
| Microcontroller board | [Adafruit QT Py RP2040, product 4900](https://www.adafruit.com/product/4900) |
| Cable between the two | Qwiic or STEMMA QT, 100 mm (for example SparkFun PRT-14427) |
| Cable to the computer | USB-C, one that carries data |

**No soldering.** Plug the small cable into the connector of each board.

## Flash it

1. Make the file (next section), or take a `tracker.uf2` that someone built for you.
2. Hold the **BOOT** button of the QT Py while you plug it into the computer. A drive called
   `RPI-RP2` appears.
3. Copy `tracker.uf2` onto that drive. The board restarts by itself.

## Build it

You need Rust 1.87 or newer and Python 3. In this folder:

```sh
rustup target add thumbv6m-none-eabi
cargo build --release --target thumbv6m-none-eabi
python3 uf2.py target/thumbv6m-none-eabi/release/headstage-head-tracker tracker.uf2
```

Tests of the message format, the button and the sensor driver, on the computer:

```sh
cargo test -p headstage-tracker-wire --features bus
```

## Put it on the headband

- Fix both boards on top of the headband, lying flat, so that they cannot move. Double-sided
  foam tape is enough. Keep the parts away from your hair and from anything metal that could
  touch them.
- The turn to the left and right is measured correctly however the board is rotated, as long as
  it does not move on the band after you set the centre. Nodding alone or tilting alone does not
  count as turning; both at once do a little: a nod of 20 degrees with a tilt of 10 reads as a turn
  of 2 degrees.
- The angles for nod and tilt are only right when the sensor's X axis points forward. The
  loudspeakers do not use them.

## Set the centre

**Plug the tracker in while you face your screen with the headphones on.** The sensor measures the
turn finely around the direction it had when it started, to about 0.2 degrees. Only when it points
almost the opposite way (the last 15 degrees on each side) does this get coarser, up to 2.5 degrees.
Setting the centre does not change that; unplugging and plugging in again does.

Look at your screen and press **BOOT** once, after the tracker has started. That direction is now
"straight ahead". Without a press, the first reading counts as straight ahead.

If the sensor falls silent for 0.2 seconds, the tracker starts it again. The software then goes on
from the last turn it knew; what you turned in between is lost, so set the centre again. After a
silence of more than half a second, the direction you then look in counts as straight ahead.

## The light

| Colour | Meaning |
| :--- | :--- |
| Red | no sensor found: check the small cable |
| Green | running |
| Blue | the button was seen: new centre |

## First check

With the tracker plugged into a Linux computer, from the root of the repository:

```sh
cargo run -p headstage-head --example show
```

Turn your head to the **left**: `turn` must go **up**. If it goes down, please report it; which
way the sensor counts has not been checked on a board.

Only one program at a time can read the tracker.

## Drift

The tracker has no compass, so its idea of "straight ahead" wanders slowly. Nothing can measure
that; you can only set the centre again, or switch on the slow pull to centre in the software.
ST's datasheet gives 0.5 degrees in 5 minutes lying still, and up to 5.9 degrees in 5 minutes of
fast movement, for the sensor's own fusion.

## Before boards or files are given to others

`tracker.uf2` contains code of others under the MIT, Apache-2.0 and BSD-3-Clause licences. Whoever
passes the file on, alone or on a board, has to pass on their licence texts too. No tool here
collects them yet.

The USB number `1209:0001` is the test number of [pid.codes](https://pid.codes). It belongs to
nobody and must be replaced by our own.

## Credits

Register names and the order of the set-up follow ST's datasheet of the LSM6DSV16X and ST's
driver [lsm6dsv16x-pid](https://github.com/STMicroelectronics/lsm6dsv16x-pid) (BSD-3-Clause). No
code of theirs is copied. The block layout of the UF2 file follows `boot/uf2.h` of the Raspberry
Pi Pico SDK.
