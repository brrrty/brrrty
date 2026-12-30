//! The long texts of the order check's log, each kept once.
//!
//! A page's transforms are handed its whole text one after another, and most give it back as it was:
//! it is in each call's request and in each reply.

use std::borrow::Cow;
use std::sync::Arc;

/// A text shorter than this isn't looked for in another.
const LONG: usize = 4096;

/// What a request has before the text a transform is handed, and a reply before the one it gives.
const REQUEST: &str = "\"args\":[\"";
const REPLY: &str = "{\"ok\":\"";

/// A request or a reply.
#[derive(Clone)]
pub(crate) enum Held {
    Whole(Arc<str>),
    Shared(Box<Shared>),
}

/// A text with a part that is in another one too.
#[derive(Clone)]
pub(crate) struct Shared {
    before: Box<str>,
    of: Arc<str>,
    from: usize,
    to: usize,
    after: Box<str>,
}

impl Shared {
    fn parts(&self) -> [&str; 3] {
        [&self.before, &self.of[self.from..self.to], &self.after]
    }
}

impl Held {
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Held::Whole(t) => Cow::Borrowed(t),
            Held::Shared(s) => Cow::Owned(s.parts().concat()),
        }
    }

    /// The whole text, to keep: a copy only where it isn't held so.
    pub fn whole(&self) -> Arc<str> {
        match self {
            Held::Whole(t) => t.clone(),
            Held::Shared(_) => self.text().into(),
        }
    }

    /// Whether it is `other`, without putting it together.
    pub fn is(&self, other: &str) -> bool {
        match self {
            Held::Whole(t) => **t == *other,
            Held::Shared(s) => {
                let mut rest = other.as_bytes();
                s.parts().iter().all(|part| {
                    let found = rest.strip_prefix(part.as_bytes());
                    rest = found.unwrap_or(rest);
                    found.is_some()
                }) && rest.is_empty()
            }
        }
    }
}

impl From<Arc<str>> for Held {
    fn from(t: Arc<str>) -> Held {
        Held::Whole(t)
    }
}

/// The last long text that a render's calls were handed or gave: the text it is in, and where it
/// begins there.
pub(crate) struct Last(Arc<str>, usize);

/// `request` for the log. It shares the text it hands on with `last`, or is the next `last` itself.
pub(crate) fn request(request: Cow<'_, str>, last: &mut Option<Last>) -> Held {
    let at = if request.len() < LONG {
        None
    } else {
        request.find(REQUEST).map(|at| at + REQUEST.len())
    };
    hold(request, at, last)
}

/// As [`request`], of a `reply`.
pub(crate) fn reply(reply: Arc<str>, last: &mut Option<Last>) -> Held {
    let at = reply.starts_with(REPLY).then_some(REPLY.len());
    match shared(&reply, at, last) {
        Some(s) => s,
        None => whole(reply, at, last),
    }
}

fn hold(text: Cow<'_, str>, at: Option<usize>, last: &mut Option<Last>) -> Held {
    match shared(&text, at, last) {
        Some(s) => s,
        None => whole(text.into(), at, last),
    }
}

fn whole(text: Arc<str>, at: Option<usize>, last: &mut Option<Last>) -> Held {
    if let Some(at) = at.filter(|at| text.len() - at >= LONG) {
        *last = Some(Last(text.clone(), at));
    }
    Held::Whole(text)
}

/// `text`, where nearly all of it from `at` on is in `last`.
fn shared(text: &str, at: Option<usize>, last: &Option<Last>) -> Option<Held> {
    let (at, Last(of, from)) = (at?, last.as_ref()?);
    let mut same = common(&text.as_bytes()[at..], &of.as_bytes()[*from..]);
    // The bytes before it are the same in both: where one is inside a character, so is the other.
    while !text.is_char_boundary(at + same) {
        same -= 1;
    }
    let apart = text.len() - same;
    (same >= LONG && apart <= text.len() / 8 + 1024).then(|| {
        Held::Shared(Box::new(Shared {
            before: text[..at].into(),
            of: of.clone(),
            from: *from,
            to: from + same,
            after: text[at + same..].into(),
        }))
    })
}

/// How many bytes `a` and `b` begin with that are the same.
fn common(a: &[u8], b: &[u8]) -> usize {
    const STEP: usize = 1024;
    let steps = a.as_chunks::<STEP>().0.iter().zip(b.as_chunks::<STEP>().0);
    let same = steps.take_while(|(a, b)| a == b).count() * STEP;
    let rest = a[same..].iter().zip(&b[same..]);
    same + rest.take_while(|(a, b)| a == b).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(text: &str, handle: u32) -> String {
        format!(r#"{{"op":"call","handle":{handle},"this":{{}},"args":["{text}","_site/a"]}}"#)
    }

    /// Holds a request and a reply for each of `texts`, and gives how many were shared.
    fn shares(texts: &[String]) -> usize {
        let mut last = None;
        let mut n = 0;
        for (i, t) in texts.iter().enumerate() {
            let (a, b) = (
                asked(t, i as u32),
                format!(r#"{{"ok":"{t}","itemReads":[{i}]}}"#),
            );
            let held = [
                request(Cow::Borrowed(&a), &mut last),
                reply(b.as_str().into(), &mut last),
            ];
            for (held, text) in held.iter().zip([a, b]) {
                assert_eq!(held.text(), text);
                assert_eq!(*held.whole(), *text);
                assert!(held.is(&text));
                assert!(!held.is(&text[..text.len() - 1]));
                assert!(!held.is(&format!("{text} ")));
                assert!(!held.is(&text.replace("end", "enk")));
                n += usize::from(matches!(held, Held::Shared(_)));
            }
        }
        n
    }

    #[test]
    fn a_text_given_back_is_kept_once() {
        let t = "<p>é\\n</p>".repeat(1000) + "end";
        assert_eq!(shares(&[t.clone(), t.clone(), t]), 5);
    }

    #[test]
    fn a_text_that_changes_is_kept_as_it_is() {
        let t = "<p>é</p>".repeat(1000) + "end";
        // The next one is shared with the new text.
        assert_eq!(shares(&[t.clone(), format!("<!-- a -->{t}")]), 2);
        assert_eq!(shares(&["end".to_string(), "end".to_string()]), 0);
    }

    #[test]
    fn a_text_cut_inside_a_character_is_shared_up_to_it() {
        // `é` and `è` begin with the same byte.
        let t = "a".repeat(5000);
        assert_eq!(shares(&[format!("{t}é end"), format!("{t}è end")]), 4 - 1);
    }
}
