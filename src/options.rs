//! The command line options.

use std::path::PathBuf;

use modc::{Differences, Format};

pub const USAGE: &str = "\
usage: modc SONG.modc [-o MODULE] [--strict] [--deny-warnings] [--watch [--play COMMAND]]
       modc MODULE.it [-o SONG.modc] [--deny-warnings]

The second form converts an IT module to source text and WAV files.

  -o MODULE        write the module to this file. The extension `.it`, `.xm` or `.mod`
                   selects the format. The default is SONG.it
  --strict         do not write the module if an effect has a different sound in its format
  --deny-warnings  do not write files if there are warnings
  --watch          compile again after each change to the song or its samples
  --play COMMAND   start COMMAND with the module after each compilation";

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: Format,
    pub differences: Differences,
    /// A song with warnings does not compile.
    pub deny_warnings: bool,
}

/// The command that plays a module. The path of the module is its last argument.
#[derive(Debug, PartialEq, Eq)]
pub struct Player {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Build(Options),
    /// Writes the source text of a module.
    Convert {
        input: PathBuf,
        output: PathBuf,
        deny_warnings: bool,
    },
    Watch {
        options: Options,
        player: Option<Player>,
    },
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (mut input, mut output, mut player) = (None, None, None);
    let (mut watch, mut deny_warnings) = (false, false);
    let mut differences = Differences::Allow;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("`{arg}` has no value\n{USAGE}"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--watch" => watch = true,
            "--strict" => differences = Differences::Refuse,
            "--deny-warnings" => deny_warnings = true,
            "-o" => output = Some(PathBuf::from(value()?)),
            "--play" => player = Some(parse_player(value()?)?),
            other if other.starts_with('-') => {
                return Err(format!("unknown option `{other}`\n{USAGE}"))
            }
            path if input.is_none() => input = Some(PathBuf::from(path)),
            other => {
                return Err(format!(
                    "`{other}` is a second song. Give one song\n{USAGE}"
                ))
            }
        }
    }

    let input = input.ok_or(USAGE)?;
    match Format::from_path(&input) {
        None => {}
        Some(Format::It) => {
            if watch || player.is_some() || differences == Differences::Refuse {
                return Err(format!(
                    "`--strict`, `--watch` and `--play` do not work with the module {}. Remove them",
                    input.display()
                ));
            }
            let output = output.unwrap_or_else(|| input.with_extension("modc"));
            if Format::from_path(&output).is_some() {
                return Err(format!(
                    "modc converts a module only to source text, but {} is the name of a module. Use the extension `.modc`",
                    output.display()
                ));
            }
            return Ok(Command::Convert {
                input,
                output,
                deny_warnings,
            });
        }
        Some(_) => {
            return Err(format!(
                "modc can convert only IT modules to source text. Open {} in OpenMPT and save it as an IT module",
                input.display()
            ))
        }
    }
    let output = output.unwrap_or_else(|| input.with_extension("it"));
    if input == output {
        return Err(format!(
            "the output would replace the source file {}. Use `-o` to give a different name",
            input.display()
        ));
    }
    // A path without an extension, such as `/dev/stdout`, gets the default format.
    let format = match Format::from_path(&output) {
        Some(format) => format,
        None if output.extension().is_none() => Format::It,
        None => {
            return Err(format!(
                "modc cannot write the format of {}. Use the extension `.it`, `.xm` or `.mod`",
                output.display()
            ))
        }
    };
    let options = Options {
        input,
        output,
        format,
        differences,
        deny_warnings,
    };
    match (watch, player) {
        (true, player) => Ok(Command::Watch { options, player }),
        (false, None) => Ok(Command::Build(options)),
        (false, Some(_)) => Err(format!("`--play` works only with `--watch`\n{USAGE}")),
    }
}

/// Divides the command at spaces. There is no shell, so quotes have no effect.
fn parse_player(command: &str) -> Result<Player, String> {
    let mut words = command.split_whitespace().map(str::to_string);
    let program = words
        .next()
        .ok_or("`--play` has an empty command. Write `--play ffplay`")?;
    Ok(Player {
        program,
        args: words.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &[&str]) -> Result<Command, String> {
        parse(&line.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    fn options(input: &str, output: &str) -> Options {
        Options {
            input: input.into(),
            output: output.into(),
            format: Format::It,
            differences: Differences::Allow,
            deny_warnings: false,
        }
    }

    #[test]
    fn parses_commands() {
        let cases: [(&[&str], Command); 12] = [
            (&["a.modc", "--help"], Command::Help),
            (&["a.modc"], Command::Build(options("a.modc", "a.it"))),
            (
                &["-o", "b.it", "a.modc"],
                Command::Build(options("a.modc", "b.it")),
            ),
            (
                &["-o", "b.XM", "a.modc"],
                Command::Build(Options {
                    format: Format::Xm,
                    ..options("a.modc", "b.XM")
                }),
            ),
            (
                &["-o", "b.mod", "a.modc"],
                Command::Build(Options {
                    format: Format::Mod,
                    ..options("a.modc", "b.mod")
                }),
            ),
            (
                &["-o", "/dev/stdout", "a.modc"],
                Command::Build(options("a.modc", "/dev/stdout")),
            ),
            (
                &["a.it"],
                Command::Convert {
                    input: PathBuf::from("a.it"),
                    output: PathBuf::from("a.modc"),
                    deny_warnings: false,
                },
            ),
            (
                &["b/a.IT", "--deny-warnings", "-o", "c.txt"],
                Command::Convert {
                    input: PathBuf::from("b/a.IT"),
                    output: PathBuf::from("c.txt"),
                    deny_warnings: true,
                },
            ),
            (
                &["--strict", "a.modc"],
                Command::Build(Options {
                    differences: Differences::Refuse,
                    ..options("a.modc", "a.it")
                }),
            ),
            (
                &["--deny-warnings", "a.modc"],
                Command::Build(Options {
                    deny_warnings: true,
                    ..options("a.modc", "a.it")
                }),
            ),
            (
                &["--watch", "a.modc"],
                Command::Watch {
                    options: options("a.modc", "a.it"),
                    player: None,
                },
            ),
            (
                &["a.modc", "--watch", "--play", "ffplay  -nodisp"],
                Command::Watch {
                    options: options("a.modc", "a.it"),
                    player: Some(Player {
                        program: "ffplay".to_string(),
                        args: vec!["-nodisp".to_string()],
                    }),
                },
            ),
        ];
        for (line, expected) in cases {
            assert_eq!(parse_line(line), Ok(expected), "{line:?}");
        }
    }

    #[test]
    fn rejects_bad_command_lines() {
        let cases: [(&[&str], &str); 11] = [
            (&[], "usage: modc"),
            (&["a.modc", "-o"], "`-o` has no value"),
            (&["a.modc", "--loud"], "unknown option `--loud`"),
            (&["a.modc", "b.modc"], "`b.modc` is a second song"),
            (
                &["a", "-o", "a"],
                "the output would replace the source file a.",
            ),
            (
                &["a.it", "--strict"],
                "`--strict`, `--watch` and `--play` do not work with the module a.it",
            ),
            (
                &["a.it", "-o", "a.xm"],
                "modc converts a module only to source text",
            ),
            (&["a.xm"], "modc can convert only IT modules to source text"),
            (
                &["a.modc", "-o", "a.s3m"],
                "modc cannot write the format of a.s3m",
            ),
            (&["a.modc", "--play", "x"], "`--play` works only with"),
            (
                &["a.modc", "--watch", "--play", " "],
                "`--play` has an empty command",
            ),
        ];
        for (line, expected) in cases {
            let error = parse_line(line).unwrap_err();
            assert!(error.starts_with(expected), "{line:?}: {error}");
        }
    }
}
