# modc

modc compiles a text file and WAV samples to an Impulse Tracker (`.it`), FastTracker 2 (`.xm`) or ProTracker (`.mod`) module. It can also [convert an IT module](#convert-a-module) to a text file and WAV files. It has no dependencies.

## Install

```sh
cargo install modc
```

## Try the examples

Run these commands in a clone of this repository.

```sh
cargo run --example demo_samples        # makes the WAV files
cargo run -- examples/hello.modc        # makes examples/hello.it
ffplay examples/hello.it
```

| Song | Shows |
|---|---|
| `examples/hello.modc` | The first song to read: five samples, two patterns, and a comment for each part |
| `examples/winter.modc` | Arpeggio chords, a phrase and an echo |
| `examples/four-channels.modc` | A short song that compiles to IT, XM and MOD without warnings: all drums on one channel, and an echo without a second channel |
| `examples/instrument-demo.modc` | Six instruments from one sample: envelopes, filter sweeps, releases and overlapping notes |
| `examples/bigbeat.modc` | Swing, a long drum solo, recorded drums, a bass with one sample for each string, note slides, vibrato and volume slides |
| `examples/citrus-alarm.modc` | A breakbeat with quiet snare notes, a drum solo with repeated hits, and filter sweeps on drums and on an acid line |
| `examples/phonk.modc` | Drift phonk: a cowbell melody with an echo, a filter that opens, and a bridge in half time |
| `examples/cha-cha.modc` | A cha-cha-chá: a piano in octaves, congas, a flute, an electric piano and a cowbell solo |
| `examples/dub.modc` | Dub: short organ chords, a siren from a pitch envelope, echoes, and the noise of a record |
| `examples/house.modc` | Piano house: chords with four notes, strings that become quiet at each kick, and hats with random volumes on one channel |
| `examples/chiptune.modc` | A tune for a home computer from the eighties: pulse waves, fast arpeggio chords, vibrato, and phrases that play in a higher key |
| `examples/kernel-panic.modc` | Synth pop: a fast cowbell tune, a lead with slides, and popcorn from two cowbells |

`ffplay` must have libopenmpt support. You can also open the module in OpenMPT or Schism Tracker.

Usage: `modc SONG.modc [-o MODULE] [--strict] [--deny-warnings] [--watch [--play COMMAND]]`

The extension of `MODULE` selects the format: `.it`, `.xm` or `.mod`. Without `-o`, modc writes an IT module. For the limits of the other formats, refer to [XM modules](docs/xm.md) and [MOD modules](docs/mod.md).

In XM and MOD, vibrato and some other effects do not sound fully the same as in IT. modc writes them and shows a warning. With `--strict`, modc shows an error for each of them and does not write the module.

## Convert a module

```sh
modc song.it    # writes song.modc, and the WAV files in song-samples/
```

You can then read or change the module as text, and compile it again. Use `-o` to give a different name to the text file. modc does not replace files.

If the language has no equivalent for a part of the module, modc shows a warning with the first position. With `--deny-warnings`, modc shows the warnings and does not write files.

modc converts only IT modules. To convert a module in a different format, open it in OpenMPT and save it as an IT module. For the details, refer to [Converted modules](docs/convert.md).

## Errors

If a song has errors, modc shows each of them with its line and column, and does not write the module. After an error, modc continues at the next track or declaration.

```text
song.modc:3:14: `99` is not a whole number from 0 to 64
song.modc:9:9: unknown cell `H-3`. Use a note (`C-5`), ...
```

A track can have a second error after the first one. modc shows that error after you correct the first one.

## Warnings

modc shows a warning for a probable mistake, with its line and column. It writes the module in spite of the warning.

```text
song.modc:4:9: warning: the note `C-3` continues after the end of the song. Stop it with `^^`
```

| Condition | Result in the module |
|---|---|
| No track uses a sample. | The module contains the data of the sample. |
| The `order` line does not contain a pattern. | The pattern does not play. |
| An effect has a different sound in the format of the module. | The module contains the effect. Refer to [XM modules](docs/xm.md#differences-in-the-sound) and [MOD modules](docs/mod.md#differences-in-the-sound). |
| A note of a sample with a loop has no end before the end of the song. | The note continues, for example when the player repeats the song. |

A note has an end if `^^` or `==` stops it, if its volume decreases to 0, or if the envelope or the fade-out of its instrument ends it. There is no warning for a note if the song goes back to a previous entry of the order with `jump(1)`.

With `--deny-warnings`, modc shows the warnings and stops with an error. It does not write the module. Use this option in CI.

## Watch mode

```sh
modc song.modc --watch --play "ffplay -nodisp -loglevel error"
```

With `--watch`, modc compiles the song again after each change to the song file or to one of its samples. If the song has an error, modc shows the error and keeps the last good module.

With `--play`, modc starts the command after each good compilation and adds the path of the module as the last argument. It stops the previous player first. modc divides the command at spaces and does not use a shell. To stop modc and the player, press Ctrl+C.

## Language

```text
song "Title" tempo=125 speed=6

sample kick "kick.wav"
sample bass "bass.wav" volume=48 pan=20 root=C-5 loop=0..4000

pattern verse rows=32 {
  kick: [x... .... x.o. ....]*2
  bass: C-3 . . C-3:40 | D#3/H63 . . ^^
        .*24
}

order verse*4
```

Declare a name before you use it. A comment starts with `//`.

### Options

| Declaration | Option | Default | Meaning |
|---|---|---|---|
| `song` | `tempo` | 125 | 32 to 255. At speed 6 with 4 rows for each beat, this is the BPM. |
| `song` | `speed` | 6 | The number of ticks for each row. |
| `sample` | `volume` | 64 | 0 to 64. |
| `sample` | `pan` | center | 0 (left) to 64 (right). |
| `sample` | `root` | `C-5` | The note that plays the file at its recorded speed. |
| `sample` | `loop` | none | `all`, or `start..end` in frames. |
| `pattern` | `rows` | 64 | 32 to 200. |

Sample paths are relative to the song file. modc reads PCM WAV files with 8, 16, 24 or 32 bits, and 32-bit float WAV files. It mixes stereo files to mono.

### Tracks

A track starts with the name of a sample or an instrument, and a colon. It continues until the next track or `}`. Each track must have exactly one cell for each row of the pattern.

| Cell | Meaning |
|---|---|
| `.` | An empty row. |
| `x` | Play the root note. |
| `o` | Play the root note at half volume. |
| `C-3`, `F#4` | Play a note. `C-5` is middle C. |
| `C-3maj`, `F#4min7` | Play a [chord](#chords). |
| `riff`, `riff+5` | Play a [phrase](#phrases). |
| `^^` | Cut the note. |
| `==` | Release the note of an [instrument](#instruments). |
| `vibrato(6,3)` | An effect with decimal parameters. Refer to [Effects](docs/effects.md). |
| `H63` | The same effect as an Impulse Tracker code: a letter and two hexadecimal digits. |
| `C-3:40/vibrato(6,3)` | A note with a volume and an effect. Each part is optional. |

- You can write `x`, `o` and `.` together: `x..o`.
- `*4` repeats a cell, a word such as `x...`, or a group in `[ ]`. Groups can contain groups.
- `|` has no effect. Use it to divide the rows visually.

### Phrases

A phrase is a list of cells with a name. Declare it before the patterns, and write its name in a track:

```text
phrase riff {
  C-5 . E-5 . | G-5:40 . . .
}

pattern verse rows=32 {
  lead: riff riff+5 riff-2 riff
  bass: [riff-24]*4
}
```

- `riff+5` plays the phrase 5 semitones higher, and `riff-2` plays it 2 semitones lower.
- A phrase can have 1 to 200 rows. You can repeat it, and you can use it in groups and in other phrases.
- A phrase has no sound of its own. `x` and `o` play the root note of the track, and a transposition moves this note too.
- You cannot add a volume or an effect to the name of a phrase. Write them in the cells of the phrase.
- The name of a phrase cannot be a cell, such as `xo` or `A02`.

### Echo

Write `echo=rows,volume` after the name of a track to repeat the track later on a different channel:

```text
bell echo=3,14: A-5 . . C-6 | . . E-6 . | .*24
```

- The echo starts 3 rows later, and its notes have the volume 14.
- If a cell has a volume, the echo keeps the proportion. For a sample with `volume=40`, the echo of `A-5:20` has the volume 7.
- The echo copies the effects, but not the effects that change the full song, such as `tempo(140)`.
- The echo does not continue into the next pattern. In this example, the last 3 rows of the track have no echo. If the track stops a note in these rows, the echo stops on the last row of the pattern.
- If a sample has a loop, stop its note with `^^` or `==` before the end of the pattern. If you do not, and the next pattern has no echo for this track, the last note of the echo continues to play.
- To use `echo` and `chords` together, write `pad chords=channels echo=3,14:`. The echo then uses as many channels as the track.

### Chords

A chord is a root note and a type. Write `chords=channels` or `chords=arpeggio` after the name of the track to select how the chords play:

```text
pattern verse rows=32 {
  pad chords=channels:  A-4min7 .*15 | F-4maj .*15
  lead chords=arpeggio: A-4min .*15 | F-4maj .*15
}
```

| Option | Result |
|---|---|
| `chords=channels` | Each note of the chord has its own channel. |
| `chords=arpeggio` | One channel changes between the notes on each tick. A chord can have only three notes. |

| Type | Semitones above the root | Type | Semitones above the root |
|---|---|---|---|
| `maj` | 4, 7 | `min6` | 3, 7, 9 |
| `min` | 3, 7 | `maj7` | 4, 7, 11 |
| `dim` | 3, 6 | `min7` | 3, 7, 10 |
| `aug` | 4, 8 | `dom7` | 4, 7, 10 |
| `sus2` | 2, 7 | `dim7` | 3, 6, 9 |
| `sus4` | 5, 7 | `min7b5` | 3, 6, 10 |
| `maj6` | 4, 7, 9 | `add9` | 4, 7, 14 |

With `chords=channels`:

- The track has as many channels as its largest chord in the song. Each pattern uses the same number.
- A cell without a note, such as `^^`, `:20` or `D04`, applies to all notes of the chord. An effect that changes the full song, such as `tempo-up(2)`, is on the first channel only.
- If a new chord or note has fewer notes than the previous chord, the notes on the other channels stop. If the `new-note` option of the instrument is not `cut`, modc releases these notes. After that, only effects that change a setting of the channel, such as `channel-volume(32)`, `pan(0)` or `cutoff(60)`, apply to the other channels.

With `chords=arpeggio`:

- modc writes the arpeggio effect on each row, until the next note or `^^`.
- A chord cannot have an effect. An effect on a subsequent row replaces the arpeggio on that row.

An arpeggio does not continue into the next pattern. Write the chord again at the start of that pattern. With `chords=channels`, the notes continue until the same track in a later pattern plays or stops them. If the next pattern does not have this track with `chords=channels`, stop the chord at the end of the pattern.

### Instruments

An instrument plays a sample with envelopes, a filter and a fade-out:

```text
sample saw "saw.wav" volume=40 loop=all
instrument pad saw volume-envelope=0:0,24:64:sustain,120:0 new-note=release cutoff=90

pattern verse rows=32 {
  pad: C-5 .*15 | E-5 .*11 == . . .
}
```

The options `volume`, `pan`, `root` and `loop` of the sample apply to the instrument too. A sample and an instrument cannot have the same name.

An instrument can also use a different sample for each range of notes:

```text
instrument bass low:..G#2 middle:A-2..G#3 high:A-3..
```

In such an instrument, the cells `x` and `o` are errors, because there is no single root note. A note that is not in a range is also an error.

| Option | Default | Meaning |
|---|---|---|
| `volume` | 64 | 0 to 64. It multiplies the volume of the note. |
| `volume-envelope` | none | Values from 0 to 64. 64 is the volume of the note. |
| `pan-envelope` | none | Values from -32 (left) to 32 (right). 0 is the pan of the note. |
| `pitch-envelope` | none | Values from -32 to 32, in half semitones. 24 is an octave higher. |
| `filter-envelope` | none | Values from 0 to 64. 64 is the value of `cutoff`. |
| `cutoff` | 127 | 0 to 127. A low value makes the sound darker. |
| `resonance` | 0 | 0 to 127. A high value makes the frequencies near the cutoff louder. |
| `fade` | 256 | 0 to 256. The fade-out has a length of 1024 / `fade` ticks. 0 is no fade-out. |
| `new-note` | `cut` | What a new note does to the previous note of the track: `cut`, `continue`, `release` or `fade`. |
| `duplicate` | `off` | The previous notes of the track that are duplicates of a new note: `off`, `note` (the same note), `sample` (the same sample) or `instrument` (all notes). |
| `duplicate-action` | `cut` | What a new note does to its duplicates: `cut`, `release` or `fade`. |
| `volume-swing` | 0 | 0 to 100. The player changes the volume of each note by a random quantity, in percent. |
| `pan-swing` | 0 | 0 to 64. The player moves the pan of each note by a random quantity. |

An instrument can have a pitch envelope or a filter envelope, but not both.

An envelope has 2 to 25 points with commas between them. A point is `tick:value`, and the first point is at tick 0. The mark `:sustain` holds the envelope at a point until the cell `==` releases the note. The mark `:loop` on two points repeats the part between them.

For the release, overlapping notes, the filter and recipes for sounds, refer to [Instruments](docs/instruments.md).

### Channels

Without the option `channel`, modc selects the channels. Each sample and each instrument has its own channel. If a pattern has two tracks with the same name, the second track gets a second channel. An `echo` also has its own channel. A track with `chords=channels` has one channel for each note of its largest chord. A song can have 64 channels.

A channel plays one note at a time, so a new note stops the previous note. To use this for different sounds, write `channel=number` after the names of their tracks:

```text
pattern verse rows=32 {
  open channel=1:   [x... .... x... ....]*2
  closed channel=1: [..x. x.x. ..x. x.x.]*2
}
```

Here, each hit of the closed hi-hat stops the open hi-hat.

- The number is from 1 to 64. The same number is the same channel in all patterns.
- Two tracks on one channel cannot have a cell in the same row.
- An effect, a volume or `^^` applies to the note that plays on the channel, also if a different track started it. The tracks also share the memory of the effects.
- If an instrument has a `new-note` option other than `cut`, its note can continue after a note of a different track.
- A track with `channel` cannot have the options `chords` and `echo`.
- modc can write this option only to IT modules.

## Limits

- modc writes only IT, XM and MOD modules, and it converts only IT modules to text.
- XM and MOD do not have all the features of the language. If a song uses a feature that the format does not have, modc shows an error. Refer to [XM modules](docs/xm.md) and [MOD modules](docs/mod.md).

## Tests

```sh
cargo test                               # does not need a player
cargo test --test playback -- --ignored  # plays modules with ffmpeg and measures the audio
```

For the second command, `ffmpeg` must have libopenmpt support.

## License

MIT. See [LICENSE](LICENSE).
