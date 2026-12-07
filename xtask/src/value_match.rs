//! `cargo xtask check-value-matches`: fail on a wildcard arm in a `match` on
//! `brrrty_js::Value`.
//!
//! A `_ =>` or `other =>` arm means a variant added to `Value` later is handled
//! silently, and wrongly. When `Value::Map` was added, three such matches read
//! it wrong with no error. Naming every variant makes the compiler list the
//! places to look.
//!
//! A match counts when one of its arm patterns names a `Value::` variant
//! (bare `Value::` in a file that uses `brrrty_js`, or in the `brrrty-js`
//! crate itself, or `brrrty_js::Value::`; never `serde_json::Value::`). A
//! reviewed exception carries `value-wildcard-ok: <reason>` in a comment on the
//! wildcard arm's line or the line above, and the reason can't be empty.

use std::path::{Path, PathBuf};

/// One wildcard arm found in a match on `Value`.
#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub arm: String,
}

const MARKER: &str = "value-wildcard-ok:";

/// Blank out comments, strings and char literals, keeping every other byte
/// (and all newlines) where it was.
fn blank(src: &str) -> Vec<u8> {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let mut i = 0;
    let wipe = |out: &mut Vec<u8>, from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    while i < b.len() {
        let rest = &b[i..];
        if rest.starts_with(b"//") {
            let end = rest
                .iter()
                .position(|&c| c == b'\n')
                .map_or(b.len(), |p| i + p);
            wipe(&mut out, i, end);
            i = end;
        } else if rest.starts_with(b"/*") {
            let mut depth = 0;
            let mut j = i;
            while j < b.len() {
                if b[j..].starts_with(b"/*") {
                    depth += 1;
                    j += 2;
                } else if b[j..].starts_with(b"*/") {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            wipe(&mut out, i, j);
            i = j;
        } else if rest[0] == b'r' && (rest.starts_with(b"r\"") || rest.starts_with(b"r#")) && {
            let hashes = rest[1..].iter().take_while(|&&c| c == b'#').count();
            rest.get(1 + hashes) == Some(&b'"')
        } {
            let hashes = rest[1..].iter().take_while(|&&c| c == b'#').count();
            let mut close = vec![b'"'];
            close.extend(std::iter::repeat_n(b'#', hashes));
            let start = i + 2 + hashes;
            let end = b[start..]
                .windows(close.len())
                .position(|w| w == close.as_slice())
                .map_or(b.len(), |p| start + p + close.len());
            wipe(&mut out, i, end);
            i = end;
        } else if rest[0] == b'"' {
            let mut j = i + 1;
            while j < b.len() && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            let end = (j + 1).min(b.len());
            wipe(&mut out, i, end);
            i = end;
        } else if rest[0] == b'\'' {
            // A char literal, not a lifetime: `'x'` or `'\n'`.
            let len = if rest.get(1) == Some(&b'\\') {
                rest[2..].iter().position(|&c| c == b'\'').map(|p| p + 3)
            } else if rest.get(2) == Some(&b'\'') {
                Some(3)
            } else {
                None
            };
            match len {
                Some(n) => {
                    wipe(&mut out, i, i + n);
                    i += n;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The index just past the bracketed group opening at `open`.
fn group_end(b: &[u8], open: usize) -> usize {
    let mut depth = 0;
    for (k, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return k + 1;
                }
            }
            _ => {}
        }
    }
    b.len()
}

/// Whether a pattern (one `|` alternative, guard removed) is a catch-all:
/// `_`, or a lone binding like `other`, `ref x`, `mut x`.
fn is_catch_all(alt: &str) -> bool {
    let words: Vec<&str> = alt
        .split_whitespace()
        .filter(|w| !matches!(*w, "ref" | "mut"))
        .collect();
    match words.as_slice() {
        [w] => {
            *w == "_"
                || (w.bytes().all(is_ident)
                    && w.as_bytes()[0].is_ascii_lowercase()
                    && !matches!(*w, "true" | "false"))
        }
        _ => false,
    }
}

/// Split a pattern at top-level `|`.
fn alternatives(pat: &str) -> Vec<&str> {
    let b = pat.as_bytes();
    let (mut depth, mut from, mut out) = (0i32, 0, Vec::new());
    for (k, &c) in b.iter().enumerate() {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'|' if depth == 0 => {
                out.push(&pat[from..k]);
                from = k + 1;
            }
            _ => {}
        }
    }
    out.push(&pat[from..]);
    out
}

/// The text before a top-level ` if ` guard.
fn without_guard(pat: &str) -> &str {
    let b = pat.as_bytes();
    let mut depth = 0i32;
    for k in 0..b.len() {
        match b[k] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'i' if depth == 0
                && b[k..].starts_with(b"if")
                && (k == 0 || !is_ident(b[k - 1]))
                && b.get(k + 2).is_none_or(|&c| !is_ident(c)) =>
            {
                return &pat[..k];
            }
            _ => {}
        }
    }
    pat
}

/// Names `Value` is imported under: `use brrrty_js::Value as Json;` gives `Json`.
fn value_aliases(text: &str, in_js_crate: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = text[from..].find("use ") {
        let at = from + p;
        from = at + 4;
        if at > 0 && is_ident(text.as_bytes()[at - 1]) {
            continue;
        }
        let end = text[at..].find(';').map_or(text.len(), |e| at + e);
        let stmt = &text[at..end];
        if !(in_js_crate || stmt.contains("brrrty_js")) {
            continue;
        }
        let mut s = 0;
        while let Some(q) = stmt[s..].find("Value as ") {
            let name_at = s + q + 9;
            let name: String = stmt[name_at..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let before = &stmt[..s + q];
            if !name.is_empty() && name != "_" && !before.ends_with(|c: char| is_ident(c as u8)) {
                out.push(name);
            }
            s = name_at;
        }
    }
    out
}

fn names_value(pat: &str, imported: bool, aliases: &[String]) -> bool {
    let mut names: Vec<String> = vec!["Value::".to_string()];
    names.extend(aliases.iter().map(|a| format!("{a}::")));
    for name in &names {
        let mut from = 0;
        while let Some(p) = pat[from..].find(name.as_str()) {
            let at = from + p;
            let before = &pat[..at];
            let ok = if name == "Value::" && before.ends_with("brrrty_js::") {
                true
            } else {
                (imported || name != "Value::")
                    && !before.ends_with("::")
                    && !before.ends_with(|c: char| is_ident(c as u8))
            };
            if ok {
                return true;
            }
            from = at + name.len();
        }
    }
    false
}

/// Every wildcard arm in a match on `Value` in `src`. `in_js_crate` is true
/// for files of the `brrrty-js` crate, where `Value` needs no import.
pub fn check_source(src: &str, in_js_crate: bool) -> Vec<Finding> {
    let imported = in_js_crate || src.contains("brrrty_js");
    let blanked = blank(src);
    let text = String::from_utf8_lossy(&blanked).into_owned();
    let aliases: Vec<String> = Vec::new();
    let _ = value_aliases(&text, in_js_crate);
    let b = text.as_bytes();
    let lines: Vec<&str> = src.lines().collect();
    let line_of = |at: usize| text[..at].bytes().filter(|&c| c == b'\n').count() + 1;
    let mut findings = Vec::new();

    let mut at = 0;
    while let Some(p) = text[at..].find("match") {
        let kw = at + p;
        at = kw + 5;
        if (kw > 0 && is_ident(b[kw - 1])) || b.get(kw + 5).is_some_and(|&c| is_ident(c)) {
            continue;
        }
        // The `{` that opens the arms: the first one outside brackets.
        let mut depth = 0i32;
        let mut open = None;
        for (k, &c) in b.iter().enumerate().skip(kw + 5) {
            match c {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                b'{' if depth == 0 => {
                    open = Some(k);
                    break;
                }
                b';' if depth == 0 => break,
                _ => {}
            }
        }
        let Some(open) = open else { continue };
        let close = group_end(b, open);
        // Walk the arms at depth 1.
        let mut arms: Vec<(usize, String)> = Vec::new();
        let mut k = open + 1;
        while k < close - 1 {
            while k < close - 1 && (b[k].is_ascii_whitespace() || b[k] == b',') {
                k += 1;
            }
            if k >= close - 1 {
                break;
            }
            let start = k;
            let mut depth = 0i32;
            let mut arrow = None;
            while k < close - 1 {
                match b[k] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b'=' if depth == 0 && b.get(k + 1) == Some(&b'>') => {
                        arrow = Some(k);
                        break;
                    }
                    _ => {}
                }
                k += 1;
            }
            let Some(arrow) = arrow else { break };
            arms.push((start, text[start..arrow].to_string()));
            // The arm's body: a block, or an expression up to a top-level `,`.
            k = arrow + 2;
            while k < close - 1 && b[k].is_ascii_whitespace() {
                k += 1;
            }
            let mut depth = 0i32;
            while k < close - 1 {
                match b[k] {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => depth -= 1,
                    b'{' => {
                        k = group_end(b, k);
                        // A block arm ends here unless it continues as an expression.
                        let mut n = k;
                        while n < close - 1 && b[n].is_ascii_whitespace() {
                            n += 1;
                        }
                        if depth == 0 && !matches!(b.get(n), Some(b'.' | b'?')) {
                            break;
                        }
                        continue;
                    }
                    b',' if depth == 0 => break,
                    _ => {}
                }
                k += 1;
            }
        }
        if !arms.iter().any(|(_, p)| names_value(p, imported, &aliases)) {
            continue;
        }
        for (start, pat) in &arms {
            let bare = without_guard(pat);
            // A guarded arm doesn't catch everything; the unguarded one after it is the finding.
            if bare.len() != pat.len() || !alternatives(bare).into_iter().any(is_catch_all) {
                continue;
            }
            let line = line_of(*start + pat.len() - pat.trim_start().len());
            let reviewed = [line.checked_sub(2), Some(line - 1)]
                .into_iter()
                .flatten()
                .filter_map(|i| lines.get(i))
                .any(|l| {
                    l.split_once(MARKER)
                        .is_some_and(|(_, why)| !why.trim().is_empty())
                });
            if !reviewed {
                findings.push(Finding {
                    line,
                    arm: pat.split_whitespace().collect::<Vec<_>>().join(" "),
                });
            }
        }
    }
    findings.sort_by_key(|f| f.line);
    findings.dedup_by_key(|f| f.line);
    findings
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    Ok(())
}

/// Wildcard arms per file as of the day this check was added: `file = count`
/// lines in `xtask/value-wildcards.toml`. Not a verdict that they're right, only
/// that they predate the check. A file may not gain arms, and when it loses
/// some the count must go down with it, so the list only shrinks.
const BASELINE: &str = include_str!("../value-wildcards.toml");

fn baseline() -> Result<std::collections::BTreeMap<String, usize>, String> {
    let t: toml::Table = BASELINE
        .parse()
        .map_err(|e| format!("xtask/value-wildcards.toml: {e}"))?;
    t.into_iter()
        .map(|(k, v)| match v.as_integer() {
            Some(n) if n > 0 => Ok((k, n as usize)),
            _ => Err(format!(
                "xtask/value-wildcards.toml: `{k}` must be a positive integer"
            )),
        })
        .collect()
}

/// What the check says about `counts` (file -> unreviewed wildcard arms)
/// against `baseline`: one message per file that is off.
fn compare(
    counts: &std::collections::BTreeMap<String, Vec<Finding>>,
    baseline: &std::collections::BTreeMap<String, usize>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (file, found) in counts {
        let allowed = baseline.get(file).copied().unwrap_or(0);
        if found.len() > allowed {
            for f in found {
                out.push(format!(
                    "{file}:{}: wildcard arm `{}` in a match on brrrty_js::Value ({} in the file, {allowed} allowed)",
                    f.line,
                    f.arm,
                    found.len()
                ));
            }
        }
    }
    for (file, &allowed) in baseline {
        let n = counts.get(file).map_or(0, Vec::len);
        if n < allowed {
            out.push(format!(
                "{file}: has {n} wildcard arm(s), the baseline allows {allowed}: lower it (or remove the line) in xtask/value-wildcards.toml"
            ));
        }
    }
    out
}

/// Check every `.rs` file under `crates/`. `Ok(true)` when none is found.
pub fn run(root: &Path) -> Result<bool, String> {
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files).map_err(|e| format!("reading crates/: {e}"))?;
    let js_crate = root.join("crates/brrrty-js");
    let mut counts = std::collections::BTreeMap::new();
    for f in &files {
        let src = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let found = check_source(&src, f.starts_with(&js_crate));
        if !found.is_empty() {
            let rel = f.strip_prefix(root).unwrap_or(f);
            counts.insert(rel.to_string_lossy().replace('\\', "/"), found);
        }
    }
    let problems = compare(&counts, &baseline()?);
    for p in &problems {
        eprintln!("{p}");
    }
    if problems.is_empty() {
        println!("no new wildcard arms in matches on brrrty_js::Value");
    } else {
        eprintln!(
            "\nName every Value variant so a new one is a compile error, or, if the wildcard is \
             right, add `// {MARKER} <why>` on or above the arm."
        );
    }
    Ok(problems.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAD: &str = "use brrrty_js::Value;
fn f(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        _ => 2,
    }
}
";

    #[test]
    fn flags_a_wildcard() {
        let f = check_source(BAD, false);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].line, f[0].arm.as_str()), (6, "_"));
    }

    #[test]
    fn flags_a_wildcard_through_an_alias() {
        for import in [
            "use brrrty_js::Value as Json;",
            "use brrrty_js::{Map, Value as Json};",
            "use brrrty_js::{\n    Map,\n    Value as Json,\n};",
        ] {
            let src = format!(
                "{import}\nfn f(o: Json) -> u8 {{\n    match o {{\n        Json::String(_) => 1,\n        other => 2,\n    }}\n}}\n"
            );
            let f = check_source(&src, false);
            assert_eq!(f.len(), 1, "{import}");
            assert_eq!(f[0].arm, "other");
        }
        // An alias of some other crate's Value is not ours.
        let src = "use serde_json::Value as Json;\nfn f(o: Json) { match o { Json::Null => 1, _ => 2 }; }";
        assert!(check_source(src, false).is_empty());
    }

    #[test]
    fn flags_a_binding_and_an_or_pattern() {
        for arm in ["other => 2", "Value::Null | _ => 2", "ref x => 2"] {
            let src = format!(
                "use brrrty_js::Value;\nfn f(v: Value) {{ match v {{ Value::Bool(_) => 1, {arm}, }}; }}"
            );
            assert_eq!(check_source(&src, false).len(), 1, "{arm}");
        }
    }

    #[test]
    fn exhaustive_match_passes() {
        let src = "use brrrty_js::Value;
fn f(v: Value) -> u8 { match v { Value::Null | Value::Undefined => 0, Value::Bool(b) => b as u8, Value::Map(_) => 3 } }";
        assert!(check_source(src, false).is_empty());
    }

    #[test]
    fn other_types_and_other_values_are_ignored() {
        let src = "use brrrty_js::Value;
fn f(n: Option<u8>, j: serde_json::Value) {
    match n { Some(1) => {}, _ => {} }
    match j { serde_json::Value::Null => {}, _ => {} }
}";
        assert!(check_source(src, false).is_empty());
        // A different crate's `Value`, not imported from brrrty_js.
        let other =
            "use serde_json::Value;\nfn f(j: Value) { match j { Value::Null => {}, _ => {} } }";
        assert!(check_source(other, false).is_empty());
    }

    #[test]
    fn the_js_crate_needs_no_import_and_paths_count() {
        let src = "fn f(v: Value) { match v { Value::Null => {} _ => {} } }";
        assert_eq!(check_source(src, true).len(), 1);
        assert!(check_source(src, false).is_empty());
        let full = "fn f(v: brrrty_js::Value) { match v { brrrty_js::Value::Null => {} _ => {} } }";
        assert_eq!(check_source(full, false).len(), 1);
    }

    #[test]
    fn a_reasoned_marker_allows_it_and_an_empty_one_does_not() {
        let ok = BAD.replace(
            "        _ => 2,",
            "        // value-wildcard-ok: only scalars matter here\n        _ => 2,",
        );
        assert!(check_source(&ok, false).is_empty());
        let empty = BAD.replace("        _ => 2,", "        _ => 2, // value-wildcard-ok:");
        assert_eq!(check_source(&empty, false).len(), 1);
    }

    #[test]
    fn guarded_arms_alone_are_not_wildcards() {
        let src = "use brrrty_js::Value;
fn f(v: Value) { match v { Value::Null => 0, x if true => 1, Value::Bool(_) => 2 } }";
        assert!(check_source(src, false).is_empty());
    }

    #[test]
    fn baseline_may_not_grow_or_go_stale() {
        use std::collections::BTreeMap;
        let found = |n| {
            (0..n)
                .map(|line| Finding {
                    line,
                    arm: "_".into(),
                })
                .collect::<Vec<_>>()
        };
        let counts = BTreeMap::from([("a.rs".to_string(), found(2))]);
        let base = |n| BTreeMap::from([("a.rs".to_string(), n)]);
        assert!(compare(&counts, &base(2)).is_empty());
        assert_eq!(compare(&counts, &base(1)).len(), 2);
        assert_eq!(compare(&counts, &BTreeMap::new()).len(), 2);
        assert_eq!(compare(&counts, &base(3)).len(), 1);
        assert_eq!(compare(&BTreeMap::new(), &base(1)).len(), 1);
    }

    #[test]
    fn strings_comments_and_nested_matches_are_handled() {
        let src = r#"use brrrty_js::Value;
fn f(v: Value, n: u8) -> u8 {
    // match v { Value::Null => 1, _ => 2 }
    let s = "match v { Value::Null => 1, _ => 2 }";
    match n {
        0 => match v {
            Value::Null => 1,
            Value::Bool(_) => { 2 }
            other => 3,
        },
        _ => 4,
    }
}"#;
        let f = check_source(src, false);
        assert_eq!(f.iter().map(|f| f.line).collect::<Vec<_>>(), vec![9]);
    }
}
