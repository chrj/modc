//! A compiler from a text music language to Impulse Tracker modules.

#![warn(missing_docs)]

mod check;
mod chord;
mod effect;
mod it;
mod module;
mod parse;
mod song;
mod wav;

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
    /// The IT format cannot contain the song.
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
            } => write!(f, "{line}:{column}: {reason}"),
            Error::ReadSample { path, source } => {
                write!(f, "cannot read the sample {}: {source}", path.display())
            }
            Error::DecodeSample { path, reason } => {
                write!(f, "cannot use the sample {}: {reason}", path.display())
            }
            Error::Module { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::ReadSample { source, .. } => Some(source),
            Error::Syntax { .. } | Error::DecodeSample { .. } | Error::Module { .. } => None,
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

/// Compiles source text to an IT module. Sample paths are relative to `directory`.
pub fn compile(source: &str, directory: &Path) -> Result<Vec<u8>, Error> {
    let (song, _) = parse::parse(source)?;
    let audio = song
        .samples
        .iter()
        .map(|sample| load(directory.join(&sample.path)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(it::write(&song, &audio)?)
}

/// Gives all the syntax errors of a song, in the order of the source text.
///
/// Each item is an [`Error::Syntax`]. The list is empty if the source text is correct. After an
/// error, this function continues at the next track or declaration.
pub fn syntax_errors(source: &str) -> Vec<Error> {
    match parse::parse(source) {
        Ok(_) => Vec::new(),
        Err(errors) => std::iter::once(errors.first)
            .chain(errors.others)
            .map(Error::from)
            .collect(),
    }
}

/// Finds probable mistakes in a song that compiles, in the order of the source text.
///
/// This function does not read the sample files.
pub fn warnings(source: &str) -> Result<Vec<Warning>, Error> {
    let (song, places) = parse::parse(source)?;
    Ok(check::check(&song, &places)
        .into_iter()
        .map(|warning| Warning {
            line: warning.at.line,
            column: warning.at.column,
            reason: warning.reason,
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
