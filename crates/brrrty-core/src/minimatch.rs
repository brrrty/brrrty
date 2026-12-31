//! The globs of `addPassthroughCopy`'s `filter`, as 11ty's copy library
//! matches them: minimatch 3 with `dot: true`.
//!
//! The glob and the path are both split at `/` and compared name by name, so
//! no `*`, `?` or `[...]` can ever see a `/`. Within a name, text is UTF-16
//! units, as in the JavaScript regular expressions minimatch builds: `é` is
//! one `?`, an emoji is two. Letters match in their own case.
//!
//! Read: literal text, `*`, `?`, `**` as a whole name, `[...]` classes
//! (`!` or `^` first negates, `a-z` ranges, no named classes) and `{a,b}`.
//! Everything else is refused, so a glob never silently matches other files
//! than it does in 11ty.

use std::path::Path;

/// One part of a name in a glob.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Lit(u16),
    /// `?`: any one unit.
    Any,
    /// `*`: any run of units.
    Star,
    /// `[...]`: one unit in (or, negated, outside) these inclusive ranges.
    Class {
        negated: bool,
        ranges: Vec<(u16, u16)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Segment {
    /// `**`: any number of names, but at least one at the end of a glob.
    Globstar,
    Name(Vec<Token>),
}

/// A compiled glob.
#[derive(Debug, Clone)]
pub(crate) struct Glob {
    /// One list of segments per brace alternative (just one without braces).
    alternatives: Vec<Vec<Segment>>,
}

/// A path split into names, as globs read it. The empty path is one empty name.
pub(crate) struct Names(Vec<Vec<u16>>);

impl Names {
    pub(crate) fn new(path: &Path) -> Names {
        let mut names: Vec<Vec<u16>> = path
            .iter()
            .map(|n| n.to_string_lossy().encode_utf16().collect())
            .collect();
        if names.is_empty() {
            names.push(Vec::new());
        }
        Names(names)
    }
}

impl Glob {
    /// Compile `glob`, or say what in it Brrrty doesn't read.
    pub(crate) fn new(glob: &str) -> Result<Glob, &'static str> {
        // minimatch trims the glob, then reads a leading `#` as a comment and
        // `!` as a negation of its own.
        let edge = |c: char| c.is_whitespace() || c == '\u{feff}';
        if glob.starts_with(edge) || glob.ends_with(edge) {
            return Err("a space at its start or end");
        }
        if glob.starts_with(['#', '!']) {
            return Err("a leading `#` or a second `!`");
        }
        if glob.contains(['(', ')', '\\']) {
            return Err("a parenthesis or a backslash");
        }
        if glob.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return Err("a line break");
        }
        // `${` turns brace expansion off for the rest of the glob.
        if glob.contains("${") {
            return Err("`${`");
        }
        let expanded =
            crate::glob::expand_braces(glob).map_err(|_| "braces other than plain `{a,b}`")?;
        let alternatives = expanded
            .iter()
            // Brace expansion drops empty results; an empty glob stays.
            .filter(|one| glob.is_empty() || !one.is_empty())
            .map(|one| segments(one))
            .collect::<Result<_, _>>()?;
        Ok(Glob { alternatives })
    }

    pub(crate) fn matches(&self, path: &Names) -> bool {
        self.alternatives.iter().any(|a| match_segments(a, &path.0))
    }
}

/// One brace-free glob, split at each run of `/`.
fn segments(glob: &str) -> Result<Vec<Segment>, &'static str> {
    // `a//b` is `a/b`; a `/` at the start or end leaves an empty name.
    let mut single = String::with_capacity(glob.len());
    for c in glob.chars() {
        if c != '/' || !single.ends_with('/') {
            single.push(c);
        }
    }
    let out = single
        .split('/')
        .map(|part| match part {
            "**" => Ok(Segment::Globstar),
            _ => tokens(part).map(Segment::Name),
        })
        .collect::<Result<Vec<_>, _>>()?;
    // With three or more, minimatch 3.1.5 misses files that 3.1.2 matches.
    if out.iter().filter(|s| **s == Segment::Globstar).count() > 2 {
        return Err("more than two `**`");
    }
    Ok(out)
}

fn tokens(name: &str) -> Result<Vec<Token>, &'static str> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&u) = units.get(i) {
        i += 1;
        out.push(match char::from_u32(u32::from(u)) {
            Some('*') => Token::Star,
            Some('?') => Token::Any,
            Some('[') => {
                let len = units[i..]
                    .iter()
                    .position(|u| *u == u16::from(b']'))
                    .ok_or("a `[` with no `]` in the same name")?;
                let class = class(&units[i..i + len])?;
                i += len + 1;
                class
            }
            // minimatch holds `*?+@!` until the next character, and these
            // two don't put it down first, so it ends up after them.
            Some(']' | '|') if i >= 2 && b"*?+@!".iter().any(|c| units[i - 2] == u16::from(*c)) => {
                return Err("a `]` or `|` right after `*`, `?`, `+`, `@` or `!`");
            }
            _ => Token::Lit(u),
        });
    }
    Ok(out)
}

/// The class between `[` and `]`, read as JavaScript reads `[...]`.
fn class(body: &[u16]) -> Result<Token, &'static str> {
    let is = |i: usize, c: u8| body.get(i) == Some(&u16::from(c));
    let negated = is(0, b'!') || is(0, b'^');
    let items = &body[usize::from(negated)..];
    // An empty class has rules of its own, and `[!-a]` is checked as a range
    // from `!` but matched as a negated `-` and `a`.
    if items.is_empty() {
        return Err("an empty `[]`");
    }
    if is(0, b'!') && is(1, b'-') && items.len() > 1 {
        return Err("a class that starts with `!-`");
    }
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let from = items[i];
        if items.get(i + 1) == Some(&u16::from(b'-')) && i + 2 < items.len() {
            let to = items[i + 2];
            if to < from {
                return Err("a class with a backwards range");
            }
            ranges.push((from, to));
            i += 3;
        } else {
            ranges.push((from, from));
            i += 1;
        }
    }
    Ok(Token::Class { negated, ranges })
}

fn match_segments(glob: &[Segment], path: &[Vec<u16>]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((Segment::Globstar, [])) => !path.is_empty(),
        Some((Segment::Globstar, rest)) => {
            (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]))
        }
        Some((Segment::Name(tokens), rest)) => path
            .split_first()
            .is_some_and(|(name, more)| match_name(tokens, name) && match_segments(rest, more)),
    }
}

impl Token {
    /// Whether this token takes exactly the unit `u` (a `*` takes a run).
    fn takes(&self, u: u16) -> bool {
        match self {
            Token::Lit(c) => *c == u,
            Token::Any => true,
            Token::Star => false,
            Token::Class { negated, ranges } => {
                ranges.iter().any(|(from, to)| (*from..=*to).contains(&u)) != *negated
            }
        }
    }
}

/// The usual wildcard walk, going back to the last `*` on a mismatch.
fn match_name(tokens: &[Token], name: &[u16]) -> bool {
    // A name with a wildcard in it needs a first character that isn't a line
    // break (minimatch's `(?=.)`), so `*` doesn't match an empty name.
    let wild = tokens.iter().any(|t| !matches!(t, Token::Lit(_)));
    if wild && matches!(name.first(), None | Some(0x0a | 0x0d | 0x2028 | 0x2029)) {
        return false;
    }
    let (mut t, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if tokens.get(t) == Some(&Token::Star) {
            star = Some((t, n));
            t += 1;
        } else if tokens.get(t).is_some_and(|x| x.takes(name[n])) {
            t += 1;
            n += 1;
        } else if let Some((st, sn)) = star {
            t = st + 1;
            n = sn + 1;
            star = Some((st, n));
        } else {
            return false;
        }
    }
    tokens[t..].iter().all(|x| *x == Token::Star)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(glob: &str, path: &str) -> bool {
        Glob::new(glob)
            .unwrap()
            .matches(&Names::new(Path::new(path)))
    }

    #[test]
    fn no_wildcard_sees_a_slash() {
        for glob in ["a*b", "a?b", "a[!x]b", "a[^x]b", "a[+-9]b", "a**b"] {
            assert!(!m(glob, "a/b"), "{glob}");
        }
        assert!(!m("**/*[!0-9]*.jpg", "sub/5.jpg"));
        assert!(m("**/*[!0-9]*.jpg", "sub/x.jpg"));
    }

    #[test]
    fn slashes_split_names() {
        assert!(m("a//*.txt", "a/b.txt"));
        assert!(m("a///b", "a/b"));
        assert!(!m("/a", "a"));
        assert!(!m("a/", "a"));
        assert!(!m("//a", "a"));
        assert!(!m("./a", "a"));
        assert!(m("a/{,b/}x", "a/x"));
        assert!(m("a/{,b/}x", "a/b/x"));
    }

    #[test]
    fn globstars_take_whole_names() {
        assert!(m("**/x", "x"));
        assert!(m("**/x", "a/b/x"));
        assert!(m("a/**", "a/b/c"));
        assert!(!m("a/**", "a"));
        assert!(!m("a/**/**", "a"));
        assert!(m("a/**/b", "a/b"));
        assert!(m("**/b/**/x", "a/b/x"));
        assert!(!m("**/b/**/x", "a/x"));
        assert!(!m("**.txt", "a/x.txt"));
        assert!(m("**.txt", ".x.txt"));
    }

    /// A file the passthrough entry names itself has an empty path.
    #[test]
    fn the_empty_path() {
        for glob in ["**", "**/**", "**/", "", "{a,**}"] {
            assert!(m(glob, ""), "{glob}");
        }
        for glob in ["*", "**/*", "a", "/", "/**", "{,a}", "?"] {
            assert!(!m(glob, ""), "{glob}");
        }
    }

    #[test]
    fn text_is_utf16_units() {
        assert!(m("?", "é"));
        assert!(!m("?", "😀"));
        assert!(m("??", "😀"));
        assert!(m("😀*", "😀a"));
        assert!(!m("[!é]", "é"));
        assert!(m("[!é]", "è"));
        assert!(m("[à-ê]", "é"));
        assert!(!m("É", "é"));
    }

    #[test]
    fn classes() {
        assert!(m("[a-]", "-"));
        assert!(m("[-a]", "-"));
        assert!(m("[a^!]", "^"));
        assert!(!m("[^!a]", "!"));
        assert!(!m("[!-]", "-"));
        assert!(m("[*?]", "?"));
        assert!(!m("[*?]", "a"));
        assert!(m("[[a]", "["));
        assert!(m("[[:alpha:]]", "p]"));
        assert!(!m("[[:alpha:]]", "b"));
        assert!(m("a]", "a]"));
    }

    /// minimatch writes a held `*`, `?`, `+`, `@` or `!` after a `]` or `|`
    /// that follows it, so these match other files than they seem to.
    #[test]
    fn a_bracket_or_bar_after_a_held_character_is_refused() {
        for glob in [
            "*]", "?]", "+]*", "@]*", "a!]*", "*|", "?|", "+|*", "@|*", "a/**]", "[a]*]",
            "[a-c]*|", "{*,b}]", "*{],b}",
        ] {
            assert!(Glob::new(glob).is_err(), "{glob:?}");
        }
        for glob in [
            "a]",
            "a|",
            "*a]",
            "[*]]",
            "[?]|",
            "*/]",
            "[a]]",
            "[[:alpha:]]",
            "*[|]",
            "]*",
        ] {
            assert!(Glob::new(glob).is_ok(), "{glob:?}");
        }
    }

    #[test]
    fn what_is_not_read_is_refused() {
        for glob in [
            "@(a|b)",
            "a\\*",
            "a(1)",
            " a",
            "a ",
            "\u{feff}a",
            "#a",
            "!a",
            "[a",
            "[a/b]",
            "[]",
            "[]a]",
            "[!]",
            "[^]a]",
            "[z-a]",
            "[!z-a]",
            "[!- ]",
            "{1..3}",
            "{a}",
            "{a,{b,c}}",
            "${a,b}",
            "a\nb",
            "**/a/**/b/**",
            "**/**/**",
        ] {
            assert!(Glob::new(glob).is_err(), "{glob:?}");
        }
    }
}
