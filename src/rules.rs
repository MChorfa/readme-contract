//! Prose and honesty rules. `readme rules` prints TABLE, so this file is the only
//! place a rule is described.

use crate::model::Readme;
use regex::{Regex, RegexBuilder};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

pub const TABLE: &[(&str, &str, &str)] = &[
    ("S1", "readme.yaml matches the schema", "run"),
    ("W1", "no marketing word or filler phrase", "lint"),
    ("W2", "no assurance word outside a checked claim or a limit", "lint"),
    ("W3", "no emoji", "lint"),
    ("W4", "no sentence over 25 words", "lint"),
    ("W5", "no placeholder text", "lint"),
    ("W6", "no image, HTML tag or HTML comment in a text", "lint"),
    ("C1", "a claim's command can fail: no echo, printf, `|| true`, `exit 0`", "lint"),
    ("C2", "a claim about tests says how many passed", "lint"),
    ("C3", "claim ids are unique", "lint"),
    ("L1", "every local link points at a file git can see", "lint"),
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
    Regex::new(r"[\x{1F000}-\x{1FAFF}\x{2600}-\x{27BF}\x{231A}\x{231B}\x{23E9}-\x{23F3}\x{23F8}-\x{23FA}\x{2B50}\x{2B55}\x{FE0F}]").unwrap()
});
static MARKUP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[|</?[A-Za-z][A-Za-z0-9-]*[\s/>]|<!--|<!\[CDATA\[|<\?").unwrap());
static TEST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\btests?\b").unwrap());
static CANT_FAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)\b(echo|printf)\b|\bset\s+(?:\+[a-zA-Z]*e[a-zA-Z]*|\+o\s+(?:errexit|pipefail))\b|(?:(?:\|\||;)\s*|^\s*)(?:(?:/[A-Za-z0-9_./-]+/)?true|:|exit\s+0)(?:$|[\s;|&)#])",
    )
    .unwrap()
});

const MAX_WORDS: usize = 25;

pub(crate) enum Inline<'a> {
    Text(&'a str),
    Code { raw: &'a str, inner: &'a str },
}

/// Split text into plain chunks and CommonMark inline code spans.
pub(crate) fn inline_pieces(text: &str) -> Vec<Inline<'_>> {
    let mut out = Vec::new();
    let (mut text_start, mut i) = (0, 0);
    let bytes = text.as_bytes();
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                let rest = &text[i..];
                i += rest.chars().take(2).map(char::len_utf8).sum::<usize>();
            }
            b'`' => {
                let rest = &text[i..];
                let n = ticks(rest);
                let after = &rest[n..];
                if let Some(end) = span_end(after, n) {
                    if i > text_start {
                        out.push(Inline::Text(&text[text_start..i]));
                    }
                    let raw = &rest[..n + end];
                    let mut inner = &after[..end - n];
                    if inner.len() >= 2 && inner.starts_with(' ') && inner.ends_with(' ') && inner.bytes().any(|b| b != b' ') {
                        inner = &inner[1..inner.len() - 1];
                    }
                    out.push(Inline::Code { raw, inner });
                    i += n + end;
                    text_start = i;
                } else {
                    i += n;
                }
            }
            _ => i += 1,
        }
    }
    if text_start < text.len() {
        out.push(Inline::Text(&text[text_start..]));
    }
    out
}

/// Replace each code span with the word "code". This finds spans the way GitHub does. A
/// simpler match would skip over an image that only looks as if it were inside one.
pub(crate) fn without_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in inline_pieces(text) {
        match piece {
            Inline::Text(t) => out.push_str(t),
            Inline::Code { .. } => out.push_str("code"),
        }
    }
    out
}

/// Extract each inline code span's content using the same CommonMark rules as `without_code`.
pub(crate) fn code_spans(text: &str) -> Vec<&str> {
    inline_pieces(text)
        .into_iter()
        .filter_map(|p| match p {
            Inline::Code { inner, .. } => Some(inner),
            Inline::Text(_) => None,
        })
        .collect()
}

/// Strip HTML comments across lines while leaving `<!--` inside inline code untouched.
pub(crate) fn strip_html_comments(line: &str, in_comment: &mut bool) -> String {
    let (mut out, mut rest) = (String::new(), line);
    while !rest.is_empty() {
        if *in_comment {
            let Some(end) = rest.find("-->") else { return out };
            *in_comment = false;
            rest = &rest[end + 3..];
            continue;
        }
        let (mut consumed, mut opened) = (0, None);
        for piece in inline_pieces(rest) {
            match piece {
                Inline::Code { raw, .. } => {
                    out.push_str(raw);
                    consumed += raw.len();
                }
                Inline::Text(t) => {
                    if let Some(at) = t.find("<!--") {
                        out.push_str(&t[..at]);
                        opened = Some(consumed + at + 4);
                        break;
                    }
                    out.push_str(t);
                    consumed += t.len();
                }
            }
        }
        match opened {
            Some(offset) => {
                *in_comment = true;
                rest = &rest[offset..];
            }
            None => break,
        }
    }
    out
}

/// Split prose at sentence punctuation only when followed by closing quotes/brackets or whitespace/end.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if !matches!(ch, '.' | '?' | '!' | ':' | ';') {
            continue;
        }
        let rest = &text[i + ch.len_utf8()..];
        let trimmed = rest.trim_start_matches(['"', '\'', ')', ']', '\u{201D}', '\u{2019}']);
        if trimmed.is_empty() || trimmed.starts_with(char::is_whitespace) {
            out.push(&text[start..i + ch.len_utf8()]);
            start = i + ch.len_utf8();
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// How many backticks `text` starts with.
fn ticks(text: &str) -> usize {
    text.bytes().take_while(|b| *b == b'`').count()
}

/// A code span ends at the next run of exactly as many backticks as it began with.
fn span_end(text: &str, open: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(i) = text[at..].find('`') {
        let n = ticks(&text[at + i..]);
        at += i + n;
        if n == open {
            return Some(at);
        }
    }
    None
}

/// `assured` is true where an assurance word is allowed: the text of a checked claim,
/// or a limit, which is where "not certified" belongs.
pub fn prose(text: &str, assured: bool) -> Vec<String> {
    let mut out = Vec::new();
    let plain = without_code(text);
    if let Some(c) = FILLER_RE.captures(&plain) {
        out.push(format!("W1 \"{}\" tells the reader nothing. Say what it does, or cut it.", &c[1]));
    }
    if !assured && let Some(c) = ASSURANCE_RE.captures(&plain) {
        out.push(format!("W2 \"{}\" needs evidence. Make it a claim with a command, or cut it.", &c[1]));
    }
    if EMOJI_RE.is_match(&plain) {
        out.push("W3 emoji. Use a word.".into());
    }
    for s in sentences(&plain) {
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
    let text = |out: &mut Vec<String>, at: String, s: &str, assured: bool| {
        if MARKUP_RE.is_match(&without_code(s)) {
            out.push(format!("W6 {at}: image or HTML. For a badge, give a claim a `badge` label. Otherwise use plain text."));
        }
        out.extend(prose(s, assured).into_iter().map(|f| {
            let (id, rest) = f.split_once(' ').expect("finding starts with a rule id");
            format!("{id} {at}: {rest}")
        }));
    };
    let check_placeholder = |out: &mut Vec<String>, at: String, s: &str| {
        if let Some(m) = PLACEHOLDER_RE.find(s) {
            out.push(format!("W5 {at}: placeholder \"{}\". Fill it in or remove the field.", m.as_str()));
        }
    };
    check_placeholder(&mut out, "/name".into(), &r.name);
    text(&mut out, "/summary".into(), &r.summary, false);
    text(&mut out, "/stage/means".into(), &r.stage.means, false);
    text(&mut out, "/owner".into(), &r.owner, false);
    text(&mut out, "/license/name".into(), &r.license.name, false);
    if let Some(file) = &r.license.file {
        check_placeholder(&mut out, "/license/file".into(), file);
    }
    if let Some(badges) = &r.badges {
        check_placeholder(&mut out, "/badges/dir".into(), &badges.dir);
    }
    for (i, s) in r.use_when.iter().enumerate() {
        text(&mut out, format!("/use_when/{i}"), s, false);
    }
    for (i, s) in r.avoid_when.iter().enumerate() {
        text(&mut out, format!("/avoid_when/{i}"), s, false);
    }
    if let Some(start) = &r.start {
        for (i, n) in start.needs.iter().enumerate() {
            text(&mut out, format!("/start/needs/{i}"), &n.what, false);
            check_placeholder(&mut out, format!("/start/needs/{i}/run"), &n.run);
            check_placeholder(&mut out, format!("/start/needs/{i}/see"), &n.see);
        }
        for (i, s) in start.steps.iter().enumerate() {
            text(&mut out, format!("/start/steps/{i}"), &s.act, false);
            check_placeholder(&mut out, format!("/start/steps/{i}/run"), &s.run);
            if let Some(see) = &s.see {
                check_placeholder(&mut out, format!("/start/steps/{i}/see"), see);
            }
            if let Some(makes) = &s.makes {
                check_placeholder(&mut out, format!("/start/steps/{i}/makes"), makes);
            }
            if let Some(ready) = &s.ready {
                check_placeholder(&mut out, format!("/start/steps/{i}/ready"), ready);
            }
        }
    }
    for (i, s) in r.tasks.iter().enumerate() {
        text(&mut out, format!("/tasks/{i}"), &s.act, false);
        check_placeholder(&mut out, format!("/tasks/{i}/run"), &s.run);
        if let Some(see) = &s.see {
            check_placeholder(&mut out, format!("/tasks/{i}/see"), see);
        }
        if let Some(makes) = &s.makes {
            check_placeholder(&mut out, format!("/tasks/{i}/makes"), makes);
        }
        if let Some(ready) = &s.ready {
            check_placeholder(&mut out, format!("/tasks/{i}/ready"), ready);
        }
    }
    for (i, c) in r.claims.iter().enumerate() {
        text(&mut out, format!("/claims/{i}"), &c.says, true);
        check_placeholder(&mut out, format!("/claims/{i}/run"), &c.run);
        if let Some(see) = &c.see {
            check_placeholder(&mut out, format!("/claims/{i}/see"), see);
        }
        if let Some(badge) = &c.badge {
            check_placeholder(&mut out, format!("/claims/{i}/badge"), badge);
        }
    }
    for (i, s) in r.limits.iter().enumerate() {
        text(&mut out, format!("/limits/{i}"), s, true);
    }
    for (i, l) in r.links.iter().enumerate() {
        text(&mut out, format!("/links/{i}"), &l.why, false);
        check_placeholder(&mut out, format!("/links/{i}/to"), &l.to);
    }

    for (i, c) in r.claims.iter().enumerate() {
        if CANT_FAIL_RE.is_match(&c.run) {
            out.push(format!("C1 /claims/{i}: this command can print its own answer or hide a failure. Run the real check."));
        }
        if TEST_RE.is_match(&without_code(&c.says)) && (c.count.is_none() || c.by == "scanned") {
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
        let path = to.split(['#', '?']).next().unwrap_or_default();
        if to.starts_with("https://") || to.starts_with("http://") || to.starts_with("mailto:") || path.is_empty() {
            continue;
        }
        if !root.join(path).exists() {
            out.push(format!("L1 {to}: no such file. Fix the path or drop the link."));
        } else if !git_sees(root, path) {
            out.push(format!("L1 {to}: git ignores this file or it is outside the repository, so other readers get a dead link."));
        }
    }
    out
}

/// Only files or non-empty directories that lie inside the repo and that git lists count as visible.
fn git_sees(root: &Path, path: &str) -> bool {
    let inside = std::fs::canonicalize(root)
        .and_then(|base| std::fs::canonicalize(root.join(path)).map(|target| target.starts_with(base)))
        .unwrap_or(false);
    if !inside {
        return false;
    }
    let out = Command::new("git")
        .args(["--literal-pathspecs", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", path])
        .current_dir(root)
        .output();
    out.is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
}
