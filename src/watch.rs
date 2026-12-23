//! The watch mode: compiles the song again after each change to its files.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use crate::options::{Options, Player};

const INTERVAL: Duration = Duration::from_millis(200);

/// The state of one file. It is `None` when the file is not available.
type Stamp = Option<(SystemTime, u64)>;

/// The song file and its samples, with their stamps.
type Snapshot = Vec<(PathBuf, Stamp)>;

/// Compiles the song after each change. This function returns only if the player does not start.
pub fn run(options: &Options, player: Option<&Player>) -> Result<(), String> {
    let mut playing = None;
    let mut changes = Changes::default();
    loop {
        let now = snapshot(&options.input, |input| std::fs::read_to_string(input));
        if changes.is_ready(now) {
            match crate::compile(options) {
                Ok(module) => publish(options, &module, player, &mut playing)?,
                Err(message) => eprintln!("{message}"),
            }
        }
        sleep(INTERVAL);
    }
}

/// Writes the module and starts the player again.
///
/// The previous player stops first, because it can have the old module open.
fn publish(
    options: &Options,
    module: &[u8],
    player: Option<&Player>,
    playing: &mut Option<Child>,
) -> Result<(), String> {
    stop(playing.take());
    match crate::write(options, module) {
        Ok(message) => println!("{message}"),
        Err(message) => {
            eprintln!("{message}");
            return Ok(());
        }
    }
    if let Some(player) = player {
        *playing = Some(start(player, &options.output)?);
    }
    Ok(())
}

/// Finds the time to compile from a sequence of snapshots.
#[derive(Default)]
struct Changes {
    last: Option<Snapshot>,
    compiled: Option<Snapshot>,
}

impl Changes {
    /// Tells if the files are different from the last compilation and do not change now.
    ///
    /// The files do not change when two snapshots in sequence are equal. Thus modc does not
    /// read a file that a different program still writes.
    fn is_ready(&mut self, now: Snapshot) -> bool {
        let now = Some(now);
        let ready = now == self.last && now != self.compiled;
        if ready {
            self.compiled.clone_from(&now);
        }
        self.last = now;
        ready
    }
}

/// Reads the state of the song and its samples. If the song has a syntax error, the snapshot
/// contains only the song file.
///
/// The stamp of the song is older than the content that modc reads after it. Thus a change
/// at any time makes the next snapshot different.
fn snapshot(input: &Path, read: impl FnOnce(&Path) -> std::io::Result<String>) -> Snapshot {
    let song = (input.to_path_buf(), stamp(input));
    // `compile` reports these errors.
    let samples = read(input)
        .ok()
        .and_then(|source| {
            let directory = input.parent().unwrap_or(Path::new(""));
            modc::sample_paths(&source, directory).ok()
        })
        .unwrap_or_default();
    let samples = samples.into_iter().map(|path| {
        let stamp = stamp(&path);
        (path, stamp)
    });
    std::iter::once(song).chain(samples).collect()
}

fn stamp(file: &Path) -> Stamp {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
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

        let before = snapshot(&song, |input| {
            let source = std::fs::read_to_string(input)?;
            std::fs::write(input, "song \"T\"\nsample new \"new.wav\"")?;
            Ok(source)
        });
        let after = stamp(&song);
        std::fs::remove_file(&song).unwrap();

        assert_eq!(before.len(), 1);
        assert_ne!(before[0].1, after);
    }

    #[test]
    fn compiles_when_all_files_are_stable() {
        let file = |name: &str, size| (PathBuf::from(name), Some((SystemTime::UNIX_EPOCH, size)));
        let old = vec![file("s.modc", 10)];
        // The song now uses a sample that a different program still writes.
        let partial = vec![file("s.modc", 20), file("new.wav", 1)];
        let complete = vec![file("s.modc", 20), file("new.wav", 2)];

        let mut changes = Changes::default();
        let ready: Vec<bool> = [
            &old, &old, &old, &partial, &complete, &complete, &complete, &old, &old,
        ]
        .into_iter()
        .map(|snapshot| changes.is_ready(snapshot.clone()))
        .collect();
        assert_eq!(
            ready,
            [false, true, false, false, false, true, false, false, true]
        );
    }
}
