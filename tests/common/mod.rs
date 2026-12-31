//! A git repository in a temporary directory, and the binary under test.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

pub struct Repo(pub PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    pub fn empty() -> Self {
        let id = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("readme-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        Repo(dir)
    }
    /// A valid contract; each `(from, to)` breaks it in one way.
    pub fn with(edits: &[(&str, &str)]) -> Self {
        let repo = Repo::empty();
        let mut text = GOOD.to_string();
        for (from, to) in edits {
            assert!(text.contains(from), "edit target missing: {from}");
            text = text.replace(from, to);
        }
        repo.put("readme.yaml", &text);
        repo
    }
    pub fn put(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }
    pub fn get(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_readme"));
        c.args(args).current_dir(&self.0);
        c
    }
    pub fn readme(&self, args: &[&str]) -> (i32, String) {
        done(self.cmd(args).output().unwrap())
    }
}

pub fn done(o: Output) -> (i32, String) {
    let text = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    (o.status.code().unwrap(), text)
}

pub const GOOD: &str = r#"
contract: 1
name: sample
kind: cli
summary: "Counts the lines in a file and prints one number."
stage: { is: usable, means: "The output format will not change." }
use_when: ["You need a line count in a script"]
avoid_when: ["You need word counts. Use wc"]
start:
  steps:
    - { do: "Make a file", run: "seq 3 > f.txt", makes: "f.txt" }
    - { do: "Count it", run: "wc -l < f.txt", see: "3" }
tasks:
  - { do: "Count two files", run: "cat f.txt f.txt | wc -l", see: "6" }
claims:
  - id: suite
    says: "The tests pass."
    by: tested
    run: "seq 12 | tail -1 | sed 's/$/ passed/'"
    count: '(\d+) passed'
limits: ["It reads one file at a time."]
owner: "Sam. Open an issue"
license: { name: "MIT" }
"#;

/// Whether a process still runs. One that is dead but not yet collected does not.
pub fn alive(pid: &str) -> bool {
    let out = Command::new("ps").args(["-o", "stat=", "-p", pid.trim()]).output().unwrap();
    let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
    !state.is_empty() && !state.starts_with('Z')
}
