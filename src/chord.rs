//! The chord names and the notes of each chord.

use crate::song::Note;

/// The type of each chord, and the distance of its notes from the root in semitones.
const TYPES: &[(&str, &[u8])] = &[
    ("maj", &[0, 4, 7]),
    ("min", &[0, 3, 7]),
    ("dim", &[0, 3, 6]),
    ("aug", &[0, 4, 8]),
    ("sus2", &[0, 2, 7]),
    ("sus4", &[0, 5, 7]),
    ("maj6", &[0, 4, 7, 9]),
    ("min6", &[0, 3, 7, 9]),
    ("maj7", &[0, 4, 7, 11]),
    ("min7", &[0, 3, 7, 10]),
    ("dom7", &[0, 4, 7, 10]),
    ("dim7", &[0, 3, 6, 9]),
    ("min7b5", &[0, 3, 6, 10]),
    ("add9", &[0, 4, 7, 14]),
];

/// The notes of a chord. The first note is the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    root: Note,
    /// The distances from the root. The first distance is 0.
    intervals: &'static [u8],
    notes: Vec<Note>,
}

impl Chord {
    /// Makes a chord from its root and its type: `min` or `maj7`.
    ///
    /// The error gives the cause and the correction.
    pub fn new(root: Note, kind: &str) -> Result<Chord, String> {
        let &(_, intervals) = TYPES
            .iter()
            .find(|(name, _)| *name == kind)
            .ok_or_else(|| {
                let names: Vec<String> =
                    TYPES.iter().map(|(name, _)| format!("`{name}`")).collect();
                format!(
                    "`{kind}` is not a type of chord. Use one of these types: {}",
                    names.join(", ")
                )
            })?;
        let notes = intervals
            .iter()
            .map(|&interval| root.transpose(i32::from(interval)))
            .collect::<Option<Vec<Note>>>()
            .ok_or_else(|| {
                format!(
                    "the chord `{root}{kind}` has a note higher than `{}`. Use a lower root note",
                    Note::MAX
                )
            })?;
        Ok(Chord {
            root,
            intervals,
            notes,
        })
    }

    /// Moves all notes by a number of semitones, if all the new notes exist.
    pub fn transpose(&self, semitones: i32) -> Option<Chord> {
        Some(Chord {
            root: self.root.transpose(semitones)?,
            intervals: self.intervals,
            notes: self
                .notes
                .iter()
                .map(|note| note.transpose(semitones))
                .collect::<Option<_>>()?,
        })
    }

    pub fn root(&self) -> Note {
        self.root
    }

    pub fn intervals(&self) -> &'static [u8] {
        self.intervals
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_the_notes_of_each_chord() {
        let cases = [
            ("maj", "C-4 E-4 G-4"),
            ("min", "C-4 D#4 G-4"),
            ("dim", "C-4 D#4 F#4"),
            ("aug", "C-4 E-4 G#4"),
            ("sus2", "C-4 D-4 G-4"),
            ("sus4", "C-4 F-4 G-4"),
            ("maj6", "C-4 E-4 G-4 A-4"),
            ("min6", "C-4 D#4 G-4 A-4"),
            ("maj7", "C-4 E-4 G-4 B-4"),
            ("min7", "C-4 D#4 G-4 A#4"),
            ("dom7", "C-4 E-4 G-4 A#4"),
            ("dim7", "C-4 D#4 F#4 A-4"),
            ("min7b5", "C-4 D#4 F#4 A#4"),
            ("add9", "C-4 E-4 G-4 D-5"),
        ];
        let root = Note::parse("C-4").unwrap();
        for (kind, expected) in cases {
            let chord = Chord::new(root, kind).unwrap();
            let notes: Vec<String> = chord.notes().iter().map(Note::to_string).collect();
            assert_eq!(notes.join(" "), expected, "{kind}");
        }
        assert_eq!(cases.len(), TYPES.len(), "a type has no test case");
    }

    #[test]
    fn refuses_a_note_that_is_too_high() {
        let chord = |root| Chord::new(Note::parse(root).unwrap(), "maj");
        assert!(chord("E-9").is_ok());
        assert_eq!(
            chord("F-9"),
            Err(
                "the chord `F-9maj` has a note higher than `B-9`. Use a lower root note"
                    .to_string()
            )
        );
    }
}
