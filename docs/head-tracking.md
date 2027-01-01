# Head tracking: the sound

With head tracking the loudspeakers stay where they are when you turn your head. This page is about
the sound part, `TurnRenderer` in `crates/headstage-core`. No program uses it yet. The trackers
that measure the angle are described [at the end](#the-trackers).

## How it works

The two Cologne studios were recorded with a dummy head turned to all 360 whole degrees. Make the
files that hold these directions with

```sh
python3 tools/make_turn_rooms.py --out FOLDER
```

- **The first 2048 samples (43 ms) of the room follow the head**: the direct sound and the first
  reflections. They come from the recording for the direction the head has. Between two whole
  degrees both recordings are mixed.
- **The rest stays as it is when you face forward.** Late room sound comes from everywhere.
  The two parts join by a linear fade over the last 256 of the 2048 samples.
- **The filters never switch, they move.** In each block of 128 samples they go in a straight line
  from the last mix to the next. A call with a longer block spreads the turn over all of it.
- **A jump in the angle becomes a quick turn**, of at most 4 degrees per block (1500 degrees per
  second at 48 kHz).
- The engine adds no delay. A new angle has its full effect at the end of the call that brings it,
  or of the 128-sample block then running if calls do not line up with blocks.

```rust
let set = TurnSet::new(&front, &turned)?;   // allocates: not on the audio thread
let mut renderer = TurnRenderer::new(set);
renderer.render(angle, [left, right], &mut out_l, &mut out_r);
```

`angle` is in degrees, positive when the head is turned to the left.

## Numbers

How far the result is from the full recording at that head direction, as a mean over both rooms,
both speakers and turns to both sides (level in third-octave bands from 100 Hz to 16 kHz, time below
1.5 kHz):

| Head turned by | Samples that follow | Level | Left-right level | Left-right time |
| ---: | ---: | ---: | ---: | ---: |
| 30° | 1024 | 0.19 dB | 0.31 dB | 5.5 µs |
| 30° | **2048** | 0.05 dB | 0.08 dB | 0.9 µs |
| 30° | 4096 | 0.01 dB | 0.01 dB | 0.1 µs |
| 90° | 1024 | 0.43 dB | 0.71 dB | 12.0 µs |
| 90° | **2048** | 0.11 dB | 0.19 dB | 0.8 µs |
| 90° | 4096 | 0.01 dB | 0.02 dB | 0.3 µs |
| 90° | no head tracking | 3.3 dB | 6.1 dB | 596 µs |

The worst single band with 2048 samples is 1.0 dB off, at 90°. 4096 samples would need twice the
memory for a tenth of a decibel.

- Facing forward, the sound is that of `Renderer`, bit for bit.
- A held angle is within -130 dB of direct convolution with the recording, or with the mix of two.
- A turn is within -110 dB of the straight-line movement described above.
- Clicks: sounds with nothing above 4 kHz were turned at 30 to 400 degrees per second, and what then
  appears above 5 kHz was measured in the worst millisecond. At 400 degrees per second, once round
  the whole circle or to and fro, it stays at least 74 dB below the sound in calls of 32, 128, 480
  and 1024 samples. An ideal turn, with new filters for every sample, gives 76 dB: the rest is in
  the recordings, whose neighbouring degrees differ more in some places than in others. A second
  measurement, with another noise and quicker changes of direction, found 69 dB. Switching the
  filters hard at each block gives 36 to 48 dB, so the measure does find clicks.

Share of one core of a Ryzen 9 5950X that was busy with other work, room of 0.5 s, blocks of 128
samples at 48 kHz:

| | Stereo | Seven speakers |
| :--- | ---: | ---: |
| `Renderer` | 0.34 % | 1.17 % |
| Facing forward | 0.36 % | 1.13 % |
| Held between two degrees | 0.60 % | 1.92 % |
| Turning at 90 degrees per second | 0.69 % | 2.19 % |
| Turning at 400 degrees per second | 1.00 % | 3.26 % |
| Dearest single block | 1.7 % | 4.2 % |
| Memory (`Renderer`) | 35 MB (10 MB) | 120 MB (34 MB) |

Run the tests with measured rooms, and the timing, as described at the top of
`crates/headstage-core/tests/turn.rs`.

## Limits

- **Only turning left and right.** The recordings hold no nodding and no tilting.
- **Only the two Cologne rooms.** Other rooms were recorded facing forward only.
- The late sound keeps its forward balance between the ears. After the first 43 ms the true balance
  changes by up to 2.6 dB with the direction (Control Room 1; 1.5 dB in Control Room 7).
- In Control Room 1 the recordings do not quite close the circle. From 359 to 0 degrees the left
  speaker moves by about 10 µs between the ears, as much as 2 degrees of turning, on top of the
  1 degree turned.
- At most 2048 samples follow the head at any sample rate, so at 96 kHz they last 21 ms.
- Changing the room needs a new `TurnRenderer`; it has no crossfade like `Renderer::swap`.

## The trackers

Two trackers can be built from bought boards, without soldering. Both show up as the same USB
MIDI device, which `crates/headstage-head` reads. Neither has been tested on hardware.

- [Wired](../firmware/head-tracker/README.md): one cable from the headband to the computer.
- [Wireless](../firmware/head-tracker-wireless/README.md): a battery on the headband and a radio
  link to a USB dongle.

With the wireless one, the way from the sensor to the computer's USB port takes this long.
**Computed, not measured:**

| | Usual | Worst |
| :--- | ---: | ---: |
| Sample to USB | 2.6 ms | 4.5 ms |
| Movement to USB, with the wait for the next sample | 3.6 ms | 6.6 ms |

A lost radio packet adds 2.1 ms. The sensor's own fusion filter, the computer and the sound
output come on top. The parts of the sum are in the tracker's README and in
`firmware/head-tracker-wireless/link/src/budget.rs`.
