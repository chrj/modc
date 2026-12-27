# Effects

An effect changes how a note or the song plays. This guide describes the Impulse Tracker effects that are useful in modc, with the size of each change.

For the effects that are possible in the other formats, refer to [XM modules](xm.md) and [MOD modules](mod.md).

## How to write an effect

You can write an effect as a name or as a code. `C-5/vibrato(8,4)` and `C-5/H84` have the same result.

- A name has decimal parameters in parentheses, with commas between them. Do not write spaces in an effect. A name without parameters has no parentheses: `loop-start`.
- A code is an Impulse Tracker letter and two hexadecimal digits. In this guide, `x` is the first digit and `y` is the second digit. `xx` is one number with two digits.

The tables in this guide give the name and the code of each effect. In the names, `x`, `y` and `xx` are decimal numbers. If a parameter is out of range, the error gives the permitted range. Some codes have no name.

```text
lead: C-5/H84 H00 H00 . | E-5:40/D04 D00 D00 ^^
```

- `C-5/H84` plays a note with an effect.
- `H00` on its own applies an effect to the note that plays.
- A cell can have one effect. To use two global effects on one row, add a second track.

The volume in a cell (`E-5:40`) is not an effect. You can use it together with an effect. It is a decimal number from 0 to 64.

| Hexadecimal | 04 | 08 | 0A | 0F | 10 | 20 | 40 | 80 | FF |
|---|---|---|---|---|---|---|---|---|---|
| Decimal | 4 | 8 | 10 | 15 | 16 | 32 | 64 | 128 | 255 |

## Rows and ticks

The player divides each row into ticks. The `speed` of the song is the number of ticks in a row, and the `tempo` sets the length of a tick:

- Length of a tick: 2.5 / tempo seconds. At tempo 125, this is 20 ms.
- Length of a row: speed × 2.5 / tempo seconds. At tempo 125 and speed 6, this is 120 ms.

Most slides do nothing on the first tick of a row. Thus a slide at speed 6 makes 5 steps in each row. If you change the speed, the slides change too.

## Effects stop at the end of the row

An effect applies to one row. To continue a slide or a vibrato, write the effect on each row. The parameter `00` uses the last parameter again:

```text
lead: C-5/H84 H00 H00 H00
lead: C-5/H84 H00*15
```

A name always gives its parameters, so write the same effect again:

```text
lead: C-5/vibrato(8,4) vibrato(8,4)*15
```

If `00` repeats the last parameter, the name does not accept 0. The exception is `arpeggio(0,0)`, which is the same as `J00`.

Each channel remembers its parameters. `E`, `F` and `G` share one memory, so `E00` after `F04` slides down by 4. For the effects `B`, `C`, `M`, `V` and `X`, `00` is a value and not a repeat. For example, `M00` makes the channel silent. `A00` has no result.

## Volume

| Name | Code | Result |
|---|---|---|
| `volume-down(y)` | `D0y` | Decrease the volume by y on each tick, except the first tick. |
| `volume-up(x)` | `Dx0` | Increase the volume by x on each tick, except the first tick. |
| `fine-volume-down(y)` | `DFy` | Decrease the volume by y, one time. |
| `fine-volume-up(x)` | `DxF` | Increase the volume by x, one time. |
| `tremor(x,y)` | `Ixy` | Tremor: on for x ticks, then off for y ticks. |
| `tremolo(x,y)` | `Rxy` | Tremolo: a volume wave with speed x and depth y. |
| `channel-volume(xx)` | `Mxx` | Set the channel volume, from 0 to 64 (`40`). |
| `channel-volume-down(y)`, `channel-volume-up(x)` | `Nxy` | Slide the channel volume. The parameters are the same as for `D`. |
| `song-volume(xx)` | `Vxx` | Set the volume of the song, from 0 to 128 (`80`). |
| `song-volume-down(y)`, `song-volume-up(x)` | `Wxy` | Slide the volume of the song. The parameters are the same as for `D`. |

The note volume is from 0 to 64. At speed 6, `D04` decreases it by 20 in each row, and a note at full volume is silent after four rows.

A new note sets the note volume again, but it does not change the channel volume. Thus `M` is useful to make all notes of a track quieter.

`V` and `W` change all channels. The song volume stays until the next `V` or `W`.

## Pitch

| Name | Code | Result |
|---|---|---|
| `pitch-down(xx)` | `Exx` | Slide down by xx/16 of a semitone on each tick, except the first tick. |
| `pitch-up(xx)` | `Fxx` | Slide up by the same quantity. |
| `fine-pitch-down(y)`, `fine-pitch-up(y)` | `EFy`, `FFy` | Slide by y/16 of a semitone, one time. |
| `extra-fine-pitch-down(y)`, `extra-fine-pitch-up(y)` | `EEy`, `FEy` | Slide by y/64 of a semitone, one time. |
| `glide(xx)` | `Gxx` | Slide to the note in the cell, and stop there. |
| `vibrato(x,y)` | `Hxy` | Vibrato: a pitch wave with speed x and depth y. |
| `fine-vibrato(x,y)` | `Uxy` | Fine vibrato: the same as `H`, with a quarter of the depth. |
| `arpeggio(x,y)` | `Jxy` | Arpeggio: play the note, then x semitones higher, then y semitones higher. |
| `vibrato-volume-down(y)`, `vibrato-volume-up(x)` | `Kxy` | Continue the vibrato, and slide the volume as `Dxy`. |
| `glide-volume-down(y)`, `glide-volume-up(x)` | `Lxy` | Continue the slide of `G`, and slide the volume as `Dxy`. |

### Slides

At speed 6, a slide by `xx` changes the pitch by xx × 5/16 semitones in each row:

| Parameter | Semitones in each row |
|---|---|
| `04` | 1.25 |
| `08` | 2.5 |
| `10` | 5 |
| `20` | 10 |

`G` is usually the best slide, because it stops at the correct note. A cell with `G` does not start a new note. This slide of 7 semitones needs two rows:

```text
lead: C-5 . . . | G-5/G10 G00 . .
```

If you do not write the `G00`, the slide stops after 5 semitones and the note is out of tune.

### Vibrato

- Depth: y/16 of a semitone up and down. `H84` changes the pitch by a quarter of a semitone in each direction.
- Speed: one cycle has 64/x ticks. `H84` makes a cycle in 8 ticks, and `H44` makes a cycle in 16 ticks.

A vibrato that starts late sounds more natural on a long note:

```text
lead: E-5 . . . | H64 H00*11
```

### Arpeggio

The arpeggio changes the note on each tick, so one channel can play a chord with three notes. For most chords, it is easier to write the name of the chord in a track with [`chords=arpeggio`](../README.md#chords). Then modc writes the effect on each row.

Use the effect for other intervals, such as inversions:

| Chord | Effect |
|---|---|
| Major | `J47` |
| Minor | `J37` |
| Suspended fourth | `J57` |
| Diminished | `J36` |
| Major, first inversion | `J38` |
| Octave and fifth | `J7C` |

```text
lead: A-4/J37 J00*7 | F-4/J47 J00*7
```

If the speed is a multiple of 3, for example 3, 6 or 9, each note of the chord has the same length. At other speeds, some notes are longer.

## Hits and samples

| Name | Code | Result |
|---|---|---|
| `retrigger(y)` | `Qxy` | Retrigger: start the sample again every y ticks. `x` changes the volume each time. |
| `offset(xx)` | `Oxx` | Start the sample at frame xx × 256. |
| `high-offset(y)` | `SAy` | Add y × 65536 frames to the next `O` effects on the channel. |
| `cut(y)` | `SCy` | Cut the note after y ticks. |
| `delay(y)` | `SDy` | Start the note y ticks late. |

### Retrigger

The name `retrigger(y)` does not change the volume. To change the volume at each new start, use the code. The first digit of `Q` sets the change:

| `x` | Change | `x` | Change |
|---|---|---|---|
| `0` | None | `8` | None |
| `1` | -1 | `9` | +1 |
| `2` | -2 | `A` | +2 |
| `3` | -4 | `B` | +4 |
| `4` | -8 | `C` | +8 |
| `5` | -16 | `D` | +16 |
| `6` | × 2/3 | `E` | × 3/2 |
| `7` | × 1/2 | `F` | × 2 |

A snare roll that becomes louder:

```text
snare: x:12/QA3 Q00 Q00 Q00 | x:40/QA2 Q00 x/Q01 Q00
```

Impulse Tracker does not start a sample again after the sample ends. If `Q` has no result on a short sample, add silence to the end of the WAV file.

### Sample offset

`O` works only in a cell with a note. It is useful to remove the attack of a sound, or to play the parts of a drum loop. For a loop at 44100 Hz, calculate the offset as seconds × 44100 / 256, and convert it to hexadecimal.

### Late and short notes

`SD` moves a note off the grid. `SC` makes a note shorter than a row:

```text
hat: x x/SD1 x x/SD2 | x/SC2 x/SC2 x x/SC1
```

The minimum is one tick: `SC0` is the same as `SC1`, and `SD0` is the same as `SD1`. If y is equal to the speed or higher, `SC` does not cut the note, and `SD` does not play it on that row.

## Pan

| Name | Code | Result |
|---|---|---|
| `pan(xx)` | `Xxx` | Set the pan, from 0 (left) to 255 (`FF`, right). The `pan` option has a different range. |
| None | `S8y` | Set the pan, from `0` (left) to `F` (right). |
| `pan-right(y)` | `P0y` | Slide the pan to the right. |
| `pan-left(x)` | `Px0` | Slide the pan to the left. |
| `panbrello(x,y)` | `Yxy` | Panbrello: a pan wave with speed x and depth y. |

If a sample has the `pan` option, each new note sets the pan of the sample again. In this case, write the effect in the cell of the note.

## Time and order

These effects change the full song, so you can write them in any track.

| Name | Code | Result |
|---|---|---|
| `speed(xx)` | `Axx` | Set the speed: the number of ticks in each row. |
| `tempo(xx)` | `Txx` | Set the tempo, from 32 (`20`) to 255 (`FF`). |
| `tempo-down(y)`, `tempo-up(y)` | `T0y`, `T1y` | Decrease or increase the tempo by y on each tick, except the first tick. |
| `jump(xx)` | `Bxx` | Go to entry xx of the order. The first entry is `00`. |
| `next-pattern(xx)` | `Cxx` | Go to row xx of the next pattern. The first row is `00`. |
| `loop-start`, `loop(y)` | `SB0`, `SBy` | `SB0` marks the start of a loop. `SBy` plays the loop y more times. |
| `hold-rows(y)` | `SEy` | Make the row longer by y rows. |
| `hold-ticks(y)` | `S6y` | Make the row longer by y ticks. |

A change of the speed or the tempo stays after the end of the pattern.

### Swing

Different speeds on alternate rows make a swing. Use a separate track, because each cell can have only one effect:

```text
hat: [A07 A05]*16
hat: [xxxx]*8
```

The time between the hits is 7 ticks, then 5 ticks. If there are hits only on each second row, the swing has no result, because two rows always have 12 ticks. For the same reason, the length of the song does not change. `A08 A04` is a stronger swing. Write the swing in each pattern of the song. If you do not, the next pattern plays with the last speed.

### An end that loops

To play an introduction one time and then repeat the song, put `B01` on the last row of the last pattern. The player then goes to the second entry of the order.

## Effects for songs with instruments

These effects work only if the song declares an [instrument](../README.md#instruments). They then work on all tracks. For the use of the filter, refer to [Instruments](instruments.md#the-filter). A plain sample has no envelopes and no fade-out.

| Name | Code | Result |
|---|---|---|
| `cutoff(xx)` | `Z00` to `Z7F` | Set the cutoff of the filter, from 0 to 127 (`7F`). 127 is open. |
| `resonance(y)` | `Z80` to `Z8F` | Set the resonance of the filter, from 0 to 15. |
| `previous-cut` | `S70` | Cut the previous notes that continue to play. |
| `previous-release`, `previous-fade` | `S71`, `S72` | Release or fade these notes. |
| `new-note-cut`, `new-note-continue`, `new-note-release`, `new-note-fade` | `S73` to `S76` | Change `new-note` for the current note: cut, continue, release or fade. |
| `volume-envelope-off`, `volume-envelope-on` | `S77`, `S78` | Stop or start the volume envelope. |
| `pan-envelope-off`, `pan-envelope-on` | `S79`, `S7A` | Stop or start the pan envelope. |
| `tone-envelope-off`, `tone-envelope-on` | `S7B`, `S7C` | Stop or start the pitch or filter envelope. |

## The source of the numbers

The sizes in this guide are the results of measurements with libopenmpt. Other players can be different in the details. For the full list of effects, refer to the [OpenMPT effect reference](https://wiki.openmpt.org/Manual:_Effect_Reference).
