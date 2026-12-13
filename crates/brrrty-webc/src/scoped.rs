//! `webc:scoped`: the class name `ComponentManager.getScopedStyleHash` makes
//! and the selector rewrite of `css.js` (`CssPrefixer`).
//!
//! `@11ty/webc` parses the CSS with css-tree and writes it back with its
//! generator, which drops whitespace and comments. This port covers plain
//! rules (type, class, id, `:pseudo` and `::pseudo-element` selectors, the
//! four combinators, simple declarations) and refuses the rest, rather than
//! guess at what css-tree would write.

use sha2::{Digest, Sha256};

/// The hash of several style texts, hashed one after the other.
pub(crate) fn hash_of_all(texts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for text in texts {
        hasher.update(text.as_bytes());
    }
    digest(&mut hasher)
}

/// `getDigest`: `w` and the first 8 characters of the lowercased base64url
/// SHA-256.
fn digest(hasher: &mut Sha256) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = hasher.clone().finalize();
    // 8 characters of base64 are the first 6 bytes.
    let mut out = String::from("w");
    for chunk in bytes[..6].chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        for shift in [18, 12, 6, 0] {
            out.push(ALPHABET[((n >> shift) & 63) as usize].to_ascii_lowercase() as char);
        }
    }
    out
}

/// Prefix every selector in `css` with `.prefix`, as `CssPrefixer.process`.
/// `Err` names what isn't supported.
pub(crate) fn prefix_css(css: &str, prefix: &str) -> Result<String, String> {
    let (css, comments) = strip_comments(css);
    let mut out = String::new();
    let mut pos = 0;
    loop {
        pos += css[pos..].len() - css[pos..].trim_start_matches(is_css_whitespace).len();
        let rest = &css[pos..];
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('@') {
            return Err("an at-rule inside `<style webc:scoped>`".to_string());
        }
        let open = rest
            .find('{')
            .ok_or("CSS that isn't a list of rules in `<style webc:scoped>`")?
            + pos;
        let close = css[open + 1..]
            .find(['{', '}'])
            .map(|i| i + open + 1)
            .filter(|&i| css.as_bytes()[i] == b'}')
            .ok_or("nested CSS in `<style webc:scoped>`")?;
        // A comment ends a token, and a selector can't be written back with
        // one in it: refuse those. (One before the selector, or after the
        // rule, is just dropped.)
        if comments.iter().any(|&c| c > pos && c <= open) {
            return Err(format!(
                "a comment inside the selector `{}` in `<style webc:scoped>`",
                show(&css[pos..open])
            ));
        }
        let selectors = prefix_selectors(&css[pos..open], prefix)?;
        let body = declarations(&css[open + 1..close], &comments, open + 1)?;
        out.push_str(&format!("{selectors}{{{body}}}"));
        pos = close + 1;
    }
    Ok(out)
}

/// `css` without its comments, and the byte offsets in the result where
/// they were. Comment positions live beside the text, never in it, so no
/// input character can be mistaken for one.
fn strip_comments(css: &str) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut at = Vec::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        at.push(out.len());
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return (out, at),
        }
    }
    out.push_str(rest);
    (out, at)
}

/// `s` for an error message: whitespace other than a plain space and control
/// characters as `\u{..}`, so what was refused can be seen.
fn show(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || (c.is_whitespace() && c != ' ') {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// css-syntax-3 whitespace: space, tab, LF, CR and FF. Not Rust's Unicode
/// set: NBSP and U+3000 are name code points and VT is a delim to the CSS
/// tokenizer, so they never separate tokens (they are refused).
fn is_css_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn prefix_selectors(list: &str, prefix: &str) -> Result<String, String> {
    let mut selectors = Vec::new();
    for selector in list.split(',') {
        selectors.push(prefix_selector(
            selector.trim_matches(is_css_whitespace),
            prefix,
        )?);
    }
    Ok(selectors.join(","))
}

fn prefix_selector(selector: &str, prefix: &str) -> Result<String, String> {
    let unsupported = || format!("the selector `{}` in `<style webc:scoped>`", show(selector));
    if selector.is_empty() || selector.contains(['(', '[', '\\', '"', '\'', '|', '%']) {
        return Err(unsupported());
    }
    // Compounds and combinators, as css-tree writes them.
    let mut compounds: Vec<String> = Vec::new();
    let mut combinator = String::new();
    let mut compound = String::new();
    let flush = |compound: &mut String, compounds: &mut Vec<String>, combinator: &mut String| {
        if !compound.is_empty() {
            compounds.push(format!("{combinator}{compound}"));
            compound.clear();
            combinator.clear();
        }
    };
    for c in selector.chars() {
        match c {
            '>' | '+' | '~' => {
                flush(&mut compound, &mut compounds, &mut combinator);
                combinator = c.to_string();
            }
            c if is_css_whitespace(c) => {
                flush(&mut compound, &mut compounds, &mut combinator);
                if combinator.is_empty() && !compounds.is_empty() {
                    combinator = " ".to_string();
                }
            }
            c if is_ident_char(c) || matches!(c, '.' | '#' | ':' | '*') => compound.push(c),
            _ => return Err(unsupported()),
        }
    }
    flush(&mut compound, &mut compounds, &mut combinator);
    if !combinator.is_empty() && combinator != " " || compounds.is_empty() {
        return Err(unsupported());
    }
    let first = &compounds[0];
    // from/to/percentages are keyframe selectors, which only live in at-rules.
    if first == "from" || first == "to" || first.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(unsupported());
    }
    if let Some(after) = first.strip_prefix(":host") {
        // `:host` becomes the class; `:host-context` and `:host(...)` aren't ported.
        if after.is_empty() || after.starts_with([':', '.', '#']) {
            return Ok(format!(".{prefix}{after}{}", compounds[1..].concat()));
        }
        return Err(unsupported());
    }
    Ok(format!(".{prefix} {}", compounds.concat()))
}

/// A value's whitespace as css-tree's generator writes it: whitespace around
/// commas goes, and between two words it stays only where the tokenizer needs
/// it to keep them apart. Each word is classified by the CSS tokenizer's
/// grammar (css-syntax-3 §4.3) and the join decided by the token pair:
/// - a name or number followed by a name or number: a space;
/// - an ident or dimension followed by a `-` led word: a space (without it
///   the `-` would continue the name);
/// - a number followed by a `-` led number, dimension or percentage: joined
///   (`0 -1px` is `0-1px`).
///
/// Any other pair with whitespace between it, and any word the classifier
/// doesn't know, is `None`: not known, so not guessed.
fn join_value(value: &str) -> Option<String> {
    use Token::*;
    let mut out = String::new();
    for (i, part) in value.split(',').enumerate() {
        if i > 0 {
            out.push(',');
        }
        let mut prev: Option<(&str, Token)> = None;
        for word in part.split(is_css_whitespace).filter(|w| !w.is_empty()) {
            let kind = classify(word)?;
            if let Some((_, prev_kind)) = prev {
                let signed = word.starts_with('-');
                let named = |k: Token| matches!(k, Ident | Number | Dimension);
                if signed && matches!(prev_kind, Ident | Dimension) {
                    out.push(' ');
                } else if signed
                    && prev_kind == Number
                    && matches!(kind, Number | Dimension | Percentage)
                {
                    // joined
                } else if !signed && named(prev_kind) && named(kind) {
                    out.push(' ');
                } else {
                    return None;
                }
            }
            out.push_str(word);
            prev = Some((word, kind));
        }
    }
    Some(out)
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Token {
    Ident,
    Number,
    Dimension,
    Percentage,
    Hash,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The length of the number at the start of `s` (optional sign, digits,
/// optional `.digits`, optional exponent), as css-syntax-3 consumes one.
fn number_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int = digits(i);
    i += int;
    let mut has_digits = int > 0;
    if b.get(i) == Some(&b'.') && digits(i + 1) > 0 {
        i += 1 + digits(i + 1);
        has_digits = true;
    }
    if !has_digits {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exp = digits(i + 1 + sign);
        if exp > 0 {
            i += 1 + sign + exp;
        }
    }
    Some(i)
}

/// The token a whole word is, or `None` when it's more than one token or
/// not one this port knows (so a stray `.` or `-` is refused, not guessed).
fn classify(word: &str) -> Option<Token> {
    if let Some(len) = number_len(word) {
        let rest = &word[len..];
        let mut chars = rest.chars();
        return match chars.next() {
            None => Some(Token::Number),
            Some('%') if rest.len() == 1 => Some(Token::Percentage),
            Some(c) if is_name_start(c) && rest.chars().all(is_name) => Some(Token::Dimension),
            _ => None,
        };
    }
    if let Some(hash) = word.strip_prefix('#') {
        return (!hash.is_empty() && hash.chars().all(is_name)).then_some(Token::Hash);
    }
    let name = word.strip_prefix('-').unwrap_or(word);
    let first = name.chars().next()?;
    ((is_name_start(first) || (first == '-' && name.len() > 1 && word.starts_with('-')))
        && name.chars().all(is_name))
    .then_some(Token::Ident)
}

/// The declarations of a rule body that starts at `base` in the comment-free
/// text; a comment inside it is a space (it ends a token). An empty
/// declaration is only known to be dropped at the very end, so it's refused
/// anywhere else.
fn declarations(body: &str, comments: &[usize], base: usize) -> Result<String, String> {
    let mut spaced = String::new();
    for (i, c) in body.char_indices() {
        if comments.contains(&(base + i)) {
            spaced.push(' ');
        }
        spaced.push(c);
    }
    if comments.contains(&(base + body.len())) {
        spaced.push(' ');
    }
    let parts: Vec<&str> = spaced.split(';').collect();
    let mut out = Vec::new();
    for (i, declaration) in parts.iter().enumerate() {
        let declaration = declaration.trim_matches(is_css_whitespace);
        let unsupported = || {
            format!(
                "the declaration `{}` in `<style webc:scoped>`",
                show(declaration)
            )
        };
        if declaration.is_empty() {
            if i + 1 == parts.len() {
                continue;
            }
            return Err("an empty declaration (`;;`) in `<style webc:scoped>`".to_string());
        }
        let (property, value) = declaration.split_once(':').ok_or_else(unsupported)?;
        let property = property.trim_matches(is_css_whitespace);
        if property.is_empty() || property.starts_with("--") || !property.chars().all(is_ident_char)
        {
            return Err(unsupported());
        }
        let (value, important) = match value
            .trim_matches(is_css_whitespace)
            .strip_suffix("!important")
        {
            Some(v) => (v.trim_end_matches(is_css_whitespace), "!important"),
            None => (value.trim_matches(is_css_whitespace), ""),
        };
        let allowed = |c: char| {
            is_ident_char(c) || matches!(c, '.' | '%' | '#' | ',') || is_css_whitespace(c)
        };
        if value.is_empty() || !value.chars().all(allowed) {
            return Err(unsupported());
        }
        let value = join_value(value).ok_or_else(unsupported)?;
        out.push(format!("{property}:{value}{important}"));
    }
    Ok(out.join(";"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_selectors_and_minifies() {
        let css =
            "/* c */ .a , b > c { color : red ; margin:0 auto !important }\n:host{display:block}";
        assert_eq!(
            prefix_css(css, "wx").unwrap(),
            ".wx .a,.wx b>c{color:red;margin:0 auto!important}.wx{display:block}"
        );
    }

    #[test]
    fn refuses_what_it_cannot_write_like_css_tree() {
        for css in [
            "@media print{a{b:c}}",
            "a:not(.b){c:d}",
            "a{b:calc(1px + 2px)}",
            "a{--x:1}",
            // Pairs whose generator spacing isn't known.
            "a{b:50% 50%}",
            "a{b:solid #fff}",
        ] {
            assert!(prefix_css(css, "wx").is_err(), "{css}");
        }
    }

    #[test]
    fn hash_is_w_and_eight_lowercase_base64url_characters() {
        let h = hash_of_all(&[""]);
        assert_eq!(h.len(), 9);

        assert_eq!(hash_of_all(&["a", "b"]), hash_of_all(&["ab"]));
    }

    #[test]
    fn classifies_words_like_the_css_tokenizer() {
        use Token::*;
        for (word, kind) in [
            ("inf", Some(Ident)),
            ("nan", Some(Ident)),
            ("Infinity", Some(Ident)),
            ("-x", Some(Ident)),
            ("1e3", Some(Number)),
            ("1E3", Some(Number)),
            ("1e-3", Some(Number)),
            (".5", Some(Number)),
            ("-1", Some(Number)),
            ("-1px", Some(Dimension)),
            ("1e", Some(Dimension)),
            ("10%", Some(Percentage)),
            ("#fff", Some(Hash)),
            ("1.", None),
            ("-", None),
            ("1.e3", None),
            ("#", None),
        ] {
            assert_eq!(classify(word), kind, "{word}");
        }
    }

    #[test]
    fn idents_before_signed_numbers_keep_their_space() {
        for (css, out) in [
            ("a{b:inf -1px}", "a{b:inf -1px}"),
            (
                "a{b:nan -1px;c:infinity -2px}",
                "a{b:nan -1px;c:infinity -2px}",
            ),
            ("a{b:0 -1px}", "a{b:0-1px}"),
            ("a{b:1E3 -1px}", "a{b:1E3-1px}"),
        ] {
            assert_eq!(prefix_css(css, "w").unwrap(), format!(".w {out}"), "{css}");
        }
    }

    #[test]
    fn a_comment_ends_a_token_in_a_value_and_is_refused_in_a_selector() {
        for (css, out) in [
            ("a{b:1px/**/solid}", "a{b:1px solid}"),
            ("a{b:a/**/-1px}", "a{b:a -1px}"),
            ("a{b:0/**/-1px}", "a{b:0-1px}"),
            ("/* c */a{b:c}/* d */e{f:g}", "a{b:c}.w e{f:g}"),
        ] {
            let want = out.replacen("a{", ".w a{", 1);
            assert_eq!(prefix_css(css, "w").unwrap(), want, "{css}");
        }
        for css in [
            "a/**/b{c:d}",
            "a/**/{c:d}",
            "a{co/**/lor:red}",
            "a /**/ b{c:d}",
        ] {
            assert!(prefix_css(css, "w").is_err(), "{css}");
        }
    }

    #[test]
    fn only_css_whitespace_separates_tokens() {
        for css in [
            "a{b:x\u{a0}y}",
            "a{b:1px\u{a0}solid}",
            "a\u{a0}b{c:d}",
            "a{b\u{a0}:c}",
            "a{b:1px\u{3000}solid}",
            "a{b:x\u{2028}y}",
            "a{b:x\u{b}y}",
        ] {
            assert!(prefix_css(css, "w").is_err(), "{css:?}");
        }
    }

    #[test]
    fn a_literal_control_character_is_not_a_comment() {
        // U+0001 used to mark comment positions; it is ordinary input.
        for css in ["a{b:x\u{1}y}", "a{b:x\u{1}}", "\u{1}a{b:c}"] {
            assert!(prefix_css(css, "w").is_err(), "{css:?}");
        }
    }

    #[test]
    fn empty_declarations_are_refused_unless_trailing() {
        for css in ["a{b:x;;c:d}", "a{;b:c}", "a{b:c;;}", "a{b:c; ;d:e}", "a{;}"] {
            assert!(prefix_css(css, "w").is_err(), "{css}");
        }
        for (css, out) in [
            ("a{}", "a{}"),
            ("a{b:c;}", "a{b:c}"),
            ("a{ b:c ; }", "a{b:c}"),
        ] {
            assert_eq!(prefix_css(css, "w").unwrap(), format!(".w {out}"), "{css}");
        }
    }

    #[test]
    fn refusals_escape_non_printing_characters() {
        let err = prefix_css("a{b:1px\u{b}solid}", "w").unwrap_err();
        assert!(err.contains("\\u{b}"), "{err}");
        assert!(!err.contains('\u{b}'), "{err:?}");
    }

    #[test]
    fn selectors_css_tree_keeps_raw_or_doubles_are_refused() {
        // css-tree can't parse these preludes and keeps them as Raw, which
        // webc writes unprefixed; and it keeps repeated combinators that a
        // hand join would lose. Refused, not guessed.
        for selector in [
            "a.", "a#", "a:", "a::", ".", "#", ":", "a..b", ".1a", "-1a", "a:1", "a:b:", ":::a",
            ".-1", "a.-", "-", ":host:", ":host.", "a>>b", "a > > b", "a>+b",
        ] {
            let css = format!("{selector}{{b:c}}");
            assert!(prefix_css(&css, "w").is_err(), "{css}");
        }
        // A property css-tree can't parse is Raw too, and webc keeps its spaces.
        assert!(prefix_css("a{1b : c}", "w").is_err());
    }
}
