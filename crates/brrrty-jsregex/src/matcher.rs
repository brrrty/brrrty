//! JavaScript regular expressions run on the `regex` crate, for
//! `brrrty-config`'s scripts and for Nunjucks's `r/.../` literals.
//!
//! [`compile`] takes a JavaScript pattern, the text between the slashes of
//! `/.../`, and flags (`g`, `i`, `m`, `s`, `u`). A pattern is translated
//! so the classes JavaScript defines mean the same here: `\s` is JavaScript's whitespace, `\d` and `\w` are ASCII
//! only, `\b` is ASCII, and `.` stops at `\n`, `\r`, `\u2028` and `\u2029`.
//! `replace` and `split` follow the JavaScript algorithms, including `$1`,
//! `$&`, `$<name>` in replacements and captured groups in `split` results.
//!
//! Only syntax that means exactly the same in JavaScript and in Rust is
//! accepted: literals, `\d \s \w \b` and their negations, `\n \r \t \f \v \0
//! \xHH \uHHHH`, escaped punctuation, `.`, `^`, `$`, `|`, groups `(...)`,
//! `(?:...)`, `(?<name>...)`, quantifiers and classes. Anything else (`\a`,
//! `\p{..}`, `(?i)`, `[]`, a bare `{`, ...) is refused. Some text is
//! refused too, where the result would differ: non-ASCII text with `i`,
//! text with characters outside the BMP (emoji) when the pattern could
//! split a surrogate pair (see `astral_safe`), and text with `\r`, U+2028
//! or U+2029 when `m` is used with `^` or `$`.
//!
//! The `regex` crate guarantees linear-time matching, so it has no
//! lookaround (`(?=`, `(?!`, `(?<=`, `(?<!`) and no backreferences (`\1`,
//! `\k<name>`). A pattern with either is refused with an error naming the
//! pattern. Other differences: matching is by Unicode code point, not
//! UTF-16 unit, so an emoji is one character to `.`; `^` and `$` with `m`
//! break lines at `\n` only; `{` is never a plain character; and the `y`,
//! `d` and `v` flags aren't supported.
//!
//! The pattern is read with this crate's lexer, which follows Node's
//! syntax (and is shared with `brrrty-prism`), so each part is judged by
//! what it means in JavaScript.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::classes::{DIGIT, SPACE, WORD};
use crate::lex::{How, LexError, Lexer, Open, Tok};
use regex::{Captures, Regex, RegexBuilder};

/// A compiled JavaScript pattern.
pub struct JsRegex {
    re: Regex,
    pub global: bool,
    named: bool,
    icase: bool,
    multiline: bool,
    unicode: bool,
    info: Info,
    /// The pattern behaves the same on text with characters outside the
    /// BMP, which JavaScript (without `u`) sees as two units each.
    astral_safe: bool,
}

/// What a pattern uses, for the checks made against text.
#[derive(Default, Clone, Copy)]
struct Info {
    /// A class range that spans U+D800 to U+DFFF, such as `[\uD7FF-\uE000]`:
    /// JavaScript's matches half of a surrogate pair, and Rust's has no
    /// surrogates, nor anything outside the BMP.
    surrogate_range: bool,
    /// `^` or `$`.
    anchors: bool,
    /// A letter (or `\w`, or an escape that may be one) that `i` would
    /// fold; without one, `i` changes nothing.
    cased: bool,
}

type Cache = HashMap<(String, String), Arc<JsRegex>>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
const CACHE_LIMIT: usize = 512;

/// The compiled `pattern` with `flags`, or why it can't be.
pub fn compile(pattern: &str, flags: &str) -> Result<Arc<JsRegex>, String> {
    let key = (pattern.to_string(), flags.to_string());
    if let Some(hit) = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|c| c.get(&key))
    {
        return Ok(hit.clone());
    }
    let made = Arc::new(build(pattern, flags).map_err(|why| {
        format!("invalid regular expression `{pattern}` with flags `{flags}`: {why}")
    })?);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, made.clone());
    Ok(made)
}

fn build(pattern: &str, flags: &str) -> Result<JsRegex, String> {
    let (mut global, mut icase, mut multi, mut dotall, mut unicode) =
        (false, false, false, false, false);
    for f in flags.chars() {
        let slot = match f {
            'g' => &mut global,
            'i' => &mut icase,
            'm' => &mut multi,
            's' => &mut dotall,
            'u' => &mut unicode,
            'y' | 'd' | 'v' => return Err(format!("the `{f}` flag isn't supported")),
            _ => return Err(format!("`{f}` isn't a regular expression flag")),
        };
        if *slot {
            return Err(format!("the `{f}` flag is repeated"));
        }
        *slot = true;
    }
    if icase && !pattern.is_ascii() {
        return Err("the `i` flag is only supported for patterns that are ASCII: JavaScript and Rust fold the case of other characters differently".into());
    }
    if !unicode && pattern.chars().any(|c| c as u32 > 0xFFFF) {
        return Err("a character outside the BMP needs the `u` flag, which makes JavaScript see it as one character and not two".into());
    }
    let (translated, info) = translate(pattern, dotall, unicode)?;
    let re = RegexBuilder::new(&translated)
        .case_insensitive(icase)
        .multi_line(multi)
        .size_limit(20 * 1024 * 1024)
        .build()
        .map_err(|e| {
            let text = e.to_string();
            text.lines()
                .rev()
                .find_map(|l| l.strip_prefix("error: "))
                .unwrap_or(&text)
                .to_string()
        })?;
    let named = re.capture_names().flatten().next().is_some();
    let hir = regex_syntax::ParserBuilder::new()
        .case_insensitive(icase)
        .multi_line(multi)
        .build()
        .parse(&translated)
        .map_err(|e| e.to_string())?;
    if repeats_nothing(&hir) {
        return Err("a repeated or optional group that can match nothing, such as `(a*)?` or `(?:x|)*`, isn't supported: JavaScript skips a repetition that matches nothing and Rust doesn't, so the match or its groups can differ; make the inside match at least one character".into());
    }
    if !captures_reset_alike(&hir) {
        return Err("a group that captures inside a repeated group, and can sit out a repetition, such as `(?:(a)|b)+` or `(?:(a)?b)*`, isn't supported: JavaScript clears it at the start of every repetition and Rust keeps its last value, so `$1` and `split` would differ; capture the repeated group as a whole, or make the inner group take part in every repetition".into());
    }
    let astral_safe = !info.surrogate_range && !re.is_match("") && astral_safe(&hir);
    Ok(JsRegex {
        re,
        global,
        named,
        icase,
        multiline: multi,
        unicode,
        info,
        astral_safe,
    })
}

const NO_LOOKAROUND: &str = "lookaround (lookahead and lookbehind) isn't supported: Brrrty's regular expressions have no lookaround or backreferences, so write the pattern without them";
const NO_BACKREF: &str = "backreferences aren't supported: Brrrty's regular expressions have no lookaround or backreferences, so write the pattern without them";

/// Characters `\` may escape to themselves.
const SYNTAX: &str = "^$\\.*+?()[]{}|/";

fn lex_error(e: LexError) -> String {
    match e {
        LexError::TrailingBackslash => "a backslash at the end of the pattern".into(),
        LexError::UnclosedClass => "a character class is never closed".into(),
        LexError::GroupName => "a group name must be ASCII letters, digits and `_`".into(),
    }
}

fn escape_error(n: char) -> String {
    format!(
        "the escape `\\{n}` isn't supported: it means something different, or is an error, in Rust's regular expressions"
    )
}

/// Rewrite a JavaScript pattern as one `regex` reads the same way. Only
/// syntax that means exactly the same in both is accepted; anything else
/// is refused, so a pattern never matches differently without notice. The
/// pattern is read with `brrrty_jsregex`'s lexer, which follows Node.
fn translate(pattern: &str, dotall: bool, unicode: bool) -> Result<(String, Info), String> {
    let mut lex = Lexer::new(pattern);
    let mut out = String::new();
    let mut info = Info::default();
    // Whether the last thing written can take a quantifier.
    let mut atom = false;
    while let Some(tok) = lex.next().map_err(lex_error)? {
        match tok {
            Tok::Char { c, how } => {
                atom = true;
                match how {
                    How::Plain => match c {
                        ']' | '}' => {
                            return Err(format!(
                                "a bare `{c}` isn't supported; escape it as `\\{c}`"
                            ));
                        }
                        '{' => return Err(BRACE.into()),
                        c => {
                            info.cased |= c.is_ascii_alphabetic();
                            out.push(c);
                        }
                    },
                    How::Escape(n) => match n {
                        '0' => out.push_str(r"\x00"),
                        'n' | 'r' | 't' | 'f' | 'v' => {
                            out.push('\\');
                            out.push(n);
                        }
                        '/' => out.push('/'),
                        // An identity escape without `u`; V8 rejects it
                        // with `u`, and Rust reads it as a literal hyphen.
                        '-' if !unicode => out.push_str(r"\-"),
                        n if SYNTAX.contains(n) => {
                            out.push('\\');
                            out.push(n);
                        }
                        n => return Err(escape_error(n)),
                    },
                    How::Hex => {
                        info.cased = true;
                        out.push_str(&format!("\\x{:02X}", c as u32));
                    }
                    How::Unicode => {
                        info.cased = true;
                        out.push_str(&format!("\\x{{{:X}}}", c as u32));
                    }
                    How::Control | How::BackslashC => return Err(escape_error('c')),
                }
            }
            Tok::Surrogate(_) => return Err("an escaped surrogate isn't supported".into()),
            Tok::ClassEscape(n) => {
                atom = true;
                info.cased |= n.eq_ignore_ascii_case(&'w');
                out.push_str(if n.is_ascii_uppercase() { "[^" } else { "[" });
                out.push_str(match n.to_ascii_lowercase() {
                    's' => SPACE,
                    'd' => DIGIT,
                    _ => WORD,
                });
                out.push(']');
            }
            Tok::Boundary { negate } => {
                atom = false;
                out.push_str(if negate { r"(?-u:\B)" } else { r"(?-u:\b)" });
            }
            Tok::Decimal(_) | Tok::NamedRef(_) => return Err(NO_BACKREF.into()),
            Tok::Octal { letter } => return Err(escape_error(letter)),
            Tok::ClassOpen { negated } => {
                atom = true;
                class(&mut lex, negated, &mut out, &mut info)?;
            }
            Tok::Dot => {
                atom = true;
                out.push_str(if dotall {
                    "(?s:.)"
                } else {
                    r"[^\n\r\u2028\u2029]"
                });
            }
            Tok::Start | Tok::End => {
                info.anchors = true;
                atom = false;
                out.push(if tok == Tok::Start { '^' } else { '$' });
            }
            Tok::Alt => {
                atom = false;
                out.push('|');
            }
            Tok::Open(open) => {
                atom = false;
                match open {
                    Open::Capture => out.push('('),
                    Open::NonCapture => out.push_str("(?:"),
                    Open::Look { .. } => return Err(NO_LOOKAROUND.into()),
                    Open::Named(name) => {
                        let ok = name
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                        if !ok {
                            return Err("a group name must be ASCII letters, digits and `_`".into());
                        }
                        out.push_str(&format!("(?P<{name}>"));
                    }
                    Open::Other => {
                        return Err("a group starting `(?` other than `(?:` and `(?<name>` isn't supported (Rust reads `(?i)` and the like as flags)".into());
                    }
                }
            }
            Tok::Close => {
                atom = true;
                out.push(')');
            }
            Tok::Quant {
                lazy, brace, op, ..
            } => {
                match brace {
                    // `{n}`, `{n,}`, `{n,m}`; a bare `{` is a literal in
                    // JavaScript and an error in Rust.
                    Some(body) => {
                        if !atom {
                            return Err(BRACE.into());
                        }
                        out.push('{');
                        out.push_str(&body);
                        out.push('}');
                    }
                    None => {
                        if !atom {
                            return Err(format!("`{op}` has nothing to repeat"));
                        }
                        out.push(op);
                    }
                }
                if lazy {
                    out.push('?');
                }
                atom = false;
            }
            Tok::Dash | Tok::ClassClose => unreachable!("only in a class"),
        }
    }
    Ok((out, info))
}

const BRACE: &str =
    "a `{` that isn't a `{n}`, `{n,}` or `{n,m}` quantifier isn't supported; escape it as `\\{`";

/// The rest of a character class, after its `[` or `[^`.
fn class(lex: &mut Lexer, negated: bool, out: &mut String, info: &mut Info) -> Result<(), String> {
    out.push('[');
    if negated {
        out.push('^');
    }
    if lex.peek() == Ok(Some(Tok::ClassClose)) {
        return Err("an empty character class (`[]` or `[^]`) isn't supported".into());
    }
    // `prev_set`: the last item was `\d`, `\s` or `\w`.
    let mut prev_set = false;
    // The last item's character, and the start of a range whose end comes
    // next.
    let mut prev: Option<u32> = None;
    let mut range_from: Option<u32> = None;
    loop {
        let tok = lex.next().map_err(lex_error)?;
        let mut set = false;
        // The character this item stands for, if it is one.
        let item: Option<u32>;
        // Whether this is a `-` between the ends of a range.
        let mut range = false;
        match tok {
            None => return Err(lex_error(LexError::UnclosedClass)),
            Some(Tok::ClassClose) => break,
            Some(Tok::Char { c, how }) => {
                item = Some(c as u32);
                match how {
                    How::Plain => match c {
                        '[' | '&' | '~' => {
                            out.push('\\');
                            out.push(c);
                        }
                        c => {
                            info.cased |= c.is_ascii_alphabetic();
                            out.push(c);
                        }
                    },
                    How::Escape(n) => match n {
                        'b' => out.push_str(r"\x08"),
                        '0' => out.push_str(r"\x00"),
                        'n' | 'r' | 't' | 'f' | 'v' => {
                            out.push('\\');
                            out.push(n);
                        }
                        '/' => out.push('/'),
                        n if SYNTAX.contains(n) || n == '-' => {
                            out.push('\\');
                            out.push(n);
                        }
                        n => return Err(class_escape_error(n)),
                    },
                    How::Hex => {
                        info.cased = true;
                        out.push_str(&format!("\\x{:02X}", c as u32));
                    }
                    How::Unicode => {
                        info.cased = true;
                        out.push_str(&format!("\\x{{{:X}}}", c as u32));
                    }
                    How::Control | How::BackslashC => return Err(class_escape_error('c')),
                }
            }
            Some(Tok::Surrogate(_)) => return Err("an escaped surrogate isn't supported".into()),
            Some(Tok::ClassEscape(n)) if n.is_ascii_lowercase() => {
                set = true;
                item = None;
                info.cased |= n == 'w';
                out.push_str(match n {
                    's' => SPACE,
                    'd' => DIGIT,
                    _ => WORD,
                });
            }
            Some(Tok::ClassEscape(n)) | Some(Tok::Octal { letter: n }) => {
                return Err(class_escape_error(n));
            }
            Some(Tok::Dash) => {
                // A range's ends must be single characters, and `--` is a
                // set difference in Rust.
                let next = lex.peek();
                if next == Ok(Some(Tok::Dash)) {
                    return Err("`--` in a character class isn't supported".into());
                }
                let next_set = matches!(next, Ok(Some(Tok::ClassEscape(_))));
                range = next != Ok(Some(Tok::ClassClose))
                    && !out.ends_with('[')
                    && !out.ends_with("[^");
                if range && (prev_set || next_set) {
                    return Err("a range with a class like `\\w` at an end isn't supported".into());
                }
                item = if range { None } else { Some('-' as u32) };
                if range {
                    range_from = prev.take();
                }
                out.push('-');
            }
            Some(_) => unreachable!("the lexer gives only class tokens in a class"),
        }
        prev_set = set;
        if !range {
            match (range_from.take(), item) {
                (Some(from), Some(to)) => {
                    info.surrogate_range |= from < 0xD800 && to > 0xDFFF;
                    prev = None;
                }
                _ => prev = item,
            }
        }
    }
    out.push(']');
    Ok(())
}

fn class_escape_error(n: char) -> String {
    format!("the escape `\\{n}` isn't supported in a character class")
}

/// Whether `hir`, a pattern without the `u` flag, matches text with
/// characters outside the BMP the way JavaScript does. JavaScript sees each
/// such character as two UTF-16 units (a surrogate pair) and Rust as one,
/// so the two agree as long as no match, and no group in one, can start or
/// end between the two halves, and nothing counts them as two.
///
/// Only a class that has characters outside the BMP (`.`, a negated class,
/// `\S`, `\D`, `\W`) can match one half of a pair in JavaScript. Each must
/// be a greedy, unbounded loop of its own (`[^>]+`, `.*`), and nothing that
/// can come right after the loop may be such a class too. Then:
///
/// - The loop eats a pair whole, since it matches both halves.
/// - A loop can only stop between the halves if what follows it matches
///   there: it can't consume the second half (only those classes can), and
///   `^`, `$` and `\b` are false between two halves. So JavaScript
///   backtracks past that point, as Rust does past the character.
/// - A match can't start at a second half: whatever matches from there
///   matched from the first half too (the loop eats it), and JavaScript
///   tries that first.
/// - A pattern that can match the empty string is refused, since
///   JavaScript then steps one unit past it, into a pair. So is `\B`,
///   which is true between the halves.
fn astral_safe(hir: &regex_syntax::hir::Hir) -> bool {
    !nullable(hir) && safe(hir, false)
}

/// Whether `hir` has a repetition with optional iterations (`?`, `*`, `+`,
/// `{n,m}` with m > n) over something that can match nothing. JavaScript
/// fails an optional iteration that matches nothing and tries the next
/// choice, where Rust accepts it: on `a`, `(?:b?|a)?` matches `a` in
/// JavaScript and nothing in Rust, and `(a*)?` leaves its group undefined
/// in JavaScript and empty in Rust.
fn repeats_nothing(hir: &regex_syntax::hir::Hir) -> bool {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Literal(_) | HirKind::Class(_) => false,
        HirKind::Repetition(r) => {
            (r.max != Some(r.min) && nullable(&r.sub)) || repeats_nothing(&r.sub)
        }
        HirKind::Capture(c) => repeats_nothing(&c.sub),
        HirKind::Concat(xs) | HirKind::Alternation(xs) => xs.iter().any(repeats_nothing),
    }
}

/// Whether every group that captures inside a repetition of more than one
/// pass (`+`, `*`, `{2,}`) is set by each pass. JavaScript clears such a
/// group at the start of every pass and Rust keeps the value from the last
/// pass that set it, so on `ab`, `(?:(a)|b)+` leaves `$1` undefined in
/// JavaScript and `a` in Rust. When each pass sets the group, the last pass
/// gives both the same value.
fn captures_reset_alike(hir: &regex_syntax::hir::Hir) -> bool {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Literal(_) | HirKind::Class(_) => true,
        HirKind::Repetition(r) => {
            let mut inside = Vec::new();
            capture_indexes(&r.sub, &mut inside);
            let set = always_set(&r.sub);
            (r.max == Some(1) || inside.iter().all(|i| set.contains(i)))
                && captures_reset_alike(&r.sub)
        }
        HirKind::Capture(c) => captures_reset_alike(&c.sub),
        HirKind::Concat(xs) | HirKind::Alternation(xs) => xs.iter().all(captures_reset_alike),
    }
}

/// Every capture group index inside `hir`.
fn capture_indexes(hir: &regex_syntax::hir::Hir, out: &mut Vec<u32>) {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Literal(_) | HirKind::Class(_) => {}
        HirKind::Repetition(r) => capture_indexes(&r.sub, out),
        HirKind::Capture(c) => {
            out.push(c.index);
            capture_indexes(&c.sub, out);
        }
        HirKind::Concat(xs) | HirKind::Alternation(xs) => {
            xs.iter().for_each(|x| capture_indexes(x, out))
        }
    }
}

/// The capture groups every match of `hir` sets.
fn always_set(hir: &regex_syntax::hir::Hir) -> Vec<u32> {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Literal(_) | HirKind::Class(_) => Vec::new(),
        HirKind::Repetition(r) if r.min >= 1 => always_set(&r.sub),
        HirKind::Repetition(_) => Vec::new(),
        HirKind::Capture(c) => {
            let mut out = always_set(&c.sub);
            out.push(c.index);
            out
        }
        HirKind::Concat(xs) => xs.iter().flat_map(always_set).collect(),
        HirKind::Alternation(xs) => {
            let mut sets = xs.iter().map(always_set);
            let first = sets.next().unwrap_or_default();
            sets.fold(first, |acc, s| {
                acc.into_iter().filter(|i| s.contains(i)).collect()
            })
        }
    }
}

/// Whether a class can match something outside the BMP (and so, in
/// JavaScript, half of a surrogate pair).
fn wide(class: &regex_syntax::hir::Class) -> bool {
    use regex_syntax::hir::Class;
    match class {
        Class::Unicode(c) => c.ranges().iter().any(|r| r.end() > '\u{FFFF}'),
        Class::Bytes(_) => true,
    }
}

/// Whether `hir` can match without consuming anything (assertions count
/// as matching nothing).
fn nullable(hir: &regex_syntax::hir::Hir) -> bool {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => true,
        HirKind::Literal(_) | HirKind::Class(_) => false,
        HirKind::Repetition(r) => r.min == 0 || nullable(&r.sub),
        HirKind::Capture(c) => nullable(&c.sub),
        HirKind::Concat(xs) => xs.iter().all(nullable),
        HirKind::Alternation(xs) => xs.iter().any(nullable),
    }
}

/// Whether the first character `hir` consumes can be one a [`wide`] class
/// matches.
fn starts_wide(hir: &regex_syntax::hir::Hir) -> bool {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Literal(_) => false,
        HirKind::Class(c) => wide(c),
        HirKind::Repetition(r) => starts_wide(&r.sub),
        HirKind::Capture(c) => starts_wide(&c.sub),
        HirKind::Concat(xs) => concat_starts_wide(xs),
        HirKind::Alternation(xs) => xs.iter().any(starts_wide),
    }
}

fn concat_starts_wide(xs: &[regex_syntax::hir::Hir]) -> bool {
    for x in xs {
        if starts_wide(x) {
            return true;
        }
        if !nullable(x) {
            return false;
        }
    }
    false
}

/// The check behind [`astral_safe`]. `follow_wide`: what can come right
/// after `hir` may start with a [`wide`] class.
fn safe(hir: &regex_syntax::hir::Hir, follow_wide: bool) -> bool {
    use regex_syntax::hir::{HirKind, Look};
    match hir.kind() {
        HirKind::Empty | HirKind::Literal(_) => true,
        HirKind::Look(l) => !matches!(l, Look::WordAsciiNegate | Look::WordUnicodeNegate),
        HirKind::Class(c) => !wide(c),
        HirKind::Repetition(r) => match r.sub.kind() {
            HirKind::Class(c) if wide(c) => {
                r.greedy && r.max.is_none() && r.min <= 1 && !follow_wide
            }
            _ => {
                let again = r.max != Some(1) && starts_wide(&r.sub);
                safe(&r.sub, follow_wide || again)
            }
        },
        HirKind::Capture(c) => safe(&c.sub, follow_wide),
        HirKind::Concat(xs) => xs.iter().enumerate().all(|(i, x)| {
            let rest = &xs[i + 1..];
            let follow = concat_starts_wide(rest) || (rest.iter().all(nullable) && follow_wide);
            safe(x, follow)
        }),
        HirKind::Alternation(xs) => xs.iter().all(|x| safe(x, follow_wide)),
    }
}

/// The next character boundary after `i`.
fn advance(s: &str, i: usize) -> usize {
    i + s[i..].chars().next().map_or(1, char::len_utf8)
}

impl JsRegex {
    /// Refuse text the pattern would treat differently from JavaScript.
    fn check(&self, s: &str) -> Result<(), String> {
        if self.icase && self.info.cased && !s.is_ascii() {
            return Err("the `i` flag is only supported for ASCII text: JavaScript and Rust fold the case of other characters differently".into());
        }
        if !self.unicode && !self.astral_safe && s.chars().any(|c| c as u32 > 0xFFFF) {
            return Err("this pattern can't be used on text with characters outside the BMP (such as emoji): JavaScript sees each as two characters, and a match could start, end or count between them; add the `u` flag if that is what it should do, or write `.` and negated classes like `[^>]` as greedy loops (`[^>]+`, `.*`) that a character such as `>` follows".into());
        }
        if self.multiline && self.info.anchors && s.contains(['\r', '\u{2028}', '\u{2029}']) {
            return Err("`^` and `$` with the `m` flag only break lines at `\\n` here, and JavaScript also breaks them at `\\r`, U+2028 and U+2029, which this text has".into());
        }
        Ok(())
    }

    pub fn is_match(&self, s: &str) -> Result<bool, String> {
        self.check(s)?;
        Ok(self.re.is_match(s))
    }

    /// `s.replace(re, replacement)`: every match with `g`, else the first.
    pub fn replace(&self, s: &str, replacement: &str) -> Result<String, String> {
        self.check(s)?;
        let mut out = String::new();
        let mut last = 0;
        let mut at = 0;
        while at <= s.len() {
            let Some(caps) = self.re.captures_at(s, at) else {
                break;
            };
            let m = caps.get(0).expect("group 0");
            out.push_str(&s[last..m.start()]);
            self.expand(replacement, &caps, s, &mut out);
            last = m.end();
            at = if m.is_empty() {
                advance(s, m.end())
            } else {
                m.end()
            };
            if !self.global {
                break;
            }
        }
        out.push_str(&s[last.min(s.len())..]);
        Ok(out)
    }

    /// JavaScript's replacement patterns: `$$ $& $` $' $n $nn $<name>`.
    fn expand(&self, rep: &str, caps: &Captures<'_>, s: &str, out: &mut String) {
        let m = caps.get(0).expect("group 0");
        let groups = caps.len() - 1;
        let b = rep.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] != b'$' || i + 1 >= b.len() {
                let n = rep[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&rep[i..i + n]);
                i += n;
                continue;
            }
            match b[i + 1] {
                b'$' => {
                    out.push('$');
                    i += 2;
                }
                b'&' => {
                    out.push_str(m.as_str());
                    i += 2;
                }
                b'`' => {
                    out.push_str(&s[..m.start()]);
                    i += 2;
                }
                b'\'' => {
                    out.push_str(&s[m.end()..]);
                    i += 2;
                }
                d1 @ b'0'..=b'9' => {
                    let one = usize::from(d1 - b'0');
                    let two = b
                        .get(i + 2)
                        .filter(|d| d.is_ascii_digit())
                        .map(|d| one * 10 + usize::from(d - b'0'));
                    match (two, one) {
                        (Some(n), _) if (1..=groups).contains(&n) => {
                            out.push_str(caps.get(n).map_or("", |g| g.as_str()));
                            i += 3;
                        }
                        (_, n) if (1..=groups).contains(&n) => {
                            out.push_str(caps.get(n).map_or("", |g| g.as_str()));
                            i += 2;
                        }
                        _ => {
                            out.push('$');
                            i += 1;
                        }
                    }
                }
                b'<' if self.named => match rep[i + 2..].find('>') {
                    Some(end) => {
                        let name = &rep[i + 2..i + 2 + end];
                        out.push_str(caps.name(name).map_or("", |g| g.as_str()));
                        i += end + 3;
                    }
                    None => {
                        out.push('$');
                        i += 1;
                    }
                },
                _ => {
                    out.push('$');
                    i += 1;
                }
            }
        }
    }

    /// `s.split(re)`: the pieces between matches, with each match's
    /// captured groups between them (`None` for a group that didn't take
    /// part).
    pub fn split(&self, s: &str) -> Result<Vec<Option<String>>, String> {
        self.check(s)?;
        if s.is_empty() {
            return Ok(if self.re.is_match(s) {
                Vec::new()
            } else {
                vec![Some(String::new())]
            });
        }
        let mut out = Vec::new();
        let mut p = 0;
        let mut q = 0;
        // Without groups only the match's bounds are needed, which the
        // matcher finds without the slower capture search.
        let groups = self.re.captures_len() > 1;
        while q < s.len() {
            let (m, caps) = if groups {
                let Some(caps) = self.re.captures_at(s, q) else {
                    break;
                };
                (caps.get(0).expect("group 0"), Some(caps))
            } else {
                let Some(m) = self.re.find_at(s, q) else {
                    break;
                };
                (m, None)
            };
            // A match that ends where the last piece began, or at the end
            // of the text, splits nothing.
            if m.start() >= s.len() {
                break;
            }
            if m.end() == p || (m.is_empty() && m.start() == p) {
                q = advance(s, m.start().max(q));
                continue;
            }
            out.push(Some(s[p..m.start()].to_string()));
            if let Some(caps) = &caps {
                for g in 1..caps.len() {
                    out.push(caps.get(g).map(|g| g.as_str().to_string()));
                }
            }
            p = m.end();
            q = p;
        }
        out.push(Some(s[p..].to_string()));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphen_escape_outside_a_class_is_a_literal_hyphen() {
        let re = compile("([0-9][0-9]\\-)", "g").expect("`\\-` is an identity escape without `u`");
        assert_eq!(re.replace("01-intro", "").unwrap(), "intro");
        assert!(re.is_match("12-").unwrap());
        assert!(!re.is_match("1234").unwrap());
    }

    #[test]
    fn hyphen_escape_outside_a_class_is_refused_with_the_u_flag() {
        // V8 rejects `\-` outside a class in unicode mode.
        assert!(compile("a\\-b", "u").is_err());
        // Inside a class it is still fine.
        assert!(compile("[a\\-b]", "u").is_ok());
    }
}
