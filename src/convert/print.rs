//! Writes a song as source text.

use std::fmt::Write;

use crate::parse::{DEFAULT_FADE, DEFAULT_SPEED, DEFAULT_TEMPO};
use crate::song::{
    Cell, DuplicateAction, DuplicateCheck, Duplicates, Envelope, Event, Instrument, Level, Loop,
    NewNote, Note, Pattern, Sample, Song, Source, Tone, Track, Zone,
};

const ROWS_IN_BEAT: usize = 4;
const ROWS_IN_LINE: usize = 16;
/// A track with longer cells has only half of the rows in a line.
const SHORT_CELL: usize = 3;

/// Gives the source text of a song. `comment` is the text at its start.
pub fn print(song: &Song, comment: &str) -> String {
    let mut out = String::new();
    for line in comment.lines() {
        out.push_str(format!("// {line}").trim_end());
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    let mut header = vec![format!("song \"{}\"", song.title)];
    header.extend(option("tempo", song.tempo, DEFAULT_TEMPO));
    header.extend(option("speed", song.speed, DEFAULT_SPEED));
    push_line(&mut out, &header);
    if !song.samples.is_empty() {
        out.push('\n');
    }
    for sample in &song.samples {
        push_line(&mut out, &sample_line(sample));
    }
    if !song.instruments.is_empty() {
        out.push('\n');
    }
    for instrument in &song.instruments {
        push_line(&mut out, &instrument_line(song, instrument));
    }
    for pattern in &song.patterns {
        print_pattern(&mut out, song, pattern);
    }
    out.push('\n');
    let names = song.order.chunk_by(|a, b| a == b).map(|entries| {
        let name = &song.patterns[entries[0]].name;
        match entries.len() {
            1 => name.clone(),
            count => format!("{name}*{count}"),
        }
    });
    push_line(
        &mut out,
        &std::iter::once("order".to_string())
            .chain(names)
            .collect::<Vec<_>>(),
    );
    out
}

fn push_line(out: &mut String, words: &[String]) {
    out.push_str(&words.join(" "));
    out.push('\n');
}

/// An option that is not in the source text if it has its default value.
fn option<T: PartialEq + ToString>(name: &str, value: T, default: T) -> Option<String> {
    (value != default).then(|| format!("{name}={}", value.to_string()))
}

fn sample_line(sample: &Sample) -> Vec<String> {
    let mut words = vec![
        "sample".to_string(),
        sample.name.clone(),
        format!("\"{}\"", sample.path.display()),
    ];
    words.extend(option("volume", sample.volume.value(), Level::MAX.value()));
    words.extend(sample.pan.map(|pan| format!("pan={}", pan.value())));
    words.extend(option("root", sample.root, Note::C5));
    words.extend(match sample.looping {
        Loop::Off => None,
        Loop::All => Some("loop=all".to_string()),
        Loop::Range { start, end } => Some(format!("loop={start}..{end}")),
    });
    words
}

fn instrument_line(song: &Song, instrument: &Instrument) -> Vec<String> {
    let mut words = vec!["instrument".to_string(), instrument.name.clone()];
    words.extend(instrument.zones.iter().map(|&zone| {
        let name = &song.samples[zone.sample].name;
        if zone == Zone::full(zone.sample) {
            return name.clone();
        }
        let end = |note: Note, limit: Note| {
            if note == limit {
                String::new()
            } else {
                note.to_string()
            }
        };
        let (low, high) = (end(zone.low, Note::MIN), end(zone.high, Note::MAX));
        format!("{name}:{low}..{high}")
    }));
    let envelope = |name: &str, envelope: Option<&Envelope>| {
        envelope.map(|envelope| format!("{name}={}", envelope_points(envelope)))
    };
    words.extend(option(
        "volume",
        instrument.volume.value(),
        Level::MAX.value(),
    ));
    words.extend(envelope(
        "volume-envelope",
        instrument.volume_envelope.as_ref(),
    ));
    words.extend(envelope("pan-envelope", instrument.pan_envelope.as_ref()));
    words.extend(match &instrument.tone {
        None => None,
        Some(Tone::Pitch(points)) => envelope("pitch-envelope", Some(points)),
        Some(Tone::Filter(points)) => envelope("filter-envelope", Some(points)),
    });
    words.extend(instrument.cutoff.map(|value| format!("cutoff={value}")));
    words.extend(
        instrument
            .resonance
            .map(|value| format!("resonance={value}")),
    );
    words.extend(option("fade", instrument.fade, DEFAULT_FADE));
    words.extend(match instrument.new_note {
        NewNote::Cut => None,
        NewNote::Continue => Some("new-note=continue".to_string()),
        NewNote::Release => Some("new-note=release".to_string()),
        NewNote::Fade => Some("new-note=fade".to_string()),
    });
    if let Some(DuplicateCheck { duplicates, action }) = instrument.duplicate_check {
        let duplicates = match duplicates {
            Duplicates::Note => "note",
            Duplicates::Sample => "sample",
            Duplicates::Instrument => "instrument",
        };
        words.push(format!("duplicate={duplicates}"));
        words.extend(match action {
            DuplicateAction::Cut => None,
            DuplicateAction::Release => Some("duplicate-action=release".to_string()),
            DuplicateAction::Fade => Some("duplicate-action=fade".to_string()),
        });
    }
    words.extend(option("volume-swing", instrument.volume_swing, 0));
    words.extend(option("pan-swing", instrument.pan_swing.value(), 0));
    words
}

fn envelope_points(envelope: &Envelope) -> String {
    let points = envelope.points.iter().zip(0u8..).map(|(point, index)| {
        let mut text = format!("{}:{}", point.tick, point.value);
        for (mark, span) in [("sustain", envelope.sustain), ("loop", envelope.looping)] {
            if span.is_some_and(|span| span.first == index || span.last == index) {
                text.push(':');
                text.push_str(mark);
            }
        }
        text
    });
    points.collect::<Vec<_>>().join(",")
}

fn print_pattern(out: &mut String, song: &Song, pattern: &Pattern) {
    // Writing to a `String` has no errors.
    let _ = writeln!(out, "\npattern {} rows={} {{", pattern.name, pattern.rows);
    let headers: Vec<String> = pattern
        .tracks
        .iter()
        .map(|track| track_header(song, track))
        .collect();
    let width = headers.iter().map(String::len).max().unwrap_or(0);
    for (track, header) in pattern.tracks.iter().zip(headers) {
        let mut start = format!("  {header:width$}");
        for line in cell_lines(&track.cells) {
            let _ = writeln!(out, "{start} {line}");
            start = " ".repeat(width + 2);
        }
    }
    out.push_str("}\n");
}

fn track_header(song: &Song, track: &Track) -> String {
    let name = match track.source {
        Source::Sample(index) => &song.samples[index].name,
        Source::Instrument(index) => &song.instruments[index].name,
    };
    match track.channel {
        Some(channel) => format!("{name} channel={channel}:"),
        None => format!("{name}:"),
    }
}

/// Divides the cells of a track into lines. Lines without cells become one word, such as `.*32`.
fn cell_lines(cells: &[Cell]) -> Vec<String> {
    let texts: Vec<String> = cells.iter().map(cell_text).collect();
    let width = texts.iter().map(String::len).max().unwrap_or(0);
    let size = if width <= SHORT_CELL {
        ROWS_IN_LINE
    } else {
        ROWS_IN_LINE / 2
    };
    let mut lines = Vec::new();
    let mut empty = 0;
    for part in texts.chunks(size) {
        if part.iter().all(|text| text == ".") {
            empty += part.len();
            continue;
        }
        lines.extend(empty_line(std::mem::take(&mut empty)));
        lines.push(line(part, width));
    }
    lines.extend(empty_line(empty));
    lines
}

fn empty_line(rows: usize) -> Option<String> {
    match rows {
        0 => None,
        1 => Some(".".to_string()),
        rows => Some(format!(".*{rows}")),
    }
}

fn line(cells: &[String], width: usize) -> String {
    let beats = cells.chunks(ROWS_IN_BEAT).map(|beat| {
        let beat: Vec<String> = beat.iter().map(|text| format!("{text:width$}")).collect();
        beat.join(" ")
    });
    let line = beats.collect::<Vec<_>>().join(" | ");
    line.trim_end().to_string()
}

pub fn cell_text(cell: &Cell) -> String {
    let mut out = match cell.event {
        Some(Event::Play(note)) => note.to_string(),
        Some(Event::Cut) => "^^".to_string(),
        Some(Event::Release) => "==".to_string(),
        None => String::new(),
    };
    if let Some(volume) = cell.volume {
        out.push_str(&format!(":{}", volume.value()));
    }
    if let Some(effect) = cell.effect {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&format!("{}{:02X}", effect.letter(), effect.parameter()));
    }
    if out.is_empty() {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn the_text_has_the_same_song() {
        let source = r#"// First line
//
// Third line

song "A title" tempo=140 speed=4

sample kick "s/01-kick.wav"
sample saw "s/02-saw.wav" volume=40 pan=0 root=A#3 loop=all
sample saw-2 "s/02-saw.wav" pan=64 loop=10..200

instrument pad saw volume-envelope=0:0,8:64:sustain,20:0 pan-envelope=0:-32:loop,5:32:loop pitch-envelope=0:0,3:2 new-note=continue
instrument low saw:..B-3 saw-2:C-4.. volume=30 filter-envelope=0:64,9:1:sustain:loop,20:3:loop cutoff=90 resonance=3 fade=0 new-note=release duplicate=note
instrument mid saw:C-4..C-5 new-note=fade duplicate=sample duplicate-action=release volume-swing=9 pan-swing=8
instrument top saw fade=9 duplicate=instrument duplicate-action=fade

pattern p0 rows=40 {
  kick:          C-5 .   .   .   | C-5 .   .   .   | .   .   .   .   | .   .   .   .
                 .*24
  low channel=3: .*32
                 C-5:20/H84 .          ==         .          | ^^         :9         :8/D01     A07
}

pattern p1 rows=33 {
  kick: C-5 .   .   .   | .   .   .   .   | .   .   .   .   | .   .   .   .
        .*16
        ^^
}

pattern empty rows=32 {
}

order p0*2 p1 empty p0
"#;
        let (song, _) = parse(source).unwrap();
        assert_eq!(print(&song, "First line\n\nThird line"), source);
    }
}
