//! The worker's wire forms (see `worker/encode.mjs`), decoded into Brrrty
//! values. Anything not exactly one of the forms is an error: the worker
//! and this file are one protocol, so a mismatch is a bug, never data.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::copies::{self, Original};
use brrrty_js::runtime::{Decoded, FnHandle, PathPart};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value as Json;

/// Decode one encoded value.
pub fn decode(json: &Json) -> Result<Decoded, String> {
    decode_with(json, &[], &Pieces::default())
}

/// The values the worker sent apart, by the number it gave each (`{"$P": n}`).
pub(crate) type Pieces = std::collections::HashMap<u32, Piece>;

/// See [`Pieces`].
pub(crate) struct Piece {
    pub text: String,
    json: Json,
    /// What it reads as, once that was asked for; `None` where a copy isn't as good as reading it
    /// again.
    read: std::cell::OnceCell<Option<Read>>,
}

/// A value to make copies of, and the addresses of what in it is Brrrty's own (`$R`): that is one
/// object whoever holds it.
struct Read {
    value: Value,
    shared: HashSet<usize>,
    /// What each copy is noted as a copy of, where nothing in it is Brrrty's own.
    of: Option<Original>,
}

impl Piece {
    pub fn new(text: String, json: Json) -> Piece {
        Piece {
            text,
            json,
            read: std::cell::OnceCell::new(),
        }
    }

    /// A value of its own for one that holds this. Its lists and objects are added to `seen` as
    /// reading it does. `None` where it has to be read.
    fn copy(&self, known: (&[Value], &Pieces), seen: &mut Vec<Seen>) -> Option<Value> {
        let read = self.read.get_or_init(|| {
            #[cfg(test)]
            PIECES_READ.with(|n| n.set(n.get() + 1));
            let d = decode_with(&self.json, known.0, known.1).ok()?;
            let mut shared = HashSet::new();
            shared_in(&self.json, known.0, &mut shared);
            let own = !["{\"$R\":", "{\"$P\":"]
                .iter()
                .any(|mark| self.text.contains(mark));
            let read = Read {
                value: d.value.clone(),
                shared,
                of: own.then(Original::new),
            };
            let plain = d.is_exact() && !d.safe && !d.buffer;
            (plain && own_copy(&read.value, &read.shared, &mut |_| {}).is_some()).then_some(read)
        });
        let read = read.as_ref()?;
        let copy = own_copy(&read.value, &read.shared, &mut |v| {
            seen.push(Seen {
                value: v.clone(),
                refused: Vec::new(),
                functions: Vec::new(),
            });
        })?;
        if let Some(of) = read.of {
            copies::note(&copy, of);
        }
        Some(copy)
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a piece was read from its JSON.
    static PIECES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where a list or object is, which no other has while this one is held.
fn address(v: &Value) -> Option<usize> {
    if let Value::Object(o) = v {
        Some(Arc::as_ptr(o) as usize)
    } else if let Value::Array(a) = v {
        Some(Arc::as_ptr(a) as usize)
    } else {
        None
    }
}

/// Add the address of each value of `refs` that `json` names to `out`.
fn shared_in(json: &Json, refs: &[Value], out: &mut HashSet<usize>) {
    match json {
        Json::Array(items) => items.iter().for_each(|x| shared_in(x, refs, out)),
        Json::Object(o) => {
            if let Some(id) = o.get("$R").and_then(Json::as_u64) {
                out.extend(refs.get(id as usize).and_then(address));
            }
            o.values().for_each(|x| shared_in(x, refs, out));
        }
        _ => {}
    }
}

/// `v` with lists and objects of its own, but for those at an address in `shared`. Each goes to
/// `finished` after what is in it, in the order [`value`] finishes them. `None` where it holds
/// anything but plain values.
pub(crate) fn own_copy(
    v: &Value,
    shared: &HashSet<usize>,
    finished: &mut impl FnMut(&Value),
) -> Option<Value> {
    if !shared.is_empty() && address(v).is_some_and(|at| shared.contains(&at)) {
        return Some(v.clone());
    }
    let own = match v {
        Value::Array(a) => {
            let mut own = Vec::with_capacity(a.len());
            for x in a.iter() {
                own.push(own_copy(x, shared, finished)?);
            }
            Value::Array(Arc::new(own))
        }
        Value::Object(o) => {
            // A clone keeps the keys' hashes.
            let mut own = (**o).clone();
            for x in own.values_mut() {
                *x = own_copy(x, shared, finished)?;
            }
            Value::Object(Arc::new(own))
        }
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_) => return Some(v.clone()),
        Value::Function(_)
        | Value::Printable(_)
        | Value::Map(_)
        | Value::Url(_)
        | Value::Refused(_) => return None,
    };
    finished(&own);
    Some(own)
}

/// `body` with the text of each piece it names in its place, which is what two runs of a call have
/// in common.
pub(crate) fn whole(body: &str, pieces: &Pieces) -> Result<String, String> {
    const MARK: &str = "{\"$P\":";
    let mut out = String::with_capacity(body.len() * 2);
    let mut rest = body;
    // A quote in a string is escaped: the mark is never text of the site's.
    while let Some(at) = rest.find(MARK) {
        out.push_str(&rest[..at]);
        let after = &rest[at + MARK.len()..];
        let (piece, left) = after
            .split_once('}')
            .and_then(|(id, left)| Some((pieces.get(&id.parse().ok()?)?, left)))
            .ok_or("a reply that names a value never sent")?;
        out.push_str(&piece.text);
        rest = left;
    }
    out.push_str(rest);
    Ok(out)
}

/// Reads plain JSON (`{"$j": ...}`, see `worker/encode.mjs`) as the value
/// it is, with no tree of JSON in between.
#[derive(Clone, Copy)]
struct Plain<'p> {
    /// For `{"$J": ...}`: its lists and objects so far, as they end, which `{"$i": n}` is one of.
    parts: Option<&'p RefCell<Vec<Value>>>,
}

impl Plain<'_> {
    fn part(self, v: Value) -> Value {
        if let Some(parts) = self.parts {
            parts.borrow_mut().push(v.clone());
        }
        v
    }
}

/// Reads what is after `{"$j":` (or, where `shares`, `{"$J":`) in a data file's plain value.
fn plain<'de, D: Deserializer<'de>>(d: D, shares: bool) -> Result<Value, D::Error> {
    let parts = RefCell::new(Vec::new());
    Plain {
        parts: shares.then_some(&parts),
    }
    .deserialize(d)
}

impl<'de> DeserializeSeed<'de> for Plain<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Plain<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("plain data")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, b: bool) -> Result<Value, E> {
        Ok(Value::Bool(b))
    }

    fn visit_i64<E>(self, n: i64) -> Result<Value, E> {
        Ok(Value::Number(n as f64))
    }

    fn visit_u64<E>(self, n: u64) -> Result<Value, E> {
        Ok(Value::Number(n as f64))
    }

    fn visit_f64<E>(self, n: f64) -> Result<Value, E> {
        Ok(Value::Number(n))
    }

    fn visit_str<E>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = a.next_element_seed(self)? {
            out.push(v);
        }
        Ok(self.part(Value::Array(Arc::new(out))))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = indexmap::IndexMap::new();
        while let Some(k) = a.next_key::<String>()? {
            // No key of the value's own starts with `$`.
            if let Some(parts) = self.parts
                && k.starts_with('$')
            {
                let n: usize = a.next_value()?;
                let v = match k.as_str() {
                    "$u" => Some(Value::Undefined),
                    "$i" => parts.borrow().get(n).cloned(),
                    _ => None,
                };
                let none = || serde::de::Error::custom(format!("no part {k} {n}"));
                return match a.next_key::<String>()? {
                    None => v.ok_or_else(none),
                    Some(_) => Err(none()),
                };
            }
            out.insert(k, a.next_value_seed(self)?);
        }
        Ok(self.part(Value::Object(Arc::new(out))))
    }
}

/// A reply whose `ok` is plain data, read straight from its text: what
/// comes before the `ok`, and its value. `None` for any other reply.
pub(crate) fn plain_reply(body: &[u8]) -> Option<(Vec<u8>, Result<Decoded, String>)> {
    // `ok` is the reply's last part. A quote in a string is escaped, and no
    // key in plain data starts with `$`, so only the reply itself has this.
    const MARK: &[u8] = br#""ok":{"$j":"#;
    const SHARES: &[u8] = br#""ok":{"$J":"#;
    // The fields before it are few and short.
    let at = (body.windows(MARK.len()).take(256)).position(|w| w == MARK || w == SHARES)?;
    let shares = body[at..].starts_with(SHARES);
    let text = body[at + MARK.len()..].strip_suffix(b"}}")?;
    let mut head = body[..at]
        .strip_suffix(b",")
        .unwrap_or(&body[..at])
        .to_vec();
    head.push(b'}');
    let mut de = serde_json::Deserializer::from_slice(text);
    de.disable_recursion_limit();
    let ok = plain(&mut de, shares)
        .and_then(|v| de.end().map(|()| v))
        .map(|value| Decoded { value, ..empty() })
        .map_err(|e| format!("not plain data: {e}"));
    Some((head, ok))
}

fn empty() -> Decoded {
    Decoded {
        value: Value::Undefined,
        functions: Vec::new(),
        refused: Vec::new(),
        safe: false,
        buffer: false,
        kept: false,
    }
}

/// Decode one encoded value; `{"$R": id}` is `refs[id]`, a list or object
/// Brrrty defined for the worker, which the worker gives back by id, and `{"$P": n}` is
/// `pieces[n]`.
pub(crate) fn decode_with(json: &Json, refs: &[Value], pieces: &Pieces) -> Result<Decoded, String> {
    let mut d = empty();
    // A Nunjucks filter's SafeString result: its text, marked safe.
    if let Json::Object(o) = json
        && o.len() == 1
        && let Some(Json::String(s)) = o.get("$s")
    {
        d.value = Value::String(s.as_str().into());
        d.safe = true;
        return Ok(d);
    }
    // A page render's Buffer: its text, marked.
    if let Json::Object(o) = json
        && o.len() == 1
        && let Some(inner) = o.get("$b")
    {
        let mut d = decode_with(inner, refs, pieces)?;
        d.buffer = true;
        return Ok(d);
    }
    // A `URL` a filter returned: its `href`, which a template may print and nothing else.
    if let Json::Object(o) = json
        && o.len() == 1
        && let Some(Json::String(s)) = o.get("$url")
    {
        d.value = Value::Url(s.as_str().into());
        return Ok(d);
    }
    // A data file's plain data, as JSON: nothing in it is a wire form but `$i` and `$u`.
    if let Json::Object(o) = json
        && o.len() == 1
        && let Some((shares, inner)) =
            (o.get("$j").map(|x| (false, x))).or_else(|| o.get("$J").map(|x| (true, x)))
    {
        d.value = plain(inner, shares).map_err(|e| format!("not plain data: {e}"))?;
        return Ok(d);
    }
    let mut path = Vec::new();
    let mut seen = Vec::new();
    d.value = value(json, &mut path, &mut d, false, (refs, pieces), &mut seen)?;
    Ok(d)
}

/// How a path names the value at a Map key (the same text as `entryText` in
/// `worker/encode.mjs`): `.get("o")` for a string or an integer, else the
/// entry's position.
fn entry_text(key: &Json, i: usize) -> String {
    match key {
        Json::String(s) => format!(".get({})", Json::String(s.clone())),
        Json::Number(n) => match n.as_i64() {
            Some(n) if n.abs() < 1_000_000_000_000_000 => format!(".get({n})"),
            _ => match n.as_f64() {
                Some(f) if f.fract() == 0.0 && f.abs() < 1e15 && f != 0.0 => format!(".get({f})"),
                _ => format!(".get(<key {i}>)"),
            },
        },
        _ => format!(".get(<key {i}>)"),
    }
}

/// A list, object, Map or class instance already decoded (the n-th to finish), with what was
/// refused or a function inside it, by path from it: a second path to it
/// (`{"$i": n}`) shares the value and reports the same things at its own path.
struct Seen {
    value: Value,
    refused: Vec<(Vec<PathPart>, String)>,
    functions: Vec<(Vec<PathPart>, FnHandle)>,
}

/// Record a finished list, object, Map or class instance; `start` is the path length and the
/// refused and function counts from before it.
fn finish(
    v: Value,
    (at, refused_at, functions_at): (usize, usize, usize),
    d: &Decoded,
    seen: &mut Vec<Seen>,
) -> Value {
    seen.push(Seen {
        value: v.clone(),
        refused: d.refused[refused_at..]
            .iter()
            .map(|(p, w)| (p[at..].to_vec(), w.clone()))
            .collect(),
        functions: d.functions[functions_at..]
            .iter()
            .map(|(p, h)| (p[at..].to_vec(), *h))
            .collect(),
    });
    v
}

fn value(
    json: &Json,
    path: &mut Vec<PathPart>,
    d: &mut Decoded,
    in_array: bool,
    known: (&[Value], &Pieces),
    seen: &mut Vec<Seen>,
) -> Result<Value, String> {
    let start = (path.len(), d.refused.len(), d.functions.len());
    Ok(match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::Number(
            n.as_f64()
                .ok_or_else(|| format!("number out of range: {n}"))?,
        ),
        Json::String(s) => Value::String(s.as_str().into()),
        Json::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                path.push(PathPart::Index(i));
                out.push(value(item, path, d, true, known, seen)?);
                path.pop();
            }
            finish(Value::Array(Arc::new(out)), start, d, seen)
        }
        // A function with its own conversion: `{"$f": h, "$c": 0}`. Callable like any other.
        Json::Object(o) if o.len() == 2 && o.contains_key("$f") && o.contains_key("$c") => {
            let h = o
                .get("$f")
                .and_then(Json::as_u64)
                .and_then(|h| u32::try_from(h).ok())
                .ok_or_else(|| format!("not a function handle: {json}"))?;
            d.functions.push((path.clone(), FnHandle(h, false)));
            Value::Function(FnHandle(h, false))
        }
        // A Buffer the worker kept (a template's own `data`): refused like any other part that
        // can't cross, and handed back to JavaScript as itself.
        Json::Object(o) if o.len() == 2 && o.contains_key("$x") && o.contains_key("$k") => {
            let (Some(Json::String(what)), Some(h)) = (
                o.get("$x"),
                o.get("$k")
                    .and_then(Json::as_u64)
                    .and_then(|h| u32::try_from(h).ok()),
            ) else {
                return Err(format!("not a wire form: {json}"));
            };
            d.refused.push((path.clone(), what.clone()));
            let kept = brrrty_js::Refused {
                what: what.as_str().into(),
                kept: Some(FnHandle(h, true)),
                fields: None,
                stands_for: None,
                read_twice: None,
            };
            finish(Value::Refused(kept), start, d, seen)
        }
        // A part of the data that Brrrty has as one that can't cross, handed back by any function:
        // that part again. Not among `refused`, as nothing was lost: what reads it is refused.
        Json::Object(o) if o.len() == 2 && o.contains_key("$x") && o.contains_key("$w") => {
            let (Some(Json::String(what)), Some(kind)) =
                (o.get("$x"), o.get("$w").and_then(Json::as_u64))
            else {
                return Err(format!("not a wire form: {json}"));
            };
            let mut part = brrrty_js::Refused::from(what.as_str());
            part.stands_for = match kind {
                0 => None,
                1 => Some(brrrty_js::StandsFor::Object),
                2 => Some(brrrty_js::StandsFor::Array),
                _ => return Err(format!("not a wire form: {json}")),
            };
            Value::Refused(part)
        }
        // An instance of a site's class that a filter returned: its own properties, and the
        // names it inherits. With `$list`, an array with other properties: its items too.
        Json::Object(o)
            if (o.len() == 3 || o.len() == 4 && o.contains_key("$list"))
                && o.contains_key("$x")
                && o.contains_key("$in") =>
        {
            let (Some(Json::String(what)), Some(Json::Array(entries)), Some(Json::Array(names))) =
                (o.get("$x"), o.get("$own"), o.get("$in"))
            else {
                return Err(format!("not a wire form: {json}"));
            };
            // The items first, as the worker encodes them first.
            let list = match o.get("$list") {
                None => None,
                Some(Json::Array(items)) => {
                    let mut out = Vec::with_capacity(items.len());
                    for (i, v) in items.iter().enumerate() {
                        path.push(PathPart::Index(i));
                        out.push(value(v, path, d, false, known, seen)?);
                        path.pop();
                    }
                    Some(Arc::new(out))
                }
                Some(_) => return Err(format!("not a wire form: {json}")),
            };
            let mut own = indexmap::IndexMap::with_capacity(entries.len());
            for entry in entries {
                let Some([Json::String(k), v]) = entry.as_array().map(Vec::as_slice) else {
                    return Err(format!("not an object entry: {entry}"));
                };
                path.push(PathPart::Key(k.clone()));
                let v = value(v, path, d, false, known, seen)?;
                path.pop();
                own.insert(k.clone(), v);
            }
            let inherited = names
                .iter()
                .map(|n| n.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("not a list of names: {json}"))?;
            let instance = brrrty_js::Refused {
                what: format!("value is {what}").into(),
                kept: None,
                fields: Some(Arc::new(brrrty_js::Fields {
                    own,
                    inherited,
                    list,
                })),
                stands_for: None,
                read_twice: None,
            };
            finish(Value::Refused(instance), start, d, seen)
        }
        // A getter's value that only two reads of it give (see `Refused::read_twice`).
        Json::Object(o) if o.len() == 2 && o.contains_key("$twice") => {
            let Some(Json::String(what)) = o.get("$what") else {
                return Err(format!("not a wire form: {json}"));
            };
            let mut part = brrrty_js::Refused::from(what.as_str());
            part.read_twice = Some(Arc::new(value(
                &o["$twice"],
                path,
                d,
                in_array,
                known,
                seen,
            )?));
            Value::Refused(part)
        }
        Json::Object(o) if o.len() == 2 && o.contains_key("$f") => {
            // A class instance: its handle in the `$f` form every handle reads, and its text.
            let (Some(Json::Number(h)), Some(Json::String(text))) = (o.get("$f"), o.get("$p"))
            else {
                return Err(format!("not a wire form: {json}"));
            };
            let h = h
                .as_u64()
                .and_then(|h| u32::try_from(h).ok())
                .ok_or_else(|| format!("not an object handle: {h}"))?;
            let p = brrrty_js::Printable {
                text: text.as_str().into(),
                handle: FnHandle(h, true),
            };
            finish(Value::Printable(p), start, d, seen)
        }
        Json::Object(o) => {
            let mut it = o.iter();
            let (Some((tag, body)), None) = (it.next(), it.next()) else {
                return Err(format!("not a wire form: {json}"));
            };
            match (tag.as_str(), body) {
                ("$o", Json::Array(entries)) => {
                    let mut out = indexmap::IndexMap::with_capacity(entries.len());
                    for entry in entries {
                        let Some([Json::String(k), v]) = entry.as_array().map(Vec::as_slice) else {
                            return Err(format!("not an object entry: {entry}"));
                        };
                        path.push(PathPart::Key(k.clone()));
                        let v = value(v, path, d, false, known, seen)?;
                        path.pop();
                        out.insert(k.clone(), v);
                    }
                    finish(Value::Object(Arc::new(out)), start, d, seen)
                }
                ("$m", Json::Array(entries)) => {
                    let mut out: Vec<(Value, Value)> = Vec::with_capacity(entries.len());
                    for (i, entry) in entries.iter().enumerate() {
                        let Some([k, v]) = entry.as_array().map(Vec::as_slice) else {
                            return Err(format!("not a Map entry: {entry}"));
                        };
                        path.push(PathPart::Entry(entry_text(k, i)));
                        let k = value(k, path, d, false, known, seen)?;
                        let v = value(v, path, d, false, known, seen)?;
                        path.pop();
                        out.push((k, v));
                    }
                    finish(Value::Map(Arc::new(out)), start, d, seen)
                }
                ("$R", Json::Number(id)) => id
                    .as_u64()
                    .and_then(|id| known.0.get(usize::try_from(id).ok()?))
                    .cloned()
                    .ok_or_else(|| format!("not a value Brrrty defined: {json}"))?,
                ("$P", Json::Number(id)) => {
                    let piece = id
                        .as_u64()
                        .and_then(|id| known.1.get(&u32::try_from(id).ok()?))
                        .ok_or_else(|| format!("not a value sent before: {json}"))?;
                    // Each value that holds it has one of its own.
                    match piece.copy(known, seen) {
                        Some(v) => v,
                        None => value(&piece.json, path, d, in_array, known, seen)?,
                    }
                }
                ("$url", Json::String(s)) => Value::Url(s.as_str().into()),
                ("$i", Json::Number(n)) => {
                    let s = n
                        .as_u64()
                        .and_then(|n| seen.get(usize::try_from(n).ok()?))
                        .ok_or_else(|| format!("not a value seen before: {json}"))?;
                    for (rel, what) in &s.refused {
                        d.refused
                            .push(([path.as_slice(), rel].concat(), what.clone()));
                    }
                    for (rel, h) in &s.functions {
                        d.functions.push(([path.as_slice(), rel].concat(), *h));
                    }
                    s.value.clone()
                }
                ("$u", _) => Value::Undefined,
                ("$hole", _) if in_array => Value::Undefined,
                ("$n", Json::String(s)) => Value::Number(match s.as_str() {
                    "-0" => -0.0,
                    "NaN" => f64::NAN,
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    other => return Err(format!("not a special number: {other}")),
                }),
                ("$d", Json::Number(ms)) => {
                    let ms = ms
                        .as_f64()
                        .filter(|m| m.fract() == 0.0)
                        .ok_or_else(|| format!("not a time: {ms}"))?;
                    match chrono::DateTime::from_timestamp_millis(ms as i64) {
                        Some(t) => Value::Date(t.fixed_offset().into()),
                        None => {
                            d.refused.push((
                                path.clone(),
                                "a Date too far from 1970 for Brrrty to print".to_string(),
                            ));
                            Value::Undefined
                        }
                    }
                }
                ("$D", Json::Number(_)) => Value::Date(brrrty_js::JsDate::INVALID),
                ("$f", Json::Number(h)) => {
                    let h = h
                        .as_u64()
                        .and_then(|h| u32::try_from(h).ok())
                        .ok_or_else(|| format!("not a function handle: {h}"))?;
                    d.functions.push((path.clone(), FnHandle(h, true)));
                    Value::Function(FnHandle(h, true))
                }
                // A promise a data function gave a Nunjucks template (see `Settle::Printed`).
                ("$promise", Json::Number(_)) if path.is_empty() => {
                    Value::Refused(brrrty_js::Refused::promise())
                }
                ("$x", Json::String(what)) => {
                    d.refused.push((path.clone(), what.clone()));
                    Value::Undefined
                }
                _ => return Err(format!("not a wire form: {json}")),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> Json {
        serde_json::from_str(text).unwrap()
    }

    fn at<'v>(v: &'v Value, path: &[&str]) -> &'v Value {
        path.iter().fold(v, |v, k| {
            if let Value::Array(a) = v {
                &a[k.parse::<usize>().unwrap()]
            } else if let Value::Object(o) = v {
                &o[*k]
            } else {
                panic!("{k} of {v:?}")
            }
        })
    }

    fn address(v: &Value) -> usize {
        super::address(v).unwrap()
    }

    /// A part of the data that can't cross comes back as it was sent, wherever a function put it.
    #[test]
    fn a_part_that_cannot_cross_comes_back_as_itself() {
        use brrrty_js::{Refused, StandsFor};
        for (w, stands_for) in [
            (0, None),
            (1, Some(StandsFor::Object)),
            (2, Some(StandsFor::Array)),
        ] {
            let text = format!(r#"{{"$o":[["in",[{{"$x":"data.a is a Set object","$w":{w}}}]]]}}"#);
            let d = decode(&json(&text)).unwrap();
            assert!(d.is_exact());
            let Value::Refused(part) = at(&d.value, &["in", "0"]) else {
                panic!("{:?}", d.value)
            };
            let mut sent = Refused::from("data.a is a Set object");
            sent.stands_for = stands_for;
            assert_eq!((&part.what, part.stands_for), (&sent.what, sent.stands_for));
            let mut out = String::new();
            crate::wire::refused(&mut out, part);
            assert!(out.contains(r#""x":"data.a is a Set object""#), "{out}");
        }
        assert!(decode(&json(r#"{"$x":"data.a","$w":3}"#)).is_err());
    }

    /// The graph of a site is in what each page's function gives: it is read once, and each page
    /// has its own.
    #[test]
    fn a_piece_that_many_replies_name_is_read_once() {
        let known = [decode(&json(r#"{"$o":[["title","one"]]}"#)).unwrap().value];
        // Its lists and objects count for `$i` as if they were written out: the inner list is 0,
        // the object 1, the outer list 2.
        let text = r#"[{"$o":[["near",["a",1.5]],["item",{"$R":0}],["at",{"$d":5}]]},{"$u":1}]"#;
        let pieces = Pieces::from([(3, Piece::new(text.to_string(), json(text)))]);
        let reply =
            json(r#"{"$o":[["first",{"$P":3}],["near",{"$i":0}],["own",[7]],["last",{"$i":3}]]}"#);
        let plain = json(&whole(&reply.to_string(), &pieces).unwrap());

        let read: Vec<Value> = (0..3)
            .map(|_| decode_with(&reply, &known, &pieces).unwrap().value)
            .collect();
        assert_eq!(PIECES_READ.with(std::cell::Cell::get), 1);
        let whole = decode_with(&plain, &known, &Pieces::default()).unwrap();
        for v in &read {
            assert_eq!(*v, whole.value);
            // What refers to a part of it is that part, and what comes after it still counts right.
            assert_eq!(
                address(at(v, &["near"])),
                address(at(v, &["first", "0", "near"]))
            );
            assert_eq!(address(at(v, &["last"])), address(at(v, &["own"])));
            // An item is the one object every page has.
            assert_eq!(address(at(v, &["first", "0", "item"])), address(&known[0]));
        }
        for path in [&["first"][..], &["first", "0"], &["first", "0", "near"]] {
            assert_ne!(address(at(&read[0], path)), address(at(&read[1], path)));
            assert_ne!(address(at(&read[1], path)), address(at(&read[2], path)));
        }
    }

    /// A Map is no value that is copied: it is read each time.
    #[test]
    fn a_piece_that_cannot_be_copied_is_read_again() {
        let text = r#"[[1],{"$m":[["k",[2]]]}]"#;
        let pieces = Pieces::from([(0, Piece::new(text.to_string(), json(text)))]);
        let reply = json(r#"[{"$P":0},[3],{"$i":4}]"#);
        for _ in 0..3 {
            let v = decode_with(&reply, &[], &pieces).unwrap().value;
            assert_eq!(address(at(&v, &["2"])), address(at(&v, &["1"])));
            assert!(matches!(at(&v, &["0", "1"]), Value::Map(_)));
        }
    }
}
