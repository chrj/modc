//! Converts the cells of a module in the order of the song.
//!
//! A cell can depend on the cells before it, for example if a note has no instrument number. If a
//! pattern then has different cells in its second use, the song gets a second pattern.

use super::read::{self, Module, CHANNELS};
use super::sounds::{Sound, Sounds};
use super::Problems;
use crate::check::volume_change;
use crate::effect::Effect;
use crate::song::{Cell, Event, Instrument, Level, Note, Source};

const LAST_NOTE: u8 = Note::MAX.number();
const NOTE_CUT: u8 = 254;
const NOTE_RELEASE: u8 = 255;

const SPEED: u8 = 1;
const JUMP: u8 = 2;
const NEXT_PATTERN: u8 = 3;
const VOLUME_SLIDE: u8 = 4;
const PITCH_DOWN: u8 = 5;
const PITCH_UP: u8 = 6;
const GLIDE: u8 = 7;
const VIBRATO: u8 = 8;
const VIBRATO_AND_VOLUME: u8 = 11;
const GLIDE_AND_VOLUME: u8 = 12;
const RETRIGGER: u8 = 17;
const SPECIAL: u8 = 19;
const PAN: u8 = 24;

/// The speeds of `G` in the volume column.
const GLIDE_SPEEDS: [u8; 10] = [0, 1, 4, 8, 16, 32, 64, 96, 128, 255];

/// A cell of a channel, with the number of its sound. A cell without a note or a release has no
/// sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChannelCell {
    pub sound: Option<u8>,
    pub cell: Cell,
}

impl ChannelCell {
    pub fn is_empty(self) -> bool {
        self.cell == Cell::default()
    }
}

/// The rows of a pattern, with one cell for each channel.
pub type Rows = Vec<[ChannelCell; CHANNELS]>;

/// A parameter memory. The song can have effects that the module has in its volume column, and
/// these effects change only the memory of the song.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Memory {
    module: u8,
    song: u8,
}

impl Memory {
    /// Gives the parameter for the song. The parameter 0 uses the last parameter again. If the
    /// module has no last parameter, the effect has no result, and the song cannot contain it.
    fn recall(&mut self, parameter: u8) -> Option<u8> {
        if parameter > 0 {
            self.module = parameter;
            self.song = parameter;
        } else if self.song != self.module {
            if self.module == 0 {
                return None;
            }
            self.song = self.module;
            return Some(self.module);
        }
        Some(parameter)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ChannelState {
    /// The last number of an instrument or a sample.
    number: Option<u8>,
    /// The note that plays.
    note: Option<Note>,
    /// The volume of the note, if it is known.
    volume: Option<Level>,
    volume_slide: Memory,
    /// `E` and `F`, and also `G` if it has no memory of its own.
    slide: Memory,
    glide: u8,
    /// The volume slides in the volume column have their own memory.
    column_slide: u8,
}

/// The state of the player before a row.
#[derive(Debug, Clone)]
pub struct State {
    speed: u8,
    channels: [ChannelState; CHANNELS],
}

impl State {
    pub fn new(speed: u8) -> State {
        State {
            speed,
            channels: [ChannelState::default(); CHANNELS],
        }
    }
}

pub struct Converter<'a> {
    pub module: &'a Module,
    pub sounds: &'a Sounds,
    /// The new entry for each entry of the order.
    pub entries: &'a [u8],
}

impl Converter<'_> {
    /// Converts a pattern, and changes the state to the state after it.
    pub fn pattern(&self, index: usize, state: &mut State, problems: &mut Problems) -> Rows {
        let mut end = None;
        let rows = self.module.patterns[index].rows.iter().enumerate();
        let rows = rows
            .map(|(number, row)| {
                let mut out = [ChannelCell::default(); CHANNELS];
                for &(command, parameter) in row.iter().filter_map(|cell| cell.effect.as_ref()) {
                    if command == SPEED && parameter > 0 {
                        state.speed = parameter;
                    }
                }
                let is_longer = row
                    .iter()
                    .any(|cell| matches!(cell.effect, Some((SPECIAL, 0x61..=0x6F | 0xE1..=0xEF))));
                let ticks = (!is_longer).then_some(state.speed);
                let channels = row.iter().zip(&mut state.channels).zip(&mut out);
                for (channel, ((raw, state), out)) in channels.enumerate() {
                    let mut report = |reason: &str| {
                        let channel = channel + 1;
                        problems.add(
                            reason,
                            &format!("pattern {index}, row {number}, channel {channel}"),
                        );
                    };
                    *out = self.cell(raw, state, ticks, &mut report);
                }
                let leaves =
                    |cell: &read::Cell| matches!(cell.effect, Some((JUMP | NEXT_PATTERN, _)));
                if end.is_none() && row.iter().any(leaves) {
                    end = Some(state.clone());
                }
                out
            })
            .collect();
        if let Some(end) = end {
            *state = end;
        }
        rows
    }

    /// `ticks` is the length of the row, if it is known.
    fn cell(
        &self,
        raw: &read::Cell,
        state: &mut ChannelState,
        ticks: Option<u8>,
        report: &mut impl FnMut(&str),
    ) -> ChannelCell {
        let effect = self.effect(raw, state, report);
        self.report_restart(raw, state, report);
        let level = raw.volume.and_then(Level::new);
        let (sound, event, default) = if is_glide(raw)
            && effect.is_none()
            && raw.note.is_some_and(|note| note <= LAST_NOTE)
        {
            // A glide without a speed keeps the pitch, so the text cannot contain the note.
            self.event(&read::Cell { note: None, ..*raw }, state, report)
        } else {
            self.event(raw, state, report)
        };
        let mut volume = level;
        match default {
            // The language always sets the volume of the sample.
            Default::Kept(sample) if level.is_none() => match state.volume {
                Some(volume_before) => {
                    volume = (volume_before != sample).then_some(volume_before);
                }
                None => report("a note without an instrument number keeps the volume of the previous note, but this volume is not known. The text uses the volume of the sample"),
            },
            Default::Kept(_) => {}
            Default::New(sample) => state.volume = Some(sample),
            Default::Only(sample) => {
                state.volume = Some(sample);
                volume = level.or(Some(sample));
            }
            Default::None => {}
        }
        if level.is_some() {
            state.volume = level;
        }
        state.volume = volume_after(state, effect, ticks);
        ChannelCell {
            sound,
            cell: Cell {
                event,
                volume,
                effect,
            },
        }
    }

    /// Reports the notes that have a different start in the language.
    fn report_restart(
        &self,
        raw: &read::Cell,
        state: &ChannelState,
        report: &mut impl FnMut(&str),
    ) {
        let number = raw.instrument.or(state.number);
        let (Some(number), Some(note @ 0..=LAST_NOTE)) = (number, raw.note) else {
            return;
        };
        let instrument = self.sounds.instrument(number);
        if !is_glide(raw) {
            let has_check = instrument.is_some_and(|i| i.duplicate_check.is_some());
            if raw.instrument.is_none() && has_check {
                report("the instrument has a check for duplicate notes, and the note has no instrument number. The check can have a different result in the text");
            }
            return;
        }
        let (Some(before), Some(old), Some(new)) = (state.number, state.note, Note::new(note))
        else {
            return;
        };
        if self.module.has_compatible_glide {
            if raw.instrument.is_some() && instrument.is_some_and(Instrument::has_envelope) {
                report("a glide with an instrument number starts the envelopes again in this module. In the text, the envelopes continue");
            }
        } else if self.sounds.is_other_variant((before, old), (number, new)) {
            report("a glide goes to a note with the same sample, but with a different pan or pitch. The text needs two samples for this, so the glide has a different start");
        }
    }

    /// Converts the note and the instrument number.
    fn event(
        &self,
        raw: &read::Cell,
        state: &mut ChannelState,
        report: &mut impl FnMut(&str),
    ) -> (Option<u8>, Option<Event>, Default) {
        let nothing = (None, None, Default::None);
        let before = state.number;
        // With this flag, a glide does not change the sample that plays.
        let keeps_sound = self.module.has_compatible_glide && is_glide(raw) && state.note.is_some();
        let number = if keeps_sound {
            raw.instrument.and(before)
        } else {
            raw.instrument
        };
        if number.is_some() {
            state.number = number;
        }
        let Some(note) = raw.note else {
            let (Some(number), Some(note)) = (number, state.note) else {
                return nothing;
            };
            let Sound::Plays { volume } = self.sounds.sound(number, note) else {
                return nothing;
            };
            if before.and_then(|n| self.sounds.source(n)) == self.sounds.source(number) {
                return (None, None, Default::Only(volume));
            }
            report("a cell has only an instrument number, and it changes the sound of the note. The text plays the note again");
            return (Some(number), Some(Event::Play(note)), Default::New(volume));
        };
        match note {
            0..=LAST_NOTE => {
                // The first note of a channel has no sound without a number.
                let (Some(number), Some(note)) = (state.number, Note::new(note)) else {
                    return nothing;
                };
                match self.sounds.sound(number, note) {
                    Sound::Plays { volume } => {
                        state.note = Some(note);
                        let default = match raw.instrument {
                            Some(_) => Default::New(volume),
                            None => Default::Kept(volume),
                        };
                        (Some(number), Some(Event::Play(note)), default)
                    }
                    Sound::Silence => {
                        state.note = None;
                        (None, Some(Event::Cut), Default::None)
                    }
                    Sound::Nothing => {
                        report("the instrument has no sample for the note. The text does not contain the note");
                        nothing
                    }
                }
            }
            NOTE_CUT => {
                state.note = None;
                (None, Some(Event::Cut), Default::None)
            }
            // A plain sample has no release.
            _ => match before
                .filter(|&n| matches!(self.sounds.source(n), Some(Source::Instrument(_))))
            {
                None => nothing,
                Some(number) => {
                    if note != NOTE_RELEASE {
                        report("the language has no cell for a fade-out without a release. The text has `==`");
                    }
                    (Some(number), Some(Event::Release), Default::None)
                }
            },
        }
    }

    /// Converts the effect, or the effect of the volume column.
    fn effect(
        &self,
        raw: &read::Cell,
        state: &mut ChannelState,
        report: &mut impl FnMut(&str),
    ) -> Option<Effect> {
        let column = raw.volume.and_then(|value| column_effect(value, state));
        let Some((command, parameter)) = raw.effect else {
            let (command, parameter) = column?;
            match command {
                VOLUME_SLIDE => {
                    state.volume_slide.song = parameter;
                    // A fine slide in the volume column does not change the memory of `D`.
                    if !is_fine(parameter) {
                        state.volume_slide.module = parameter;
                    }
                }
                PITCH_DOWN | PITCH_UP if parameter == 0 && state.slide.module == 0 => return None,
                PITCH_DOWN | PITCH_UP | GLIDE => return self.slide(command, parameter, state),
                _ => {}
            }
            return Effect::new(command, parameter);
        };
        if column.is_some() {
            report("a cell has two effects, but the language has only one effect in a cell. The text does not contain the effect of the volume column");
        }
        let parameter = match command {
            JUMP => match self.entries.get(usize::from(parameter)) {
                Some(&entry) => entry,
                None => u8::MAX,
            },
            VOLUME_SLIDE => state.volume_slide.recall(parameter)?,
            VIBRATO_AND_VOLUME | GLIDE_AND_VOLUME => {
                if command == GLIDE_AND_VOLUME
                    && self.module.has_compatible_glide
                    && state.glide != state.slide.song
                {
                    report("in this module, `L` does not use the speed of `E` and `F`. In the text, it uses the last speed of `E`, `F` or `G`");
                }
                match state.volume_slide.recall(parameter) {
                    Some(parameter) => parameter,
                    None if command == VIBRATO_AND_VOLUME => return Effect::new(VIBRATO, 0),
                    None => return self.slide(GLIDE, 0, state),
                }
            }
            PITCH_DOWN | PITCH_UP | GLIDE => return self.slide(command, parameter, state),
            _ => parameter,
        };
        let effect = Effect::new(command, parameter);
        if effect.is_none() {
            report(
                "an effect is an extension of a different tracker. The text does not contain it",
            );
        }
        effect
    }

    /// In the language, `E`, `F` and `G` share one memory.
    fn slide(&self, command: u8, parameter: u8, state: &mut ChannelState) -> Option<Effect> {
        if command != GLIDE || !self.module.has_compatible_glide {
            return Effect::new(command, state.slide.recall(parameter)?);
        }
        let mut memory = Memory {
            module: state.glide,
            song: state.slide.song,
        };
        let parameter = memory.recall(parameter)?;
        state.glide = memory.module;
        state.slide.song = memory.song;
        Effect::new(command, parameter)
    }
}

/// The volume of the sample for a cell.
enum Default {
    None,
    /// A new note sets the volume.
    New(Level),
    /// A new note does not change the volume.
    Kept(Level),
    /// The cell sets the volume, but has no note.
    Only(Level),
}

/// The letter of a slide or a vibrato in the volume column, if the module can change its size.
pub fn column_letter(value: u8) -> Option<char> {
    match value {
        105..=114 => Some('E'),
        115..=124 => Some('F'),
        193..=202 => Some('G'),
        203..=212 => Some('H'),
        _ => None,
    }
}

/// Gives the effect that is equal to a value in the volume column.
fn column_effect(value: u8, state: &mut ChannelState) -> Option<(u8, u8)> {
    let mut slide = |amount: u8| {
        if amount > 0 {
            state.column_slide = amount;
        }
        Some(state.column_slide).filter(|&amount| amount > 0)
    };
    Some(match value {
        65..=74 => (VOLUME_SLIDE, slide(value - 65)? << 4 | 0xF),
        75..=84 => (VOLUME_SLIDE, 0xF0 | slide(value - 75)?),
        85..=94 => (VOLUME_SLIDE, slide(value - 85)? << 4),
        95..=104 => (VOLUME_SLIDE, slide(value - 95)?),
        105..=114 => (PITCH_DOWN, (value - 105) * 4),
        115..=124 => (PITCH_UP, (value - 115) * 4),
        128..=192 => (PAN, (value - 128).saturating_mul(4)),
        193..=202 => (GLIDE, GLIDE_SPEEDS[usize::from(value - 193)]),
        203..=212 => (VIBRATO, value - 203),
        _ => return None,
    })
}

/// Tells if the note of a cell only changes the pitch of the note that plays.
fn is_glide(cell: &read::Cell) -> bool {
    match cell.effect {
        Some((command, _)) => matches!(command, GLIDE | GLIDE_AND_VOLUME),
        None => matches!(cell.volume, Some(193..=202)),
    }
}

/// Tells if a volume slide of the volume column changes the volume only one time.
fn is_fine(parameter: u8) -> bool {
    parameter >> 4 == 0xF || parameter & 0xF == 0xF
}

/// The volume of the note after the row, if it is known.
fn volume_after(state: &ChannelState, effect: Option<Effect>, ticks: Option<u8>) -> Option<Level> {
    let effect = effect.map_or((0, 0), |effect| (effect.command(), effect.parameter()));
    match effect {
        (VOLUME_SLIDE | VIBRATO_AND_VOLUME | GLIDE_AND_VOLUME, _) => {
            let change = volume_change(state.volume_slide.song, i32::from(ticks?));
            let volume = i32::from(state.volume?.value()) + change;
            Level::new(volume.clamp(0, 64) as u8)
        }
        (RETRIGGER, _) => None,
        _ => state.volume,
    }
}
