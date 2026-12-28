# MOD modules

If the output file has the extension `.mod`, modc writes a ProTracker module:

```sh
modc song.modc -o song.mod
```

ProTracker is much smaller than Impulse Tracker. If MOD cannot contain a part of the song, modc shows an error with its position, and does not write the module. Thus, write a song for MOD from the start.

This song compiles to MOD:

```text
song "Small" tempo=140
sample kick "kick.wav"
sample bass "bass.wav" loop=all root=C-3

pattern main rows=64 {
  kick: [x... .... x... ....]*4
  bass: [C-3 . . ^^ | D#3/D02 D00 D00 . | G-2 . . ^^ | A#2 . . .]*4
}

order main*2
```

For a full song, refer to `examples/four-channels.modc`. It compiles to IT, XM and MOD.

## Limits

| Part | Limit in MOD |
|---|---|
| Channels | 4. The track option `channel` is an error. |
| Samples | 31, with a maximum of 131068 frames each |
| Notes | 3 octaves |
| Patterns | 64 |
| Rows in a pattern | 32 to 64 |
| Entries in the order | 128 |
| Speed | 31 |
| Effects in a cell | 1. A volume and a `^^` are also effects. |

- **Notes:** the 3 octaves depend on the playback rate of the sample. If a file has 8287 Hz and the option `root=C-5`, the notes are `C-4` to `B-6`. With 16574 Hz, they are `C-3` to `B-5`. If a note is not in the range, the error gives the range. Convert the file to a different sample rate.
- **Volume:** a note without a volume uses the volume of its sample. This volume is not an effect. Thus `x/A03` is possible, but `x:20/A03` is not.
- **Loops:** a loop must start and end at an even frame, and it must have 4 frames or more.
- **Rows:** MOD has 64 rows in each pattern. If a pattern is shorter, modc writes the effect `C00` in its last row. A track in this row must have a cell without an effect, or the song must have less than 4 channels.
- **Speed and tempo:** a MOD module starts with speed 6 and tempo 125. For different values, modc writes effects in the first row of the song. If the song has other `A` or `T` effects, write the start value yourself in the first row.

## Samples and instruments

- MOD has no pan. The option `pan` is an error. A player puts the channels 1 and 4 on the left, and the channels 2 and 3 on the right.
- An instrument can only select a sample for each range of notes. The options `volume`, `volume-envelope`, `pan-envelope`, `pitch-envelope`, `filter-envelope`, `new-note` (other than `cut`), `duplicate`, `volume-swing`, `pan-swing`, `cutoff` and `resonance` are errors.
- MOD has no release, so `==` is an error.

## Effects

| Effect | In MOD |
|---|---|
| `A`, `B`, `E`, `F`, `G`, `J`, `O`, `SB`, `SC`, `SD`, `SE` | Possible, with the conditions below. |
| `C` | The row can be 0 to 63. |
| `D` | Possible, but not `D0F` and `DF0`. |
| `H`, `U` | Possible, if the depth is not too small or too large for the note. |
| `K`, `L` | Only in a cell after `H` or `G` in the same pattern, for the same note. A fine slide, such as `KF1`, is not possible. |
| `Q` | Only in a cell with a note, without a change of the volume. |
| `R` | The depth must be an even number. |
| `T` | Only a tempo from 32. A tempo slide is not possible. |
| `I`, `M`, `N`, `P`, `V`, `W`, `X`, `Y`, `Z`, `S1` to `S8`, `S9`, `SA`, `SF` | Not possible. |

- A parameter `00` that repeats a parameter from a previous pattern, or from a row that `C` can skip, is an error. Write the full parameter in each pattern.
- Each loop with `SBy` needs its own `SB0` before it, in the same track of the pattern.
- A row with the `SBy` of a loop cannot have `B`, `C` or `SE`.
- A row with `SE` cannot have `B` or `C`, or a slide (`D`, `E`, `F`, `G`, `K` or `L`) in any track.
- A delayed note (`SD`) cannot follow a cut or a change of the volume. In MOD, the number of its sample sets the volume of the previous note on the first tick. For the same reason, the samples of the two notes must have the same `volume`.
- The delay of a note must be less than the lowest speed of the song.
- A slide to a note (`G`) needs a sample with a loop and an instrument with one sample.
- After a slide to a note and then `E` or `F`, a `G` must have a note.
- An arpeggio cannot follow a slide (`E`, `F`, `G` or `L`) on the same note.
- A slide cannot leave the 3 octaves. modc cannot find such a slide in a loop, in a pattern with more than one use, or in a song with more than one speed.
- If a cell can come after different notes, or after a note and also after a silence, and the uses need different data, modc shows an error. Write a note or `^^` before the cell.

## Differences in the sound

MOD can contain these effects, but the sound is not fully the same. modc writes them, and shows one warning for each kind of difference, at the first use. With `--strict`, each use is an error.

- **Slides (`E`, `F`, `G`):** MOD changes the period of a note, and not its pitch in equal steps. modc calculates the parameter from the note. A slide with `G` ends at the correct note, at approximately the same time. A slide with `E` or `F` ends near the same pitch. If the slide is in a loop or in a pattern with more than one use, or if the song has more than one speed, the difference becomes larger with each row.
- **Vibrato (`H`, `U`, `K`):** the wave does not move on the first tick of a row. At speed 6, a cycle is 20% longer than in IT. modc calculates the depth from the note and rounds it.
- **Tremolo (`R`):** the wave does not move on the first tick of a row.

These differences are in each module, also with `--strict`:

- The samples have 8 bits, so they have more noise.
- The channels are on the left or on the right.
- A change of the tempo starts one tick later.
- The pitch of a sample has steps of 1/8 semitone, and the period of a note is a whole number. The largest error is approximately 12 cents.

## The source of the numbers

The results in this guide come from measurements with libopenmpt. Other players can be different in the details.
