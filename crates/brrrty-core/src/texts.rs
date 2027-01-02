//! The text of every template a build loaded, and what in the build names a
//! member the site's code added to a built-in prototype.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aho_corasick::AhoCorasick;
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

    /// The first of `names` that a text uses, and the first by name of the texts that use it.
    fn naming(&self, names: &Names) -> Option<(usize, String)> {
        let seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.values()
            .filter_map(|(from, text)| Some((names.first_in(text.as_bytes())?, from)))
            .min()
            .map(|(i, from)| (i, from.clone()))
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
    let names = Names::new(added.iter().map(|m| m.name.as_str()));
    if let Some((i, from)) = texts.and_then(|t| t.naming(&names)) {
        return Some(refused(&added[i], &from));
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
        if let Some(i) = names.first_in(&text) {
            return Some(refused(&added[i], &file.display().to_string()));
        }
    }
    None
}

/// Names to look for in a text, all in one pass: a package may add hundreds.
struct Names {
    /// `None` where they can't be looked for like that.
    search: Option<AhoCorasick>,
    /// By the search's number for it: which of the names it is.
    which: Vec<usize>,
    names: Vec<Box<[u8]>>,
}

impl Names {
    fn new<'a>(names: impl Iterator<Item = &'a str>) -> Names {
        let (which, names): (Vec<usize>, Vec<Box<[u8]>>) = names
            .enumerate()
            .filter(|(_, name)| !name.is_empty())
            .map(|(i, name)| (i, Box::from(name.as_bytes())))
            .unzip();
        Names {
            search: AhoCorasick::new(&names).ok(),
            which,
            names,
        }
    }

    /// The first of the names that `text` holds with no identifier character on either side.
    fn first_in(&self, text: &[u8]) -> Option<usize> {
        let part =
            |b: Option<&u8>| b.is_some_and(|&b| b.is_ascii_alphanumeric() || b"_$".contains(&b));
        let is_word = |from: usize, to: usize| {
            !part(from.checked_sub(1).and_then(|i| text.get(i))) && !part(text.get(to))
        };
        let Some(search) = &self.search else {
            let holds = |name: &[u8]| {
                let mut at = text.windows(name.len()).enumerate();
                at.any(|(i, w)| w == name && is_word(i, i + name.len()))
            };
            let i = self.names.iter().position(|n| holds(n))?;
            return Some(self.which[i]);
        };
        search
            .find_overlapping_iter(text)
            .filter(|m| is_word(m.start(), m.end()))
            .map(|m| self.which[m.pattern().as_usize()])
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uses_name(text: &[u8], name: &str) -> bool {
        Names::new([name].into_iter()).first_in(text).is_some()
    }

    #[test]
    fn a_name_is_a_whole_word() {
        assert!(uses_name(b"{{ a.lastItem() }}", "lastItem"));
        assert!(uses_name(b"lastItem", "lastItem"));
        assert!(uses_name(b"lastItems lastItem", "lastItem"));
        assert!(!uses_name(b"{{ lastItems + $lastItem }}", "lastItem"));
    }

    /// (The first of two that overlap may be no word of its own where the second is.)
    #[test]
    fn a_name_need_not_be_an_identifier() {
        assert!(uses_name(b"xa-a-a", "a-a"));
        assert!(!uses_name(b"xa-a", "a-a"));
        assert!(uses_name("le caf\u{e9}".as_bytes(), "caf\u{e9}"));
        assert!(!uses_name(b"anything", ""));
    }

    fn members(names: &[&str]) -> Vec<AddedMember> {
        names
            .iter()
            .map(|n| AddedMember {
                name: n.to_string(),
                label: format!("Array.prototype.{n}"),
            })
            .collect()
    }

    /// The message names the first member added that a template uses, and the first by name of the
    /// templates that use it. A template comes before any file.
    #[test]
    fn the_first_name_used_is_told() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.js"), "x.one()").unwrap();
        std::fs::write(root.path().join("b.js"), "x.three(x.two)").unwrap();
        let reads = [PathBuf::from("b.js"), PathBuf::from("a.js")];
        let texts = TemplateTexts::default();
        let why = |added: &[&str], texts: &TemplateTexts| {
            who_names(Some(texts), root.path(), &members(added), &reads)
        };
        let told = |why: Option<String>, name: &str, from: &str| {
            let why = why.unwrap();
            assert!(
                why.contains(&format!("adds `Array.prototype.{name}`")),
                "{why}"
            );
            assert!(
                why.contains(&format!("and {from} uses the name `{name}`")),
                "{why}"
            );
        };
        assert_eq!(why(&["four", "tw", ""], &texts), None);
        told(why(&["one", "two", "three"], &texts), "two", "b.js");
        texts.note("z.njk", "{{ three }} {{ two }}");
        texts.note("y.njk", "{{ three }}");
        texts.note("x.njk", "{{ two }}s");
        told(why(&["one", "two", "three"], &texts), "two", "x.njk");
        told(why(&["one", "three", "two"], &texts), "three", "y.njk");
    }

    /// A package such as Sass adds hundreds, and the files the site's code read may be large.
    #[test]
    fn many_names_are_looked_for_at_once() {
        let root = tempfile::tempdir().unwrap();
        let text: String = (0..60_000).map(|i| format!("word{i} ")).collect();
        std::fs::write(root.path().join("a.js"), text).unwrap();
        let reads = [PathBuf::from("a.js")];
        let quickest = |names: usize| {
            let names: Vec<String> = (0..names).map(|i| format!("wor{i}")).collect();
            let added = members(&names.iter().map(|n| &**n).collect::<Vec<_>>());
            let took = |_| {
                let start = std::time::Instant::now();
                assert_eq!(who_names(None, root.path(), &added, &reads), None);
                start.elapsed()
            };
            (0..3).map(took).min().unwrap()
        };
        let (one, many) = (quickest(1), quickest(300));
        assert!(many < one * 60, "{many:?}, and {one:?} for one name");
    }
}
