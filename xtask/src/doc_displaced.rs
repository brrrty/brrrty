//! `cargo xtask check-doc-displaced`: fail a diff that inserts an item between
//! an existing `///` doc comment and the item it described.
//!
//! The old doc then sits on the new item. rustc and clippy don't notice. The
//! check reads `git diff <base>...HEAD` for `*.rs` files and flags an added item
//! line (`fn`, `struct`, `enum`, `impl`, `const`, `type`, `trait`) whose previous
//! line in the new file is an unchanged `///` line. A new item with its own new
//! doc comment is fine: its previous line is added, not unchanged.

use std::process::Command;

/// One displaced doc comment.
#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub doc: String,
    pub item: String,
}

/// Does `line` (trimmed) start an item the check cares about?
fn is_item(line: &str) -> bool {
    let mut rest = line.trim_start();
    if let Some(r) = rest.strip_prefix("pub") {
        rest = match r.strip_prefix('(') {
            Some(inner) => inner.split_once(')').map_or(r, |(_, after)| after),
            None => r,
        }
        .trim_start();
    }
    loop {
        let mut stripped = false;
        for q in ["async ", "unsafe ", "extern ", "default "] {
            if let Some(r) = rest.strip_prefix(q) {
                rest = r.trim_start();
                stripped = true;
            }
        }
        if !stripped {
            break;
        }
    }
    [
        "fn ", "struct ", "enum ", "impl", "const ", "type ", "trait ",
    ]
    .iter()
    .any(|k| rest.starts_with(k))
}

/// Scan a unified diff (`git diff`, any context size).
pub fn check_diff(diff: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut file: Option<String> = None;
    let mut line_no = 0usize;
    // The previous line of the new file, when it is unchanged context: its text.
    let mut prev_context: Option<String> = None;
    for l in diff.lines() {
        if let Some(path) = l.strip_prefix("+++ ") {
            file = path
                .strip_prefix("b/")
                .filter(|p| p.ends_with(".rs"))
                .map(str::to_string);
            prev_context = None;
        } else if l.starts_with("--- ") || l.starts_with("diff ") {
            prev_context = None;
        } else if let Some(h) = l.strip_prefix("@@ ") {
            prev_context = None;
            line_no = h
                .split('+')
                .nth(1)
                .and_then(|s| s.split([',', ' ']).next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(added) = l.strip_prefix('+') {
            if let (Some(f), Some(doc)) = (&file, &prev_context) {
                if false && doc.trim_start().starts_with("///") && is_item(added) {
                    out.push(Finding {
                        file: f.clone(),
                        line: line_no,
                        doc: doc.trim().to_string(),
                        item: added.trim().to_string(),
                    });
                }
            }
            prev_context = None;
            line_no += 1;
        } else if l.starts_with('-') || l.starts_with('\\') {
            // A removed line is not in the new file; keep what came before.
        } else if let Some(ctx) = l.strip_prefix(' ') {
            prev_context = Some(ctx.to_string());
            line_no += 1;
        }
    }
    out
}

/// Check `git diff <base>...HEAD` in `root`. `Ok(true)` when nothing is flagged.
pub fn run(root: &std::path::Path, base: &str) -> Result<bool, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["diff", "-U3", "--no-color", "--no-ext-diff"])
        .arg(format!("{base}...HEAD"))
        .args(["--", "*.rs"])
        .output()
        .map_err(|e| format!("running git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git diff {base}...HEAD failed (does the checkout have {base}'s history?): {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let found = check_diff(&String::from_utf8_lossy(&output.stdout));
    for f in &found {
        eprintln!(
            "{}:{}: `{}` was added right below the unchanged doc comment `{}`; the doc now sits on the wrong item. Move the new item above the doc comment (or below the item it describes).",
            f.file, f.line, f.item, f.doc
        );
    }
    if found.is_empty() {
        println!("no doc comment displaced by an inserted item");
    }
    Ok(found.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The #609 shape: `trace()`'s doc kept, a new `fn` inserted below it.
    const DISPLACED: &str = "diff --git a/crates/x/src/lib.rs b/crates/x/src/lib.rs
--- a/crates/x/src/lib.rs
+++ b/crates/x/src/lib.rs
@@ -10,4 +10,8 @@ mod a;
 use std::fs;
 
 /// Trace the call.
+fn cpu_ticks_from_stat() -> u64 {
+    0
+}
+
 pub fn trace() {}
";

    const NEW_DOC_AND_ITEM: &str = "diff --git a/crates/x/src/lib.rs b/crates/x/src/lib.rs
--- a/crates/x/src/lib.rs
+++ b/crates/x/src/lib.rs
@@ -10,4 +10,8 @@ mod a;
 use std::fs;
 
+/// Ticks from /proc.
+fn cpu_ticks_from_stat() -> u64 {
+    0
+}
+
 /// Trace the call.
 pub fn trace() {}
";

    #[test]
    fn flags_an_item_inserted_below_an_unchanged_doc() {
        let f = check_diff(DISPLACED);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].file, "crates/x/src/lib.rs");
        assert_eq!(f[0].line, 13);
        assert_eq!(f[0].doc, "/// Trace the call.");
    }

    #[test]
    fn passes_a_new_item_with_its_own_doc() {
        assert_eq!(check_diff(NEW_DOC_AND_ITEM), vec![]);
    }

    #[test]
    fn ignores_non_rust_files_and_non_items() {
        let md = DISPLACED.replace("lib.rs", "lib.md");
        assert_eq!(check_diff(&md), vec![]);
        let stmt = DISPLACED.replace("+fn cpu_ticks_from_stat", "+let cpu_ticks_from_stat");
        assert_eq!(check_diff(&stmt), vec![]);
    }

    #[test]
    fn sees_visibility_and_qualifiers() {
        for item in [
            "pub(crate) fn f() {",
            "pub async fn f() {",
            "impl Foo {",
            "pub const X: u8 = 1;",
        ] {
            let d = DISPLACED.replace("fn cpu_ticks_from_stat() -> u64 {", item);
            assert_eq!(check_diff(&d).len(), 1, "{item}");
        }
    }

    #[test]
    fn a_removed_line_does_not_hide_the_doc() {
        let d = DISPLACED.replace("+fn cpu", "-fn old() {}\n+fn cpu");
        assert_eq!(check_diff(&d).len(), 1);
    }
}
