//! Prose and honesty rules. `readme rules` prints TABLE, so this file is the only
//! place a rule is described.

use crate::model::Readme;
use regex::{Regex, RegexBuilder};
use std::path::Path;
use std::sync::LazyLock;

pub const TABLE: &[(&str, &str, &str)] = &[
    ("S1", "readme.yaml matches the schema", "run"),
    ("W1", "no marketing word or filler phrase", "lint"),
    ("W2", "no assurance word outside a checked claim or a limit", "lint"),
    ("W3", "no emoji", "lint"),
    ("W4", "no sentence over 25 words", "lint"),
    ("W5", "no placeholder text", "lint"),
    ("C1", "a claim's command can fail: no echo, printf, `|| true`", "lint"),
    ("C2", "a claim about tests says how many passed", "lint"),
    ("C3", "claim ids are unique", "lint"),
    ("L1", "every local link points at a file that exists", "lint"),
    ("R1", "README.md, the lock and the badges match readme.yaml", "check"),
    ("R2", "every recorded result passed", "check"),
    ("R3", "README.md is at most 160 lines", "check"),
    ("A1", "no badge whose text was typed by hand", "audit"),
    ("A2", "a command appears in the first 40 lines", "audit"),
    ("A3", "every file named in backticks exists, if its top folder does", "audit"),
    ("H1", "each claim is no stronger than its command", "human"),
    ("H2", "the first result is one a reader wants", "human"),
];

/// Said of almost anything, so they tell a reader nothing.
const FILLER: &[&str] = &[
    "at its core", "battle-tested", "best-in-class", "blazing", "blazingly", "comprehensive",
    "cutting-edge", "delve", "effortless", "effortlessly", "elegant", "empower", "empowers",
    "enterprise-grade", "feature-rich", "game-changer", "game-changing",
    "harness the power", "in today's", "industry-leading", "innovative", "it's worth noting",
    "leverage", "leverages", "leveraging", "lightning-fast", "look no further", "modern",
    "next-generation", "not just", "out of the box", "powerful", "revolutionary", "rich set of",
    "robust", "seamless", "seamlessly", "sleek", "state-of-the-art", "streamline", "streamlined",
    "supercharge", "unleash", "whether you're", "world-class",
];

/// Conclusions that need evidence.
const ASSURANCE: &[&str] = &[
    "airgap-ready", "air-gap ready", "airgap ready", "certified", "compliant", "ensure", "ensures",
    "guarantee", "guaranteed", "guarantees", "hardened", "production-ready", "secure", "securely",
    "slsa level", "tamper-proof", "unbreakable", "verified", "zero-trust", "100%",
];

fn word_re(words: &[&str]) -> Regex {
    let alt: Vec<String> = words.iter().map(|w| regex::escape(w)).collect();
    // \b fails next to '%', so the end of a term is "not followed by a word character".
    RegexBuilder::new(&format!(r"(?:^|[^\w-])({})(?:$|[^\w-])", alt.join("|")))
        .case_insensitive(true)
        .build()
        .expect("word list compiles")
}

static FILLER_RE: LazyLock<Regex> = LazyLock::new(|| word_re(FILLER));
static ASSURANCE_RE: LazyLock<Regex> = LazyLock::new(|| word_re(ASSURANCE));
static PLACEHOLDER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(TODO|TBD|FIXME|FILL)\b|(?i:lorem ipsum|coming soon|<your[-_ ])").unwrap()
});
static EMOJI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\x{1F000}-\x{1FAFF}\x{2600}-\x{27BF}\x{2B50}\x{2B55}\x{FE0F}]").unwrap()
});
static CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`]*`").unwrap());
static TEST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\btests?\b").unwrap());
static CANT_FAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\b(echo|printf)\b|(\|\||;)\s*(true|:)\s*$|^\s*(true|:)\s*$").unwrap()
});

const MAX_WORDS: usize = 25;

/// `assured` is true where an assurance word is allowed: the text of a checked claim,
/// or a limit, which is where "not certified" belongs.
pub fn prose(text: &str, assured: bool) -> Vec<String> {
    let mut out = Vec::new();
    let plain = CODE_RE.replace_all(text, "code");
    if let Some(c) = FILLER_RE.captures(&plain) {
        out.push(format!("W1 \"{}\" tells the reader nothing. Say what it does, or cut it.", &c[1]));
    }
    if !assured && let Some(c) = ASSURANCE_RE.captures(&plain) {
        out.push(format!("W2 \"{}\" needs evidence. Make it a claim with a command, or cut it.", &c[1]));
    }
    if EMOJI_RE.is_match(&plain) {
        out.push("W3 emoji. Use a word.".into());
    }
    for s in plain.split_inclusive(['.', '?', '!', ':', ';']).collect::<Vec<_>>().iter() {
        let n = s.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count();
        if n > MAX_WORDS {
            out.push(format!("W4 sentence of {n} words. Split it at {MAX_WORDS}."));
        }
    }
    if let Some(m) = PLACEHOLDER_RE.find(&plain) {
        out.push(format!("W5 placeholder \"{}\". Fill it in or remove the field.", m.as_str()));
    }
    out
}

pub fn lint(r: &Readme, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut text = |at: String, s: &str, assured: bool| {
        out.extend(prose(s, assured).into_iter().map(|f| {
            let (id, rest) = f.split_once(' ').expect("finding starts with a rule id");
            format!("{id} {at}: {rest}")
        }));
    };
    text("/summary".into(), &r.summary, false);
    text("/stage/means".into(), &r.stage.means, false);
    text("/owner".into(), &r.owner, false);
    text("/license/name".into(), &r.license.name, false);
    for (i, s) in r.use_when.iter().enumerate() {
        text(format!("/use_when/{i}"), s, false);
    }
    for (i, s) in r.avoid_when.iter().enumerate() {
        text(format!("/avoid_when/{i}"), s, false);
    }
    if let Some(start) = &r.start {
        for (i, n) in start.needs.iter().enumerate() {
            text(format!("/start/needs/{i}"), &n.what, false);
        }
        for (i, s) in start.steps.iter().enumerate() {
            text(format!("/start/steps/{i}"), &s.act, false);
            text(format!("/start/steps/{i}/run"), &placeholder_only(&s.run), true);
        }
    }
    for (i, s) in r.tasks.iter().enumerate() {
        text(format!("/tasks/{i}"), &s.act, false);
        text(format!("/tasks/{i}/run"), &placeholder_only(&s.run), true);
    }
    for (i, c) in r.claims.iter().enumerate() {
        text(format!("/claims/{i}"), &c.says, true);
        text(format!("/claims/{i}/run"), &placeholder_only(&c.run), true);
    }
    for (i, s) in r.limits.iter().enumerate() {
        text(format!("/limits/{i}"), s, true);
    }
    for (i, l) in r.links.iter().enumerate() {
        text(format!("/links/{i}"), &l.why, false);
    }

    for (i, c) in r.claims.iter().enumerate() {
        if CANT_FAIL_RE.is_match(&c.run) {
            out.push(format!("C1 /claims/{i}: this command can print its own answer or hide a failure. Run the real check."));
        }
        if TEST_RE.is_match(&c.says) && c.count.is_none() {
            out.push(format!("C2 /claims/{i}: it mentions tests. Use `by: tested` and capture how many passed with `count`."));
        }
        if let Some(re) = &c.count
            && Regex::new(re).map(|x| x.captures_len() != 2).unwrap_or(true)
        {
            out.push(format!("S1 /claims/{i}/count: needs a valid regular expression with exactly one capture group."));
        }
        if r.claims[..i].iter().any(|p| p.id == c.id) {
            out.push(format!("C3 /claims/{i}: id \"{}\" is already used.", c.id));
        }
    }

    let files = r.links.iter().map(|l| l.to.as_str()).chain(r.license.file.as_deref());
    for to in files {
        let path = to.split('#').next().unwrap_or_default();
        if !to.contains("://") && !path.is_empty() && !root.join(path).exists() {
            out.push(format!("L1 {to}: no such file. Fix the path or drop the link."));
        }
    }
    out
}

/// Commands are not prose: keep only what W5 looks at.
fn placeholder_only(run: &str) -> String {
    PLACEHOLDER_RE.find(run).map(|m| m.as_str().to_string()).unwrap_or_default()
}
