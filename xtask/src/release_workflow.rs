//! Checks on `.github/workflows/release.yml`, which only runs on a tag or by
//! hand, and on the workflow that retries it, so a mistake in either shows up
//! in the middle of a release.

use std::collections::BTreeMap;

const WORKFLOW: &str = include_str!("../../.github/workflows/release.yml");
const RETRY: &str = include_str!("../../.github/workflows/release-retry.yml");

/// The jobs that publish. Every other job builds or tests.
const PUBLISHING: [&str; 3] = ["release", "publish", "crates"];

#[derive(Default)]
struct Job {
    needs: Vec<String>,
    condition: String,
}

/// The `needs` and `if` of each job, read from the layout the workflow uses:
/// jobs indented two spaces, their keys four, `needs` on one line and `if`
/// on one line or folded (`>-`) over the more deeply indented ones.
fn jobs() -> BTreeMap<String, Job> {
    let mut jobs = BTreeMap::<String, Job>::new();
    let mut name = String::new();
    let mut folding = false;
    let lines = WORKFLOW.lines().skip_while(|line| *line != "jobs:").skip(1);
    for line in lines {
        let text = line.trim();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 2 {
            name = text.trim_end_matches(':').to_owned();
            jobs.insert(name.clone(), Job::default());
            continue;
        }
        let job = jobs.get_mut(&name).expect("a key outside a job");
        if folding && indent > 4 {
            if !job.condition.is_empty() {
                job.condition.push(' ');
            }
            job.condition.push_str(text);
            continue;
        }
        folding = false;
        if indent != 4 {
            continue;
        }
        if let Some(needs) = text.strip_prefix("needs:") {
            let needs = needs.trim().trim_start_matches('[').trim_end_matches(']');
            assert!(!needs.is_empty(), "{name}: write `needs` on one line");
            job.needs = needs.split(',').map(|n| n.trim().to_owned()).collect();
        } else if let Some(condition) = text.strip_prefix("if:") {
            match condition.trim() {
                ">-" => folding = true,
                condition => job.condition = condition.to_owned(),
            }
        }
    }
    jobs
}

/// The terms of `condition` joined by `&&` outside parentheses. All of them
/// must hold, so this refuses an `||` out there.
fn conjuncts(condition: &str) -> Vec<&str> {
    let condition = condition
        .strip_prefix("${{")
        .and_then(|c| c.strip_suffix("}}"))
        .unwrap_or(condition);
    let (mut terms, mut depth, mut start) = (Vec::new(), 0, 0);
    for (at, c) in condition.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '&' if depth == 0 && condition[at..].starts_with("&&") => {
                terms.push(condition[start..at].trim());
                start = at + 2;
            }
            '|' => assert!(depth > 0, "`||` outside parentheses: {condition}"),
            _ => {}
        }
    }
    terms.push(condition[start..].trim());
    terms
}

/// GitHub's Intel macOS runners are often never handed out.
#[test]
fn no_job_needs_an_intel_runner() {
    for line in WORKFLOW.lines() {
        assert!(
            line.trim_start().starts_with('#') || !line.contains("-intel"),
            "release.yml asks for an Intel runner: {line}"
        );
    }
}

/// A version on crates.io can't be taken back, so it must not get there
/// after a build or test job that was cancelled (a runner that never came)
/// or skipped because of one. `failure()` is false for both.
#[test]
fn crates_wait_for_every_build_and_test_job() {
    let jobs = jobs();
    let crates = &jobs["crates"];
    let terms = conjuncts(&crates.condition);
    for name in jobs.keys().filter(|n| !PUBLISHING.contains(&n.as_str())) {
        assert!(crates.needs.contains(name), "crates does not need {name}");
        let term = format!("needs.{name}.result == 'success'");
        assert!(
            terms.contains(&term.as_str()),
            "crates can publish without {term}: {}",
            crates.condition
        );
    }
    // The GitHub Release is skipped in a dry run, and only there.
    assert!(crates.needs.contains(&"release".to_owned()));
    let release = "(needs.release.result == 'success' || \
                   (github.event_name != 'push' && needs.release.result == 'skipped'))";
    assert!(
        terms.contains(&release),
        "crates can publish without the GitHub Release: {}",
        crates.condition
    );
}

/// `workflow_run` finds the release by its name: renamed, nothing would be
/// retried and nothing would say so.
#[test]
fn the_retry_watches_the_release_by_its_name() {
    let name = WORKFLOW
        .lines()
        .find_map(|line| line.strip_prefix("name: "))
        .expect("release.yml has no name");
    let watched = format!("workflows: [{name}]");
    assert!(
        RETRY.lines().any(|line| line.trim() == watched),
        "release-retry.yml does not say `{watched}`"
    );
}

/// A rerun keeps the artifacts of the attempts before it, and uploading one of
/// those names again fails unless the step says to replace it.
#[test]
fn every_upload_can_run_again() {
    let mut uploads = 0;
    for step in WORKFLOW.split("\n      - ") {
        if step.contains("uses: actions/upload-artifact@") {
            uploads += 1;
            assert!(
                step.lines().any(|line| line.trim() == "overwrite: true"),
                "an upload without `overwrite: true`:\n{step}"
            );
        }
    }
    assert!(uploads > 0, "found no uploads");
}
