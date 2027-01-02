//! One badge per claim, drawn by a local shieldcn in offline mode. The message comes from
//! the recorded result, so no one can type "passing".

use crate::model::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Dark fills with white text: readable on GitHub's light and dark pages alike.
const STYLE: &str = "wcag=3&size=sm";
const MAX_RESPONSE: u64 = 1024 * 1024;

pub fn message(o: &Outcome) -> String {
    match (o.ok, o.count) {
        (true, Some(n)) => format!("{n} passed"),
        (true, None) => "passing".into(),
        (false, _) => "failing".into(),
    }
}

pub fn file(dir: &str, id: &str) -> String {
    format!("{dir}/{id}.svg")
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub struct Shieldcn {
    child: Child,
    port: u16,
}

impl Drop for Shieldcn {
    fn drop(&mut self) {
        if let Ok(pgid) = i32::try_from(self.child.id())
            && pgid > 0
        {
            // SAFETY: kill(2) with a negative pid signals the group we created at spawn.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
        let _ = self.child.wait();
    }
}

impl Shieldcn {
    pub fn start() -> Result<Self, String> {
        let bin = std::env::var("SHIELDCN").unwrap_or_else(|_| "shieldcn".into());
        // shieldcn has no "pick a port" option, so find a free one and hand it over.
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| e.to_string())?
            .port();
        let child = Command::new(&bin)
            .args(["serve", "--offline", "--host", "127.0.0.1", "--port", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {bin}: {e}. Put shieldcn on PATH, set SHIELDCN, or remove `badges`."))?;
        let mut s = Shieldcn { child, port };
        for _ in 0..100 {
            crate::run::interrupted()?;
            if let Ok(Some(status)) = s.child.try_wait() {
                return Err(format!("{bin} stopped at start-up ({status})"));
            }
            if s.get("/health").is_ok_and(|b| {
                serde_json::from_slice::<serde_json::Value>(&b).ok().is_some_and(|v| v["status"] == "ok")
            }) {
                return Ok(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!("{bin} did not answer on port {port} within 5 s"))
    }

    fn get(&self, path: &str) -> Result<Vec<u8>, String> {
        let io = |e: std::io::Error| format!("shieldcn {path}: {e}");
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut conn = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(io)?;
        conn.set_read_timeout(Some(Duration::from_secs(5))).map_err(io)?;
        conn.set_write_timeout(Some(Duration::from_secs(5))).map_err(io)?;
        // One write: shieldcn reads a request with a single recv, so a split one is cut short.
        let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        conn.write_all(request.as_bytes()).map_err(io)?;
        let mut raw = Vec::new();
        conn.take(MAX_RESPONSE + 1).read_to_end(&mut raw).map_err(io)?;
        if raw.len() as u64 > MAX_RESPONSE {
            return Err(format!("shieldcn {path}: response too large"));
        }
        let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("shieldcn sent no headers")?;
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let body = raw[end + 4..].to_vec();
        let ok_status = head.lines().next().is_some_and(|l| l == "HTTP/1.1 200" || l.starts_with("HTTP/1.1 200 "));
        let length = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok())?
            });
        if !ok_status || length != Some(body.len()) {
            return Err(format!("shieldcn {path}: incomplete or failed response"));
        }
        Ok(body)
    }

    fn draw(&self, label: &str, message: &str, ok: bool) -> Result<Vec<u8>, String> {
        let color = if ok { "green" } else { "red" };
        let path = format!("/badge/{}-{}-{color}", escape(label), escape(message));
        // shieldcn answers 200 with an "invalid" badge when it cannot parse a path, so read
        // the JSON form back and compare before trusting the picture.
        let json: serde_json::Value =
            serde_json::from_slice(&self.get(&format!("{path}.json"))?).map_err(|e| e.to_string())?;
        if json["label"] != label || json["message"] != message {
            return Err(format!("shieldcn read \"{label}: {message}\" as {json}"));
        }
        let svg = self.get(&format!("{path}.svg?{STYLE}"))?;
        if !svg.starts_with(b"<svg") {
            return Err(format!("shieldcn {path}: not an SVG"));
        }
        Ok(svg)
    }
}

/// Write text as one part of a badge path. shieldcn reads `--` as a hyphen and `__` as an underscore.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'-' => out.push_str("--"),
            b'_' => out.push_str("__"),
            b if b.is_ascii_alphanumeric() => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Every badge readme.yaml asks for: file path, claim, label. The schema keeps `dir` and
/// `id` free of dots and leading slashes, so the paths stay inside the repository.
pub fn wanted(r: &Readme) -> impl Iterator<Item = (String, &Claim, &str)> {
    r.badges.iter().flat_map(|b| {
        r.claims.iter().filter_map(|c| Some((file(&b.dir, &c.id), c, c.badge.as_deref()?)))
    })
}

/// Draw every badge. Returns file path -> bytes.
pub fn draw_all(
    r: &Readme,
    shieldcn: Option<&Shieldcn>,
    results: &BTreeMap<String, Outcome>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut out = BTreeMap::new();
    let Some(shieldcn) = shieldcn else { return Ok(out) };
    for (path, c, label) in wanted(r) {
        let o = &results[&claim_key(&c.id)];
        out.insert(path, shieldcn.draw(label, &message(o), o.ok)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn escape_handles_separators_and_utf8() {
        assert_eq!(escape("pre-prod_1.0 tests"), "pre--prod__1%2E0%20tests");
        assert_eq!(escape("pré"), "pr%C3%A9");
    }
}
