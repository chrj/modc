//! The watch mode: compiles the song again after each change to its files.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use crate::options::{Options, Player};

const INTERVAL: Duration = Duration::from_millis(200);

/// The state of one file. It is `None` when the file is not available.
type Stamp = Option<(SystemTime, u64)>;

/// Compiles the song after each change. This function returns only if the player does not start.
pub fn run(options: &Options, player: Option<&Player>) -> Result<(), String> {
    let mut playing = None;
    loop {
        let (files, before) = snapshot(&options.input, |input| std::fs::read_to_string(input));
        match crate::build(options) {
            Ok(message) => {
                println!("{message}");
                if let Some(player) = player {
                    stop(playing.take());
                    playing = Some(start(player, &options.output)?);
                }
            }
            Err(message) => eprintln!("{message}"),
        }
        wait_for_change(&files, before);
    }
}

/// The song file and its samples, with their stamps. If the song has a syntax error, only
/// the song file.
///
/// Each stamp is older than the content that modc reads after it, so a change at any time
/// causes a new compilation.
fn snapshot(
    input: &Path,
    read: impl FnOnce(&Path) -> std::io::Result<String>,
) -> (Vec<PathBuf>, Vec<Stamp>) {
    let song = stamp(input);
    // `build` reports these errors.
    let samples = read(input)
        .ok()
        .and_then(|source| {
            let directory = input.parent().unwrap_or(Path::new(""));
            modc::sample_paths(&source, directory).ok()
        })
        .unwrap_or_default();
    let stamps = std::iter::once(song).chain(stamps(&samples)).collect();
    let files = std::iter::once(input.to_path_buf())
        .chain(samples)
        .collect();
    (files, stamps)
}

fn stamp(file: &Path) -> Stamp {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn stamps(files: &[PathBuf]) -> Vec<Stamp> {
    files.iter().map(|file| stamp(file)).collect()
}

/// Returns when the files are different from `before` and then do not change for one interval.
fn wait_for_change(files: &[PathBuf], before: Vec<Stamp>) {
    let mut last = before.clone();
    loop {
        sleep(INTERVAL);
        let now = stamps(files);
        if now != before && now == last {
            return;
        }
        last = now;
    }
}

fn start(player: &Player, module: &Path) -> Result<Child, String> {
    std::process::Command::new(&player.program)
        .args(&player.args)
        .arg(module)
        .stdin(std::process::Stdio::null())
        .spawn()
        .map_err(|error| {
            format!(
                "cannot start the player `{}`: {error}. Give an installed program to `--play`",
                player.program
            )
        })
}

fn stop(playing: Option<Child>) {
    let Some(mut child) = playing else {
        return;
    };
    // `kill` has no effect on a player that stopped before.
    if let Err(error) = child.kill().and_then(|()| child.wait()) {
        eprintln!(
            "cannot stop the player with process ID {}: {error}",
            child.id()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_after_the_song_is_read_is_a_change() {
        let song = std::env::temp_dir().join(format!("modc-watch-{}.modc", std::process::id()));
        std::fs::write(&song, "song \"T\"").unwrap();

        let (files, before) = snapshot(&song, |input| {
            let source = std::fs::read_to_string(input)?;
            std::fs::write(input, "song \"T\"\nsample new \"new.wav\"")?;
            Ok(source)
        });
        let after = stamps(&files);
        std::fs::remove_file(&song).unwrap();

        assert_eq!(files, [song]);
        assert_ne!(before, after);
    }
}
