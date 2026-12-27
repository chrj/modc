//! A compiler from a text music language to Impulse Tracker, FastTracker 2 and ProTracker modules.

#![warn(missing_docs)]

mod channel;
mod check;
mod chord;
mod convert;
mod effect;
mod flow;
mod it;
mod module;
mod parse;
mod protracker;
mod song;
mod wav;
mod xm;

use std::fmt;
use std::path::{Path, PathBuf};

/// The reason that a song does not compile.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The source text is not correct. The line and the column start at 1.
    ///
    /// This is the first error. [`syntax_errors`] gives all of them.
    #[non_exhaustive]
    Syntax {
        /// The line of the error.
        line: usize,
        /// The column of the error, in characters.
        column: usize,
        /// The cause and the correction.
        reason: String,
    },
    /// The operating system cannot read a sample file.
    #[non_exhaustive]
    ReadSample {
        /// The path of the sample file.
        path: PathBuf,
        /// The error from the operating system.
        source: std::io::Error,
    },
    /// A sample file does not contain audio that the compiler can use.
    #[non_exhaustive]
    DecodeSample {
        /// The path of the sample file.
        path: PathBuf,
        /// The cause and the correction.
        reason: String,
    },
    /// The format of the module has no equivalent for a part of the song. The line and the column
    /// start at 1.
    #[non_exhaustive]
    Unsupported {
        /// The line of the part.
        line: usize,
        /// The column of the part, in characters.
        column: usize,
        /// The cause and the correction.
        reason: String,
    },
    /// The bytes are not a module that [`convert`] can read.
    #[non_exhaustive]
    ReadModule {
        /// The cause and the correction.
        reason: String,
    },
    /// The song is too large for the format of the module, or a loop is not correct.
    #[non_exhaustive]
    Module {
        /// The cause and the correction.
        reason: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax {
                line,
                column,
                reason,
            }
            | Error::Unsupported {
                line,
                column,
                reason,
            } => write!(f, "{line}:{column}: {reason}"),
            Error::ReadSample { path, source } => {
                write!(f, "cannot read the sample {}: {source}", path.display())
            }
            Error::DecodeSample { path, reason } => {
                write!(f, "cannot use the sample {}: {reason}", path.display())
            }
            Error::ReadModule { reason } | Error::Module { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::ReadSample { source, .. } => Some(source),
            Error::Syntax { .. }
            | Error::DecodeSample { .. }
            | Error::Unsupported { .. }
            | Error::ReadModule { .. }
            | Error::Module { .. } => None,
        }
    }
}

/// A probable mistake in a song. The line and the column start at 1.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Warning {
    /// The line of the mistake.
    pub line: usize,
    /// The column of the mistake, in characters.
    pub column: usize,
    /// The cause and the correction.
    pub reason: String,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: warning: {}", self.line, self.column, self.reason)
    }
}

impl From<parse::Error> for Error {
    fn from(error: parse::Error) -> Error {
        Error::Syntax {
            line: error.line,
            column: error.column,
            reason: error.reason,
        }
    }
}

impl From<parse::Errors> for Error {
    fn from(errors: parse::Errors) -> Error {
        errors.first.into()
    }
}

impl From<module::Error> for Error {
    fn from(error: module::Error) -> Error {
        Error::Module {
            reason: error.to_string(),
        }
    }
}

/// The format of a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// Impulse Tracker.
    It,
    /// FastTracker 2.
    Xm,
    /// ProTracker, with 4 channels.
    Mod,
}

impl Format {
    /// Gives the format for the extension of a file name, such as `song.xm`. The result is `None`
    /// if there is no format with this extension.
    pub fn from_path(path: &Path) -> Option<Format> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "it" => Some(Format::It),
            "xm" => Some(Format::Xm),
            "mod" => Some(Format::Mod),
            _ => None,
        }
    }
}

/// The result for an effect that a format contains, but with a sound that is not fully the same
/// as in Impulse Tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differences {
    /// The module contains the effect. [`warnings_as`] finds it.
    Allow,
    /// The effect is an [`Error::Unsupported`].
    Refuse,
}

/// Compiles source text to an IT module. Sample paths are relative to `directory`.
///
/// [`compile_as`] writes other formats, and gives all the errors.
pub fn compile(source: &str, directory: &Path) -> Result<Vec<u8>, Error> {
    let (song, _) = parse::parse(source)?;
    let audio = load_all(&song, directory)?;
    Ok(it::write(&song, &audio)?)
}

/// Compiles source text to a module. Sample paths are relative to `directory`.
///
/// If the song does not compile, the list of errors has one item or more. An IT module has no
/// differences, so `differences` has no result for this format.
pub fn compile_as(
    source: &str,
    directory: &Path,
    format: Format,
    differences: Differences,
) -> Result<Vec<u8>, Vec<Error>> {
    let is_strict = differences == Differences::Refuse;
    let (song, places) = parse::parse(source).map_err(all)?;
    let audio = load_all(&song, directory).map_err(|error| vec![error])?;
    match format {
        Format::It => it::write(&song, &audio).map_err(|error| vec![error.into()]),
        Format::Xm => xm::write(&song, &places, &audio, is_strict).map_err(refused),
        Format::Mod => protracker::write(&song, &places, &audio, is_strict).map_err(refused),
    }
}

fn refused(refusal: module::Refusal) -> Vec<Error> {
    match refusal {
        module::Refusal::Module(error) => vec![error.into()],
        module::Refusal::Unsupported(problems) => problems
            .into_iter()
            .map(|problem| Error::Unsupported {
                line: problem.at.line,
                column: problem.at.column,
                reason: problem.reason,
            })
            .collect(),
    }
}

fn load_all(song: &song::Song, directory: &Path) -> Result<Vec<wav::Audio>, Error> {
    song.samples
        .iter()
        .map(|sample| load(directory.join(&sample.path)))
        .collect()
}

fn all(errors: parse::Errors) -> Vec<Error> {
    std::iter::once(errors.first)
        .chain(errors.others)
        .map(Error::from)
        .collect()
}

/// Gives all the syntax errors of a song, in the order of the source text.
///
/// Each item is an [`Error::Syntax`]. The list is empty if the source text is correct. After an
/// error, this function continues at the next track or declaration.
pub fn syntax_errors(source: &str) -> Vec<Error> {
    match parse::parse(source) {
        Ok(_) => Vec::new(),
        Err(errors) => all(errors),
    }
}

/// Finds probable mistakes in a song that compiles, in the order of the source text.
///
/// This function does not read the sample files.
pub fn warnings(source: &str) -> Result<Vec<Warning>, Error> {
    warnings_as(source, Format::It)
}

/// Finds probable mistakes, and the effects that have a different sound in the format.
///
/// The list is in the order of the source text. It has one item for each kind of difference, with
/// the position of the first use. This function does not read the sample files.
pub fn warnings_as(source: &str, format: Format) -> Result<Vec<Warning>, Error> {
    let (song, places) = parse::parse(source)?;
    let mistakes = check::check(&song, &places)
        .into_iter()
        .map(|warning| (warning.at, warning.reason));
    let differences = match format {
        Format::It => Vec::new(),
        Format::Xm => xm::differences(&song, &places),
        Format::Mod => protracker::differences(&song, &places),
    };
    let differences = differences
        .into_iter()
        .map(|difference| (difference.at, difference.reason));
    let mut warnings: Vec<_> = mistakes.chain(differences).collect();
    warnings.sort();
    Ok(warnings
        .into_iter()
        .map(|(at, reason)| Warning {
            line: at.line,
            column: at.column,
            reason,
        })
        .collect())
}

/// Gives the path of each sample file that a song uses, in the order of the declarations.
///
/// The paths include `directory`. This function does not read the files.
pub fn sample_paths(source: &str, directory: &Path) -> Result<Vec<PathBuf>, Error> {
    let (song, _) = parse::parse(source)?;
    Ok(song
        .samples
        .iter()
        .map(|sample| directory.join(&sample.path))
        .collect())
}

/// The source text and the samples of a module.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Converted {
    /// The source text.
    pub source: String,
    /// The path and the bytes of each WAV file. The paths are relative to the source file.
    pub samples: Vec<(PathBuf, Vec<u8>)>,
    /// The parts of the module that the source text does not contain, or that have a different
    /// sound. The list has one item for each kind, with its first position in the module.
    pub warnings: Vec<String>,
}

/// Converts an IT module to source text and WAV files.
///
/// `directory` is the directory of the WAV files in the source text. This function does not write
/// files.
pub fn convert(module: &[u8], directory: &Path) -> Result<Converted, Error> {
    let converted = convert::convert(module, directory).map_err(|error| Error::ReadModule {
        reason: error.to_string(),
    })?;
    Ok(Converted {
        source: converted.source,
        samples: converted.files,
        warnings: converted.problems,
    })
}

fn load(path: PathBuf) -> Result<wav::Audio, Error> {
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(source) => return Err(Error::ReadSample { path, source }),
    };
    wav::read(&bytes).map_err(|error| Error::DecodeSample {
        path,
        reason: error.to_string(),
    })
}
