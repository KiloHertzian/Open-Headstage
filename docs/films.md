# Films in 5.1 and 7.1

The Linux app has a second output for films, **Open Headstage films (7.1)**. A film with 5.1 or 7.1
sound that plays into it is heard from seven speakers around you, on your headphones. Music keeps
going to **Open Headstage** and sounds as it did before.

## Set it up

1. Make the film rooms, once: `python3 tools/make_rooms.py --film`. [rooms.md](rooms.md) says what
   they are. Without one, the output works too, and you hear a plain stereo mix.
2. Start `headstage-live`. The line **Films** in the window opens a page with the film rooms, the
   program that plays and the level of each speaker.
3. Choose the output **in the player**, once. Do not make it the output of the whole system: music
   belongs in the other one.

| Player | What to choose |
| :--- | :--- |
| VLC | In the menu **Audio**, open **Audio Device** and choose **Open Headstage films (7.1)**. If the menu has no such line, start the film first. |
| mpv | `mpv --audio-device=pipewire/open_headstage_films_sink film.mkv`, or the line `audio-device=pipewire/open_headstage_films_sink` in `mpv.conf`. With the PulseAudio output it is `pulse/open_headstage_films_sink`. |
| Jellyfin Media Player | **Not tested.** It uses mpv inside, so the same should hold: choose Open Headstage films (7.1) as its audio device, and let it send all channels instead of stereo. |
| `ffmpeg` | `ffmpeg -i film.mkv -f pulse -device open_headstage_films_sink films` |
| `pw-play` | `pw-play --target open_headstage_films_sink film.wav` |

With the default settings of VLC, mpv, ffmpeg and `pw-play`, nothing else is needed: they send all
channels. mpv sends only two if its settings say `audio-channels=stereo`. Take that line out, or
write `audio-channels=auto-safe`, which is what mpv does by itself.

## What you hear

| Film | Speakers |
| :--- | :--- |
| 7.1 | all seven, each from its own place |
| 5.1 | front left, front right, centre and two surround speakers: the ones at the side or the ones at the back, whichever the player names. The other two stay silent. |
| 4.0 | front left and right, back left and right |
| stereo | front left and front right |

- **The bass channel** plays through both front speakers, 4 dB louder in each than it is in the file.
  Together that is the 10 dB more that films are mixed for.
- **Without a room** (bypass, a rule such as "Off while Steam is open", or no film room), you hear a
  plain stereo mix that is as loud as the room: front left and right as they are, the centre in both
  ears and the surround speakers in the ear on their side, each 3 dB quieter. The bass channel is
  left out.
- **Volume, headphone correction, limiter and rules** are the same as for music.
- **Height channels are not decoded.** Open Headstage does not decode Dolby Atmos. You hear the 5.1 or
  7.1 sound that the player sends.
- **Services with copy protection** may send stereo only, whatever you choose here. The page shows
  how many channels arrive.
- **A film and music at the same time** both reach the same headphones, and the sound system adds them
  up after our limiters. Each alone stays below -1 dBFS. Two loud ones together can pass full scale
  and distort: turn the volume down a little.
- The app never makes the film output the default and never sends its own sound there. If you make it
  the default yourself, both outputs keep playing on the last real one.

## What the players send

Measured on 27 December 2026 in a private PipeWire 1.6.12 session, with the default settings of
PipeWire and of each player, into an output with the eight channels of ours. The films, made with
`tools/film_test.py make` and in the same way for the layouts that it does not make, play one tone per
channel. Each cell says which channels carried sound, in PipeWire's names: RL and RR are the back
speakers, SL and SR those at the side.

| Film | `pw-play` | mpv (PipeWire and PulseAudio) | VLC 3.0.24 (PulseAudio) | ffmpeg (PulseAudio) |
| :--- | :--- | :--- | :--- | :--- |
| Stereo | FL FR | FL FR | FL FR | FL FR |
| 4.0 (FL FR BL BR) | FL FR RL RR | FL FR RL RR | FL FR RL RR | FL FR RL RR |
| 5.1, surround at the side | FL FR FC LFE SL SR | FL FR FC LFE SL SR | FL FR FC LFE **RL RR** | FL FR FC LFE SL SR |
| 5.1, surround at the back | FL FR FC LFE RL RR | FL FR FC LFE RL RR | FL FR FC LFE RL RR | FL FR FC LFE RL RR |
| 5.1 as AC-3, surround at the side | not tried | FL FR FC LFE SL SR | no sound: that VLC had no AC-3 decoder | FL FR FC LFE SL SR |
| 7.1 | all eight | all eight | all eight | all eight |

- Every tone arrived in the channel shown at its full level. Nothing was mixed down, spread to other
  speakers or lost, so the app corrects nothing here.
- **VLC sends the surround of every 5.1 film to the back speakers.** They are heard a little further
  behind you than with mpv. Nothing is missing.
- PipeWire can fill the speakers that a film leaves empty (`channelmix.upmix`). It did not do so here
  in 4.0, 5.1 or stereo. With settings of your own it may. The page then shows sound at speakers that
  the film does not have.

With the app itself, in the same kind of session, mpv and VLC played a 5.1 and a 7.1 film into the
film output, mixed down and in a made-up film room. Every tone came out within 0.02 dB of the level
computed for it. Where an ear should hear nothing, it was silent, with one exception: with mpv on
PipeWire and a 7.1 film mixed down, about -75 dB was left. mpv leaves the same in a plain output with
eight channels, without the app.

**Not checked:** Jellyfin Media Player, other versions of the players, games, real headphones and
listening.

## What it costs

In a room of one second, on a desktop computer, a film takes about 3% of one processor core and music
about 1%. When nothing plays into an output, its sound path sleeps. One thing keeps both awake: a
program that listens to the output of your headphones, such as a volume mixer with moving level
meters. About twelve seconds after the last film sound, the film room then stops computing, and what
is left is about half a percent.
