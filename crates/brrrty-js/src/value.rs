//! The `Value` type.

use std::sync::Arc;

use chrono::{DateTime, FixedOffset};
use indexmap::IndexMap;

use crate::number::{js_number_to_string, js_string_to_number};
use crate::tz::Tz;

/// A JavaScript-like value. Objects keep their insertion order.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Arc<str>),
    Array(Arc<Vec<Value>>),
    Object(Arc<IndexMap<String, Value>>),
    Date(JsDate),
    /// A JavaScript `Map` from data, as its entries in insertion order.
    /// Keys are compared as `SameValueZero` does.
    Map(Arc<Vec<(Value, Value)>>),
    /// A function from JavaScript data, still in the runtime that made it.
    /// Templates can call it; any other use of it is a trap (see
    /// [`crate::functions`]).
    Function(FnHandle),
    /// A `URL` a JavaScript function returned, as its `href`. Printing it writes the `href`, as
    /// `String(url)` does; any other use (a property, a filter, a comparison) is a trap, because
    /// the object's other parts don't cross.
    Url(Arc<str>),
    /// An instance of a class of the site's own, from JavaScript data, as its `toString()` text.
    /// Printing it (and joining it) writes the text, as 11ty does; every other use (a property, a
    /// loop, a filter, a comparison) is a trap, because the instance's own keys don't cross. It
    /// is not a `Url`: a URL has no keys of its own, an instance does.
    Printable(Printable),
    /// A part of a JavaScript data file that can't cross exactly (a class instance with no
    /// `toString()`, a Set, a far-off Date), as where it is and what it is: `data.nodes[0] is a
    /// Node object`. A page that never touches it builds; any use of it (printing, a property, a
    /// loop, a test, a filter, a comparison) is a trap, and the build refuses the page.
    Refused(Refused),
}

/// What [`Value::Refused`] holds: why it is refused, and the live object when the runtime kept
/// it. It reads as its text; JavaScript handed it back gets the object itself.
///
/// One with `fields` is an instance of a class of the site's own that a filter returned: a
/// template can read its fields and test it, and every other use is refused as above. One whose
/// fields have a `list` is an array with other properties that a collection callback returned: a
/// template can also loop over it and count it.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub what: Arc<str>,
    pub kept: Option<FnHandle>,
    pub fields: Option<Arc<Fields>>,
    /// What JavaScript can be handed for it when it isn't kept.
    pub stands_for: Option<StandsFor>,
    /// For a getter's value that only a second read gives back (the getter reverses its list
    /// each time): that value, which Nunjucks gets, as it reads a property twice.
    pub read_twice: Option<Arc<Value>>,
}

/// What kind of object a [`Value::Refused`] is in 11ty, when that is certain: JavaScript is then
/// handed one of that kind that refuses any look inside, so copying, testing or passing on the
/// value works as in 11ty. Anything else (a BigInt, a Symbol) refuses as soon as it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandsFor {
    Object,
    Array,
}

impl StandsFor {
    /// The kind of a part the worker described as `what` (see `describeObject` in encode.mjs).
    pub fn of(what: &str) -> Option<StandsFor> {
        if what.starts_with("an array ") {
            Some(StandsFor::Array)
        } else if what.ends_with(" object")
            || what.starts_with("an object ")
            || what.starts_with("a Date ")
        {
            Some(StandsFor::Object)
        } else {
            None
        }
    }
}

impl Refused {
    const PROMISE: &'static str =
        "function returned a Promise object that a template can only print";

    /// The promise a data function returned to a Nunjucks template, which doesn't wait for it.
    /// Printing it writes [`Refused::printed`]; every other use is refused.
    pub fn promise() -> Refused {
        Refused {
            what: Self::PROMISE.into(),
            kept: None,
            fields: None,
            stands_for: None,
            read_twice: None,
        }
    }

    /// `String(v)` of a value that may be printed, for the one kind that may.
    pub fn printed(&self) -> Option<&'static str> {
        (*self.what == *Self::PROMISE).then_some("[object Promise]")
    }
}

/// What a template can read of an instance of a site's class.
#[derive(Debug, Clone, PartialEq)]
pub struct Fields {
    /// Its own enumerable properties.
    pub own: IndexMap<String, Value>,
    /// Every name it inherits from its prototypes (a method, a getter, `constructor`), whose
    /// values didn't cross.
    pub inherited: Vec<String>,
    /// The items, when this is an array: `own` then has its properties that aren't indexes.
    pub list: Option<Arc<Vec<Value>>>,
}

impl Refused {
    /// The items of an array with other properties.
    pub fn list(&self) -> Option<&Arc<Vec<Value>>> {
        self.fields.as_ref()?.list.as_ref()
    }

    /// The values held by an array with other properties: its items, then its properties.
    pub fn held(&self) -> impl Iterator<Item = &Value> {
        let fields = self.fields.as_ref().filter(|f| f.list.is_some());
        fields
            .into_iter()
            .flat_map(|f| f.list.iter().flat_map(|l| l.iter()).chain(f.own.values()))
    }

    /// This array with other properties, with what `new` gives in place of the values it holds.
    /// `None` when it gives nothing for any of them.
    pub fn replace_held(&self, mut new: impl FnMut(&Value) -> Option<Value>) -> Option<Refused> {
        let fields = self.fields.as_ref()?;
        let list = fields.list.as_ref()?;
        let mut items: Option<Vec<Value>> = None;
        for (i, v) in list.iter().enumerate() {
            if let Some(v) = new(v) {
                items.get_or_insert_with(|| list.to_vec())[i] = v;
            }
        }
        let mut own: Option<IndexMap<String, Value>> = None;
        for (k, v) in &fields.own {
            if let Some(v) = new(v) {
                own.get_or_insert_with(|| fields.own.clone())
                    .insert(k.clone(), v);
            }
        }
        if items.is_none() && own.is_none() {
            return None;
        }
        Some(Refused {
            what: self.what.clone(),
            kept: self.kept,
            fields: Some(Arc::new(Fields {
                own: own.unwrap_or_else(|| fields.own.clone()),
                inherited: fields.inherited.clone(),
                list: Some(items.map_or_else(|| list.clone(), Arc::new)),
            })),
            stands_for: self.stands_for,
            read_twice: None,
        })
    }

    /// `key in object`, or `None` when only JavaScript can say.
    pub fn has(&self, key: &str) -> Option<bool> {
        let fields = self.fields.as_ref()?;
        Some(fields.own.contains_key(key) || fields.inherited.iter().any(|k| k == key))
    }

    /// `object[key]`, or `None` when only JavaScript can say what it is.
    pub fn read(&self, key: &str) -> Option<Value> {
        let fields = self.fields.as_ref()?;
        if let Some(list) = &fields.list {
            if key == "length" {
                return Some(Value::Number(list.len() as f64));
            }
            if let Some(i) = crate::array_index(key) {
                return Some(list.get(i as usize).cloned().unwrap_or(Value::Undefined));
            }
        }
        match fields.own.get(key) {
            Some(v) => Some(v.clone()),
            None if fields.inherited.iter().any(|k| k == key) => None,
            None => Some(Value::Undefined),
        }
    }
}

impl std::ops::Deref for Refused {
    type Target = str;

    fn deref(&self) -> &str {
        &self.what
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.what)
    }
}

impl<T: Into<Arc<str>>> From<T> for Refused {
    fn from(what: T) -> Self {
        Refused {
            what: what.into(),
            kept: None,
            fields: None,
            stands_for: None,
            read_twice: None,
        }
    }
}

/// A JavaScript `Date`: a moment, or an Invalid Date (`new Date(NaN)`), whose time is `NaN`. An
/// Invalid Date is still a Date object (it has `getTime`, is not `empty`, and so on); only code
/// that reads the time has to handle it, and it can't without going through [`JsDate::time`] or
/// [`JsDate::millis`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JsDate(Option<DateTime<FixedOffset>>);

impl JsDate {
    /// The Invalid Date.
    pub const INVALID: JsDate = JsDate(None);

    /// The moment, or `None` for an Invalid Date.
    pub fn time(&self) -> Option<&DateTime<FixedOffset>> {
        self.0.as_ref()
    }

    /// `getTime()`: milliseconds since the epoch, `NaN` for an Invalid Date.
    pub fn millis(&self) -> f64 {
        self.0.map_or(f64::NAN, |d| d.timestamp_millis() as f64)
    }
}

impl From<DateTime<FixedOffset>> for JsDate {
    fn from(d: DateTime<FixedOffset>) -> Self {
        JsDate(Some(d))
    }
}

/// An instance of a class of the site's own: its `toString()` text, and the handle of the live
/// object in the JavaScript runtime, so a JavaScript function handed it gets the object itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Printable {
    pub text: Arc<str>,
    pub handle: FnHandle,
}

/// A function value that stayed in the JavaScript runtime, to be called
/// later. The `bool` says whether it converts to a primitive the default way (to its source text):
/// false for one with its own `valueOf`, `toString` or `Symbol.toPrimitive`, which can still be
/// called but whose conversion can't be reproduced, so a conversion of it refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FnHandle(pub u32, pub bool);

impl Value {
    /// JavaScript's `===`, the one place object identity is decided.
    /// Objects, arrays and Maps are equal only to themselves (the same
    /// allocation); a function is its handle. Dates have no identity here,
    /// so two are equal when they are the same moment: an engine that
    /// treats dates as distinct objects checks for them first. The match
    /// is exhaustive, so a new variant must say what its identity is.
    pub fn strict_equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => Arc::ptr_eq(a, b),
            (Value::Object(a), Value::Object(b)) => Arc::ptr_eq(a, b),
            (Value::Map(a), Value::Map(b)) => Arc::ptr_eq(a, b),
            // An Invalid Date's time is NaN, which equals nothing.
            (Value::Date(a), Value::Date(b)) => a.time().is_some() && a == b,
            (Value::Function(a), Value::Function(b)) => a == b,
            // One JavaScript object: the same allocation. Two instances with equal text are two
            // objects.
            (Value::Url(a), Value::Url(b)) => Arc::ptr_eq(a, b),
            (Value::Printable(a), Value::Printable(b)) => a.handle == b.handle,
            (Value::Refused(a), Value::Refused(b)) => {
                crate::functions::used_refused(a, "compares");
                crate::functions::used_refused(b, "compares");
                false
            }
            (
                Value::Undefined
                | Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_)
                | Value::Object(_)
                | Value::Map(_)
                | Value::Date(_)
                | Value::Function(_)
                | Value::Url(_)
                | Value::Printable(_)
                | Value::Refused(_),
                _,
            ) => false,
        }
    }

    /// Converts JSON, keeping object key order (relies on `serde_json`'s `preserve_order`).
    pub fn from_json(v: &serde_json::Value) -> Value {
        match v {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(b) => Value::Bool(*b),
            serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
            serde_json::Value::String(s) => Value::String(s.as_str().into()),
            serde_json::Value::Array(a) => {
                Value::Array(Arc::new(a.iter().map(Value::from_json).collect()))
            }
            serde_json::Value::Object(o) => Value::Object(Arc::new(
                o.iter()
                    .map(|(k, v)| (k.clone(), Value::from_json(v)))
                    .collect(),
            )),
        }
    }

    /// Liquid truthiness: only `false`, `null` and `undefined` are falsy.
    pub fn liquid_truthy(&self) -> bool {
        if let Value::Refused(what) = self
            && what.fields.is_none()
        {
            crate::functions::used_refused(what, "tests");
        }
        !matches!(self, Value::Undefined | Value::Null | Value::Bool(false))
    }

    /// JavaScript truthiness: `false`, `0`, `-0`, `NaN`, `""`, `null` and `undefined` are falsy.
    pub fn js_truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::String(s) => !s.is_empty(),
            Value::Array(_)
            | Value::Object(_)
            | Value::Date(_)
            | Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_) => true,
            // An object is truthy.
            Value::Refused(what) if what.fields.is_some() => true,
            Value::Refused(what) => {
                crate::functions::used_refused(what, "tests");
                true
            }
        }
    }

    /// JavaScript's `String(v)`, printing a `Date` in UTC. Use
    /// [`Value::to_js_string_in`] to print it in another zone.
    pub fn to_js_string(&self) -> String {
        self.to_js_string_in(Tz::Utc)
    }

    /// JavaScript's `String(v)`, printing a `Date` as
    /// `Date.prototype.toString` does in `tz`, with the zone's long name:
    /// `Tue Mar 03 2026 19:00:00 GMT-0500 (Eastern Standard Time)`.
    pub fn to_js_string_in(&self, tz: Tz) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => js_number_to_string(*n),
            Value::String(s) => s.to_string(),
            // Array.prototype.toString: join(","), with null and undefined as empty strings.
            Value::Array(a) => a
                .iter()
                .map(|v| match v {
                    Value::Null | Value::Undefined => String::new(),
                    v => v.to_js_string_in(tz),
                })
                .collect::<Vec<_>>()
                .join(","),
            Value::Object(_) => "[object Object]".into(),
            Value::Map(_) => "[object Map]".into(),
            Value::Date(d) if d.time().is_none() => "Invalid Date".into(),
            Value::Date(d) => crate::tz::date_to_string(tz, d.millis()),
            // JavaScript prints the function's source text.
            Value::Function(_) => {
                crate::functions::used_as_value("prints");
                String::new()
            }
            // `String(url)` is its `href`: the one use of a URL that crosses exactly.
            Value::Url(href) => href.to_string(),
            Value::Printable(p) => p.text.to_string(),
            Value::Refused(what) => what.printed().map(str::to_string).unwrap_or_else(|| {
                crate::functions::used_refused(what, "prints");
                String::new()
            }),
        }
    }

    /// JavaScript's `Number(v)`. Arrays and objects go through their
    /// string form, as `ToPrimitive` does; a `Date` is its time in
    /// milliseconds.
    pub fn to_js_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Number(n) => *n,
            Value::String(s) => js_string_to_number(s),
            Value::Array(_) | Value::Object(_) | Value::Map(_) => {
                js_string_to_number(&self.to_js_string())
            }
            Value::Date(d) => d.millis(),
            Value::Function(_) => {
                crate::functions::used_as_value("reads a number from");
                f64::NAN
            }
            Value::Url(_) => {
                crate::functions::used_url("reads a number from");
                f64::NAN
            }
            Value::Printable(_) => {
                crate::functions::used_printable("reads a number from");
                f64::NAN
            }
            Value::Refused(what) => {
                crate::functions::used_refused(what, "reads a number from");
                f64::NAN
            }
        }
    }

    /// An object's entries in JavaScript's own-key order: keys that are
    /// array indexes (`"0"` to `"4294967294"`, written canonically) come
    /// first in numeric order, then the other keys in insertion order. This
    /// is the order `Object.keys` and `for...in` give.
    pub fn js_entries(o: &IndexMap<String, Value>) -> Vec<(&String, &Value)> {
        crate::traps::entries(o);
        Self::js_order(o)
    }

    /// [`Value::js_entries`], or `None` when listing `o` is a trap (see
    /// [`crate::traps::entries`]): a walk that meets one can stop, since the
    /// render will be refused.
    pub fn js_entries_or_trap(o: &IndexMap<String, Value>) -> Option<Vec<(&String, &Value)>> {
        if crate::traps::entries(o) {
            return None;
        }
        Some(Self::js_order(o))
    }

    /// [`Value::js_entries`] for Brrrty's own work on a page's data: nothing of the site's reads it.
    pub fn js_entries_unseen(o: &IndexMap<String, Value>) -> Vec<(&String, &Value)> {
        Self::js_order(o)
    }

    fn js_order(o: &IndexMap<String, Value>) -> Vec<(&String, &Value)> {
        let mut index: Vec<(u32, (&String, &Value))> = Vec::new();
        let mut rest = Vec::new();
        for (k, v) in o {
            match array_index(k) {
                Some(i) => index.push((i, (k, v))),
                None => rest.push((k, v)),
            }
        }
        index.sort_by_key(|(i, _)| *i);
        index.into_iter().map(|(_, e)| e).chain(rest).collect()
    }

    /// Property lookup. Only `.length` is special-cased (UTF-16 length for strings); Liquid's
    /// `.size`, `.first` and `.last` belong to `brrrty-liquid`.
    pub fn get(&self, key: &str) -> Value {
        match self {
            Value::String(s) if key == "length" => Value::Number(s.encode_utf16().count() as f64),
            Value::Array(a) if key == "length" => Value::Number(a.len() as f64),
            Value::Object(o) => o.get(key).cloned().unwrap_or(Value::Undefined),
            // A function has properties of its own (`length`, `name`).
            Value::Function(_) => {
                crate::functions::used_as_value("reads a property of");
                Value::Undefined
            }
            Value::Url(_) => {
                crate::functions::used_url("reads a property of");
                Value::Undefined
            }
            Value::Printable(_) => {
                crate::functions::used_printable("reads a property of");
                Value::Undefined
            }
            Value::Refused(what) => what.read(key).unwrap_or_else(|| {
                crate::functions::used_refused(what, "reads a property of");
                Value::Undefined
            }),
            _ => Value::Undefined,
        }
    }

    /// Bracket lookup as LiquidJS does it: negative array indexes count from the end, and
    /// numeric strings index arrays like property names do.
    pub fn index(&self, i: &Value) -> Value {
        if matches!(i, Value::Function(_)) {
            crate::functions::used_as_value("uses as a key");
            return Value::Undefined;
        }
        if matches!(i, Value::Url(_)) {
            crate::functions::used_url("uses as a key");
            return Value::Undefined;
        }
        if matches!(i, Value::Printable(_)) {
            crate::functions::used_printable("uses as a key");
            return Value::Undefined;
        }
        if let Value::Refused(what) = i {
            crate::functions::used_refused(what, "uses as a key");
            return Value::Undefined;
        }
        match self {
            Value::Function(_) => {
                crate::functions::used_as_value("reads a property of");
                Value::Undefined
            }
            Value::Url(_) => {
                crate::functions::used_url("reads a property of");
                Value::Undefined
            }
            Value::Printable(_) => {
                crate::functions::used_printable("reads a property of");
                Value::Undefined
            }
            Value::Refused(what) if what.fields.is_some() => match i {
                Value::String(k) => self.get(k),
                Value::Number(_) | Value::Bool(_) => self.get(&i.to_js_string()),
                Value::Undefined
                | Value::Null
                | Value::Array(_)
                | Value::Object(_)
                | Value::Date(_)
                | Value::Map(_)
                | Value::Function(_)
                | Value::Url(_)
                | Value::Printable(_)
                | Value::Refused(_) => {
                    crate::functions::used_refused(what, "reads a property of");
                    Value::Undefined
                }
            },
            Value::Refused(what) => {
                crate::functions::used_refused(what, "reads a property of");
                Value::Undefined
            }
            Value::Array(a) => match i {
                Value::Number(n) => {
                    let len = a.len() as f64;
                    let idx = if *n < 0.0 { len + n } else { *n };
                    if idx.fract() == 0.0 && idx >= 0.0 && idx < len {
                        a[idx as usize].clone()
                    } else {
                        Value::Undefined
                    }
                }
                Value::String(s) => match s.parse::<usize>() {
                    Ok(n) if n.to_string() == **s => a.get(n).cloned().unwrap_or(Value::Undefined),
                    _ => self.get(s),
                },
                _ => Value::Undefined,
            },
            Value::String(s) => match i {
                Value::Number(n) if *n >= 0.0 && n.fract() == 0.0 => s
                    .encode_utf16()
                    .nth(*n as usize)
                    .map(|u| Value::String(String::from_utf16_lossy(&[u]).into()))
                    .unwrap_or(Value::Undefined),
                Value::String(k) => self.get(k),
                _ => Value::Undefined,
            },
            Value::Object(_) => match i {
                Value::String(_) | Value::Number(_) | Value::Bool(_) => self.get(&i.to_js_string()),
                _ => Value::Undefined,
            },
            _ => Value::Undefined,
        }
    }
}

/// `key` as an array index, if it is one written canonically: `"7"` but not
/// `"07"`, `"-1"` or `"4294967295"`.
pub fn array_index(key: &str) -> Option<u32> {
    let n: u32 = key.parse().ok()?;
    (n != u32::MAX && n.to_string() == key).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(x: &str) -> Value {
        Value::String(x.into())
    }
    fn arr(v: Vec<Value>) -> Value {
        Value::Array(Arc::new(v))
    }
    fn obj(pairs: &[(&str, Value)]) -> Value {
        Value::Object(Arc::new(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        ))
    }
    fn date() -> Value {
        Value::Date(
            DateTime::parse_from_rfc3339("1970-01-01T00:00:00+00:00")
                .unwrap()
                .into(),
        )
    }

    #[test]
    fn strict_equals_is_reflexive_for_every_variant() {
        let all = [
            Value::Undefined,
            Value::Null,
            Value::Bool(true),
            Value::Number(1.0),
            s("a"),
            arr(vec![]),
            obj(&[]),
            date(),
            Value::Map(Arc::new(vec![])),
            Value::Function(FnHandle(1, true)),
            Value::Url("https://x/".into()),
            Value::Printable(Printable {
                text: "t".into(),
                handle: FnHandle(1, true),
            }),
        ];
        for v in &all {
            assert!(v.strict_equals(&v.clone()), "{v:?} is not equal to itself");
        }
        // Two instances with the same text are still two objects.
        let one = |h| {
            Value::Printable(Printable {
                text: "t".into(),
                handle: FnHandle(h, true),
            })
        };
        assert!(!one(1).strict_equals(&one(2)));
    }

    #[test]
    fn truthiness_tables() {
        let all = [
            (Value::Undefined, false, false),
            (Value::Null, false, false),
            (Value::Bool(false), false, false),
            (Value::Bool(true), true, true),
            (Value::Number(0.0), true, false),
            (Value::Number(-0.0), true, false),
            (Value::Number(f64::NAN), true, false),
            (Value::Number(2.0), true, true),
            (s(""), true, false),
            (s("0"), true, true),
            (arr(vec![]), true, true),
            (obj(&[]), true, true),
            (date(), true, true),
        ];
        for (v, liquid, js) in all {
            assert_eq!(v.liquid_truthy(), liquid, "liquid {v:?}");
            assert_eq!(v.js_truthy(), js, "js {v:?}");
        }
    }

    #[test]
    fn from_json_keeps_key_order() {
        let j: serde_json::Value =
            serde_json::from_str(r#"{"b":1,"a":{"z":null,"y":[true,"x"]}}"#).unwrap();
        let v = Value::from_json(&j);
        let Value::Object(o) = &v else { panic!() };
        assert_eq!(o.keys().collect::<Vec<_>>(), ["b", "a"]);
        let Value::Object(inner) = &o["a"] else {
            panic!()
        };
        assert_eq!(inner.keys().collect::<Vec<_>>(), ["z", "y"]);
        assert_eq!(inner["z"], Value::Null);
        assert_eq!(Value::from_json(&json!(1.5)), Value::Number(1.5));
    }

    #[test]
    fn to_js_string_matches_node() {
        // Verified with: node -e 'String([1,[2,3]]), String([null,undefined,1]), String({})'
        assert_eq!(
            arr(vec![
                Value::Number(1.0),
                arr(vec![Value::Number(2.0), Value::Number(3.0)])
            ])
            .to_js_string(),
            "1,2,3"
        );
        assert_eq!(
            arr(vec![Value::Null, Value::Undefined, Value::Number(1.0)]).to_js_string(),
            ",,1"
        );
        assert_eq!(obj(&[("a", Value::Null)]).to_js_string(), "[object Object]");
        assert_eq!(Value::Null.to_js_string(), "null");
        assert_eq!(Value::Undefined.to_js_string(), "undefined");
        assert_eq!(Value::Bool(true).to_js_string(), "true");
        assert_eq!(Value::Number(1e21).to_js_string(), "1e+21");
        assert_eq!(s("hi").to_js_string(), "hi");
        assert_eq!(arr(vec![]).to_js_string(), "");
    }

    #[test]
    fn to_js_number_matches_node() {
        // node: Number(undefined), Number(null), Number(true), Number([2]),
        // Number([1,2]), Number([]), Number({}), Number(new Date(0)), Number(' 0x10 ')
        assert!(Value::Undefined.to_js_number().is_nan());
        assert_eq!(Value::Null.to_js_number(), 0.0);
        assert_eq!(Value::Bool(true).to_js_number(), 1.0);
        assert_eq!(arr(vec![Value::Number(2.0)]).to_js_number(), 2.0);
        assert!(
            arr(vec![Value::Number(1.0), Value::Number(2.0)])
                .to_js_number()
                .is_nan()
        );
        assert_eq!(arr(vec![]).to_js_number(), 0.0);
        assert!(obj(&[]).to_js_number().is_nan());
        assert_eq!(date().to_js_number(), 0.0);
        assert_eq!(s(" 0x10 ").to_js_number(), 16.0);
    }

    #[test]
    fn js_entries_put_index_keys_first() {
        // node: Object.keys({b:1,"1":2,a:3,"0":4,"4294967295":5,"4294967294":6,"-1":7,"01":8,"1.5":9})
        let keys = [
            "b",
            "1",
            "a",
            "0",
            "4294967295",
            "4294967294",
            "-1",
            "01",
            "1.5",
        ];
        let o: IndexMap<String, Value> =
            keys.iter().map(|k| (k.to_string(), Value::Null)).collect();
        let got: Vec<&str> = Value::js_entries(&o)
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            got,
            [
                "0",
                "1",
                "4294967294",
                "b",
                "a",
                "4294967295",
                "-1",
                "01",
                "1.5"
            ]
        );
    }

    #[test]
    fn get_length_is_utf16() {
        assert_eq!(s("😀").get("length"), Value::Number(2.0));
        assert_eq!(s("héllo😀").get("length"), Value::Number(7.0));
        assert_eq!(arr(vec![Value::Null; 3]).get("length"), Value::Number(3.0));
        assert_eq!(
            obj(&[("k", Value::Number(1.0))]).get("k"),
            Value::Number(1.0)
        );
        assert_eq!(
            obj(&[("length", Value::Number(7.0))]).get("length"),
            Value::Number(7.0)
        );
        assert_eq!(obj(&[]).get("nope"), Value::Undefined);
        assert_eq!(Value::Null.get("x"), Value::Undefined);
        assert_eq!(Value::Number(5.0).get("length"), Value::Undefined);
        assert_eq!(date().get("length"), Value::Undefined);
    }

    #[test]
    fn index_follows_liquidjs() {
        // Probed against liquidjs 10.30.1: a[-1] is the last item, a[-4] and a[5] are empty,
        // a['1'] and a['length'] work, s[0] is a char, s[-1] is empty.
        let a = arr(vec![
            Value::Number(10.0),
            Value::Number(20.0),
            Value::Number(30.0),
        ]);
        assert_eq!(a.index(&Value::Number(0.0)), Value::Number(10.0));
        assert_eq!(a.index(&Value::Number(-1.0)), Value::Number(30.0));
        assert_eq!(a.index(&Value::Number(-4.0)), Value::Undefined);
        assert_eq!(a.index(&Value::Number(5.0)), Value::Undefined);
        assert_eq!(a.index(&Value::Number(1.5)), Value::Undefined);
        assert_eq!(a.index(&s("1")), Value::Number(20.0));
        assert_eq!(a.index(&s("length")), Value::Number(3.0));
        assert_eq!(a.index(&Value::Bool(true)), Value::Undefined);
        assert_eq!(a.index(&Value::Null), Value::Undefined);
        assert_eq!(s("héllo").index(&Value::Number(1.0)), s("é"));
        assert_eq!(s("hi").index(&Value::Number(-1.0)), Value::Undefined);
        assert_eq!(s("hi").index(&Value::Number(9.0)), Value::Undefined);
        let o = obj(&[("k", Value::Number(1.0)), ("0", Value::Bool(true))]);
        assert_eq!(o.index(&s("k")), Value::Number(1.0));
        assert_eq!(o.index(&Value::Number(0.0)), Value::Bool(true));
        assert_eq!(
            Value::Number(5.0).index(&Value::Number(0.0)),
            Value::Undefined
        );
    }
}
