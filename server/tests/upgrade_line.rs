//! The line that Rookery types in the shell of root, in a real shell with a real `tmux`.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rookery::upgrade::{Way, line};

const MARK: &str = "0123456789abcdef";

struct Shell {
    child: Child,
    output: Arc<Mutex<String>>,
}

impl Shell {
    fn open(path: Option<&Path>) -> Shell {
        let mut command = Command::new("/usr/bin/script");
        command.args(["-qfc", "/bin/bash --norc --noprofile -i", "/dev/null"]);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut from = child.stdout.take().unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        let copy = output.clone();
        std::thread::spawn(move || {
            let mut data = [0; 4096];
            while let Ok(count @ 1..) = from.read(&mut data) {
                *copy.lock().unwrap() += &String::from_utf8_lossy(&data[..count]);
            }
        });
        Shell { child, output }
    }

    fn write(&mut self, text: &str) {
        let input = self.child.stdin.as_mut().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        input.flush().unwrap();
    }

    fn wait_for(&self, wanted: &str) {
        for _ in 0..200 {
            if self.output.lock().unwrap().contains(wanted) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("no {wanted:?} in {:?}", self.output.lock().unwrap());
    }

    fn says(&self, word: &str) -> bool {
        self.output
            .lock()
            .unwrap()
            .contains(&format!("{MARK}-{word}"))
    }

    fn hang_up(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

/// A place with its own server of `tmux`, and a program in the place of the one of Proxmox.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new(program: &str) -> Option<Place> {
        let has = |name: &str| Path::new("/usr/bin").join(name).exists();
        if !has("tmux") || !has("script") {
            eprintln!("skipped: tmux or script is not installed");
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("program"), program).unwrap();
        Some(Place { dir })
    }

    fn line(&self, way: Way) -> String {
        let dir = self.dir.path().to_str().unwrap();
        line(MARK, way)
            .replace("/usr/bin/pveupgrade", &format!("sh {dir}/program {dir}"))
            .replace("-L rookery", &format!("-S {dir}/socket"))
    }

    fn has(&self, name: &str) -> bool {
        self.dir.path().join(name).exists()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let socket = self.dir.path().join("socket");
        let mut kill = Command::new("/usr/bin/tmux");
        let kill = kill.arg("-S").arg(socket).arg("kill-server");
        let _ = kill.stderr(Stdio::null()).status();
    }
}

/// It asks something, as apt does, and then takes its time.
const PROGRAM: &str = "echo first line; read -r answer; echo got $answer; sleep 1; \
                       echo $answer > $1/done; echo last line";

#[test]
fn line_survives_a_hangup() {
    let Some(place) = Place::new(PROGRAM) else {
        return;
    };
    let mut shell = Shell::open(None);
    shell.write(&place.line(Way::New));
    shell.wait_for("first line");
    assert!(shell.says("tmux"));
    shell.write("yes\r");
    shell.wait_for("got yes");
    shell.hang_up();
    let mut again = Shell::open(None);
    again.write(&place.line(Way::Return));
    // What it wrote before is still there.
    again.wait_for("first line");
    again.wait_for(&format!("{MARK}-end"));
    assert!(place.has("done"));
}

#[test]
fn line_tells_the_end() {
    let Some(place) = Place::new("echo first line; exec sleep 60") else {
        return;
    };
    let mut shell = Shell::open(None);
    shell.write(&place.line(Way::New));
    shell.wait_for("first line");
    // The keys that leave tmux do nothing. Another client can still send this one away.
    shell.write("\u{2}d");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!shell.says("left") && !shell.says("end"));
    let socket = place.dir.path().join("socket");
    let tmux = |command: &[&str]| {
        let mut tmux = Command::new("/usr/bin/tmux");
        assert!(
            tmux.arg("-S")
                .arg(&socket)
                .args(command)
                .status()
                .unwrap()
                .success()
        );
    };
    tmux(&["detach-client", "-s", "upgrade"]);
    shell.wait_for(&format!("{MARK}-left"));
    assert!(!shell.says("end"));
}

#[test]
fn line_returns_only_to_what_is_there() {
    let Some(place) = Place::new("echo first line; echo $1 > $1/done") else {
        return;
    };
    let mut shell = Shell::open(None);
    shell.write(&place.line(Way::Return));
    shell.wait_for(&format!("{MARK}-gone"));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!place.has("done"));
}

#[test]
fn line_without_tmux_starts_nothing() {
    let Some(place) = Place::new("echo $1 > $1/done") else {
        return;
    };
    let empty = tempfile::tempdir().unwrap();
    let mut shell = Shell::open(Some(empty.path()));
    shell.write(&place.line(Way::New));
    shell.wait_for(&format!("{MARK}-none"));
    assert!(!place.has("done"));
}
