use std::path::Path;

const SONG: &str =
    "song \"T\"\nsample a \"missing.wav\"\npattern p rows=32 {\na: x .*31\n}\norder p";

#[test]
fn names_the_sample_that_it_cannot_read() {
    let error = modc::compile(SONG, Path::new("no-such-directory")).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("cannot read the sample no-such-directory/missing.wav: "),
        "{error}"
    );
}

#[test]
fn names_the_sample_that_it_cannot_decode() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = SONG.replace("missing.wav", "Cargo.toml");
    let error = modc::compile(&source, directory).unwrap_err().to_string();
    assert!(
        error.contains("Cargo.toml: the file is not a WAV file"),
        "{error}"
    );
}
