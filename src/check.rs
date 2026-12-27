//! The search for probable mistakes in a song that is correct.

use crate::effect::Effect;
use crate::module;
use crate::parse::{Places, Position};
use crate::song::{
    Cell, Envelope, Event, Instrument, Level, Loop, Note, Sample, Song, Source, Span,
};

/// A probable mistake. The line and the column start at 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub at: Position,
    pub reason: String,
}

/// Finds the probable mistakes, in the order of the source text.
pub fn check(song: &Song, places: &Places) -> Vec<Warning> {
    let mut warnings = unused_samples(song, places);
    warnings.extend(unused_patterns(song, places));
    warnings.extend(endless_notes(song, places));
    warnings.sort_by_key(|warning| warning.at);
    // The notes of a chord and the echo of a note have the same position.
    warnings.dedup_by_key(|warning| warning.at);
    warnings
}

fn unused_samples(song: &Song, places: &Places) -> Vec<Warning> {
    let is_used = |sample: usize| {
        let tracks = song.patterns.iter().flat_map(|pattern| &pattern.tracks);
        tracks.into_iter().any(|track| match track.source {
            Source::Sample(index) => index == sample,
            Source::Instrument(index) => song.instruments[index]
                .zones
                .iter()
                .any(|zone| zone.sample == sample),
        })
    };
    song.samples
        .iter()
        .zip(&places.samples)
        .enumerate()
        .filter(|(index, _)| !is_used(*index))
        .map(|(_, (sample, &at))| Warning {
            at,
            reason: format!(
                "no track uses the sample `{}`, but the module contains its data. Remove the sample, or use it in a track",
                sample.name
            ),
        })
        .collect()
}

fn unused_patterns(song: &Song, places: &Places) -> Vec<Warning> {
    song.patterns
        .iter()
        .zip(&places.patterns)
        .enumerate()
        .filter(|(index, _)| !song.order.contains(index))
        .map(|(_, (pattern, &at))| Warning {
            at,
            reason: format!(
                "the `order` line does not contain the pattern `{}`. Add the pattern to the line, or remove it",
                pattern.name
            ),
        })
        .collect()
}

/// A note that continues until something stops it.
#[derive(Clone, Copy)]
struct Held {
    source: Source,
    note: Note,
    at: Position,
    volume: i32,
    /// The cell `==` released the note.
    released: bool,
}

/// A volume that effects change.
struct Volume {
    value: i32,
    max: i32,
}

impl Volume {
    fn new(max: i32) -> Volume {
        Volume { value: max, max }
    }

    /// Sets the volume. A player ignores a value that is too large.
    fn set(&mut self, value: u8) {
        if i32::from(value) <= self.max {
            self.value = i32::from(value);
        }
    }

    fn change(&mut self, by: i32) {
        self.value = (self.value + by).clamp(0, self.max);
    }
}

/// The last parameters of the volume slides of a channel. The parameter 0 uses them again.
#[derive(Default)]
struct Slides {
    /// `D`, `K` and `L` share one memory.
    note: u8,
    channel: u8,
    song: u8,
}

/// The state of a channel at one row of the song.
struct Channel {
    voice: module::Voice,
    held: Option<Held>,
    volume: Volume,
    slides: Slides,
}

/// Plays the song and finds the notes that continue after its end.
///
/// A note is not a mistake if its volume, or the volume of its channel or the song, is 0 at the
/// end. A song that goes back to a previous
/// entry of the order has no end.
fn endless_notes(song: &Song, places: &Places) -> Vec<Warning> {
    let mut channels: Vec<Channel> = Vec::new();
    let mut speed = i32::from(song.speed);
    let mut song_volume = Volume::new(128);
    let (mut entry, mut first_row) = (0, 0);
    while let Some(&index) = song.order.get(entry) {
        let pattern = &song.patterns[index];
        let voices: Vec<module::Voice> = module::pattern_voices(pattern).collect();
        let (mut next_entry, mut next_row) = (entry + 1, 0);
        for row in first_row..pattern.rows {
            let mut leave = false;
            for effect in pattern.tracks.iter().filter_map(|t| t.cells[row].effect) {
                let parameter = usize::from(effect.parameter());
                match effect.letter() {
                    'A' if parameter > 0 => speed = i32::from(effect.parameter()),
                    'B' => (next_entry, leave) = (parameter, true),
                    'C' => (next_row, leave) = (parameter, true),
                    _ => {}
                }
            }
            for (track, voice) in voices.iter().enumerate() {
                let position = channels.iter().position(|c| c.voice == *voice);
                let channel = position.unwrap_or_else(|| {
                    channels.push(Channel {
                        voice: *voice,
                        held: None,
                        volume: Volume::new(64),
                        slides: Slides::default(),
                    });
                    channels.len() - 1
                });
                let cell = &pattern.tracks[track].cells[row];
                let at = places.cells[index][track][row];
                let source = pattern.tracks[track].source;
                play_cell(song, &mut channels[channel], source, cell, at, speed);
                if let Some(effect) = cell.effect {
                    change_volumes(effect, &mut channels[channel], &mut song_volume, speed);
                }
            }
            if leave {
                break;
            }
        }
        if next_entry <= entry {
            return Vec::new();
        }
        entry = next_entry;
        // A player starts at row 0 if the pattern does not have the row.
        let rows = song
            .order
            .get(entry)
            .map_or(0, |&index| song.patterns[index].rows);
        first_row = if next_row < rows { next_row } else { 0 };
    }
    if song_volume.value == 0 {
        return Vec::new();
    }
    channels
        .iter()
        .filter(|channel| channel.volume.value > 0)
        .filter_map(|channel| {
            let held = channel.held.filter(|held| held.volume > 0)?;
            let silent = match held.source {
                Source::Sample(_) => false,
                Source::Instrument(index) => {
                    becomes_silent(&song.instruments[index], held.released)
                }
            };
            (!silent).then_some(held)
        })
        .map(|held| Warning {
            at: held.at,
            reason: format!(
                "the note `{}` continues after the end of the song. Stop it with `^^`",
                held.note
            ),
        })
        .collect()
}

/// Changes the note of a channel to the end of the row.
fn play_cell(
    song: &Song,
    channel: &mut Channel,
    source: Source,
    cell: &Cell,
    at: Position,
    speed: i32,
) {
    // `SCy` and `SDy` apply after y ticks, if the row is long enough. The minimum is one tick.
    let is_in_row = |effect: Effect| i32::from(effect.parameter() & 0xF).max(1) < speed;
    if cell.effect.is_some_and(|e| e.is_delay() && !is_in_row(e)) {
        return;
    }
    match cell.event {
        // A glide to a note also sets the volume, because each note has a sample number.
        Some(Event::Play(note)) => {
            channel.held = sample(song, source, note)
                .filter(|sample| sample.looping != Loop::Off)
                .map(|sample| Held {
                    source,
                    note,
                    at,
                    volume: i32::from(sample.volume.value()),
                    released: false,
                });
        }
        Some(Event::Cut) => channel.held = None,
        Some(Event::Release) => {
            if let Some(held) = &mut channel.held {
                held.released = true;
            }
        }
        None => {}
    }
    if let (Some(held), Some(volume)) = (&mut channel.held, cell.volume) {
        held.volume = i32::from(volume.value());
    }
    let is_cut = |effect: Effect| effect.letter() == 'S' && effect.parameter() >> 4 == 0xC;
    if cell.effect.is_some_and(|e| is_cut(e) && is_in_row(e)) {
        channel.held = None;
    }
}

/// Applies the effects that set or slide a volume.
fn change_volumes(effect: Effect, channel: &mut Channel, song_volume: &mut Volume, speed: i32) {
    let parameter = effect.parameter();
    let slide = |memory: &mut u8| {
        if parameter > 0 {
            *memory = parameter;
        }
        volume_change(*memory, speed)
    };
    match effect.letter() {
        'D' | 'K' | 'L' => {
            let change = slide(&mut channel.slides.note);
            if let Some(held) = &mut channel.held {
                held.volume = (held.volume + change).clamp(0, i32::from(Level::MAX.value()));
            }
        }
        'M' => channel.volume.set(parameter),
        'N' => channel.volume.change(slide(&mut channel.slides.channel)),
        'V' => song_volume.set(parameter),
        'W' => song_volume.change(slide(&mut channel.slides.song)),
        _ => {}
    }
}

/// The sample that plays a note.
fn sample(song: &Song, source: Source, note: Note) -> Option<&Sample> {
    match source {
        Source::Sample(index) => song.samples.get(index),
        Source::Instrument(index) => song.instruments[index]
            .zones
            .iter()
            .find(|zone| zone.contains(note))
            .and_then(|zone| song.samples.get(zone.sample)),
    }
}

/// Tells if a note of the instrument becomes silent without a different event.
pub fn becomes_silent(instrument: &Instrument, released: bool) -> bool {
    let fades = instrument.fade > 0;
    let Some(envelope) = &instrument.volume_envelope else {
        return released && fades;
    };
    let is_zero = |span: Span| {
        envelope.points[usize::from(span.first)..=usize::from(span.last)]
            .iter()
            .all(|point| point.value == 0)
    };
    match held_part(envelope, released) {
        Some(span) => is_zero(span) || (released && fades),
        // The fade-out starts at the last point.
        None => fades || envelope.points.last().is_some_and(|point| point.value == 0),
    }
}

/// The part of an envelope that does not end. Before the release, a player ignores the loop if
/// there is a sustain.
fn held_part(envelope: &Envelope, released: bool) -> Option<Span> {
    match envelope.sustain {
        Some(sustain) if !released => Some(sustain),
        _ => envelope.looping,
    }
}

/// The change of the volume in one row by the parameter of `D`, `N` or `W`.
pub fn volume_change(parameter: u8, speed: i32) -> i32 {
    let (up, down) = (i32::from(parameter >> 4), i32::from(parameter & 0xF));
    match (up, down) {
        (up, 0) => up * (speed - 1),
        (0, down) => -down * (speed - 1),
        (up, 0xF) => up,
        (0xF, down) => -down,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn warnings(source: &str) -> Vec<String> {
        let (song, places) = parse::parse(source).unwrap();
        check(&song, &places)
            .iter()
            .map(|warning| {
                let Position { line, column } = warning.at;
                format!("{line}:{column}: {}", warning.reason)
            })
            .collect()
    }

    /// Gives the positions of the endless notes in a song with one pattern.
    ///
    /// `s` has a loop, and `hit` does not. The track starts at 6:1.
    fn endless(instrument: &str, tracks: &str) -> Vec<String> {
        warnings(&format!(
            "song \"T\"\nsample s \"s.wav\" loop=all\nsample hit \"h.wav\"\ninstrument i s {instrument}\npattern p rows=32 {{\n{tracks}\nhit: .*32\n}}\norder p"
        ))
        .iter()
        .map(|warning| {
            let (position, reason) = warning.split_once(": ").unwrap();
            assert!(reason.contains("continues after the end of the song"), "{reason}");
            position.to_string()
        })
        .collect()
    }

    #[test]
    fn finds_samples_and_patterns_that_are_not_used() {
        let song = concat!(
            "song \"T\"\n",
            "sample a \"a.wav\"\n",
            "sample b \"b.wav\"\n",
            "sample c \"c.wav\"\n",
            "instrument i b\n",
            "instrument j c\n",
            "pattern p {\n",
            "}\n",
            "  pattern q rows=32 {\n",
            "i: x .*31\n",
            "}\n",
            "order q",
        );
        assert_eq!(
            warnings(song.replace("order q", "order p").as_str()).len(),
            3
        );
        assert_eq!(
            warnings(song),
            [
                "2:1: no track uses the sample `a`, but the module contains its data. Remove the sample, or use it in a track",
                "4:1: no track uses the sample `c`, but the module contains its data. Remove the sample, or use it in a track",
                "7:1: the `order` line does not contain the pattern `p`. Add the pattern to the line, or remove it",
            ]
        );
    }

    #[test]
    fn a_channel_stops_the_note_of_a_different_track() {
        let cases: [(&str, &[&str]); 5] = [
            ("s channel=1: x .*31\nhit channel=1: . x .*30", &[]),
            ("s channel=1: x .*31\nhit channel=1: . ^^ .*30", &[]),
            ("s channel=1: x .*31\nhit channel=1: . :0 .*30", &[]),
            ("s channel=1: x .*31\nhit channel=2: . x .*30", &["6:14"]),
            ("hit channel=1: x .*31\ns channel=1: . x .*30", &["7:16"]),
        ];
        for (tracks, expected) in cases {
            assert_eq!(
                endless("", &format!("{tracks}\ni: .*32")),
                expected,
                "{tracks}"
            );
        }
    }

    #[test]
    fn finds_a_note_that_does_not_end() {
        let cases: [(&str, &[&str]); 36] = [
            ("s: x .*31", &["6:4"]),
            ("s: x ^^ C-5 .*29", &["6:9"]),
            ("s: x .*30 ^^", &[]),
            ("hit: x .*31\ns: .*32", &[]),
            // The echo has the position of its source.
            ("s echo=2,10: x .*31", &["6:14"]),
            ("s chords=channels: C-5maj .*31", &["6:20"]),
            ("s chords=channels: C-5maj D-5 ^^ .*29", &[]),
            // The volume decreases to 0.
            ("s: x:0 .*31", &[]),
            ("s: x:0 :9 .*30", &["6:4"]),
            ("s: x D04*4 .*27", &[]),
            ("s: x D04 D00*3 .*27", &[]),
            ("s: x D04*3 .*28", &["6:4"]),
            ("s: x D04*4 D10 .*26", &["6:4"]),
            ("s: x/A02 D04*4 .*27", &["6:4"]),
            ("s: x M00 .*30", &[]),
            // An effect on the full song in a different track.
            ("s: x .*31\nhit: .*31 V00", &[]),
            // The cut must be in the row.
            ("s: x/SC2 .*31", &[]),
            ("s: x/SC6 .*31", &["6:4"]),
            // The volume of the channel stays for the next notes.
            ("s: M00 x .*30", &[]),
            ("s: M00 x M10 .*29", &["6:8"]),
            ("s: x N04*3 .*28", &["6:4"]),
            ("s: x N04 N00*3 .*27", &[]),
            // The volume of the song also stays.
            ("s: x/V00 .*31", &[]),
            ("s: .*2 x .*29\nhit: V00 .*31", &[]),
            ("s: .*2 x .*29\nhit: W04 W00*31", &[]),
            ("s: x .*31\nhit: W04 W00*5 .*26", &["6:4"]),
            ("s: x/V00 W10 .*30", &["6:4"]),
            // A glide to a note sets the volume of the sample again.
            ("s: x D04*2 E-5/L04 L04*2 .*26", &["6:12"]),
            ("s: x D04*2 E-5/L04 L04*3 .*25", &[]),
            // A delay as long as the row prevents the full cell.
            ("s: x ^^/SD6 .*30", &["6:4"]),
            ("s: x ^^/SD5 .*30", &[]),
            ("s: x/SD6 .*31", &[]),
            ("s: x :0/SD6 .*30", &["6:4"]),
            // The jump of the last track applies.
            ("s: x/B00 .*31\nhit: B01 .*31", &["6:4"]),
            ("s: x/B01 .*31\nhit: B00 .*31", &[]),
            // The song goes back and does not end.
            ("s: x .*30 B00", &[]),
        ];
        for (tracks, expected) in cases {
            assert_eq!(
                endless("", &format!("{tracks}\ni: .*32")),
                expected,
                "{tracks}"
            );
        }
    }

    #[test]
    fn knows_when_a_note_of_an_instrument_ends() {
        let cases: [(&str, &str, bool); 14] = [
            ("", "x .*31", true),
            ("", "x == .*30", false),
            ("fade=0", "x == .*30", true),
            ("volume-envelope=0:64,9:32", "x .*31", false),
            ("volume-envelope=0:64,9:32 fade=0", "x .*31", true),
            ("volume-envelope=0:64,9:0 fade=0", "x .*31", false),
            ("volume-envelope=0:64:sustain,9:0", "x .*31", true),
            ("volume-envelope=0:64:sustain,9:0", "x == .*30", false),
            ("volume-envelope=0:64,9:0:sustain", "x .*31", false),
            // The loop starts only after the release.
            (
                "volume-envelope=0:64:loop,9:9:loop,20:0:sustain fade=0",
                "x .*31",
                false,
            ),
            (
                "volume-envelope=0:64:loop,9:9:loop,20:0:sustain fade=0",
                "x == .*30",
                true,
            ),
            ("volume-envelope=0:64:loop,9:0:loop", "x .*31", true),
            ("volume-envelope=0:64:loop,9:0:loop", "x == .*30", false),
            (
                "volume-envelope=0:64:loop,9:0:loop fade=0",
                "x == .*30",
                true,
            ),
        ];
        for (options, track, endless_note) in cases {
            let expected: &[&str] = if endless_note { &["6:4"] } else { &[] };
            assert_eq!(
                endless(options, &format!("i: {track}")),
                expected,
                "{options} {track}"
            );
        }
    }

    #[test]
    fn plays_the_patterns_in_the_order_of_the_song() {
        let song = |first: &str, second: &str, order: &str| {
            warnings(&format!(
                "song \"T\"\nsample s \"s.wav\" loop=all\npattern a rows=32 {{\ns: {first}\n}}\npattern b rows=32 {{\ns: {second}\n}}\norder {order}"
            ))
            .len()
        };
        assert_eq!(song("x .*31", "^^ .*31", "a b"), 0);
        assert_eq!(song("x .*31", "^^ .*31", "a b a"), 1);
        // The jump goes to row 1 of the next pattern, after the cut.
        assert_eq!(song("x C01 .*30", "^^ .*31", "a b"), 1);
        assert_eq!(song("x C00 ^^ .*29", ".*32", "a b"), 1);
        assert_eq!(song("x B02 .*30", "^^ .*31", "a b a b"), 0);
        // The order has no entry 2, so the song ends.
        assert_eq!(song("x B02 .*30", "^^ .*31", "a b"), 1);
    }
}
