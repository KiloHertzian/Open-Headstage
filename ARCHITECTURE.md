# Open Headstage Architecture

This document provides an overview of the Open Headstage plugin architecture, intended to guide AI agents and human developers in maintaining and extending the project.

## 1. Overview

Open Headstage is an open-source, multiplatform binaural speaker simulation application. Its primary goal is to provide a high-quality, flexible tool for experiencing stereo audio over headphones as if listening to physical speakers in a well-defined acoustic space.

The project is developed as a **standalone application first**, targeting Linux, Windows, and macOS. This standalone version serves as the primary platform for development, debugging, and use. The core logic is also planned to be bundled as a **CLAP plugin** for use in digital audio workstations (DAWs), although this is considered an experimental, secondary goal.

The application processes stereo audio input, applies binaural spatialization using Head-Related Transfer Functions (HRTFs) or a measured room, and applies a 10-band parametric headphone equalizer.

## 2. Tech Stack

*   **Core Language:** Rust (2024 Edition)
*   **Plugin Framework:** `nih-plug` (Used for its audio processing abstractions and standalone application wrapper)
*   **Plugin Formats:**
    *   **Standalone:** The primary build target.
    *   **CLAP (Experimental):** Bundling is supported, but full DAW compatibility is under development.
    *   **VST3 (Disabled):** VST3 is off because the Rust bindings this build would use are GPLv3.
*   **DSP Libraries:**
    *   `crates/headstage-core`: Our own zero-delay convolution engine. It knows nothing of plugins, files or the GUI.
    *   `crates/headstage-rooms`: Lists and loads measured rooms and converts them to the host's sample rate.
    *   `crates/headstage-eq`: Headphone corrections: AutoEq files, target curves, fitting, filters. The plugin uses its filter formulas only, so far.
    *   `crates/headstage-eq-store`: The list of headphones, search, and downloaded corrections on the device. The laptop app and the Android app use both; `docs/eq-integration.md` says how, and how the plugin is to.
    *   `crates/headstage-ears`: Gives the early sound of a measured room other ears than the dummy head's. No file access. No app uses it yet; its example `try_ears` writes room files to compare.
    *   `crates/headstage-room`: Computes a room from its size and a set of ear responses. Pure Rust, no file access. The plugin does not use it yet; its example `write_room` writes room files.
    *   `realfft`: Fast Fourier transforms for real-valued signals.
    *   `biquad`: Filters of the parametric equalizer.
*   **SOFA HRTF Handling:**
    *   `libmysofa`: C library for loading SOFA files. It also resamples the filters to the current rate.
    *   `bindgen`: Used in `build.rs` to generate Rust FFI bindings to `libmysofa`.
*   **User Interface:**
    *   `crates/headstage-ui`: Draws the window. It knows nothing of plugins, files or audio.
    *   `egui` (via `nih_plug_egui`): For creating the graphical user interface.
    *   `egui-file-dialog`: For a self-contained, host-compatible file dialog rendered within `egui`.
*   **Serialization:**
    *   `serde`: For serializing and deserializing application state (e.g., parameters).
*   **Build System:** Cargo
*   **CI/CD:** GitHub Actions

## 3. Module Breakdown

The core logic is primarily located in the `src/` directory.

### 3.1. Main Plugin Logic (`src/lib.rs`)

*   **Responsibility:** Defines the main application structure (`OpenHeadstagePlugin`), its parameters (`OpenHeadstageParams`), and implements the `nih_plug::prelude::Plugin` trait. It orchestrates the interaction between different modules.
*   **Key Structs:**
    *   `OpenHeadstagePlugin`: Holds the application state, including instances of the DSP modules and parameters.
    *   `OpenHeadstageParams`: Defines all user-configurable parameters.
*   **Core Methods:**
    *   `initialize()`: Sets up the application and configures DSP modules based on the buffer configuration.
    *   `process()`: The main audio processing callback: EQ, speaker simulation, bypass crossfade, output gain.
    *   `editor()`: Provides the window, from `src/window.rs`.
*   **Plugin Export:** Uses `nih_export_standalone!` to create the main application and `nih_export_clap!` for the experimental plugin.

### 3.2. Digital Signal Processing (`src/dsp/`)

*   **`src/dsp/delay.rs`**: applies a filter delay from the SOFA file; whole samples by shifting, fractions by a windowed-sinc interpolator.
*   **`src/dsp/level.rs`**: the gain that makes a filter set as loud as the dry signal (K-weighted pink noise, computed in the frequency domain).
*   **`src/dsp/parametric_eq.rs` (StereoParametricEQ)**
    *   **Responsibility:** Implements a 10-band stereo parametric equalizer for headphone correction.
    *   **Reference:** `docs/research/EQ Implementation in Rust Research.md`

### 3.3. Speaker Simulation (`src/spatial.rs`) and SOFA Files (`src/sofa/`)

*   **`src/spatial.rs` (Spatial, Shared)**
    *   **Responsibility:** Everything between the chosen sound and the engine. It holds the SOFA file or the measured room, makes level-matched filter sets from it, and hands them to the audio thread. It also tells the window what plays: status, room facts, responses and output peaks.
    *   **Sign of the azimuth:** The app shows left as negative, SOFA counts left as positive. `sofa_azimuth()` is the only place that converts.

*   **`src/sofa/loader.rs` (MySofa)**
    *   **Responsibility:** Provides a safe Rust wrapper around the `libmysofa` C library for loading and interacting with SOFA files.
    *   **Details:** Handles opening SOFA files, extracting HRIR data for specified speaker angles, and ensuring proper resource management.
    *   **FFI:** Relies on `bindgen` (configured in `build.rs`) to generate the raw C bindings.

### 3.4. Window (`src/window.rs` and `crates/headstage-ui`)

*   **`crates/headstage-ui` (Window, Model, Action)**
    *   **Responsibility:** All drawing: four views, the panel, and the sheets for rooms and headphones. In each frame it gets a `Model`, which is everything it shows, and returns a list of `Action`s, which is everything the user did. It never changes a value itself.
    *   **Pictures:** `cargo run --release -p headstage-ui --example pictures -- some/folder` draws it without a screen.
*   **`src/window.rs`**
    *   **Responsibility:** Fills the `Model` from the parameters and from `Shared`, and carries out the `Action`s. Every change of a parameter goes through nih-plug's `ParamSetter` with begin, set and end. The angle sets both azimuths, mirrored.
    *   **Size:** `EguiState` cannot be resized while a window is open, so the size lives in `OpenHeadstageParams::window_size`. The grip in the corner stores the new size, asks the host for it (`request_resize()`), and takes it back if the host refuses.
    *   **Closing:** nih-plug only asks the window's thread to end. `OpenWindow` waits for it, up to a second, then ends changes that are still under way, so that no parameter stays held in the host.

### 3.5. Correction Files (`src/autoeq_parser.rs`)

*   **Responsibility:** Reads a CSV file with the columns `Filter-Type`, `Fc`, `Q` and `Gain` into the bands of the `StereoParametricEQ`.

### 3.6. Build Script (`build.rs`)

*   **Responsibility:** Generates FFI bindings to `libmysofa` using `bindgen` before the rest of the Rust code is compiled.

### 3.7. Laptop App (`apps/headstage-live`)

*   **`engine.rs`**: the PipeWire side. It has two pairs of streams, one for music (`open_headstage_sink` with 2 channels, `open_headstage_output`) and one for films (`open_headstage_films_sink` with 8 channels, `open_headstage_films_output`). Each pair has its own link group, so PipeWire suspends a pair that nobody plays into. One audio thread serves both, and one router sends both to the same output. The guard against feedback watches both.
*   **`dsp.rs` (`Processor<N>`, `Shared<N>`, `Controls`)**: everything that happens to the sound, for `N` speakers: the room, the crossfade with the sound without a room, the headphone correction, the volume, the limiter. Music is `N = 2`, films are `N = 7` with the bass channel beside them. `Controls` (volume, bypass, mute, correction on or off) exists once and holds for both.
*   **`room.rs`**: reads rooms and film rooms and makes them as loud as the sound without a room.
*   **`worker.rs`**: prepares rooms, limiters and corrections away from the audio thread and hands them over through one-place mailboxes, for both paths. It also frees what the audio thread gives back.
*   **`board.rs`, `ui.rs`, `players.rs`**: what the window shows and what its actions do. The levels of a film are followed only while the page of the films is open.
*   **`control.rs`**: the commands of `--no-window`.

## 4. Build Process

*   **Prerequisites:**
    *   Rust toolchain (version 1.87.0 or newer).
    *   `libmysofa` development libraries (e.g., `libmysofa-dev` on Debian/Ubuntu).
    *   For UI: A full GTK3 development environment (e.g., `libgtk-3-dev`).
*   **Compilation:**
    *   `cargo build --release`: Compiles the standalone application in release mode.
*   **Output:** The compiled standalone application and the plugin library are located in `target/release/`.
*   **Bundling (for CLAP):**
    *   The `cargo xtask bundle` command is not used. On Linux, the plugin is the compiled `.so` file itself, copied to a name that ends in `.clap`.

## 5. Testing

*   **Whole path:** `python3 tests/clap/test_plugin.py` loads the built CLAP library as a host does, without an audio device, and compares its output with the SOFA file.
*   **Real-time safety:** `cargo build --features rt-check`, then the same script with `target/debug/libopen_headstage.so` as its argument. The process aborts if `process()` allocates or frees memory.
*   **Measured rooms:** `python3 tests/rooms/test_rooms.py` compares the output with numpy, at several rates.
*   **REAPER:** `python3 tests/reaper/test_reaper.py` renders offline and opens, closes and reopens the window on a virtual screen.
*   **Laptop app:** `python3 tests/live/test_live.py` starts the release build in a PipeWire session of its own, away from the desktop's, and compares what comes out with numpy. A word as second argument runs only the tests with that word in their name, for example `film`.
*   **Running host:** `python3 tests/test_host_behaviour.py` checks state loads while playing, offline renders, and that closed instances are freed.
*   **By ear:** Run the standalone application; it connects to a real audio backend like JACK.
*   **Unit Tests:** Located alongside the code in `#[cfg(test)]` blocks. Run with `cargo test --workspace --release`.
*   **CI:** The GitHub Actions workflow in `.github/workflows/rust_ci.yml` runs `cargo fmt`, `cargo clippy`, `cargo build`, and `cargo test`.

## 6. Cross-cutting Concepts

*   **Threading:**
    *   `initialize()` loads the file and prepares the first filters before it returns, so the simulation is right from the first sample.
    *   In `process()`, the audio thread compares the current angles with those of the newest filters it received. If they differ and no background task is under way, it schedules one. So the last value always wins, also when the task queue refuses a task.
    *   The background thread prepares the filters. Finished sets reach the audio thread, and replaced sets leave it, through lock-free queues of fixed size. Memory is never freed on the audio thread.
    *   Tasks scheduled before the last activation are discarded.
    *   When the host loads a state while playing, nih-plug calls `initialize()` and `reset()` with the audio thread waiting. Both then return at once; `process()` schedules a task that loads the file if its path changed, and the engine fades to the new filters.
    *   In an offline render, `process()` waits for the filters it asked for.
    *   A file chosen in the GUI is loaded on a thread of its own (`Shared::spawn`), which `Spatial` joins when it is dropped. The GUI must not keep nih-plug's `AsyncExecutor`: it holds the plugin, which holds the GUI, so closed instances would never be freed.
    *   `deactivate()` waits for running tasks. nih-plug's background thread serves all instances and stops for good when it meets a task whose instance is gone.
    *   The window runs on its own thread and reads everything again in every frame. Parameters and peaks are atomics. What plays, the list of rooms and the persistent fields are behind locks that `process()` never takes.
    *   The background thread normally loads what the audio thread asks for. If the host does not run the audio thread, the window loads it after half a second.
*   **Crate Structure (`lib.rs` vs. `main.rs`):** The project uses the standard Rust pattern where `src/lib.rs` defines the core library logic and `src/main.rs` defines a binary crate that consumes the library to create the standalone executable. For a detailed explanation, refer to `docs/research/Rust_lib.rs_main.rs_guide.md`.

## 7. Contribution Guidelines for AI Agents

*   **Understand the Goal:** Refer to `TODO.md` and `BUGS.md` before making changes.
*   **Follow Existing Patterns:** Adhere to the module structure and coding style.
*   **Parameter Handling:** Use `nih_plug`'s `Param` types for host-automatable values. For other persistent state (like file paths), use `#[persist]` on a thread-safe container (e.g., `Arc<RwLock<String>>`).
*   **DSP Code:** Prioritize correctness and clarity. Be mindful of real-time constraints in the `process()` loop.
*   **Testing:** Write unit tests for new logic. Ensure `cargo test` passes.
*   **Documentation:** Add Rustdoc comments. Update this document for significant architectural changes.
*   **Error Handling:** Use `Result<T, E>` for functions that can fail.

## 8. License Management

*   **Software Bill of Materials (SBOM):** `SBOM.md` lists the crates in `Cargo.lock` and the license each one states. `LICENSES.md` covers what is not under Apache-2.0.
*   **Primary Project License:** Apache License, Version 2.0.
*   **GPLv3 Consideration:** VST3 support is disabled. The `vst3-sys` bindings are GPLv3, so a distributed VST3 binary built with them would be too.

## 9. Future Vision

This section outlines potential future directions for the project.

*   **More Channels:** 5.1 and 7.1 play in the laptop app. Height channels, and films in the other programs, are still to come.
*   **Dynamic Head Tracking:** Integrate dynamic head tracking to adjust the binaural rendering in real-time for a more immersive experience.

---
This document is a living guide. It should be updated as the project evolves.
