//! The command line options.

use std::path::PathBuf;

use modc::{Differences, Format};

pub const USAGE: &str = "\
usage: modc SONG.modc [-o MODULE] [--strict] [--deny-warnings] [--watch [--play COMMAND]]

  -o MODULE        write the module to this file. The extension `.it`, `.xm` or `.mod`
                   selects the format. The default is SONG.it
  --strict         do not write the module if an effect has a different sound in its format
  --deny-warnings  do not write the module if the song has warnings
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
        let cases: [(&[&str], Command); 10] = [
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
        let cases: [(&[&str], &str); 8] = [
            (&[], "usage: modc"),
            (&["a.modc", "-o"], "`-o` has no value"),
            (&["a.modc", "--loud"], "unknown option `--loud`"),
            (&["a.modc", "b.modc"], "`b.modc` is a second song"),
            (&["a.it"], "the output would replace the source file a.it"),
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
