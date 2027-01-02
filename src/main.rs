mod audit;
mod badge;
mod model;
mod render;
mod rules;
mod run;

use model::{Lock, Readme};
use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;

const SOURCE: &str = "readme.yaml";
const LOCK: &str = "readme.lock.json";
const OUTPUT: &str = "README.md";
const MAX_LINES: usize = 160;

const USAGE: &str = "\
usage: readme <command>

  init <cli|service|library|spec>   write a starter readme.yaml
  run                               execute every command, then write README.md
  check                             fast: executes nothing, fails if README.md is stale
  audit <file.md>                   report problems in a README written by hand
  rules                             list the rules and who enforces each one
  schema                            print the JSON Schema for readme.yaml
  version                           print the version

exit status: 0 clean, 1 findings, 2 could not run
";

/// Findings are the reader's problem to fix; Broken means the tool could not do its job.
enum Stop {
    Findings(Vec<String>),
    Broken(String),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = Path::new(".");
    let done = match args[..] {
        ["init", kind] => init(root, kind),
        ["run"] => run_all(root),
        ["check"] => check(root),
        ["audit", file] => audit_file(Path::new(file)),
        ["rules"] => {
            for (id, what, by) in rules::TABLE {
                println!("{id}  {by:<6} {what}");
            }
            Ok(())
        }
        ["schema"] => {
            print!("{}", model::SCHEMA);
            Ok(())
        }
        ["version" | "--version" | "-V"] => {
            println!("readme {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["help" | "--help" | "-h"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ => Err(Stop::Broken(USAGE.into())),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(Stop::Findings(list)) => {
            list.iter().for_each(|f| eprintln!("{f}"));
            eprintln!("{} finding{}", list.len(), if list.len() == 1 { "" } else { "s" });
            ExitCode::from(1)
        }
        Err(Stop::Broken(why)) => {
            eprintln!("{why}");
            ExitCode::from(2)
        }
    }
}

fn read(path: &Path) -> Result<String, Stop> {
    fs::read_to_string(path).map_err(|e| Stop::Broken(format!("{}: {e}", path.display())))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), Stop> {
    let made = path.parent().map_or(Ok(()), fs::create_dir_all);
    made.and_then(|_| fs::write(path, bytes)).map_err(|e| Stop::Broken(format!("{}: {e}", path.display())))
}

fn init(root: &Path, kind: &str) -> Result<(), Stop> {
    let text = match kind {
        "cli" => include_str!("../templates/cli.yaml"),
        "service" => include_str!("../templates/service.yaml"),
        "library" => include_str!("../templates/library.yaml"),
        "spec" => include_str!("../templates/spec.yaml"),
        _ => return Err(Stop::Broken(format!("unknown kind \"{kind}\"\n\n{USAGE}"))),
    };
    let path = root.join(SOURCE);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| {
        if e.kind() == ErrorKind::AlreadyExists {
            Stop::Broken(format!("{SOURCE} already exists"))
        } else {
            Stop::Broken(format!("{}: {e}", path.display()))
        }
    })?;
    file.write_all(text.as_bytes()).map_err(|e| Stop::Broken(format!("{}: {e}", path.display())))?;
    println!("wrote {SOURCE}. Replace every FILL, then: readme run");
    Ok(())
}

fn load(root: &Path) -> Result<(String, Readme), Stop> {
    let source = read(&root.join(SOURCE))?;
    let prefix = |v: Vec<String>| Stop::Findings(v.into_iter().map(|f| format!("{SOURCE}: {f}")).collect());
    let r = model::load(&source).map_err(prefix)?;
    let found = rules::lint(&r, root);
    if found.is_empty() { Ok((source, r)) } else { Err(prefix(found)) }
}

fn failures(lock: &Lock) -> Vec<String> {
    let bad = lock.results.iter().filter(|(_, o)| !o.ok);
    bad.map(|(k, o)| format!("R2 {k}: {}", o.why.as_deref().unwrap_or("failed"))).collect()
}

fn too_long(text: &str) -> Option<String> {
    let n = text.lines().count();
    (n > MAX_LINES).then(|| format!("R3 {OUTPUT} is {n} lines. Move detail to docs/ and link it; the limit is {MAX_LINES}."))
}

fn run_all(root: &Path) -> Result<(), Stop> {
    let (source, r) = load(root)?;
    run::catch_signals();
    // Before the slow part, so a missing renderer costs seconds and not minutes.
    let shieldcn = match &r.badges {
        Some(_) => Some(badge::Shieldcn::start().map_err(Stop::Broken)?),
        None => None,
    };
    let results = run::all(&r, root).map_err(Stop::Broken)?;
    let badges = badge::draw_all(&r, shieldcn.as_ref(), &results).map_err(Stop::Broken)?;
    let lock = Lock {
        contract: model::CONTRACT,
        source_sha256: badge::sha256(source.as_bytes()),
        results,
        badge_sha256: badges.iter().map(|(p, b)| (p.clone(), badge::sha256(b))).collect(),
    };
    for (path, bytes) in &badges {
        write(&root.join(path), bytes)?;
    }
    let json = serde_json::to_string_pretty(&lock).expect("lock serializes") + "\n";
    write(&root.join(LOCK), json.as_bytes())?;
    let text = render::readme(&r, &lock);
    write(&root.join(OUTPUT), text.as_bytes())?;
    println!("wrote {OUTPUT}, {LOCK} and {} badge(s)", badges.len());
    let mut found = failures(&lock);
    found.extend(too_long(&text));
    if found.is_empty() { Ok(()) } else { Err(Stop::Findings(found)) }
}

fn check(root: &Path) -> Result<(), Stop> {
    let (source, r) = load(root)?;
    let stale = |what: &str| Stop::Findings(vec![format!("R1 {what}. Run: readme run")]);
    let raw = match fs::read_to_string(root.join(LOCK)) {
        Ok(raw) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(stale(&format!("{LOCK} is missing"))),
        Err(e) => return Err(Stop::Broken(format!("{LOCK}: {e}"))),
    };
    let lock: Lock = serde_json::from_str(&raw).map_err(|e| Stop::Broken(format!("{LOCK}: {e}")))?;
    if lock.contract != model::CONTRACT {
        return Err(stale(&format!("{LOCK} was written for another contract version")));
    }
    if lock.source_sha256 != badge::sha256(source.as_bytes()) {
        return Err(stale(&format!("{SOURCE} changed since the last run")));
    }
    // A result that is left out would hide a failure.
    if !lock.results.keys().eq(&model::keys(&r)) {
        return Err(stale(&format!("{LOCK} does not hold one result for each command in {SOURCE}")));
    }
    if let Some(why) = model::lock_issue(&r, &lock) {
        return Err(stale(&format!("{LOCK}: {why}")));
    }
    let text = render::readme(&r, &lock);
    let mut found = failures(&lock);
    if fs::read_to_string(root.join(OUTPUT)).ok().as_deref() != Some(&text) {
        found.push(format!("R1 {OUTPUT} differs from what {SOURCE} produces. Edit {SOURCE}, then: readme run"));
    }
    // Anyone can edit the lock, so its paths are compared and never opened or printed.
    let wanted: BTreeSet<String> = badge::wanted(&r).map(|(path, ..)| path).collect();
    if !lock.badge_sha256.keys().eq(&wanted) {
        found.push(format!("R1 {LOCK} does not list the badges {SOURCE} asks for. Run: readme run"));
    }
    for path in &wanted {
        let Some(want) = lock.badge_sha256.get(path) else { continue };
        if fs::read(root.join(path)).map(|b| badge::sha256(&b)).ok().as_ref() != Some(want) {
            found.push(format!("R1 {path} is missing or was edited. Run: readme run"));
        }
    }
    found.extend(too_long(&text));
    if found.is_empty() { Ok(()) } else { Err(Stop::Findings(found)) }
}

fn audit_file(path: &Path) -> Result<(), Stop> {
    let text = read(path)?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let found = audit::audit(&text, dir);
    let list: Vec<String> = found.iter().map(|(n, f)| format!("{}:{n}: {f}", path.display())).collect();
    if list.is_empty() { Ok(()) } else { Err(Stop::Findings(list)) }
}
