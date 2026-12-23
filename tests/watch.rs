use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SONG: &str = "song \"First\"\nsample a \"a.wav\"\npattern p rows=32 {\na: x .*31\n}\norder p";

/// Stops modc at the end of the test, also when the test fails.
struct Watcher(Child);

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn directory(test: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// A WAV file with silence: mono, 16 bits, 8000 Hz.
fn wav(frames: u32) -> Vec<u8> {
    let mut bytes =
        b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0data"
            .to_vec();
    bytes.extend((frames * 2).to_le_bytes());
    bytes.resize(bytes.len() + frames as usize * 2, 0);
    bytes
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "timeout: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn contains(file: &Path, text: &str) -> bool {
    std::fs::read(file).is_ok_and(|bytes| {
        bytes
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    })
}

#[test]
fn compiles_again_after_each_change() {
    let directory = directory("watch");
    let file = |name: &str| directory.join(name);
    std::fs::write(file("s.modc"), SONG).unwrap();
    std::fs::write(file("a.wav"), wav(4)).unwrap();
    let _watcher = Watcher(
        Command::new(env!("CARGO_BIN_EXE_modc"))
            .arg("--watch")
            .arg(file("s.modc"))
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(file("errors")).unwrap())
            .spawn()
            .unwrap(),
    );
    wait_until("the first module", || contains(&file("s.it"), "First"));

    std::fs::write(file("s.modc"), "melody").unwrap();
    wait_until("the error", || {
        contains(&file("errors"), "s.modc:1:1: unknown declaration `melody`")
    });
    assert!(contains(&file("s.it"), "First"), "the good module is lost");

    std::fs::write(file("s.modc"), SONG.replace("First", "Second")).unwrap();
    wait_until("the corrected song", || contains(&file("s.it"), "Second"));

    let size = std::fs::metadata(file("s.it")).unwrap().len();
    std::fs::write(file("a.wav"), wav(104)).unwrap();
    wait_until("the longer sample", || {
        std::fs::metadata(file("s.it")).is_ok_and(|module| module.len() == size + 200)
    });
}

#[test]
fn names_a_player_that_does_not_start() {
    let directory = directory("player");
    std::fs::write(directory.join("s.modc"), SONG).unwrap();
    std::fs::write(directory.join("a.wav"), wav(4)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_modc"))
        .args(["--watch", "--play", "no-such-player"])
        .arg(directory.join("s.modc"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.starts_with("cannot start the player `no-such-player`: "),
        "{error}"
    );
}
