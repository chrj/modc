# modc

modc compiles a text file and WAV samples to an Impulse Tracker (`.it`) module. It has no dependencies.

## Install

```sh
cargo install modc
```

## Try the examples

Run these commands in a clone of this repository.

```sh
cargo run --example demo_samples        # makes the WAV files
cargo run -- examples/winter.modc       # makes examples/winter.it
ffplay examples/winter.it
```

| Song | Shows |
|---|---|
| `examples/winter.modc` | Arpeggio chords and an echo |
| `examples/instrument-demo.modc` | Six instruments from one sample: envelopes, filter sweeps, releases and overlapping notes |
| `examples/bigbeat.modc` | Swing, a long drum solo, recorded drums and bass, note slides, vibrato and volume slides |

`ffplay` must have libopenmpt support. You can also open the module in OpenMPT or Schism Tracker.

Usage: `modc SONG.modc [-o MODULE.it] [--watch [--play COMMAND]]`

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
| `^^` | Cut the note. |
| `==` | Release the note of an [instrument](#instruments). |
| `A02` | An Impulse Tracker effect. Refer to [Effects](docs/effects.md). |
| `C-3:40/H63` | A note with a volume and an effect. Each part is optional. |

- You can write `x`, `o` and `.` together: `x..o`.
- `*4` repeats a cell, a word such as `x...`, or a group in `[ ]`. Groups can contain groups.
- `|` has no effect. Use it to divide the rows visually.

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

| Option | Default | Meaning |
|---|---|---|
| `volume-envelope` | none | Values from 0 to 64. 64 is the volume of the note. |
| `pan-envelope` | none | Values from -32 (left) to 32 (right). 0 is the pan of the note. |
| `pitch-envelope` | none | Values from -32 to 32, in half semitones. 24 is an octave higher. |
| `filter-envelope` | none | Values from 0 to 64. 64 is the value of `cutoff`. |
| `cutoff` | 127 | 0 to 127. A low value makes the sound darker. |
| `resonance` | 0 | 0 to 127. A high value makes the frequencies near the cutoff louder. |
| `fade` | 256 | 0 to 256. The fade-out has a length of 1024 / `fade` ticks. 0 is no fade-out. |
| `new-note` | `cut` | What a new note does to the previous note of the track: `cut`, `continue`, `release` or `fade`. |

An instrument can have a pitch envelope or a filter envelope, but not both.

An envelope has 2 to 25 points with commas between them. A point is `tick:value`, and the first point is at tick 0. A point can also have marks:

- `:sustain` on one point holds the envelope there until the release. On two points, it repeats the part between them until the release.
- `:loop` on two points repeats the part between them.

The cell `==` releases the note. The envelopes then continue after the sustain. The fade-out starts immediately if there is no volume envelope, or if this envelope has a loop. If not, it starts at the end of the volume envelope.

With `new-note=continue`, or with `fade=0`, a note with a loop can continue until the end of the song. To stop such a note, use a volume envelope that ends at 0.

### Channels

Each sample and each instrument has its own channel. If a pattern has two tracks with the same name, the second track gets a second channel. Use this for chords and echoes. A song can have 64 channels.

## Limits

- modc writes only IT modules.
- An instrument plays one sample for all notes.
- An effect parameter is always two hexadecimal digits.

## License

MIT. See [LICENSE](LICENSE).
