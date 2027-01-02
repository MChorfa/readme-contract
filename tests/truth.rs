//! Each test is a way the README once came out green while it was wrong, or a run that did not end cleanly.

mod common;

use common::{Repo, alive, done};
use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const COUNT: &str = "run: \"wc -l < f.txt\", see: \"3\"";
const SUITE: &str = "run: \"seq 12 | tail -1 | sed 's/$/ passed/'\"";

fn findings(out: &str) -> Vec<&str> {
    out.lines().filter(|l| l.starts_with("readme.yaml:")).collect()
}

#[test]
fn text_cannot_smuggle_in_a_badge_or_a_section() {
    let means = "The output format will not change.";
    let badge = "![SLSA 3](https://img.shields.io/badge/SLSA-3-green)";
    for (rule, from, to) in [
        ("W6", means, format!("Fine. {badge}")),
        ("W6", means, format!("Fine. `{badge}``")),
        ("W6", means, format!("Fine. \\\\`{badge}`")),
        ("W6", "You need a line count in a script", "You like <img src=x> tags".into()),
        ("W6", "Sam. Open an issue", "Sam <!-- hidden".into()),
        ("S1", "prints one number.", "prints one number.\\n\\n## Features\\n\\n- Fast".into()),
        ("S1", "It reads one file at a time.", "It reads one file.\\n\\n## Features".into()),
        ("S1", "limits:", "links: [{ to: \"https://x.y)\\n\\n## Features\", for: \"See more\" }]\nlimits:".into()),
        ("S1", "name: \"MIT\"", "name: \"MIT\", file: \"LICENSE) and more\"".into()),
    ] {
        let (code, out) = Repo::with(&[(from, &to)]).readme(&["check"]);
        let found = findings(&out);
        assert!(code == 1 && !found.is_empty(), "{to}: {out}");
        assert!(found.iter().all(|l| l.starts_with(&format!("readme.yaml: {rule} "))), "{to}: {out}");
    }
}

#[test]
fn text_may_hold_links_and_code() {
    let to = "See [the format](https://x.y/z). It returns `Vec<u8>` when a < b.";
    let (code, out) = Repo::with(&[("The output format will not change.", to)]).readme(&["run"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_key_given_twice_is_refused() {
    let (code, out) = Repo::with(&[("owner:", "limits: [\"This would replace the first list.\"]\nowner:")]).readme(&["check"]);
    assert!(code == 1 && out.contains("readme.yaml: S1") && out.contains("limits"), "{out}");
}

#[test]
fn a_link_to_a_file_git_ignores_is_dead_for_everyone_else() {
    let r = Repo::with(&[("limits:", "links: [{ to: \"notes.md\", for: \"Read more\" }]\nlimits:")]);
    r.put("notes.md", "x\n");
    assert_eq!(r.readme(&["run"]).0, 0, "an uncommitted file git can see is fine");
    r.put(".gitignore", "notes.md\n");
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("L1 notes.md"), "{out}");
}

#[test]
fn a_file_that_was_already_there_does_not_show_the_command_made_it() {
    let r = Repo::with(&[("run: \"seq 3 > f.txt\"", "run: \"true\"")]);
    r.put("f.txt", "1\n2\n3\n");
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 start.1: f.txt was there before the command ran"), "{out}");
}

#[test]
fn made_files_stay_inside_the_repository() {
    for path in ["/etc/hosts", "../log", "a/../../log"] {
        let (code, out) = Repo::with(&[("makes: \"f.txt\"", &format!("makes: \"{path}\""))]).readme(&["check"]);
        assert!(code == 1 && out.contains("S1 /start/steps/0/makes"), "{path}: {out}");
    }
}

#[test]
fn a_server_is_not_ready_because_something_else_answers() {
    let r = Repo::with(&[(COUNT, "run: \"sleep 60\", ready: \"test -e up\"")]);
    r.put("up", "");
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 start.2: `ready` succeeded before the command ran"), "{out}");
}

#[test]
fn a_server_that_stops_before_it_is_ready_fails() {
    let r = Repo::with(&[(COUNT, "run: \"exit 3\", ready: \"test -e up\"")]);
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 start.2: stopped before it was ready"), "{out}");
}

#[test]
fn a_server_that_stops_during_later_steps_fails() {
    let r = Repo::with(&[
        (COUNT, "run: \"touch up; sleep 0.5; exit 3\", ready: \"test -e up\""),
        ("cat f.txt f.txt", "sleep 1; cat f.txt f.txt"),
    ]);
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 start.2: stopped before the end of the run"), "{out}");
    assert!(r.get("README.md").contains("**Broken on the last run: stopped before the end of the run"));
}

#[test]
fn a_hung_ready_command_times_out() {
    let r = Repo::with(&[(COUNT, "run: \"sleep 60\", ready: \"test -e slow && sleep 60\", timeout_s: 1")]);
    r.put("readme.yaml", &r.get("readme.yaml").replace("run: \"sleep 60\"", "run: \"touch slow; sleep 60\""));
    let start = Instant::now();
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 start.2: not ready after 1 s"), "{out}");
    assert!(start.elapsed() < Duration::from_secs(20), "took {:?}", start.elapsed());
}

#[test]
fn check_refuses_a_lock_that_leaves_a_result_out() {
    let r = Repo::with(&[("see: \"3\"", "see: \"4\"")]);
    assert_eq!(r.readme(&["run"]).0, 1);
    let mut lock: serde_json::Value = serde_json::from_str(&r.get("readme.lock.json")).unwrap();
    for key in ["start.2", "task.1"] {
        lock["results"].as_object_mut().unwrap().remove(key).unwrap();
    }
    r.put("readme.lock.json", &lock.to_string());
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("R1 readme.lock.json does not hold one result for each command"), "{out}");
}

#[test]
fn check_refuses_a_lock_in_another_format() {
    let r = Repo::with(&[]);
    assert_eq!(r.readme(&["run"]).0, 0);
    r.put("readme.lock.json", &r.get("readme.lock.json").replace("\"contract\": 1", "\"contract\": 2"));
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("R1 readme.lock.json was written for another contract version"), "{out}");
}

#[test]
fn a_count_group_that_matches_nothing_is_no_count() {
    let r = Repo::with(&[("count: '(\\d+) passed'", "count: '(\\d+)? ?passed'"), (SUITE, "run: \"cat note\"")]);
    r.put("note", "all passed\n");
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("R2 claim.suite: printed no count of passed checks"), "{out}");
}

#[test]
fn a_command_of_several_lines_is_shown_as_it_ran() {
    let r = Repo::with(&[(SUITE, "run: |\n      # count them\n      seq 12 | \\\n      tail -1 | sed 's/$/ passed/'")]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    let shown = "`# count them`<br>`seq 12 \\| \\`<br>`tail -1 \\| sed 's/$/ passed/'`";
    assert!(r.get("README.md").contains(shown), "{}", r.get("README.md"));
}

#[test]
fn backticks_in_a_command_do_not_end_its_code() {
    let r = Repo::with(&[(COUNT, "run: \"cat note\", see: \"a `b`` c\"")]);
    r.put("note", "a `b`` c\n");
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    assert!(r.get("README.md").contains("You see ```a `b`` c```."), "{}", r.get("README.md"));
}

#[test]
fn a_stopped_run_leaves_nothing_behind() {
    let (r, tmp, note) = (Repo::with(&[]), Repo::empty(), Repo::empty());
    let pid = note.0.join("pid");
    r.put("readme.yaml", &r.get("readme.yaml").replace("wc -l < f.txt", &format!("echo $$ > {}; exec sleep 60", pid.display())));
    let mut run = r.cmd(&["run"]);
    let run = run.env("TMPDIR", &tmp.0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let start = Instant::now();
    while fs::read_to_string(&pid).unwrap_or_default().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the step never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(Command::new("kill").args(["-TERM", &run.id().to_string()]).status().unwrap().success());
    let out = run.wait_with_output().unwrap();
    let child = note.get("pid");
    let survived = alive(&child);
    if survived {
        Command::new("kill").arg(child.trim()).status().unwrap();
    }
    assert!(!survived, "the command outlived the run");
    let left: Vec<_> = fs::read_dir(&tmp.0).unwrap().filter(|e| e.as_ref().unwrap().file_name() != ".git").collect();
    assert!(left.is_empty(), "{left:?}");
    let (code, out) = done(out);
    assert!(code == 2 && out.contains("interrupted"), "{out}");
    assert!(!r.0.join("README.md").exists(), "a stopped run must not publish");
}

#[test]
fn a_sentence_with_dots_or_colons_in_versions_and_paths_is_still_one_sentence() {
    let long = "It runs Rust 1.100.1 from readme.yaml against 127.0.0.1:8080 one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty lines";
    let (code, out) = Repo::with(&[("It reads one file at a time.", long)]).readme(&["check"]);
    assert!(code == 1 && findings(&out).iter().all(|l| l.starts_with("readme.yaml: W4 ")), "{out}");
}

#[test]
fn placeholders_in_non_prose_fields_are_caught() {
    for (from, to) in [
        ("name: sample", "name: FILL-sample"),
        ("start:\n  steps:", "start:\n  needs: [{ what: \"Rust\", run: \"FILL --version\", see: \"1\" }]\n  steps:"),
        ("makes: \"f.txt\"", "makes: \"FILL.txt\""),
        ("limits:", "links: [{ to: \"FILL.md\", for: \"Read more\" }]\nlimits:"),
        ("by: tested", "by: tested\n    badge: FILL"),
    ] {
        let (code, out) = Repo::with(&[(from, to)]).readme(&["check"]);
        let found = findings(&out);
        assert!(code == 1 && !found.is_empty(), "{to}: {out}");
        assert!(found.iter().any(|l| l.starts_with("readme.yaml: W5 ")), "{to}: {out}");
    }
}

#[test]
fn a_claim_cannot_hide_a_failure_with_exit_0_or_set_plus_e() {
    for cmd in [
        "seq 1 || exit 0",
        "seq 1; exit 0",
        "seq 1 || true # note",
        "(seq 1 || true)",
        "set +e; seq 1",
        "set +o pipefail; seq 1",
    ] {
        let (code, out) = Repo::with(&[(SUITE, &format!("run: \"{cmd}\""))]).readme(&["check"]);
        let found = findings(&out);
        assert!(code == 1 && !found.is_empty(), "{cmd}: {out}");
        assert!(found.iter().all(|l| l.starts_with("readme.yaml: C1 ")), "{cmd}: {out}");
    }
}

#[test]
fn a_scanned_claim_about_tests_is_refused_even_with_a_count() {
    let (code, out) = Repo::with(&[("by: tested", "by: scanned\n    see: \"passed\"")]).readme(&["check"]);
    let found = findings(&out);
    assert!(code == 1 && found.iter().all(|l| l.starts_with("readme.yaml: C2 ")), "{out}");

    let r = Repo::with(&[
        ("says: \"The tests pass.\"", "says: \"The `test` command prints help.\""),
        ("by: tested", "by: scanned\n    see: \"passed\""),
        ("    count: '(\\d+) passed'\n", ""),
    ]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_link_to_git_internals_empty_dir_or_external_symlink_is_refused() {
    let (r, outside) = (Repo::with(&[("limits:", "links: [{ to: \".git/HEAD\", for: \"Git head\" }]\nlimits:")]), Repo::empty());
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("L1 .git/HEAD"), "{out}");

    let r = Repo::with(&[("limits:", "links: [{ to: \"empty\", for: \"Empty dir\" }]\nlimits:")]);
    fs::create_dir(r.0.join("empty")).unwrap();
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("L1 empty"), "{out}");

    outside.put("secret.txt", "x\n");
    let r = Repo::with(&[("limits:", "links: [{ to: \"ext.txt\", for: \"Outside file\" }]\nlimits:")]);
    std::os::unix::fs::symlink(outside.0.join("secret.txt"), r.0.join("ext.txt")).unwrap();
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("L1 ext.txt"), "{out}");

    let r = Repo::with(&[("limits:", "links: [{ to: \"javascript:alert\", for: \"Bad link\" }]\nlimits:")]);
    let (code, out) = r.readme(&["check"]);
    assert!(code == 1 && out.contains("L1 javascript:alert"), "{out}");
}

#[test]
fn whitespace_only_fields_and_bad_badge_dirs_are_refused() {
    for (from, to) in [
        ("summary: \"Counts the lines in a file and prints one number.\"", "summary: \"                    \""),
        ("limits: [\"It reads one file at a time.\"]", "limits: [\"               \"]"),
        (COUNT, "run: \"   \", see: \"3\""),
        ("see: \"3\"", "see: \"   \""),
        ("limits:", "badges: { renderer: shieldcn, dir: docs/readme/ }\nlimits:"),
        ("limits:", "badges: { renderer: shieldcn, dir: docs//readme }\nlimits:"),
    ] {
        let (code, out) = Repo::with(&[(from, to)]).readme(&["check"]);
        let found = findings(&out);
        assert!(code == 1 && !found.is_empty(), "{to}: {out}");
        assert!(found.iter().all(|l| l.starts_with("readme.yaml: S1 ")), "{to}: {out}");
    }
}

#[test]
fn check_refuses_a_lock_with_invalid_outcome_shape() {
    for mutate in [
        |v: &mut serde_json::Value| {
            v["results"]["claim.suite"]["count"] = 0.into();
        },
        |v: &mut serde_json::Value| {
            v["results"]["claim.suite"].as_object_mut().unwrap().remove("count");
        },
        |v: &mut serde_json::Value| {
            v["results"]["start.1"]["count"] = 99.into();
        },
        |v: &mut serde_json::Value| {
            v["results"]["start.1"]["why"] = "x".into();
        },
    ] {
        let r = Repo::with(&[]);
        assert_eq!(r.readme(&["run"]).0, 0);
        let mut lock: serde_json::Value = serde_json::from_str(&r.get("readme.lock.json")).unwrap();
        mutate(&mut lock);
        r.put("readme.lock.json", &lock.to_string());
        let (code, out) = r.readme(&["check"]);
        assert!(code == 1 && out.contains("R1 readme.lock.json:"), "{out}");
    }
}

#[test]
fn a_failing_see_cannot_inject_html_or_an_image() {
    let r = Repo::with(&[("see: \"3\"", "see: \"<svg\"")]);
    assert_eq!(r.readme(&["run"]).0, 1);
    assert!(r.get("README.md").contains("did not print \"&lt;svg\""), "{}", r.get("README.md"));

    let r = Repo::with(&[("see: \"3\"", "see: \"![x](https://img.shields.io/badge/a-b-green)\"")]);
    assert_eq!(r.readme(&["run"]).0, 1);
    assert!(r.get("README.md").contains("did not print \"\\![x](https://img.shields.io/badge/a-b-green)\""), "{}", r.get("README.md"));
}

#[test]
fn link_labels_cannot_break_out_of_markdown_links() {
    let r = Repo::with(&[(
        "limits:",
        "links:\n  - { to: \"https://example.com\", for: \"Read](https://evil.com) or [this and `code [ok]`\" }\n  - { to: \"https://example.com/b\", for: \"Ends with \\\\\" }\nlimits:",
    )]);
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    let md = r.get("README.md");
    assert!(md.contains("[Read\\](https://evil.com) or \\[this and `code [ok]`](https://example.com)"), "{md}");
    assert!(md.contains("[Ends with \\\\](https://example.com/b)"), "{md}");
}

#[test]
fn a_see_with_leading_and_trailing_spaces_is_quoted_for_commonmark() {
    let r = Repo::with(&[(COUNT, "run: \"cat note\", see: \" 3 \"")]);
    r.put("note", " 3 \n");
    let (code, out) = r.readme(&["run"]);
    assert_eq!(code, 0, "{out}");
    assert!(r.get("README.md").contains("You see `  3  `."), "{}", r.get("README.md"));
}

#[test]
fn a_fifo_in_the_repo_does_not_hang_run_and_readonly_dirs_clean_up() {
    let (r, tmp) = (Repo::with(&[("run: \"seq 3 > f.txt\"", "run: \"seq 3 > f.txt && mkdir ro && chmod 555 ro\"")]), Repo::empty());
    r.put("tracked.pipe", "x\n");
    assert!(Command::new("git").args(["add", "tracked.pipe"]).current_dir(&r.0).status().unwrap().success());
    fs::remove_file(r.0.join("tracked.pipe")).unwrap();
    assert!(Command::new("mkfifo").arg("tracked.pipe").current_dir(&r.0).status().unwrap().success());
    let (code, out) = done(r.cmd(&["run"]).env("TMPDIR", &tmp.0).output().unwrap());
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("special file tracked.pipe is not copied"), "{out}");
    let left: Vec<_> = fs::read_dir(&tmp.0).unwrap().filter(|e| e.as_ref().unwrap().file_name() != ".git").collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_count_overflow_is_a_failure_not_a_crash() {
    let r = Repo::with(&[(SUITE, "run: \"cat note\"")]);
    r.put("note", "9999999999999999999 passed\n9999999999999999999 passed\n");
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("count of passed checks overflowed"), "{out}");
}

#[test]
fn a_timed_out_command_and_server_show_their_output() {
    let r = Repo::with(&[(COUNT, "run: \"echo hi-finish; sleep 60\", see: \"3\", timeout_s: 1")]);
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("still running after 1 s") && out.contains("hi-finish"), "{out}");

    let r = Repo::with(&[(COUNT, "run: \"echo hi-server; sleep 60\", ready: \"test -e never\", timeout_s: 1")]);
    let (code, out) = r.readme(&["run"]);
    assert!(code == 1 && out.contains("not ready after 1 s") && out.contains("hi-server"), "{out}");
}
