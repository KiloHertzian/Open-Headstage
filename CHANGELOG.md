# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.8] - 2026-12-31

### Changed
- **Clean public edition & 4-platform automated release builds:** Decoupled platform-specific experimental modules from the public source tree, enforced neutral `127.0.0.1` stream defaults out of the box, and added automated Android `.apk` packaging alongside Windows `.zip`, macOS `.zip`, and Linux `.tar.gz` archives on GitHub Releases.

## [0.9.7] - 2026-12-31

### Added
- **Dual-path Direct Wi-Fi LAN + private VPN automatic stream failover:** Android `StreamFeed` and multi-interface `--bind` relays now support comma-separated endpoint lists (`http://<lan-ip>:port/stream,http://<vpn-ip>:port/stream`), probing direct 5 GHz Wi-Fi LAN first (`900 ms` timeout) for zero userspace-VPN relay jitter at home and automatically failing over to the encrypted VPN endpoint when on cellular away from home.

### Fixed
- **Native-queue-aware anti-jitter buffering:** `StreamFeed` now queries lock-free native Rust DSP queue occupancy (`Native.queuedFrames`) and uses a `64 KB` read buffer, re-priming only if the `1.0 s` Rust queue genuinely drains below `15 ms` rather than stalling playback after routine Wi-Fi packet bursts.

## [0.9.6] - 2026-12-31

### Fixed
- **Zero-jank Android UI & non-blocking room/stream startup:** Cached parsed room `.json` metadata in RAM by `mtime`, skipped redundant FUSE asset copies on cold launch, moved asset extraction off the UI thread, and removed blocking `pending.get()` / `Thread.sleep()` calls on the main thread when starting playback or adjusting stream buffers.
- **Audio-server high-load dropout fix & latency cut:** Raised idle-silence keepalive detection to `250 ms` (preventing false 20 ms zero-splicing under server CPU load), enforced single-clock HTTP framing, cut server pre-roll latency from `280 ms` to `40 ms`, added `DSCP CS5` Wi-Fi WMM high-priority packet tagging, and fixed automated Windows/macOS/Linux release packaging on GitHub Actions.
- **Expanded Android 7.1 surround DSP queue & clearer CPU benchmark label:** Increased `FILM_QUEUE` to `48,000` frames (`1.0 s`) and renamed the Details developer profiler button to *Benchmark CPU & battery (cycles all rooms)*.

## [0.9.5] - 2026-12-31

### Added
- **In-app dated Changelog:** Every release with its calendar date and summary is now readable directly inside the Android app (*More → What's new (Changelog)*) and Desktop / CLAP (*Guide → Dated Changelog*).
- **Abuse-proof Bug Report & Feature Request composer with opt-in diagnostics:** Users can file bug reports, feature ideas, or listening notes via pre-filled GitHub issues with zero background telemetry and zero open webhooks. An explicit opt-in checkbox (off by default) lets users inspect and attach anonymised system, audio-pipeline, and DSP health diagnostics (app version, OS/ABI, sample rate, buffer size, active room kind, limiter & True-Peak clip counters, and xruns — with zero IPs, serials, or file paths).
- **Documentation, licensing guide & 7.1 media-server roadmap:** Updated `README.md`, `ROADMAP.md`, and GitHub issue templates with dataset licensing boundaries, project story & credits (Tim Chaikhraziev · Telos Machina), and the media-server roadmap (Jellyfin 7.1 companion today; Plex, Emby, Kodi, and ADM BW64 / IAMF next).

### Fixed
- **Native PipeWire silent-sink isolation & idle clock pacing:** Self-hosted audio-server relays now pace 1.0× real-time 20 ms silence chunks while upstream monitors are idle so mobile AAudio buffers never starve during pause or startup.

## [0.9.0] - 2026-12-30

### Added
- **Discrete 7.1 surround engine on Android:** `5.1` (6-channel) and `7.1` (8-channel) streams and files now render through all seven discrete virtual studio loudspeakers (`Renderer<7>` and `360°` `TurnRenderer<7>`) plus `+10 dB` in-room LFE alignment on Android.
- **Jellyfin TV 7.1 Companion WAV Relay (`tools/jellyfin-tv-relay/`):** Self-hosted companion server that watches active Jellyfin TV playback, decodes `5.1`/`7.1` tracks to 8-channel 48 kHz PCM on demand (`0%` CPU when idle), maintains a `4.4 s` PCM timeline ring buffer, and provides live negative-lag ("read-ahead") lip-sync nudges (`POST /offset`, `±10 ms` / `±50 ms` with 10 ms raised-cosine crossfades) to cancel Wi-Fi, buffer, and wired/Bluetooth headphone latency.

## [0.8.0] - 2026-12-30

### Added
- **360° HRTF angle interpolation (`TurnRenderer` wired in Desktop & Android):** Sub-sample onset-aligned 1°-step 360° BRIR rotation tables for stereo and 7.1 rooms with zero audio-thread heap allocations, disabled by default.
- **Android 6-axis IMU head tracker:** Drift-free `TYPE_GAME_ROTATION_VECTOR` yaw tracking for local on-phone 360° rotation and 60 Hz OpenTrack UDP (`:4242`) streaming to Desktop.
- **Causal minimum-phase low-frequency room bass transfer:** Optional `< 260 Hz` minimum-phase LF contour alignment (`0.00 dB` at `>= 320 Hz`) so outer-ear pinna notches, ITD, and ILD cues remain untouched.

## [0.7.5] - 2026-12-30

### Added
- **4× oversampled ITU-R BS.1770 True-Peak (`dBTP`) meter & clip latch:** Detects inter-sample DAC reconstruction peaks (`>= -0.1 dBTP`) after the output limiter across Desktop, CLAP, and Android.
- **User preset snapshots:** Automatic last-session persistence plus 1-tap *Save / Load* snapshot presets.
- **Cross-platform `cpal` clock-drift servo:** Hermite fractional resampling drift servo and hot-plug recovery for Windows (WASAPI) and macOS (CoreAudio).

## [0.7.3] - 2026-12-29

### Added
- **Four DAW CLAP workflow modes & offline-render guard:** *Tracking* (0 ms IIR EQ-only), *Producing* (0 ms + 14 ms tight speaker cue), *Mixing* (0 ms full room + min-phase EQ), and *Mastering* (21.3 ms PDC linear-phase FIR EQ + full room), plus automatic bypass during offline DAW bounce/export so virtual rooms are never accidentally baked into stereo masters.
- **Academic BRIR papers guide & generic studio scenes:** Built-in psychoacoustics reading room and four original Apache-2.0 studio illustrations.

## [0.7.0] - 2026-12-28

### Added
- **Self-hosted WAV/PCM Audio server player:** Anti-jitter pre-buffer, `+6 dB` limiter-protected makeup Gain slider, silent virtual-sink speaker isolation check, and private custom speaker transient (`.irs` / `.wav`) convolution slot.

## [0.6.0] - 2026-12-27 — Earlier milestones

### Added
- **Laptop app, films in 5.1 and 7.1:** A second output, "Open Headstage films (7.1)", plays films from seven speakers around you. Choose it once in the player. A page in the window has the film rooms, the program that plays and the level of each speaker. Without a film room you hear a plain stereo mix. Music sounds as before. Height channels are not decoded. `docs/films.md` says how to set up VLC and mpv, and what each sends.
- **Head tracking, the sound (no app uses it yet):** `TurnRenderer` in `crates/headstage-core` keeps the loudspeakers in place while the head turns left and right, without added delay. `tools/make_turn_rooms.py` makes its files for WDR Control Rooms 1 and 7. How it works, with measurements: `docs/head-tracking.md`.
- **Head tracking, reading the head (no app uses it yet):** `crates/headstage-head` reads our own tracker over USB MIDI, or anything that sends opentrack's UDP format, so that a webcam or a phone can stand in. It sets the centre, smooths, can predict, and eases back to the front when the readings stop.
- **Head tracker firmware (not tested on hardware):** `firmware/head-tracker` turns a SparkFun LSM6DSV16X board and an Adafruit QT Py RP2040, joined by one cable without soldering, into a USB tracker.
- **Wireless head tracker firmware (not tested on hardware):** `firmware/head-tracker-wireless` turns a SparkFun nRF52840 board with a battery and the same sensor board into a radio headband, and a Seeed XIAO nRF52840 into its USB dongle. The computer sees the same tracker as the wired one.
- **Laptop app, correction for your headphones:** Search 8,054 measurements by name and pick yours. The correction is downloaded once and then works offline, also after a restart. "Corrected" and "not corrected" compare at equal loudness. It plays in the room and without it. Another target can be chosen or imported from a CSV file. "None" is the default and changes nothing in the sound. The app connects to the internet only after a click: when the correction you choose is not on your computer or its file is damaged, or when you press "Download again". With the rule "Only with these headphones", the correction rests while the sound goes elsewhere, and the page says so.
- **Android app 0.5.0, other ears:** Under the room, "Heard with" opens a list: "Recorded" and six other people. Their ears replace those of the dummy head that the room was recorded with, at the same loudness. A room of your own stays as recorded.
- **Android app, softened rooms:** Where the room files hold softened copies of the Surrey office, classroom and seminar room, each is listed after its original, to compare by ear. They go through one filter, which lifts the highs and around 300 Hz and takes away around 3 to 5 kHz.
- **Android app, bass and treble at a glance:** A line on the main screen says so when a slider is not at 0, and opens the sliders. Both sliders have a mark at 0.
- **Other ears for a measured room (in the Android app, so far):** `crates/headstage-ears` exchanges the ears of the dummy head that a room was recorded with for those of one of six people, in the first 43 ms. "Recorded" changes nothing. `cargo run --release -p headstage-ears --example try_ears -- ROOM.wav FOLDER` writes a room with each of them, to compare. `tools/make_ears.py` makes the data from published measurements.
- **Bright rooms:** `tools/soften_rooms.py` takes the colour of dummy head and loudspeaker out of the Surrey office, classroom and seminar room.
- **Two studios with one command:** `tools/make_rooms.py` downloads the measurements of WDR Control Rooms 1 and 7, checks them and converts them to room files.
- **Laptop app, rules for the room:** The room can be on only with chosen headphones, and off while Steam is open. The window says whether the room is on and why not. The switch by hand wins until the headphones or Steam change. Without a window: `only-with`, `off-for-steam`, and `room_on` and `reason` in `status`.
- **Laptop app in the background:** `--background` starts it without a window. Starting it again opens the window, closing the window keeps the sound, and "Quit" stops it. `packaging/linux` has a systemd user unit, and the menu entry, which was in `apps/headstage-live`.
- **Laptop app, new window:** The app for the Linux desktop has the window of the plugin: Seat, Plan, Ears and Knobs, three looks and output meters. It shows only what the app can do.
- **Laptop app, memory:** It remembers the room, the output, the bypass, the volume, the view and the look. A damaged settings file makes it start quietly, at -30 dB. `--room` and `--output` still win, for that run only.
- **Laptop app without OpenGL:** The sound runs without a window, and a desktop message says so.
- **Headphone corrections (in the laptop and Android apps, so far):** `crates/headstage-eq-store` finds a headphone among 8,054 measurements of the AutoEq database, also with typing mistakes and without a network. Picking one downloads it once; after that it works offline. A damaged file is noticed and downloaded again. "No correction" is the default. The 795 measurements by Rtings are not offered until their terms have been read. The test files hold invented headphones.
- **Target curves (in the laptop and Android apps, so far):** `crates/headstage-eq` fits a correction to a target curve, with at most 6 dB of boost, and warns when a target was made for another measuring device. Two in-ear targets from AutoEq are included; others can be imported from a CSV file.
- **`headstage-eq` tool:** Searches, downloads and shows corrections on the command line: `cargo run -p headstage-eq-store --features http -- --cache FOLDER search hd650`.
- **Computed rooms (no controls in the plugin yet):** `crates/headstage-room` computes a room from its size, the place of the speakers, the decay and the amount of room sound. Its tool `write_room` writes the result as a room file in the same format as the measured rooms. It needs a set of ear responses, which `tools/ears.py` makes from a SOFA file. `SPEC.md`, stage 4, compares two computed rooms with the real studios.
- **Android app, correction for your headphones:** Search the same 8,054 measurements by name and pick yours, under "Headphones". The correction is downloaded once and then works offline, also after a restart. "Corrected" and "Not corrected" compare at equal loudness. It plays with your own files and with other apps, in the room and in bypass. Another target can be chosen or imported from a CSV file. "No correction" is the default and changes nothing in the sound. The app connects to the internet only after a tap: when the correction you choose is not on the phone or its file is damaged, or when you press "Download again".
- **Android app, other apps:** The Android app can play the sound of other apps through the room, on Android 12 or newer. The original is silenced, so nothing is heard twice. It needs one adb command, once; the app shows it. The screen shows the delay, and names apps that do not allow capture. Limits are in `apps/headstage-android/README.md`.
- **New window:** Four views of the same sound: Seat, Plan, Ears and Knobs. Three looks. Output meters. The project remembers view, look and size.
- **Room list:** Choose a measured room in the window, with its size and credit.
- **Resizing:** Drag the bottom right corner. The size that old projects saved is kept where it fits 900 x 560 to 1700 x 1050.
- **Measured rooms:** The plugin can play a measured studio room instead of a SOFA file. A room is a 4-channel, 32-bit float WAV file (left speaker to left ear, left to right, right to left, right to right) in `open-headstage/rooms/presets` in the user's data folder, or in the folder that `OPEN_HEADSTAGE_ROOMS` names. It plays at any sample rate, at the loudness of bypass. The angles have no effect on it. The project stores the room's file name; if the file is missing, the SOFA file plays.
- **Speaker simulation:** The plugin now plays through the convolution engine in `crates/headstage-core`, with the filters of the chosen SOFA file, at zero latency. Before, un-bypassed output was silent.
- **Filter delays:** Delays that a SOFA file stores apart from its filters are applied.
- **Status line:** The window shows which SOFA file is loaded, or why it failed.
- **`rt-check` feature:** Debug builds abort when `process()` allocates memory.

### Changed
- **Laptop app, clean sound at every volume:** Everything plays 7 dB below the original sound, and a limiter that looks ahead 1.5 ms holds peaks at -1 dBFS. Before, loud music in a room was distorted at full volume.
- **Laptop app, one loudness:** Every room, "No room" and bypass are equally loud, whatever the room file's own level is.
- **Laptop app, second start:** Opens the window of the running program instead of an error. If that program cannot open one, a message says why. A copy with `--no-window` still refuses.
- **Laptop app at rest:** The window is drawn again only when something changes, at most once a second while you work in another window, and on X11 not at all while it is minimised.
- **Speaker controls:** The window has one angle and one height for both speakers, mirrored. The four parameters stay, so a host can still automate each speaker, and old projects sound the same.
- **Standalone settings:** Saved when the window closes, instead of with a button. View, look, size and the name of the correction are saved too.
- **Importing a correction:** Fills the ten bands at once and switches the correction on. A file with an error changes nothing.
- **Bypass:** Turns off the speaker simulation only, with a 20 ms crossfade and matched loudness. EQ and output gain stay on.
- **No SOFA file, or one that fails to load:** The sound passes through unchanged.
- **Moving a speaker:** New filters are prepared in the background and faded in. Offline renders wait for them.

### Removed
- **"Save Settings" button:** In a host, the project keeps the settings. The defaults of new plugin instances now come from the standalone application only.
- **System Settings:** The audio host and device lists did nothing. The standalone application takes these as command-line options.

### Fixed
- **Quick taps on a slider:** A tap that is over before the window is drawn again now moves the slider.
- **Unsaved choices:** Choosing a room, an ear file, a correction, a view or a look in the window marks the project as changed, so the host asks to save it. For this, the plugin has one more parameter, "Window Choice". It is hidden and does nothing to the sound.
- **No usable OpenGL:** The host goes on without the window, and the log says why. Before, it was ended.
- **Memory of closed windows:** Opening and closing the window again and again no longer takes more and more memory (Linux).
- **Seat:** Says nothing about the speakers when none are simulated.
- **Curve of band-pass bands:** Is drawn as it sounds.
- **Missing files:** "No room" lets go of a room that is not there any more. An ear file that failed is shown as "Not loaded", with the reason.
- **Small window:** The short name of a room keeps the part that tells it apart, and the correction page keeps its curve or says that it needs a larger window.
- **Paper look:** The output meters can be seen.
- **List of dependencies:** `SBOM.md` is complete. `tools/sbom.py` writes and checks it.
- **EQ crash:** Unused EQ bands started at 0 Hz, which stopped the host. They now start at 1000 Hz, Q 0.7, 0 dB, also in projects saved before, and no setting can crash at any sample rate.
- **EQ smoothing:** Its speed no longer depends on the host's block size.
- **Loading a preset while playing:** The sound goes on without a gap.
- **Memory leak:** Closed instances are freed.

### Changed
- **Documentation:** Redesigned the Mermaid.js diagrams in `README.md` for improved visual clarity, color contrast, and maintainability.
- **Documentation:** Replaced the single architecture diagram in `README.md` with two new, more detailed Mermaid diagrams for "High-Level Architecture" and "Real-time Audio Signal Flow". This provides a clearer and more aesthetically pleasing overview of the project.

### Fixed
- **File Dialog:** Corrected the usage of the `egui-file-dialog` library to ensure that file dialogs for loading SOFA and AutoEQ files now appear correctly. This was a critical regression.
- **Slider Reset:** Refactored all main panel sliders to use the idiomatic `nih_plug_egui::widgets::ParamSlider`. This fixes the double-click-to-reset functionality, which was previously broken.

### Changed
- **UI Polish:** Implemented a series of high-priority UI refinements to improve usability and aesthetics:
    - **Main Sliders:** All main sliders (Master Output, Speaker Azimuth, Speaker Elevation) can now be double-clicked to reset them to their default values.
    - **Headers:** Increased the font size of all section headers in the main panel and EQ editor for better readability.
    - **EQ Buttons:** The "Apply" and "Cancel" buttons in the EQ editor are now 50% larger, making them easier to click.
    - **EQ Visualizer:** The placeholder for the EQ curve visualization is now 40% taller in preparation for its implementation.
- **EQ Editor:** Overhauled the slide-out parametric EQ editor panel:
    - **Q-Factor Control:** The Q-factor `DragValue`'s label can now also be double-clicked to reset the value to a default of 0.7.
    - **Layout:** Added fixed spacing between controls to prevent the layout from shifting during value changes, creating a more stable and visually consistent experience.