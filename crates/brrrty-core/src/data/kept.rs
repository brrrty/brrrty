//! What proven functions gave, kept in the user's cache folder from one build to the next. After an edit
//! most calls of a site's filters are the ones the build before made.
//!
//! Unlike the rest of what is kept there, this is part of what a build writes. So a call's key holds
//! what its result follows from as far as the function shows it (see [`JsRuntime::print_of`]), and the
//! file says which record of the order check it belongs to: that holds only while the site's code, what
//! the code loaded and the settings are the same (see [`order_check::kept_calls`]). A file of another
//! record, or one that isn't whole, is not used.
//!
//! [`JsRuntime::print_of`]: brrrty_js::runtime::JsRuntime::print_of

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use brrrty_js::functions::Settle;
use brrrty_js::order_check;
use brrrty_js::runtime::Decoded;
use brrrty_js::{FnHandle, Value};
use sha2::{Digest, Sha256};

use super::js::PlainArg;

/// With fewer calls than this to save, reading and writing the file isn't worth it.
const LEAST: usize = 200;

/// The largest file, in bytes.
const MOST: usize = 64 << 20;

/// What a file starts with. Another way to write one, or to make a [`Key`], needs another.
const MAGIC: &[u8; 8] = b"brkept02";

/// What the file says of itself: [`MAGIC`], a checksum of the rest, and the record it belongs to.
const HEAD: usize = SUMMED + 8;

/// Where what the checksum is of starts.
const SUMMED: usize = 16;

/// What an entry has before its text: the key, the kind of answer and the text's length.
const ENTRY: usize = 16 + 1 + 4;

/// A hash of what a function's results follow from besides its arguments.
pub(super) type Print = [u8; 32];

/// A hash of a call: the function's [`Print`], the arguments, and how the result is used.
pub(super) type Key = [u8; 16];

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const NUMBER: u8 = 3;
const TEXT: u8 = 4;
const SAFE_TEXT: u8 = 5;
/// The text is the call's first argument: what an escaping filter mostly gives.
const SAME: u8 = 6;
const SAFE_SAME: u8 = 7;

pub(super) fn print(text: &str) -> Print {
    // (Another Brrrty may have a result cross another way.)
    Sha256::new()
        .chain_update(env!("CARGO_PKG_VERSION"))
        .chain_update([0])
        .chain_update(text)
        .finalize()
        .into()
}

/// The key of a call, or `None` for one with a list or an object among its arguments.
pub(super) fn key(
    print: &Print,
    settle: Settle,
    safe_string: &str,
    args: &[PlainArg],
    safe: &[usize],
) -> Option<Key> {
    let mut h = Sha256::new();
    h.update(print);
    // Each part says how long it is, so that no two calls are the same bytes.
    let mut part = |kind: u8, bytes: &[u8]| {
        h.update([kind]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    part(b'u', format!("{settle:?} {safe_string}").as_bytes());
    for arg in args {
        match arg {
            PlainArg::Undefined => part(b'-', &[]),
            PlainArg::Null => part(b'0', &[]),
            PlainArg::Bool(b) => part(b'b', &[u8::from(*b)]),
            PlainArg::Number(bits) => part(b'n', &bits.to_le_bytes()),
            PlainArg::String(s) => part(b's', s.as_bytes()),
            PlainArg::Date(bits) => part(b'd', &bits.to_le_bytes()),
            PlainArg::Array(_) | PlainArg::Object(_) | PlainArg::Large(_) => return None,
        }
    }
    for at in safe {
        part(b'S', &(*at as u64).to_le_bytes());
    }
    let whole: [u8; 32] = h.finalize().into();
    whole.first_chunk().copied()
}

/// The kind and the text of an answer, or `None` for one that isn't kept.
fn encode(d: &Decoded, args: &[Value]) -> Option<(u8, Vec<u8>)> {
    let is_text = matches!(d.value, Value::String(_));
    if !d.is_exact() || d.buffer || d.kept || d.safe && !is_text {
        return None;
    }
    Some(match &d.value {
        Value::String(s) => {
            let same = matches!(args.first(), Some(Value::String(a)) if a == s);
            match (same, d.safe) {
                (true, false) => (SAME, Vec::new()),
                (true, true) => (SAFE_SAME, Vec::new()),
                (false, false) => (TEXT, s.as_bytes().to_vec()),
                (false, true) => (SAFE_TEXT, s.as_bytes().to_vec()),
            }
        }
        Value::Null => (NULL, Vec::new()),
        Value::Bool(b) => (if *b { TRUE } else { FALSE }, Vec::new()),
        Value::Number(n) => (NUMBER, n.to_bits().to_le_bytes().to_vec()),
        Value::Undefined
        | Value::Array(_)
        | Value::Object(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => return None,
    })
}

fn decode(kind: u8, text: &[u8], args: &[Value]) -> Option<Decoded> {
    let value = match kind {
        NULL => Value::Null,
        FALSE => Value::Bool(false),
        TRUE => Value::Bool(true),
        NUMBER => Value::Number(f64::from_bits(u64::from_le_bytes(text.try_into().ok()?))),
        TEXT | SAFE_TEXT => Value::String(std::str::from_utf8(text).ok()?.into()),
        SAME | SAFE_SAME => {
            let first = args.first()?;
            if !matches!(first, Value::String(_)) {
                return None;
            }
            first.clone()
        }
        _ => return None,
    };
    Some(Decoded {
        value,
        functions: Vec::new(),
        refused: Vec::new(),
        safe: matches!(kind, SAFE_TEXT | SAFE_SAME),
        buffer: false,
        kept: false,
    })
}

fn checksum(rest: &[u8]) -> [u8; 8] {
    let mut h = DefaultHasher::new();
    h.write(rest);
    h.finish().to_le_bytes()
}

/// Write the head of a file that has all its entries.
fn write_head(out: &mut [u8], record: u64) {
    out[SUMMED..HEAD].copy_from_slice(&record.to_le_bytes());
    let sum = checksum(&out[SUMMED..]);
    out[..8].copy_from_slice(MAGIC);
    out[8..SUMMED].copy_from_slice(&sum);
}

fn write_entry(out: &mut Vec<u8>, key: &Key, kind: u8, text: &[u8]) {
    out.extend_from_slice(key);
    out.push(kind);
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text);
}

/// Where each entry of a file's `bytes` is: its kind, and its text. `None` unless the file is whole,
/// and `record`'s.
fn entries(bytes: &[u8], record: u64) -> Option<HashMap<Key, (u8, Range<usize>)>> {
    let head = bytes.get(..HEAD)?;
    if head[..8] != *MAGIC
        || head[8..SUMMED] != checksum(&bytes[SUMMED..])
        || head[SUMMED..] != record.to_le_bytes()
    {
        return None;
    }
    let mut found = HashMap::new();
    let mut at = HEAD;
    while at < bytes.len() {
        let entry = bytes.get(at..at + ENTRY)?;
        let len = u32::from_le_bytes(entry[17..].try_into().ok()?) as usize;
        let text = at + ENTRY..at + ENTRY + len;
        bytes.get(text.clone())?;
        at = text.end;
        found.insert(*entry.first_chunk()?, (entry[16], text));
    }
    Some(found)
}

#[derive(Default)]
struct Since {
    /// The answers of the builds before that this one used.
    used: HashSet<Key>,
    /// The answers it got from Node.
    new: HashMap<FnHandle, Vec<(Key, u8, Vec<u8>)>>,
    /// How many bytes those take.
    size: usize,
}

pub(super) struct KeptCalls {
    at: order_check::KeptCalls,
    bytes: Vec<u8>,
    before: HashMap<Key, (u8, Range<usize>)>,
    since: Mutex<Since>,
}

impl KeptCalls {
    pub fn read(at: order_check::KeptCalls) -> KeptCalls {
        let bytes = (at.reads.then(|| std::fs::read(&at.file).ok()).flatten()).unwrap_or_default();
        let before = entries(&bytes, at.record).unwrap_or_default();
        KeptCalls {
            at,
            bytes,
            before,
            since: Mutex::default(),
        }
    }

    /// What the call `key` with `args` gave in a build before.
    pub fn answer(&self, key: &Key, args: &[Value]) -> Option<Decoded> {
        let (kind, text) = self.before.get(key)?;
        let d = decode(*kind, &self.bytes[text.clone()], args)?;
        self.since().used.insert(*key);
        Some(d)
    }

    /// The call `key` of `f` with `args` gave `d`.
    pub fn learn(&self, f: FnHandle, key: Key, args: &[Value], d: &Decoded) {
        let Some((kind, text)) = encode(d, args) else {
            return;
        };
        let mut since = self.since();
        if since.size + ENTRY + text.len() > MOST {
            return;
        }
        since.size += ENTRY + text.len();
        since.new.entry(f).or_default().push((key, kind, text));
    }

    /// What writes the file for the next build, or `None` when it needn't be. `same` says whether a
    /// function still goes by what it did when it was first called.
    pub fn to_write(
        &self,
        mut same: impl FnMut(FnHandle) -> bool,
    ) -> Option<impl FnOnce() + Send + 'static> {
        let since = std::mem::take(&mut *self.since());
        let mut new = since.new;
        new.retain(|f, _| same(*f));
        let learned: usize = new.values().map(Vec::len).sum();
        let live = since.used.len() + learned;
        crate::trace::note(|| {
            let used = since.used.len();
            format!("{used} calls were answered from the builds before, and {learned} are new")
        });
        if learned == 0 || live < LEAST {
            return None;
        }
        let mut out = vec![0; HEAD];
        for (key, kind, text) in new.values().flatten() {
            write_entry(&mut out, key, *kind, text);
        }
        // Those this build had no use for go once they are most of the file. Until then another
        // build may have: of a part of the site, or with the edit taken back.
        let all = self.before.len() <= 2 * live;
        for (key, (kind, text)) in &self.before {
            if (all || since.used.contains(key)) && out.len() + ENTRY + text.len() <= MOST {
                write_entry(&mut out, key, *kind, &self.bytes[text.clone()]);
            }
        }
        let (file, record, write) = (self.at.file.clone(), self.at.record, self.at.write);
        Some(move || {
            write_head(&mut out, record);
            write(&file, &out);
        })
    }

    fn since(&self) -> std::sync::MutexGuard<'_, Since> {
        self.since.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> order_check::KeptCalls {
        order_check::KeptCalls {
            file: "nowhere".into(),
            record: 7,
            reads: true,
            write: |_, _| false,
        }
    }

    fn kept(bytes: Vec<u8>) -> KeptCalls {
        KeptCalls {
            at: at(),
            before: entries(&bytes, 7).expect("a whole file"),
            bytes,
            since: Mutex::default(),
        }
    }

    fn gave(value: Value, safe: bool) -> Decoded {
        Decoded {
            value,
            functions: Vec::new(),
            refused: Vec::new(),
            safe,
            buffer: false,
            kept: false,
        }
    }

    #[test]
    fn an_answer_comes_back_with_its_kind() {
        let text = |s: &str| Value::String(s.into());
        let args = [text("a&b")];
        let all = [
            gave(Value::Null, false),
            gave(Value::Bool(false), false),
            gave(Value::Bool(true), false),
            gave(Value::Number(-0.0), false),
            gave(text("a&amp;b"), false),
            gave(text("a&amp;b"), true),
            gave(text("a&b"), false),
            gave(text("a&b"), true),
            gave(text(""), false),
        ];
        let mut bytes = vec![0; HEAD];
        for (i, d) in all.iter().enumerate() {
            let (kind, text) = encode(d, &args).unwrap();
            write_entry(&mut bytes, &[i as u8; 16], kind, &text);
        }
        write_head(&mut bytes, 7);
        assert!(entries(&bytes, 8).is_none());
        let kept = kept(bytes);
        for (i, d) in all.iter().enumerate() {
            let back = kept.answer(&[i as u8; 16], &args).unwrap();
            assert_eq!(format!("{back:?}"), format!("{d:?}"));
        }
        assert!(kept.answer(&[99; 16], &args).is_none());
    }

    #[test]
    fn what_cannot_be_written_as_a_text_is_not_kept() {
        for value in [
            Value::Undefined,
            Value::Array(Vec::new().into()),
            Value::Date(brrrty_js::JsDate::INVALID),
        ] {
            assert!(encode(&gave(value, false), &[]).is_none());
        }
        let mut buffer = gave(Value::String("a".into()), false);
        buffer.buffer = true;
        assert!(encode(&buffer, &[]).is_none());
    }

    #[test]
    fn two_calls_have_one_key_only_when_they_are_the_same() {
        let s = |t: &str| PlainArg::String(t.into());
        let key = |args: &[PlainArg], safe: &[usize], how| {
            key(&print("f"), Settle::AsIs, how, args, safe).unwrap()
        };
        let keys = [
            key(&[], &[], "keep"),
            key(&[s("ab")], &[], "keep"),
            key(&[s("ab")], &[0], "keep"),
            key(&[s("ab")], &[], "text"),
            key(&[s("a"), s("b")], &[], "keep"),
            key(&[s("ab"), s("")], &[], "keep"),
            key(&[PlainArg::Null], &[], "keep"),
            key(&[PlainArg::Undefined], &[], "keep"),
            key(&[PlainArg::Number(0)], &[], "keep"),
            key(&[PlainArg::Date(0)], &[], "keep"),
            super::key(&print("g"), Settle::AsIs, "keep", &[s("ab")], &[]).unwrap(),
            super::key(&print("f"), Settle::Await, "keep", &[s("ab")], &[]).unwrap(),
        ];
        assert_eq!(HashSet::from(keys).len(), keys.len());
        assert_eq!(key(&[s("ab")], &[0], "keep"), keys[2]);
        let list = [PlainArg::Array(Vec::new())];
        assert!(super::key(&print("f"), Settle::AsIs, "keep", &list, &[]).is_none());
    }
}
