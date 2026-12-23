mod options;
mod watch;

use std::path::Path;
use std::process::ExitCode;

use options::{Command, Options, USAGE};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = options::parse(&args).and_then(|command| match command {
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Command::Build(options) => build(&options).map(|message| println!("{message}")),
        Command::Watch { options, player } => watch::run(&options, player.as_ref()),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn build(options: &Options) -> Result<String, String> {
    write(options, &compile(options)?)
}

fn compile(options: &Options) -> Result<Vec<u8>, String> {
    let input = &options.input;
    let source = std::fs::read_to_string(input)
        .map_err(|error| format!("cannot read {}: {error}", input.display()))?;
    let directory = input.parent().unwrap_or(Path::new(""));
    modc::compile(&source, directory).map_err(|error| match error {
        error @ modc::Error::Syntax { .. } => format!("{}:{error}", input.display()),
        error => format!("{}: {error}", input.display()),
    })
}

fn write(options: &Options, module: &[u8]) -> Result<String, String> {
    let output = &options.output;
    std::fs::write(output, module)
        .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
    Ok(format!("{}: {} bytes", output.display(), module.len()))
}
