# Building

You need Git and Rust 1.87 or newer. Builds have been tested on Linux only. The Debian lines below
have not been tried on a clean install; if you do, tell us
([starter task 9](good-first-issues.md)).

```sh
git clone https://github.com/KiloHertzian/Open-Headstage.git
cd Open-Headstage
```

Then get a room, which all three programs can play:

```sh
python3 tools/make_rooms.py        # Control Rooms 1 and 7 of the WDR; needs numpy, scipy, h5py
```

More about rooms, ears and headphone curves: [rooms.md](rooms.md).

## CLAP plug-in and standalone program

```sh
# Arch (use jack2 instead of pipewire-jack if that is what you run)
sudo pacman -S --needed clang pkgconf mesa libx11 libxcb libmysofa gtk3 alsa-lib pipewire-jack
# Debian and Ubuntu
sudo apt-get install clang pkg-config libgl-dev libx11-xcb-dev libmysofa-dev libgtk-3-dev libasound2-dev libjack-dev
```

```sh
cargo build --release
mkdir -p ~/.clap
cp target/release/libopen_headstage.so ~/.clap/open-headstage.clap
```

On Linux a CLAP plug-in is the shared library itself. Rescan plug-ins in your DAW and put Open
Headstage last on the master or monitor bus. **Turn it off before you export a mix**, or the room
ends up in the file.

`./target/release/open-headstage` is the same code as a program of its own. It is little tested. Its settings are in `~/.config/Open Headstage contributors/Open Headstage/`. Earlier builds
used `~/.config/Open Source Community/Open Headstage/`: to keep those settings, move
`open_headstage_standalone.json` to the new folder.

## Linux app

You need clang, pkg-config and the PipeWire development files, 0.3.49 or newer (Arch: `libpipewire`,
Debian: `libpipewire-0.3-dev`).

```sh
cargo build --release -p headstage-live
./target/release/headstage-live
```

Starting it at login, the two rules and the command line are in
[apps/headstage-live](../apps/headstage-live/README.md).

## Android app

Android 10 or newer, arm64. You need the Android SDK and NDK; the exact versions and commands are in
[apps/headstage-android](../apps/headstage-android/README.md). In short:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
HEADSTAGE_ROOMS=~/.local/share/open-headstage/rooms/presets gradle -p apps/headstage-android assembleDebug
adb install -r apps/headstage-android/app/build/outputs/apk/debug/app-debug.apk
```

This is a debug build for your own phone. **Do not pass the APK on:** it contains your room files and
no licence notices. There is no release build yet.
