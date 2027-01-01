# Open Headstage 2: Specification

Status: draft, 2026-12-26. Replaces the "Future Vision" and phase lists where they disagree.
`ARCHITECTURE.md` describes the code as it is.

## Goal

Stereo played on headphones should sound like a pair of good speakers in a room, out in front of
the listener, with no added delay. It runs as a CLAP plugin in Reaper first. The same engine later
serves everything the computer plays.

## Starting point

Version 0.1.0 loaded a SOFA file but never passed its filters to the convolution engine, so
un-bypassed output was silent. Its tests covered the parts, not the path from file to ear.
WHY it matters: every stage below therefore ends in a test of the whole path.

Stage 2 connected them (2026-12-26): `tests/clap/test_plugin.py` drives the built CLAP the way a
host does and compares its output with the SOFA file. `tests/reaper/test_reaper.py` does the same through
REAPER's own offline render. Not checked yet: live playback in REAPER, and listening.

## Structure

| Part | Holds | Must not hold |
|---|---|---|
| `crates/headstage-core` | convolution, filter swap, room model, level matching | plugin, GUI, file or C code |
| `crates/headstage-eq` | headphone correction: AutoEq files, target curves, fitting, the filters | plugin, GUI, file or network code |
| `crates/headstage-eq-store` | list of headphones, search, downloads kept on the device, the choice | GUI, signal processing |
| `crates/headstage-room` | the computed room: from sizes and ear responses to four filters | plugin, GUI, sound device, C code, file reading |
| plugin (`src/`) | parameters, file loading, state, host latency report | signal processing |
| GUI | reads and sets parameters | anything the audio depends on |

Not yet so: level matching and the filter delay are in the plugin (`src/dsp/`). The plugin's own
ten-band EQ is there too; it takes its filter formulas from `headstage-eq`. Of the apps,
the laptop app and the Android app use the two correction crates so far.

## Stages

| # | Stage | Done when |
|---|---|---|
| 1 | Audio engine | `cargo test -p headstage-core --release` passes, `tests/acceptance.rs` unchanged |
| 2 | Working plugin | An offline render through the built CLAP shows the level and time differences in the SOFA file at +30 and -30 degrees; it loads in Reaper |
| 3 | New GUI | One window, four views of the same settings: Plan, Seat, Ears, Knobs; every control works in Reaper from every view that shows it |
| 4 | Room sound | Measured studios as presets, plus a computed room for size, distance and amount; dry and wet level-matched |
| 5 | Fit to your ears | Blind listening test over several HRTF sets; the pick is saved with its score |
| 6 | Your real room | Import of a measured two-speaker, two-ear response; capture guided in the app |
| 7 | All sound | The same engine outside the DAW. Linux first, headphones, plain window; built right after stage 2 |
| Later | Head tracking | Sensor study first; the engine's filter swap is built for it from stage 1 |

### Stage 4: the computed room

`crates/headstage-room` computes a room from its size, the place of the speakers, the decay, how much
faster highs die, and the amount of room sound. The first echoes come from the geometry, each heard
through the ear set from its own direction. A diffuse tail follows them. The plugin does not use it
yet, and nobody has listened to it yet.

Measured 2026-12-27 against the two WDR studios, each computed at its own size, with ear responses of
the same type of dummy head (KU100). The speaker places come from the source positions in the studios'
SOFA files: Control Room 1 has its speakers at 2.44 m and 35.7 degrees. In Control Room 7 the two
differ (2.65 m at 30.4 degrees, 3.11 m at 25.4 degrees), and the computed room, whose two speakers
always stand alike, used their average: 2.88 m at 27.9 degrees.

| | Control Room 1 | computed | Control Room 7 | computed |
|---|---|---|---|---|
| Direct sound over the rest, near ears | 5.0 dB | 4.6 dB | 6.4 dB | 5.6 dB |
| Energy from 5 to 80 ms, against the first 5 ms | -5.0 dB | -4.8 dB | -5.7 dB | -5.8 dB |
| Decay (T20) in the octaves from 250 Hz to 8 kHz | 0.22 to 0.24 s | 0.19 to 0.25 s | 0.21 to 0.32 s | 0.21 to 0.26 s |
| Decay at 125 Hz | 0.27 s | 0.23 s | 0.40 s | 0.26 s |
| Third-octave tone, 157 Hz to 12.7 kHz, off by (rms / worst) | | 2.1 / 4.3 dB | | 2.4 / 5.8 dB |
| Echo density at 5 ms (1 = as dense as noise) | 0.76 | 0.55 | 0.87 | 0.50 |

All rows but the last are printed by `tests/real_room.rs`. The room files' JSON does not hold the
speaker distance: add `speaker_distance_m` and the angle above to a copy to get these figures. Without
them the test uses the default distance, 1.6 m, and the direct sound comes out about 4 dB too strong.

- One render took about 35 ms for the default room on a busy desktop computer, and 90 to 140 ms for the
  largest rooms with 2 s of decay. The slowest of 712 test rooms (the ends of every range, and random ones) took 443 ms. Rates above 48 kHz take
  longer, up to 1 s at 384 kHz.
- Known differences: the highs and the bass die sooner than in Control Room 7, fewer echoes than a
  real room in the first 10 ms, and floor echoes mostly louder than in the studios. The desk is only
  modelled for speakers nearer than 2.8 m. Every room is a box.
- In the studios many first echoes are weak: 22 of 32 (floor, ceiling and side walls, both ears) are more than 22 dB
  below the direct sound, the weakest 30 dB.
- The computed speakers send less sound to the side and to the back, as real ones do. WHY: a version
  with louder early echoes had 2 to 3 dB too much room sound against both studios.
- Still open: controls in the plugin, level matching there, a listening test.

## Musts

- `process` never allocates, locks, frees, logs or does file work. WHY: any of these can miss the
  audio deadline and click.
- Loading a state while playing does no file work under the plugin lock. WHY: nih-plug calls
  `initialize` and `reset` with `process` waiting. The sound goes on, then fades to the new filters.
- An offline render waits for new filters, so that every render of a project is the same. This needs
  a host that sets the offline mode before it activates the plugin. In REAPER 7.86 two renders of a moving
  speaker are identical.
- The engine adds zero samples of delay at any host block size, and keeps the same output however
  the host splits its blocks.
- Filters are prepared off the audio thread, swapped in without a click, and the old set is handed
  back to be freed elsewhere.
- Bypass turns off the speaker simulation only; EQ and output gain stay on. It is level-matched:
  K-weighted pink noise from 20 Hz to 20 kHz, averaged over identical and unrelated channels. WHY:
  louder sounds better, which makes comparisons lie.
- Speaker angles: the app shows left as negative; SOFA counts left as positive. Convert once, in
  the plugin, with a test.
- Any filter delay in the SOFA file is applied, not dropped. WHY: it carries the time difference
  between the ears. libmysofa gives it in samples at the opened rate, not in seconds.
- Without a SOFA file, or with one that fails to load, the sound passes through unchanged.
- After each swap, the audio thread collects the old filter set with `take_retired` and queues it; it
  is freed off the audio path. The engine refuses a new set until the old one is collected.
- GUI: Seat opens first, then the last view used. Graphite is the default look; green and paper can be chosen.
- `headstage-core` stays free of desktop-only code. WHY: a phone version should be able to use it as it is.
- Measured rooms carry their credit in the app. WHY: CC BY licences require it.

## Headphone correction

The user picks a headphone from the AutoEq database once; after that it works offline.

- The default is no correction: "my headphone amp already corrects this". WHY: two corrections on
  top of each other sound wrong.
- Search and listing offer 8,054 measurements. The list comes with the app (50 KB), so search needs
  no network. It belongs to one commit of AutoEq, and downloads come from that commit.
- The list also holds 795 measurements by Rtings, which are not offered. WHY: the terms Rtings
  publishes under have not been read yet.
- Tests use invented headphones (`tools/eq_fixtures.py`). WHY: the repository holds no one's
  measurements.
- Picking a headphone downloads two files, together about 44 KB for the HD 650. Nothing else is
  fetched, and nothing is fetched again unless the user asks or the stored file is damaged.
- Requests carry the name "open-headstage" and nothing about the user or the device.
- Each app gives the folder and the network. The feature `http` has a small client for desktop.
- A target belongs to the device ("rig") a headphone was measured on and to its form. With any
  other pair the app must show the warning from `TargetCurve::mismatch`.
- Without a target, AutoEq's published correction is used as it is. With one, `fit` computes a new
  correction: at most 6 dB of boost, taken back by the preamp, and nothing narrower than Q 2 above
  8 kHz.
- For the 2,035 entries by crinacle, AutoEq has the correction and no measurement, so no
  target can be chosen.
- Only targets with a licence that allows it come with the app: two for in-ears. There is none for
  over-ears; `LICENSES.md` says why. Users can import their own.
- Changing the correction, and turning it on or off, fades over 20 ms. `loudness_db` tells how much
  louder or quieter a correction is, so that on and off can be matched.

Compared with AutoEq's own corrections for 20 headphones (2026-12-27), same target, average
distance from the target in dB (root mean square):

| | No correction | AutoEq | `fit` |
|---|---|---|---|
| 20 Hz to 10 kHz | 2.90 | 1.05 | 0.99 |
| 20 Hz to 20 kHz | 3.73 | 2.06 | 1.89 |

The two corrections differ by 0.38 dB on average up to 10 kHz. `fit` was clearly worse for one, the
Etymotic ER4SR (1.89 against 1.28). A fit takes 0.3 to 0.5 s on a desktop computer. Not checked:
listening, and the time on a phone.

## Films in 5.1 and 7.1

In the laptop app only. `docs/films.md` is for the person who watches; these are the rules.

- Films have an output of their own with eight channels (FL FR FC LFE RL RR SL SR). WHY: the output for
  music stays stereo, so no player mixes music up to 7.1 or a film down to stereo for it.
- The sound path for music stays bit for bit as it was, and pays for films only while something plays
  into the film output or listens to the headphones' output.
- The film output is never made the default by the app, never listed as an output, and never used for
  the app's own sound.
- The bass channel goes to both front speakers at +4 dB each. WHY: it is meant to be 10 dB louder than
  the others, and the two speakers together make up 6 dB of that.
- Without a room, a film is mixed down: the front as it is, 0.707 of the centre in both ears, 0.707 of
  the side and back speakers in the ear on their side, no bass channel. The room is as loud as this
  mix, measured like the stereo rooms, and has the same delay.
- Volume, bypass, rules, correction, headroom and the limiter's ceiling are those of the music.
- Each output has its own limiter. Both at once can add up to more than full scale in the sound system.
- The surround speakers of a 5.1 film play where the player says, at the side or at the back. Not
  decided: whether they should always play at the side. VLC names every 5.1 surround "back".

## Must-nots

- No VST3 build: the Rust bindings this build would use (`vst3-sys`) are GPLv3.
- No HRTF set ships in the repo or a release until its licence allows it. The bundled
  `data/hrtf/subject_003.sofa` does; see `LICENSES.md`.

## Not decided

- GUI (stage 3): whether to stay on `egui`. Not checked.
- Phone version (Android): how much room sound to keep. 100 ms until a listening test says otherwise.
