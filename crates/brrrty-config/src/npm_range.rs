//! Which release `npm install` picks for a version range in package.json.

/// A `major.minor.patch`.
type Version = [u64; 3];

/// Whether `spec` is one version (`5.0.2`, `v5.0.2`, `5.1.0-beta.1`), not a range.
pub(crate) fn is_exact(spec: &str) -> bool {
    let spec = spec.trim().trim_start_matches(['=', 'v']);
    let core = spec.split(['-', '+']).next().unwrap_or_default();
    !spec.contains(char::is_whitespace)
        && core.split('.').count() == 3
        && core.split('.').all(|p| p.parse::<u64>().is_ok())
}

/// The newest of `published` that `range` takes. `None` when it takes none of them, or when
/// `range` isn't one this reads (a tag other than `latest`, a URL, a pre-release).
pub(crate) fn newest<'a>(range: &str, published: &[&'a str]) -> Option<&'a str> {
    let sets = sets(range)?;
    published
        .iter()
        .filter_map(|&name| Some((partial(name)?.0, name)))
        .filter(|(v, _)| sets.iter().any(|set| set.iter().all(|b| b.takes(*v))))
        .max_by_key(|(v, _)| *v)
        .map(|(_, name)| name)
}

/// Whether `range` takes some version from `from` up to `below`, published or not.
pub(crate) fn overlaps(range: &str, from: Version, below: Version) -> bool {
    sets(range).is_some_and(|sets| {
        sets.iter().any(|set| {
            let (mut min, mut max) = (from, below);
            for bound in set {
                match *bound {
                    Bound::AtLeast(v) => min = min.max(v),
                    Bound::Below(v) => max = max.min(v),
                }
            }
            min < max
        })
    })
}

/// The sides of each `||` in `range`, as [`bounds`] reads them.
fn sets(range: &str) -> Option<Vec<Vec<Bound>>> {
    match range.trim() {
        "latest" => Some(vec![Vec::new()]),
        range => range.split("||").map(bounds).collect(),
    }
}

#[derive(Debug, Clone, Copy)]
enum Bound {
    AtLeast(Version),
    Below(Version),
}

impl Bound {
    fn takes(self, v: Version) -> bool {
        match self {
            Bound::AtLeast(min) => v >= min,
            Bound::Below(max) => v < max,
        }
    }
}

/// `1`, `1.2.x`, `1.2.3`: the version with zeros for what is left open, and how many parts
/// are given.
fn partial(text: &str) -> Option<(Version, usize)> {
    let mut version = [0; 3];
    let mut given = 0;
    let text = text.split('+').next().unwrap_or_default();
    if text.is_empty() {
        return Some((version, 0));
    }
    for (i, part) in text.split('.').enumerate() {
        let slot = version.get_mut(i)?;
        if matches!(part, "x" | "X" | "*") {
            continue;
        }
        // Nothing is given after an open part.
        if given == i {
            *slot = part.parse().ok()?;
            given += 1;
        }
    }
    Some((version, given))
}

/// The version after every one that starts with the first `parts` parts of `v`.
fn after(mut v: Version, parts: usize) -> Version {
    if parts == 0 {
        return [u64::MAX; 3];
    }
    v[parts - 1] = v[parts - 1].saturating_add(1);
    v[parts..].fill(0);
    v
}

/// The comparators of one side of a `||`, all of which a version has to pass.
fn bounds(set: &str) -> Option<Vec<Bound>> {
    use Bound::{AtLeast, Below};
    let version = |text: &str| partial(text.strip_prefix('v').unwrap_or(text));
    if let Some((from, to)) = set.split_once(" - ") {
        let (from, _) = version(from.trim())?;
        let (to, parts) = version(to.trim())?;
        return Some(vec![AtLeast(from), Below(after(to, parts))]);
    }
    let mut found = Vec::new();
    let mut operator = "";
    for word in set.split_whitespace() {
        let rest = word.trim_start_matches(['<', '>', '=', '^', '~']);
        let written = &word[..word.len() - rest.len()];
        // `>= 3`: the version is the next word.
        if rest.is_empty() {
            operator = written;
            continue;
        }
        let op = if written.is_empty() {
            operator
        } else {
            written
        };
        operator = "";
        let (v, parts) = version(rest)?;
        match op {
            "" | "=" => found.extend([AtLeast(v), Below(after(v, parts))]),
            ">=" => found.push(AtLeast(v)),
            ">" => found.push(AtLeast(after(v, parts))),
            "<" => found.push(Below(v)),
            "<=" => found.push(Below(after(v, parts))),
            "~" | "~>" => found.extend([AtLeast(v), Below(after(v, parts.min(2)))]),
            "^" => {
                // Up to the next change of the first part that isn't zero.
                let first = v[..parts].iter().position(|&n| n != 0);
                let held = first.map_or(parts, |i| i + 1);
                found.extend([AtLeast(v), Below(after(v, held))]);
            }
            _ => return None,
        }
    }
    operator.is_empty().then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHED: [&str; 7] = [
        "1.0.5", "2.0.3", "3.0.0", "3.2.2", "4.2.0", "5.0.0", "5.0.2",
    ];

    #[test]
    fn ranges_take_what_npm_takes() {
        for (range, expected) in [
            ("*", Some("5.0.2")),
            ("", Some("5.0.2")),
            ("latest", Some("5.0.2")),
            (">=3 <5", Some("4.2.0")),
            (">= 3 < 5", Some("4.2.0")),
            ("<5", Some("4.2.0")),
            ("<=4", Some("4.2.0")),
            (">4", Some("5.0.2")),
            ("^3 || ^4", Some("4.2.0")),
            ("4", Some("4.2.0")),
            ("~4", Some("4.2.0")),
            ("4.2", Some("4.2.0")),
            ("^2.0.3", Some("2.0.3")),
            ("2.x", Some("2.0.3")),
            ("3 - 4", Some("4.2.0")),
            ("~3.0.0", Some("3.0.0")),
            ("~v5.0.0", Some("5.0.2")),
            ("^6", None),
            ("beta", None),
            ("file:../plugin", None),
            (">=", None),
        ] {
            assert_eq!(newest(range, &PUBLISHED), expected, "{range}");
        }
    }

    #[test]
    fn a_range_may_take_a_version_not_published_yet() {
        let takes_a_5 = |range| overlaps(range, [5, 0, 0], [6, 0, 0]);
        for range in ["^5.1.0", "~5.3", ">=5.1 <6", "^4.9 || ^5.1", ">4.9", "5.x"] {
            assert!(takes_a_5(range), "{range}");
        }
        for range in ["^6", "^4.9", "<5", ">=6 <5", "next", "file:../plugin"] {
            assert!(!takes_a_5(range), "{range}");
        }
    }

    #[test]
    fn one_version_is_not_a_range() {
        assert!(is_exact("5.0.2") && is_exact("v5.0.2") && is_exact("5.1.0-beta.1"));
        assert!(!is_exact("4.2") && !is_exact("^5.0.2") && !is_exact("1.2.3 - 2.0.0"));
    }
}
