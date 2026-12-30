//! Drives the real binary against real git repositories in temporary directories.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn empty() -> Self {
        let id = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("readme-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        Repo(dir)
    }
    /// A valid contract; each `(from, to)` breaks it in one way.
    fn with(edits: &[(&str, &str)]) -> Self {
        let repo = Repo::empty();
        let mut text = GOOD.to_string();
        for (from, to) in edits {
            assert!(text.contains(from), "edit target missing: {from}");
            text = text.replace(from, to);
        }
        repo.put("readme.yaml", &text);
        repo
    }
    fn put(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }
    fn get(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_readme"));
        c.args(args).current_dir(&self.0);
        c
    }
    fn readme(&self, args: &[&str]) -> (i32, String) {
        done(self.cmd(args).output().unwrap())
    }
}

fn done(o: Output) -> (i32, String) {
    let text = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    (o.status.code().unwrap(), text)
}

const GOOD: &str = r#"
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

#[test]
fn a_true_readme_runs_checks_and_is_reproducible() {
    let r = Repo::with(&[]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    let first = (r.get("README.md"), r.get("readme.lock.json"));
    assert!(first.0.contains("| 12 passed |"), "{}", first.0);
    assert!(first.0.contains("You see `6`."), "{}", first.0);
    assert!(!r.0.join("f.txt").exists(), "commands must not touch the real tree");
    assert_eq!(r.readme(&["check"]).0, 0);
    assert_eq!(r.readme(&["run"]).0, 0);
    assert_eq!(first, (r.get("README.md"), r.get("readme.lock.json")));
}

#[test]
fn a_broken_step_is_published_as_broken() {
    let r = Repo::with(&[("see: \"3\"", "see: \"4\"")]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 1);
    assert!(out.contains("R2 start.2: did not print \"4\""), "{out}");
    assert!(out.contains("R2 task.1: not reached"), "{out}");
    assert!(r.get("README.md").contains("**Broken on the last run: did not print \"4\".**"));
    assert_eq!(r.readme(&["check"]).0, 1, "check must not go green on a recorded failure");
}

#[test]
fn a_suite_that_reports_no_count_or_zero_fails() {
    for (cmd, why) in [
        ("cat note", "printed no count of passed checks"),
        ("seq 0 0 | sed 's/$/ passed/'", "passed 0 checks"),
    ] {
        let r = Repo::with(&[("seq 12 | tail -1 | sed 's/$/ passed/'", cmd)]);
        r.put("note", "tests passed (check mode)\n");
        let (code, out) = r.readme(&["run"]);
        assert_eq!(code, 1);
        assert!(out.contains(why), "{out}");
        assert!(r.get("README.md").contains(&format!("**failing**: {why}")));
    }
}

#[test]
fn counts_from_several_suites_are_added() {
    let r = Repo::with(&[("seq 12 | tail -1 |", "seq 2 3 |")]);
    assert_eq!(r.readme(&["run"]).0, 0);
    assert!(r.get("README.md").contains("| 5 passed |"));
}

#[test]
fn each_rule_rejects_its_own_fault_and_only_that() {
    let long = "It counts one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twenty-one twenty-two twenty-three lines";
    let summary = "Counts the lines in a file and prints one number.";
    let claim = "seq 12 | tail -1 | sed 's/$/ passed/'";
    for (rule, from, to) in [
        ("W1", summary, "A blazing line counter for files."),
        ("W1", summary, "A Robust, line counter for files."),
        ("W2", summary, "A secure line counter for files."),
        ("W2", summary, "A 100% correct line counter for files."),
        ("W3", summary, "Counts the lines in a file \u{1F680} fast."),
        ("W4", "It reads one file at a time.", long),
        ("W5", "Sam. Open an issue", "TODO"),
        ("C1", claim, "echo 12 passed"),
        ("C1", claim, "make test || true"),
        ("C2", "by: tested", "by: scanned\n    see: \"x\""),
        ("L1", "name: \"MIT\"", "name: \"MIT\", file: \"LICENSE\""),
        ("S1", "kind: cli", "kind: service"),
        ("S1", "limits: [\"It reads one file at a time.\"]", "limits: []"),
        ("S1", ", see: \"3\"", ""),
        ("S1", "stage:", "features: [\"Fast\"]\nstage:"),
        ("S1", r"'(\d+) passed'", r"'(\d+) (passed)'"),
    ] {
        let mut edits = vec![(from, to)];
        if rule == "C2" {
            edits.push(("    count: '(\\d+) passed'\n", ""));
        }
        let r = Repo::with(&edits);
        let (code, out) = r.readme(&["check"]);
        assert_eq!(code, 1, "{rule} {to}: {out}");
        let found: Vec<&str> = out.lines().filter(|l| l.starts_with("readme.yaml:")).collect();
        assert!(!found.is_empty() && found.iter().all(|l| l.starts_with(&format!("readme.yaml: {rule} "))), "{rule} {to}: {out}");
    }
}

#[test]
fn assurance_words_are_allowed_in_limits() {
    let r = Repo::with(&[("It reads one file at a time.", "It is not certified for anything.")]);
    assert_eq!(r.readme(&["run"]).0, 0);
}

#[test]
fn hand_edits_and_stale_sources_are_caught() {
    let r = Repo::with(&[]);
    assert!(r.readme(&["check"]).1.contains("R1 readme.lock.json is missing"));
    r.readme(&["run"]);
    r.put("README.md", &r.get("README.md").replace("12 passed", "99 passed"));
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("R1 README.md differs"), "{out}");
    r.readme(&["run"]);
    r.put("readme.yaml", &r.get("readme.yaml").replace("one number", "a number"));
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("R1 readme.yaml changed"), "{out}");
}

const OTHER_BADGES: &str = "R1 readme.lock.json does not list the badges readme.yaml asks for. Run: readme run";

#[test]
fn check_refuses_a_lock_that_lists_other_badges() {
    let (r, outside) = (Repo::with(&[]), Repo::empty());
    assert_eq!(r.readme(&["run"]).0, 0);
    let clean = r.get("readme.lock.json");

    // One too many. The hash is right, so only the name can give it away.
    outside.put("file", "x");
    let path = outside.0.join("file");
    r.put("readme.lock.json", &with_badge(&clean, path.to_str().unwrap(), &sha256("x")));
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains(OTHER_BADGES), "{out}");
    assert!(!out.contains(path.to_str().unwrap()), "text from the lock must not be repeated: {out}");

    // One too few.
    let before = sha256(&r.get("readme.yaml"));
    let on = r.get("readme.yaml").replace("by: tested", "by: tested\n    badge: tests");
    r.put("readme.yaml", &on.replace("limits:", "badges: { renderer: shieldcn, dir: docs/readme }\nlimits:"));
    r.put("readme.lock.json", &clean.replace(&before, &sha256(&r.get("readme.yaml"))));
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains(OTHER_BADGES), "{out}");
}

#[test]
fn check_never_opens_a_path_from_the_lock() {
    let r = Repo::with(&[]);
    assert_eq!(r.readme(&["run"]).0, 0);
    // Opening a pipe that nobody writes to blocks for ever.
    assert!(Command::new("mkfifo").arg("pipe").current_dir(&r.0).status().unwrap().success());
    r.put("readme.lock.json", &with_badge(&r.get("readme.lock.json"), "pipe", ""));
    let mut check = r.cmd(&["check"]).stderr(Stdio::null()).spawn().unwrap();
    for _ in 0..100 {
        if let Some(status) = check.try_wait().unwrap() {
            assert_eq!(status.code(), Some(1));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    check.kill().unwrap();
    check.wait().unwrap();
    panic!("check opened the pipe that the lock names");
}

fn sha256(text: &str) -> String {
    Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}

fn with_badge(lock: &str, path: &str, sha: &str) -> String {
    let mut lock: serde_json::Value = serde_json::from_str(lock).unwrap();
    lock["badge_sha256"][path] = sha.into();
    lock.to_string()
}

#[test]
fn a_step_cannot_lean_on_a_file_git_ignores() {
    let r = Repo::with(&[("wc -l < f.txt", "wc -l < local.txt")]);
    r.put("local.txt", "1\n2\n3\n");
    assert_eq!(r.readme(&["run"]).0, 0, "an uncommitted file git can see is fine");
    r.put(".gitignore", "local.txt\n");
    assert_eq!(r.readme(&["run"]).0, 1);
}

#[test]
fn commands_do_not_inherit_secrets() {
    let step = ("wc -l < f.txt\", see: \"3\"", "sh -c 'env | grep -c ^API_KEY=k || :'\", see: \"0\"");
    let r = Repo::with(&[step]);
    let (code, out) = done(r.cmd(&["run"]).env("API_KEY", "k").output().unwrap());
    assert_eq!(code, 0, "{out}");
    let r = Repo::with(&[step, ("contract: 1", "contract: 1\npass_env: [API_KEY]")]);
    assert_eq!(done(r.cmd(&["run"]).env("API_KEY", "k").output().unwrap()).0, 1);
}

/// `$0` is the program under test. `exec` keeps the pid, so `$$` is the pid it runs under.
fn from_sh(r: &Repo, tmp: &Repo, script: &str) -> (i32, String) {
    let mut sh = Command::new("sh");
    sh.args(["-c", script, env!("CARGO_BIN_EXE_readme")]).current_dir(&r.0).env("TMPDIR", &tmp.0);
    done(sh.output().unwrap())
}

#[test]
fn other_users_cannot_open_the_session_folder() {
    let step = ("wc -l < f.txt\", see: \"3\"", "ls -ld .. | cut -c1-10\", see: \"drwx------\"");
    let (r, tmp) = (Repo::with(&[step]), Repo::empty());
    let (code, out) = from_sh(&r, &tmp, "umask 022; exec \"$0\" run");
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_session_does_not_use_a_folder_made_from_its_pid() {
    let (r, tmp) = (Repo::with(&[]), Repo::empty());
    let script = "mkdir \"$TMPDIR/readme-run-$$\" && echo mine > \"$TMPDIR/readme-run-$$/planted\" && echo $$ > \"$TMPDIR/pid\" && exec \"$0\" run";
    let (code, out) = from_sh(&r, &tmp, script);
    assert_eq!(code, 0, "{out}");
    let planted = format!("readme-run-{}/planted", tmp.get("pid").trim());
    assert!(tmp.0.join(&planted).exists(), "the run took over and deleted {planted}");
}

#[test]
fn servers_stay_up_for_later_steps_and_are_stopped_after() {
    let r = Repo::with(&[("run: \"wc -l < f.txt\", see: \"3\"", "run: \"PID_FILE; touch up; sleep 600; wait\", ready: \"test -e up\"")]);
    let pid = r.0.with_extension("pid");
    r.put("readme.yaml", &r.get("readme.yaml").replace("PID_FILE", &format!("sleep 601 & echo $! > {}", pid.display())));
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    let child = fs::read_to_string(&pid).unwrap();
    fs::remove_file(&pid).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let state = fs::read_to_string(format!("/proc/{}/stat", child.trim())).unwrap_or_default();
    assert!(state.is_empty() || state.contains(") Z "), "grandchild still alive: {state}");
}

#[test]
fn a_hung_command_times_out() {
    let r = Repo::with(&[("run: \"wc -l < f.txt\", see: \"3\"", "run: \"sleep 60\", see: \"3\", timeout_s: 1")]);
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("still running after 1 s"), "{out}");
}

#[test]
fn templates_are_valid_except_for_what_is_left_to_fill() {
    for kind in ["cli", "service", "library", "spec"] {
        let r = Repo::empty();
        assert_eq!(r.readme(&["init", kind]).0, 0);
        assert_eq!(r.readme(&["init", kind]).0, 2, "init must not overwrite");
        let (code, out) = r.readme(&["check"]);
        assert_eq!(code, 1);
        for l in out.lines().filter(|l| l.starts_with("readme.yaml:")) {
            assert!(l.contains(": W5 ") || l.contains(": L1 "), "{kind}: {l}");
        }
    }
}

#[test]
fn audit_points_at_the_line() {
    let r = Repo::empty();
    fs::create_dir(r.0.join("src")).unwrap();
    r.put(
        "OLD.md",
        "# Old\n\n![x](https://img.shields.io/badge/SLSA-Level%203-green)\nA seamless tool. See `src/gone.rs`, fill in `.claude/x.json`.\n\n```sh\nmake robust\n```\n",
    );
    let (code, out) = r.readme(&["audit", "OLD.md"]);
    assert_eq!(code, 1);
    assert!(out.contains("OLD.md:3: A1 badge \"SLSA-Level%203-green\""), "{out}");
    assert!(out.contains("OLD.md:4: W1 \"seamless\""), "{out}");
    assert!(out.contains("OLD.md:4: A3 `src/gone.rs`"), "{out}");
    assert!(out.contains("\n3 findings"), "code blocks are not prose: {out}");
}

#[test]
fn a_missing_shieldcn_is_an_error_not_a_silent_skip() {
    let r = Repo::with(&[("limits:", "badges: { renderer: shieldcn, dir: docs/readme }\nlimits:")]);
    let (code, out) = done(r.cmd(&["run"]).env("SHIELDCN", "/nonexistent").output().unwrap());
    assert!(code == 2 && out.contains("cannot start /nonexistent"), "{out}");
    assert!(!out.contains("start.1"), "must fail before running anything: {out}");
    assert!(!r.0.join("README.md").exists());
}

#[test]
#[ignore = "needs a shieldcn binary: set SHIELDCN and pass --include-ignored"]
fn badges_follow_the_result() {
    let on = [("limits:", "badges: { renderer: shieldcn, dir: docs/readme }\nlimits:"), ("by: tested", "by: tested\n    badge: pré-prod tests")];
    let r = Repo::with(&on);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    let green = r.get("docs/readme/suite.svg");
    assert!(green.contains("#166534"), "passing is shieldcn's wcag=3 green");
    assert!(r.get("README.md").contains("[![pré-prod tests: 12 passed](docs/readme/suite.svg)](#what-is-checked)"));
    r.put("docs/readme/suite.svg", "<svg/>");
    assert!(r.readme(&["check"]).1.contains("R1 docs/readme/suite.svg is missing or was edited"));

    r.put("readme.yaml", &r.get("readme.yaml").replace("tail -1 |", "tail -1 | grep nothing |"));
    assert_eq!(r.readme(&["run"]).0, 1);
    assert!(r.get("docs/readme/suite.svg").contains("#991b1b"), "failing is red");
    assert!(r.get("README.md").contains("pré-prod tests: failing"));
}
