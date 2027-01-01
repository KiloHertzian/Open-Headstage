# Licences

Open Headstage is free, open-source software under the Apache License 2.0 (file `LICENSE`).

The fonts, pictures and measurement data that come with Open Headstage keep their own licences.

## What is not under Apache-2.0

| What | Where | Licence |
| :--- | :--- | :--- |
| Studio pictures, built into the plugin window and optional classic Android view | `crates/headstage-ui/textures/`, `apps/headstage-android/.../studio.webp` | CC BY-SA 4.0 |
| Generic Android studio illustrations (`studio_mastering`, `studio_listening`, `studio_nearfield`, `studio_walnut`) | `apps/headstage-android/app/src/main/res/drawable-nodpi/` | Apache-2.0 (original unbranded Open Headstage artwork) |
| Pictures of the windows, which show them | `docs/images/` | CC BY-SA 4.0 |
| Room files converted from the WDR collection | not in this repository; `tools/make_rooms.py` makes them | CC BY-SA 4.0 |
| Inter typeface | `crates/headstage-ui/fonts/` | SIL Open Font License 1.1 (`Inter-LICENSE.txt`) |
| One measured ear set | `data/hrtf/subject_003.sofa` | CIPIC licence, below |
| Six people's ears and three dummy heads | `crates/headstage-ears/data/ears.bin` | Apache-2.0 (University of York) and MIT (University of Surrey), below |

## Studio pictures and rooms adapted from the WDR collection

The rooms and pictures adapted from the WDR control room measurements by Philipp Stade, Benjamin
Bernschütz and Maximilian Rühl are licensed CC BY-SA 4.0, not Apache-2.0.

> Adapted from "WDR control rooms" binaural room impulse responses and photographs by Philipp
> Stade, Benjamin Bernschütz and Maximilian Rühl (TH Köln, with Westdeutscher Rundfunk),
> <https://zenodo.org/records/3930833>. Original published as CC BY 4.0 (record) and CC BY-SA 3.0
> (paper). This adaptation is licensed CC BY-SA 4.0,
> <https://creativecommons.org/licenses/by-sa/4.0/>. Changes: listed below. No endorsement by the
> authors, TH Köln or WDR is implied.

Changes:

- **Pictures** (`textures/`): a new picture was generated from one of the collection's photographs
  and cut into desk, wall, wood and light textures. They show no real studio.
- **Room files** that this project converted for its own tests and apps: the two front
  loudspeakers and the forward head direction only, four channels at 48 kHz, some shortened, all
  level-matched. Whoever passes on a converted room passes on this credit and states the changes.
- **Film room files** (`tools/make_rooms.py --film`): the two front loudspeakers, each heard at
  several head directions to stand for seven loudspeakers, 14 channels at 48 kHz, the start cut so
  that all arrive together, level-matched, the centre's level adjusted. Credit and licence as for
  the other room files.
- **Head tracking files** (`tools/make_turn_rooms.py`): the two front loudspeakers at all 360 head
  directions, only the first 43 ms, four channels at 48 kHz, one direction after another,
  level-matched. Credit and licence as for the other room files.

No room recording is part of this repository. `tools/room-info/` holds facts about two studios,
written for this project, with the credit for their recordings. Get the original files from the
Zenodo record above; this project does not copy them.

## CIPIC ear measurements

`data/hrtf/subject_003.sofa` is subject 003 of the CIPIC HRTF database, by the CIPIC Interface
Laboratory, University of California, Davis. We acknowledge its use here. The file carries this
licence (its `License` attribute, unchanged):

> This is a copy of the original license: The Regents of the University of California hereby grant users permission to reproduce and/or use materials available therein for any purpose- educational, research or commercial. However, each reproduction of any part of the materials must include the copyright notice, if it is present. In addition, as a courtesy, if these materials are used in published research, this use should be acknowledged in the publication. If these materials are used in the development of commercial products, the Regents of the University of California request that written acknowledgment of such use be sent to: CIPIC- Center for Image Processing and Integrated Computing University of California 1 Shields Avenue Davis, CA 95616-8553

## Ears to choose from (`crates/headstage-ears`)

`data/ears.bin` is made by `tools/make_ears.py` from two collections. `data/CREDIT.txt` holds the
credit and says what was changed. It must go with every build that contains the crate, together with
the two licence texts beside it.

- **SADIE II Database**, University of York: six people (H6, H10, H12, H14, H18, H19) and the dummy
  heads KU100 (D1) and KEMAR (D2). Copyright 2018 The University of York, Apache License 2.0
  (`SADIE-LICENSE.txt`). The licence stands on the database's page, in Zenodo record 12092466 and in
  each file used.
- **Real Room BRIRs**, Institute of Sound Recording, University of Surrey: the direct sound of four
  rooms, for the dummy head Cortex Mk.2. Copyright (c) 2016 Institute of Sound Recording, MIT
  (`Surrey-LICENSE.txt`).

Nothing in it comes from the KU100 set of TH Köln named under "Ear Responses for Computed Rooms".

Rooms with other ears are changed copies of the room recordings: the recordings' licences still
apply to them.

## Headphone Corrections (`crates/headstage-eq`, `crates/headstage-eq-store`)

Everything here comes from the AutoEq repository, <https://github.com/jaakkopasanen/AutoEq>, at
commit `7ae0f56d53074872b028649617a22bbb4232feb7`. Its `LICENSE` file covers the repository and
begins:

> MIT License
>
> Copyright (c) 2018-2022 Jaakko Pasanen

The full text is in `data/AutoEq-LICENSE.txt` of both crates and must go with every build.

**In the app:**

*   **List of headphones** (`headstage-eq-store/data/catalogue.z`): names, who measured them and on
    what, made from AutoEq's files by `tools/eq_catalogue.py`. MIT, copyright (c) 2018-2022 Jaakko
    Pasanen. The 795 entries measured by Rtings are in the file, and search and listing leave them
    out: the terms Rtings publishes under have not been read yet.
*   **Target "AutoEq in-ear"** (`headstage-eq/data/autoeq-in-ear.csv`) and
    **target "HMS II.3 AutoEq in-ear"** (`headstage-eq/data/hms-ii3-autoeq-in-ear.csv`): unchanged
    files from AutoEq's `targets/` folder; the app adds the 8 dB bass shelf that AutoEq uses with
    them. MIT, copyright (c) 2018-2022 Jaakko Pasanen. AutoEq's README lists them as part of the
    project:

    > Collection of different headphone frequency response [targets](./targets) as numerical data

    The README of AutoEq 2.0.0 says where the project's own targets come from:

    > The target curves were developed by calibrating measurements against reference measurements by oratory1990 and Crinacle (IEMs) and modifying the Harman 2018 over-ear and 2019 in-ear targets with the calibration data.

    So their shape goes back to published Harman research. We rely on AutoEq's licence for them and
    found no statement from Harman.

**Not in the app or in this repository's files:** the corrections and measurements of single
headphones. The user's device downloads those of one headphone when the user picks it, from AutoEq's
repository. The measurements are by the people named in the list. The test files in
`headstage-eq/tests/fixtures` are invented by `tools/eq_fixtures.py` and are under Apache-2.0.

**Targets left out:** AutoEq's folder also has curves by others: Harman, oratory1990, JM-1, LMG,
diffuse field and more. We found no licence statement from their authors, so they are not
included. Users can import them from a file. The target that AutoEq used for a headphone comes with
the download of that headphone.

**Libraries:**

*   **biquad:** MIT OR Apache-2.0
*   **miniz_oxide:** MIT OR Zlib OR Apache-2.0
*   **ureq** (only with the feature `http`): MIT OR Apache-2.0. It brings **rustls** (Apache-2.0 OR
    ISC OR MIT), **ring** (Apache-2.0 AND ISC), **rustls-webpki** (ISC) and **webpki-roots**
    (CDLA-Permissive-2.0).

## Ear Responses for Computed Rooms

`crates/headstage-room` was tuned with `HRIR_L2702.sofa` from "Spherical Far-Field HRIR Compilation
of the Neumann KU100" by Benjamin Bernschütz (TH Köln, Zenodo 3928297). Neither that file nor a room
computed with it is part of this repository.

Zenodo record 3928297 gives CC BY 3.0. The file itself says "CC 3.0 BY-SA". A room computed with it
holds the data in changed form. Clear this up before distributing such rooms.

## Code of others

Every crate in `Cargo.lock` and the licence that it states is listed in `SBOM.md`
(`python3 tools/sbom.py`). The Android app has its own lock file,
`apps/headstage-android/rust/Cargo.lock`, and so have the two head trackers' firmware,
`firmware/head-tracker/Cargo.lock` and `firmware/head-tracker-wireless/Cargo.lock`.

Main parts:

| Part | Licence |
| :--- | :--- |
| nih-plug, nih-plug-egui | ISC |
| egui, egui_glow, eframe | MIT OR Apache-2.0 |
| glow | MIT OR Apache-2.0 OR Zlib |
| realfft | MIT |
| hound | Apache-2.0 |
| biquad, serde, crossbeam | MIT OR Apache-2.0 |
| libmysofa (a library of the system, not part of this repository) | BSD-3-Clause |

### Notices that travel with a program

A program that you pass on must carry the licence texts of everything inside it. Make them with:

```sh
python3 tools/notices.py plugin    # CLAP plugin and standalone program
python3 tools/notices.py live      # Linux app
python3 tools/notices.py android   # Android app (needs no Android tools, only cargo)
```

Ship every file of `target/notices/<build>/` inside the archive or the APK. If the download also
carries a system library such as libmysofa, add that library's licence.

The plugin builds include `option-ext` (MPL-2.0), used unchanged; its source is at
<https://crates.io/crates/option-ext>.

Only release builds are to be passed on. The Android **debug** APK holds the converted room files
and no notices: keep it on your own device.

### Checking licences

`deny.toml` holds the rules for [cargo-deny](https://github.com/EmbarkStudios/cargo-deny). Run all
of the commands, from the top folder:

```sh
cargo deny --workspace --locked check licenses sources
cargo deny --manifest-path apps/headstage-android/rust/Cargo.toml --config deny.toml --locked check licenses sources
cargo deny --manifest-path xtask/Cargo.toml --config deny.toml --locked check licenses sources
cargo deny --manifest-path firmware/head-tracker/Cargo.toml --config deny.toml --workspace --locked check licenses sources
cargo deny --manifest-path firmware/head-tracker-wireless/Cargo.toml --config deny.toml --workspace --locked check licenses sources
```

## Why there is no VST3 build

VST3 is off because the Rust bindings this build would use are GPLv3 (`vst3-sys`). The project
builds CLAP.

## The old tag `v0.2.0`

The tag `v0.2.0` holds a built copy of
[clap-validator](https://github.com/free-audio/clap-validator), a tool that is not part of Open
Headstage, under its own licence:

```
Copyright © 2022 Robbert van der Helm

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the “Software”), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

The same tag also points, through Git LFS, at `data/hrtf/SADIE_II.zip`, a file of about 233 MB named
after the SADIE II ear measurement database (University of York). It could still be downloaded on
2026-12-27. Open Headstage does not use it, the Apache licence does not cover it, and its own terms
apply.
