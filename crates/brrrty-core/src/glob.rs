//! The globs of `getFilteredByGlob`, as 11ty 3.1.8 matches them.
//!
//! 11ty adds `./` to each glob (`TemplatePath.addLeadingDotSlash`), takes
//! `./` off the item's `inputPath`, and asks picomatch 4 with `dot: true`
//! and `nocase: true` (`Util/GlobMatcher.js`). So a glob is read from the
//! project root, not the input folder: `./src/posts/**/*.md` and
//! `src/posts/**/*.md` are the same, and `posts/**/*.md` matches nothing
//! when the input folder is `src`. An array matches an item that any of
//! its globs matches.
//!
//! Only part of picomatch's syntax is supported: literal ASCII text, `*`
//! (any run of characters within a folder name, dot files included), `?`
//! (one UTF-16 unit, as picomatch's regular expression has it) and `**` as
//! a whole folder name (any number of folders). Letters match in any case.
//! `{a,b}` alternatives (not nested, no ranges; empty and `/` alternatives
//! like `{,**/}` are fine) are expanded to one glob each; one name in braces (`{a}`) is that
//! text. `!(a|b)` (literal
//! ASCII alternatives) is picomatch's extglob negation within a name. Everything else (classes, other extglobs, negation, escapes, absolute
//! or `..` paths, empty or `.` folder names, non-ASCII letters) is refused
//! with an error rather than guessed. Each rule was checked against
//! picomatch itself; see the tests.

/// One part of a folder name in a glob.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// A literal ASCII byte, lowercased.
    Lit(u16),
    Star,
    Any,
    /// `!(a|b)`: any run of characters within a folder name, unless the
    /// text from here on starts with one of the alternatives, or equals one
    /// when the `)` ends the glob (picomatch's `(?!(?:a|b)$)[^/]*?`). Each
    /// alternative is literal ASCII, lowercased.
    Not(Vec<Vec<u16>>),
}

#[derive(Debug, Clone, PartialEq)]
enum Segment {
    /// `**`: any number of folders.
    Globstar,
    /// `**` at the end, right after a name with `*`: picomatch wants at
    /// least one more folder or file there (`./*/**` doesn't match `a`,
    /// `./a/**` matches `a`).
    GlobstarPlus,
    Name(Vec<Token>),
}

/// A compiled glob.
#[derive(Debug, Clone)]
pub struct Glob {
    /// One list of segments per brace alternative (just one without braces).
    alternatives: Vec<Vec<Segment>>,
}

/// Most globs braces may expand to.
const MAX_EXPANSIONS: usize = 256;

/// Expand `{a,b}` alternatives (not nested, no ranges; empty and `/` alternatives are fine) into
/// the plain globs picomatch's brace expansion would stand for. Passthrough filters use it too.
pub(crate) fn expand_braces(glob: &str) -> Result<Vec<String>, String> {
    braces(glob, false)
}

/// What stands for `{` and `}` that picomatch reads as text.
const LITERAL_OPEN: char = '\u{1}';
const LITERAL_CLOSE: char = '\u{2}';

/// [`expand_braces`]. With `single`, one name in braces (`{eats}`) is allowed and kept as text,
/// as picomatch has it.
fn braces(glob: &str, single: bool) -> Result<Vec<String>, String> {
    let refuse = |why: &str| {
        Err(format!(
            "the glob `{glob}` {why}; Brrrty supports `*`, `?`, `**`, literal ASCII text and `{{a,b}}` alternatives in globs, read from the project root"
        ))
    };
    let mut out = vec![String::new()];
    let mut rest = glob;
    while let Some(open) = rest.find('{') {
        let (before, after) = (&rest[..open], &rest[open + 1..]);
        let Some(close) = after.find('}') else {
            return refuse("has a `{` with no closing `}`");
        };
        let body = &after[..close];
        if body.contains('{') {
            return refuse("has braces inside braces, which Brrrty doesn't support");
        }
        let parts: Vec<&str> = body.split(',').collect();
        if parts.len() < 2
            && single
            && !body.is_empty()
            && !body.contains('/')
            && !body.contains("..")
        {
            for o in &mut out {
                o.push_str(before);
                o.push(LITERAL_OPEN);
                o.push_str(body);
                o.push(LITERAL_CLOSE);
            }
            rest = &after[close + 1..];
            continue;
        }
        if parts.len() < 2 {
            return refuse(
                "has braces without a comma that Brrrty doesn't support (a range, empty braces or a `/`)",
            );
        }
        if parts.iter().any(|p| p.contains("..")) {
            return refuse("has a `..` alternative in braces, which Brrrty doesn't support");
        }
        if out.len() * parts.len() > MAX_EXPANSIONS {
            return refuse("has too many brace alternatives");
        }
        out = out
            .iter()
            .flat_map(|o| parts.iter().map(move |p| format!("{o}{before}{p}")))
            .collect();
        rest = &after[close + 1..];
    }
    Ok(out.into_iter().map(|o| o + rest).collect())
}

/// ASCII bytes that picomatch reads as themselves (probed one by one).
fn literal(c: char) -> bool {
    c.is_ascii_alphanumeric() || " -_.~$^+%=#,&';".contains(c)
}

impl Glob {
    /// Compile `glob` as 11ty would use it, or say why Brrrty can't.
    pub fn new(glob: &str) -> Result<Glob, String> {
        if glob.contains([LITERAL_OPEN, LITERAL_CLOSE]) {
            return Err(format!("the glob `{glob}` has a control character"));
        }
        let alternatives = braces(glob, true)?
            .iter()
            .map(|g| Self::segments(glob, g))
            .collect::<Result<_, _>>()?;
        Ok(Glob { alternatives })
    }

    /// One brace-free glob; `glob` is the whole glob, for messages.
    fn segments(glob: &str, expanded: &str) -> Result<Vec<Segment>, String> {
        let refuse = |why: &str| {
            Err(format!(
                "the glob `{glob}` {why}; Brrrty supports `*`, `?`, `**` and literal ASCII text in globs, read from the project root"
            ))
        };
        // `addLeadingDotSlash`, then picomatch drops the `./`.
        let rest = match expanded {
            "." | ".." => return refuse("names a folder, which matches no page"),
            g if g.starts_with('/') => return refuse("is absolute, which matches no page"),
            g if g.starts_with("../") => {
                return refuse("starts with `../`, which matches no page");
            }
            g => g.strip_prefix("./").unwrap_or(g),
        };
        if rest.is_empty() {
            return refuse("matches no page");
        }
        let mut segments = Vec::new();
        for part in rest.split('/') {
            if part.is_empty() {
                return refuse("has an empty folder name (`//`, or a `/` at the end)");
            }
            if part == "." || part == ".." {
                return refuse("has a `.` or `..` folder name");
            }
            if part == "**" {
                segments.push(Segment::Globstar);
                continue;
            }
            if part.contains("**") {
                return refuse("has `**` inside a name, not as a whole folder name");
            }
            let mut tokens = Vec::new();
            let chars: Vec<char> = part.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let c = chars[i];
                i += 1;
                match c {
                    '*' => tokens.push(Token::Star),
                    '?' => tokens.push(Token::Any),
                    '!' if chars.get(i) == Some(&'(') => {
                        let Some(len) = chars[i..].iter().position(|c| *c == ')') else {
                            return refuse("has a `!(` with no closing `)`");
                        };
                        let mut alts = Vec::new();
                        for alt in chars[i + 1..i + len].split(|c| *c == '|') {
                            if alt.is_empty() || !alt.iter().all(|c| literal(*c)) {
                                return refuse(
                                    "has a `!(...)` whose alternatives aren't literal ASCII text, which Brrrty doesn't support",
                                );
                            }
                            alts.push(alt.iter().map(|c| c.to_ascii_lowercase() as u16).collect());
                        }
                        tokens.push(Token::Not(alts));
                        i += len + 1;
                    }
                    LITERAL_OPEN => tokens.push(Token::Lit(u16::from(b'{'))),
                    LITERAL_CLOSE => tokens.push(Token::Lit(u16::from(b'}'))),
                    c if literal(c) => tokens.push(Token::Lit(c.to_ascii_lowercase() as u16)),
                    c if !c.is_ascii() => {
                        return refuse(
                            "has a non-ASCII character, which picomatch matches its own way",
                        );
                    }
                    c => return refuse(&format!("uses `{c}`, which Brrrty doesn't support")),
                }
            }
            segments.push(Segment::Name(tokens));
        }
        let run = segments
            .iter()
            .rev()
            .take_while(|s| **s == Segment::Globstar)
            .count();
        let before = segments.len() - run;
        let starred = |s: &Segment| matches!(s, Segment::Name(t) if t.contains(&Token::Star));
        if run > 0 && before > 0 && starred(&segments[before - 1]) {
            segments.truncate(before);
            segments.push(Segment::GlobstarPlus);
        }
        Ok(segments)
    }

    /// Whether the glob matches `input_path` (`./src/page.md`).
    pub fn matches(&self, input_path: &str) -> bool {
        let path = input_path.strip_prefix("./").unwrap_or(input_path);
        let parts: Vec<Vec<u16>> = path
            .split('/')
            .map(|p| p.encode_utf16().collect())
            .collect();
        self.alternatives.iter().any(|a| match_segments(a, &parts))
    }
}

fn match_segments(glob: &[Segment], path: &[Vec<u16>]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((Segment::Globstar, rest)) => {
            (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]))
        }
        Some((Segment::GlobstarPlus, _)) => !path.is_empty(),
        Some((Segment::Name(tokens), rest)) => match path.split_first() {
            Some((name, more)) if tokens.iter().any(|t| matches!(t, Token::Not(_))) => {
                match_tokens(tokens, name, rest.is_empty(), &|| {
                    match_segments(rest, more)
                })
            }
            Some((name, more)) => match_name(tokens, name) && match_segments(rest, more),
            None => false,
        },
    }
}

/// A name that has `!(...)` in it, by backtracking: `last` is whether this is
/// the glob's final name, `then` whether the folders after it match.
fn match_tokens(tokens: &[Token], name: &[u16], last: bool, then: &dyn Fn() -> bool) -> bool {
    let Some((token, rest)) = tokens.split_first() else {
        return name.is_empty() && then();
    };
    match token {
        Token::Lit(_) | Token::Any => {
            name.first().is_some_and(|u| unit_matches(token, *u))
                && match_tokens(rest, &name[1..], last, then)
        }
        Token::Star => (0..=name.len()).any(|i| match_tokens(rest, &name[i..], last, then)),
        Token::Not(alts) => {
            // picomatch's lookahead is a prefix test on what is left of the
            // name, and an equality test only when this `)` ends the glob.
            let at_end = last && rest.is_empty();
            let banned = alts.iter().any(|alt| {
                name.len() >= alt.len()
                    && alt
                        .iter()
                        .zip(name)
                        .all(|(c, u)| unit_matches(&Token::Lit(*c), *u))
                    && (!at_end || name.len() == alt.len())
            });
            !banned && (0..=name.len()).any(|i| match_tokens(rest, &name[i..], last, then))
        }
    }
}

fn unit_matches(token: &Token, u: u16) -> bool {
    match token {
        Token::Any => true,
        Token::Lit(c) => u < 128 && (u as u8).to_ascii_lowercase() as u16 == *c,
        Token::Star | Token::Not(_) => false,
    }
}

/// A folder or file name against its tokens, by UTF-16 unit: the usual
/// wildcard walk that goes back to the last `*` on a mismatch.
fn match_name(tokens: &[Token], name: &[u16]) -> bool {
    let unit = unit_matches;
    let (mut t, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if t < tokens.len() && unit(&tokens[t], name[n]) {
            t += 1;
            n += 1;
        } else if t < tokens.len() && tokens[t] == Token::Star {
            star = Some((t, n));
            t += 1;
        } else if let Some((st, sn)) = star {
            t = st + 1;
            n = sn + 1;
            star = Some((st, sn + 1));
        } else {
            return false;
        }
    }
    tokens[t..].iter().all(|x| *x == Token::Star)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(path: &str, glob: &str) -> bool {
        Glob::new(glob).unwrap().matches(path)
    }

    /// Each row is what 11ty 3.1.8's `isGlobMatch` (picomatch 4.0.7) gave.
    #[test]
    fn matches_like_picomatch() {
        let rows = include_str!("glob_rows.tsv");
        for line in rows.lines() {
            let mut f = line.split('\t');
            let (path, glob) = (f.next().unwrap(), f.next().unwrap());
            let want = f.next().unwrap() == "true";
            assert_eq!(m(path, glob), want, "{path} {glob}");
        }
    }

    /// Braces are alternatives, as in picomatch: `{a,b}` is `a` or `b`.
    #[test]
    fn braces_are_alternatives() {
        assert!(m("./content/uk/blog/a.md", "content/uk/{blog,docs}/*.md"));
        assert!(m("./content/uk/docs/a.md", "content/uk/{blog,docs}/*.md"));
        assert!(!m("./content/uk/other/a.md", "content/uk/{blog,docs}/*.md"));
        assert!(m("./a1.md", "{a,b}{1,2}.md"));
        assert!(m("./B2.MD", "{a,b}{1,2}.md"));
        assert!(!m("./a3.md", "{a,b}{1,2}.md"));
        assert!(m("./xay.md", "x{a*,b}y.md"));
    }

    /// Empty alternatives and `/` inside them expand as picomatch does:
    /// `{,**/}` is "here or in any subfolder".
    #[test]
    fn braces_with_empty_or_slash_alternatives() {
        assert!(m("./blog/a.md", "blog/{,**/}*.md"));
        assert!(m("./blog/sub/b.md", "blog/{,**/}*.md"));
        assert!(m("./blog/sub/deep/c.md", "blog/{,**/}*.md"));
        assert!(!m("./blog/a.txt", "blog/{,**/}*.md"));
        assert!(!m("./other/a.md", "blog/{,**/}*.md"));
        assert!(m("./a.md", "{a,}.md"));
        assert!(m("./.md", "{a,}.md"));
        assert!(!m("./b.md", "{a,}.md"));
        assert!(m("./a/b/x.md", "{a/b,c}/x.md"));
        assert!(m("./c/x.md", "{a/b,c}/x.md"));
        assert!(!m("./a/x.md", "{a/b,c}/x.md"));
    }

    /// One name in braces is the braces as written: 11ty 3.1.8
    /// (https://github.com/brrrty/corpus/actions/runs/53077354783).
    #[test]
    fn a_single_name_in_braces_is_literal() {
        assert!(m("./posts/{eats}/lit.md", "posts/{eats}/*.md"));
        assert!(!m("./posts/eats/a.md", "posts/{eats}/*.md"));
        assert!(m("./posts/{EATS}/lit.md", "posts/{eats}/*.md"));
        assert!(m("./posts/{eats}/lit.md", "posts/{ea*}/*.md"));
        assert!(!m("./posts/eats/a.md", "posts/{ea*}/*.md"));
        assert!(m("./posts/x{a}y/m.md", "posts/x{a}y/*.md"));
        assert!(m("./posts/{a}/f.md", "posts/{a}/{f,g}.md"));
        assert!(m("./posts/b/{eats}1.md", "posts/{b,zz}/{eats}*.md"));
        assert!(!m("./posts/b/eats2.md", "posts/{b,zz}/{eats}*.md"));
    }

    #[test]
    fn unsupported_syntax_is_refused() {
        for g in [
            "./src/posts/{}.md",
            "./src/posts/{a/b}.md",
            "./src/posts/{a,..}.md",
            "./src/posts/{a,../b}.md",
            "./src/posts/{a,{b,c}}.md",
            "./src/posts/{1..3}.md",
            "./src/posts/{a,b.md",
            "./src/posts/[ab].md",
            "./src/posts/!(a*).md",
            "./src/posts/!().md",
            "./src/posts/!(a|).md",
            "./src/posts/!(!(a)).md",
            "./src/posts/@(a|b).md",
            "./src/posts/!(a.md",
            "!src/a.md",
            "./src/a(b).md",
            "./src/a|b.md",
            "./src/a\\*.md",
            "/src/posts/**/*.md",
            "../src/posts/**/*.md",
            "./src//posts/**/*.md",
            "./src/./posts/**/*.md",
            "./src/posts/**.md",
            "./src/posts/***/a.md",
            "./src/posts/",
            "./src/posts/**/",
            ".",
            "./",
            "./src/É.md",
            "./src/a@b.md",
        ] {
            assert!(Glob::new(g).is_err(), "{g}");
        }
    }
}
