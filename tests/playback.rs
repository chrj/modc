//! Plays modules with libopenmpt and measures the audio.
//!
//! These tests need the `ffmpeg` command with libopenmpt support, so `cargo test` ignores them.
//! To run them: `cargo test --test playback -- --ignored`.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::Command;

use modc::{Differences, Format};

/// The frames in one second of the audio that ffmpeg makes.
const RATE: usize = 48_000;
/// The frames in one row at the default tempo and speed: 6 ticks of 20 ms.
const ROW: usize = 5_760;
/// The frames in one tick at the default tempo.
const TICK: usize = 960;
/// The frames that libopenmpt adds after the end of the song, to fade out: 0.1 seconds.
const FADE_OUT: usize = 4_800;

/// A WAV file with a sine wave: mono, 16 bits, 8000 Hz.
///
/// The wave has a frequency of 500 Hz when the file plays at its recorded speed.
fn sine(cycles: u32) -> Vec<u8> {
    let frames: Vec<u8> = (0..cycles * 16)
        .map(|frame| (20_000.0 * (TAU * f64::from(frame) / 16.0).sin()) as i16)
        .flat_map(i16::to_le_bytes)
        .collect();
    let size = frames.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(frames);
    wav
}

/// Makes an empty directory that contains only the sample `a.wav`.
fn directory(test: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("playback")
        .join(test);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), sine(10)).unwrap();
    directory
}

/// Compiles a song to an IT module and gives its audio, from -1 to 1.
fn play(directory: &Path, song: &str) -> Vec<f64> {
    play_as(directory, song, Format::It)
}

fn play_as(directory: &Path, song: &str, format: Format) -> Vec<f64> {
    let module = directory.join(format!("song.{format:?}"));
    let bytes = modc::compile_as(song, directory, format, Differences::Allow)
        .unwrap_or_else(|errors| panic!("{errors:?}\n{song}"));
    std::fs::write(&module, bytes).unwrap();
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-f", "libopenmpt", "-i"])
        .arg(&module)
        .args(["-ac", "1", "-ar", "48000", "-f", "s16le", "-"])
        .output()
        .expect("cannot run `ffmpeg`. Install ffmpeg with libopenmpt support");
    assert!(
        output.status.success(),
        "ffmpeg cannot play {}. Make sure that it has libopenmpt support: {}",
        module.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    output
        .stdout
        .as_chunks()
        .0
        .iter()
        .map(|bytes| f64::from(i16::from_le_bytes(*bytes)) / 32_768.0)
        .collect()
}

/// A song with one pattern of 32 rows. The sample `s` continues until the song stops it.
fn song(options: &str, tracks: &str) -> String {
    format!(
        "song \"T\"\nsample s \"a.wav\" loop=all {options}\npattern p rows=32 {{\n{tracks}\n}}\norder p"
    )
}

/// The second half of a row. The start of a row can contain the end of the previous note.
fn row(audio: &[f64], row: usize) -> &[f64] {
    &audio[row * ROW + ROW / 2..(row + 1) * ROW]
}

/// The full ticks of the audio.
fn ticks(audio: &[f64]) -> impl Iterator<Item = &[f64; TICK]> {
    audio.as_chunks().0.iter()
}

fn peak(audio: &[f64]) -> f64 {
    audio.iter().fold(0.0, |peak, value| value.abs().max(peak))
}

/// The mean of the squares of the values.
fn energy(audio: &[f64]) -> f64 {
    audio.iter().map(|value| value * value).sum::<f64>() / audio.len() as f64
}

/// The frequency in Hz, from the time between the first and the last start of a cycle.
fn frequency(audio: &[f64]) -> f64 {
    let starts: Vec<f64> = audio
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(frame, pair)| frame as f64 + pair[0] / (pair[0] - pair[1]))
        .collect();
    assert!(starts.len() > 1, "the audio has no tone");
    let frames = starts[starts.len() - 1] - starts[0];
    (starts.len() - 1) as f64 * RATE as f64 / frames
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn the_duration_agrees_with_the_rows_the_tempo_and_the_speed() {
    let directory = directory("duration");
    let cases = [
        // 32 rows of 6 ticks. A tick is 2.5 seconds divided by the tempo.
        ("", "order p", 3.84),
        ("", "order p*2", 7.68),
        ("speed=3", "order p", 1.92),
        ("tempo=150", "order p", 3.2),
        ("tempo=150 speed=4", "order p*3", 6.4),
    ];
    for (options, order, seconds) in cases {
        let song = song("", "s: x ^^ .*30")
            .replace("song \"T\"", &format!("song \"T\" {options}"))
            .replace("order p", order);
        let frames = play(&directory, &song).len() - FADE_OUT;
        let duration = frames as f64 / RATE as f64;
        assert!(
            (duration - seconds).abs() < 0.01,
            "{options} {order}: {duration} s, expected {seconds} s"
        );
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_note_has_the_correct_pitch() {
    let directory = directory("pitch");
    let cases = [
        // The default root note is C-5.
        ("", "C-5", 500.0),
        ("", "C-4", 250.0),
        ("", "A-5", 840.9),
        ("root=C-4", "C-4", 500.0),
        ("root=C-4", "C-5", 1000.0),
        ("root=A-4", "C-5", 594.6),
        ("root=C-6", "C-5", 250.0),
    ];
    for (options, note, expected) in cases {
        // A song with instruments gets the pitch from a different part of the module.
        for (instrument, sound) in [("", "s"), ("\ninstrument i s", "i")] {
            let song = song(
                &format!("{options}{instrument}"),
                &format!("{sound}: {note} .*31"),
            );
            let frequency = frequency(row(&play(&directory, &song), 1));
            // A semitone is a change of 6%.
            assert!(
                (frequency / expected - 1.0).abs() < 0.005,
                "{note} {options} {sound}: {frequency} Hz, expected {expected} Hz"
            );
        }
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn there_is_silence_after_a_note_cut() {
    let directory = directory("cut");
    let audio = play(&directory, &song("", "s: x .*7 ^^ .*23"));
    for index in 0..8 {
        assert!(peak(row(&audio, index)) > 0.1, "silence in row {index}");
    }
    for index in 8..32 {
        let peak = peak(row(&audio, index));
        assert!(peak < 0.001, "a peak of {peak} in row {index}");
    }
}

/// The number of notes, 1 or 2, that play at the end. The instrument `i` plays two notes.
fn notes_at_the_end(directory: &Path, instrument: &str, cells: &str) -> usize {
    let song = format!(
        "song \"T\"\nsample a \"a.wav\" loop=all volume=20\nsample b \"a.wav\" loop=all volume=20\ninstrument i {instrument} new-note=continue\npattern p rows=32 {{\ni: {cells}\n}}\norder p"
    );
    let audio = play(directory, &song);
    // Two equal waves have 4 times the energy of one wave. Two different waves have 2 times.
    if energy(row(&audio, 31)) > 1.5 * energy(row(&audio, 1)) {
        2
    } else {
        1
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_new_note_stops_only_its_duplicates() {
    let directory = directory("duplicates");
    let same = "C-5 .*7 C-5 .*23";
    let different = "C-5 .*7 C-6 .*23";
    let cases = [
        ("a", same, 2),
        ("a duplicate=note", same, 1),
        ("a duplicate=note", different, 2),
        ("a duplicate=sample", different, 1),
        ("a:..B-5 b:C-6.. duplicate=sample", different, 2),
        ("a:..B-5 b:C-6.. duplicate=instrument", different, 1),
    ];
    for (instrument, cells, expected) in cases {
        let notes = notes_at_the_end(&directory, instrument, cells);
        assert_eq!(notes, expected, "{instrument}: {cells}");
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn each_action_for_duplicates_has_a_different_result() {
    let directory = directory("duplicate-actions");
    // The number of notes for `cut`, `release` and `fade`.
    let cases = [
        // Without a fade-out, only `cut` stops the duplicate.
        ("fade=0", [1, 2, 2]),
        // The envelope ends the duplicate only after its release.
        ("fade=0 volume-envelope=0:64:sustain,6:0", [1, 1, 2]),
        // The fade-out starts immediately with `fade`, but only after 200 ticks with `release`.
        ("volume-envelope=0:64:sustain,200:64", [1, 2, 1]),
    ];
    for (options, expected) in cases {
        let notes = ["cut", "release", "fade"].map(|action| {
            let instrument = format!("a duplicate=note duplicate-action={action} {options}");
            notes_at_the_end(&directory, &instrument, "C-5 .*7 C-5 .*23")
        });
        assert_eq!(notes, expected, "{options}");
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_warning_for_an_endless_note_agrees_with_the_audio() {
    let directory = directory("warning");
    let cases = [
        ("s: x .*31", true),
        ("s: x ^^ .*30", false),
        // A cut on a tick that the row does not have.
        ("s: x ^^/SD6 .*30", true),
        // A cut in the second half of the last row.
        ("s: x .*30 ./SC4", false),
        ("s: x D04*4 .*27", false),
        // A glide to a note sets the volume of the sample again.
        ("s: x D04*2 E-5/G10 .*28", true),
        ("s: x N01 .*30", true),
        ("s: M00 x .*30", false),
        ("s: .*2 x .*29\ns: W04 W00*31", false),
    ];
    for (tracks, continues) in cases {
        let song = song("", tracks);
        let audio = play(&directory, &song);
        // A note that continues is audible in the fade-out. The first 10 ms can contain the end of
        // a note that stops in the last row.
        let is_audible = peak(&audio[32 * ROW + 480..]) > 0.001;
        let has_warning = !modc::warnings(&song).unwrap().is_empty();
        assert_eq!(
            (is_audible, has_warning),
            (continues, continues),
            "{tracks}: (is audible, has a warning)"
        );
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn xm_and_mod_modules_play_the_same_as_an_it_module() {
    let directory = directory("formats");
    std::fs::write(directory.join("long.wav"), sine(1000)).unwrap();
    let cases = [
        "s: C-5 A-5 C-6 A-3 C-5:20 . ^^ .*25",
        "s: x/D04 D00 D0F . x:20/D40 DF0 DF4 D3F .*24",
        "s: x/E08 F04 F00 EF4 FE8 . x/F20 .*25",
        "s: C-5 . G-5/G08 G00 G00 . C-6/G20 L04 .*24",
        "s: x ^^ :40 G-5/G08 . . x/SC2 :40 .*24",
        "s: x x/SD2 ^^/SD3 x/SC0 x/J47 J00 J37 .*25",
        "s: x/V40 W04 W40 . x/A03 . x/T80 .*25",
        "s: x/SB0 ^^ x:20 SB2 x/SE2 ^^ .*26",
        "p: x/X20 P02 P00 . C-6/S8C . x .*25",
        // Envelopes, with a release and a fade-out.
        "i: x .*4 == .*4 C-6 .*3 == .*17",
        "l: x .*6 == .*8 G-5 .*15",
        "n: x . . == . . x:30 ^^ .*24",
        "i: C-5 . . G-5/G08 G00 G00 .*3 == .*22",
        // Jumps and loops
        "s: C-5 C00 ^^ .*29\n}\npattern q rows=32 {\ns: E-5/G08 .*5 :20 .*25",
        "s: C-5 ^^ .*29 C04\n}\npattern q rows=32 {\ns: C-5 .*3 E-5/G08 .*27",
        "s: C-5/SB0 E-5/G10 . ^^ SB2 .*27\n}\npattern q rows=32 {\ns: x .*31",
    ];
    for tracks in cases {
        let song = format!(
            "song \"T\"\n\
             sample s \"a.wav\" loop=all volume=40\n\
             sample p \"a.wav\" loop=all volume=40 pan=20\n\
             instrument i s volume=40 volume-envelope=0:20,5:64:sustain,30:10 fade=64\n\
             instrument l s volume-envelope=0:64:loop,6:20:sustain,12:64:loop fade=32\n\
             instrument n s fade=100\n\
             pattern p rows=32 {{\n{tracks}\n}}\norder p{}",
            if tracks.contains("pattern q") {
                " q"
            } else {
                ""
            }
        );
        assert_same_audio(&directory, &song, Format::Xm);
    }

    let cases = [
        "s: C-5 E-5 C-6 G-4 C-5:20 . ^^ .*57",
        "s: x/D04 D00 . x:20 D40 DF4 D3F .*57",
        "s: x/EF4 FF4 FE8 . x x/SC2 :40 .*57",
        "s: x x/SD2 ^^/SD3 x/SC0 x/J47 J00 J37 .*57",
        "s: x/SE2 ^^ x/A03 . x/T96 .*59",
        "s: x ^^ x:20 ^^ .*60\ns: SB0 . SB1 . SB0 . . SB2 .*56",
        "s: :10 .*2 ^^ SB0 C-5 . SB2 .*56",
        "s: C-5 SB0 E-5 . G-5 . SB1 .*57\ns: . . SB0 . SB2 .*59",
        "e: x .*5 x/Q03 .*5 x/O04 .*51",
        // Jumps
        "s: C-5 C00 ^^ .*61\n}\npattern q rows=64 {\ns: .*6 :20 .*57",
        "s: C-5 ^^ .*61 C04\n}\npattern q rows=40 {\ns: C-5 .*3 E-5/G08 .*35",
    ];
    for tracks in cases {
        let song = format!(
            "song \"T\"\n\
             sample s \"a.wav\" loop=all volume=40\n\
             sample e \"long.wav\"\n\
             pattern p rows=64 {{\n{tracks}\n}}\norder p{}",
            if tracks.contains("pattern q") {
                " q"
            } else {
                ""
            }
        );
        assert_same_audio(&directory, &song, Format::Mod);
    }
}

/// Compares the volume and the pitch of each tick with the IT module.
fn assert_same_audio(directory: &Path, song: &str, format: Format) {
    let it = play_as(directory, song, Format::It);
    let other = play_as(directory, song, format);
    // In MOD, a change of the tempo starts one tick later.
    assert!(
        it.len().abs_diff(other.len()) < TICK / 4,
        "{format:?}: {song}: the lengths are {} and {}",
        it.len(),
        other.len()
    );
    // The two formats have a different total volume. The start of a tick can contain a click.
    let loudest = |audio| {
        ticks(audio)
            .map(|tick| peak(&tick[TICK / 4..]))
            .fold(0.0, f64::max)
    };
    let scale = loudest(&it) / loudest(&other);
    for (tick, (it, other)) in ticks(&it).zip(ticks(&other)).enumerate() {
        // The start of a tick can contain the end of the previous tick.
        let (it, other) = (&it[TICK / 4..], &other[TICK / 4..]);
        let volumes = (peak(it), peak(other) * scale);
        assert!(
            (volumes.0 - volumes.1).abs() < 0.03,
            "{song}: the volumes at tick {tick} in IT and {format:?} are {volumes:?}"
        );
        if volumes.0 > 0.05 {
            let pitches = (frequency(it), frequency(other));
            assert!(
                (pitches.0 / pitches.1 - 1.0).abs() < 0.01,
                "{song}: the pitches at tick {tick} in IT and {format:?} are {pitches:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_slide_in_a_mod_module_ends_at_the_same_pitch_as_in_an_it_module() {
    let directory = directory("slides");
    // The track, and a row after the slide.
    let cases = [
        ("s: C-5/E08 E00*3 .*60", 5),
        ("s: C-5/F08 F04 F00*2 .*60", 5),
        ("s: C-6/E10 E00*2 F10 .*60", 5),
        ("s: C-5 G-5/G08 G00*4 .*58", 8),
        ("s: C-6 C-5/G10 G00*2 L01*6 .*54", 11),
        // The slide continues in the next pattern.
        (
            "s: C-5 E08 E00*2 .*60\n}\npattern q rows=64 {\ns: E08 .*63",
            66,
        ),
    ];
    for (track, last) in cases {
        let mut song = song("", track).replace("rows=32", "rows=64");
        if track.contains("pattern q") {
            song.push_str(" q");
        }
        let [it, other] = [Format::It, Format::Mod]
            .map(|format| frequency(row(&play_as(&directory, &song, format), last)));
        // 2% is 1/3 semitone.
        assert!(
            (it / other - 1.0).abs() < 0.02,
            "{track}: the pitch is {it} Hz in IT and {other} Hz in MOD"
        );
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_track_stops_the_note_of_a_different_track_on_its_channel() {
    let directory = directory("numbered");
    // The options of the first instrument, the tracks, and the rows with sound.
    let cases = [
        // The second sound is silent after its first row.
        (
            "",
            "a channel=3: C-5 .*31\nb channel=3: .*4 C-5/SC1 .*27",
            4,
        ),
        (
            "",
            "a channel=3: C-5 .*31\nb channel=4: .*4 C-5/SC1 .*27",
            32,
        ),
        (
            "new-note=continue",
            "a channel=3: C-5 .*31\nb channel=3: .*4 C-5/SC1 .*27",
            32,
        ),
        ("", "a channel=3: C-5 .*31\nb channel=3: .*7 ^^ .*24", 7),
        ("", "a channel=3: C-5 .*31\nb channel=3: .*7 :0 .*24", 7),
        // The two tracks share the memory of the effects: 20 in each row.
        (
            "",
            "a channel=3: C-5 D04 .*30\nb channel=3: .*2 D00*3 .*27",
            4,
        ),
    ];
    for (options, tracks, expected) in cases {
        let song = song("", tracks).replace(
            "pattern",
            &format!("instrument a s {options}\ninstrument b s\npattern"),
        );
        let audio = play(&directory, &song);
        let sounds = (0..32).filter(|&index| peak(row(&audio, index)) > 0.02);
        assert_eq!(sounds.count(), expected, "{options} {tracks}");
    }
}

#[test]
#[ignore = "needs ffmpeg with libopenmpt"]
fn a_converted_module_plays_the_same() {
    let directory = directory("converted");
    std::fs::create_dir_all(directory.join("samples")).unwrap();
    let cases = [
        ("root=A-4 pan=9", "s: C-5 .*7 E-5:20/H84 H00*7 ^^ .*15"),
        ("", "s: C-5/D02 .*7 C-6/G10 G00*7 .*8 D04*8\ns: .*8 E-4 .*23"),
        (
            "\ninstrument i s volume-envelope=0:64,20:20:sustain,60:0 fade=40 new-note=release",
            "i channel=3: C-5 .*7 E-5 .*7 == .*15\ns channel=3: .*24 C-4 .*7",
        ),
        (
            "\ninstrument i s:..B-4 s:C-5.. filter-envelope=0:64,30:10 cutoff=90 resonance=60 fade=0",
            "i: C-4 .*7 C-5 .*7 X20 .*15",
        ),
    ];
    for (options, tracks) in cases {
        let song = song(options, tracks);
        let module = modc::compile(&song, &directory).unwrap();
        let converted = modc::convert(&module, Path::new("samples")).unwrap();
        for (path, bytes) in &converted.samples {
            std::fs::write(directory.join(path), bytes).unwrap();
        }
        let first = play(&directory, &song);
        let second = play(&directory, &converted.source);
        assert!(peak(&first) > 0.05, "{song}");
        assert!(first == second, "{song}\n{}", converted.source);
    }
}
