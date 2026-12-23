use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: modc SONG.modc [-o MODULE.it]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (input, output) = match args[..] {
        ["-h" | "--help"] => return Ok(USAGE.to_string()),
        [input] if !input.starts_with('-') => {
            (PathBuf::from(input), Path::new(input).with_extension("it"))
        }
        [input, "-o", output] | ["-o", output, input] => {
            (PathBuf::from(input), PathBuf::from(output))
        }
        _ => return Err(USAGE.to_string()),
    };
    if input == output {
        return Err(format!(
            "the output would replace the source file {}. Use `-o` to give a different name",
            input.display()
        ));
    }

    let source = std::fs::read_to_string(&input)
        .map_err(|error| format!("cannot read {}: {error}", input.display()))?;
    let directory = input.parent().unwrap_or(Path::new(""));
    let module = modc::compile(&source, directory).map_err(|error| match error {
        error @ modc::Error::Syntax { .. } => format!("{}:{error}", input.display()),
        error => format!("{}: {error}", input.display()),
    })?;
    std::fs::write(&output, &module)
        .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
    Ok(format!("{}: {} bytes", output.display(), module.len()))
}
