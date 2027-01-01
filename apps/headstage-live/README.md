# Open Headstage for the Linux desktop

`headstage-live` adds an output called **Open Headstage** to a PipeWire system.
Whatever plays into it is heard on your headphones as if it came from two
loudspeakers in a measured room. The sound goes in and out in the same PipeWire
cycle. Only the limiter at the end adds a delay, of 1.5 ms.

## Build

You need Rust 1.87 or newer, clang, pkg-config and the PipeWire development
files (0.3.49 or newer). To draw its window, the program needs OpenGL 2.1 or
newer.

```sh
cargo build --release -p headstage-live
```

The program is then `target/release/headstage-live`. To start it from the
application menu, put it in a folder on your `PATH` and copy
`packaging/linux/open-headstage.desktop` to `~/.local/share/applications/`.

## Use

> **Set a safe level on your headphones' own output first.** The volume of Open
> Headstage applies only while it runs. If you turn it down and the program then
> quits or stops, your player moves straight to the headphones' own output, at
> the volume that output has. Set that one to the loudest you want to hear, and
> use the volume in the window for the rest.

1. Put room presets in `$XDG_DATA_HOME/open-headstage/rooms/presets`, which is
   normally `~/.local/share/open-headstage/rooms/presets`.
2. Start `headstage-live`, click the name at the top of the window and pick a
   room.
3. Choose **Open Headstage** as the output in your desktop's sound settings, or
   only for one program in a mixer such as pavucontrol.

The sound goes to the output that was the system default before, and follows the
default when you change it. Under **Output**, the window can also pin it to one
output. The program remembers that one. While it is unplugged, the sound goes to
the system default, and it moves over when the output is back. The program never
changes the default itself. When you quit, its output disappears and the
system goes back to another one. If Open Headstage was your chosen default, the
system remembers that and uses it again the next time the program runs, at the
volume the system last had for it.

Only one copy runs at a time. If you start the program again, the window of the
running one opens.

The switch **Room / Bypass** compares the room with the original sound at the same
loudness. A room can make peaks 10 dB higher than they were. So that they stay
clean, everything plays 7 dB below the original sound, with the volume at 0 dB,
and a limiter holds every peak that would still pass -1 dBFS. How often there is
one depends on the room. In some rooms, very loud music keeps the limiter busy at
0 dB, and its loudest moments come out a decibel or two quieter. If the end of a
meter lights up, or the number beside **Limiter** keeps rising, turn the volume
down a little.

## Films in 5.1 and 7.1

A second output, **Open Headstage films (7.1)**, plays films from seven speakers
around you. Choose it once in the player, and leave **Open Headstage** as the output
for music. `python3 tools/make_rooms.py --film` makes the film rooms; without one you
hear a plain stereo mix. The line **Films** in the window opens the page with the
film rooms, what plays and how to set up VLC and mpv. Height channels are not
decoded. [docs/films.md](../../docs/films.md) has the details, and what each player
sends.

## Correct your headphones

Every headphone colours the sound. On the page **Headphones**, search for yours and
pick it. Its correction is downloaded once, takes about 50 kB and then works
offline. If the same headphone is there several times, different people measured
it, or on different devices: try them and keep the one you like. Pick **None** if
your headphones or your amplifier correct the sound already. That is also how the
program starts the first time.

The correction plays in the room and in bypass, because the headphones are the same
in both. **Corrected / Not corrected** compares at equal loudness, measured with
pink noise. Music with much bass or treble can still differ a little. A correction
usually makes everything a few decibels quieter, and the page says by how much.

Without the rule **Only with these headphones** (see below), the correction also
plays when the sound goes to another output, such as the loudspeakers of your laptop.
With the rule, it is off while those headphones are not plugged in, and the page says
**Not used now**.

A target is the sound that a headphone is corrected to. **AutoEq's own** fits every
headphone. Two more targets come with the program, both for in-ear headphones. You
can import others from a CSV file with the columns `frequency` and `raw`; the page
then asks for which measuring device and which kind of headphone the target was made.
Some headphones have no published measurement and can only use AutoEq's own.

The program connects to the internet for nothing else, and only after a click: when
the correction you choose is not on your computer or its file is damaged, or when you
press **Download again**. The file comes from GitHub, which then sees
your network address and which headphone it is.
If a download fails, the sound and your choice stay as they were. If a file on your
computer is damaged, the program plays without a correction and says so.

The corrections are by [AutoEq](https://github.com/jaakkopasanen/AutoEq), by Jaakko
Pasanen, from measurements by many people. The page names them and shows the licence.
**Remove downloads** deletes the corrections and your choice, but not targets that
you imported.

## Other outputs

If the chosen output plays back into Open Headstage through another program, the
sound is muted and the window says so.

## When the room plays

The line under the pictures says whether the room is on, and if not, why. **When
the room plays**, beside it, opens two rules. Both are off at first.

- **Only with these headphones:** Choose an output. The sound goes there whenever
  it is plugged in, and only then the room is on. Otherwise you hear the original
  sound on the system's output. This needs headphones that are an output of their
  own in your sound settings, as with USB or Bluetooth. On many laptops, the
  headphone jack and the loudspeakers are one and the same output. The rule cannot
  tell them apart, and the room stays on for both.
- **Off while Steam is open:** The room goes off when Steam starts and comes back
  when it ends. Every two seconds, the program looks for a program of yours named
  `steam`. It looks at nothing else.

The switch **Room / Bypass** always works. What you choose there stays until the
headphones are plugged in or out, or Steam opens or closes. Then the rules decide
again.

## In the background

`headstage-live --background` starts with sound and without a window. Start the
program again to open the window. When you close it, the sound goes on; **Quit** in
the window stops everything. Without `--background`, closing the window quits.

The window can only open on the screen that the program was started on. If there
was none, or if it was restarted since, the sound goes on and a message tells you
to end `headstage-live` and start it again.

To start it whenever you log in, put the program in `~/.local/bin`, then:

```sh
cp packaging/linux/open-headstage.service ~/.config/systemd/user/
systemctl --user enable --now open-headstage.service
```

It is started again if it fails, for example because PipeWire restarts, but not
after **Quit**. To undo this, run
`systemctl --user disable --now open-headstage.service`.

## The window

The window is the one of the Open Headstage plugin, with only the controls that
this program has. It shows the same sound in four ways: **Seat** is the view from
your chair, **Plan** looks down on the room, **Ears** shows when the sound of a
loudspeaker reaches each ear, and **Knobs** has everything on one page. The
loudspeakers are part of the measurement, so you cannot move them.

The volume moves when you drag or click its slider, drag its number or press the
arrow keys. To type one, click the number and press Enter at the end. The mouse
wheel does nothing there, so a slip cannot make everything louder.

**Status** shows how much of one processor core the sound and the rest of the
program use, the size of the buffer, and how many blocks came too late. While
nothing changes, the window is not drawn again. While sound plays, its meters
move five times a second, on the page **Films** up to 30 times a second, or once a
second while you work in another window. On X11 they do not move at all while the
window is minimised. Wayland does not tell a program that it is minimised, so there
the once a second stays.

The program remembers the room, the film room, the output, the bypass, the two rules, the volume,
the view, the look and whether you hear the corrected sound in
`$XDG_CONFIG_HOME/open-headstage/live.json`, which is normally
`~/.config/open-headstage/live.json`. It remembers a bypass only if you chose it,
not if a rule did. If that file is damaged, the volume starts
at -30 dB. If the room is not there any more, the sound passes through without
one, and the window says so. The headphones, the target and the downloads are in
`$XDG_DATA_HOME/open-headstage/eq`, which is normally
`~/.local/share/open-headstage/eq`. With `--no-window` nothing is read or
remembered, and the headphones are not corrected.

If your computer cannot draw the window because OpenGL is missing or too old, the
sound runs all the same and a desktop message tells you so. To stop the program
then, end `headstage-live`, for example with `pkill headstage-live`.

## Command line

```
headstage-live [--room <preset.wav>] [--rooms-dir <dir>] [--output <node.name>]
               [--background | --no-window] [--list-outputs]
```

Without `--room` and `--output`, the window starts with the room and the output of
last time. With them, they count for this run only: what the program remembers
changes only when you choose something in the window.

With `--no-window` it reads one command per line and answers each with one line
of JSON:

| Command | Effect |
|---|---|
| `room <path>` | change the room; a bad file is refused and the sound stays as it is |
| `room none` | no room: the original sound, at the same loudness as a room |
| `film-room <name>` | change the film room: the name of one in the folder `film`, or a path |
| `film-room none` | no film room: films are mixed down to stereo |
| `bypass on`, `bypass off` | original sound at matched loudness, or the room |
| `volume <dB>` | -60 to 0 |
| `only-with <node.name>`, `only-with off` | the room is on only while the sound goes to this output; this does not move the sound |
| `off-for-steam on`, `off-for-steam off` | the room is off while Steam runs |
| `status` | everything about the state, see below |
| `quit` | fade out and leave |

In the answer to `status`, `room_on` tells whether the room is on, and `reason` why:
`on`, `headphones`, `steam` or `manual`. `bypass` is the opposite of `room_on`.
`headroom_db` is how far below the original sound everything plays, and
`delay_samples` is the delay of the limiter at the present rate. `limited` counts
the samples, each for both ears, that the limiter held back.

`films` holds the same for the film output, and also the `player` that plays into it
(`null` if none does), its `channels`, and `peaks`: the highest sample since the last
`status` of front left, front right, centre, side left, side right, back left, back
right and bass.

`late_blocks` counts blocks that took longer to process than they last.
`missed_blocks` counts cycles that passed without the program getting its turn,
because the system woke it too late or stopped it. The window shows the sum as **Late blocks**.
Neither sees a block that was finished in good time but started too late; in
`pw-top`, the ERR column counts those as well.

The first line, with `"event":"ready"`, comes when the output exists. The end of
the input does not quit; `quit`, SIGINT and SIGTERM do.

## Presets

A preset is a WAV file with four channels of 32-bit float samples, in this
order:

1. left loudspeaker to left ear
2. left loudspeaker to right ear
3. right loudspeaker to left ear
4. right loudspeaker to right ear

Any sample rate will do; it is converted to the rate of the system. A preset
holds at most 524288 samples per channel. If conversion makes it longer than
that, its end is faded out: at 192 kHz, 2.7 seconds remain.

A file that is silent or damaged is refused, and so is one that makes music more
than 15 dB louder or a single frequency more than 20 dB louder. Measured rooms
stay far below the first limit and reach about 11 dB of the second.

A film room has fourteen channels: for front left, front right, centre, side left,
side right, back left and back right, the left ear and then the right one. It belongs
in the folder `film` inside the folder of the presets. The program starts in `CR1`, or
else in the first one, until you choose another in the window.

Presets are not shipped with the program. `python3 tools/make_rooms.py` makes two
from the WDR control room measurements (zenodo.org/records/3930833). If you pass on
converted rooms, license them CC BY-SA 4.0 with the credit in
[LICENSES.md](../../LICENSES.md).

## Limits

- No head tracking.
- When a player closes its stream, the last of the room's reverberation is cut
  off with it.
