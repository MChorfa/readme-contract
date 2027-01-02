//! Reads a README nobody generated and reports what would stop a reader.

use crate::rules;
use regex::Regex;
use std::path::{Component, Path};
use std::sync::LazyLock;

static TYPED_BADGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https?://(?:img\.shields\.io|shieldcn\.dev|(?:[a-z0-9-]+\.)?badgen\.net|[^\s/)"]*shield[^\s/)"]*)/(?:badge/([^\s)"'?>]+)|static/v1\?([^\s)"'>]+))"#).unwrap()
});
static PATH_IN_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_-][A-Za-z0-9_.-]*\.[A-Za-z0-9]{1,6}$").unwrap());
static MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>|!?\[([^\]]*)\]\([^)]*\)|https?://\S+").unwrap());

const FIRST_COMMAND_BY: usize = 40;

/// Split a line after the marks that open or close a code block. No marks, no block.
fn fence(line: &str) -> (&str, &str) {
    let count = |mark: char| line.chars().take_while(|c| *c == mark).count();
    let (mark, rest) = line.split_at(count('`').max(count('~')));
    // Three backticks and more on the same line are inline code.
    if mark.len() < 3 || (mark.starts_with('`') && rest.contains('`')) { ("", line) } else { (mark, rest) }
}

/// Findings as (line, message), in file order.
pub fn audit(text: &str, dir: &Path) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut open: Option<String> = None;
    let mut in_comment = false;
    let mut first_command = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        if let Some(start) = open.as_deref() {
            let (mark, rest) = fence(raw.trim_start());
            if mark.starts_with(start) && rest.trim().is_empty() {
                open = None;
            }
            continue;
        }
        let visible = if in_comment {
            let stripped = rules::strip_html_comments(raw, &mut in_comment);
            if stripped.trim().is_empty() {
                continue;
            }
            if !in_comment {
                let (mark, _) = fence(stripped.trim_start());
                if !mark.is_empty() {
                    open = Some(mark.to_owned());
                    first_command = first_command.or(Some(n));
                    continue;
                }
            }
            stripped
        } else {
            let (mark, _) = fence(raw.trim_start());
            if !mark.is_empty() {
                open = Some(mark.to_owned());
                first_command = first_command.or(Some(n));
                continue;
            }
            rules::strip_html_comments(raw, &mut in_comment)
        };
        for span in rules::code_spans(&visible) {
            if !PATH_IN_CODE.is_match(span) {
                continue;
            }
            let mut rel = span;
            while let Some(rest) = rel.strip_prefix("./") {
                rel = rest;
            }
            if Path::new(rel).components().any(|c| matches!(c, Component::ParentDir)) {
                continue;
            }
            // No such top folder means the path is probably in the reader's repository.
            let top = rel.split('/').next().unwrap_or_default();
            if !top.is_empty() && dir.join(top).exists() && !dir.join(rel).exists() {
                out.push((n, format!("A3 `{span}` does not exist here. Fix the path or cut the line.")));
            }
        }
        let no_code = rules::without_code(&visible);
        for c in TYPED_BADGE.captures_iter(&no_code) {
            let text = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
            out.push((n, format!("A1 badge \"{text}\" was typed by hand, so it stays green when it stops being true. Back it with a claim or remove it.")));
        }
        let mut plain = no_code;
        for _ in 0..4 {
            let next = MARKUP.replace_all(&plain, "$1").into_owned();
            if next == plain {
                break;
            }
            plain = next;
        }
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
