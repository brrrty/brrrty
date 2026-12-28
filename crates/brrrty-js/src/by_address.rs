//! Answers about large lists and objects, kept by address: the pages of a site share their data, so
//! what is asked of every page is worked out once per shared value, not once per page.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Weak};

use indexmap::IndexMap;

use crate::Value;

/// A value with at least this many values inside it is worth an entry.
pub const LARGE: usize = 64;

/// A hasher for addresses: they are spread already.
#[derive(Default)]
pub struct PtrHasher(u64);

impl Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64 >> 3).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A map by address.
pub type PtrMap<V> = HashMap<usize, V, BuildHasherDefault<PtrHasher>>;

/// The list or object an answer is about. Weak, so a page's own values are freed as they would be,
/// while the address can't become another value's as long as the entry is here. A value changed in
/// place (`Arc::make_mut`) moves to a new address, as something still points here.
enum Looked {
    Array(Weak<Vec<Value>>),
    Object(Weak<IndexMap<String, Value>>),
}

impl Looked {
    fn is_gone(&self) -> bool {
        match self {
            Looked::Array(a) => a.strong_count() == 0,
            Looked::Object(o) => o.strong_count() == 0,
        }
    }
}

/// The address of a list or an object.
pub fn address(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(Arc::as_ptr(a) as usize),
        Value::Object(o) => Some(Arc::as_ptr(o) as usize),
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => None,
    }
}

/// An answer `A` for each list or object it was kept for.
pub struct ByAddress<A> {
    known: PtrMap<(Looked, A)>,
    /// How many entries to have before looking for ones whose value is gone.
    sweep_at: usize,
}

impl<A> Default for ByAddress<A> {
    fn default() -> Self {
        ByAddress {
            known: PtrMap::default(),
            sweep_at: 0,
        }
    }
}

impl<A> ByAddress<A> {
    /// The answer kept for the live value at `at`.
    pub fn get(&self, at: usize) -> Option<&A> {
        self.known.get(&at).map(|(_, a)| a)
    }

    /// Keep `answer` for `v`, if it is a list or an object.
    pub fn keep(&mut self, v: &Value, answer: A) {
        let (at, looked) = match v {
            Value::Array(a) => (Arc::as_ptr(a) as usize, Looked::Array(Arc::downgrade(a))),
            Value::Object(o) => (Arc::as_ptr(o) as usize, Looked::Object(Arc::downgrade(o))),
            Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Date(_)
            | Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_) => return,
        };
        if self.known.len() >= self.sweep_at {
            self.known.retain(|_, (v, _)| !v.is_gone());
            self.sweep_at = (self.known.len() * 2).max(256);
        }
        self.known.insert(at, (looked, answer));
    }
}
