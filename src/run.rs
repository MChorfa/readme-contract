//! Executes what the README tells people to type, in a fresh copy of the repository.

use crate::model::*;
use regex::Regex;
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const KEEP_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "TMPDIR", "TERM"];
const DEFAULT_TIMEOUT_S: u64 = 300;

/// A command that runs in its own process group and dies with this value.
struct Group(Child);

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: kill(2) with a negative pid signals the group we created at spawn.
        unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
        let _ = self.0.wait();
    }
}

pub struct Session<'a> {
    dir: PathBuf,
    pass_env: &'a [String],
    servers: Vec<Group>,
    seq: usize,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.servers.clear();
        let _ = fs::remove_dir_all(&self.dir);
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

    fn spawn(&mut self, script: &str) -> Result<(Group, PathBuf), String> {
        self.seq += 1;
        let log = self.dir.join("log").join(self.seq.to_string());
        let out = File::create(&log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut cmd = Command::new("bash");
        cmd.args(["-eo", "pipefail", "-c", script])
            .current_dir(self.repo())
            .env_clear()
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .process_group(0);
        let names = KEEP_ENV.iter().copied().chain(self.pass_env.iter().map(String::as_str));
        for name in names {
            if let Some(v) = std::env::var_os(name) {
                cmd.env(name, v);
            }
        }
        let child = cmd.spawn().map_err(|e| format!("cannot start bash: {e}"))?;
        Ok((Group(child), log))
    }

    /// Run to completion. Ok holds the combined output, Err says why it failed.
    fn finish(&mut self, script: &str, timeout_s: Option<u64>) -> Result<String, String> {
        let limit = timeout_s.unwrap_or(DEFAULT_TIMEOUT_S);
        let (mut group, log) = self.spawn(script)?;
        let start = Instant::now();
        let status = loop {
            if let Some(s) = group.0.try_wait().map_err(|e| e.to_string())? {
                break s;
            }
            if start.elapsed() > Duration::from_secs(limit) {
                return Err(format!("still running after {limit} s"));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let text = String::from_utf8_lossy(&fs::read(&log).map_err(|e| e.to_string())?).into_owned();
        if status.success() {
            return Ok(text);
        }
        show_tail(&text);
        Err(match status.code() {
            Some(c) => format!("exited with {c}"),
            None => "was killed by a signal".into(),
        })
    }

    fn step(&mut self, s: &Step) -> Result<(), String> {
        if let Some(ready) = &s.ready {
            let limit = s.timeout_s.unwrap_or(30);
            let (mut server, log) = self.spawn(&s.run)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(limit) {
                if let Some(status) = server.0.try_wait().map_err(|e| e.to_string())? {
                    show_tail(&fs::read_to_string(&log).unwrap_or_default());
                    return Err(format!("stopped before it was ready ({status})"));
                }
                if let Ok((mut probe, _)) = self.spawn(ready)
                    && probe.0.wait().is_ok_and(|x| x.success())
                {
                    self.servers.push(server);
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            return Err(format!("not ready after {limit} s"));
        }
        let out = self.finish(&s.run, s.timeout_s)?;
        if let Some(see) = &s.see {
            expect(&out, see)?;
        }
        if let Some(path) = &s.makes
            && !self.repo().join(path).exists()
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
        let found: Vec<u64> = re.captures_iter(&out).filter_map(|m| m[1].parse().ok()).collect();
        match found.iter().sum() {
            0 if found.is_empty() => {
                show_tail(&out);
                Err("printed no count of passed checks".into())
            }
            0 => Err("passed 0 checks".into()),
            n => Ok(Some(n)),
        }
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

fn expect(out: &str, see: &str) -> Result<(), String> {
    if out.contains(see) {
        return Ok(());
    }
    show_tail(out);
    Err(format!("did not print \"{see}\""))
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
    for name in String::from_utf8_lossy(&out.stdout).split('\0').filter(|n| !n.is_empty()) {
        let (from, dest) = (root.join(name), to.join(name));
        let Ok(meta) = fs::symlink_metadata(&from) else { continue };
        if meta.is_dir() {
            eprintln!("note: submodule {name} is not copied");
            continue;
        }
        fs::create_dir_all(dest.parent().expect("joined path has a parent")).map_err(|e| e.to_string())?;
        let copied = if meta.is_symlink() {
            fs::read_link(&from).and_then(|t| std::os::unix::fs::symlink(t, &dest))
        } else {
            fs::copy(&from, &dest).map(|_| ())
        };
        copied.map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// Execute everything in reading order. A failure is recorded, not hidden, and once a
/// start step fails the later start steps and tasks are recorded as not reached.
pub fn all(r: &Readme, root: &Path) -> Result<BTreeMap<String, Outcome>, String> {
    let mut results = BTreeMap::new();
    let mut s = Session::new(root, &r.pass_env)?;
    let mut record = |key: String, label: &str, res: Result<Option<u64>, String>| {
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
        ok
    };
    let mut path_ok = true;
    if let Some(start) = &r.start {
        for (i, n) in start.needs.iter().enumerate() {
            let res = s.finish(&n.run, None).and_then(|o| expect(&o, &n.see)).map(|_| None);
            path_ok &= record(need_key(i), &n.what, res);
        }
        for (i, step) in start.steps.iter().enumerate() {
            let res = if path_ok { s.step(step).map(|_| None) } else { Err("not reached".into()) };
            path_ok &= record(step_key(i), &step.act, res);
        }
    }
    for (i, t) in r.tasks.iter().enumerate() {
        let res = if path_ok { s.step(t).map(|_| None) } else { Err("not reached".into()) };
        record(task_key(i), &t.act, res);
    }
    for c in &r.claims {
        let res = s.claim(c);
        record(claim_key(&c.id), &c.says, res);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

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
