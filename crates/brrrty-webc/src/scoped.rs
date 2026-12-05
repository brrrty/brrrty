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
    let css = strip_comments(css);
    let mut out = String::new();
    let mut rest = css.trim();
    while !rest.is_empty() {
        if rest.starts_with('@') {
            return Err("an at-rule inside `<style webc:scoped>`".to_string());
        }
        let open = rest
            .find('{')
            .ok_or("CSS that isn't a list of rules in `<style webc:scoped>`")?;
        let close = rest[open + 1..]
            .find(['{', '}'])
            .map(|i| i + open + 1)
            .filter(|&i| rest.as_bytes()[i] == b'}')
            .ok_or("nested CSS in `<style webc:scoped>`")?;
        let selectors = prefix_selectors(&rest[..open], prefix)?;
        let body = declarations(&rest[open + 1..close])?;
        out.push_str(&format!("{selectors}{{{body}}}"));
        rest = rest[close + 1..].trim_start();
    }
    Ok(out)
}

fn strip_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn prefix_selectors(list: &str, prefix: &str) -> Result<String, String> {
    let mut selectors = Vec::new();
    for selector in list.split(',') {
        selectors.push(prefix_selector(selector.trim(), prefix)?);
    }
    Ok(selectors.join(","))
}

fn prefix_selector(selector: &str, prefix: &str) -> Result<String, String> {
    let unsupported = || format!("the selector `{selector}` in `<style webc:scoped>`");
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
            c if c.is_whitespace() => {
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
/// it to keep them apart (a name character or digit on both sides). A number
/// followed by a `-` led number joins (`0 -1px` is `0-1px`). Any other pair
/// with whitespace between it is `None`: not known, so not guessed.
fn join_value(value: &str) -> Option<String> {
    let mut out = String::new();
    for (i, part) in value.split(',').enumerate() {
        if i > 0 {
            out.push(',');
        }
        let mut prev: Option<&str> = None;
        for word in part.split_whitespace() {
            if let Some(prev) = prev {
                let ends_name = prev.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
                let starts_name = word.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
                let is_number = |w: &str| w.parse::<f64>().is_ok() && !w.ends_with('.');
                if ends_name && starts_name {
                    out.push(' ');
                } else if is_number(prev)
                    && word.starts_with('-')
                    && word[1..].starts_with(|c: char| c.is_ascii_digit())
                {
                    // joined
                } else {
                    return None;
                }
            }
            out.push_str(word);
            prev = Some(word);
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

fn classify(_word: &str) -> Option<Token> {
    None
}

fn declarations(body: &str) -> Result<String, String> {
    let mut out = Vec::new();
    for declaration in body.split(';') {
        let declaration = declaration.trim();
        if declaration.is_empty() {
            continue;
        }
        let unsupported = || format!("the declaration `{declaration}` in `<style webc:scoped>`");
        let (property, value) = declaration.split_once(':').ok_or_else(unsupported)?;
        let property = property.trim();
        if property.is_empty() || property.starts_with("--") || !property.chars().all(is_ident_char)
        {
            return Err(unsupported());
        }
        let (value, important) = match value.trim().strip_suffix("!important") {
            Some(v) => (v.trim_end(), "!important"),
            None => (value.trim(), ""),
        };
        let allowed = |c: char| {
            is_ident_char(c) || matches!(c, '.' | '%' | '#' | ',' | ' ') || c.is_whitespace()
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
            "a{b:c -1px d}",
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
            ("a{b:nan -1px;c:infinity -2px}", "a{b:nan -1px;c:infinity -2px}"),
            ("a{b:0 -1px}", "a{b:0-1px}"),
            ("a{b:1E3 -1px}", "a{b:1E3-1px}"),
        ] {
            assert_eq!(prefix_css(css, "w").unwrap(), format!(".w {out}"), "{css}");
        }
    }
}
