//! The translation of the cells of a track, with their Impulse Tracker effects, to XM.

use std::ops::RangeInclusive;

use crate::check::becomes_silent;
use crate::effect::Effect;
use crate::module::Voice;
use crate::song::{self, Event, Instrument, Level, Loop, Note, Sample, Song, Source};

const NOTE_RELEASE: u8 = 97;
/// `C-1` is the first note of XM.
const NOTE_SHIFT: i32 = 11;
/// The highest and the lowest note with the transposition of the sample.
const PLAYED_NOTES: RangeInclusive<i32> = 1..=119;

/// The volume column contains the volume, or a change of the volume on the first tick.
const VOLUME: u8 = 0x10;
const VOLUME_DOWN: u8 = 0x80;
const VOLUME_UP: u8 = 0x90;

const ARPEGGIO: u8 = 0x00;
const PITCH_UP: u8 = 0x01;
const PITCH_DOWN: u8 = 0x02;
const GLIDE: u8 = 0x03;
const VIBRATO: u8 = 0x04;
const GLIDE_AND_VOLUME: u8 = 0x05;
const VIBRATO_AND_VOLUME: u8 = 0x06;
const TREMOLO: u8 = 0x07;
const PAN: u8 = 0x08;
const OFFSET: u8 = 0x09;
const VOLUME_SLIDE: u8 = 0x0A;
const JUMP: u8 = 0x0B;
const NEXT_PATTERN: u8 = 0x0D;
const EXTENDED: u8 = 0x0E;
const SPEED_OR_TEMPO: u8 = 0x0F;
const SONG_VOLUME: u8 = 0x10;
const SONG_VOLUME_SLIDE: u8 = 0x11;
const RELEASE_LATER: u8 = 0x14;
const PAN_SLIDE: u8 = 0x19;
const EXTRA_FINE_PITCH: u8 = 0x21;

/// A cell of an XM pattern. The value 0 is an empty field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub note: u8,
    pub instrument: u8,
    pub volume: u8,
    pub effect: u8,
    pub parameter: u8,
}

/// The transposition of a sample that makes its root note play at the recorded speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    pub semitones: i32,
    /// A part of a semitone, in steps of 1/128.
    pub fine: i8,
}

/// The conditions that are possible in a channel before a row. More than one condition is
/// possible at the same time, for example because the order can contain a pattern many times.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Before {
    /// No note plays, or `^^` stopped it.
    silent: bool,
    /// A note plays, and it is not the target of a slide.
    plain: bool,
    /// A note plays, and a slide with `G` moves to it.
    target: bool,
    /// `==` released the note.
    released: bool,
    /// An effect changed the pan after the start of the note.
    panned: bool,
    /// A slide changed the pitch after the start of the note.
    slid: bool,
    /// `E` or `F` changed the pitch after a slide with `G` started.
    left_target: bool,
}

impl Before {
    const START: Before = Before {
        silent: true,
        plain: false,
        target: false,
        released: false,
        panned: false,
        slid: false,
        left_target: false,
    };

    fn or(self, other: Before) -> Before {
        Before {
            silent: self.silent || other.silent,
            plain: self.plain || other.plain,
            target: self.target || other.target,
            released: self.released || other.released,
            panned: self.panned || other.panned,
            slid: self.slid || other.slid,
            left_target: self.left_target || other.left_target,
        }
    }

    /// The condition after a cell. `speeds` contains all the speeds of the song.
    fn after(self, cell: &song::Cell, speeds: &RangeInclusive<u8>) -> Before {
        let effect = cell.effect.map(|e| (e.letter(), e.parameter()));
        let is_glide = matches!(effect, Some(('G' | 'L', _)));
        let mut next = match cell.event {
            Some(Event::Play(_)) if is_glide => Before {
                silent: false,
                plain: self.silent,
                target: self.plain || self.target,
                left_target: false,
                ..self
            },
            Some(Event::Play(_)) => Before {
                plain: true,
                silent: false,
                ..Before::START
            },
            Some(Event::Cut) => Before::START,
            Some(Event::Release) => Before {
                released: true,
                ..self
            },
            None => self,
        };
        match effect {
            Some(('S', parameter @ 0xC0..=0xDF)) => {
                // The effect applies only if the row has more ticks than its parameter.
                let tick = (parameter & 0xF).max(1);
                let (early, late) = match parameter {
                    0xC0..=0xCF => (Before::START, next),
                    _ => (next, self),
                };
                next = match (tick < *speeds.start(), tick < *speeds.end()) {
                    (true, _) => early,
                    (false, true) => early.or(late),
                    (false, false) => late,
                };
            }
            Some(('X' | 'P', _) | ('S', 0x80..=0x8F)) => next.panned = true,
            Some(('E' | 'F', _)) => {
                next.slid = true;
                next.left_target = next.target;
            }
            Some(('G' | 'L', _)) if next.target => next.slid = true,
            _ => {}
        }
        next
    }
}

/// The conditions that apply to all tracks of a song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// The lowest and the highest speed of the song.
    pub speeds: RangeInclusive<u8>,
    /// All speeds are multiples of 3. Then an arpeggio is the same in the two formats.
    is_arpeggio_equal: bool,
    /// An effect with a different sound in XM is an error.
    is_strict: bool,
}

impl Rules {
    pub fn new(song: &Song, is_strict: bool) -> Rules {
        let changes = song
            .patterns
            .iter()
            .flat_map(|pattern| &pattern.tracks)
            .flat_map(|track| &track.cells)
            .filter_map(|cell| cell.effect)
            .filter(|effect| effect.letter() == 'A' && effect.parameter() > 0)
            .map(Effect::parameter);
        let start = Rules {
            speeds: song.speed..=song.speed,
            is_arpeggio_equal: song.speed.is_multiple_of(3),
            is_strict,
        };
        changes.fold(start, |rules, speed| Rules {
            speeds: speed.min(*rules.speeds.start())..=speed.max(*rules.speeds.end()),
            is_arpeggio_equal: rules.is_arpeggio_equal && speed.is_multiple_of(3),
            ..rules
        })
    }

    /// Gives the difference in the sound of an effect that XM contains.
    pub fn difference(&self, effect: Effect) -> Option<&'static str> {
        match effect.letter() {
            'H' | 'U' | 'K' => Some("the vibrato is slower than in IT, because it does not move on the first tick of a row"),
            'R' => Some("the tremolo is slower than in IT, because it does not move on the first tick of a row"),
            'J' if !self.is_arpeggio_equal => Some("the notes of an arpeggio have a different order than in IT, because a speed of the song is not a multiple of 3"),
            _ => None,
        }
    }

    fn check(&self, effect: Effect) -> Result<(), String> {
        match self.difference(effect) {
            Some(difference) if self.is_strict => Err(format!(
                "in XM, {difference}. Remove the effect, or compile without `--strict`"
            )),
            _ => Ok(()),
        }
    }
}

/// The last parameters of the effects of a track, from the start of the pattern.
///
/// The two formats keep these parameters in a different way. Thus each effect in the module has
/// its full parameter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Memory {
    /// `E`, `F` and `G` share one memory.
    pitch: Option<u8>,
    /// The last effect that set `pitch` is `G`, and the module contains it.
    is_glide: bool,
    /// `D`, `K` and `L` share one memory.
    volume: Option<u8>,
    song_volume: Option<u8>,
    offset: Option<u8>,
    pan: Option<u8>,
    arpeggio: Option<u8>,
    retrigger: Option<u8>,
    /// The speed and the depth. `H` and `U` share one memory. The depth has the steps of `U`.
    vibrato: (Option<u8>, Option<u8>),
    tremolo: (Option<u8>, Option<u8>),
    /// The pattern has an `SB0`, and no loop used it.
    has_loop_start: bool,
}

impl Memory {
    /// Keeps only the parameters that are the same in the two memories.
    fn or(self, other: Memory) -> Memory {
        let same = |a: Option<u8>, b| a.filter(|_| a == b);
        let same_digits = |a: (Option<u8>, Option<u8>), b: (_, _)| (same(a.0, b.0), same(a.1, b.1));
        Memory {
            pitch: same(self.pitch, other.pitch),
            is_glide: self.is_glide && other.is_glide,
            volume: same(self.volume, other.volume),
            song_volume: same(self.song_volume, other.song_volume),
            offset: same(self.offset, other.offset),
            pan: same(self.pan, other.pan),
            arpeggio: same(self.arpeggio, other.arpeggio),
            retrigger: same(self.retrigger, other.retrigger),
            vibrato: same_digits(self.vibrato, other.vibrato),
            tremolo: same_digits(self.tremolo, other.tremolo),
            has_loop_start: self.has_loop_start && other.has_loop_start,
        }
    }
}

/// The state of a channel before a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    before: Before,
    memory: Memory,
}

impl State {
    /// The state at the start of the song.
    pub const START: State = State {
        before: Before::START,
        memory: Memory {
            pitch: None,
            is_glide: false,
            volume: None,
            song_volume: None,
            offset: None,
            pan: None,
            arpeggio: None,
            retrigger: None,
            vibrato: (None, None),
            tremolo: (None, None),
            has_loop_start: false,
        },
    };

    /// The state if the two states are possible.
    pub fn or(self, other: State) -> State {
        State {
            before: self.before.or(other.before),
            memory: self.memory.or(other.memory),
        }
    }

    /// The state at the start of a different entry in the order.
    pub fn in_new_entry(self) -> State {
        State {
            memory: Memory::default(),
            ..self
        }
    }
}

/// The translation of an effect. The default is no effect.
#[derive(Default)]
struct Translation {
    effect: u8,
    parameter: u8,
    /// The change of the volume on the first tick.
    first_tick: i8,
}

impl From<(u8, u8)> for Translation {
    fn from((effect, parameter): (u8, u8)) -> Translation {
        Translation {
            effect,
            parameter,
            first_tick: 0,
        }
    }
}

/// Translates the cells of one track of a pattern, in the order of the rows.
pub struct Track<'a> {
    song: &'a Song,
    source: Source,
    tunings: &'a [Tuning],
    /// The number of the sound in the module.
    number: u8,
    rules: &'a Rules,
    pub state: State,
}

impl<'a> Track<'a> {
    pub fn new(
        song: &'a Song,
        voice: Voice,
        tunings: &'a [Tuning],
        number: u8,
        rules: &'a Rules,
    ) -> Track<'a> {
        Track {
            song,
            source: voice.source,
            tunings,
            number,
            rules,
            state: State::START,
        }
    }

    /// Translates the next cell. The error gives the cause and the correction.
    pub fn next(&mut self, row: usize, cell: &song::Cell) -> Result<Cell, String> {
        let result = self.translate(row, cell);
        self.state.before = self.state.before.after(cell, &self.rules.speeds);
        result
    }

    fn translate(&mut self, row: usize, cell: &song::Cell) -> Result<Cell, String> {
        // The memory changes also if the cell has an error.
        let effect = cell.effect.map_or(Ok(Translation::default()), |effect| {
            self.effect(row, cell, effect)
        });
        let mut out = Cell::default();
        let mut volume = cell.volume;
        match cell.event {
            Some(Event::Play(note)) => {
                let (index, sample) = self
                    .sample(note)
                    .ok_or_else(|| format!("no sample plays the note `{note}`"))?;
                out.note = note_number(note, sample, self.tunings[index])?;
                if self.is_glide(cell)? {
                    // With the number of the instrument, a player starts the envelopes again.
                    self.check_glide(sample)?;
                    volume = volume.or(Some(sample.volume));
                } else {
                    out.instrument = self.number;
                }
            }
            Some(Event::Cut) => volume = Some(Level::MIN),
            Some(Event::Release) => out.note = NOTE_RELEASE,
            None if volume.is_some() && self.is_silent()? => volume = None,
            None => {}
        }
        let effect = effect?;
        if let Some(effect) = cell.effect {
            self.rules.check(effect)?;
        }
        match cell
            .effect
            .map(|effect| (effect.letter(), effect.parameter()))
        {
            Some(('S', 0xD0..=0xDF)) if cell.event == Some(Event::Cut) => volume = None,
            Some(('S', 0xD0..=0xDF)) if cell.event == Some(Event::Release) => out.note = 0,
            _ => {}
        }
        out.volume = match (volume, effect.first_tick) {
            (Some(volume), change) => VOLUME + volume.value().saturating_add_signed(change).min(64),
            (None, 0) => 0,
            (None, change @ ..0) => VOLUME_DOWN + change.unsigned_abs(),
            (None, change) => VOLUME_UP + change.unsigned_abs(),
        };
        (out.effect, out.parameter) = (effect.effect, effect.parameter);
        Ok(out)
    }

    /// Tells if the channel is silent before the row.
    fn is_silent(&self) -> Result<bool, String> {
        let is_playing = self.state.before.plain || self.state.before.target;
        if self.state.before.silent && is_playing {
            return Err("this cell can come after a note and also after a silence, because the pattern has more than one use, or because of a jump, a loop or a change of the speed. XM needs different cells for the two. Write a note or `^^` before this cell".to_string());
        }
        Ok(!is_playing)
    }

    /// Tells if a slide to a note is active. A new note ends the slide, but XM keeps its target.
    fn has_target(&self) -> Result<bool, String> {
        if self.state.before.target && self.state.before.plain {
            return Err("this cell can come after a slide and also after a new note, because the pattern has more than one use, or because of a jump, a loop or a change of the speed. XM needs different cells for the two. Write a note before this cell".to_string());
        }
        Ok(self.state.before.target)
    }

    /// Tells if the note is the target of a slide. In a silent channel, it is a new note.
    fn is_glide(&self, cell: &song::Cell) -> Result<bool, String> {
        match cell.effect {
            Some(effect) if matches!(effect.letter(), 'G' | 'L') => Ok(!self.is_silent()?),
            _ => Ok(false),
        }
    }

    fn check_glide(&self, sample: &Sample) -> Result<(), String> {
        if self.instrument().is_some_and(|i| i.zones.len() > 1) {
            return Err("in XM, a slide to a note cannot change the sample. Use an instrument with one sample, or remove the slide".to_string());
        }
        if sample.looping == Loop::Off {
            return Err(format!("in XM, a slide to a note has no sound if the sample is at its end. Add the option `loop` to the sample `{}`, or remove the slide", sample.name));
        }
        if self
            .instrument()
            .is_some_and(|i| becomes_silent(i, self.state.before.released))
        {
            return Err("in XM, a slide to a note has no sound if the release or the envelope ended the previous note. Remove the slide, or use a volume envelope with `:sustain` and no `==`".to_string());
        }
        if self.state.before.panned && sample.pan.is_some() {
            return Err("in XM, a slide to a note does not set the pan of the sample again. Remove the pan effect before this cell, or remove the slide".to_string());
        }
        Ok(())
    }

    fn instrument(&self) -> Option<&'a Instrument> {
        match self.source {
            Source::Sample(_) => None,
            Source::Instrument(index) => self.song.instruments.get(index),
        }
    }

    /// The samples of the track.
    fn samples(&self) -> impl Iterator<Item = &'a Sample> + use<'a> {
        let song = self.song;
        let (sample, zones) = match self.source {
            Source::Sample(index) => (Some(index), [].as_slice()),
            Source::Instrument(index) => (None, song.instruments[index].zones.as_slice()),
        };
        sample
            .into_iter()
            .chain(zones.iter().map(|zone| zone.sample))
            .filter_map(|index| song.samples.get(index))
    }

    fn sample(&self, note: Note) -> Option<(usize, &'a Sample)> {
        let index = match self.source {
            Source::Sample(index) => index,
            Source::Instrument(index) => {
                let zones = &self.song.instruments[index].zones;
                zones.iter().find(|zone| zone.contains(note))?.sample
            }
        };
        Some((index, self.song.samples.get(index)?))
    }

    fn effect(
        &mut self,
        row: usize,
        cell: &song::Cell,
        effect: Effect,
    ) -> Result<Translation, String> {
        let (event, has_volume) = (cell.event, cell.volume.is_some());
        let is_note = matches!(event, Some(Event::Play(_)));
        let value = effect.parameter();
        let (high, low) = (value >> 4, value & 0xF);
        let memory = &mut self.state.memory;
        let translation = match effect.letter() {
            'A' => match value {
                0 => return Ok(Translation::default()),
                1..=31 => (SPEED_OR_TEMPO, value),
                _ => return Err(format!("the limit of the speed in XM is 31, but the effect sets {value}")),
            },
            'B' => (JUMP, value),
            // The digits of the parameter are decimal.
            'C' if value <= 63 => (NEXT_PATTERN, ((value / 10) << 4) | (value % 10)),
            'C' => return Err(format!("an effect in XM can go to the rows 0 to 63, but not to {value}")),
            'D' | 'K' | 'L' => {
                let value = recall(&mut memory.volume, effect)?;
                return self.volume_slide(event, effect, value);
            }
            'E' | 'F' => {
                let value = recall(&mut memory.pitch, effect)?;
                memory.is_glide = false;
                let (direction, slide) = match effect.letter() {
                    'E' => (0x20, PITCH_DOWN),
                    _ => (0x10, PITCH_UP),
                };
                match value {
                    0xE0 | 0xF0 => return Ok(Translation::default()),
                    0xE1..=0xEF => (EXTRA_FINE_PITCH, direction | value & 0xF),
                    0xF1..=0xFF => (EXTENDED, direction | value & 0xF),
                    _ => (slide, value),
                }
            }
            'G' => {
                let value = recall(&mut memory.pitch, effect)?;
                memory.is_glide = false;
                let is_active = if is_note { !self.is_silent()? } else { self.has_target()? };
                if !is_active {
                    return Ok(Translation::default());
                }
                if !is_note && self.state.before.left_target {
                    return Err("in XM, `G` after `E` or `F` moves the pitch back to the note, but in IT only if the slide did not end. Write the note again in this cell".to_string());
                }
                self.state.memory.is_glide = true;
                (GLIDE, value)
            }
            'H' | 'U' => match recall_vibrato(&mut memory.vibrato, effect)? {
                (speed, depth) if depth.is_multiple_of(8) => (VIBRATO, (speed << 4) | (depth / 8)),
                (speed, depth) if effect.letter() == 'H' && depth.is_multiple_of(4) => {
                    (VIBRATO, speed << 4 | half(effect, depth / 4, "depth")?)
                }
                (_, depth) => return Err(format!("XM has no fine vibrato with the depth {depth}. Use the depth 8, or the effect `H`")),
            },
            'J' => {
                let value = recall(&mut memory.arpeggio, effect)?;
                if self.state.before.slid && !is_note {
                    return Err("in XM, an arpeggio after a slide changes the pitch to the nearest semitone. Write a note before the arpeggio, or remove the slide".to_string());
                }
                // An XM player plays the second distance first.
                (ARPEGGIO, value.rotate_left(4))
            }
            'O' => {
                let value = recall(&mut memory.offset, effect)?;
                if !is_note {
                    return Ok(Translation::default());
                }
                (OFFSET, value)
            }
            'P' => {
                let value = recall(&mut memory.pan, effect)?;
                self.check_pan()?;
                // The steps in XM are 4 times smaller. The digits have the opposite order.
                match (value >> 4, value & 0xF) {
                    (left @ 1..=3, 0) => (PAN_SLIDE, left * 4),
                    (0, right @ 1..=3) => (PAN_SLIDE, (right * 4) << 4),
                    _ => return Err(format!("the pan slide `P{value:02X}` is too fast for XM, or it is a fine slide. Use an amount from 1 to 3")),
                }
            }
            'X' => {
                self.check_pan()?;
                (PAN, value)
            }
            'Q' => {
                let value = recall(&mut memory.retrigger, effect)?;
                self.retrigger(is_note, value)?
            }
            'R' => {
                let (speed, depth) = recall_digits(&mut memory.tremolo, effect)?;
                (TREMOLO, speed << 4 | half(effect, depth, "depth")?)
            }
            'T' if value >= 32 => (SPEED_OR_TEMPO, value),
            'V' if value <= 128 => (SONG_VOLUME, half(effect, value, "volume")?),
            'W' => {
                let value = recall(&mut memory.song_volume, effect)?;
                match (value >> 4, value & 0xF) {
                    (up, 0) => (SONG_VOLUME_SLIDE, half(effect, up, "amount")? << 4),
                    (0, down) => (SONG_VOLUME_SLIDE, half(effect, down, "amount")?),
                    _ => return Err(no_equivalent(effect)),
                }
            }
            'S' => match high {
                0x8 => {
                    self.check_pan()?;
                    (PAN, low * 17)
                }
                0xB if low == 0 && row > 0 => return Err("in XM, the pattern after a loop also starts at the first row of the loop. Start the loop on the first row of a pattern".to_string()),
                0xB if low == 0 => {
                    memory.has_loop_start = true;
                    (EXTENDED, 0x60)
                }
                0xB if !memory.has_loop_start => return Err("in XM, a loop needs an `SB0` in the same track, on the first row of the pattern, and a track can have only one loop. Write `SB0` on the first row, or write this loop in a different track".to_string()),
                0xB => {
                    memory.has_loop_start = false;
                    (EXTENDED, 0x60 | low)
                }
                0xC => (EXTENDED, 0xC0 | low.max(1)),
                0xD if event == Some(Event::Release) && has_volume => return Err("in XM, a delayed `==` does not delay the volume. Remove the volume or the delay".to_string()),
                0xD => return self.delay(event, low.max(1)),
                0xE if low == 0 => return Ok(Translation::default()),
                0xE => (EXTENDED, 0xE0 | low),
                _ => return Err(no_equivalent(effect)),
            },
            _ => return Err(no_equivalent(effect)),
        };
        Ok(translation.into())
    }

    /// Translates `D`, `K` and `L`. `value` is the parameter from the memory.
    fn volume_slide(
        &self,
        event: Option<Event>,
        effect: Effect,
        value: u8,
    ) -> Result<Translation, String> {
        let is_note = matches!(event, Some(Event::Play(_)));
        if event == Some(Event::Cut) || (!is_note && self.is_silent()?) {
            return Ok(Translation::default());
        }
        let command = match effect.letter() {
            'K' => VIBRATO_AND_VOLUME,
            // Without a slide to a note, `L` changes only the volume.
            'L' if is_note && self.is_silent()? => VOLUME_SLIDE,
            'L' if !is_note && !self.has_target()? => VOLUME_SLIDE,
            'L' if !self.state.memory.is_glide => {
                return Err("`L` continues a slide to a note, but this pattern has no `G` that starts the slide. Write `G` in a cell before this cell, after the start of the note".to_string())
            }
            'L' => GLIDE_AND_VOLUME,
            _ => VOLUME_SLIDE,
        };
        let is_fine = |high: u8, low: u8| high == 0xF && low > 0 || low == 0xF && high > 0;
        match (value >> 4, value & 0xF) {
            (high, low) if is_fine(high, low) && effect.letter() != 'D' => {
                Err(no_equivalent(effect))
            }
            (up, 0xF) if up > 0 => Ok((EXTENDED, 0xA0 | up).into()),
            (0xF, down) if down > 0 => Ok((EXTENDED, 0xB0 | down).into()),
            // The amount 15 also applies to the first tick.
            (up, 0) => Ok(Translation {
                first_tick: if up == 15 { 15 } else { 0 },
                ..(command, value).into()
            }),
            (0, down) => Ok(Translation {
                first_tick: if down == 15 { -15 } else { 0 },
                ..(command, value).into()
            }),
            _ => Err(no_equivalent(effect)),
        }
    }

    /// Checks that each note sets the pan again. In XM, this is always the result.
    fn check_pan(&self) -> Result<(), String> {
        if self.samples().all(|sample| sample.pan.is_some()) {
            return Ok(());
        }
        Err("in XM, each note sets the pan of its sample again. Give the option `pan` to the sample, and write the pan effect in the cell of each note".to_string())
    }

    fn retrigger(&self, is_note: bool, value: u8) -> Result<(u8, u8), String> {
        let ticks = value & 0xF;
        if !is_note {
            return Err("in XM, a retrigger does not continue on the next row. Write `Q` only in a cell with a note".to_string());
        }
        if !matches!(value >> 4, 0 | 8) || ticks == 0 {
            return Err(format!("the retrigger `Q{value:02X}` changes the volume, and XM has no exact equivalent. Use `Q0{ticks:X}`"));
        }
        let has_envelope = self
            .instrument()
            .is_some_and(|i| i.volume_envelope.is_some() || i.pan_envelope.is_some());
        if has_envelope {
            return Err("in XM, a retrigger starts the envelopes again. Use an instrument without envelopes, or remove the retrigger".to_string());
        }
        Ok((EXTENDED, 0x90 | ticks))
    }

    fn delay(&self, event: Option<Event>, ticks: u8) -> Result<Translation, String> {
        match event {
            Some(Event::Play(_)) => Ok((EXTENDED, 0xD0 | ticks).into()),
            Some(Event::Cut) => Ok((EXTENDED, 0xC0 | ticks).into()),
            Some(Event::Release) => Ok((RELEASE_LATER, ticks).into()),
            None => Err(
                "in XM, a delay without a note starts the last note again. Remove the delay"
                    .to_string(),
            ),
        }
    }
}

fn no_equivalent(effect: Effect) -> String {
    format!(
        "XM has no equivalent for the effect `{}{:02X}`. Remove it, or write an IT module",
        effect.letter(),
        effect.parameter()
    )
}

fn unknown_memory(effect: Effect) -> String {
    format!(
        "`{}{:02X}` repeats a parameter, but this track of the pattern does not always set it before this cell. For XM, write the parameter",
        effect.letter(),
        effect.parameter()
    )
}

/// Gives the parameter of the effect, or the last parameter if it is 0.
fn recall(memory: &mut Option<u8>, effect: Effect) -> Result<u8, String> {
    if effect.parameter() > 0 {
        *memory = Some(effect.parameter());
    }
    memory.ok_or_else(|| unknown_memory(effect))
}

/// The same as [`recall`], but for each of the two digits.
fn recall_digits(
    (high, low): &mut (Option<u8>, Option<u8>),
    effect: Effect,
) -> Result<(u8, u8), String> {
    for (memory, digit) in [
        (&mut *high, effect.parameter() >> 4),
        (&mut *low, effect.parameter() & 0xF),
    ] {
        if digit > 0 {
            *memory = Some(digit);
        }
    }
    high.zip(*low).ok_or_else(|| unknown_memory(effect))
}

/// The same as [`recall_digits`], but the depth of `H` changes to the smaller steps of `U`.
fn recall_vibrato(
    memory: &mut (Option<u8>, Option<u8>),
    effect: Effect,
) -> Result<(u8, u8), String> {
    let (speed, depth) = (effect.parameter() >> 4, effect.parameter() & 0xF);
    let depth = if effect.letter() == 'H' {
        depth * 4
    } else {
        depth
    };
    if speed > 0 {
        memory.0 = Some(speed);
    }
    if depth > 0 {
        memory.1 = Some(depth);
    }
    memory.0.zip(memory.1).ok_or_else(|| unknown_memory(effect))
}

/// The steps of some parameters in XM are 2 times larger than in IT.
fn half(effect: Effect, value: u8, name: &str) -> Result<u8, String> {
    if value.is_multiple_of(2) {
        return Ok(value / 2);
    }
    Err(format!(
        "for the effect `{}`, XM has only even values of the {name}, but this value is {value}. Use {} or {}",
        effect.letter(),
        value - 1,
        value + 1
    ))
}

fn note_number(note: Note, sample: &Sample, tuning: Tuning) -> Result<u8, String> {
    let number = i32::from(note.number()) - NOTE_SHIFT;
    if !(1..=96).contains(&number) {
        return Err(format!(
            "XM has only the notes `C-1` to `B-8`, but not `{note}`"
        ));
    }
    if !PLAYED_NOTES.contains(&(number + tuning.semitones)) {
        return Err(format!(
            "the note `{note}` is out of the range of XM for the sample `{}`. {}",
            sample.name,
            if tuning.semitones > 0 {
                "Convert the file to a lower sample rate"
            } else {
                "Convert the file to a higher sample rate"
            }
        ));
    }
    Ok(number as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::pattern_voices;
    use crate::parse;

    /// Translates a track of 32 rows. The sounds are the sample `s`, the sample `p` with a pan and
    /// the instrument `i`.
    fn translate(track: &str) -> Result<Vec<Cell>, String> {
        translate_with(track, false)
    }

    fn translate_with(track: &str, is_strict: bool) -> Result<Vec<Cell>, String> {
        let source = format!(
            "song \"T\"\nsample s \"s\" loop=all volume=40\nsample p \"p\" pan=0\ninstrument i s volume-envelope=0:64:sustain,9:0\npattern t rows=32 {{\n{track}\n}}\norder t"
        );
        let (song, _) = parse::parse(&source).map_err(|errors| errors.first.to_string())?;
        let tuning = Tuning {
            semitones: 0,
            fine: 0,
        };
        let tunings = [tuning; 2];
        let voice = pattern_voices(&song.patterns[0]).next().unwrap();
        let rules = Rules::new(&song, is_strict);
        let mut track = Track::new(&song, voice, &tunings, 7, &rules);
        song.patterns[0].tracks[0]
            .cells
            .iter()
            .enumerate()
            .map(|(row, cell)| track.next(row, cell))
            .collect()
    }

    #[test]
    fn translates_cells() {
        // The note, the instrument, the volume, the effect and the parameter of the first cells.
        let cases: [(&str, &[[u8; 5]]); 43] = [
            ("s: C-5 .*31", &[[49, 7, 0, 0, 0], [0; 5]]),
            (
                "s: C-1:0 B-8:64 .*30",
                &[[1, 7, 16, 0, 0], [96, 7, 80, 0, 0]],
            ),
            ("s: x ^^ .*30", &[[49, 7, 0, 0, 0], [0, 0, 16, 0, 0]]),
            ("i: x == .*30", &[[49, 7, 0, 0, 0], [97, 0, 0, 0, 0]]),
            // Volume
            ("s: x/D04 D40 .*30", &[[49, 7, 0, 10, 4], [0, 0, 0, 10, 64]]),
            (
                "s: x/DF4 D4F .*30",
                &[[49, 7, 0, 14, 0xB4], [0, 0, 0, 14, 0xA4]],
            ),
            // The amount 15 has a change on the first tick.
            (
                "s: x D0F DF0 .*29",
                &[
                    [49, 7, 0, 0, 0],
                    [0, 0, 0x8F, 10, 15],
                    [0, 0, 0x9F, 10, 0xF0],
                ],
            ),
            ("s: x:20/D0F .*31", &[[49, 7, 16 + 5, 10, 15]]),
            ("s: x/V40 W04 .*30", &[[49, 7, 0, 16, 32], [0, 0, 0, 17, 2]]),
            ("s: x W40 .*30", &[[49, 7, 0, 0, 0], [0, 0, 0, 17, 0x20]]),
            ("s: x/R84 .*31", &[[49, 7, 0, 7, 0x82]]),
            // Pitch
            ("s: x/E08 F08 .*30", &[[49, 7, 0, 2, 8], [0, 0, 0, 1, 8]]),
            (
                "s: x/EF4 FF4 .*30",
                &[[49, 7, 0, 14, 0x24], [0, 0, 0, 14, 0x14]],
            ),
            (
                "s: x/EE4 FE4 .*30",
                &[[49, 7, 0, 33, 0x24], [0, 0, 0, 33, 0x14]],
            ),
            (
                "s: x/H84 H02 .*30",
                &[[49, 7, 0, 4, 0x82], [0, 0, 0, 4, 0x81]],
            ),
            ("s: x/U88 .*31", &[[49, 7, 0, 4, 0x81]]),
            // `H` and `U` share the depth, but the steps of `U` are 4 times smaller.
            (
                "s: x/U88 H40 H00 .*29",
                &[[49, 7, 0, 4, 0x81], [0, 0, 0, 4, 0x41], [0, 0, 0, 4, 0x41]],
            ),
            (
                "s: x/H88 U40 .*30",
                &[[49, 7, 0, 4, 0x84], [0, 0, 0, 4, 0x44]],
            ),
            (
                "s: x/H84 U40 .*30",
                &[[49, 7, 0, 4, 0x82], [0, 0, 0, 4, 0x42]],
            ),
            (
                "s: x/J47 J00 .*30",
                &[[49, 7, 0, 0, 0x74], [0, 0, 0, 0, 0x74]],
            ),
            ("s: x/H84 K04 .*30", &[[49, 7, 0, 4, 0x82], [0, 0, 0, 6, 4]]),
            // A slide to a note has no instrument, but it has the volume of the sample.
            (
                "s: x E-5/G10 G00 L04 .*28",
                &[
                    [49, 7, 0, 0, 0],
                    [53, 0, 56, 3, 16],
                    [0, 0, 0, 3, 16],
                    [0, 0, 0, 5, 4],
                ],
            ),
            (
                "s: x E-5:9/G10 .*30",
                &[[49, 7, 0, 0, 0], [53, 0, 25, 3, 16]],
            ),
            // Without a note that plays, the slide starts a note.
            (
                "s: x ^^ E-5/G10 .*29",
                &[[49, 7, 0, 0, 0], [0, 0, 16, 0, 0], [53, 7, 0, 0, 0]],
            ),
            // A new note ends the slide.
            (
                "s: x E-5/G10 x G00 .*28",
                &[
                    [49, 7, 0, 0, 0],
                    [53, 0, 56, 3, 16],
                    [49, 7, 0, 0, 0],
                    [0; 5],
                ],
            ),
            // `^^` stops the note, so the volume cannot change.
            (
                "s: x ^^ :20 D40 .*28",
                &[[49, 7, 0, 0, 0], [0, 0, 16, 0, 0], [0; 5], [0; 5]],
            ),
            // Hits
            (
                "s: x/SC0 x/SC3 .*30",
                &[[49, 7, 0, 14, 0xC1], [49, 7, 0, 14, 0xC3]],
            ),
            (
                "s: x/SD0 x:9/SD3 .*30",
                &[[49, 7, 0, 14, 0xD1], [49, 7, 25, 14, 0xD3]],
            ),
            ("s: x ^^/SD3 .*30", &[[49, 7, 0, 0, 0], [0, 0, 0, 14, 0xC3]]),
            ("i: x ==/SD3 .*30", &[[49, 7, 0, 0, 0], [0, 0, 0, 20, 3]]),
            (
                "s: x/Q03 x/Q82 .*30",
                &[[49, 7, 0, 14, 0x93], [49, 7, 0, 14, 0x92]],
            ),
            (
                "s: x/O04 O05 x/O00 .*29",
                &[[49, 7, 0, 9, 4], [0; 5], [49, 7, 0, 9, 5]],
            ),
            // Pan
            ("p: x/X40 S84 .*30", &[[49, 7, 0, 8, 64], [0, 0, 0, 8, 68]]),
            (
                "p: x/P02 P20 .*30",
                &[[49, 7, 0, 25, 0x80], [0, 0, 0, 25, 8]],
            ),
            // Time and order
            ("s: A05 A00 .*30", &[[0, 0, 0, 15, 5], [0; 5]]),
            ("s: T80 .*31", &[[0, 0, 0, 15, 128]]),
            ("s: B02 .*31", &[[0, 0, 0, 11, 2]]),
            ("s: C10 .*31", &[[0, 0, 0, 13, 0x16]]),
            (
                "s: SB0 SB3 .*30",
                &[[0, 0, 0, 14, 0x60], [0, 0, 0, 14, 0x63]],
            ),
            ("s: SE2 SE0 .*30", &[[0, 0, 0, 14, 0xE2], [0; 5]]),
            // At the speed 6, `SC7` does not cut the note.
            (
                "s: x/SC7 :20 .*30",
                &[[49, 7, 0, 14, 0xC7], [0, 0, 36, 0, 0]],
            ),
            ("s: x/SC2 :20 .*30", &[[49, 7, 0, 14, 0xC2], [0; 5]]),
            // An empty track has no notes, so a slide has no result.
            ("s: G04 .*31", &[[0; 5]]),
        ];
        for (track, expected) in cases {
            let cells = translate(track).unwrap_or_else(|error| panic!("{track}: {error}"));
            let cells: Vec<[u8; 5]> = cells[..expected.len()]
                .iter()
                .map(|c| [c.note, c.instrument, c.volume, c.effect, c.parameter])
                .collect();
            assert_eq!(cells, expected, "{track}");
        }
    }

    #[test]
    fn reports_cells_without_an_equivalent() {
        let cases = [
            ("s: B-0 .*31", "XM has only the notes `C-1` to `B-8`, but not `B-0`"),
            ("s: C-9 .*31", "XM has only the notes `C-1` to `B-8`, but not `C-9`"),
            ("s: x/M20 .*31", "XM has no equivalent for the effect `M20`"),
            ("s: x/I32 .*31", "XM has no equivalent for the effect `I32`"),
            ("s: x/Y44 .*31", "XM has no equivalent for the effect `Y44`"),
            ("s: x/Z40 .*31", "XM has no equivalent for the effect `Z40`"),
            ("s: x/S73 .*31", "XM has no equivalent for the effect `S73`"),
            ("s: x/T10 .*31", "XM has no equivalent for the effect `T10`"),
            ("s: x/D23 .*31", "XM has no equivalent for the effect `D23`"),
            ("s: x/KF3 .*31", "XM has no equivalent for the effect `KF3`"),
            ("s: x/WF2 .*31", "XM has no equivalent for the effect `WF2`"),
            ("s: H00 .*31", "`H00` repeats a parameter, but this track"),
            ("s: x/D00 .*31", "`D00` repeats a parameter, but this track"),
            ("s: x/H83 .*31", "for the effect `H`, XM has only even values of the depth, but this value is 3. Use 2 or 4"),
            ("s: x/V41 .*31", "for the effect `V`, XM has only even values of the volume"),
            ("s: x/W01 .*31", "for the effect `W`, XM has only even values of the amount"),
            ("s: x/U84 .*31", "XM has no fine vibrato with the depth 4"),
            ("s: x D-5/G40 E08 G08 .*28", "in XM, `G` after `E` or `F` moves the pitch back"),
            ("i: x ==:10/SD3 .*30", "in XM, a delayed `==` does not delay the volume"),
            ("i: x ==:10/SD7 .*30", "in XM, a delayed `==` does not delay the volume"),
            ("s: x . SB1 .*29", "in XM, a loop needs an `SB0`"),
            ("s: x/SB0 . SB1 . SB2 .*27", "in XM, a loop needs an `SB0`"),
            ("s: x E-5/G01 J47 .*29", "in XM, an arpeggio after a slide"),
            ("s: x/A20 .*31", "the limit of the speed in XM is 31, but the effect sets 32"),
            ("s: x/C40 .*31", "an effect in XM can go to the rows 0 to 63, but not to 64"),
            ("s: x SB0 .*30", "in XM, the pattern after a loop also starts at"),
            ("s: x :20/SD2 .*30", "in XM, a delay without a note starts the last note"),
            ("s: x/X20 .*31", "in XM, each note sets the pan of its sample again"),
            ("p: x/P04 .*31", "the pan slide `P04` is too fast for XM"),
            ("s: x Q02 .*30", "in XM, a retrigger does not continue on the next row"),
            ("s: x/Q12 .*31", "the retrigger `Q12` changes the volume"),
            ("i: x/Q02 .*31", "in XM, a retrigger starts the envelopes again"),
            ("p: x E-5/G10 .*30", "in XM, a slide to a note has no sound if the sample is at its end"),
            ("i: x == E-5/G10 .*29", "in XM, a slide to a note has no sound if the release"),
            ("s: x E-5/G08 E04 L04 .*28", "`L` continues a slide"),
            ("s: x E04 J47 .*29", "in XM, an arpeggio after a slide"),
            // At the speed 3, `SC4` cuts the note only on some rows.
            ("s: x/SC4 :20/A03 .*30", "this cell can come after a note and also after a silence"),
        ];
        for (track, expected) in cases {
            let error = translate(track).expect_err(track);
            assert!(error.starts_with(expected), "{track}: {error}");
        }
    }

    #[test]
    fn reports_different_sounds_only_in_strict_mode() {
        let cases = [
            ("s: x/H84 .*31", "in XM, the vibrato is slower"),
            ("s: x/U88 .*31", "in XM, the vibrato is slower"),
            ("s: x/K04 .*31", "in XM, the vibrato is slower"),
            ("s: x/R84 .*31", "in XM, the tremolo is slower"),
            ("s: x/J47 A05 .*30", "in XM, the notes of an arpeggio"),
        ];
        for (track, expected) in cases {
            assert!(translate(track).is_ok(), "{track}");
            let error = translate_with(track, true).expect_err(track);
            assert!(error.starts_with(expected), "{track}: {error}");
        }
        // At the speeds 6 and 3, an arpeggio is the same in the two formats.
        for track in ["s: x/J47 A03 J47 .*29", "s: x/D04 E-5/G10 E04 .*29"] {
            assert_eq!(translate_with(track, true), translate(track), "{track}");
        }
    }

    #[test]
    fn finds_a_silence_after_some_uses_of_a_pattern() {
        let source = "song \"T\"\nsample s \"s\"\npattern t rows=32 {\ns: x .*31\n}\norder t";
        let (song, _) = parse::parse(source).unwrap();
        let play = song.patterns[0].tracks[0].cells[0];
        let after = Before::START.after(&play, &(6..=6));
        assert!(!after.silent && after.plain);
        let both = after.or(Before::START);
        assert!(both.silent && both.plain);
    }
}
