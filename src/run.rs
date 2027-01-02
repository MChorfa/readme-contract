//! Executes what the README tells people to type, in a fresh copy of the repository.

use crate::model::*;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const KEEP_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "TERM"];
const DEFAULT_TIMEOUT_S: u64 = 300;
const READY_TIMEOUT_S: u64 = 30;
/// How long to wait for an answer from a server that should not be there.
const EARLY_PROBE_S: u64 = 5;
const INTERRUPTED: &str = "interrupted. Nothing was written";

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Turn Ctrl-C and friends into an error, so that a `Session` is dropped and cleans up. The
/// commands run in groups of their own, where the terminal's Ctrl-C does not reach them.
pub fn catch_signals() {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: zeroed sigaction is valid; we query the old handler and only install
        // `on_signal` (which only stores to an atomic) when the signal is not ignored.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut old) == 0 && old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigemptyset(&mut action.sa_mask);
            action.sa_flags = 0;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

pub(crate) fn interrupted() -> Result<(), String> {
    if STOP.load(Ordering::SeqCst) { Err(INTERRUPTED.into()) } else { Ok(()) }
}

/// A command that runs in its own process group and dies with this value.
struct Group(Child);

impl Group {
    /// None if it still runs at `end`.
    fn wait_until(&mut self, end: Instant) -> Result<Option<ExitStatus>, String> {
        loop {
            interrupted()?;
            if let Some(status) = self.0.try_wait().map_err(|e| e.to_string())? {
                return Ok(Some(status));
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Ok(pgid) = i32::try_from(self.0.id())
            && pgid > 0
        {
            // SAFETY: kill(2) with a negative pid signals the group we created at spawn.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
        let _ = self.0.wait();
    }
}

/// A command that later steps rely on, and the step that started it.
struct Server {
    key: String,
    act: String,
    group: Group,
    log: PathBuf,
}

pub struct Session<'a> {
    dir: PathBuf,
    pass_env: &'a [String],
    servers: Vec<Server>,
    seq: usize,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.servers.clear();
        if fs::remove_dir_all(&self.dir).is_err() {
            make_writable(&self.dir);
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn make_writable(dir: &Path) {
    let Ok(meta) = fs::symlink_metadata(dir) else { return };
    if meta.is_symlink() || !meta.is_dir() {
        return;
    }
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            make_writable(&entry.path());
        }
    }
}

impl<'a> Session<'a> {
    pub fn new(root: &Path, pass_env: &'a [String]) -> Result<Self, String> {
        let dir = session_path().map_err(|e| e.to_string())?;
        private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Only now: dropping a Session deletes its folder, which must be one we made.
        let session = Session { dir, pass_env, servers: Vec::new(), seq: 0 };
        fs::create_dir(session.dir.join("log")).map_err(|e| e.to_string())?;
        copy_repo(root, &session.repo())?;
        Ok(session)
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    fn spawn_io(&mut self, script: &str, capture: bool) -> Result<(Group, Option<PathBuf>), String> {
        let log = if capture {
            self.seq += 1;
            Some(self.dir.join("log").join(self.seq.to_string()))
        } else {
            None
        };
        let mut cmd = Command::new("bash");
        cmd.args(["-eo", "pipefail", "-c", script])
            .current_dir(self.repo())
            .env_clear()
            .stdin(Stdio::null())
            .process_group(0);
        if let Some(path) = &log {
            let out = File::create(path).map_err(|e| e.to_string())?;
            let err = out.try_clone().map_err(|e| e.to_string())?;
            cmd.stdout(out).stderr(err);
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let names = KEEP_ENV.iter().copied().chain(self.pass_env.iter().map(String::as_str));
        for name in names {
            if let Some(v) = std::env::var_os(name) {
                cmd.env(name, v);
            }
        }
        let child = cmd.spawn().map_err(|e| format!("cannot start bash: {e}"))?;
        Ok((Group(child), log))
    }

    fn spawn(&mut self, script: &str) -> Result<(Group, PathBuf), String> {
        let (group, log) = self.spawn_io(script, true)?;
        Ok((group, log.expect("captured spawn returns a log path")))
    }

    /// Run to completion. Ok holds the combined output, Err says why it failed.
    fn finish(&mut self, script: &str, timeout_s: Option<u64>) -> Result<String, String> {
        let limit = timeout_s.unwrap_or(DEFAULT_TIMEOUT_S);
        let (mut group, log) = self.spawn(script)?;
        let Some(status) = group.wait_until(after(limit))? else {
            drop(group);
            show_tail(&read_lossy(&log));
            return Err(format!("still running after {limit} s"));
        };
        let text = read_lossy(&log);
        if status.success() {
            return Ok(text);
        }
        show_tail(&text);
        Err(describe_status(status))
    }

    /// Whether `script` succeeds before `end`.
    fn probe(&mut self, script: &str, end: Instant) -> Result<bool, String> {
        let (mut group, _) = self.spawn_io(script, false)?;
        Ok(group.wait_until(end)?.is_some_and(|status| status.success()))
    }

    fn serve(&mut self, key: &str, s: &Step, ready: &str) -> Result<(), String> {
        // Otherwise a server left over from before would answer for one that never started.
        if self.probe(ready, after(EARLY_PROBE_S))? {
            return Err("`ready` succeeded before the command ran".into());
        }
        let limit = s.timeout_s.unwrap_or(READY_TIMEOUT_S);
        let (mut group, log) = self.spawn(&s.run)?;
        let end = after(limit);
        while Instant::now() < end {
            interrupted()?;
            if let Some(status) = group.0.try_wait().map_err(|e| e.to_string())? {
                show_tail(&read_lossy(&log));
                return Err(format!("stopped before it was ready ({})", describe_status(status)));
            }
            if self.probe(ready, end)? {
                self.servers.push(Server { key: key.into(), act: s.act.clone(), group, log });
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(group);
        interrupted()?;
        show_tail(&read_lossy(&log));
        Err(format!("not ready after {limit} s"))
    }

    /// Servers that did not last: their step, and why it failed after all.
    fn stopped(&mut self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for s in &mut self.servers {
            let why = match s.group.0.try_wait() {
                Ok(None) => continue,
                Ok(Some(status)) => format!("stopped before the end of the run ({})", describe_status(status)),
                Err(e) => e.to_string(),
            };
            show_tail(&read_lossy(&s.log));
            out.push((s.key.clone(), s.act.clone(), why));
        }
        out
    }

    fn step(&mut self, key: &str, s: &Step) -> Result<(), String> {
        if let Some(ready) = &s.ready {
            return self.serve(key, s, ready);
        }
        let made = s.makes.as_ref().map(|path| (path, self.repo().join(path)));
        if let Some((path, full)) = &made
            && full.symlink_metadata().is_ok()
        {
            return Err(format!("{path} was there before the command ran"));
        }
        let out = self.finish(&s.run, s.timeout_s)?;
        if let Some(see) = &s.see {
            expect(&out, see)?;
        }
        if let Some((path, full)) = &made
            && !full.exists()
        {
            return Err(format!("did not create {path}"));
        }
        Ok(())
    }

    fn claim(&mut self, c: &Claim) -> Result<Option<u64>, String> {
        let out = self.finish(&c.run, c.timeout_s)?;
        if let Some(see) = &c.see {
            expect(&out, see)?;
        }
        let Some(pattern) = &c.count else { return Ok(None) };
        let re = Regex::new(pattern).map_err(|e| e.to_string())?;
        // Suites print one summary per binary, so add them up.
        let found: Vec<u64> = re.captures_iter(&out).filter_map(|m| m.get(1)?.as_str().parse().ok()).collect();
        if found.is_empty() {
            show_tail(&out);
            return Err("printed no count of passed checks".into());
        }
        let Some(total) = found.iter().try_fold(0u64, |acc, &n| acc.checked_add(n)) else {
            show_tail(&out);
            return Err("count of passed checks overflowed".into());
        };
        if total == 0 {
            show_tail(&out);
            return Err("passed 0 checks".into());
        }
        Ok(Some(total))
    }
}

/// The temporary folder may be shared, so the name must not be one another user can guess.
fn session_path() -> std::io::Result<PathBuf> {
    let mut id = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut id)?;
    Ok(std::env::temp_dir().join(format!("readme-run-{:016x}", u64::from_ne_bytes(id))))
}

/// Fails if anything is there already, even a link that points nowhere.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    DirBuilder::new().mode(0o700).create(dir)
}

fn after(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds)
}

fn expect(out: &str, see: &str) -> Result<(), String> {
    if out.contains(see) {
        return Ok(());
    }
    show_tail(out);
    Err(format!("did not print \"{see}\""))
}

fn read_lossy(path: &Path) -> String {
    fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn describe_status(status: ExitStatus) -> String {
    match status.code() {
        Some(c) => format!("exited with {c}"),
        None => "was killed by a signal".into(),
    }
}

fn show_tail(text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    for l in &lines[lines.len().saturating_sub(12)..] {
        eprintln!("      | {l}");
    }
}

/// Copy what git would commit, so a step that leans on an ignored or stray file fails here.
fn copy_repo(root: &Path, to: &Path) -> Result<(), String> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err("not a git repository. `readme run` copies the files git knows about.".into());
    }
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let mut seen = BTreeSet::new();
    for raw in out.stdout.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        interrupted()?;
        if !seen.insert(raw) {
            continue;
        }
        let name = Path::new(OsStr::from_bytes(raw));
        let (from, dest) = (root.join(name), to.join(name));
        let Ok(meta) = fs::symlink_metadata(&from) else { continue };
        if meta.is_dir() {
            eprintln!("note: submodule {} is not copied", name.display());
            continue;
        }
        let copied = if meta.is_symlink() {
            fs::create_dir_all(dest.parent().expect("joined path has a parent")).map_err(|e| e.to_string())?;
            fs::read_link(&from).and_then(|t| std::os::unix::fs::symlink(t, &dest))
        } else if meta.is_file() {
            fs::create_dir_all(dest.parent().expect("joined path has a parent")).map_err(|e| e.to_string())?;
            fs::copy(&from, &dest).map(|_| ())
        } else {
            eprintln!("note: special file {} is not copied", name.display());
            continue;
        };
        copied.map_err(|e| format!("{}: {e}", name.display()))?;
    }
    Ok(())
}

/// Execute everything in reading order. A failure is recorded, not hidden, and once a
/// start step fails the later start steps and tasks are recorded as not reached. An
/// interrupted run is an error, because its results would blame a command that was fine.
pub fn all(r: &Readme, root: &Path) -> Result<BTreeMap<String, Outcome>, String> {
    let mut results = BTreeMap::new();
    let mut s = Session::new(root, &r.pass_env)?;
    let mut record = |key: String, label: &str, res: Result<Option<u64>, String>| -> Result<bool, String> {
        interrupted()?;
        let mark = if res.is_ok() { "ok  " } else { "FAIL" };
        let extra = match &res {
            Ok(Some(n)) => format!(" ({n} passed)"),
            Ok(None) => String::new(),
            Err(why) => format!(": {why}"),
        };
        eprintln!("{mark}  {key}  {label}{extra}");
        let ok = res.is_ok();
        let outcome = match res {
            Ok(count) => Outcome { ok: true, count, why: None },
            Err(why) => Outcome { ok: false, count: None, why: Some(why) },
        };
        results.insert(key, outcome);
        Ok(ok)
    };
    let mut path_ok = true;
    if let Some(start) = &r.start {
        for (i, n) in start.needs.iter().enumerate() {
            let res = s.finish(&n.run, None).and_then(|o| expect(&o, &n.see)).map(|_| None);
            path_ok &= record(need_key(i), &n.what, res)?;
        }
        for (i, step) in start.steps.iter().enumerate() {
            let key = step_key(i);
            let res = if path_ok { s.step(&key, step).map(|_| None) } else { Err("not reached".into()) };
            path_ok &= record(key, &step.act, res)?;
        }
    }
    for (i, t) in r.tasks.iter().enumerate() {
        let key = task_key(i);
        let res = if path_ok { s.step(&key, t).map(|_| None) } else { Err("not reached".into()) };
        record(key, &t.act, res)?;
    }
    for c in &r.claims {
        let res = s.claim(c);
        record(claim_key(&c.id), &c.says, res)?;
    }
    for (key, act, why) in s.stopped() {
        record(key, &act, Err(why))?;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_lists_the_variables_that_are_kept() {
        let skill = include_str!("../skills/readme-contract/SKILL.md");
        let (last, first) = KEEP_ENV.split_last().unwrap();
        let first: Vec<String> = first.iter().map(|n| format!("`{n}`")).collect();
        let line = format!("It keeps {} and `{last}`.", first.join(", "));
        assert!(skill.contains(&line), "{line}");
    }

    /// The folder is deleted at the end, so taking over an existing one would also delete it.
    #[test]
    fn a_session_folder_that_exists_is_refused() {
        let dir = session_path().unwrap();
        fs::create_dir(&dir).unwrap();
        let again = private_dir(&dir);
        fs::remove_dir(&dir).unwrap();
        assert_eq!(again.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    }
}
