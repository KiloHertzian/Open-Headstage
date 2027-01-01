# Rooms, ears and headphone curves

## Rooms

No recordings come with the code. One command fetches two real studios and turns them into rooms:

```sh
python3 tools/make_rooms.py
```

They are Control Room 1 and Control Room 7 of the broadcaster WDR in Cologne, measured by Philipp
Stade, Benjamin Bernschütz and Maximilian Rühl:
[Zenodo record 3930833](https://zenodo.org/records/3930833). The record says CC BY 4.0 and the paper
with it says CC BY-SA 3.0. This project treats converted rooms as [CC BY-SA 4.0](../LICENSES.md),
with credit.

### Film rooms (7.1)

```sh
python3 tools/make_rooms.py --film
```

This makes a room of seven speakers from each of the two studios, in the folder `film` inside the
rooms folder. Only two speakers were measured, so each of the seven is one of them heard with the
head turned: the room turns with it, which is an approximation. The Linux app plays them:
[Films in 5.1 and 7.1](films.md) says how. The plug-in and the Android app do not.

A film room is a WAV file with 32-bit float samples and 14 channels: for each of front left, front
right, centre, side left, side right, back left and back right, the left ear and then the right one.

### Head tracking

```sh
python3 tools/make_turn_rooms.py --out FOLDER
```

For each of the two studios this makes `CR1-turn.wav` or `CR7-turn.wav`: the first part of the sound
for 360 head directions, so that the speakers can stay in place when you turn your head. The
programs cannot use these files yet. More in [head-tracking.md](head-tracking.md).

### Your own room file

A room is a WAV file with 32-bit float samples and four channels, in this order:

1. left speaker to left ear
2. left speaker to right ear
3. right speaker to left ear
4. right speaker to right ear

On Linux, put it in `~/.local/share/open-headstage/rooms/presets`. The plug-in can use another folder,
named in `OPEN_HEADSTAGE_ROOMS`. A JSON file with the same name gives its title, size and credit;
[`tools/room-info`](../tools/room-info) has examples. Without a room, the Linux and Android apps play
the plain sound.

If you have measured a room and can share it, the
[room form](https://github.com/KiloHertzian/Open-Headstage/issues/new?template=room_measurement.md)
says what is needed.

## Ears (plug-in)

Without a room, the plug-in can place two speakers around you with a SOFA file, a measurement of how
sound reaches one person's or a dummy head's ears. Choose it under **Ears**.
`data/hrtf/subject_003.sofa` in this repository works
([its licence](../LICENSES.md#cipic-ear-measurements)). With neither a SOFA file nor a room, the sound
passes through unchanged.

## Headphone curves (plug-in)

If your headphones or your amplifier already correct their sound, leave this off. Otherwise set up to
ten bands under **Headphones**, or import a CSV file:

```csv
Filter-Type,Fc,Q,Gain
PK,1000,1.0,-3.5
HS,8000,0.7,2.0
```

`PK` is a peak, `LS` a low shelf, `HS` a high shelf. AutoEq's `ParametricEQ.txt` files are not read
yet.
