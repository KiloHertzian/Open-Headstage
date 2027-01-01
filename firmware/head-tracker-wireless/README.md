# Open Headstage Wireless Tracker

The [head tracker](../head-tracker/README.md) without the cable to the headphones. A small board
with a battery sits on the headband and sends the head's direction by radio to a USB dongle. The
dongle shows up as the same MIDI device, "Open Headstage Tracker", with the same messages, so the
software does not know the difference.

**Not tested on hardware.** Both programs compile and their logic has tests, but they have never
run on a board. Every time, current and distance on this page is computed or taken from a data
sheet, not measured. No Open Headstage app uses the tracker yet.

## Parts

| Part | Which one |
| :--- | :--- |
| Headband board | [SparkFun Pro nRF52840 Mini, DEV-15025](https://www.sparkfun.com/products/15025) |
| Sensor board | [SparkFun 6DoF IMU Breakout, LSM6DSV16X (Qwiic), SEN-21325](https://www.sparkfun.com/sparkfun-6dof-imu-breakout-lsm6dsv16x-qwiic.html) |
| Cable between the two | [Qwiic, 100 mm, PRT-14427](https://www.sparkfun.com/qwiic-cable-100mm.html) |
| Battery | [SparkFun Lithium Ion, 850 mAh, PRT-13854](https://www.sparkfun.com/lithium-ion-battery-850mah.html) (see below) |
| Dongle | [Seeed Studio XIAO nRF52840](https://wiki.seeedstudio.com/XIAO_BLE/) |
| Cable to load and charge the headband | micro-USB, one that carries data |
| Cable for the dongle | USB-C, one that carries data |

**No soldering.** The sensor and the battery plug into the headband board. The dongle needs only
its USB cable.

### The battery

- One lithium cell of 3.7 V with a **JST PH plug, 2 pins, 2 mm**, and its own protection circuit.
- **Polarity matters: the wrong polarity can destroy the board.** SparkFun wires its cells with
  the **red wire (+) on pin 1** of the plug and the black wire (ground) on pin 2, and its boards
  expect that. The plug only fits one way, but some makers put the wires into it the other way
  round. Use a cell that SparkFun sells for its boards. With any other, check it against the
  [board's schematic](https://cdn.sparkfun.com/assets/learn_tutorials/8/2/0/nrf52840-breakout-mdbt50q-v10.pdf)
  with a meter before you plug it in.
- **500 mAh or more.** The board charges with 500 mA, and SparkFun says not to use smaller cells.

To charge, plug the headband board into a USB power supply. A yellow light shows charging.
According to the schematic, it charges with the switch on or off.

## Load the programs

Take `band.uf2` and `dongle.uf2` that someone built for you, or make them (next section). Each
board has its own file. No tool on the computer is needed: you copy a file onto a drive.

**Headband board**

1. Plug it into the computer with the micro-USB cable and switch it on.
2. Press **reset** twice, quickly. The blue light flashes and a new drive appears.
3. Open `INFO_UF2.TXT` on that drive and find the SoftDevice version. It must be **6.1.1**:
   - if there is a line starting with `SoftDevice:`, it must read `SoftDevice: S140 version 6.1.1`;
   - an older loader has no such line. Then the first line, `UF2 Bootloader ...`, must end with
     `s140 6.1.1`.

   If you find another version, or none, do not copy the file.
4. Copy `band.uf2` onto the drive. The board restarts by itself.

**Dongle**

1. Plug it into the computer.
2. Press **reset** twice, quickly. A new drive appears.
3. Open `INFO_UF2.TXT` on that drive. It must have the line `SoftDevice: S140 version 7.3.0`.
   If it says something else, do not copy the file.
4. Copy `dongle.uf2` onto the drive.

The version matters because each program is built for the start address that goes with it.

Do not hold the headband board's pin 13 button while you switch it on: that starts the loader
instead of the program.

## Build them

You need Rust 1.87 or newer and Python 3. In this folder:

```sh
rustup target add thumbv7em-none-eabihf
cargo build --release --target thumbv7em-none-eabihf -p headstage-band -p headstage-dongle
python3 ../head-tracker/uf2.py --board band target/thumbv7em-none-eabihf/release/headstage-band band.uf2
python3 ../head-tracker/uf2.py --board dongle target/thumbv7em-none-eabihf/release/headstage-dongle dongle.uf2
```

Tests of everything that is not hardware, on the computer:

```sh
cargo test
```

The folders: `link` holds the logic and its tests, `board` what both programs do with the chip,
`band` and `dongle` the two programs. The sensor driver and the message format are shared with
the wired tracker, in [`../head-tracker/wire`](../head-tracker/wire).

## Pair the two

A new pair needs this once. It does not need a computer program: any USB power will do for the
dongle.

1. Plug in the dongle. Its light blinks red: it has no band yet.
2. Switch the headband on.
3. Hold the headband's **pin 13 button** (not reset) for 3 seconds, until its blue light blinks
   fast.
4. The dongle blinks blue for 2 seconds, then turns green.

The dongle keeps its band through power-off and listens to no other. A new dongle takes the
**first band that asks**, so pair one set at a time when there is another one nearby.

**Another band for the same dongle:** switch the old band off, unplug the dongle and plug it in
again, and within 60 seconds hold the new band's button for 3 seconds. A dongle that has heard
its own band since it was plugged in refuses any other.

## Put it on the headband

- Fix the two boards and the battery on top of the headband so that they cannot move.
  Double-sided foam tape is enough. Keep the parts away from your hair and from anything metal,
  and keep metal and the battery away from the radio module.
- Keep the switch, the pin 13 button and the USB socket within reach.
- What the wired README says about the sensor's position holds here too: lying flat; the turn is
  measured however the board is rotated; nod and tilt are only right with the X axis forward.
- Plug the dongle where it can "see" your head, on a USB extension if the computer is under a
  desk. The range has not been tried.

## Set the centre

**Switch the headband on while you face your screen with the headphones on.** Then look at the
screen and press the pin 13 button once. That direction is now "straight ahead". Without a press,
the first reading counts as straight ahead.

As on the wired tracker, the sensor measures the turn finely around the direction it had when it
started. Only almost the opposite way does it get coarser. Switching off and on moves that
region.

## The lights

The headband board has one blue light that the program can use, so it blinks in patterns.

| Headband, blue | Meaning |
| :--- | :--- |
| One short flash every 2 seconds | running |
| On for a moment | a press was counted: new centre |
| Fast blinking (5 a second) | pairing |
| Slow blinking (once a second) | no sensor found: check the small cable |
| Three short flashes every 2 seconds | battery low |
| Off | switched off or asleep |

Its red light shows only that the board has power.

| Dongle | Meaning |
| :--- | :--- |
| Green | readings arrive |
| Red | nothing from the band: off, asleep or out of reach |
| Blinking red | not paired yet |
| Blue for a moment | the band's button was seen: new centre |
| Blinking blue | just paired |

The low-battery warning **comes late**. The board cannot read the battery itself; the program
watches the 3.3 V supply, which only falls when the cell is at about 3.44 V (computed). Charge
soon when you see it.

## Sleep

After **10 minutes** in which the head stayed within 6 degrees of one direction and the button
was not pressed, the headband goes to sleep: light off, gyroscope off, radio silent.

It wakes when the headphones are **tilted or knocked** (a change of about 3.5 degrees), or when
you press the pin 13 button. It looks twice a second. A pure turn on a level table may not wake
it. Without a sensor, only the button wakes it.

After waking, the direction you face is straight ahead. A listener who holds very still for
10 minutes puts it to sleep too: nod, and it is back.

Headphones that swing on a hook never sleep. Use the switch when you put them away.

## Battery life

Computed, not measured:

| Current | Awake | Asleep |
| :--- | ---: | ---: |
| Radio sending, 0 dBm (10.6 mA for 1.24 of every 2.08 ms) | 6.3 mA | |
| Radio listening before each send | 1.2 mA | |
| Processor, taken to run a tenth of the time (assumed) | 0.6 mA | 0.01 mA |
| Crystal and sensor bus (assumed) | 0.25 mA | |
| Sensor (0.65 mA; accelerometer alone 17 µA) | 0.65 mA | 0.02 mA |
| Regulator AP2112K (55 µA) | 0.06 mA | 0.06 mA |
| Power lights of the two boards (estimated from their resistors) | 1.7 mA | 1.7 mA |
| **Sum** | **10.8 mA** | **1.8 mA** |

| Cell | Awake | Asleep |
| :--- | ---: | ---: |
| 400 mAh (for comparison only, too small for this board) | 37 hours | 9 days |
| 850 mAh | 79 hours | 20 days |

Radio and processor currents are from Nordic's nRF52840 Product Specification v1.7, the sensor's
from [ST's datasheet](https://www.st.com/resource/en/datasheet/lsm6dsv16x.pdf), the regulator's
from [its datasheet](https://www.diodes.com/assets/Datasheets/AP2112.pdf). Count on less than the
table: the cell's last part is not usable. Asleep, the two power lights use most of the current,
so use the switch.

## Delay

From a movement of the head to the computer's USB port. **Computed, not measured.**

| Part | Usual | Worst |
| :--- | ---: | ---: |
| A movement just after a sample waits for the next one (480 a second) | 1.0 ms | 2.1 ms |
| The band notices the sample, or first finishes sending the one before | 0.3 ms | 1.5 ms |
| Reading the sensor over I²C at 400 kHz | 0.4 ms | 0.6 ms |
| Radio: start, listen, 34 bytes on the air | 1.5 ms | 1.5 ms |
| USB, full speed | 0.5 ms | 1.0 ms |
| **Sample to USB** | **2.6 ms** | **4.5 ms** |
| **Movement to USB** | **3.6 ms** | **6.6 ms** |

The rows are rounded; the sums are made before rounding. Processor time, the empty status read
between two looks (about 0.12 ms) and the occasional supply measurement or pairing frame are not
included.

Each lost reading adds 2.1 ms. Not in the table: the delay of the sensor's own fusion filter, for
which ST gives no figure, and everything the computer, the software and the sound output add.

## Radio

The chip's radio in IEEE 802.15.4 mode, without Nordic's SoftDevice. The band sends each reading
once, 480 a second, and the dongle never answers. Nothing is resent and nothing queues: the
newest reading wins. Repeats and old packets are dropped by their number.

**Nothing is encrypted or signed.** Someone nearby with the right equipment could read which way
your head points, or send readings of their own to your dongle.

**Channels:** 2475, 2450 and 2425 MHz (802.15.4 channels 25, 20 and 15), between and above the
usual Wi-Fi channels 1, 6 and 11. Before each send the band listens, and calls the channel busy
above about -60 dBm (set from Nordic's driver, not measured). When more than a quarter of the
readings of the last 1 to 1.5 seconds found the channel busy, it moves to the next one. The
dongle, hearing nothing for 0.2 seconds, looks through all three.

Worst cases, computed:

- Each move is a gap of up to about 0.3 seconds. With all three channels busy, the band may move
  every 1 to 1.5 seconds, and up to a quarter of the readings can be lost without any move.
- The band only hears what is near the head. Noise near the dongle alone does not make it move:
  hold its button for 3 seconds to move it by hand (this also sets the centre).
- The band is on the air about half of the time. Two sets on the same channel disturb each other
  until one of them moves.

**Power:** 0 dBm, 1 mW. The limits for this band are far higher:

- United States, [47 CFR 15.247](https://www.law.cornell.edu/cfr/text/47/15.247): 1 W for digital
  modulation in 2400 to 2483.5 MHz.
- Canada, [RSS-247](https://ised-isde.canada.ca/site/spectrum-management-telecommunications/en/devices-and-equipment/radio-equipment-standards/radio-standards-specifications-rss/rss-247-digital-transmission-systems-dtss-frequency-hopping-systems-fhss-and-licence-exempt-local):
  "the maximum peak conducted output power shall not exceed 1W, and the e.i.r.p. shall not exceed
  4 W".
- European Union, [EN 300 328 V2.2.2](https://www.etsi.org/deliver/etsi_en/300300_300399/300328/02.02.02_60/en_300328v020202p.pdf):
  20 dBm (100 mW) for this kind of modulation. Its duty-cycle limits do not apply below 10 dBm.

This is a reading of the power limits, not an approval. Nothing here has been tested by a radio
laboratory.

## When readings stop

The dongle sends nothing when nothing arrives, and the software does the rest, as for a silent
wired tracker:

| Silence | What happens |
| :--- | :--- |
| Under 0.5 seconds | the last direction is held |
| 0.5 to 10 seconds | the sound eases to the front, and comes back to the same centre |
| Over 10 seconds, or the band was switched off or slept | the direction you then face is straight ahead |

## First check

With the dongle plugged into a Linux computer, from the root of the repository:

```sh
cargo run -p headstage-head --example show
```

Turn your head to the **left**: `turn` must go **up**. If it goes down, please report it; which
way the sensor counts has not been checked on a board.

Plug in only one tracker, wired or dongle: they have the same name. Only one program at a time
can read it.

## Drift

The tracker has no compass, so its idea of "straight ahead" wanders slowly. Set the centre again,
or switch on the slow pull to centre in the software. ST's datasheet gives 0.5 degrees in
5 minutes lying still, and up to 5.9 degrees in 5 minutes of fast movement.

## Not tested

Nothing has run on a board. In particular:

- whether either program starts, and whether the drive-and-copy loading works with them;
- the sensor on this board's Qwiic socket, and which way it counts;
- the radio link: whether packets arrive, how far, how many are lost, and the channel moves;
- the USB device on a real computer or phone;
- pairing, and whether it survives power-off and loading a new program;
- sleep, waking, the low-battery warning, the lights;
- every current, battery life and delay.

## Before boards or files are given to others

`band.uf2` and `dongle.uf2` contain code of others under the MIT, Apache-2.0 and BSD-3-Clause
licences. Whoever passes a file on, alone or on a board, has to pass on their licence texts too.
No tool here collects them yet.

The USB number `1209:0001` is the test number of [pid.codes](https://pid.codes). It belongs to
nobody and must be replaced by our own.

## Credits

The sensor driver follows ST's datasheet and driver, as described in the
[wired tracker's README](../head-tracker/README.md#credits). The radio and USB code of the chip
come from [Embassy](https://embassy.dev).
