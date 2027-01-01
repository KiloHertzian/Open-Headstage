# Open Headstage

**Speakers in a real studio, heard on the headphones you own.**

Headphones put the music inside your head. Open Headstage plays it through measurements of a real
control room, to sound like two loudspeakers in front of you. It is free and open source, it runs on
your own computer or phone, and it is written in Rust.

**[Hear it](#hear-it)** · **[What works today](#what-works-today)** ·
**[7.1 Cinema & Media Servers](#where-it-is-going--71-cinema--media-servers)** ·
**[How it works](#how-it-works)** · **[Take part](CONTRIBUTING.md)** · **[Roadmap](ROADMAP.md)**

> **Try it, break it, or share it:** Open Headstage is a free, telemetry-free Apache-2.0 passion project built in Sherbrooke, Quebec by **Tim Chaikhraziev** ([Telos Machina](https://telosmachina.ai)). If it makes your headphones more enjoyable for music, mixing, or late-night films, the best ways to help are **[starring the repository](https://github.com/KiloHertzian/Open-Headstage)**, posting a **[2-minute listening report or bug/feature issue](https://github.com/KiloHertzian/Open-Headstage/issues/new/choose)**, or sharing it on audio blogs and headphone / self-hosted home-theater forums.
>
> Technical architecture & write-ups on Telos Machina: **[English](https://telosmachina.ai/en/tools/open-headstage/)** · **[Français](https://telosmachina.ai/outils/open-headstage/)**

<p align="center">
  <img src="docs/images/linux-app-seat.jpg" alt="The Linux app, seen from the listening seat: a mixing desk with a loudspeaker on the left and one on the right" width="720">
</p>
<p align="center"><sub>The Linux app, with example data. The studio is an illustration adapted from a
photograph of a WDR control room, CC BY-SA 4.0 (<a href="LICENSES.md">credit</a>).</sub></p>

## Three programs, one engine

| If you | Use | What it does |
| :--- | :--- | :--- |
| mix or master on headphones | the **CLAP plug-in** | Checks your mix on virtual studio monitors, in REAPER or another CLAP host on Linux |
| listen to music, films or games on Linux | the **Linux app** | Adds an output to PipeWire. Everything you send there plays in the room |
| listen on a phone | the **Android app** | Plays your music files, private WAV/PCM audio-server streams, or apps that permit Android audio capture through the 3D room, with 8,054 AutoEq headphone curves, human ear selection, and custom `.irs` transients |

Early software: **you build it from source, there is no download yet.**

## Hear it

This takes the Linux app from nothing to music in a studio. You need Rust 1.87 or newer
([rustup.rs](https://rustup.rs)), a system with PipeWire, and headphones.

**1. Install what the build needs.**

```sh
# Arch
sudo pacman -S --needed git clang pkgconf libpipewire python-numpy python-scipy python-h5py
# Debian, Ubuntu (not tried on a clean install yet)
sudo apt-get install git clang pkg-config libpipewire-0.3-dev python3-numpy python3-scipy python3-h5py
```

**2. Build the app and fetch a studio.** The second command downloads the measurements of Control
Room 1 of the broadcaster WDR in Cologne, 86 MB, and turns them into a room.

```sh
git clone https://github.com/KiloHertzian/Open-Headstage.git && cd Open-Headstage
cargo build --release -p headstage-live
python3 tools/make_rooms.py CR1
```

**3. Set a safe level on your headphones' own output.** If the app ever quits, your player goes
straight to that output, at that volume.

**4. Start it.** Run `./target/release/headstage-live`, pick the room at the top of the window, then
choose **Open Headstage** as the output in your sound settings.

**5. Compare.** Switch between **Room** and **Bypass** while music plays. Both are equally loud, so
you judge the sound and not the level. Give it a few minutes: most ears need some time to place the
speakers outside the head.

For the plug-in and the phone, see [docs/building.md](docs/building.md). What did you hear? A
[listening report](https://github.com/KiloHertzian/Open-Headstage/issues/new?template=listening_report.md)
helps, good or bad.

## What works today

| Part | State |
| :--- | :--- |
| Linux app | **Works.** Measured rooms, four views, a limiter against clipping. The room can switch on only with chosen headphones, and off while Steam is open. It can correct your headphones. |
| CLAP plug-in | **Works.** Measured rooms, SOFA ear files, a ten-band headphone EQ, four DAW workflow modes (`Tracking EQ-only`, `Producing tight cue`, `Mixing full room`, `Mastering linear-phase`), and automatic offline-render bypass so virtual rooms and headphone EQ are never accidentally baked into a stereo or mono master; see [docs/brir-papers-and-workflows.md](docs/brir-papers-and-workflows.md). |
| Android app | **Works (personal experimentation).** Plays unencrypted WAV/PCM streams from your own self-hosted **Audio server** (PC/Mac/home server over private LAN or VPN, or local `127.0.0.1` in Termux), your own files (**My music**), and apps that permit Android `AudioPlaybackCapture` (**Other apps**), with headphone EQ, human ear selection, custom `.irs` transients, and an adjustable computed studio; see [apps/headstage-android/README.md](apps/headstage-android/README.md). |
| Headphone correction from a catalogue | **Works in the Linux and Android apps.** Pick your headphones by name among 8,054 measurements. In the plug-in, you set the EQ by hand or from a CSV file. |
| A room you can size yourself | **Works in Desktop and Android.** Adjustable computed studio (width, depth, speaker distance, angle, RT60 decay). |
| Choosing the ears that suit you, head tracking | **Works in Desktop and Android.** Six mirror-symmetrized SADIE II human ear profiles (`crates/headstage-ears`) plus `TurnRenderer` 360° HRTF angle interpolation (**off by default**), driven by an Android phone's 6-axis IMU or any 60 Hz OpenTrack UDP (`:4242`) tracker. |
| Films & multichannel audio in 5.1 and 7.1 | **Works in Desktop and Android.** On Linux, `Open Headstage films (7.1)` exposes a virtual 8-channel surround output for `mpv`, `VLC`, or browsers ([setup guide](docs/films.md)). For living-room TVs, `tools/jellyfin-tv-relay/` streams discrete 8-channel `7.1` PCM from a self-hosted **Jellyfin** server to the Android app with negative-lag ("read-ahead") lip-sync compensation. |
| In-app changelog & abuse-proof feedback | **Works across all apps.** Dated release changelog + pre-filled GitHub Bug Report / Feature Request composer with an explicit opt-in system & DSP diagnostics preview (off by default, zero background network calls or webhooks). |
| Height channels & more media servers | **Planned** (**Plex**, **Emby**, **Kodi** connectors, plus open **ADM BW64** and **IAMF / Eclipsa Audio** height channels), see the [roadmap](ROADMAP.md). |
| Windows, macOS | **Standalone & CLAP builds.** Native WASAPI loopback `.exe` + `.clap` on Windows x86_64; native Apple Silicon `.app` (CoreAudio + virtual loopback cable) + `.clap` on macOS. |

## How it works

In front of loudspeakers, each ear hears both of them. The far ear hears a speaker about 0.3 ms
later, quieter and duller, and then the walls answer. Your brain builds the soundstage from those
differences. Headphones remove them: the left ear gets only the left channel.

A **crossfeed** gives some of that back by mixing a little of each channel into the other. An **EQ**
corrects the tone of the headphones. Open Headstage uses the measurement of a whole room instead: a
dummy head sat in the listening chair, and microphones in its ears recorded each speaker. That gives
four impulse responses, one from each speaker to each ear, and your music is convolved with them.

```mermaid
flowchart LR
    M["Your music<br/>left and right"] --> C["Convolution<br/>2 speakers to 2 ears"]
    R[("Measured room")] --> C
    C --> H["Your headphones"]
```

- **No delay from the convolution.** The Linux app's limiter adds 1.5 ms.
- **It is light.** A measured room takes about 2.5% of one processor core on a laptop.
- **No account, no tracking.** The Linux and Android apps connect to the internet only after a click
  or tap: when you choose a headphone correction that is not on your device or whose file is damaged,
  or press "Download again". They then fetch that one correction from GitHub, which sees your network
  address and which headphone it is, as with any download. After that it works offline. The plug-in
  never connects.

**What to expect.** The recordings were made with a dummy head's ears. The closer yours are to them,
the better the speakers stay in front. For some people they sound too high, or too close. Fitting
the sound to your own ears comes next on the roadmap.

The engine, the signal path and the reasons behind them are in [ARCHITECTURE.md](ARCHITECTURE.md).
The peer-reviewed BRIR papers, DAW mastering-chain rules, and latency/phase tradeoffs are in
[docs/brir-papers-and-workflows.md](docs/brir-papers-and-workflows.md).

## How it is built

The engine is one Rust library, `crates/headstage-core`, shared by all three programs. The audio code
allocates no memory, takes no locks and touches no files, and a test build of the plug-in stops if
it ever allocates. Much of the code was written with AI assistants, directed and tested by a person. The
acceptance tests are written first and apart from the code, which has to pass them unchanged.

## Take part

You do not need to write code. Five minutes of listening with your headphones is useful, and so are
room measurements, translations and packages. If you do write code, there are
[small starter tasks](docs/good-first-issues.md) with a clear end. Everything is in
[CONTRIBUTING.md](CONTRIBUTING.md).

## Where it is going — 7.1 cinema & media servers

Beyond two-speaker stereo music and DAW mixing, Open Headstage is expanding into **full discrete `5.1` and `7.1` surround cinema on regular audiophile headphones** — without proprietary gaming-headset dongles or closed codecs:

- **Discrete 7-speaker binaural studios (`14` convolution paths + LFE):** Movies and multichannel `5.1` / `7.1` FLAC, WAV, or MKV files render through seven virtual studio loudspeakers (`FL, FR, C, SL, SR, BL, BR` plus `+10 dB` in-room LFE alignment) with causal minimum-phase low-frequency room calibration (`< 260 Hz`, leaving outer-ear pinna notches and ITD cues untouched above `320 Hz`).
- **Source players & self-hosted media servers:** Today you can route `mpv` or `VLC` directly into `Open Headstage films (7.1)` on Linux, play multichannel `5.1`/`7.1` FLAC files, or run the included **Jellyfin TV `7.1` Companion Relay** (`tools/jellyfin-tv-relay/`) so you can watch a film on a muted living-room TV while listening in discrete `7.1` on headphones with live **read-ahead lip-sync compensation** (`±10 ms` nudges inside a `4.4 s` PCM timeline buffer to cancel Wi-Fi, buffer, and wired/Bluetooth headphone delay). Next on the roadmap: native companion connectors for **Plex**, **Emby**, and **Kodi**, a multichannel CLAP surround bus, and open height channels via **ADM BW64** and **IAMF (Eclipsa Audio)**.
- **Licensing boundary on proprietary formats:** Open Headstage does not decode proprietary Dolby Atmos, DTS:X, or MPEG-H object layers (which require commercial patent/SDK licences). Standard discrete `5.1` and `7.1` PCM/FLAC/E-AC-3/TrueHD bed channels decoded by your own player (`FFmpeg`, `mpv`, `VLC`, `Jellyfin`) play cleanly. See [ROADMAP.md](ROADMAP.md) for stage-by-stage details.

## Story & how to support the project

Open Headstage began in Sherbrooke, Quebec as a solo passion project built by **Tim Chaikhraziev** at **[Telos Machina](https://telosmachina.ai)**, an independent, bootstrapped applied-engineering and automation company co-founded by Tim and his partner **David**.

Because our organization is completely self-funded and we build Open Headstage out of genuine love for acoustics, psychoacoustics, and clean real-time systems, **we are not asking for donations, sponsorships, or crowdfunding right now**. If Open Headstage helps you enjoy music, late-night movies, or headphone mixes, the support that means the most to us is:
- Sharing Open Headstage on **audio blogs, headphone communities, self-hosted media forums, or Mastodon / Reddit / Hacker News**,
- **[Starring the repository on GitHub](https://github.com/KiloHertzian/Open-Headstage)** so other listeners and DSP engineers can discover it,
- Filing a **[short listening report, bug report, or feature request](https://github.com/KiloHertzian/Open-Headstage/issues/new/choose)** (with optional opt-in system diagnostics right from the app).

## Credits and licence

The Rust engine, desktop app, CLAP plug-in, Android app, and companion tools are free, open-source software under the **[Apache License 2.0](LICENSE)**. Fonts, studio photographs, and acoustic measurement datasets keep their own open licences, documented in full in [LICENSES.md](LICENSES.md) and inside every app's *About and credits* screen:

- **Broadcast control-room measurements & studio photographs (WDR CR1 & CR7):** Philipp Stade, Benjamin Bernschütz and Maximilian Rühl (Audio Group, TH Köln, with Westdeutscher Rundfunk), [Zenodo 3930833](https://zenodo.org/records/3930833). Adapted room files and derived studio textures are licensed **CC BY-SA 4.0** (not Apache-2.0).
- **Human & dummy-head outer-ear HRTF profiles (`crates/headstage-ears`):** **SADIE II Database**, AudioLab, University of York (Cal Armstrong, Gavin Kearney et al., 2018; [Zenodo 12092466](https://zenodo.org/records/12092466), **Apache License 2.0**), together with **IoSR Real Room BRIRs**, Institute of Sound Recording, University of Surrey (J. Francombe, R. Mason et al., 2016, **MIT License**).
- **Headphone frequency-response corrections:** [AutoEq](https://github.com/jaakkopasanen/AutoEq) by Jaakko Pasanen (**MIT License**), compiled from measurements by Oratory1990, Crinacle, Amir Majidimehr (ASR), Rtings, and community contributors. Every profile names its measurement source inside the app.
- **Bundled SOFA ear example:** Subject 003 of the **CIPIC HRTF Database**, CIPIC Interface Laboratory, University of California, Davis (educational, research, and commercial use permitted with copyright attribution; courtesy written notice requested by UC Davis if distributed in a commercial product — see [LICENSES.md](LICENSES.md)).
- **Note on third-party non-commercial room datasets:** Optional community BRIR collections licensed under `CC BY-NC-SA 4.0` are **never** bundled in this repository or its releases; users who convert personal copies locally must keep them strictly for private, non-commercial listening.
- **Built with** [nih-plug](https://github.com/robbert-vdh/nih-plug), [egui](https://github.com/emilk/egui), [libmysofa](https://github.com/hoene/libmysofa), [realfft](https://github.com/HEnquist/realfft), [rubato](https://github.com/HEnquist/rubato), the [Inter](https://rsms.me/inter/) typeface (SIL OFL 1.1), and the permissive crates listed in [SBOM.md](SBOM.md).

<sub>Dolby and Dolby Atmos are trademarks of Dolby Laboratories. DTS and DTS:X are trademarks of DTS, Inc. Plex is a trademark of Plex, Inc. Jellyfin is a trademark of the Jellyfin contributors. REAPER is a trademark of Cockos Incorporated. Android is a trademark of Google LLC. Steam is a trademark of Valve Corporation. Other names belong to their owners. Open Headstage is an independent open-source project: none of these organizations made, tested, certified, endorses, or supports it, and their names are used strictly descriptively.</sub>
