//! The state of a channel before each row, for the formats that need it to translate a cell.

use std::ops::RangeInclusive;

use crate::check::becomes_silent;
use crate::effect::Effect;
use crate::song::{self, Event, Instrument, Level, Loop, Note, Sample, Song, Source};

/// The conditions that are possible in a channel before a row. More than one condition is
/// possible at the same time, for example because the order can contain a pattern many times.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Before {
    /// No note plays, or `^^` stopped it.
    pub silent: bool,
    /// A note plays, and it is not the target of a slide.
    pub plain: bool,
    /// A note plays, and a slide with `G` moves to it.
    pub target: bool,
    /// `==` released the note.
    pub released: bool,
    /// An effect changed the pan after the start of the note.
    pub panned: bool,
    /// A slide changed the pitch after the start of the note.
    pub slid: bool,
    /// `E` or `F` changed the pitch after a slide with `G` started.
    pub left_target: bool,
    /// The volume can be different from the volume of the sample.
    pub has_new_volume: bool,
    /// The note that plays, or the target of the slide. If more than one note is possible, the
    /// value is `None`.
    pub note: Option<Note>,
    /// The note before the slide.
    pub previous: Option<Note>,
    /// The change of the pitch by `E` and `F` after the start of the note, in steps of 1/64
    /// semitone. The value is `None` if it is not known.
    pub bend: Option<i32>,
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
        has_new_volume: false,
        note: None,
        previous: None,
        bend: None,
    };

    /// The condition after a cut.
    const CUT: Before = Before {
        has_new_volume: true,
        ..Before::START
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
            has_new_volume: self.has_new_volume || other.has_new_volume,
            note: same(self.note, other.note),
            previous: same(self.previous, other.previous),
            bend: same(self.bend, other.bend),
        }
    }

    /// The condition after a cell. `speeds` contains all the speeds of the song. The caller changes
    /// `bend`, because the change depends on the format.
    fn after(self, cell: &song::Cell, speeds: &RangeInclusive<u8>) -> Before {
        let effect = cell.effect.map(|e| (e.letter(), e.parameter()));
        let is_glide = matches!(effect, Some(('G' | 'L', _)));
        let mut next = match cell.event {
            Some(Event::Play(note)) if is_glide => Before {
                silent: false,
                plain: self.silent,
                target: self.plain || self.target,
                left_target: false,
                has_new_volume: false,
                note: Some(note),
                previous: self.note,
                ..self
            },
            Some(Event::Play(note)) => Before {
                note: Some(note),
                plain: true,
                silent: false,
                bend: self.bend,
                ..Before::START
            },
            Some(Event::Cut) => Before::CUT,
            Some(Event::Release) => Before {
                released: true,
                ..self
            },
            None => self,
        };
        next.has_new_volume |=
            cell.volume.is_some() || matches!(effect, Some(('D' | 'K' | 'L', _)));
        match effect {
            Some(('S', parameter @ 0xC0..=0xDF)) => {
                // The effect applies only if the row has more ticks than its parameter.
                let tick = (parameter & 0xF).max(1);
                let (early, late) = match parameter {
                    0xC0..=0xCF => (Before::CUT, next),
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

/// The last parameters of the effects of a track, from the start of the pattern.
///
/// The two formats keep these parameters in a different way. Thus each effect in the module has
/// its full parameter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Memory {
    /// `E`, `F` and `G` share one memory.
    pub pitch: Option<u8>,
    /// The last effect that set `pitch` is `G`, and the module contains it.
    pub is_glide: bool,
    /// `D`, `K` and `L` share one memory.
    pub volume: Option<u8>,
    pub song_volume: Option<u8>,
    pub offset: Option<u8>,
    pub pan: Option<u8>,
    pub arpeggio: Option<u8>,
    pub retrigger: Option<u8>,
    /// The speed and the depth. `H` and `U` share one memory. The depth has the steps of `U`.
    pub vibrato: (Option<u8>, Option<u8>),
    pub tremolo: (Option<u8>, Option<u8>),
    /// The pattern has an `SB0`, and no loop used it.
    pub has_loop_start: bool,
    /// The depth of the last vibrato, with the steps of MOD.
    pub vibrato_depth: Option<u8>,
}

impl Memory {
    /// Keeps only the parameters that are the same in the two memories.
    fn or(self, other: Memory) -> Memory {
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
            vibrato_depth: same(self.vibrato_depth, other.vibrato_depth),
        }
    }
}

/// The state of a channel before a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub before: Before,
    pub memory: Memory,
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
            vibrato_depth: None,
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

/// Keeps a value only if the two values are the same.
fn same<T: PartialEq>(a: Option<T>, b: Option<T>) -> Option<T> {
    a.filter(|a| b.as_ref() == Some(a))
}

/// All the speeds of a song: the first speed, and the speeds that `A` sets.
pub fn speeds(song: &Song) -> impl Iterator<Item = u8> + '_ {
    let changes = song
        .patterns
        .iter()
        .flat_map(|pattern| &pattern.tracks)
        .flat_map(|track| &track.cells)
        .filter_map(|cell| cell.effect)
        .filter(|effect| effect.letter() == 'A' && effect.parameter() > 0)
        .map(Effect::parameter);
    std::iter::once(song.speed).chain(changes)
}

/// A channel of the module, with one sound and its state before a row.
pub struct Channel<'a> {
    /// The name of the format, for the errors.
    format: &'static str,
    song: &'a Song,
    source: Source,
    /// The lowest and the highest speed of the song.
    speeds: RangeInclusive<u8>,
    pub state: State,
}

impl<'a> Channel<'a> {
    pub fn new(format: &'static str, song: &'a Song, source: Source) -> Channel<'a> {
        let speeds = speeds(song).fold(song.speed..=song.speed, |range, speed| {
            speed.min(*range.start())..=speed.max(*range.end())
        });
        Channel {
            format,
            song,
            source,
            speeds,
            state: State::START,
        }
    }

    /// The number of ticks in each row, if the song has only one speed.
    pub fn ticks(&self) -> Option<u8> {
        (self.speeds.start() == self.speeds.end()).then_some(*self.speeds.start())
    }

    /// The number of ticks in the shortest row of the song.
    pub fn min_ticks(&self) -> u8 {
        *self.speeds.start()
    }

    /// Changes the conditions to the conditions after a cell.
    pub fn play(&mut self, cell: &song::Cell) {
        self.state.before = self.state.before.after(cell, &self.speeds);
    }

    /// Tells if the channel is silent before the row.
    pub fn is_silent(&self) -> Result<bool, String> {
        let is_playing = self.state.before.plain || self.state.before.target;
        if self.state.before.silent && is_playing {
            return Err(format!("this cell can come after a note and also after a silence, because the pattern has more than one use, or because of a jump, a loop or a change of the speed. {} needs different cells for the two. Write a note or `^^` before this cell", self.format));
        }
        Ok(!is_playing)
    }

    /// Tells if a slide to a note is active. A new note ends the slide, but XM and MOD keep its
    /// target.
    pub fn has_target(&self) -> Result<bool, String> {
        if self.state.before.target && self.state.before.plain {
            return Err(format!("this cell can come after a slide and also after a new note, because the pattern has more than one use, or because of a jump, a loop or a change of the speed. {} needs different cells for the two. Write a note before this cell", self.format));
        }
        Ok(self.state.before.target)
    }

    /// Tells if the note is the target of a slide. In a silent channel, it is a new note.
    pub fn is_glide(&self, cell: &song::Cell) -> Result<bool, String> {
        match cell.effect {
            Some(effect) if matches!(effect.letter(), 'G' | 'L') => Ok(!self.is_silent()?),
            _ => Ok(false),
        }
    }

    pub fn check_glide(&self, sample: &Sample) -> Result<(), String> {
        if self.instrument().is_some_and(|i| i.zones.len() > 1) {
            return Err(format!("in {}, a slide to a note cannot change the sample. Use an instrument with one sample, or remove the slide", self.format));
        }
        if sample.looping == Loop::Off {
            return Err(format!("in {}, a slide to a note has no sound if the sample is at its end. Add the option `loop` to the sample `{}`, or remove the slide", self.format, sample.name));
        }
        if self
            .instrument()
            .is_some_and(|i| becomes_silent(i, self.state.before.released))
        {
            return Err(format!("in {}, a slide to a note has no sound if the release or the envelope ended the previous note. Remove the slide, or use a volume envelope with `:sustain` and no `==`", self.format));
        }
        if self.state.before.panned && sample.pan.is_some() {
            return Err(format!("in {}, a slide to a note does not set the pan of the sample again. Remove the pan effect before this cell, or remove the slide", self.format));
        }
        Ok(())
    }

    /// Checks that `G` continues a slide in the same way as in IT.
    pub fn check_target(&self, is_note: bool) -> Result<(), String> {
        if is_note || !self.state.before.left_target {
            return Ok(());
        }
        Err(format!("in {}, `G` after `E` or `F` moves the pitch back to the note, but in IT only if the slide did not end. Write the note again in this cell", self.format))
    }

    pub fn check_arpeggio(&self, is_note: bool) -> Result<(), String> {
        if is_note || !self.state.before.slid {
            return Ok(());
        }
        Err(format!("in {}, an arpeggio after a slide changes the pitch to the nearest semitone. Write a note before the arpeggio, or remove the slide", self.format))
    }

    pub fn check_retrigger(&self, is_note: bool, value: u8) -> Result<(), String> {
        let ticks = value & 0xF;
        if !is_note {
            return Err(format!("in {}, a retrigger does not continue on the next row. Write `Q` only in a cell with a note", self.format));
        }
        if !matches!(value >> 4, 0 | 8) || ticks == 0 {
            return Err(format!("the retrigger `Q{value:02X}` changes the volume, and {} has no exact equivalent. Use `Q0{ticks:X}`", self.format));
        }
        let has_envelope = self
            .instrument()
            .is_some_and(|i| i.volume_envelope.is_some() || i.pan_envelope.is_some());
        if has_envelope {
            return Err(format!("in {}, a retrigger starts the envelopes again. Use an instrument without envelopes, or remove the retrigger", self.format));
        }
        Ok(())
    }

    /// Checks the digit of `SB`, which starts a loop or goes back to its start.
    pub fn loop_digit(&mut self, digit: u8) -> Result<u8, String> {
        let has_start = std::mem::replace(&mut self.state.memory.has_loop_start, digit == 0);
        if digit == 0 || has_start {
            return Ok(digit);
        }
        Err(format!("in {}, a loop needs its own `SB0` in the same track of the pattern, before the `SB` with the number. Write `SB0` in a cell before this cell", self.format))
    }

    pub fn instrument(&self) -> Option<&'a Instrument> {
        match self.source {
            Source::Sample(_) => None,
            Source::Instrument(index) => self.song.instruments.get(index),
        }
    }

    /// Tells if the note before the row can play a sample with a volume other than `volume`.
    pub fn has_other_volume(&self, volume: Level) -> bool {
        if !self.state.before.plain && !self.state.before.target {
            return false;
        }
        match self.state.before.note.and_then(|note| self.sample(note)) {
            Some((_, sample)) => sample.volume != volume,
            None => self.samples().any(|sample| sample.volume != volume),
        }
    }

    /// The samples of the track.
    pub fn samples(&self) -> impl Iterator<Item = &'a Sample> + use<'a> {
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

    pub fn sample(&self, note: Note) -> Option<(usize, &'a Sample)> {
        let index = match self.source {
            Source::Sample(index) => index,
            Source::Instrument(index) => {
                let zones = &self.song.instruments[index].zones;
                zones.iter().find(|zone| zone.contains(note))?.sample
            }
        };
        Some((index, self.song.samples.get(index)?))
    }
}

fn unknown_memory(effect: Effect) -> String {
    format!(
        "`{}{:02X}` repeats a parameter, but this track of the pattern does not always set it before this cell. Write the parameter",
        effect.letter(),
        effect.parameter()
    )
}

/// Gives the parameter of the effect, or the last parameter if it is 0.
pub fn recall(memory: &mut Option<u8>, effect: Effect) -> Result<u8, String> {
    if effect.parameter() > 0 {
        *memory = Some(effect.parameter());
    }
    memory.ok_or_else(|| unknown_memory(effect))
}

/// The same as [`recall`], but for each of the two digits.
pub fn recall_digits(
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
pub fn recall_vibrato(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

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
