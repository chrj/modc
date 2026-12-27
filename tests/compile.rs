use std::path::Path;

use modc::{Differences, Error, Format};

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

#[test]
fn gives_the_position_of_a_warning() {
    let song = SONG.replace("sample a \"a.wav\"", "sample a \"a.wav\" loop=all");
    let warnings = modc::warnings(&song).unwrap();
    assert_eq!((warnings[0].line, warnings[0].column), (4, 4));
    assert_eq!(
        warnings[0].to_string(),
        "4:4: warning: the note `C-5` continues after the end of the song. Stop it with `^^`"
    );
    assert_eq!(modc::warnings(SONG).unwrap(), []);
}

#[test]
fn gives_all_syntax_errors() {
    let song = "song T\nsample a \"a.wav\" pan=99\npattern p rows=32 {\na: H-3\na: x .*31\na: x\n}";
    let errors: Vec<String> = modc::syntax_errors(song)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        errors,
        [
            "1:6: expected text in quotes, found `T`",
            "2:18: `99` is not a whole number from 0 to 64",
            "4:4: unknown cell `H-3`. Use a note (`C-5`), a chord (`C-5maj`), `x`, `o`, `^^`, `==`, `.`, an effect (`A02` or `speed(2)`), or the name of a phrase",
            "6:1: the track has 1 rows, but the pattern `p` has 32",
            "7:2: the file has no `order` line. Add `order` and pattern names",
        ]
    );
    let first = modc::compile(song, Path::new("")).unwrap_err();
    assert_eq!(first.to_string(), errors[0]);
    assert!(modc::syntax_errors(SONG).is_empty());
}

#[test]
fn shows_errors_and_warnings_and_can_refuse_warnings() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("warnings");
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), WAV).unwrap();
    let run = |song: &str, options: &[&str]| {
        std::fs::write(directory.join("s.modc"), song).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_modc"))
            .args(options)
            .arg("s.modc")
            .current_dir(&directory)
            .output()
            .unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        (output.status.success(), errors)
    };
    let module = directory.join("s.it");
    let bad = SONG.replace("order p", "pattern q {\n}\norder p");
    let warning = "s.modc:6:1: warning: the `order` line does not contain the pattern `q`. Add the pattern to the line, or remove it\n";

    let (success, errors) = run(&bad, &["--deny-warnings"]);
    assert!(!success);
    assert_eq!(
        errors,
        format!("{warning}s.modc: modc did not write the module, because the song has warnings. Correct them, or remove `--deny-warnings`\n")
    );
    assert!(!module.exists());

    let (success, errors) = run("song T\nmelody", &[]);
    assert!(!success);
    let positions: Vec<&str> = errors.lines().map(|line| &line[..11]).collect();
    assert_eq!(positions, ["s.modc:1:6:", "s.modc:2:1:"]);

    assert_eq!(run(&bad, &[]), (true, warning.to_string()));
    assert!(module.exists());
    assert_eq!(run(SONG, &["--deny-warnings"]), (true, String::new()));
}

#[test]
fn makes_a_module_for_each_format() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("formats");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), WAV).unwrap();
    let cases: [(&str, &[u8]); 3] = [
        ("s.it", b"IMPM"),
        ("s.xm", b"Extended Module: "),
        ("s.MOD", b"T\0\0\0"),
    ];
    for (name, start) in cases {
        let format = Format::from_path(Path::new(name)).unwrap();
        let module = modc::compile_as(SONG, &directory, format, Differences::Allow).unwrap();
        assert!(module.starts_with(start), "{name}");
    }
    assert_eq!(Format::from_path(Path::new("s.s3m")), None);
}

#[test]
fn shows_all_the_parts_that_a_format_cannot_contain() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("unsupported");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), WAV).unwrap();
    let song = SONG.replace("a: x .*31", "a: x/M20 . Z40 .*29");
    std::fs::write(directory.join("s.modc"), &song).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_modc"))
        .args(["s.modc", "-o", "s.xm"])
        .current_dir(&directory)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        concat!(
            "s.modc:4:4: XM has no equivalent for the effect `M20`. Remove it, or write an IT module\n",
            "s.modc:4:12: XM has no equivalent for the effect `Z40`. Remove it, or write an IT module\n",
        )
    );
    assert!(!directory.join("s.xm").exists());

    let errors = modc::compile_as(&song, &directory, Format::Xm, Differences::Allow).unwrap_err();
    assert!(matches!(
        errors[..],
        [
            Error::Unsupported {
                line: 4,
                column: 4,
                ..
            },
            Error::Unsupported {
                line: 4,
                column: 12,
                ..
            }
        ]
    ));
}

#[test]
fn warns_of_different_sounds_and_can_refuse_them() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("strict");
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), WAV).unwrap();
    let song = SONG.replace("a: x .*31", "a: x/H84 .*31");
    std::fs::write(directory.join("s.modc"), song).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_modc"))
            .args(args)
            .current_dir(&directory)
            .output()
            .unwrap()
    };
    let refused = run(&["s.modc", "-o", "s.xm", "--strict"]);
    assert!(!refused.status.success());
    let errors = String::from_utf8(refused.stderr).unwrap();
    assert!(
        errors.starts_with("s.modc:4:4: in XM, the vibrato is slower"),
        "{errors}"
    );
    assert!(!directory.join("s.xm").exists());

    let allowed = run(&["s.modc", "-o", "s.xm"]);
    assert!(allowed.status.success());
    assert!(directory.join("s.xm").exists());
    let warnings = String::from_utf8(allowed.stderr).unwrap();
    assert!(
        warnings.starts_with("s.modc:4:4: warning: in XM, the vibrato is slower"),
        "{warnings}"
    );
    assert!(!run(&["s.modc", "-o", "s.xm", "--deny-warnings"])
        .status
        .success());

    // An IT module has no differences.
    let it = run(&["s.modc", "--strict"]);
    assert!(it.status.success());
    assert_eq!(it.stderr, b"");
}

#[test]
fn only_an_it_module_can_have_channel_numbers() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("numbered");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("a.wav"), WAV).unwrap();
    // XM has a limit of 32 channels, but the option is the cause of the error.
    let song = SONG.replace("a: x", "a channel=64: x");
    let compile = |format| modc::compile_as(&song, &directory, format, Differences::Allow);
    assert!(compile(Format::It).is_ok());
    for (format, name) in [(Format::Xm, "XM"), (Format::Mod, "MOD")] {
        let errors = compile(format).unwrap_err();
        let errors: Vec<String> = errors.iter().map(Error::to_string).collect();
        assert_eq!(
            errors,
            [format!(
                "4:1: modc cannot write the track option `channel` to {name}. Remove it, or write an IT module"
            )]
        );
    }
}

/// A song that uses most of the language, with the text that modc writes for its module.
const CONVERTED: &str = "\
song \"T\" tempo=140

sample a \"s-samples/01-a.wav\" volume=30 pan=9 root=D-4
sample b \"s-samples/02-b.wav\" loop=1..4

instrument pad a:..B-4 b:C-5.. volume=50 volume-envelope=0:64,9:20:sustain,30:0 fade=30 new-note=release

pattern p0 rows=32 {
  b channel=1: C-5     .       .       .       | E-5:20  .       .       .
               .       .       .       .       | G-5/H84 .       ^^      .
               .*16
  a channel=1: .   .   D-4 .   | .   .   .   .   | .   .   .   .   | .   .   .   .
               .*16
  b channel=2: .*16
               C-6 .   .   .   | .   .   .   .   | .   .   .   .   | .   .   .   .
  pad:         C-4 .   .   .   | .   .   .   .   | C-5 .   .   .   | .   .   .   ==
               .*16
}

pattern p1 rows=33 {
  pad: .*32
       D05
}

order p0*2 p1 p0
";

#[test]
fn converts_a_module_to_the_same_text() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("convert");
    std::fs::create_dir_all(directory.join("s-samples")).unwrap();
    for name in ["01-a.wav", "02-b.wav"] {
        std::fs::write(directory.join("s-samples").join(name), WAV).unwrap();
    }
    let module = modc::compile(CONVERTED, &directory).unwrap();
    let converted = modc::convert(&module, Path::new("s-samples")).unwrap();
    // The sample rate contains the root note.
    assert_eq!(converted.source, CONVERTED.replace(" root=D-4", ""));
    assert_eq!(converted.warnings, [""; 0]);
    let names: Vec<_> = converted.samples.iter().map(|(path, _)| path).collect();
    assert_eq!(
        names,
        [
            Path::new("s-samples/01-a.wav"),
            Path::new("s-samples/02-b.wav")
        ]
    );
}

#[test]
fn refuses_to_convert_a_file_that_is_not_a_module() {
    let error = modc::convert(b"RIFF", Path::new("")).unwrap_err();
    assert!(matches!(error, Error::ReadModule { .. }), "{error:?}");
    assert_eq!(
        error.to_string(),
        "the file is not an IT module. Open it in OpenMPT and save it as an IT module"
    );
}

#[test]
fn writes_the_text_and_the_samples_but_does_not_replace_files() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("convert_command");
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let module = compile("convert_command", SONG, WAV).unwrap();
    std::fs::write(directory.join("m.it"), &module).unwrap();
    let run = |arguments: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_modc"))
            .args(arguments)
            .current_dir(&directory)
            .output()
            .unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        (output.status.success(), errors)
    };
    let read = |name: &str| std::fs::read(directory.join(name));

    assert_eq!(run(&["m.it"]), (true, String::new()));
    let source = String::from_utf8(read("m.modc").unwrap()).unwrap();
    assert!(
        source.contains("sample a \"m-samples/01-a.wav\"\n"),
        "{source}"
    );
    assert_eq!(run(&["m.modc", "-o", "again.it"]), (true, String::new()));
    assert_eq!(read("again.it").unwrap(), module);

    let refused = |name: &str| {
        let error = format!("the file {name} already exists, and modc does not replace it. Use `-o` to give a different name\n");
        (false, error)
    };
    assert_eq!(run(&["m.it"]), refused("m-samples/01-a.wav"));
    std::fs::remove_dir_all(directory.join("m-samples")).unwrap();
    std::fs::write(directory.join("m.modc"), "my text").unwrap();
    assert_eq!(run(&["m.it"]), refused("m.modc"));
    assert_eq!(read("m.modc").unwrap(), b"my text");
    assert!(!directory.join("m-samples").exists());

    // The module has a different mixing volume.
    let mut loud = module.clone();
    loud[49] = 100;
    std::fs::write(directory.join("loud.it"), &loud).unwrap();
    let (success, errors) = run(&["loud.it", "--deny-warnings"]);
    assert!(!success);
    assert!(
        errors.starts_with("loud.it: warning: module: the module has a different mixing volume"),
        "{errors}"
    );
    assert!(!directory.join("loud.modc").exists());
    assert!(run(&["loud.it"]).0);
    assert!(directory.join("loud.modc").exists());
}
