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

A track starts with the name of a sample and a colon. It continues until the next track or `}`. Each track must have exactly one cell for each row of the pattern.

| Cell | Meaning |
|---|---|
| `.` | An empty row. |
| `x` | Play the root note. |
| `o` | Play the root note at half volume. |
| `C-3`, `F#4` | Play a note. `C-5` is middle C. |
| `^^` | Cut the note. |
| `A02` | An Impulse Tracker effect. Refer to [Effects](docs/effects.md). |
| `C-3:40/H63` | A note with a volume and an effect. Each part is optional. |

- You can write `x`, `o` and `.` together: `x..o`.
- `*4` repeats a cell, a word such as `x...`, or a group in `[ ]`. Groups can contain groups.
- `|` has no effect. Use it to divide the rows visually.

### Channels

Each sample has its own channel. If a pattern has two tracks with the same sample, the second track gets a second channel. Use this for chords and echoes. A song can have 64 channels.

## Limits

- modc writes only IT modules, in sample mode. Envelopes, filters and new note actions are not available.
- An effect parameter is always two hexadecimal digits.

## License

MIT. See [LICENSE](LICENSE).
