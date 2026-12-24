//! Replays what Prism 1.23.0 gave for its own test fixtures (tests/probes/highlight-1.23,
//! written by tools/gen-highlight-probes.cjs with `BRRRTY_PRISM=1.23.0`).

use brrrty_prism::grammar::grammars_1_23;
use brrrty_prism::{AllLoaded, highlight};
use serde_json::Value;

#[test]
fn matches_node_1_23() {
    let g = grammars_1_23();
    assert_eq!(g.prism, "1.23.0");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/probes/highlight-1.23");
    let mut failures = Vec::new();
    let mut compared = 0;
    for f in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(f.unwrap().path()).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        let lang = file["language"].as_str().unwrap();
        for case in file["cases"].as_array().unwrap() {
            let code = case["code"].as_str().unwrap();
            let grammar = g.language(lang).unwrap();
            compared += 1;
            let got = highlight(code, grammar, lang, &mut AllLoaded::of(g));
            if got.as_deref().ok() != case["html"].as_str() {
                failures.push(format!("{} as {lang}: {got:?}", case["from"]));
            }
        }
    }
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} of {compared} differ:\n{}",
        failures.len(),
        failures[..failures.len().min(8)].join("\n")
    );
    assert!(compared > 80, "only {compared} cases");
}

/// The same, on random splices of the cases' lines: `BRRRTY_PRISM_FUZZ` names a file of
/// `{language, code, html}` lines that Node wrote with Prism 1.23.0.
#[test]
#[ignore = "needs output from Node"]
fn fuzz_matches_node_1_23() {
    let g = grammars_1_23();
    let lines = std::fs::read_to_string(std::env::var("BRRRTY_PRISM_FUZZ").unwrap()).unwrap();
    let (mut same, mut refused, mut wrong) = (0, 0, Vec::new());
    for line in lines.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let Some(html) = case["html"].as_str() else {
            continue;
        };
        let lang = case["language"].as_str().unwrap();
        let grammar = g.language(lang).unwrap();
        let code = case["code"].as_str().unwrap();
        match highlight(code, grammar, lang, &mut AllLoaded::of(g)) {
            Ok(got) if got == html => same += 1,
            Ok(got) => wrong.push(format!("{lang} {code:?}\n got {got:?}\nnode {html:?}")),
            Err(e) => {
                refused += 1;
                if refused < 4 {
                    println!("refused {lang} {code:?}: {}", e.0);
                }
            }
        }
    }
    println!("{same} same, {refused} refused, {} differ", wrong.len());
    assert!(
        wrong.is_empty(),
        "{}",
        wrong[..wrong.len().min(5)].join("\n\n")
    );
}
