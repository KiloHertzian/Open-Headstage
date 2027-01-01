# Taking part

Open Headstage is free, open-source software under the Apache License 2.0. Help is welcome, and
much of it needs no code.

## Help without writing code

- **Listening reports.** Say what you heard: where the speakers seemed to be, whether the sound came
  out of your head, what was wrong with the tone. Name your headphones and the program. Use the
  [listening report](https://github.com/KiloHertzian/Open-Headstage/issues/new?template=listening_report.md)
  form.
- **Room measurements.** A two-speaker, two-ear measurement of a room you can share under an open
  licence. Use the
  [room form](https://github.com/KiloHertzian/Open-Headstage/issues/new?template=room_measurement.md).
  Read the data rule below first.
- **Headphone tests.** Try the equalizer with your headphones and report what worked.
- **Translations.** The programs are in English only. French is a natural first addition.
- **Packaging.** Distribution packages and release builds.
- **Testing on Windows and macOS.** Nobody has built it there yet.

## Code

### First build

Follow [Building](docs/building.md). Then:

```sh
cargo test --workspace --release
```

`--workspace` includes the Linux app, so it needs the PipeWire development files too.

### Tests to run before a pull request

```sh
cargo fmt --all --check
cargo test --workspace --release
```

The automatic check on pull requests cannot pass at the moment, whatever you changed: one of its
steps, `cargo build -p xtask`, always fails ([starter task 3](docs/good-first-issues.md)). Go by the
tests on this page.

The ones below drive the built plug-in the way a host does. They open no audio device and need
Python 3 with numpy, scipy and h5py, and strace.

```sh
cargo build --release
python3 tests/clap/test_plugin.py
python3 tests/test_host_behaviour.py
python3 tests/rooms/test_rooms.py
```

Depending on what you touched:

| You changed | Also run |
| :--- | :--- |
| Anything the plug-in does in a host, or its window | `python3 tests/reaper/test_reaper.py` (needs REAPER and xvfb-run) |
| Audio-thread code | `cargo build --features rt-check`, then `python3 tests/clap/test_plugin.py target/debug/libopen_headstage.so` |
| The Linux app | `python3 tests/live/test_live.py` (starts its own private PipeWire server) |
| The Android app | the commands in [its README](apps/headstage-android/README.md) |
| Dependencies | `python3 tools/sbom.py`, then the [licence checks](LICENSES.md#checking-licences) |

## How changes are reviewed

- Open an issue first for anything larger than a small fix, so that the work is not done twice.
- One change per pull request. Say what you tested and on what: system, DAW, headphones.
- A change in behaviour comes with a test. The acceptance tests
  (`crates/headstage-core/tests/acceptance.rs` and the Python tests) state what the program must do;
  change them only to change that promise, and say so in the pull request.
- The maintainer reviews and merges.

## AI-assisted changes

They are welcome: much of this project was written that way. Test them as you would your own code,
say in the pull request that an assistant wrote or helped write the change, and be ready to explain
it.

## Licence of your contribution

What you send in is licensed to the project under the Apache License 2.0, the same licence it goes
out under (section 5 of [LICENSE](LICENSE)). Sign off each commit to say that you wrote it or have
the right to send it, as set out in the
[Developer Certificate of Origin](https://developercertificate.org/):

```sh
git commit -s
```

This adds a `Signed-off-by:` line with your name and address as Git knows them. A GitHub no-reply
address is fine.

## The data rule

No recording, ear set, photograph or headphone curve goes into the project unless its licence allows
others to redistribute it. Every one comes with:

- where it came from, with a link,
- who made it,
- its licence, by name,
- what was changed.

"Found on a forum", "free for personal use" and "non-commercial only" do not qualify. Recordings of
people's ears also need the consent of the people recorded.

## One line not crossed

Open Headstage never works around an app's refusal to be captured, a capture policy or copy
protection. Changes that try to will not be merged.

## Passing builds on

Pass on release builds only, with their notices
([how to make them](LICENSES.md#notices-that-travel-with-a-program)). Never publish an Android debug
APK: it holds room files and no notices.
