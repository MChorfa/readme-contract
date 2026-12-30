//! Reads a README nobody generated and reports what would stop a reader.

use crate::rules;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

static TYPED_BADGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https?://(?:img\.shields\.io|shieldcn\.dev|badgen\.net|[^\s/)"]*shield[^\s/)"]*)/badge/([^\s)"?]+)"#).unwrap()
});
static PATH_IN_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`((?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_-]+\.[a-z]{1,5})`").unwrap());
static MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>|!?\[([^\]]*)\]\([^)]*\)|https?://\S+").unwrap());

const FIRST_COMMAND_BY: usize = 40;

/// Findings as (line, message), in file order.
pub fn audit(text: &str, dir: &Path) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_code = false;
    let mut first_command = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let fence = raw.trim_start().starts_with("```");
        if fence {
            in_code = !in_code;
            if in_code && first_command.is_none() {
                first_command = Some(n);
            }
        }
        if fence || in_code {
            continue;
        }
        for c in TYPED_BADGE.captures_iter(raw) {
            out.push((n, format!("A1 badge \"{}\" was typed by hand, so it stays green when it stops being true. Back it with a claim or remove it.", &c[1])));
        }
        for c in PATH_IN_CODE.captures_iter(raw) {
            // No such top folder means the path is probably in the reader's repository.
            let top = c[1].split('/').next().unwrap_or_default();
            if dir.join(top).exists() && !dir.join(&c[1]).exists() {
                out.push((n, format!("A3 `{}` does not exist here. Fix the path or cut the line.", &c[1])));
            }
        }
        let plain = MARKUP.replace_all(raw, "$1");
        for part in plain.split('|') {
            out.extend(rules::prose(part, false).into_iter().map(|f| (n, f)));
        }
    }
    match first_command {
        Some(n) if n > FIRST_COMMAND_BY => out.push((n, format!("A2 the first command is on line {n}. Move it into the first {FIRST_COMMAND_BY}."))),
        None => out.push((1, "A2 there is no command to run. Show one, and what it prints.".into())),
        _ => {}
    }
    out.sort_by_key(|f| f.0);
    out
}
