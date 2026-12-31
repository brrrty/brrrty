//! A date a refused call changed, and what holds it.

use std::collections::HashSet;
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::Writer;

use super::{Rendering, Shared, address, is_item, items_in, within};
use crate::frontmatter::Data;
use crate::reorders::Addresses;

/// A date a refused call changed. Dates have no address, so one is told by the time it had: another
/// date with that time is taken for it.
pub(crate) struct ChangedDate {
    time: f64,
    /// The objects and lists of the global data that it is in, for what a page read of the
    /// collection items' data.
    holders: Addresses,
    /// The input paths of the collection items it may be the date of: a page's `page.date` is its
    /// item's.
    of: HashSet<Arc<str>>,
}

impl ChangedDate {
    /// The date that had the `time` when the call made `by` this changed it.
    pub fn new(time: f64, by: Writer, shared: &Shared<'_>) -> ChangedDate {
        let mut date = ChangedDate {
            time,
            holders: Addresses::default(),
            of: HashSet::new(),
        };
        date.holders = holders_of(&date, shared.global);
        date.of = items_of(&date, by, shared);
        date
    }

    pub fn holders(&self) -> &Addresses {
        &self.holders
    }

    /// Its time and items, for [`super::Change::key`].
    pub fn key(&self) -> (u64, Vec<Arc<str>>) {
        let mut of: Vec<_> = self.of.iter().cloned().collect();
        of.sort_unstable();
        (self.time.to_bits(), of)
    }

    /// Whether it is one of `values`, or in one.
    pub fn is_in<'a>(&self, mut values: impl Iterator<Item = &'a Value>) -> bool {
        let mut without = HashSet::new();
        values.any(|v| self.is(v) || self.held_by(v, &|_| false, &mut without))
    }

    /// Private, so that what looks for the date elsewhere asks what looks at every value:
    /// [`super::within`] leaves dates out.
    fn is(&self, v: &Value) -> bool {
        matches!(v, Value::Date(d) if d.millis() == self.time)
    }

    /// Whether it is in `v`, but not inside a collection item in it, nor in what `skip` says.
    /// `without` remembers what doesn't hold it.
    pub fn held_by(
        &self,
        v: &Value,
        skip: &dyn Fn(usize) -> bool,
        without: &mut HashSet<usize>,
    ) -> bool {
        let Some(at) = address(v).filter(|at| !skip(*at)) else {
            return false;
        };
        if !without.insert(at) {
            return false;
        }
        let mut look = |v: &Value| self.is(v) || !is_item(v) && self.held_by(v, skip, without);
        let found = match v {
            Value::Array(l) => l.iter().any(&mut look),
            Value::Object(o) => o.values().any(&mut look),
            // value-wildcard-ok: nothing else has an address.
            _ => false,
        };
        if found {
            without.remove(&at);
        }
        found
    }

    /// Whether the page with this data is one of the items it may be the date of.
    fn is_of(&self, data: &Data) -> bool {
        let path = data.get("page").map(|p| p.get("inputPath"));
        matches!(path, Some(Value::String(p)) if self.of.contains(&*p))
    }

    pub fn shown_by(&self, r: &Rendering<'_>) -> bool {
        // The `page` of a template that isn't the changed item's has a date of its own.
        let own = r.same_template || self.is_of(r.data);
        let of = |k: &str| own || k != "page";
        let holds = |v: &Value| !is_item(v) && self.held_by(v, &|_| false, &mut HashSet::new());
        !self.holders.is_empty() && !r.item_reads && r.reads_items()
            || r.reads_of(&of, &|v| self.is(v), &holds)
    }
}

/// The addresses of the lists and objects of the global data that have `date` directly in them.
fn holders_of(date: &ChangedDate, global: &Data) -> Addresses {
    let mut seen = HashSet::new();
    let mut out = HashSet::new();
    let mut todo: Vec<&Value> = global.values().collect();
    while let Some(v) = todo.pop() {
        let Some(at) = address(v).filter(|at| seen.insert(*at)) else {
            continue;
        };
        let here = match v {
            Value::Array(l) => l.iter().any(|v| date.is(v)),
            Value::Object(o) => o.values().any(|v| date.is(v)),
            // value-wildcard-ok: nothing else has an address.
            _ => false,
        };
        if here {
            out.insert(at);
        }
        todo.extend(within(v));
    }
    Arc::new(out)
}

/// The input paths of the items with `date` that the call made `by` this may have it from. The date
/// itself doesn't say: for a page they are those in its data, and those of the collections it read.
/// Any item, where the date is in none of these nor the page's own, is in the data by itself, or no
/// page made the call.
fn items_of(date: &ChangedDate, by: Writer, shared: &Shared<'_>) -> HashSet<Arc<str>> {
    let path_of = |item: &Value| {
        let dated = date.is(&item.get("date")) || date.is(&item.get("page").get("date"));
        match item.get("inputPath") {
            Value::String(p) if dated => Some(p),
            // value-wildcard-ok: every item has a path.
            _ => None,
        }
    };
    let data = by.page().map(shared.page_data);
    let mut read = HashSet::new();
    let mut seen = HashSet::new();
    let others = data
        .into_iter()
        .flatten()
        .filter(|(k, _)| !["collections", "page"].contains(&k.as_str()));
    let mut todo: Vec<&Value> = others.map(|(_, v)| v).collect();
    // The date is in the data by itself: a computed function may have taken it from any item.
    let mut alone = false;
    while let Some(v) = todo.pop() {
        alone |= date.is(v);
        if is_item(v) {
            read.extend(path_of(v));
        } else if address(v).is_some_and(|at| seen.insert(at)) {
            match v {
                Value::Array(l) => todo.extend(l.iter()),
                Value::Object(o) => todo.extend(o.values()),
                // value-wildcard-ok: nothing else has an address.
                _ => {}
            }
        }
    }
    let mut any = HashSet::new();
    for (name, items) in shared.collections.into_iter().flat_map(|c| c.iter()) {
        let paths: Vec<_> = items_in(items).into_iter().filter_map(path_of).collect();
        if by.page().is_some_and(|page| (shared.reads)(page, name)) {
            read.extend(paths.iter().cloned());
        }
        any.extend(paths);
    }
    let own = data
        .and_then(|d| d.get("page"))
        .is_some_and(|p| date.is(&p.get("date")));
    if alone || read.is_empty() && !own {
        any
    } else {
        read
    }
}
