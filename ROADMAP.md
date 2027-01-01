# Roadmap

Where the project is going, in order. There are no dates. The stages in `SPEC.md` hold the
detailed "done when" for the stereo work.

## Today: stereo, two virtual loudspeakers

Left and right are heard as two loudspeakers in front of you, in a measured room or from an ear
file, with no delay added by the engine. What works and what is still being built is in the table
in the [README](README.md#what-works-today).

## Surround

Surround is planned in stages: 5.1 and 7.1 first, then height channels, ADM BW64 files and
Ambisonics, then IAMF (Eclipsa Audio). Films in 5.1 and 7.1 [play in the Linux app](docs/films.md).
Nothing else of this is built yet.

| Stage | What | Done when |
| :--- | :--- | :--- |
| 1 | 5.1 and 7.1 as virtual loudspeakers, fed by desktop players (**works in the Linux app** via PipeWire `Open Headstage films (7.1)`), self-hosted **Jellyfin** TV companion streaming (**works in `tools/jellyfin-tv-relay/` + Android `v0.9.0+`** with read-ahead lip-sync), and additional media servers (**Plex**, **Emby**, **Kodi** — planned) plus a multichannel CLAP surround bus (planned) | each channel is heard from its own place, lip-sync offset locks cleanly against a muted TV, and automated tests verify channel isolation and level matching |
| 2 | Height channels (7.1.4), ADM BW64 files, Ambisonics | the same, from above; a test file renders the same every time |
| 3 | IAMF (Eclipsa Audio) | an IAMF file plays, and its patent licence text ships with the program |

Candidate building blocks, not yet tried: EBU [libear](https://github.com/ebu/libear) for ADM
(Apache-2.0) and [libiamf](https://github.com/AOMediaCodec/libiamf) for IAMF
(BSD-3-Clause-Clear, with the AOMedia Patent License 1.0).

### What is not promised

Open Headstage does not decode Dolby Atmos, DTS:X or MPEG-H. Dolby Atmos, DTS:X and MPEG-H objects
are not promised: they depend on licences that this project does not hold. Channels that your
system or your own licensed software has already decoded to plain PCM are another matter: stage 1
and 2 are about those.

### What the 7.1 stage still needs

- **The other programs.** The plugin declares stereo only, and the Android app takes two channels.
- **Rooms measured with seven speakers.** The film rooms of today turn two measured speakers into
  seven, which is an [approximation](docs/rooms.md#film-rooms-71).
- **Listening.** The tests check level, ear and timing. Nobody has written up a listening test yet.

What it costs the processor is measured in [docs/films.md](docs/films.md#what-it-costs).

## Alongside surround

- **Fit to your ears.** Pick among several ear sets by listening, blind, and keep the result.
- **Your own room.** A computed room with controls for size, distance and amount (being built),
  then import and guided capture of your own two-speaker measurement.
- **Head tracking.** The speakers stay put when you turn your head. No app does this yet. The
  [sound part](docs/head-tracking.md) works for the two Cologne studios. The code that reads a head
  tracker is in `crates/headstage-head`, and the firmware for a tracker built from bought boards is
  in [`firmware/head-tracker`](firmware/head-tracker/README.md), with a wireless one in
  [`firmware/head-tracker-wireless`](firmware/head-tracker-wireless/README.md). Neither is tested
  on hardware.
- **Windows and macOS.** Neither has been built or tested yet.
