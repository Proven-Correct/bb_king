//! Golden tests: exact HTML for known sources.
//!
//! `golden/agora.json` holds the cases of Agora's own test file under their old names,
//! with `differs` where the output is meant to be different. `golden/smf.json` covers the
//! rest of the dialect. The Python suite reads the same files.
//!
//! `golden/render.lock.json` ties every output to the render version. An output may only
//! change together with [`RENDER_VERSION`]. To record new cases, or all of them after
//! raising the version, run this file with `UPDATE_GOLDEN=1`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use bb_king::{Dialect, HtmlOptions, RENDER_VERSION, parse};
use serde_json::{Value, json};

struct Case {
    id: String,
    source: String,
    links: HashMap<String, String>,
    html: String,
}

fn path(name: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests/golden", name]
        .iter()
        .collect()
}

/// A string, or a list of `[text, count]` pairs for very repetitive ones.
fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(|p| {
                p[0].as_str()
                    .unwrap()
                    .repeat(p[1].as_u64().unwrap().try_into().unwrap())
            })
            .collect(),
        _ => panic!("not text: {value}"),
    }
}

fn cases(name: &str) -> Vec<Case> {
    let file = std::fs::read_to_string(path(&format!("{name}.json"))).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&file).unwrap();
    let links = |case: &Value| {
        let links = case
            .get("mention_links")
            .and_then(Value::as_object)
            .into_iter()
            .flatten();
        links.map(|(name, url)| (name.clone(), text(url))).collect()
    };
    cases
        .iter()
        .map(|case| Case {
            id: format!("{name}/{}", text(&case["id"])),
            source: text(&case["source"]),
            links: links(case),
            html: text(&case["html"]),
        })
        .collect()
}

fn check(name: &str) -> usize {
    let dialect = Dialect::smf().class_prefix("agora-").build().unwrap();
    let cases = cases(name);
    let mut failures = Vec::new();
    for case in &cases {
        let options = HtmlOptions {
            mention_links: case.links.clone(),
        };
        let html = parse(&case.source, &dialect).to_html(&options).unwrap();
        if html != case.html {
            let (expected, id) = (&case.html, &case.id);
            failures.push(format!(
                "{id}\n  expected {expected:.300}\n  got      {html:.300}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    cases.len()
}

#[test]
fn agora_cases() {
    // 79 tests in Agora, less the 6 for tags defined by regular expressions.
    assert_eq!(check("agora"), 73);
}

#[test]
fn smf_cases() {
    check("smf");
}

/// 64-bit FNV-1a. Only used to notice changes, so it need not resist attacks.
fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

#[test]
fn output_changes_only_with_the_render_version() {
    let lock_path = path("render.lock.json");
    let locked = std::fs::read_to_string(&lock_path).unwrap_or_else(|_| "{}".into());
    let locked: Value = serde_json::from_str(&locked).unwrap();
    let current: BTreeMap<String, String> = ["agora", "smf"]
        .iter()
        .flat_map(|name| cases(name))
        .map(|case| (case.id, digest(&case.html)))
        .collect();

    let same_version = locked["render_version"] == json!(RENDER_VERSION);
    if same_version {
        for (id, digest) in &current {
            let old = &locked["html"][id];
            assert!(
                old.is_null() || old == digest,
                "the output of {id} changed: raise RENDER_VERSION, then run with UPDATE_GOLDEN=1"
            );
        }
    }
    let new = json!({ "render_version": RENDER_VERSION, "html": current });
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(
            &lock_path,
            serde_json::to_string_pretty(&new).unwrap() + "\n",
        )
        .unwrap();
    } else {
        assert_eq!(locked, new, "run with UPDATE_GOLDEN=1 to record new cases");
    }
}
