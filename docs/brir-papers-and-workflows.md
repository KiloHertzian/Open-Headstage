# Binaural Room Impulse Response (BRIR) Papers, DAW Workflows & Mastering Rules

Open Headstage is designed around two distinct roles:

1. **System-wide & Mobile Listening Apps (`headstage-live` on Linux / Windows `.exe` / macOS `.app`, and Android)** — tuned for **listener acoustic quality** (full zero-delay non-uniform partitioned FFT room tails, ITU-R BS.1770 loudness matching, 8,054 AutoEq headphone curves, and SADIE II human ear switching).
2. **DAW CLAP Plug-in (`Open Headstage.clap`)** — tuned for **producing, mixing, and mastering** with selectable workflow modes (`0.0 ms` Tracking / Producing / Mixing vs `21.3 ms` Linear-Phase Mastering) and **automatic offline-render master protection**.

---

## 1. Mastering Chain Rule: Never Bake Virtual Speakers Into a Stereo/Mono Master

> **Critical rule:** Keep **Auto-Bypass on Offline Render** turned **ON** (the default in the CLAP plug-in), or place Open Headstage on your DAW's **Monitoring FX** bus (in REAPER: `View → Monitoring FX`).

### Why you turn it OFF when rendering a normal master
Open Headstage simulates:
1. Two physical loudspeakers and their acoustic crosstalk (`L→R` and `R→L`),
2. The early reflections and reverberation tail of a control room, and
3. The inverse frequency-response correction (`AutoEq`) of **your specific headphones**.

If that processing is baked into a standard stereo, mono, club, or streaming master:
- **Loudspeaker listeners** hear *two rooms stacked on top of each other* plus comb-filtered acoustic crosstalk, collapsing mono compatibility and smearing bass transients.
- **Headphone listeners** on any headphone model other than yours inherit *your* headphone's inverse EQ curve on top of their own headphones.

### When you intentionally bake it IN (Binaural Headphone Releases)
There is one exception: producing a dedicated **headphone-only binaural release** (spatial audio drama, ASMR, live binaural session, or VR headphone mix). To export a binaural headphone master intentionally:
1. Open **Guide** inside the CLAP plug-in and uncheck **Auto-bypass on offline render / master bounce**.
2. **Turn Headphone Correction OFF** before rendering so listeners on different headphones receive only the 3D room and ear spatialization — never your personal headphone model's EQ curve.

---

## 2. DAW Workflow Modes: Latency vs Phase & Pre-Ringing

| Workflow Mode | Added Plugin Latency | Headphone EQ Type | Room Stage | Best For & Tradeoff |
| :--- | :--- | :--- | :--- | :--- |
| **Tracking · EQ Only** | **`0.0 ms`** (`0` samples) | Minimum-phase IIR | Off (dry stereo) | Live vocal, guitar, and synth recording where you want neutral headphones with zero room tail and zero lag. |
| **Producing · Tight Cue** | **`0.0 ms`** (`0` samples) | Minimum-phase IIR | `14 ms` onset-aligned early speaker cue | Writing drums, bass, and MIDI in pocket: strips time-of-flight pre-delay and late reverb tail while keeping out-of-head speaker imaging at ultra-low CPU. |
| **Mixing · Full Room** *(Default)* | **`0.0 ms`** (`0` samples) | Minimum-phase IIR | Full non-uniform zero-delay FFT room | Mixing panning, reverb levels, and front-to-back depth in a measured control room with zero pre-ringing and zero DAW buffer delay. |
| **Mastering · Linear-Phase** | **`21.3 ms`** (`1024` samples @ 48 kHz, auto-PDC) | `2049`-tap Symmetric Linear-Phase FIR (`0°` phase) | Full non-uniform zero-delay FFT room | Final stereo & mid/side mastering: preserves exact `0°` phase relationships and peak crest factor across `20 Hz–20 kHz`, trading `21.3 ms` PDC monitoring latency and subtle pre-ringing on steep high-Q boosts. |

### Why minimum-phase vs linear-phase matters
- **Minimum-phase IIR EQ (`0.0 ms`)** concentrates all filter energy *after* the transient (`0` pre-ringing), mimicking natural acoustic/analog equalizers, while rotating phase smoothly near steep EQ bands.
- **Linear-phase FIR EQ (`1024` samples)** is perfectly time-symmetric around tap `1024` (`h[1024 - k] = h[1024 + k]`), guaranteeing **`0.0°` phase rotation** at every frequency so mid/side stereo balance and transient polarity never shift — at the cost of `1024` samples of lookahead delay (compensated by DAW PDC) and faint pre-echo if extreme narrow boosts (`>8 dB`, high `Q`) are used.
- **Platform tuning note:** On mobile phones and desktop music players, `20–240 ms` of playback buffer is imperceptible for music listening, so full FFT convolution quality is always preferred. For competitive twitch gaming, bypass the room (or enable **Off while Steam is open** on desktop).

---

## 3. Peer-Reviewed BRIR Papers & Acoustic Measurement Notes

1. **WDR Broadcast Control Rooms (`CR1` & `CR7`) — TH Köln**
   - *Paper:* P. Stade, B. Bernschütz & M. Rühl, *"A Spatial Audio Impulse Response Compilation Captured at the WDR Broadcast Studios"*, Tonmeistertagung (VDT) / Audio Group TH Köln, 2012 ([Zenodo 3930833](https://zenodo.org/records/3930833)).
   - *Acoustic note:* Measured with a Neumann KU100 dummy head on a 1°-resolution turntable. Raw studio sub-160 Hz standing waves and subwoofer crossover group delay can cause slow bass masking on headphones (where whole-body tactile cues are absent). Open Headstage's `tools/tighten_rooms.py` applies clean-room minimum-phase excess-group-delay cleanup below `160 Hz` while keeping interaural cues untouched above `240 Hz`.

2. **ITU-R BS.1116 Critical Listening Rooms — BBC R&D Salford**
   - *Paper:* C. Pike, F. Melchior & T. Tew, *"Assessing the Plausibility of Non-Individualised Dynamic Binaural Synthesis in a Small Room"*, BBC R&D White Paper WHP 284 / AES, 2014.
   - *Acoustic note:* Measured inside an ITU-R BS.1116 reference listening room (`RT60 ≈ 0.25 s`) without a large mixing console between the speakers and the listener, yielding clean mid-band phantom center focus.

3. **IoSR Real Room BRIRs (`Office`, `Classroom`, `Seminar`, `Auditorium`) — University of Surrey**
   - *Paper:* J. Francombe, R. Mason et al., *"aczy / IoSR Real Room BRIR Dataset & Perceptual Evaluation of Spatial Audio"*, Institute of Sound Recording, University of Surrey, 2016 (MIT License).
   - *Acoustic note:* Cortex Mk.2 dummy-head measurements across everyday rooms and large halls, illustrating how early lateral reflections drive out-of-head externalization while excessive late energy reduces mix clarity.

4. **SADIE II Human HRTFs & Pinna Notch Cues — University of York**
   - *Paper:* C. Armstrong, L. Thresh, D. Murphy & G. Kearney, *"A Perceptual Evaluation of Individual and Non-Individual HRTFs: A Case Study of the SADIE II Database"*, *Applied Sciences* 8(11):2029, 2018 (Apache-2.0, [Zenodo 12092466](https://zenodo.org/records/12092466)).
   - *Acoustic note:* Explains why individual outer-ear pinna spectral notches (`3–12 kHz`) determine front-back and elevation localization. Open Headstage swaps the early direct-path dummy-head response for six measured human subjects while retaining the room's diffuse reverberant field.

5. **Low-Frequency Excess Group Delay, Reverb Windowing & Target Curve Compatibility**
   - *Technical literature:* S. Pearce, *ASH-IR Dataset & ASH Toolset Technical Notes* (2019–2025), and community REW/DRC room-mode studies (`capoei` / `Mpic`).
   - *Three practical DSP rules:*
     1. **Modal & Excess Group-Delay Control (`<160 Hz`)**: Smoothing sub-160 Hz modal peaks and excess group delay prevents low-end mud from masking midrange detail on low-distortion planar and dynamic headphones.
     2. **Spectral RT60 Coherency**: When low-frequency modal ringing is shortened in a large room, gently windowing distracting late high-frequency reflections prevents an unnatural *rising decay time with frequency*.
     3. **Avoid Double Bass Boost**: Never bake a Harman consumer bass shelf into a BRIR if the listener also applies a Harman headphone target in AutoEq — otherwise the `+6 dB` low-end shelf is applied twice.

6. **AutoEq Headphone Compensation & LTI Ordering**
   - *Literature:* J. Pasanen, *AutoEq* (MIT, 2018–2024); S. E. Olive, T. Welti & E. McMullin, *"Listener Preferences for In-Room Loudspeaker and Headphone Target Responses"*, *JAES*, 2013–2018.
   - *DSP note:* Because both 4-channel BRIR matrix convolution and stereo headphone compensation are linear time-invariant (LTI) operations, placing 2-channel headphone EQ *after* the 2-ear BRIR summation produces the exact same output as equalizing all 4 paths individually, at half the CPU cost.
