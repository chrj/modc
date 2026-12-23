//! A compiler from a text music language to Impulse Tracker modules.

pub mod it;
pub mod parse;
pub mod song;
pub mod wav;

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum Error {
    Parse(parse::Error),
    ReadSample {
        path: PathBuf,
        source: std::io::Error,
    },
    DecodeSample {
        path: PathBuf,
        source: wav::Error,
    },
    Write(it::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse(source) => source.fmt(f),
            Error::ReadSample { path, source } => {
                write!(f, "cannot read the sample {}: {source}", path.display())
            }
            Error::DecodeSample { path, source } => {
                write!(f, "cannot use the sample {}: {source}", path.display())
            }
            Error::Write(source) => source.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Parse(source) => Some(source),
            Error::ReadSample { source, .. } => Some(source),
            Error::DecodeSample { source, .. } => Some(source),
            Error::Write(source) => Some(source),
        }
    }
}

/// Compiles source text to an IT module. Sample paths are relative to `directory`.
pub fn compile(source: &str, directory: &Path) -> Result<Vec<u8>, Error> {
    let song = parse::parse(source).map_err(Error::Parse)?;
    let audio = song
        .samples
        .iter()
        .map(|sample| load(directory.join(&sample.path)))
        .collect::<Result<Vec<_>, _>>()?;
    it::write(&song, &audio).map_err(Error::Write)
}

fn load(path: PathBuf) -> Result<wav::Audio, Error> {
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(source) => return Err(Error::ReadSample { path, source }),
    };
    wav::read(&bytes).map_err(|source| Error::DecodeSample { path, source })
}
