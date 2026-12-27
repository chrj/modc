mod options;
mod watch;

use std::io::Write;
use std::path::{Path, PathBuf};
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
        Command::Convert {
            input,
            output,
            deny_warnings,
        } => convert(&input, &output, deny_warnings).map(|message| println!("{message}")),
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

/// Writes the source text and the samples of a module. This function does not replace a file.
fn convert(input: &Path, output: &Path, deny_warnings: bool) -> Result<String, String> {
    let module = std::fs::read(input)
        .map_err(|error| format!("cannot read {}: {error}", input.display()))?;
    let samples = sample_directory(output);
    let converted = modc::convert(&module, &samples)
        .map_err(|error| format!("{}: {error}", input.display()))?;
    for warning in &converted.warnings {
        eprintln!("{}: warning: {warning}", input.display());
    }
    if deny_warnings && !converted.warnings.is_empty() {
        return Err(format!(
            "{}: modc did not write files, because the text is not fully the same as the module. Remove `--deny-warnings` to write them",
            input.display()
        ));
    }

    let directory = output.parent().unwrap_or(Path::new(""));
    let mut files: Vec<(PathBuf, &[u8])> = converted
        .samples
        .iter()
        .map(|(path, bytes)| (directory.join(path), bytes.as_slice()))
        .collect();
    files.push((output.to_path_buf(), converted.source.as_bytes()));
    if let Some((path, _)) = files.iter().find(|(path, _)| path.exists()) {
        return Err(format!(
            "the file {} already exists, and modc does not replace it. Use `-o` to give a different name",
            path.display()
        ));
    }
    if !converted.samples.is_empty() {
        let samples = directory.join(&samples);
        std::fs::create_dir_all(&samples)
            .map_err(|error| format!("cannot make the directory {}: {error}", samples.display()))?;
    }
    for (path, bytes) in &files {
        std::fs::File::create_new(path)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    }
    Ok(format!(
        "{}: {} samples",
        output.display(),
        converted.samples.len()
    ))
}

/// The directory of the WAV files. Its path in the source text cannot have quotes.
fn sample_directory(output: &Path) -> PathBuf {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let name: String = stem
        .chars()
        .map(|c| if c == '"' || c.is_control() { '_' } else { c })
        .collect();
    PathBuf::from(format!("{name}-samples"))
}
