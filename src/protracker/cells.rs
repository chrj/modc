//! The translation of the cells of a track, with their Impulse Tracker effects, to MOD.

use super::FORMAT;
use crate::channel::{recall, recall_digits, recall_vibrato, Channel, State};
use crate::effect::Effect;
use crate::song::{self, Event, Level, Note, Sample, Song, Source};

/// The notes of ProTracker. A period is the time between two frames, so a high note has a small
/// period.
const PERIODS: [u16; 36] = [
    856, 808, 762, 720, 678, 640, 604, 570, 538, 508, 480, 453, //
    428, 404, 381, 360, 339, 320, 302, 285, 269, 254, 240, 226, //
    214, 202, 190, 180, 170, 160, 151, 143, 135, 127, 120, 113,
];
/// The periods where a slide stops.
const PITCH_LIMITS: std::ops::RangeInclusive<f64> = 113.0..=856.0;
/// The number of the note with the first period, for a sample without a transposition.
const FIRST_NOTE: i32 = 48;

const ARPEGGIO: u8 = 0x0;
const PITCH_UP: u8 = 0x1;
const PITCH_DOWN: u8 = 0x2;
const GLIDE: u8 = 0x3;
const VIBRATO: u8 = 0x4;
const GLIDE_AND_VOLUME: u8 = 0x5;
const VIBRATO_AND_VOLUME: u8 = 0x6;
const TREMOLO: u8 = 0x7;
const OFFSET: u8 = 0x9;
const VOLUME_SLIDE: u8 = 0xA;
const JUMP: u8 = 0xB;
const VOLUME: u8 = 0xC;
pub const NEXT_PATTERN: u8 = 0xD;
const EXTENDED: u8 = 0xE;
pub const SPEED_OR_TEMPO: u8 = 0xF;

/// The effects that change only a note that plays.
const NOTE_EFFECTS: &str = "DEFGHJKLRU";

/// A cell of a MOD pattern. The value 0 is an empty field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub period: u16,
    pub sample: u8,
    pub effect: u8,
    pub parameter: u8,
}

impl Cell {
    pub fn has_effect(self) -> bool {
        (self.effect, self.parameter) != (0, 0)
    }

    /// Tells if the song goes to a different pattern after the row.
    pub fn leaves_pattern(self) -> bool {
        matches!(self.effect, JUMP | NEXT_PATTERN)
    }

    /// Tells if the song goes to a row that is not the first row of a pattern.
    pub fn goes_to_row(self) -> bool {
        self.effect == NEXT_PATTERN && self.parameter > 0
    }

    /// Tells if the effect repeats the row.
    pub fn repeats_row(self) -> bool {
        self.effect == EXTENDED && matches!(self.parameter, 0xE1..=0xEF)
    }

    /// Tells if the effect ends a loop.
    pub fn is_loop(self) -> bool {
        self.effect == EXTENDED && matches!(self.parameter, 0x61..=0x6F)
    }

    pub fn bytes(self) -> [u8; 4] {
        let [high, low] = self.period.to_be_bytes();
        [
            self.sample & 0xF0 | high,
            low,
            self.sample << 4 | self.effect,
            self.parameter,
        ]
    }
}

/// The transposition of a sample that makes its root note play at the recorded speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    pub semitones: i32,
    /// A part of a semitone, in steps of 1/8.
    pub fine: i8,
}

/// A sample of the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sound {
    pub tuning: Tuning,
    pub frames: usize,
}

/// Gives the difference in the sound of an effect that MOD contains.
pub fn difference(effect: Effect) -> Option<&'static str> {
    match effect.letter() {
        'E'..='G' => Some("a slide does not have the same speed as in IT, because the steps of the pitch have a different size"),
        'H' | 'U' | 'K' => Some("the vibrato is slower than in IT, because it does not move on the first tick of a row, and its depth is not fully the same"),
        'R' => Some("the tremolo is slower than in IT, because it does not move on the first tick of a row"),
        _ => None,
    }
}

/// Translates the cells of one track of a pattern, in the order of the rows.
pub struct Track<'a> {
    channel: Channel<'a>,
    /// The samples of the song.
    sounds: &'a [Sound],
    /// An effect with a different sound in MOD is an error.
    is_strict: bool,
}

type Translation = Option<(u8, u8)>;

impl<'a> Track<'a> {
    pub fn new(song: &'a Song, source: Source, sounds: &'a [Sound], is_strict: bool) -> Track<'a> {
        Track {
            channel: Channel::new(FORMAT, song, source),
            sounds,
            is_strict,
        }
    }

    /// Translates the next cell, and changes the state to the state after the cell. The error
    /// gives the cause and the correction.
    pub fn next(&mut self, state: &mut State, cell: &song::Cell) -> Result<Cell, String> {
        self.channel.state = *state;
        let result = self.translate(cell);
        self.channel.play(cell);
        *state = self.channel.state;
        result
    }

    fn translate(&mut self, cell: &song::Cell) -> Result<Cell, String> {
        if matches!(cell.event, Some(Event::Play(_))) {
            self.channel.state.before.bend = Some(0);
        }
        // The memory changes also if the cell has an error.
        let effect = cell
            .effect
            .map_or(Ok(None), |effect| self.effect(cell, effect));
        let mut out = Cell::default();
        let mut volume = cell.volume;
        match cell.event {
            Some(Event::Play(note)) => {
                let (index, sample) = self.sample(note)?;
                out.period = period(note, sample, self.sounds[index].tuning)?;
                // The number of the sample also sets its volume.
                out.sample = index as u8 + 1;
                volume = volume.filter(|&volume| volume != sample.volume);
                if self.channel.is_glide(cell)? {
                    self.channel.check_glide(sample)?;
                }
            }
            Some(Event::Cut) => volume = Some(Level::MIN),
            Some(Event::Release) => {
                return Err("MOD has no release. Write `^^`, or write an IT module".to_string())
            }
            None if volume.is_some() && self.channel.is_silent()? => volume = None,
            None => {}
        }
        let effect = effect?;
        // An effect without a result is also an error, because the warning includes it.
        if let (Some(source), true) = (cell.effect, self.is_strict) {
            if let Some(difference) = difference(source) {
                return Err(format!(
                    "in MOD, {difference}. Remove the effect, or compile without `--strict`"
                ));
            }
        }
        let is_late_cut = cell.event == Some(Event::Cut) && is_delay(cell.effect);
        let volume = volume.filter(|_| !is_late_cut);
        (out.effect, out.parameter) = match (volume, effect) {
            (Some(_), Some(_)) => return Err(two_effects(cell)),
            (Some(volume), None) => (VOLUME, volume.value()),
            (None, effect) => effect.unwrap_or_default(),
        };
        Ok(out)
    }

    fn sample(&self, note: Note) -> Result<(usize, &'a Sample), String> {
        self.channel
            .sample(note)
            .ok_or_else(|| format!("no sample plays the note `{note}`"))
    }

    fn effect(&mut self, cell: &song::Cell, effect: Effect) -> Result<Translation, String> {
        let is_note = matches!(cell.event, Some(Event::Play(_)));
        let is_cut = cell.event == Some(Event::Cut);
        let value = effect.parameter();
        let (high, low) = (value >> 4, value & 0xF);
        let is_note_effect = NOTE_EFFECTS.contains(effect.letter());
        let is_idle = is_note_effect && (is_cut || (!is_note && self.channel.is_silent()?));
        let memory = &mut self.channel.state.memory;
        let translation = match effect.letter() {
            'A' => match value {
                0 => return Ok(None),
                1..=31 => (SPEED_OR_TEMPO, value),
                _ => {
                    return Err(format!(
                        "the limit of the speed in MOD is 31, but the effect sets {value}"
                    ))
                }
            },
            'B' if value <= 127 => (JUMP, value),
            'B' => {
                return Err(format!(
                    "the order of a MOD module has the entries 0 to 127, but not {value}"
                ))
            }
            // The digits of the parameter are decimal.
            'C' if value <= 63 => (NEXT_PATTERN, ((value / 10) << 4) | (value % 10)),
            'C' => {
                return Err(format!(
                    "an effect in MOD can go to the rows 0 to 63, but not to {value}"
                ))
            }
            'D' | 'K' | 'L' => {
                let value = recall(&mut memory.volume, effect)?;
                if is_idle {
                    return Ok(None);
                }
                return self.volume_slide(cell, effect, value).map(Some);
            }
            'E' | 'F' => {
                let value = recall(&mut memory.pitch, effect)?;
                memory.is_glide = false;
                if is_idle || matches!(value, 0xE0 | 0xF0) {
                    return Ok(None);
                }
                let direction = if effect.letter() == 'E' { -1 } else { 1 };
                // The steps of a slide are 1/16 semitone, but the steps of `EEx` are 1/64 semitone.
                let (is_fine, change) = match value {
                    0xE1..=0xEF => (true, i32::from(low_digit(value))),
                    0xF1..=0xFF => (true, i32::from(low_digit(value)) * 4),
                    _ => (false, i32::from(value) * 4),
                };
                let amount = self.slide_step(cell, change * direction, is_fine)?;
                let amount = step(effect, amount, if is_fine { 15 } else { 255 })?;
                match (effect.letter(), is_fine) {
                    ('E', false) => (PITCH_DOWN, amount),
                    ('E', true) => (EXTENDED, 0x20 | amount),
                    (_, false) => (PITCH_UP, amount),
                    (_, true) => (EXTENDED, 0x10 | amount),
                }
            }
            'G' => {
                let value = recall(&mut memory.pitch, effect)?;
                memory.is_glide = false;
                if is_cut {
                    return Ok(None);
                }
                let is_active = if is_note {
                    !self.channel.is_silent()?
                } else {
                    self.channel.has_target()?
                };
                if !is_active {
                    return Ok(None);
                }
                self.channel.check_target(is_note)?;
                let amount = self.glide_step(cell, value)?;
                self.channel.state.memory.is_glide = true;
                // The slide usually ends at the note.
                self.channel.state.before.bend = Some(0);
                (GLIDE, step(effect, amount, 255)?)
            }
            'H' | 'U' => {
                let (speed, depth) = recall_vibrato(&mut memory.vibrato, effect)?;
                memory.vibrato_depth = None;
                if is_idle {
                    return Ok(None);
                }
                let depth = step(effect, self.vibrato_depth(cell, depth)?, 15)?;
                self.channel.state.memory.vibrato_depth = Some(depth);
                (VIBRATO, speed << 4 | depth)
            }
            'J' => {
                let value = recall(&mut memory.arpeggio, effect)?;
                if is_idle {
                    return Ok(None);
                }
                self.check_arpeggio(cell, value)?;
                (ARPEGGIO, value)
            }
            'O' => {
                let value = recall(&mut memory.offset, effect)?;
                let Some(Event::Play(note)) = cell.event else {
                    return Ok(None);
                };
                let (index, sample) = self.sample(note)?;
                if usize::from(value) * 256 >= self.sounds[index].frames {
                    return Err(format!(
                        "the sample `{}` ends before the offset. Use a smaller offset",
                        sample.name
                    ));
                }
                (OFFSET, value)
            }
            'Q' => {
                let value = recall(&mut memory.retrigger, effect)?;
                self.channel.check_retrigger(is_note, value)?;
                (EXTENDED, 0x90 | low_digit(value))
            }
            'R' => {
                let (speed, depth) = recall_digits(&mut memory.tremolo, effect)?;
                if is_idle {
                    return Ok(None);
                }
                if !depth.is_multiple_of(2) {
                    return Err(format!("for the effect `R`, MOD has only even values of the depth, but this value is {depth}. Use {} or {}", depth - 1, depth + 1));
                }
                (TREMOLO, (speed << 4) | (depth / 2))
            }
            'T' if value >= 32 => (SPEED_OR_TEMPO, value),
            'X' | 'P' => return Err(no_pan()),
            'S' => match high {
                0x8 => return Err(no_pan()),
                0xB => (EXTENDED, 0x60 | self.channel.loop_digit(low)?),
                0xC if is_cut => return Ok(None),
                0xC => (EXTENDED, 0xC0 | low.max(1)),
                0xD if is_note && self.channel.state.before.has_new_volume => return Err("in MOD, a delayed note sets the volume of the previous note on the first tick, so a note that was cut or changed is audible again. Remove the delay, or do not change the volume of the previous note".to_string()),
                0xD if is_note => {
                    let min_ticks = self.channel.min_ticks();
                    let volume = match cell.event {
                        Some(Event::Play(note)) => self.sample(note)?.1.volume,
                        _ => Level::MIN,
                    };
                    if self.channel.has_other_volume(volume) {
                        return Err("in MOD, a delayed note sets the volume of the previous note on the first tick, but the samples of the two notes have different volumes. Remove the delay, or use the same `volume` for the two samples".to_string());
                    }
                    if low.max(1) >= min_ticks {
                        return Err(format!("in MOD, a note plays also if its row ends before the delay. The shortest row of the song has {min_ticks} ticks. Use a smaller delay"));
                    }
                    (EXTENDED, 0xD0 | low.max(1))
                }
                0xD if is_cut => (EXTENDED, 0xC0 | low.max(1)),
                0xD => return Err(
                    "in MOD, a delay without a note starts the last note again. Remove the delay"
                        .to_string(),
                ),
                0xE if low == 0 => return Ok(None),
                0xE => (EXTENDED, 0xE0 | low),
                _ => return Err(no_equivalent(effect)),
            },
            _ => return Err(no_equivalent(effect)),
        };
        Ok(Some(translation))
    }

    /// Translates `D`, `K` and `L` for a note that plays. `value` is the parameter from the memory.
    fn volume_slide(
        &self,
        cell: &song::Cell,
        effect: Effect,
        value: u8,
    ) -> Result<(u8, u8), String> {
        let is_note = matches!(cell.event, Some(Event::Play(_)));
        let command = match effect.letter() {
            'K' => {
                self.check_vibrato(cell)?;
                VIBRATO_AND_VOLUME
            }
            // Without a slide to a note, `L` changes only the volume.
            'L' if is_note && self.channel.is_silent()? => VOLUME_SLIDE,
            'L' if is_note => return Err("in MOD, `L` cannot start a slide to a note, because the speed of the slide depends on the notes. Write `G` in this cell".to_string()),
            'L' if !self.channel.has_target()? => VOLUME_SLIDE,
            'L' if !self.channel.state.memory.is_glide => {
                return Err("`L` continues a slide to a note, but this pattern has no `G` that starts the slide. Write `G` in a cell before this cell, after the start of the note".to_string())
            }
            'L' => GLIDE_AND_VOLUME,
            _ => VOLUME_SLIDE,
        };
        match (value >> 4, value & 0xF) {
            (0, 15) | (15, 0) if effect.letter() == 'D' => Err(format!(
                "in MOD, the volume slide `D{value:02X}` does not change the volume on the first tick. Use an amount from 1 to 14"
            )),
            (0, 1..=14) | (1..=14, 0) => Ok((command, value)),
            (up @ 1..=15, 0xF) if effect.letter() == 'D' => Ok((EXTENDED, 0xA0 | up)),
            (0xF, down @ 1..=14) if effect.letter() == 'D' => Ok((EXTENDED, 0xB0 | down)),
            _ => Err(no_equivalent(effect)),
        }
    }

    /// The note that an effect changes.
    fn note(&self, cell: &song::Cell) -> Result<Note, String> {
        match cell.event {
            Some(Event::Play(note)) => Some(note),
            _ => self.channel.state.before.note,
        }
        .ok_or_else(different_notes)
    }

    /// The period of a note, without the limits and the rounding of [`PERIODS`].
    fn exact_period(&self, note: Note) -> f64 {
        let semitones = self
            .channel
            .sample(note)
            .map_or(0, |(index, _)| self.sounds[index].tuning.semitones);
        let position = i32::from(note.number()) + semitones - FIRST_NOTE;
        f64::from(PERIODS[0]) * (f64::from(-position) / 12.0).exp2()
    }

    /// The change of the period in each tick for `E` and `F`. `change` is the change of the pitch in
    /// each tick, in steps of 1/64 semitone.
    ///
    /// If the pitch before the row is known, the pitch after the row is the same as in IT. If not,
    /// the result is correct only near the pitch of the note.
    fn slide_step(&mut self, cell: &song::Cell, change: i32, is_fine: bool) -> Result<f64, String> {
        let period = self.exact_period(self.note(cell)?);
        let bend = match cell.event {
            Some(Event::Play(_)) => Some(0),
            _ => self.channel.state.before.bend,
        };
        // A slide has no change on the first tick.
        let ticks = if is_fine {
            Some(1)
        } else {
            self.channel.ticks().map(|ticks| i32::from(ticks) - 1)
        };
        let known = bend.zip(ticks).filter(|&(_, ticks)| ticks > 0);
        self.channel.state.before.bend = known.map(|(bend, ticks)| bend + change * ticks);
        let bent = |bend: i32| period * (f64::from(-bend) / (12.0 * 64.0)).exp2();
        let Some((bend, ticks)) = known else {
            return Ok((bent(0) - bent(change)).abs());
        };
        let end = bent(bend + change * ticks);
        if !PITCH_LIMITS.contains(&end.round()) {
            return Err("the slide leaves the range of MOD, which has 3 octaves. Use a shorter slide, or a different note".to_string());
        }
        Ok((bent(bend) - end).abs() / f64::from(ticks))
    }

    /// The change of the period in each tick. A slide has the same number of ticks as in IT.
    fn glide_step(&self, cell: &song::Cell, value: u8) -> Result<f64, String> {
        let before = &self.channel.state.before;
        let from = match cell.event {
            Some(Event::Play(_)) => before.note,
            _ => before.previous,
        }
        .ok_or_else(different_notes)?;
        let to = self.note(cell)?;
        let semitones = f64::from(from.number().abs_diff(to.number()));
        let slope = if from == to {
            self.exact_period(to) * std::f64::consts::LN_2 / 12.0
        } else {
            (self.exact_period(from) - self.exact_period(to)).abs() / semitones
        };
        Ok(slope * f64::from(value) / 16.0)
    }

    /// The depth in MOD. `depth` has the steps of `U`, which are 1/64 semitone.
    fn vibrato_depth(&self, cell: &song::Cell, depth: u8) -> Result<f64, String> {
        // The largest change of the period is the depth in MOD, multiplied by 255 / 128.
        let change = self.exact_period(self.note(cell)?) * std::f64::consts::LN_2 / 12.0 / 64.0;
        Ok(change * f64::from(depth) * 128.0 / 255.0)
    }

    /// `K` uses the depth of the last `H`, but the correct depth depends on the note.
    fn check_vibrato(&self, cell: &song::Cell) -> Result<(), String> {
        let memory = &self.channel.state.memory;
        let is_correct = match (memory.vibrato, memory.vibrato_depth) {
            ((Some(_), Some(depth)), Some(last)) => {
                self.vibrato_depth(cell, depth)?.round() == f64::from(last)
            }
            _ => false,
        };
        is_correct.then_some(()).ok_or_else(|| "in MOD, `K` continues the vibrato of an `H` for the same note. Write `H` in a cell before this cell, after the start of the note".to_string())
    }

    fn check_arpeggio(&self, cell: &song::Cell, value: u8) -> Result<(), String> {
        let is_note = matches!(cell.event, Some(Event::Play(_)));
        self.channel.check_arpeggio(is_note)?;
        let note = self.note(cell)?;
        let (index, sample) = self.sample(note)?;
        let highest = i32::from((value >> 4).max(value & 0xF));
        let position = position(note, self.sounds[index].tuning) + highest;
        if position < PERIODS.len() as i32 {
            return Ok(());
        }
        Err(format!(
            "the arpeggio has a note that is too high for MOD. {}",
            range(sample, self.sounds[index].tuning)
        ))
    }
}

fn low_digit(value: u8) -> u8 {
    value & 0xF
}

fn is_delay(effect: Option<Effect>) -> bool {
    effect.is_some_and(|effect| effect.letter() == 'S' && effect.parameter() >> 4 == 0xD)
}

/// Rounds a change of the period to a parameter.
fn step(effect: Effect, amount: f64, max: u8) -> Result<u8, String> {
    let (letter, value) = (effect.letter(), effect.parameter());
    let amount = amount.round();
    if amount < 1.0 {
        return Err(format!("the change of the pitch by `{letter}{value:02X}` is too small for MOD at this note. Use a larger value"));
    }
    if amount > f64::from(max) {
        return Err(format!("the change of the pitch by `{letter}{value:02X}` is too large for MOD at this note. Use a smaller value"));
    }
    Ok(amount as u8)
}

fn different_notes() -> String {
    "in MOD, the size of this effect depends on the note, but this cell can come after different notes. Write a note in this cell, or remove the effect".to_string()
}

fn no_pan() -> String {
    "a MOD module has no pan. Remove the effect, or write an XM or IT module".to_string()
}

fn no_equivalent(effect: Effect) -> String {
    format!(
        "MOD has no equivalent for the effect `{}{:02X}`. Remove it, or write an IT module",
        effect.letter(),
        effect.parameter()
    )
}

fn two_effects(cell: &song::Cell) -> String {
    let part = match cell.event {
        Some(Event::Cut) => "the cut",
        _ => "the volume",
    };
    format!("a cell in MOD can have only one effect, and {part} is also an effect. Move the effect or {part} to a different cell")
}

/// The index of a note in [`PERIODS`].
fn position(note: Note, tuning: Tuning) -> i32 {
    i32::from(note.number()) + tuning.semitones - FIRST_NOTE
}

fn period(note: Note, sample: &Sample, tuning: Tuning) -> Result<u16, String> {
    let position = position(note, tuning);
    let period = usize::try_from(position)
        .ok()
        .and_then(|position| PERIODS.get(position));
    period.copied().ok_or_else(|| {
        format!(
            "the note `{note}` is too {} for MOD. {}",
            if position < 0 { "low" } else { "high" },
            range(sample, tuning)
        )
    })
}

/// Describes the notes that a sample can play.
fn range(sample: &Sample, tuning: Tuning) -> String {
    let limits = [0, PERIODS.len() as i32 - 1].map(|position| {
        let number =
            (position + FIRST_NOTE - tuning.semitones).clamp(0, i32::from(Note::MAX.number()));
        Note::MIN.transpose(number).unwrap_or(Note::MIN)
    });
    format!(
        "At its sample rate, the sample `{}` can play the notes `{}` to `{}`. For higher notes, convert the file to a lower sample rate. For lower notes, convert it to a higher sample rate",
        sample.name, limits[0], limits[1]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// Translates a track of 64 rows. The sounds are the samples `s` and `d`, and the instrument
    /// `i`, which plays `d` below `C-5` and `s` from `C-5`.
    fn translate(track: &str, is_strict: bool) -> Result<Vec<Cell>, String> {
        let source = format!(
            "song \"T\"\nsample s \"s\" loop=all volume=40\nsample d \"d\"\ninstrument i d:..B-4 s:C-5..\npattern t rows=64 {{\n{track}\n}}\norder t"
        );
        let (song, _) = parse::parse(&source).map_err(|errors| errors.first.to_string())?;
        let sound = |semitones| Sound {
            tuning: Tuning { semitones, fine: 0 },
            frames: 1000,
        };
        let sounds = [sound(0), sound(12)];
        let mut state = State::START;
        let track = &song.patterns[0].tracks[0];
        let mut translation = Track::new(&song, track.source, &sounds, is_strict);
        track
            .cells
            .iter()
            .map(|cell| translation.next(&mut state, cell))
            .collect()
    }

    #[test]
    fn translates_cells() {
        // The period, the sample, the effect and the parameter of the first cells.
        type Fields = (u16, u8, u8, u8);
        let cases: [(&str, &[Fields]); 32] = [
            ("s: C-5 .*63", &[(428, 1, 0, 0), (0, 0, 0, 0)]),
            ("s: C-4 B-6 .*62", &[(856, 1, 0, 0), (113, 1, 0, 0)]),
            // The sample has a transposition of one octave.
            ("d: C-4 .*63", &[(428, 2, 0, 0)]),
            ("i: B-4 C-5 .*62", &[(226, 2, 0, 0), (428, 1, 0, 0)]),
            // The number of the sample sets the volume 40.
            (
                "s: x:40 x:9 :8 .*61",
                &[(428, 1, 0, 0), (428, 1, 12, 9), (0, 0, 12, 8)],
            ),
            ("s: x:40/D04 .*63", &[(428, 1, 10, 4)]),
            (
                "s: x ^^ :8 D04 .*60",
                &[(428, 1, 0, 0), (0, 0, 12, 0), (0, 0, 0, 0), (0, 0, 0, 0)],
            ),
            // Volume
            (
                "s: x/D04 D00 D40 .*61",
                &[(428, 1, 10, 4), (0, 0, 10, 4), (0, 0, 10, 0x40)],
            ),
            ("s: x/DF4 D4F .*62", &[(428, 1, 14, 0xB4), (0, 0, 14, 0xA4)]),
            ("s: x/R84 .*63", &[(428, 1, 7, 0x82)]),
            // Pitch. At the speed 6, a slide has 5 steps in each row.
            ("s: x/E10 E00 .*62", &[(428, 1, 2, 29), (0, 0, 2, 38)]),
            ("s: x/F08 .*63", &[(428, 1, 1, 12)]),
            ("s: x/EF4 FF4 .*62", &[(428, 1, 14, 0x26), (0, 0, 14, 0x16)]),
            ("s: x/EE4 .*63", &[(428, 1, 14, 0x22)]),
            (
                "s: x C-6/G10 G00 .*61",
                &[(428, 1, 0, 0), (214, 1, 3, 18), (0, 0, 3, 18)],
            ),
            ("s: C-6 x/G10 .*62", &[(214, 1, 0, 0), (428, 1, 3, 18)]),
            (
                "s: x C-6/G10 L04 .*61",
                &[(428, 1, 0, 0), (214, 1, 3, 18), (0, 0, 5, 4)],
            ),
            // Without a note that plays, the slide starts a note.
            (
                "s: x ^^ C-6/G10 .*61",
                &[(428, 1, 0, 0), (0, 0, 12, 0), (214, 1, 0, 0)],
            ),
            // The depth depends on the note.
            (
                "s: x/H84 C-6/H84 .*62",
                &[(428, 1, 4, 0x83), (214, 1, 4, 0x82)],
            ),
            ("s: x/H84 K02 .*62", &[(428, 1, 4, 0x83), (0, 0, 6, 2)]),
            ("s: x/J47 J00 .*62", &[(428, 1, 0, 0x47), (0, 0, 0, 0x47)]),
            // Hits
            (
                "s: x/SC0 x/SC3 .*62",
                &[(428, 1, 14, 0xC1), (428, 1, 14, 0xC3)],
            ),
            (
                "s: x/SD3 ^^/SD3 .*62",
                &[(428, 1, 14, 0xD3), (0, 0, 14, 0xC3)],
            ),
            ("s: x/Q03 .*63", &[(428, 1, 14, 0x93)]),
            ("s: x/O02 x/O00 .*62", &[(428, 1, 9, 2), (428, 1, 9, 2)]),
            // Time and order
            ("s: A05 A00 .*62", &[(0, 0, 15, 5), (0, 0, 0, 0)]),
            ("s: T80 .*63", &[(0, 0, 15, 128)]),
            ("s: B02 .*63", &[(0, 0, 11, 2)]),
            ("s: C10 .*63", &[(0, 0, 13, 0x16)]),
            (
                "s: . SB0 SB3 .*61",
                &[(0, 0, 0, 0), (0, 0, 14, 0x60), (0, 0, 14, 0x63)],
            ),
            ("s: SE2 SE0 .*62", &[(0, 0, 14, 0xE2), (0, 0, 0, 0)]),
            // A slide in a silent channel has no result.
            ("s: E04 H84 .*62", &[(0, 0, 0, 0), (0, 0, 0, 0)]),
        ];
        for (track, expected) in cases {
            let cells = translate(track, false).unwrap_or_else(|error| panic!("{track}: {error}"));
            let cells: Vec<Fields> = cells[..expected.len()]
                .iter()
                .map(|cell| (cell.period, cell.sample, cell.effect, cell.parameter))
                .collect();
            assert_eq!(cells, expected, "{track}");
        }
    }

    #[test]
    fn reports_cells_without_an_equivalent() {
        let cases = [
            ("s: B-3 .*63", "the note `B-3` is too low for MOD. At its sample rate, the sample `s` can play the notes `C-4` to `B-6`"),
            ("s: C-7 .*63", "the note `C-7` is too high for MOD"),
            ("d: C-6 .*63", "the note `C-6` is too high for MOD. At its sample rate, the sample `d` can play the notes `C-3` to `B-5`"),
            ("s: x:9/D04 .*63", "a cell in MOD can have only one effect, and the volume"),
            ("s: x ^^/A05 .*62", "a cell in MOD can have only one effect, and the cut"),
            ("i: C-5 == .*62", "MOD has no release"),
            ("s: x/X20 .*63", "a MOD module has no pan"),
            ("s: x/S84 .*63", "a MOD module has no pan"),
            ("s: x/P02 .*63", "a MOD module has no pan"),
            ("s: x/V40 .*63", "MOD has no equivalent for the effect `V40`"),
            ("s: x/M20 .*63", "MOD has no equivalent for the effect `M20`"),
            ("s: x/S73 .*63", "MOD has no equivalent for the effect `S73`"),
            ("s: x/D0F .*63", "in MOD, the volume slide `D0F` does not change"),
            ("s: x/T10 .*63", "MOD has no equivalent for the effect `T10`"),
            ("s: x/A20 .*63", "the limit of the speed in MOD is 31"),
            ("s: x/B80 .*63", "the order of a MOD module has the entries 0 to 127"),
            ("s: x/C40 .*63", "an effect in MOD can go to the rows 0 to 63"),
            ("s: D00 .*63", "`D00` repeats a parameter"),
            ("s: x/R83 .*63", "for the effect `R`, MOD has only even values"),
            ("s: B-6/EE1 .*63", "the change of the pitch by `EE1` is too small"),
            ("s: C-4/H8F .*63", "the change of the pitch by `H8F` is too large"),
            ("s: C-4/E08 .*63", "the slide leaves the range of MOD"),
            ("s: x E08*20 .*43", "the slide leaves the range of MOD"),
            ("s: B-6/J47 .*63", "the arpeggio has a note that is too high for MOD"),
            ("s: x E04 J47 .*61", "in MOD, an arpeggio after a slide"),
            ("s: x x/G08 E04 G08 .*60", "in MOD, `G` after `E` or `F`"),
            ("s: x E-5/L04 .*62", "in MOD, `L` cannot start a slide"),
            ("s: x K04 .*62", "in MOD, `K` continues the vibrato"),
            // The correct depth of the vibrato for `C-6` is different.
            ("s: x/H84 C-6 K04 .*61", "in MOD, `K` continues the vibrato"),
            ("d: x C-4/G08 .*62", "in MOD, a slide to a note has no sound if the sample is at its end"),
            ("s: x/O04 .*63", "the sample `s` ends before the offset"),
            ("s: x Q02 .*62", "in MOD, a retrigger does not continue"),
            ("s: x :9/SD2 .*62", "in MOD, a delay without a note"),
            ("s: x ^^ x/SD2 .*61", "in MOD, a delayed note sets the volume of the previous note"),
            ("s: x/D02 x/SD2 .*62", "in MOD, a delayed note sets the volume of the previous note"),
            // The two samples have different volumes.
            ("i: C-4 C-5/SD3 .*62", "in MOD, a delayed note sets the volume of the previous note"),
            ("s: x/SD6 .*63", "in MOD, a note plays also if its row ends before the delay"),
            ("s: x/SD3 A03 .*62", "in MOD, a note plays also if its row ends before the delay"),
            ("s: x . SB1 .*61", "in MOD, a loop needs its own `SB0`"),
        ];
        for (track, expected) in cases {
            let error = translate(track, false).expect_err(track);
            assert!(error.starts_with(expected), "{track}: {error}");
        }
    }

    #[test]
    fn reports_different_sounds_only_in_strict_mode() {
        let cases = [
            (
                "s: x/E04 .*63",
                "in MOD, a slide does not have the same speed",
            ),
            (
                "s: x x/G04 .*62",
                "in MOD, a slide does not have the same speed",
            ),
            ("s: x/H84 .*63", "in MOD, the vibrato is slower"),
            ("s: x/R84 .*63", "in MOD, the tremolo is slower"),
            // The warning also includes an effect that has no result.
            (
                "s: E04 .*63",
                "in MOD, a slide does not have the same speed",
            ),
            (
                "s: x ^^ E-5/G08 .*61",
                "in MOD, a slide does not have the same speed",
            ),
            ("s: x ^^/H84 .*62", "in MOD, the vibrato is slower"),
        ];
        for (track, expected) in cases {
            assert!(translate(track, false).is_ok(), "{track}");
            let error = translate(track, true).expect_err(track);
            assert!(error.starts_with(expected), "{track}: {error}");
        }
        for track in ["s: x/J47 .*63", "s: x/D04 ^^/SD2 .*62"] {
            assert_eq!(translate(track, true), translate(track, false), "{track}");
        }
    }

    #[test]
    fn packs_a_cell() {
        let cell = Cell {
            period: 0x358,
            sample: 0x1F,
            effect: 0xE,
            parameter: 0xC3,
        };
        assert_eq!(cell.bytes(), [0x13, 0x58, 0xFE, 0xC3]);
    }
}
