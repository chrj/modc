# Converted modules

This page describes the text that modc writes for an IT module, and the differences between the two. For the command, refer to the [README](../README.md#convert-a-module).

## The parts of the text

| Part of the module | Result in the text |
|---|---|
| Message | Comments at the start of the file. |
| Sample | A `sample` line and a WAV file with 16 bits. The file name starts with the number of the sample. |
| Instrument | An `instrument` line. If an instrument has only a sample and no other settings, its tracks use the sample. |
| Pattern 3 | `pattern p3` |
| Channel | A track for each sound that the channel plays. The option [`channel`](../README.md#channels) keeps the tracks on one channel. |
| Effect | The [code of the effect](effects.md), for example `H84`. |
| Effect in the volume column | The equal effect, for example `D02`. |
| Start value of a channel or of the volume of the song | An effect at the start of the first pattern. |

- modc makes each name from the text in the module. It keeps letters, digits and `_`, and writes `-` for other characters. If there is no text, the name is a word and a number, such as `sample4`.
- If the instruments use a sample with different pitches or pans, the text has a `sample` line for each of them. These lines have the same WAV file.
- A cell can depend on the pattern before it. For example, a note without an instrument number uses the last number of the channel. If a pattern has different notes in a later use, modc writes it again with a name such as `p3-2`.
- If a loop plays forward and then backward, the WAV file contains the two directions.
- A pattern of the language has 32 rows or more. For a shorter pattern, modc adds empty rows, and the effect `C00` goes to the next pattern before them.

## Differences

modc shows a warning for each of these differences. The warning shows the first position in the module, and the number of positions.

| Part of the module | Result in the text |
|---|---|
| A cell with an effect and an effect in the volume column | Only the first effect. |
| A cell with only an instrument number that changes the sound | The new sound plays the note from its start. |
| A cell that starts the fade-out without a release | `==` |
| A note without an instrument number, after an effect with an unknown result for the volume | The note has the volume of the sample. |
| Amiga slides | The slides have a different size, because the language has linear slides. |
| The old effects of Impulse Tracker | Vibrato and the sample offset have a different result. |
| Macros for the effect `Z` | `Z` changes the filter. |
| A different mixing volume or stereo separation | The song has a different total volume or width. |
| Automatic vibrato of a sample | The sample has no vibrato. |
| A loop that ends at the release of a note | The loop does not end. |
| An envelope with 25 points and a loop with only the last point | The envelope has no loop, and the fade-out starts at its end. |
| A stereo sample | A mono file. |
| The change of the pan with the pitch, MIDI settings, and envelopes that continue in the next note | The text does not contain them. |
| A pattern with more than 200 rows | The first 200 rows. |
| An effect of a different tracker | The text does not contain it. |

Some old modules have the instrument format of Impulse Tracker 1. modc cannot read them. Open the module in OpenMPT and save it again.

modc does not know the names and the comments of the text that made a module. If you compile a song and convert the module, the text has no phrases, chords or echoes. It contains their notes.
