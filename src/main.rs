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

/// Compiles the song and shows its warnings.
fn compile(options: &Options) -> Result<Vec<u8>, String> {
    let input = &options.input;
    let source = std::fs::read_to_string(input)
        .map_err(|error| format!("cannot read {}: {error}", input.display()))?;
    let directory = input.parent().unwrap_or(Path::new(""));
    let describe = |error: &modc::Error| match error {
        modc::Error::Syntax { .. } | modc::Error::Unsupported { .. } => {
            format!("{}:{error}", input.display())
        }
        _ => format!("{}: {error}", input.display()),
    };
    let module = modc::compile_as(&source, directory, options.format, options.differences)
        .map_err(|errors| {
            let errors: Vec<String> = errors.iter().map(describe).collect();
            errors.join("\n")
        })?;
    let warnings = modc::warnings_as(&source, options.format).map_err(|error| describe(&error))?;
    for warning in &warnings {
        eprintln!("{}:{warning}", input.display());
    }
    if options.deny_warnings && !warnings.is_empty() {
        return Err(format!(
            "{}: modc did not write the module, because the song has warnings. Correct them, or remove `--deny-warnings`",
            input.display()
        ));
    }
    Ok(module)
}

fn write(options: &Options, module: &[u8]) -> Result<String, String> {
    let output = &options.output;
    std::fs::write(output, module)
        .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
    Ok(format!("{}: {} bytes", output.display(), module.len()))
}
