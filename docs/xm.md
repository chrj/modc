# XM modules

If the output file has the extension `.xm`, modc writes a FastTracker 2 module:

```sh
modc song.modc -o song.xm
```

XM does not have all the features of Impulse Tracker. If XM cannot contain a part of the song, modc shows an error with its position, and does not write the module.

## Limits

| Part | Limit in XM |
|---|---|
| Channels | 32. The track option `channel` is an error. |
| Instruments, and samples that a track uses | 128 together |
| Samples in one instrument | 16 |
| Notes | `C-1` to `B-8`. A sample with a high sample rate has a lower limit. |
| Speed | 31 |
| Points in an envelope | 12. A loop and a fade-out can each need one more point. |

An XM module contains a copy of a sample for each instrument that uses it. Thus the module can be larger than the IT module.

## Instruments

These options have no equivalent: `new-note` (other than `cut`), `duplicate`, `volume-swing`, `pan-swing`, `cutoff`, `resonance`, `pitch-envelope` and `filter-envelope`.

- A sustain must have one point. If the envelope also has a loop, the sustain must be before the last point of the loop.
- XM has no option `volume` for an instrument. modc multiplies the values of the volume envelope by this option, and rounds them to whole numbers.
- If one sample of an instrument has the option `pan`, all its samples must have it.

## Effects

| Effect | In XM |
|---|---|
| `A`, `B`, `E`, `F`, `G`, `J`, `O`, `SB`, `SC`, `SD`, `SE` | Possible, with the conditions below. |
| `C` | The row can be 0 to 63. |
| `D`, `K`, `L` | Possible. `K` and `L` cannot use a fine slide, such as `KF1`. |
| `H`, `R` | The depth must be an even number. |
| `U` | Only the depth 8 is possible. |
| `P` | Only an amount from 1 to 3 is possible. |
| `Q` | Only in a cell with a note, without a change of the volume, and without envelopes. |
| `T` | Only a tempo from 32. A tempo slide is not possible. |
| `V`, `W` | The value must be an even number. |
| `X`, `S8` | The sample must have the option `pan`. |
| `I`, `M`, `N`, `Y`, `Z`, `S1` to `S7`, `S9`, `SA`, `SF` | Not possible. |

- A parameter `00` that repeats a parameter from a previous pattern, or from a row that `C` can skip, is an error. Write the full parameter in each pattern.
- In XM, each note sets the pan of its sample again. Write the pan effect in the cell of each note.
- A loop must start with `SB0` on the first row of the pattern, in the same track as its `SBy`. A track can have only one loop in a pattern.
- A row with the `SBy` of a loop cannot have `B`, `C` or `SE`.
- A row with `SE` cannot have a slide (`D`, `E`, `F`, `G`, `K`, `L` or `P`) in any track.
- A delayed `==` (`SD`) cannot have a volume.
- A slide to a note (`G`, `L`) needs a sample with a loop and an instrument with one sample. It cannot follow a release.
- After a slide to a note and then `E` or `F`, a `G` must have a note.
- An arpeggio cannot follow a slide (`E`, `F`, `G` or `L`) on the same note.
- If a pattern plays more than one time, or if a jump or a loop goes to it, a cell can sometimes come after a note and also after a silence. If the two uses need different data, modc shows an error. Write a note or `^^` before the cell.

## Differences in the sound

XM can contain these effects, but the sound is not fully the same. modc writes them, and shows one warning for each kind of difference, at the first use. With `--strict`, each use is an error:

```sh
modc song.modc -o song.xm --strict
```

- **Vibrato and tremolo (`H`, `U`, `K`, `R`):** in XM, the wave does not move on the first tick of a row. At speed 6, a cycle is 20% longer than in IT. The vibrato also starts in the opposite direction.
- **Arpeggio (`J`):** if the speed is not a multiple of 3, the notes have a different order and different lengths. If all speeds in the song are multiples of 3, the arpeggio is the same.

Two small differences are possible in each module, also with `--strict`:

- A player rounds the pitch of a sample to 1/16 semitone. The largest error is 3 cents.
- modc rounds the volume envelope if the instrument has the option `volume`.

## The source of the numbers

The results in this guide come from measurements with libopenmpt. Other players can be different in the details.
