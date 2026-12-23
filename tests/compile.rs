use std::path::Path;

use modc::Error;

const SONG: &str = "song \"T\"\nsample a \"a.wav\"\npattern p rows=32 {\na: x .*31\n}\norder p";

/// A WAV file with four frames of silence: mono, 16 bits, 8000 Hz.
const WAV: &[u8] = b"RIFF\x2C\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data\x08\0\0\0\0\0\0\0\0\0\0\0";

/// Compiles a song in a directory of its own, with `sample` as the file `a.wav`.
fn compile(test: &str, song: &str, sample: &[u8]) -> Result<Vec<u8>, Error> {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), sample).unwrap();
    modc::compile(song, &directory)
}

#[test]
fn makes_a_module() {
    let module = compile("makes_a_module", SONG, WAV).unwrap();
    assert!(module.starts_with(b"IMPMT\0"));
}

#[test]
fn gives_the_position_of_a_syntax_error() {
    let error = modc::compile("song \"T\"\nmelody", Path::new("")).unwrap_err();
    assert!(
        matches!(
            error,
            Error::Syntax {
                line: 2,
                column: 1,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(error
        .to_string()
        .starts_with("2:1: unknown declaration `melody`"));
}

#[test]
fn names_the_sample_that_it_cannot_read() {
    let error = modc::compile(SONG, Path::new("no-such-directory")).unwrap_err();
    assert!(matches!(error, Error::ReadSample { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .starts_with("cannot read the sample no-such-directory/a.wav: "),
        "{error}"
    );
}

#[test]
fn names_the_sample_that_it_cannot_decode() {
    let error = compile("cannot_decode", SONG, b"OggS").unwrap_err();
    assert!(matches!(error, Error::DecodeSample { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .ends_with("a.wav: the file is not a WAV file. Convert it to WAV"),
        "{error}"
    );
}

#[test]
fn reports_a_limit_of_the_format() {
    let song = SONG.replace("a: x .*31\n", &"a: x .*31\n".repeat(65));
    let error = compile("format_limit", &song, WAV).unwrap_err();
    assert!(matches!(error, Error::Module { .. }), "{error:?}");
    assert_eq!(
        error.to_string(),
        "the song uses 65 channels, but the IT format has a limit of 64"
    );
}
