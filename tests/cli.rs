//! Drives the real binary against real git repositories in temporary directories.

mod common;

use common::{Repo, alive, done};
use sha2::{Digest, Sha256};
use std::fs;
use std::process::{Command, Stdio};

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
        ("C3", "claims:\n", "claims:\n  - { id: suite, says: \"It counts.\", by: scanned, run: \"seq 1\", see: \"1\" }\n"),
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

/// LANG alone can name a locale that LC_ALL was correcting, and then Python does not start.
#[test]
fn commands_keep_the_whole_locale() {
    let r = Repo::with(&[("wc -l < f.txt\", see: \"3\"", "echo $LC_ALL $LC_CTYPE\", see: \"C.UTF-8 en_CA.UTF-8\"")]);
    let (code, out) = done(r.cmd(&["run"]).env("LC_ALL", "C.UTF-8").env("LC_CTYPE", "en_CA.UTF-8").output().unwrap());
    assert_eq!(code, 0, "{out}");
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
    assert!(!alive(&child), "grandchild still alive: {child}");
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
fn audit_knows_every_kind_of_code_fence() {
    let r = Repo::empty();
    // A fence ends at the same character, at least as often. The inner one here ends nothing.
    r.put("A.md", "# A\n\n~~~sh\nmake robust\n~~~\n\n````md\n```sh\nmake seamless\n```\nmake elegant\n````\nA sleek tool.\n");
    let (code, out) = r.readme(&["audit", "A.md"]);
    assert_eq!(code, 1);
    assert!(out.contains("A.md:13: W1 \"sleek\"") && out.contains("\n1 finding"), "{out}");
}

#[test]
fn audit_finds_a_badge_typed_as_a_query() {
    let r = Repo::empty();
    r.put("A.md", "# A\n\n![x](https://img.shields.io/static/v1?label=SLSA&message=3&color=green)\n\n```sh\nmake\n```\n");
    let (code, out) = r.readme(&["audit", "A.md"]);
    assert!(code == 1 && out.contains("A.md:3: A1 badge \"label=SLSA&message=3&color=green\""), "{out}");
}

#[test]
fn audit_wants_the_first_command_near_the_top() {
    let r = Repo::empty();
    for (blank, code) in [(39, 0), (40, 1)] {
        r.put("A.md", &format!("{}```sh\nmake\n```\n", "\n".repeat(blank)));
        let (got, out) = r.readme(&["audit", "A.md"]);
        assert!(got == code && out.contains("A2 the first command is on line 41") == (code == 1), "{blank}: {out}");
    }
}

#[test]
fn a_readme_over_the_limit_fails_in_run_and_check() {
    let lines = "x\\n".repeat(150);
    let r = Repo::with(&[("cat f.txt f.txt | wc -l", &format!(": '{lines}'\\ncat f.txt f.txt | wc -l"))]);
    for command in ["run", "check"] {
        let (code, out) = r.readme(&[command]);
        assert!(code == 1 && out.contains("R3 README.md is ") && out.contains("\n1 finding"), "{command}: {out}");
    }
}

#[test]
fn a_mail_address_is_not_a_missing_file() {
    let r = Repo::with(&[("limits:", "links: [{ to: \"mailto:sam@example.com\", for: \"Write to Sam\" }]\nlimits:")]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
}

/// Agents act on the skill, so a rule it explains has to be one the program has.
#[test]
fn the_skill_names_only_rules_that_exist() {
    let rules = Repo::empty().readme(&["rules"]).1;
    let table = include_str!("../skills/readme-contract/SKILL.md").split("## Findings").nth(1).unwrap();
    let named: Vec<&str> = table.lines().skip(4).filter_map(|l| l.split('|').nth(1)).flat_map(|c| c.split(',')).map(str::trim).collect();
    assert!(named.len() > 5, "{named:?}");
    for id in named {
        assert!(rules.lines().any(|l| l.starts_with(&format!("{id} "))), "no rule {id}");
    }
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

#[test]
fn version_flag_prints_the_package_version() {
    let r = Repo::empty();
    for flag in ["version", "--version", "-V"] {
        let (code, out) = r.readme(&[flag]);
        assert!(code == 0 && out.trim() == format!("readme {}", env!("CARGO_PKG_VERSION")), "{flag}: {out}");
    }
}

#[test]
fn init_refuses_to_overwrite_a_dangling_symlink() {
    let (r, other) = (Repo::empty(), Repo::empty());
    let target = other.0.join("target.yaml");
    std::os::unix::fs::symlink(&target, r.0.join("readme.yaml")).unwrap();
    let (code, out) = r.readme(&["init", "cli"]);
    assert!(code == 2 && out.contains("readme.yaml already exists"), "{out}");
    assert!(!target.exists(), "init followed a dangling symlink");
}

#[test]
fn audit_skips_comments_and_handles_code_angle_brackets_nested_links_and_multidot_paths() {
    let r = Repo::empty();
    fs::create_dir(r.0.join("schema")).unwrap();
    r.put(
        "A.md",
        concat!(
            "# A\n",
            "<!--\n",
            "seamless\n",
            "![x](https://img.shields.io/badge/a-b-green)\n",
            "```sh\n",
            "ignored\n",
            "```\n",
            "--> sleek <!--\n",
            "still hidden robust\n",
            "-->\n",
            "Use `<!--` to start a note, never blazing.\n",
            "Use `a < b` when robust and `c > d`.\n",
            "[![tests: 44 passed](docs/readme/tests.svg)](docs/modern.md)\n",
            "See `schema/gone.schema.json`, `./other/gone.rs` and `../other/gone.rs`.\n",
            "Example: `https://img.shields.io/badge/a-b-green`.\n",
            "<img src='https://flat.badgen.net/badge/a/b/green'>\n",
            "\n",
            "```sh\n",
            "make\n",
            "```\n",
        ),
    );
    let (code, out) = r.readme(&["audit", "A.md"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("A.md:8: W1 \"sleek\""), "{out}");
    assert!(!out.contains("A.md:9:"), "comment line leaked: {out}");
    assert!(out.contains("A.md:11: W1 \"blazing\""), "{out}");
    assert!(out.contains("A.md:12: W1 \"robust\""), "{out}");
    assert!(!out.contains("A.md:13:"), "nested link leaked prose: {out}");
    assert!(out.contains("A.md:14: A3 `schema/gone.schema.json`"), "{out}");
    assert!(!out.contains("./other/gone.rs") && !out.contains("../other/gone.rs"), "{out}");
    assert!(!out.contains("A.md:15:"), "code span badge flagged: {out}");
    assert!(out.contains("A.md:16: A1 badge \"a/b/green\""), "{out}");
    assert!(out.contains("\n5 findings"), "{out}");
}
