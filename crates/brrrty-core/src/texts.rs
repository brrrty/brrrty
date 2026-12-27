//! The text of every template a build loaded, and what in the build names a
//! member the site's code added to a built-in prototype.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brrrty_js::runtime::AddedMember;

/// Every text the template engines were given: pages, layouts, includes and
/// the strings of the data, noted where an engine compiles or loads one, so
/// that none is missed for where it comes from.
#[derive(Debug, Default)]
pub(crate) struct TemplateTexts {
    /// By the text's hash: where it is from, and the text.
    seen: Mutex<HashMap<u64, (String, Box<str>)>>,
}

/// Where the texts are kept; `None` in a build that runs no JavaScript.
pub(crate) type Texts = Option<Arc<TemplateTexts>>;

impl TemplateTexts {
    pub fn note(&self, from: &str, text: &str) {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        let key = hasher.finish();
        let seen = || self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen().contains_key(&key) {
            return;
        }
        let entry = (from.to_string(), Box::from(text));
        seen().insert(key, entry);
    }

    fn naming(&self, name: &str) -> Option<String> {
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.values()
            .filter(|(_, text)| uses_name(text.as_bytes(), name))
            .map(|(from, _)| from.clone())
            .min()
    }
}

/// Why the build is refused, if a template it loaded or the project's own
/// code uses the name of an added member: what that sees depends on whether
/// the member is there yet. `reads` is every file the site's code loaded or
/// read; what is in `node_modules` isn't the project's.
pub(crate) fn who_names(
    texts: Option<&TemplateTexts>,
    root: &Path,
    added: &[AddedMember],
    reads: &[PathBuf],
) -> Option<String> {
    let refused = |m: &AddedMember, from: &str| {
        let from = Path::new(from);
        format!(
            "a function the pages call adds `{}` while pages render, and {} uses the name `{}`: what it sees there in 11ty depends on whether the function has run yet. Add it at the top of the config instead",
            m.label,
            from.strip_prefix(root).unwrap_or(from).display(),
            m.name
        )
    };
    for m in added {
        if let Some(from) = texts.and_then(|t| t.naming(&m.name)) {
            return Some(refused(m, &from));
        }
    }
    for file in reads {
        if file.components().any(|c| c.as_os_str() == "node_modules") {
            continue;
        }
        let file = root.join(file);
        if !file.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read(&file) else {
            continue;
        };
        if let Some(m) = added.iter().find(|m| uses_name(&text, &m.name)) {
            return Some(refused(m, &file.display().to_string()));
        }
    }
    None
}

/// Whether `text` holds `name` with no identifier character on either side.
fn uses_name(text: &[u8], name: &str) -> bool {
    let name = name.as_bytes();
    let Some(&first) = name.first() else {
        return false;
    };
    let part = |b: Option<&u8>| b.is_some_and(|&b| b.is_ascii_alphanumeric() || b"_$".contains(&b));
    let mut from = 0;
    while let Some(at) = text[from..].iter().position(|&b| b == first) {
        let at = from + at;
        if text[at..].starts_with(name)
            && !part(at.checked_sub(1).and_then(|i| text.get(i)))
            && !part(text.get(at + name.len()))
        {
            return true;
        }
        from = at + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_whole_word() {
        assert!(uses_name(b"{{ a.lastItem() }}", "lastItem"));
        assert!(uses_name(b"lastItem", "lastItem"));
        assert!(uses_name(b"lastItems lastItem", "lastItem"));
        assert!(!uses_name(b"{{ lastItems + $lastItem }}", "lastItem"));
    }
}
