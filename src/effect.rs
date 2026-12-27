//! The Impulse Tracker effects and their names.

/// An Impulse Tracker effect: a letter from `A` to `Z` and a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effect {
    /// 1 is `A` and 26 is `Z`.
    command: u8,
    parameter: u8,
}

impl Effect {
    /// Makes an effect from a command, from 1 (`A`) to 26 (`Z`), and a parameter.
    pub fn new(command: u8, parameter: u8) -> Option<Effect> {
        (1..=26)
            .contains(&command)
            .then_some(Effect { command, parameter })
    }

    /// Parses a letter and two hexadecimal digits: `A02`.
    pub fn parse(text: &str) -> Option<Effect> {
        let &[letter @ b'A'..=b'Z', high, low] = text.as_bytes() else {
            return None;
        };
        let high = char::from(high).to_digit(16)?;
        let low = char::from(low).to_digit(16)?;
        Some(Effect {
            command: letter - b'A' + 1,
            parameter: u8::try_from(high * 16 + low).ok()?,
        })
    }

    /// Parses a name with decimal parameters: `vibrato(6,3)`. A name without parameters
    /// has no parentheses: `loop-start`.
    ///
    /// The error gives the cause and the correction.
    pub fn parse_named(text: &str) -> Result<Effect, String> {
        let (name, values) = match text.split_once('(') {
            None => (text, Vec::new()),
            Some((name, rest)) => {
                let values = rest.strip_suffix(')').ok_or_else(|| {
                    format!("`{text}` must end with `)`. Do not write spaces in an effect")
                })?;
                (name, values.split(',').collect())
            }
        };
        let &(_, letter, base, parameters) = find(name).ok_or_else(|| {
            format!(
                "`{text}` is not an effect. Write a letter and two hexadecimal digits (`H63`), or a name (`vibrato(6,3)`)"
            )
        })?;
        if values.len() != parameters.len() {
            return Err(format!(
                "`{text}` has the wrong number of parameters. Write `{}`",
                usage(name, parameters)
            ));
        }

        let mut parameter = base;
        for (value, expected) in values.into_iter().zip(parameters) {
            let Parameter { min, max, .. } = *expected;
            let number = value
                .parse::<u8>()
                .ok()
                .filter(|number| (min..=max).contains(number))
                .ok_or_else(|| {
                    format!(
                        "`{value}` is not a whole number from {min} to {max}, for `{}` in `{}`",
                        expected.name,
                        usage(name, parameters)
                    )
                })?;
            parameter |= number << expected.shift;
        }
        Ok(Effect {
            command: letter - b'A' + 1,
            parameter,
        })
    }

    /// Sets the pan of the channel, from 0 (left) to 255 (right).
    pub fn pan(position: u8) -> Option<Effect> {
        Effect::new(b'X' - b'A' + 1, position)
    }

    /// Sets the volume of the channel, from 0 to 64.
    pub fn channel_volume(volume: u8) -> Option<Effect> {
        Effect::new(b'M' - b'A' + 1, volume)
    }

    /// Sets the volume of the song, from 0 to 128.
    pub fn song_volume(volume: u8) -> Option<Effect> {
        Effect::new(b'V' - b'A' + 1, volume)
    }

    /// Makes an arpeggio from two distances in semitones. The limit of each distance is 15.
    pub fn arpeggio(second: u8, third: u8) -> Option<Effect> {
        (second <= 15 && third <= 15).then_some(Effect {
            command: b'J' - b'A' + 1,
            parameter: second << 4 | third,
        })
    }

    /// Tells if the effect changes the full song and not only its channel.
    pub fn is_global(self) -> bool {
        match self.command + b'A' - 1 {
            b'A' | b'B' | b'C' | b'T' | b'V' | b'W' => true,
            b'S' => matches!(self.parameter >> 4, 0x6 | 0xB | 0xE),
            _ => false,
        }
    }

    /// Tells if the effect changes a setting of the channel, which also applies to later notes,
    /// or the previous notes that continue to play.
    pub fn is_channel_setting(self) -> bool {
        match self.command + b'A' - 1 {
            b'M' | b'N' | b'P' | b'X' | b'Z' => true,
            b'S' => matches!(
                self.parameter,
                0x10..=0x1F | 0x30..=0x5F | 0x70..=0x72 | 0x80..=0xAF | 0xF0..=0xFF
            ),
            _ => false,
        }
    }

    /// Tells if the effect starts the event of the cell late.
    pub fn is_delay(self) -> bool {
        self.command == b'S' - b'A' + 1 && self.parameter >> 4 == 0xD
    }

    /// Tells if the text has the form of a named effect. The parameters can be incorrect.
    pub fn is_named(text: &str) -> bool {
        text.contains('(') || find(text).is_some()
    }

    /// The letter, from `A` to `Z`.
    pub fn letter(self) -> char {
        char::from(self.command + b'A' - 1)
    }

    pub fn command(self) -> u8 {
        self.command
    }

    pub fn parameter(self) -> u8 {
        self.parameter
    }
}

/// A decimal parameter of a named effect.
struct Parameter {
    name: &'static str,
    min: u8,
    max: u8,
    /// The position of the lowest bit in the parameter byte.
    shift: u8,
}

/// A parameter in the low bits of the byte.
const fn low(name: &'static str, min: u8, max: u8) -> Parameter {
    Parameter {
        name,
        min,
        max,
        shift: 0,
    }
}

/// A parameter in the first hexadecimal digit of the byte.
const fn high(name: &'static str, min: u8, max: u8) -> Parameter {
    Parameter {
        name,
        min,
        max,
        shift: 4,
    }
}

/// A name, a letter, the fixed bits of the parameter byte, and the parameters.
type Named = (&'static str, u8, u8, &'static [Parameter]);

/// If the value 0 repeats the last parameter in the player, the minimum is 1. Thus the
/// result of a name does not depend on the rows before it. `arpeggio(0,0)` is the exception,
/// because each of its parameters can be 0.
const NAMES: &[Named] = &[
    // Volume
    ("volume-down", b'D', 0x00, &[low("amount", 1, 15)]),
    ("volume-up", b'D', 0x00, &[high("amount", 1, 15)]),
    ("fine-volume-down", b'D', 0xF0, &[low("amount", 1, 14)]),
    ("fine-volume-up", b'D', 0x0F, &[high("amount", 1, 15)]),
    ("tremor", b'I', 0, &[high("on", 1, 15), low("off", 1, 15)]),
    (
        "tremolo",
        b'R',
        0,
        &[high("speed", 1, 15), low("depth", 1, 15)],
    ),
    ("channel-volume", b'M', 0, &[low("volume", 0, 64)]),
    ("channel-volume-down", b'N', 0x00, &[low("amount", 1, 15)]),
    ("channel-volume-up", b'N', 0x00, &[high("amount", 1, 15)]),
    ("song-volume", b'V', 0, &[low("volume", 0, 128)]),
    ("song-volume-down", b'W', 0x00, &[low("amount", 1, 15)]),
    ("song-volume-up", b'W', 0x00, &[high("amount", 1, 15)]),
    // Pitch. From E0, the parameter of `E` and `F` is a fine slide.
    ("pitch-down", b'E', 0, &[low("amount", 1, 223)]),
    ("pitch-up", b'F', 0, &[low("amount", 1, 223)]),
    ("fine-pitch-down", b'E', 0xF0, &[low("amount", 1, 15)]),
    ("fine-pitch-up", b'F', 0xF0, &[low("amount", 1, 15)]),
    ("extra-fine-pitch-down", b'E', 0xE0, &[low("amount", 1, 15)]),
    ("extra-fine-pitch-up", b'F', 0xE0, &[low("amount", 1, 15)]),
    ("glide", b'G', 0, &[low("amount", 1, 255)]),
    (
        "vibrato",
        b'H',
        0,
        &[high("speed", 1, 15), low("depth", 1, 15)],
    ),
    (
        "fine-vibrato",
        b'U',
        0,
        &[high("speed", 1, 15), low("depth", 1, 15)],
    ),
    (
        "arpeggio",
        b'J',
        0,
        &[high("second", 0, 15), low("third", 0, 15)],
    ),
    ("vibrato-volume-down", b'K', 0x00, &[low("amount", 1, 15)]),
    ("vibrato-volume-up", b'K', 0x00, &[high("amount", 1, 15)]),
    ("glide-volume-down", b'L', 0x00, &[low("amount", 1, 15)]),
    ("glide-volume-up", b'L', 0x00, &[high("amount", 1, 15)]),
    // Hits and samples
    ("retrigger", b'Q', 0x00, &[low("ticks", 1, 15)]),
    ("offset", b'O', 0, &[low("blocks", 1, 255)]),
    ("high-offset", b'S', 0xA0, &[low("blocks", 0, 15)]),
    ("cut", b'S', 0xC0, &[low("ticks", 1, 15)]),
    ("delay", b'S', 0xD0, &[low("ticks", 1, 15)]),
    // Pan
    ("pan", b'X', 0, &[low("position", 0, 255)]),
    ("pan-right", b'P', 0x00, &[low("amount", 1, 15)]),
    ("pan-left", b'P', 0x00, &[high("amount", 1, 15)]),
    (
        "panbrello",
        b'Y',
        0,
        &[high("speed", 1, 15), low("depth", 1, 15)],
    ),
    // Time and order
    ("speed", b'A', 0, &[low("ticks", 1, 255)]),
    ("tempo", b'T', 0, &[low("tempo", 32, 255)]),
    ("tempo-down", b'T', 0x00, &[low("amount", 1, 15)]),
    ("tempo-up", b'T', 0x10, &[low("amount", 1, 15)]),
    ("jump", b'B', 0, &[low("entry", 0, 254)]),
    ("next-pattern", b'C', 0, &[low("row", 0, 199)]),
    ("loop-start", b'S', 0xB0, &[]),
    ("loop", b'S', 0xB0, &[low("times", 1, 15)]),
    ("hold-rows", b'S', 0xE0, &[low("rows", 1, 15)]),
    ("hold-ticks", b'S', 0x60, &[low("ticks", 1, 15)]),
    // Songs with instruments
    ("cutoff", b'Z', 0x00, &[low("cutoff", 0, 127)]),
    ("resonance", b'Z', 0x80, &[low("resonance", 0, 15)]),
    ("previous-cut", b'S', 0x70, &[]),
    ("previous-release", b'S', 0x71, &[]),
    ("previous-fade", b'S', 0x72, &[]),
    ("new-note-cut", b'S', 0x73, &[]),
    ("new-note-continue", b'S', 0x74, &[]),
    ("new-note-release", b'S', 0x75, &[]),
    ("new-note-fade", b'S', 0x76, &[]),
    ("volume-envelope-off", b'S', 0x77, &[]),
    ("volume-envelope-on", b'S', 0x78, &[]),
    ("pan-envelope-off", b'S', 0x79, &[]),
    ("pan-envelope-on", b'S', 0x7A, &[]),
    ("tone-envelope-off", b'S', 0x7B, &[]),
    ("tone-envelope-on", b'S', 0x7C, &[]),
];

fn find(name: &str) -> Option<&'static Named> {
    NAMES.iter().find(|(known, ..)| *known == name)
}

/// Shows how to write a named effect: `vibrato(speed,depth)`.
fn usage(name: &str, parameters: &[Parameter]) -> String {
    if parameters.is_empty() {
        return name.to_string();
    }
    let parameters: Vec<&str> = parameters.iter().map(|parameter| parameter.name).collect();
    format!("{name}({})", parameters.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_the_code_of_each_name() {
        let cases = [
            ("volume-down(4)", "D04"),
            ("volume-up(4)", "D40"),
            ("fine-volume-down(14)", "DFE"),
            ("fine-volume-up(15)", "DFF"),
            ("tremor(3,2)", "I32"),
            ("tremolo(8,4)", "R84"),
            ("channel-volume(64)", "M40"),
            ("channel-volume-down(2)", "N02"),
            ("channel-volume-up(2)", "N20"),
            ("song-volume(128)", "V80"),
            ("song-volume-down(1)", "W01"),
            ("song-volume-up(1)", "W10"),
            ("pitch-down(223)", "EDF"),
            ("pitch-up(16)", "F10"),
            ("fine-pitch-down(3)", "EF3"),
            ("fine-pitch-up(3)", "FF3"),
            ("extra-fine-pitch-down(3)", "EE3"),
            ("extra-fine-pitch-up(3)", "FE3"),
            ("glide(255)", "GFF"),
            ("vibrato(6,3)", "H63"),
            ("fine-vibrato(15,15)", "UFF"),
            ("arpeggio(0,12)", "J0C"),
            ("vibrato-volume-down(4)", "K04"),
            ("vibrato-volume-up(4)", "K40"),
            ("glide-volume-down(4)", "L04"),
            ("glide-volume-up(4)", "L40"),
            ("retrigger(3)", "Q03"),
            ("offset(32)", "O20"),
            ("high-offset(1)", "SA1"),
            ("cut(2)", "SC2"),
            ("delay(1)", "SD1"),
            ("pan(255)", "XFF"),
            ("pan-right(4)", "P04"),
            ("pan-left(4)", "P40"),
            ("panbrello(4,8)", "Y48"),
            ("speed(7)", "A07"),
            ("tempo(140)", "T8C"),
            ("tempo-down(5)", "T05"),
            ("tempo-up(5)", "T15"),
            ("jump(1)", "B01"),
            ("next-pattern(16)", "C10"),
            ("loop-start", "SB0"),
            ("loop(3)", "SB3"),
            ("hold-rows(2)", "SE2"),
            ("hold-ticks(2)", "S62"),
            ("cutoff(127)", "Z7F"),
            ("resonance(15)", "Z8F"),
            ("previous-cut", "S70"),
            ("previous-release", "S71"),
            ("previous-fade", "S72"),
            ("new-note-cut", "S73"),
            ("new-note-continue", "S74"),
            ("new-note-release", "S75"),
            ("new-note-fade", "S76"),
            ("volume-envelope-off", "S77"),
            ("volume-envelope-on", "S78"),
            ("pan-envelope-off", "S79"),
            ("pan-envelope-on", "S7A"),
            ("tone-envelope-off", "S7B"),
            ("tone-envelope-on", "S7C"),
        ];
        for (name, code) in cases {
            let expected = Effect::parse(code).unwrap();
            assert_eq!(Effect::parse_named(name), Ok(expected), "{name}");
        }
        assert_eq!(cases.len(), NAMES.len(), "a name has no test case");
    }

    #[test]
    fn knows_the_effects_that_change_the_full_song() {
        for code in [
            "A06", "B01", "C00", "T80", "V40", "W01", "SB2", "SE1", "S61",
        ] {
            assert!(Effect::parse(code).unwrap().is_global(), "{code}");
        }
        for code in [
            "D04", "G10", "H84", "M40", "X80", "Z7F", "SC1", "SD1", "S70",
        ] {
            assert!(!Effect::parse(code).unwrap().is_global(), "{code}");
        }
    }

    #[test]
    fn knows_the_effects_that_change_a_setting_of_the_channel() {
        for code in [
            "M40", "N01", "P10", "X80", "Z7F", "S31", "S70", "S72", "S88", "SA1",
        ] {
            assert!(Effect::parse(code).unwrap().is_channel_setting(), "{code}");
        }
        for code in [
            "D04", "E04", "G10", "H84", "S73", "SC1", "SD1", "SE1", "T80",
        ] {
            assert!(!Effect::parse(code).unwrap().is_channel_setting(), "{code}");
        }
    }

    #[test]
    fn reports_errors_in_a_named_effect() {
        let cases = [
            (
                "vibrato(16,3)",
                "`16` is not a whole number from 1 to 15, for `speed` in `vibrato(speed,depth)`",
            ),
            (
                "vibrato(6,0)",
                "`0` is not a whole number from 1 to 15, for `depth` in `vibrato(speed,depth)`",
            ),
            (
                "tempo(31)",
                "`31` is not a whole number from 32 to 255, for `tempo` in `tempo(tempo)`",
            ),
            (
                "glide(256)",
                "`256` is not a whole number from 1 to 255, for `amount` in `glide(amount)`",
            ),
            (
                "glide()",
                "`` is not a whole number from 1 to 255, for `amount` in `glide(amount)`",
            ),
            (
                "vibrato(6)",
                "`vibrato(6)` has the wrong number of parameters. Write `vibrato(speed,depth)`",
            ),
            (
                "vibrato",
                "`vibrato` has the wrong number of parameters. Write `vibrato(speed,depth)`",
            ),
            (
                "loop-start(1)",
                "`loop-start(1)` has the wrong number of parameters. Write `loop-start`",
            ),
            (
                "vibrato(6,",
                "`vibrato(6,` must end with `)`. Do not write spaces in an effect",
            ),
            (
                "wobble(6,3)",
                "`wobble(6,3)` is not an effect. Write a letter and two hexadecimal digits (`H63`), or a name (`vibrato(6,3)`)",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(Effect::parse_named(text), Err(expected.to_string()));
        }
    }
}
