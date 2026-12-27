# Instruments

An instrument plays a sample with envelopes, a filter and a fade-out. Many instruments can use the same sample. The song `examples/instrument-demo.modc` makes six different sounds from one sample.

For the list of options and their limits, refer to the [README](../README.md#instruments).

## The first instrument

```text
sample saw "saw.wav" loop=all
instrument pad saw volume-envelope=0:0,24:64:sustain,120:0 new-note=release

pattern verse rows=32 {
  pad: C-5 .*15 | E-5 .*11 == . . .
}
```

The volume increases for 24 ticks and stays at 64 until the release. The `E-5` releases the `C-5`, because the instrument has `new-note=release`. The cell `==` releases the `E-5`. After its release, each note decreases to silence in 96 ticks.

A long note needs a sample with a loop. If the sample has no loop, the note stops at the end of the sample.

## More than one sample

A sample does not sound natural if it plays far from its recorded pitch. An instrument can use a different sample for each range of notes. This is the bass guitar of `examples/bigbeat.modc`, with one sample for each string:

```text
instrument bass estring:..G#2 astring:A-2..C#3 dstring:D-3..A-3 gstring:A#3..
```

- `A-2..C#3` contains the two notes and all notes between them.
- `..G#2` starts at the lowest note, and `A#3..` ends at the highest note.
- The ranges cannot have a note in common.
- If a track uses a note that is not in a range, modc shows an error.
- The cells `x` and `o` are errors, because each sample has its own root note.

The options `volume`, `pan`, `root` and `loop` of each sample apply to the notes in its range. The envelopes and the filter of the instrument apply to all notes.

All samples play on one track, so a new note also stops a note of a different sample. A slide with `G` changes immediately to the sample of the new note. A slide with `E` or `F` keeps the sample.

## Envelopes

An envelope changes a value during the note. It is a list of points, and a point is `tick:value`. Between two points, the value changes in a straight line.

### Ticks and time

A tick has a length of 2.5 / tempo seconds. A row has `speed` ticks.

| Tempo | One tick | 100 ms | One second | One row at speed 6 |
|---|---|---|---|---|
| 100 | 25 ms | 4 ticks | 40 ticks | 150 ms |
| 125 | 20 ms | 5 ticks | 50 ticks | 120 ms |
| 150 | 16.7 ms | 6 ticks | 60 ticks | 100 ms |

An envelope follows the tempo of the song. If you change the speed, the envelope does not change, but each row has a different number of ticks.

### Sustain and loop

| Marks | Result |
|---|---|
| `:sustain` on one point | The envelope stays at this point until the release. |
| `:sustain` on two points | The part between the points repeats until the release. |
| `:loop` on two points | The part between the points repeats, also after the release. |

For example, this envelope makes a tremolo until the release:

```text
instrument organ saw volume-envelope=0:64:sustain,6:40,12:64:sustain,30:0
```

### Volume

The volume of the note, the option `volume` of the instrument and the envelope multiply. If each of them is 32, the result is 1/8 of the full volume. A volume in a cell, such as `C-5:64`, replaces the volume of the sample but not the envelope.

If many instruments use the same sample, use the option `volume` of each instrument to set the balance. Then the envelope can use the full range from 0 to 64.

### Pan

The values move the sound from the pan of the sample: -32 is fully left, 0 has no result, and 32 is fully right. If the sample is not in the center, the movement is smaller. A sample with `pan=0` or `pan=64` does not move.

### Pitch

The values are half semitones, so 2 is one semitone and 24 is one octave. The largest change is 16 semitones up or down.

### Filter

The value is a part of `cutoff`: the filter uses cutoff × value / 64. With `cutoff=100`, the value 32 is the same as `cutoff=50`. Thus the envelope can only close the filter, not open it more than `cutoff`.

## The release

These events release a note:

- The cell `==`
- A new note on the same track, if the instrument has `new-note=release`
- The effect `S71`, for the previous notes that continue to play. Refer to [Effects](effects.md#effects-for-songs-with-instruments).

After the release, each envelope continues from its sustain. The volume envelope also controls the start of the fade-out:

| Volume envelope | Start of the fade-out |
|---|---|
| None | At the release |
| With a loop | At the release |
| Without a loop | At the last point |

The fade-out decreases the volume to 0 in 1024 / `fade` ticks:

| `fade` | Ticks | Time at tempo 125 |
|---|---|---|
| 256 (default) | 4 | 80 ms |
| 64 | 16 | 320 ms |
| 32 | 32 | 640 ms |
| 8 | 128 | 2.6 s |
| 0 | No fade-out | |

A volume envelope without `:sustain` and `:loop` comes to its last point without a release, and the fade-out then starts. Thus the envelope `0:64,24:32` does not hold the note at 32. To hold the note, write `24:32:sustain`.

The cell `^^` does not release the note. It stops the note immediately.

## New notes

`new-note` sets what a new note does to the previous note of the track:

| Value | The previous note |
|---|---|
| `cut` | Stops immediately. This is also the result for a plain sample. |
| `continue` | Continues as if there is no new note. |
| `release` | Is released, the same as with `==`. |
| `fade` | Starts its fade-out immediately. The envelopes stay in their sustain. |

With the last three values, one track can play more than one note at the same time. The cells `^^` and `==` apply only to the newest note.

CAUTION: With `continue`, use a volume envelope without `:sustain` and `:loop`. A new note does not release the previous note, so a sustain or a loop holds that note until the end of the song. The same occurs if there is no volume envelope and the sample has a loop. With `fade=0`, the envelope must also end at 0. To stop notes that continue, use the effect `S70` or the option `duplicate`.

### Duplicate notes

If a track plays the same note many times, the copies that continue add together. The sound becomes louder, and the player can use all its voices. To prevent this, use `duplicate`:

```text
instrument pluck wave new-note=continue duplicate=note duplicate-action=fade
```

`duplicate` sets which previous notes of the track are duplicates of a new note:

| Value | Duplicates |
|---|---|
| `off` | None. This is the default. |
| `note` | The same note. Different notes continue. |
| `sample` | The notes that use the same sample. This is useful for an instrument with more than one sample. |
| `instrument` | All previous notes. |

`duplicate-action` sets what the new note does to its duplicates: `cut` (default), `release` or `fade`. The results are the same as for `new-note`.

- `new-note` applies to the previous note, and `duplicate-action` applies to all duplicates. If the previous note is a duplicate, the two actions apply.
- With `new-note=cut`, the previous note stops, so `duplicate` usually has no result.
- `duplicate-action` without `duplicate` is an error.
- The check does not find the notes of a different instrument, also if the two tracks have the same [`channel`](../README.md#channels).

## Random changes

A drum part sounds mechanical if all hits are the same. With `volume-swing` and `pan-swing`, the player changes each new note by a random quantity:

```text
sample closed "hat.wav"
instrument hat closed volume=50 volume-swing=20 pan-swing=6
```

- `volume-swing` is the largest change, in percent of the `volume` option. With `volume=50 volume-swing=20`, the volume is between 40 and 60.
- `pan-swing` is the largest movement to the left or to the right. The unit is the same as for the `pan` option of a sample.

The volume of an instrument cannot be more than 64. With `volume=64`, the player can only make notes quieter, and approximately half of the notes do not change. For changes in the two directions, use a lower `volume`.

The player selects the random values, so each playback of the song is different. This is also true if you convert the module to an audio file.

## The filter

The filter removes the frequencies above the cutoff:

| `cutoff` | Half of the level at |
|---|---|
| 20 | 350 Hz |
| 40 | 600 Hz |
| 60 | 1060 Hz |
| 80 | 1850 Hz |
| 100 | 3080 Hz |
| 120 | 5060 Hz |

With `cutoff=127` and no resonance, the filter is off. A high `resonance` makes the frequencies near the cutoff louder. The filter has more effect on a bright sample, such as a saw wave, than on a dark sample.

The effects `Z00` to `Z7F` change the cutoff during the song. `Z80` to `Z8F` change the resonance. For the cutoff, these rules apply:

- If the instrument has the `cutoff` option, each new note sets the cutoff again.
- If the instrument has no `cutoff` option, the value of the effect stays for the next notes of the track.
- In a cell with a note, such as `C-5/Z30`, the effect replaces the `cutoff` option for that note.

For a sweep over many notes, do not use the `cutoff` option. The recipe for the acid bass shows this.

## Recipes

All recipes use this sample, which has a bright sound and a loop:

```text
sample wave "samples/bb-solo.wav" loop=16856..33712
```

### Pad

```text
instrument pad wave volume=11 volume-envelope=0:0,48:64:sustain,150:0 filter-envelope=0:12,96:52:sustain,150:10 cutoff=100 new-note=release
```

The volume and the filter open slowly. With `new-note=release`, the old chord decreases while the new chord increases. To play a chord, use a track with [`chords=channels`](../README.md#chords).

### Pluck

```text
instrument pluck wave volume=20 volume-envelope=0:64,8:35,72:0 filter-envelope=0:64,12:26,72:8 cutoff=112 resonance=50 new-note=continue
```

The envelopes have no sustain, so all notes have the same length. The filter closes faster than the volume decreases, as on a string. The notes of a fast melody sound together.

### Bass

```text
instrument bass wave volume=27 volume-envelope=0:64,24:50:sustain,32:0 filter-envelope=0:64,16:22 cutoff=74 resonance=56
```

The filter makes the start of each note bright. The release has only 8 ticks, so `==` makes short, exact notes. With the default `new-note=cut`, two low notes do not mix.

### Acid bass

```text
instrument acid wave volume=28 volume-envelope=0:64,12:46:sustain,18:0 resonance=100
```

The resonance is high and there is no `cutoff` option. The track moves the filter:

```text
acid: D-3/Z14 . D-3/Z16 D-4/Z18 . D-3/Z1A F-3/Z1C .
```

### Lead

```text
instrument lead wave volume=18 volume-envelope=0:64,10:53:sustain,60:0 pitch-envelope=0:-4,4:0 pan-envelope=0:0:loop,24:-24,72:24,96:0:loop cutoff=108 new-note=release
```

Each note starts two semitones too low and comes to the correct pitch in 4 ticks. The pan envelope has a loop, so the sound moves from left to right during the full note.

### Tom

```text
instrument tom wave volume=44 volume-envelope=0:64,8:47,34:0 pitch-envelope=0:16,34:-24 cutoff=58
```

A fast decrease of the pitch makes a drum. Make the envelopes shorter for a kick, and longer for a deep tom.

## The source of the numbers

The numbers in this guide are the results of measurements with libopenmpt. Other players can be different in the details.
