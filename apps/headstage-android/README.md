# Open Headstage for Android

Plays an unencrypted WAV/PCM stream from your own Audio server, your local music
files, or the sound of apps that allow Android audio capture through measured
studio rooms, so headphones sound like loudspeakers in a room. It can also
correct your headphones and switch between measured human ears. Version 0.7.3.

> **For personal acoustic experimentation and private, non-commercial listening:**
> Open Headstage processes only unencrypted PCM/WAV audio sources you control or
> Android apps that explicitly permit `AudioPlaybackCapture`. When an app sets
> `android:allowAudioPlaybackCapture="false"`, Open Headstage respects that
> setting and does not circumvent or decrypt protected streams.

## Build

You need:

- a JDK (tested with 25) and Gradle 9.9
- the Android SDK with platform 36, build-tools 36.1.0 and NDK 28.2.13676358,
  and `ANDROID_HOME` set to it (builds were tested on Linux only)
- Rust with `rustup target add aarch64-linux-android x86_64-linux-android`

Room files are not in git. Put them in a folder (4 channels, 48 kHz: left
speaker to left ear, left to right, right to left, right to right), each
`Name.wav` with its `Name.json` (name, kind, size, credit), and the folder's
`SOURCES.md` beside them. From the top of the repository, run:

```sh
HEADSTAGE_ROOMS=/path/to/rooms gradle -p apps/headstage-android assembleDebug
```

`-PheadstageRooms=/path/to/rooms` does the same. Without either, the app builds
without rooms. A folder that has no `.wav` file stops the build. The APK is
`apps/headstage-android/app/build/outputs/apk/debug/app-debug.apk`.

The APK is signed with the debug key and is not marked debuggable, so that the
processor figures are not inflated. An APK built with rooms contains them, with
their credits and `SOURCES.md` under **About and credits**. Some rooms are under
licences that ask for the same licence again or forbid commercial use: read
`SOURCES.md` before you pass an APK on.

## Install

Turn on developer options and USB debugging on the phone, then:

```sh
adb install -r apps/headstage-android/app/build/outputs/apk/debug/app-debug.apk
```

## Use

The main screen has, from top to bottom in order of importance: which room,
where the sound comes from (**Audio server**, **My music**, or **Other apps**),
**Room on** or **Bypass**, the volume, **Headphones**, and play or pause.

- It has two looks, **Studio seat** (the default, with selectable generic studio
  illustrations under **⋮ → Studio picture…**) and **From above**. Left is blue
  and right is orange in both.
- **Audio server** pulls an unencrypted HTTP/HTTPS stereo WAV or raw PCM stream
  from a private audio server you run yourself (with an adjustable `120 / 240 / 450 ms`
  anti-jitter buffer) straight through the 3D room, ear selector, custom `.irs`
  filter, and headphone EQ.
- **My music** takes mp3, aac, flac, opus or wav files; several files play in
  order, then repeat. The list is kept until the app is closed.
- **All rooms** lists every room with its kind, size where known and credit.
  Shortened copies, which use less battery, are grouped at the end. The first
  start picks Control Room 1, full length; after that your choice is kept.
- **Bypass** plays the sound without the room, at the same loudness.
- **Volume** is the phone's media volume, the same one the volume keys change.
- **Heard with**, under the room, chooses whose ears the room is heard with:
  **Recorded** (the dummy head that recorded it, the default) or one of six other
  people. See below.
- **Headphones** chooses the correction of your headphones. See below.
- **Details** shows the processor meter, the limiter and **Measure all modes**.
- The menu also has **Play the test tune** (a short loop made by the app),
  **Add to home screen** (where the launcher allows it) and **About and
  credits**, which works offline.
- Unplugging headphones pauses. Playback continues with the screen off.
- More room files can be added without rebuilding:

```sh
adb push MyRoom.wav /sdcard/Android/data/org.openheadstage.app/files/rooms/
```

## Other ears

A measured room was recorded with the ears of a dummy head. Other people's ears
change where sounds seem to come from: pick the one that puts the voice in front
of you. The six are measurements of real people, not of you. Every choice is as
loud as **Recorded**, and the choice is kept for all rooms. A room whose head the
app does not know, such as your own file, stays as recorded. Very loud material
can make the limiter work more with some ears than with **Recorded**.

Some room folders hold softened copies of the Surrey office, classroom and
seminar room. One filter, the same for both ears, takes colour of the dummy head
and loudspeaker out of them: it lifts the highs and around 300 Hz, and takes
away around 3 to 5 kHz. They are listed after their originals.

## Correct your headphones

Every headphone colours the sound. Tap **Headphones**, search for yours and pick
it. Its correction is downloaded once, takes about 50 kB and then works offline.
If the same headphone is there several times, different people measured it, or on
different devices: try them and keep the one you like. Pick **No correction** if
your headphones or your amplifier correct the sound already. That is also how the
app starts the first time.

The correction plays in the room and in bypass, because the headphones are the
same in both. **Corrected / Not corrected** compares at equal loudness, measured
with pink noise. Music with much bass or treble can still differ a little. A
correction usually makes everything a few decibels quieter, and the screen says by
how much. It also plays when the sound goes to the phone's speaker.

A target is the sound that a headphone is corrected to. **AutoEq's own** fits
every headphone. Two more targets come with the app, both for in-ear headphones;
none for over-ear headphones does. You can import others from a CSV file with the
columns `frequency` and `raw`; the app then asks which measuring device and which
kind of headphone the target was made for. Some headphones have no published
measurement and can only use AutoEq's own.

The app connects to the internet for nothing else, and only after a tap: when the
correction you choose is not on the phone or its file is damaged, or when you tap
**Download again**. The file comes from GitHub, which then sees your network
address and which headphone it is. If a download fails, the sound and your choice
stay as they were. If a file on the phone is damaged, the app plays without a
correction and says so.

**Bass** and **Treble** add up to 6 dB, or take away up to 6 dB, in half decibel
steps: a shelf below 105 Hz and one above 4 kHz. They come after the correction and
also work with **No correction**. The app keeps them for each headphone by its
name. When one of them is not at 0, the main screen says so. A boost is made by
turning everything else down, so that nothing distorts. The curve shows what is
added to the sound, without that change of level.

**In-ear only** lists in-ear models and in-ear targets, which covers earbuds. It
does not change the sound, and a headphone that you already picked stays picked.
With in-ear headphones, push the tips in until the bass is full: a loose tip loses
bass.

**Remove downloads** deletes the corrections and your choice, but not targets that
you imported, your bass and treble settings or **In-ear only**. Uninstalling the
app deletes everything.

## Sound from other apps

**Other apps** takes the sound of your music or video app, silences the original
and plays it through the room. It needs one command from a computer, once:

```sh
adb shell pm grant org.openheadstage.app android.permission.DUMP
```

With this permission Open Headstage can see which app plays, and in which audio
session. Android tells an app this in no other way, and without it the original
could not be silenced: you would hear everything twice. The permission stays
until Open Headstage is uninstalled.

On OnePlus, Oppo and Realme phones the command fails with a
`SecurityException` until you turn on **Disable permission monitoring** at the
end of Developer options (**Disable system optimisation** on newer versions) and
restart the phone. The switch is reported to show only while the phone's
language is English. You can turn it off again afterwards.

Then, each time:

1. Tap **Other apps**. The first time, allow recording: Android files the
   capture under it. The microphone is not used.
2. Android asks whether to share the screen. Accept. Open Headstage takes only
   the sound, but Android has no other question for it, and shows its sharing mark
   in the status bar until you stop.
3. Start the sound in the other app. The original is heard for a moment, until
   the first captured sound arrives.

A card over the picture names what plays without the room. While sound plays,
**Details** has a line for each case:

| Line | What it means |
|---|---|
| Through the room | The original is silenced; you hear the room. |
| No sound arrives | The app does not allow capture, or plays silence. You hear it directly, without the room. |
| Part of the sound ... | One of the app's players does not allow capture. You hear that one directly. |
| One of its players is muted | Android hands over all sound of an app as one, with the muted part at full level. You hear the app directly, without the room. |
| Android does not let Open Headstage silence the original | Another equalizer app may hold that sound, or the app plays in a way that cannot be silenced on its own. You hear only the original, so nothing is doubled. |

**Pause** ends the capture and gives the other apps their own sound back.
**Play** goes on without a new question. **Stop** in the notification, swiping
Open Headstage away, or "Stop sharing" in the status bar ends it for good. A call
pauses it, and it goes on after the call. Unplugging headphones pauses it.

**Delay** is the time from the other app's sound to your ears, as far as
Android reports it. It was 200 to 260 ms on the emulator. Nearly all of it is
Android's capture and output buffers. Many video players do not know about it,
so lips can run ahead of the voice. For music it does not matter.

What to expect:

- Many apps refuse capture, among them music services that protect their
  content. That is the app's choice, and Open Headstage respects it.
- Music, video and game sound is taken. Calls, alarms and notifications are not.
- At most four apps at once.
- The sound is 7 dB quieter than the original, like every mode of Open
  Headstage. It follows the volume keys. When the other app turns its own volume
  down, Open Headstage follows within about a second.
- When you swipe Open Headstage away or stop sharing, the end of the captured sound
  and the original can overlap for less than a tenth of a second.
- **If Open Headstage is force-stopped while it plays, the other app stays
  silent.** Android keeps the silencing effect on the sound that was playing.
  Start the app once and it is undone, or restart the other app. After a
  crash or an update Open Headstage undoes it by itself.
- To keep step with Android's capture, the speed is adjusted by at most 0.3 %,
  a twentieth of a semitone.
- Open Headstage never captures its own sound.

## Three ways to run your own Audio server for Android

Open Headstage operates **no** external servers. To stream unencrypted stereo PCM/WAV
into **Audio server** on Android, choose whichever self-hosted setup fits you:

1. **Your own PC, Mac, or Home Server (Recommended — private Wi-Fi LAN or VPN):**
   Run `python3 tools/personal_stream_relay.py --auto` on your own Linux, macOS, or
   Windows computer. It captures unencrypted PCM from a virtual audio sink on your
   machine, bursts a `280 ms` anti-jitter pre-roll, and serves
   `http://<your-private-ip>:47902/stream` strictly to private RFC 1918 LAN or
   RFC 6598 private VPN addresses (public internet IPs receive `HTTP 403`).
2. **On-phone `localhost` (`http://127.0.0.1:47902/stream` via Termux):**
   You can run a local command-line audio player or pipe on the phone itself in
   Termux (such as `mpd`, `ffmpeg`, or `python3 personal_stream_relay.py --stdin`)
   bound to `127.0.0.1:47902`. *(Note: standard sandboxed Android apps do not output
   raw PCM to `localhost`, which is why Option 1 on a computer or home server is
   recommended when streaming desktop audio.)*
3. **Home LAN / Raspberry Pi Network Audio Receiver:**
   Point **Audio server** at any private-LAN HTTP WAV/PCM endpoint (PipeWire network
   sink, MPD HTTP WAV output, or Snapcast/Icecast WAV stream).

| What you play | Mode in Open Headstage | 3D Room & Ear Selector | Headphone EQ & Tone | Notes |
|---|---|---|---|---|
| Self-hosted WAV/PCM stream (private LAN, VPN, or `127.0.0.1`) | **Audio server** | **Yes (full 3D room)** | **Yes** | Processed 100% locally on phone with anti-jitter buffer |
| Local files (FLAC, WAV, MP3, Opus, AAC) | **My music** | **Yes (full 3D room)** | **Yes** | Decoded inside Open Headstage |
| Browsers, VLC, Bandcamp, apps permitting capture | **Other apps** | **Yes (full 3D room)** | **Yes** | App allows Android `AudioPlaybackCapture` |
| Apps setting `allowAudioPlaybackCapture="false"` | **Other apps** | **Skipped (flag respected)** | **Yes (30-band Session EQ)** | Uses standard Android `DynamicsProcessing` session EQ |

## The processor meter

It is under **Details** and refreshes each second.

| Line | What it is |
|---|---|
| Sound engine | Time the audio thread spent inside the convolution engine, from its own processor clock, as a share of one core. |
| Whole app | Processor time of the whole process (engine, decoding, rate conversion, screen), as a share of one core. With the screen on, much of it is this screen being drawn. |
| Longest callback | The slowest audio callback of the last second, as a share of the time it had. |
| Missed deadlines | Underruns counted by AAudio since the app started. |
| Buffer | How much sound waits in the output buffer. It grows after an underrun. |
| Delay | Only for other apps, else "-": from their sound to your ears. |
| Peak limiter | Whether it is turning a peak down now, and for how long in all it has done so since the app started. |
| Feed gaps | How often the source delivered too late. For other apps, each gap adds 5 ms to the delay, to prevent the next one. |
| Audio thread | The core it ran on, and that core's clock at that moment, when Android lets the app read it. |

A percent of one core depends on the clock speed at that moment. Phones slow
their cores when there is little to do, so a light load can show a higher
percent than the work suggests. Compare the clock speeds beside the figures.

## Measure all modes

In **Details**, tap **Measure all modes**. It plays the current sound, also that of other apps
(the test tune if none), for 15 seconds in each mode, lists the figures mode by mode, and saves them in
`Download/Headstage/`. **Share result** sends that file.

The same from a computer:

```sh
adb shell am start -n org.openheadstage.app/.MeasureStart -a org.openheadstage.app.MEASURE --ei seconds 15
adb shell cat /sdcard/Android/data/org.openheadstage.app/files/headstage-measure.txt
```

If measuring started the test tune, it stops it when done. Only adb can use
this command; other apps cannot start sound with it.

Unlock the phone first. To measure with the screen off, start it, then lock the
phone; the result says whether the screen was on or off.

## Check the engine on the phone, without sound

A command line program times the engine in each mode and compares its output
with a slow direct convolution.

```sh
cd apps/headstage-android/rust
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$ANDROID_HOME/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android29-clang
cargo build --release --target aarch64-linux-android --example bench
adb push target/aarch64-linux-android/release/examples/bench /data/local/tmp/headstage-bench
adb push /path/to/rooms/. /data/local/tmp/headstage-rooms/
adb shell /data/local/tmp/headstage-bench /data/local/tmp/headstage-rooms
```

On a computer, `tools/check_render.py` compares the library's output with numpy
for each room (needs numpy):

```sh
cd apps/headstage-android
cargo build --release --manifest-path rust/Cargo.toml --example render
python3 tools/check_render.py /path/to/rooms rust/target/release/examples/render /tmp/headstage-check
cargo test --release --manifest-path rust/Cargo.toml
```

The rules for when sound may start have their own tests, and a check for an
emulator with the app installed:

```sh
gradle -p apps/headstage-android testDebugUnitTest
python3 apps/headstage-android/tools/check_starts.py "$ANDROID_HOME/platform-tools/adb" emulator-5554
```

Sound from other apps has a check for an emulator too. It needs numpy and three
small test apps that play known sounds: two allow capture, one refuses it. It
also needs a build of Headstage that can record: `-Ptestsource` makes both.

```sh
gradle -p apps/headstage-android -Ptestsource assembleDebug
adb -s emulator-5554 install -r apps/headstage-android/app/build/outputs/apk/debug/app-debug.apk
for app in allow other refuse; do
  adb -s emulator-5554 install -r -g apps/headstage-android/testsource/build/outputs/apk/$app/debug/testsource-$app-debug.apk
done
adb -s emulator-5554 shell pm grant org.openheadstage.app android.permission.DUMP
adb -s emulator-5554 shell pm grant org.openheadstage.app android.permission.RECORD_AUDIO
python3 apps/headstage-android/tools/check_capture.py "$ANDROID_HOME/platform-tools/adb" emulator-5554
```

It compares what enters and leaves the engine with the known sound. For that this
build records to a file in the app's folder, only on a command from adb
(`org.openheadstage.app.PROBE`) and for at most a minute, and the check deletes
the file. A build without `-Ptestsource` does not know the command. Do not put
the recording build on a phone.

## Limits

- Sound from other apps: see "What to expect" above.
- Every mode plays 7 dB lower than the file, to leave room for the peaks a room
  adds. A limiter turns down the few peaks that would still pass -1 dBFS.
- Bypass is matched on a pink noise estimate. Other material can differ a little.
- Files with more than two channels play their front pair.
- Files at other rates are converted to 48 kHz.
- No seek bar, playlist editing or library.
- Figures from the emulator do not predict a phone.

## Credits

The headphone corrections are by
[AutoEq](https://github.com/jaakkopasanen/AutoEq), by Jaakko Pasanen (MIT), from
measurements by many people. The app names who measured your headphone and shows
AutoEq's licence.

The picture of the studio is an illustration, not a photo of a real studio. It
is adapted from the photographs in the "WDR control rooms" collection by Philipp
Stade, Benjamin Bernschütz and Maximilian Rühl
([Zenodo 3930833](https://zenodo.org/records/3930833), published as CC BY 4.0 on
the record and CC BY-SA 3.0 in the paper), and is shared under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). No endorsement
by the authors, TH Köln or WDR is implied.

The ears are from the SADIE II Database (University of York, Apache 2.0) and the
Real Room BRIRs (University of Surrey, MIT); neither university endorses this app.
The app shows their credit and licences under **About and credits**.

The rooms are credited in the app, from their JSON files and `SOURCES.md`. For
the two control rooms: WDR Control Room 1 & Control Room 7 impulse responses
captured by Philipp Stade,
Benjamin Bernschütz, and Maximilian Rühl (TH Köln — Institute of Communication
Systems, in cooperation with Westdeutscher Rundfunk Köln, 2012; Zenodo 3930833,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)). Changed for this
app: two front loudspeakers, head forward, some are shortened, all are level-matched. The
converted rooms are licensed [CC BY-SA 4.0](../../LICENSES.md).
