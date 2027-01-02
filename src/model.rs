//! Typed view of readme.yaml and readme.lock.json. The JSON Schema decides what is
//! valid; these types only give the rest of the program names for it.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

pub const SCHEMA: &str = include_str!("../schema/readme.schema.json");

static VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema: serde_json::Value = serde_json::from_str(SCHEMA).expect("embedded schema is JSON");
    jsonschema::validator_for(&schema).expect("embedded schema compiles")
});

/// The version of both file formats. The schema accepts no other in readme.yaml.
pub const CONTRACT: u32 = 1;

#[derive(Debug, Deserialize)]
pub struct Readme {
    pub name: String,
    pub summary: String,
    pub stage: Stage,
    pub use_when: Vec<String>,
    pub avoid_when: Vec<String>,
    pub start: Option<Start>,
    #[serde(default)]
    pub tasks: Vec<Step>,
    #[serde(default)]
    pub claims: Vec<Claim>,
    pub limits: Vec<String>,
    #[serde(default)]
    pub links: Vec<Link>,
    pub owner: String,
    pub license: License,
    pub badges: Option<Badges>,
    #[serde(default)]
    pub pass_env: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Stage {
    pub is: String,
    pub means: String,
}

#[derive(Debug, Deserialize)]
pub struct Start {
    #[serde(default)]
    pub needs: Vec<Need>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
pub struct Need {
    pub what: String,
    pub run: String,
    pub see: String,
}

#[derive(Debug, Deserialize)]
pub struct Step {
    #[serde(rename = "do")]
    pub act: String,
    pub run: String,
    pub see: Option<String>,
    pub makes: Option<String>,
    pub ready: Option<String>,
    pub timeout_s: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct Claim {
    pub id: String,
    pub says: String,
    pub by: String,
    pub run: String,
    pub see: Option<String>,
    pub count: Option<String>,
    pub badge: Option<String>,
    pub timeout_s: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct Link {
    pub to: String,
    #[serde(rename = "for")]
    pub why: String,
}

#[derive(Debug, Deserialize)]
pub struct License {
    pub name: String,
    pub file: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Badges {
    pub dir: String,
}

/// What the last `readme run` saw. Holds no time, host or commit, so running it
/// again on unchanged behaviour changes nothing and CI can compare with git diff.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub contract: u32,
    pub source_sha256: String,
    pub results: BTreeMap<String, Outcome>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub badge_sha256: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

pub fn need_key(i: usize) -> String {
    format!("need.{}", i + 1)
}
pub fn step_key(i: usize) -> String {
    format!("start.{}", i + 1)
}
pub fn task_key(i: usize) -> String {
    format!("task.{}", i + 1)
}
pub fn claim_key(id: &str) -> String {
    format!("claim.{id}")
}

/// The key of every result a run of this contract records.
pub fn keys(r: &Readme) -> BTreeSet<String> {
    let (needs, steps) = r.start.as_ref().map_or((0, 0), |s| (s.needs.len(), s.steps.len()));
    let numbered = (0..needs).map(need_key).chain((0..steps).map(step_key)).chain((0..r.tasks.len()).map(task_key));
    numbered.chain(r.claims.iter().map(|c| claim_key(&c.id))).collect()
}

/// Check that every recorded outcome has a shape that agrees with readme.yaml.
pub fn lock_issue(r: &Readme, lock: &Lock) -> Option<String> {
    let counted: BTreeSet<String> = r.claims.iter().filter(|c| c.count.is_some()).map(|c| claim_key(&c.id)).collect();
    for (key, o) in &lock.results {
        if o.ok {
            if o.why.is_some() {
                return Some(format!("{key} passed but carries a failure reason"));
            }
            if counted.contains(key) && !matches!(o.count, Some(n) if n > 0) {
                return Some(format!("{key} passed without a positive count"));
            }
            if !counted.contains(key) && o.count.is_some() {
                return Some(format!("{key} carries a count that readme.yaml does not ask for"));
            }
        } else if o.count.is_some() {
            return Some(format!("{key} failed but carries a count"));
        }
    }
    None
}

/// Parse and validate. On failure returns one finding per schema violation.
pub fn load(source: &str) -> Result<Readme, Vec<String>> {
    // Read as YAML first: going straight to JSON keeps the last of two equal keys and drops the other.
    let value = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(source)
        .and_then(serde_yaml_ng::from_value::<serde_json::Value>)
        .map_err(|e| vec![format!("S1 not valid YAML: {e}")])?;
    let errors: Vec<String> = VALIDATOR
        .iter_errors(&value)
        .map(|e| {
            let at = e.instance_path().to_string();
            let at = if at.is_empty() { "/".into() } else { at };
            format!("S1 {at}: {e}")
        })
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    serde_json::from_value(value).map_err(|e| vec![format!("S1 {e}")])
}
