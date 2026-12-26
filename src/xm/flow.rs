//! The order in which the rows of a song play, with its jumps and loops.

use super::cells::State;
use crate::song::{Pattern, Song};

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
            if has_loop_end(pattern, row) {
                next.push(stay(entry, 0));
            }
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

/// Tells if a row has an `SB1` to `SBF`, which goes back to the start of the loop.
pub fn has_loop_end(pattern: &Pattern, row: usize) -> bool {
    parameters(pattern, row, 'S')
        .iter()
        .any(|parameter| (0xB1..=0xBF).contains(parameter))
}

/// Finds the state of a channel before each step. A step that never plays has no state.
///
/// `after` gives the state after a step. If the song can come to a step in more than one way, the
/// result contains all of them.
pub fn states(steps: &[Step], mut after: impl FnMut(&Step, State) -> State) -> Vec<Option<State>> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// The steps that can play after some rows of the pattern `a`. It has 32 rows and is the
    /// first entry of the order `a b a`. The pattern `b` has 40 rows.
    #[test]
    fn finds_the_next_rows() {
        let cases: [(&str, usize, &[usize]); 10] = [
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
