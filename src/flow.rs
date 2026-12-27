//! The order in which the rows of a song play, with its jumps and loops.

use std::ops::RangeInclusive;

use crate::channel::State;
use crate::module::{pattern_voices, Problem, Voice};
use crate::parse::{Places, Position};
use crate::song::{Cell, Pattern, Song};

/// A row of an entry in the order.
#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub pattern: usize,
    pub row: usize,
    next: Vec<Next>,
}

/// A step that can play after a different step.
#[derive(Debug, PartialEq, Eq)]
struct Next {
    /// An index into the list of steps.
    step: usize,
    /// The song goes to the start of an entry, or to a row of it with `C`.
    is_new_entry: bool,
}

/// Lists all rows of all entries in the order, with the rows that can play after them.
pub fn steps(song: &Song) -> Vec<Step> {
    let patterns: Vec<&Pattern> = song.order.iter().map(|&i| &song.patterns[i]).collect();
    let starts: Vec<usize> = patterns
        .iter()
        .scan(0, |start, pattern| {
            let this = *start;
            *start += pattern.rows;
            Some(this)
        })
        .collect();
    // A player starts at row 0 if the pattern does not have the row. The song ends at an entry
    // that is not in the order.
    let enter = |entry: usize, row: usize| {
        let rows = patterns.get(entry)?.rows;
        Some(Next {
            step: starts[entry] + if row < rows { row } else { 0 },
            is_new_entry: true,
        })
    };
    let stay = |entry: usize, row: usize| Next {
        step: starts[entry] + row,
        is_new_entry: false,
    };
    let mut steps = Vec::new();
    for (entry, pattern) in patterns.iter().enumerate() {
        for row in 0..pattern.rows {
            let jumps = parameters(pattern, row, 'B');
            let breaks = parameters(pattern, row, 'C');
            let mut next = Vec::new();
            let starts = loop_starts(pattern, row);
            next.extend(starts.into_iter().map(|start| stay(entry, start)));
            if !jumps.is_empty() || !breaks.is_empty() {
                let entries = if jumps.is_empty() {
                    vec![entry + 1]
                } else {
                    jumps
                };
                let rows = if breaks.is_empty() { vec![0] } else { breaks };
                for &entry in &entries {
                    next.extend(rows.iter().filter_map(|&row| enter(entry, row)));
                }
            } else if row + 1 < pattern.rows {
                next.push(stay(entry, row + 1));
            } else {
                next.extend(enter(entry + 1, 0));
            }
            steps.push(Step {
                pattern: song.order[entry],
                row,
                next,
            });
        }
    }
    steps
}

/// The parameters of an effect in all tracks of a row.
fn parameters(pattern: &Pattern, row: usize, letter: char) -> Vec<usize> {
    let effects = pattern.tracks.iter().filter_map(|t| t.cells[row].effect);
    effects
        .filter(|effect| effect.letter() == letter)
        .map(|effect| usize::from(effect.parameter()))
        .collect()
}

/// The rows that can play after a row because of `SB1` to `SBF`. Each track has its own loop, which
/// starts at the last `SB0` of the track. Without `SB0`, it starts at the first row.
fn loop_starts(pattern: &Pattern, end: usize) -> Vec<usize> {
    let is_loop = |cell: &Cell, digits: RangeInclusive<u8>| {
        cell.effect
            .is_some_and(|effect| effect.letter() == 'S' && digits.contains(&effect.parameter()))
    };
    let tracks = pattern.tracks.iter().map(|track| &track.cells[..=end]);
    tracks
        .filter(|cells| is_loop(&cells[end], 0xB1..=0xBF))
        .map(|cells| {
            let start = cells.iter().rposition(|cell| is_loop(cell, 0xB0..=0xB0));
            start.unwrap_or(0)
        })
        .collect()
}

/// Finds the state of a channel before each step. A step that never plays has no state.
///
/// `after` gives the state after a step. If the song can come to a step in more than one way, the
/// result contains all of them.
fn states(steps: &[Step], mut after: impl FnMut(&Step, State) -> State) -> Vec<Option<State>> {
    let mut states: Vec<Option<State>> = vec![None; steps.len()];
    let mut changed = Vec::new();
    if let Some(first) = states.first_mut() {
        *first = Some(State::START);
        changed.push(0);
    }
    // This loop ends, because `State::or` only adds conditions and removes parameters.
    while let Some(index) = changed.pop() {
        let Some(state) = states[index] else {
            continue;
        };
        let state = after(&steps[index], state);
        for next in &steps[index].next {
            let new = if next.is_new_entry {
                state.in_new_entry()
            } else {
                state
            };
            let joined = states[next.step].map_or(new, |old| old.or(new));
            if states[next.step] != Some(joined) {
                states[next.step] = Some(joined);
                changed.push(next.step);
            }
        }
    }
    states
}

/// Finds the state of a channel before each row of each pattern, for all uses of the pattern. A
/// row that never plays has no state.
///
/// `after` gives the state after a step.
fn row_states(
    song: &Song,
    steps: &[Step],
    after: impl FnMut(&Step, State) -> State,
) -> Vec<Vec<Option<State>>> {
    let mut rows: Vec<Vec<Option<State>>> = song
        .patterns
        .iter()
        .map(|pattern| vec![None; pattern.rows])
        .collect();
    for (step, state) in steps.iter().zip(states(steps, after)) {
        let row = &mut rows[step.pattern][step.row];
        *row = match (*row, state) {
            (Some(a), Some(b)) => Some(a.or(b)),
            (a, b) => a.or(b),
        };
    }
    rows
}

/// Translates all cells of a voice, and gives the cells that the format cannot contain.
///
/// `next` translates a cell in a row, and changes the state to the state after the cell. `write`
/// gets the pattern, the row and the cell of the module.
pub fn translate<C>(
    song: &Song,
    places: &Places,
    steps: &[Step],
    voice: Voice,
    mut next: impl FnMut(&mut State, usize, &Cell) -> Result<C, String>,
    mut write: impl FnMut(usize, usize, C),
) -> Vec<Problem> {
    // The position of the track in each pattern.
    let positions: Vec<Option<usize>> = song
        .patterns
        .iter()
        .map(|pattern| pattern_voices(pattern).position(|v| v == voice))
        .collect();
    let states = row_states(song, steps, |step, mut state| {
        if let Some(position) = positions[step.pattern] {
            let cell = &song.patterns[step.pattern].tracks[position].cells[step.row];
            // The next loop translates the cell again and reports its error.
            let _ = next(&mut state, step.row, cell);
        }
        state
    });
    let mut problems = Vec::new();
    for (index, pattern) in song.patterns.iter().enumerate() {
        let Some(position) = positions[index] else {
            continue;
        };
        let mut state = State::START;
        for (row, cell) in pattern.tracks[position].cells.iter().enumerate() {
            // A row that never plays comes after the previous row.
            state = states[index][row].unwrap_or(state);
            match next(&mut state, row, cell) {
                Ok(cell) => write(index, row, cell),
                Err(reason) => problems.push(Problem {
                    at: places.cells[index][position][row],
                    reason,
                }),
            }
        }
    }
    problems
}

/// Finds the rows with two effects that a format can only play in different rows.
pub fn mixed_rows(
    format: &str,
    pattern: &Pattern,
    voices: &[Voice],
    places: &[Vec<Position>],
) -> Vec<Problem> {
    let mut problems = lost_rows(format, pattern, voices, places);
    for row in 0..pattern.rows {
        let has = |letters: &str| {
            let mut effects = pattern.tracks.iter().filter_map(|t| t.cells[row].effect);
            effects.any(|effect| letters.contains(effect.letter()))
        };
        let is_loop_end = !loop_starts(pattern, row).is_empty();
        for (track, places) in pattern.tracks.iter().zip(places) {
            let effect = track.cells[row].effect.map(|e| (e.letter(), e.parameter()));
            let reason = match effect {
                Some(('S', 0xB1..=0xBF)) if has("BC") => "a loop does not end correctly in a row with `B` or `C`. Write `B` or `C` in a different row",
                Some(('S', 0xE1..=0xEF)) if is_loop_end => "a loop does not end correctly in a row that `SE` repeats. Write `SE` in a different row",
                Some(('S', 0xE1..=0xEF)) if has("DEFGKLP") => "a slide has a different length in a row that `SE` repeats. Write `SE` in a row without a slide",
                _ => continue,
            };
            problems.push(Problem {
                at: places[row],
                reason: format!("in {format}, {reason}"),
            });
        }
    }
    problems
}

/// Finds the rows where a player ignores the row number of `C`, because a `B` follows it.
fn lost_rows(
    format: &str,
    pattern: &Pattern,
    voices: &[Voice],
    places: &[Vec<Position>],
) -> Vec<Problem> {
    let channels: Vec<Option<usize>> = pattern_voices(pattern)
        .map(|voice| voices.iter().position(|v| *v == voice))
        .collect();
    let find = |row: usize, letter: char| {
        let tracks = pattern.tracks.iter().zip(&channels).enumerate();
        tracks.filter_map(move |(position, (track, &channel))| {
            let effect = track.cells[row].effect?;
            let is_match = effect.letter() == letter && (letter == 'B' || effect.parameter() > 0);
            is_match.then_some((channel, position))
        })
    };
    (0..pattern.rows)
        .filter_map(|row| {
            let first = find(row, 'C').map(|(channel, _)| channel).min()?;
            let (_, position) = find(row, 'B').find(|&(channel, _)| channel > first)?;
            Some(Problem {
                at: places[position][row],
                reason: format!("in {format}, `B` removes the row number of a `C` on a previous channel. Write `B` in a track before the track with `C`"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// The steps that can play after some rows of the pattern `a`. It has 32 rows and is the
    /// first entry of the order `a b a`. The pattern `b` has 40 rows.
    #[test]
    fn finds_the_next_rows() {
        let cases: [(&str, usize, &[usize]); 15] = [
            ("s: .*32", 0, &[1]),
            ("s: .*32", 31, &[32]),
            ("s: . C00 .*30", 1, &[32]),
            ("s: . C27 .*30", 1, &[32 + 39]),
            // The pattern `b` does not have the row 40.
            ("s: . C28 .*30", 1, &[32]),
            ("s: . B02 .*30", 1, &[72]),
            ("s: . B02 .*30\ns: . C04 .*30", 1, &[76]),
            // The order does not have the entry 3.
            ("s: . B03 .*30", 1, &[]),
            ("s: SB0 .*4 SB2 .*26", 5, &[0, 6]),
            ("s: . SB0 .*3 SB2 .*26", 5, &[1, 6]),
            ("s: SB0 . SB1 SB0 . SB2 .*26", 5, &[3, 6]),
            ("s: .*5 SB2 .*26", 5, &[0, 6]),
            // Each track has its own loop.
            ("s: SB0 .*4 SB1 .*26\ns: . SB0 . SB1 .*28", 5, &[0, 6]),
            ("s: SB0 .*4 SB1 .*26\ns: . SB0 . SB1 .*28", 3, &[1, 4]),
            ("s: . B00 .*30\ns: . B01 .*30", 1, &[0, 32]),
        ];
        for (tracks, row, expected) in cases {
            let source = format!(
                "song \"T\"\nsample s \"s\"\npattern a rows=32 {{\n{tracks}\n}}\npattern b rows=40 {{\ns: .*40\n}}\norder a b a"
            );
            let (song, _) = parse::parse(&source).unwrap();
            let steps = steps(&song);
            assert_eq!(steps.len(), 104);
            let next: Vec<usize> = steps[row].next.iter().map(|next| next.step).collect();
            assert_eq!(next, expected, "{tracks}");
        }
    }
}
