# Adding headphone correction to the three apps

How the laptop app (`apps/headstage-live`), the Android app (`apps/headstage-android`) and the
Reaper plugin (`src/`) use `headstage-eq` and `headstage-eq-store`. The laptop app and the Android
app do so; the plugin does not yet. What it does today was read from its code on 2026-12-27.

## Order of the sound

| Step | What it does | Where it comes from |
|---|---|---|
| 1. Room | Speakers in a room, or the original sound (bypass) | `headstage_core::Renderer` |
| 2. Equal loudness | The room is as loud as the original, so bypass compares fairly | in the filters, when the room is prepared |
| 3. Headphone EQ | Corrects the headphone, for the room **and** for bypass | `headstage_eq::EqProcessor` |
| 4. Volume | The user's volume | the app |
| 5. Headroom | A fixed cut that leaves space for peaks | the app; it can share one gain with step 4 |
| 6. Limiter | Keeps every sample under -1 dBFS | `headstage_core::Limiter` |

- The EQ comes after the mix of room and original. WHY: the headphone is the same in both, and the
  bypass switch must change only the room.
- Nothing that adds level may come after the limiter.
- **The EQ needs the limiter.** The preamp keeps steady tones in check, not peaks: filters shift
  phases, and a worst-case signal came out 9.8 dB above its input peak. AutoEq's own corrections
  can also pass 0 dB a little on steady tones (measured: up to 2.9 dB below 20 Hz, 0.07 dB above
  20 Hz). Corrections made by `fit` do not.

## The same in every app

### Threads

| Thread | May call |
|---|---|
| Sound | `EqProcessor::process`, `set_profile`, `set_enabled`. They do not allocate, lock or wait |
| Worker | everything in `Store`, `fit`, `loudness_db`, `EqProcessor::new`. They read files, wait for the network or take long |
| Window | `Catalogue::search` only, on a list of its own from `Catalogue::bundled()` |

`Store::get`, `refresh` and `correction` can take up to a minute on a bad network, and `fit` 0.3 to
0.5 s on a desktop computer (not measured on a phone).

An `EqProfile` owns memory. Send it to the sound thread in a box and send the box back to be freed,
as the apps do with rooms. `EqProfile` with an empty `bands` owns none.

### From the choice to the sound

On the worker:

```rust
let store = Store::open(folder, fetch)?;           // once
match store.choice() {                             // at the start: what was chosen last
    Choice::None => { /* set_enabled(false) */ }
    Choice::Headphone { headphone, target } => {
        let profile = store.correction(&headphone, target.as_deref())?;
        /* send pair(profile, rate) to the sound thread */
    }
}
```

When the user picks a headphone, call `correction` first and `set_choice` only if it worked. If it
fails, show the error's text and keep the old sound. At the start, a chosen headphone comes from
the device; if it is damaged and there is no network, play without correction and say so.

### On and off at equal loudness

A correction usually makes the sound quieter, and the louder of two sounds seems
better. So "off" is not the plain sound while a headphone is chosen, but the plain sound at the
loudness of the corrected one:

```rust
/// What to play for on and for off. Neither is louder than the profile or the plain sound.
fn pair(mut on: EqProfile, rate: f32) -> (EqProfile, EqProfile) {
    let louder = loudness_db(&on, rate);
    on.preamp_db -= louder.max(0.0);
    let off = EqProfile { preamp_db: louder.min(0.0), bands: Vec::new() };
    (on, off)
}
```

The switch calls `set_profile` with one or the other, and the processor fades over 20 ms.
`set_enabled(false)` is for "no correction" only: it passes the sound through bit for bit.

Loudness here is that of pink noise. Music with much bass or treble can still differ a little.

### A new sample rate

An `EqProcessor` belongs to one rate. To change without a click: `set_profile(off)` on the old one,
wait until its fade is over (20 ms, or 40 ms if another fade was running), replace it with a new one
that already has the `off` profile, then `set_profile(on)`. This works because `off` is only a gain
and has no memory.
Compute the pair again for the new rate.

### Network, folder and licence

- Downloads happen only when the user picks a headphone or asks for a refresh, never at the start
  or in the background. GitHub then sees the device's network address and which headphone it was.
- `Fetch` must return an error for anything but a complete answer with code 200. Send
  `CLIENT_NAME` as the client name and nothing else about the device.
- Use a folder for files, not for cache: a system may empty a cache folder at any time, and then the
  correction is gone while offline. A folder that cannot be written to makes a download fail.
- Measurements by Rtings are not offered: the terms Rtings publishes under have not been read yet.
  `Catalogue` leaves them out of search and listing, so an app has nothing to do.
- The text of `data/AutoEq-LICENSE.txt` must be in every build, for example with `include_str!`.
  The crates do not put it there.

## Laptop app

- **Sound** (`dsp.rs`, `Processor::process`): the loop that mixes room and original also applies the
  volume. Split it: mix into `room`, run the EQ on `room`, then volume and peaks, then `limit`.
  Volume, headroom (7 dB) and limiter are already there and in the right order.
- **Worker** (`worker.rs`): add `Job::Correct(choice, reply)` and `Job::Compare(on)`. Use a thread of
  its own for `Store`, so that a slow download does not hold up a room change.
- **Hand-over** (`Shared`): two mailboxes for the pair of profiles, there and back, and two for the
  `EqProcessor` of a new rate, like `incoming_guard` and `retired_guard`. `follow_rate` makes the new
  one.
- **Network:** feature `http`, `HttpFetch::new()`.
- **Folder:** `open-headstage/eq` under the user's data folder, beside the rooms. The choice is kept
  there and not in the settings file.

## Android app

- **Sound** (`mixer.rs`, `Mixer::render`): after the mix of room and original, before the headroom
  (7 dB) and the limiter. Sound from other apps goes through the same mixer, so it is corrected too.
  The rate is always 48 kHz.
- **Pause:** the fade comes before the EQ, and its filters ring on for a moment. The output stops
  only once they are below -80 dBFS.
- **Volume:** the phone's own, after the app. There is no step 4 in the mixer.
- **Hand-over** (`Shared::correct`): two `ArrayQueue`s for the pair of profiles, there and back. A
  new output starts with the correction that plays already.
- **Logic** (`eq.rs`): what the native calls do, without Java, so that it can be tested on a
  computer. Every choice has a number and only the newest one counts; an older download that comes
  in later changes nothing.
- **Native calls** (`Native.kt`, `jni_api.rs`), all from a background thread. A returned text is an
  error to show and null is success. Only `eqOpen`, `eqChoose`, `eqRefresh`, `eqImport` and `eqClear`
  may take long; the others never wait for a download or a fit.
- **At the start:** `eqOpen` brings back the choice and never downloads. A chosen target is fitted
  again, and until that is done the sound is not corrected.
- **Choices of the app:** picking a headphone or target switches the comparison back to "Corrected".
  An imported target is used at once if a headphone with a measurement is picked. Forgetting the
  target in use goes back to AutoEq's own.
- **Network:** built without `http`. `Fetch` calls the Kotlin `EqSource` (`fetch.rs`), and an
  exception there becomes the text of the error. The Kotlin side uses HTTPS, allows no redirects,
  sets time limits, stops at 4 MB, and sets the client name: Android's usual one contains the model
  of the phone.
- **Folder:** in `filesDir`, not `cacheDir`. The empty file `not-corrected` is there while the
  comparison is on "Not corrected".

## Reaper plugin

- **Sound** (`src/lib.rs`): the ten-band EQ of the plugin runs before the room and belongs to the
  host's parameters. Leave it, or old projects would change. The headphone EQ is a second step: in
  `simulate` after the mix of room and original, before the output gain, which is the volume here.
- **One correction only.** A curve imported into the ten bands is a correction too. Choosing a
  headphone turns `eq_enable` off, and turning that on again shows a warning.
- **Project:** save the headphone, the target's name and the finished `EqProfile` as a persisted
  field, and play from that. WHY: a project must sound the same on a computer without network or
  cache, and an offline render must not wait for a download. A project without the field has no
  correction. As with the room, `window_choice` tells the host that something is to be saved.
- **Never call `set_choice`.** The choice belongs to the project. The folder may be the laptop app's,
  and two programs can use it at once, but it holds one choice, which is the laptop app's.
- **Threads:** window work through `Shared::spawn`. `initialize` makes the `EqProcessor` for the
  host's rate; it reads no file.
- **Network:** feature `http`.
- **Limiter:** there is none now, and none is reported to the host. Add it after the output gain,
  with 1.5 ms reported through `set_latency_samples`. Keep it off in projects saved without it, and
  let the delay stay the same while playing. Until it is there, the output can pass 0 dBFS.

## What the screen must show

| Part | Shows | From |
|---|---|---|
| Already corrected | First in the list and chosen at the start: "None, my headphones or amp already correct this". Choosing it needs no network | `Choice::None`, `set_enabled(false)` |
| Search | A text field; results while typing, also offline and with typing mistakes. Each line: name, form, who measured it, on what. The same headphone can be there several times | `Catalogue::search`, `Headphone` |
| Picked headphone | Name, who measured it and on what, and whether it is on the device. While it downloads: say so, and keep the old sound | `Store::choice`, `is_cached` |
| Problems | The text of the error as it is; it is written for users | `StoreError` |
| Target list | "AutoEq's own" first, then the targets with their credit, and "Import from a file". The import asks for the measuring device and the form | `Store::targets`, `import_target` |
| Warning about the target | Beside each target that does not fit, before it is chosen | `TargetCurve::mismatch` |
| No target possible | For 2,035 entries AutoEq has no measurement. Turn the list off and say why | `Catalogue::has_measurement` |
| On and off | One switch, "Compare at equal loudness", and how much the level changes. Hidden with "None" | `pair`, `loudness_db` |
| Credit | "Headphone corrections: AutoEq by Jaakko Pasanen (MIT)", the measurer of the picked headphone, the credit of the target, and the licence text | `Headphone::measurer`, `TargetCurve::{credit, licence}` |
| Downloads | "Downloads come from GitHub, when you pick a headphone". Space used, "Download again" and "Remove downloads". Removing also resets the choice | `size_bytes`, `refresh`, `clear` |

No over-ear target comes with the apps, so with over-ear headphones "AutoEq's own" is the only choice
that fits until the user imports one. Say so in the list. `LICENSES.md` has the reason.

## Checks for each app

1. With "None", the output is bit for bit that of the same version without the EQ step.
2. On and off have the same loudness within 0.1 dB on pink noise, and no step is heard or measured.
3. Full-scale noise through room and EQ stays under -1 dBFS.
4. The sound thread does not allocate, also while the headphone changes.
5. In flight mode, a restart brings back the chosen headphone.
6. A failed download leaves the sound and the choice as they were.

## Not checked

- The change of sample rate was tried on the crates alone, with one correction, and not in the
  plugin.
- Listening, and the time and battery that the EQ and `fit` take on a phone.
