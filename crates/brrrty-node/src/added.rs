//! Members a function added to a built-in prototype while pages rendered,
//! which the worker let through because only code naming them can see them:
//! whether a template does.

use std::fs;
use std::path::Path;

use brrrty_js::Value;

/// Not templates: JavaScript (which runs in the worker, where the member is)
/// and files that hold no text.
const NOT_TEMPLATES: [&str; 22] = [
    "js", "mjs", "cjs", "ts", "mts", "cts", "map", "png", "jpg", "jpeg", "gif", "webp", "avif",
    "ico", "woff", "woff2", "ttf", "otf", "mp3", "mp4", "pdf", "zip",
];

/// The worker's answer to `exportsFinal`: whether the images were held, and
/// the added members as (name, `Array.prototype.name`).
pub(crate) fn reply(value: &Value) -> (bool, Vec<(String, String)>) {
    let Value::Object(o) = value else {
        return (matches!(value, Value::Bool(true)), Vec::new());
    };
    let text = |v: &Value| {
        if let Value::String(s) = v {
            Some(s.to_string())
        } else {
            None
        }
    };
    let mut added = Vec::new();
    if let Some(Value::Array(pairs)) = o.get("added") {
        for pair in pairs.iter() {
            if let Value::Array(p) = pair
                && let (Some(name), Some(label)) =
                    (p.first().and_then(text), p.get(1).and_then(text))
            {
                added.push((name, label));
            }
        }
    }
    (matches!(o.get("images"), Some(Value::Bool(true))), added)
}

/// Why the build is refused, if a file that may be a template uses one of the
/// names.
pub(crate) fn used_by_a_template(root: &Path, added: &[(String, String)]) -> Option<String> {
    if added.is_empty() {
        return None;
    }
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // A linked folder is followed only where it can't loop back.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !(name.starts_with('.') || name == "node_modules" || name == "_site") {
                    folders.push(path);
                }
                continue;
            }
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if NOT_TEMPLATES.contains(&extension.to_ascii_lowercase().as_str()) {
                continue;
            }
            let Ok(text) = fs::read(&path) else {
                continue;
            };
            if let Some((member, label)) = added.iter().find(|(m, _)| uses_name(&text, m)) {
                let file = path.strip_prefix(root).unwrap_or(&path).display();
                return Some(format!(
                    "a function the pages call adds `{label}` while pages render, and {file} uses the name `{member}`: what 11ty's template sees there depends on whether the function has run yet. Add it at the top of the config instead"
                ));
            }
        }
    }
    None
}

/// Whether `text` holds `name` with no identifier character on either side.
fn uses_name(text: &[u8], name: &str) -> bool {
    let name = name.as_bytes();
    let part = |b: Option<&u8>| b.is_some_and(|&b| b.is_ascii_alphanumeric() || b"_$".contains(&b));
    !name.is_empty()
        && text.windows(name.len()).enumerate().any(|(at, w)| {
            w == name
                && !part(at.checked_sub(1).and_then(|i| text.get(i)))
                && !part(text.get(at + name.len()))
        })
}

#[cfg(test)]
mod tests {
    use super::uses_name;

    #[test]
    fn a_name_is_a_whole_word() {
        assert!(uses_name(b"{{ a.lastItem() }}", "lastItem"));
        assert!(uses_name(b"lastItem", "lastItem"));
        assert!(!uses_name(b"{{ lastItems + $lastItem }}", "lastItem"));
    }
}
