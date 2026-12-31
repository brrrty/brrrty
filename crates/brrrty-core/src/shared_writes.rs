//! What a refused call changed ([`traps::SharedWrite`]), and so which pages would show it.
//!
//! 11ty keeps the change, so a page that shows it can't be written with the old value. What the call
//! was handed doesn't say what it changed: that is told by the values it wrote to, each looked for
//! in the data pages share.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{self, SharedWrite, Writer};

use crate::data::json_text;
use crate::frontmatter::Data;
use crate::reorders::{Addresses, List, Names};
use crate::scan::Handed;

/// A refused call, and where what it changed shows.
pub(crate) struct Change {
    pub by: Writer,
    pub why: String,
    pub function: Option<String>,
    /// The collections that are, or hold, what it changed.
    pub names: BTreeSet<String>,
    /// The lists it changed that are in a page's own data: another page shows one only where it
    /// reads it from that page's collection item.
    pub lists: Vec<Addresses>,
    /// It changed something that isn't known.
    pub anywhere: bool,
    /// It changed something a JavaScript data file gave, and the site's code may load data files'
    /// modules itself (`require`), so any of it that runs afterwards may show the change.
    pub in_module: bool,
    /// The collections 11ty's call may have gone on to change, where Brrrty stopped it. What it is
    /// known to have changed is in `names`, whether or not it is here too.
    pub may_have: BTreeSet<String>,
    /// The lists and objects it changed that pages may have in their data.
    pub values: Vec<Changed>,
    pub dates: Vec<ChangedDate>,
}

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

/// A list or object a refused call changed, or the lists its page's later calls may change.
pub(crate) struct Changed {
    /// Its address, and those of what may be the same one in 11ty.
    at: Addresses,
    /// It is in the global data.
    global: bool,
    /// Each template has one of its own in 11ty, where Brrrty has one for all.
    anew: bool,
    /// What was found not to hold it.
    without: RefCell<HashSet<usize>>,
}

/// What a page's content or layouts are rendered with, and read.
#[derive(Clone, Copy)]
pub(crate) struct Rendering<'a> {
    pub data: &'a Data,
    /// `None`: anything.
    pub paths: Option<&'a BTreeSet<Vec<String>>>,
    /// The page is of the template whose page made the change.
    pub same_template: bool,
    /// What it read of the collection items' data is noted.
    pub item_reads: bool,
}

impl Rendering<'_> {
    /// Whether it reads a value that `is` one, or `holds` one.
    fn reads(&self, is: &dyn Fn(&Value) -> bool, holds: &dyn Fn(&Value) -> bool) -> bool {
        self.reads_of(&|_| true, is, holds)
    }

    /// The same of the variables `of` is true for.
    fn reads_of(
        &self,
        of: &dyn Fn(&str) -> bool,
        is: &dyn Fn(&Value) -> bool,
        holds: &dyn Fn(&Value) -> bool,
    ) -> bool {
        let Some(paths) = self.paths else {
            let mut all = self.data.iter().filter(|(k, _)| of(k));
            return all.any(|(_, v)| is(v) || holds(v));
        };
        paths.iter().any(|p| {
            p.split_first()
                .is_some_and(|(k, rest)| of(k) && self.at(k, rest, is, holds))
        })
    }

    fn at(
        &self,
        key: &str,
        rest: &[String],
        is: &dyn Fn(&Value) -> bool,
        holds: &dyn Fn(&Value) -> bool,
    ) -> bool {
        let Some(mut v) = self.data.get(key) else {
            return false;
        };
        for k in rest {
            if is(v) {
                return true;
            }
            v = match v {
                Value::Object(o) => match o.get(k) {
                    Some(v) => v,
                    None => return false,
                },
                Value::Array(l) => match k.parse::<usize>().ok().and_then(|i| l.get(i)) {
                    Some(v) => v,
                    // A method, or Liquid's `first`: it may give any of them.
                    None => return holds(v),
                },
                // value-wildcard-ok: nothing else has a list or object to read.
                _ => return false,
            };
        }
        is(v) || holds(v)
    }

    fn reads_items(&self) -> bool {
        self.paths
            .is_none_or(|p| p.iter().any(|p| p[0] == "collections"))
            || self.reads(&is_item, &|v| within(v).into_iter().any(is_item))
    }
}

/// Whether pages may have `v` in common, and a change to it shows: not what is copied for each page,
/// an object outside any list, and not what can't change.
fn is_shared(v: &Value) -> bool {
    match v {
        Value::Array(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Refused(_) => true,
        Value::Object(_)
        | Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Url(_)
        | Value::Printable(_) => false,
    }
}

fn holds_shared(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.values().any(|v| is_shared(v) || holds_shared(v)),
        // value-wildcard-ok: nothing else holds what isn't one itself.
        _ => is_shared(v),
    }
}

impl Changed {
    fn shown_by(&self, r: &Rendering<'_>) -> bool {
        crate::trace::looked(1);
        if self.anew && !r.same_template {
            return false;
        }
        let is = |v: &Value| {
            address(v).is_some_and(|at| {
                self.at.contains(&at)
                    || traps::stands_for(at).is_some_and(|e| e.iter().any(|e| self.at.contains(e)))
            })
        };
        let holds = |v: &Value| {
            let mut without = self.without.borrow_mut();
            !is_item(v)
                && !matches!(v, Value::Object(o) if traps::is_item_data(o))
                && found_in(
                    v,
                    &self.at,
                    &Global::default(),
                    &mut without,
                    &mut HashSet::new(),
                )
        };
        self.global && !r.item_reads && r.reads_items() || r.reads(&is, &holds)
    }
}

impl ChangedDate {
    fn is(&self, v: &Value) -> bool {
        matches!(v, Value::Date(d) if d.millis() == self.time)
    }

    /// Whether it is in `v`, but not inside a collection item in it, nor in what `skip` says.
    /// `without` remembers what doesn't hold it.
    fn held_by(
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

    fn shown_by(&self, r: &Rendering<'_>) -> bool {
        // The `page` of a template that isn't the changed item's has a date of its own.
        let own = r.same_template || self.is_of(r.data);
        let of = |k: &str| own || k != "page";
        let holds = |v: &Value| !is_item(v) && self.held_by(v, &|_| false, &mut HashSet::new());
        !self.holders.is_empty() && !r.item_reads && r.reads_items()
            || r.reads_of(&of, &|v| self.is(v), &holds)
    }
}

/// What [`Change::key`] gives.
type Key = (bool, bool, Vec<(usize, bool)>, Vec<(u64, Vec<Arc<str>>)>);

impl Change {
    /// The addresses of what it changed, or of what holds that, in the sets they are looked for by:
    /// for what a page read of the collection items' data.
    pub fn addresses(&self) -> impl Iterator<Item = &Addresses> {
        let dates = self.dates.iter().map(|d| &d.holders);
        self.values.iter().map(|v| &v.at).chain(dates)
    }

    /// What tells which pages show it, besides its own: of two that agree, the first is shown by all
    /// that show the second. Dates go by their time and items.
    pub fn key(&self) -> Key {
        let values = self
            .values
            .iter()
            .flat_map(|v| v.at.iter().map(|at| (*at, v.anew)));
        let mut values: Vec<_> = values.collect();
        values.sort_unstable();
        let dates = self.dates.iter().map(|d| {
            let mut of: Vec<_> = d.of.iter().cloned().collect();
            of.sort_unstable();
            (d.time.to_bits(), of)
        });
        let mut dates: Vec<_> = dates.collect();
        dates.sort_unstable();
        (self.anywhere, self.in_module, values, dates)
    }

    /// Whether a render shows what the call changed in the data of its page. (What it shows of a
    /// collection, and of the data of a collection's items, is told by `reorders::Reach`.)
    pub fn shown_by(&self, r: &Rendering<'_>) -> bool {
        self.anywhere && r.reads(&is_shared, &holds_shared)
            || self.values.iter().any(|v| v.shown_by(r))
            || self.dates.iter().any(|d| d.shown_by(r))
    }
}

/// The data pages share.
pub(crate) struct Shared<'a> {
    pub global: &'a Data,
    pub collections: Option<&'a Names>,
    /// The list that this one is another order of.
    pub made: &'a dyn Fn(&List) -> Option<List>,
    /// What each page reads of the collection items' data is noted.
    pub item_reads: bool,
    pub page_data: &'a dyn Fn(usize) -> &'a Data,
    /// Whether a page's render, its layouts' included, may have read the collection, for more than
    /// its length.
    pub reads: &'a dyn Fn(usize, &str) -> bool,
    /// The data of each JavaScript directory and template data file, with whether each template has
    /// its own in 11ty.
    pub folders: Vec<(&'a Data, bool)>,
    /// What tells the template of a page.
    pub template: &'a dyn Fn(usize) -> usize,
}

/// The lists and objects of the JavaScript data files, by address. Two files may export one, which
/// Brrrty has as two.
fn from_js<'a>(shared: &Shared<'a>) -> HashMap<usize, &'a Value> {
    let global = shared
        .global
        .iter()
        .filter(|(k, _)| !traps::is_plain_key(k) && !["eleventy", "pkg"].contains(&k.as_str()));
    let folders = shared.folders.iter().filter(|(_, anew)| !anew);
    let mut todo: Vec<&Value> = global.map(|(_, v)| v).collect();
    todo.extend(folders.flat_map(|(d, _)| d.values()));
    let mut all = HashMap::new();
    while let Some(v) = todo.pop() {
        if let Some(at) = address(v)
            && all.insert(at, v).is_none()
        {
            todo.extend(within(v));
        }
    }
    all
}

/// A list that a refused page hands to its later calls.
pub(crate) struct Later {
    list: List,
    /// Only the lists in it: the call has a copy of it.
    copied: bool,
}

/// The value at `path` of a page's data.
fn value_at<'a>(data: &'a Data, path: &[String]) -> Option<&'a Value> {
    let (key, rest) = path.split_first()?;
    let mut at = data.get(key)?;
    for k in rest {
        at = match at {
            Value::Object(o) => o.get(k)?,
            Value::Array(l) => match k.as_str() {
                // Liquid's.
                "first" => l.first()?,
                "last" => l.last()?,
                k => l.get(k.parse::<usize>().ok()?)?,
            },
            // value-wildcard-ok: nothing else has a list or object to read.
            _ => return None,
        };
    }
    Some(at)
}

/// The list that a call may change where a template hands it over. Not what is inside an object,
/// nor a collection, or every page a site's list of pages could be handed with would be refused.
pub(crate) fn later(data: &Data, handed: &Handed) -> Option<Later> {
    if handed.path.first().is_some_and(|k| k == "collections") {
        return None;
    }
    let on = handed.unless.as_ref().and_then(|on| value_at(data, on));
    if matches!(on, Some(Value::Array(_) | Value::String(_))) {
        return None;
    }
    match value_at(data, &handed.path) {
        Some(Value::Array(list)) => Some(Later {
            list: list.clone(),
            copied: handed.copied,
        }),
        // value-wildcard-ok: only a list handed over is looked at.
        _ => None,
    }
}

/// The JavaScript data that equals a value, which may be the same one in 11ty.
struct Twins<'a> {
    js: HashMap<usize, &'a Value>,
    /// The addresses of the lists, and the objects, of each length: as they are, and once asked
    /// for, by a hash of their text.
    by_len: HashMap<(bool, usize), Vec<usize>>,
    by_text: HashMap<(bool, usize), HashMap<u64, Vec<usize>>>,
}

impl<'a> Twins<'a> {
    fn new(js: HashMap<usize, &'a Value>) -> Twins<'a> {
        let mut by_len: HashMap<_, Vec<usize>> = HashMap::new();
        for (at, v) in &js {
            if let Some(kind) = Self::kind(v) {
                by_len.entry(kind).or_default().push(*at);
            }
        }
        Twins {
            js,
            by_len,
            by_text: HashMap::new(),
        }
    }

    /// Whether it is a list, and its length.
    fn kind(v: &Value) -> Option<(bool, usize)> {
        match v {
            Value::Array(l) => Some((true, l.len())),
            Value::Object(o) => Some((false, o.len())),
            // value-wildcard-ok: nothing else has an address.
            _ => None,
        }
    }

    fn text(v: &Value) -> u64 {
        crate::trace::looked(1);
        let mut hash = std::hash::DefaultHasher::new();
        json_text(v).hash(&mut hash);
        hash.finish()
    }

    /// Add those of `v`, at `at`, to `all`.
    fn add(&mut self, v: &Value, at: usize, all: &mut HashSet<usize>) {
        let Some(kind) = Self::kind(v).filter(|_| self.js.contains_key(&at)) else {
            return;
        };
        let (js, by_len) = (&self.js, &self.by_len);
        let texts = self.by_text.entry(kind).or_insert_with(|| {
            let mut texts: HashMap<u64, Vec<usize>> = HashMap::new();
            for at in by_len.get(&kind).into_iter().flatten() {
                texts.entry(Self::text(js[at])).or_default().push(*at);
            }
            texts
        });
        all.extend(texts.get(&Self::text(v)).into_iter().flatten());
    }
}

fn address(v: &Value) -> Option<usize> {
    match v {
        Value::Array(l) => Some(Arc::as_ptr(l) as usize),
        Value::Object(o) => Some(Arc::as_ptr(o) as usize),
        // value-wildcard-ok: nothing else can be written to and told from its equals.
        _ => None,
    }
}

/// The lists and objects directly in `v`.
fn within(v: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = match v {
        Value::Array(l) => l.iter().collect(),
        Value::Object(o) => o.values().collect(),
        // value-wildcard-ok: holds nothing to look in.
        _ => Vec::new(),
    };
    out.retain(|v| address(v).is_some());
    out
}

/// The collection items in `v`, a collection: 11ty lets a config make one of any shape, such as a list
/// of groups of pages.
fn items_in(v: &Value) -> Vec<&Value> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut todo = vec![v];
    while let Some(v) = todo.pop() {
        if !address(v).is_some_and(|at| seen.insert(at)) {
            continue;
        }
        if is_item(v) {
            out.push(v);
        } else {
            todo.extend(within(v));
        }
    }
    out
}

/// The addresses of the lists and objects of the global data that have `date` directly in them.
fn holders(date: &ChangedDate, global: &Data) -> Addresses {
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

fn is_item(v: &Value) -> bool {
    matches!(v, Value::Object(o) if ["inputPath", "url", "page"].iter().all(|k| o.contains_key(*k)))
}

/// The lists and objects in the global data, by address.
#[derive(Default)]
struct Global {
    all: HashSet<usize>,
    /// The lists, and the objects in them: 11ty gives every page the same ones, and a copy of its
    /// own of any other object.
    same: HashSet<usize>,
}

fn global_parts<'a>(global: impl Iterator<Item = &'a Value>) -> Global {
    let mut parts = Global::default();
    let mut seen = HashSet::new();
    let mut todo: Vec<(&Value, bool)> = global.map(|v| (v, false)).collect();
    while let Some((v, in_list)) = todo.pop() {
        let Some(at) = address(v) else { continue };
        let in_list = in_list || matches!(v, Value::Array(_));
        if !seen.insert((at, in_list)) {
            continue;
        }
        parts.all.insert(at);
        if in_list {
            parts.same.insert(at);
        }
        todo.extend(within(v).into_iter().map(|v| (v, in_list)));
    }
    parts
}

/// Which of the addresses `wanted` are in `v`, itself included, but not inside a collection item in
/// it, nor in the global data. `without` remembers what holds none.
fn found_in(
    v: &Value,
    wanted: &HashSet<usize>,
    global: &Global,
    without: &mut HashSet<usize>,
    found: &mut HashSet<usize>,
) -> bool {
    let Some(at) = address(v).filter(|at| !without.contains(at) && !global.all.contains(at)) else {
        return false;
    };
    let mut any = wanted.contains(&at);
    if any {
        found.insert(at);
    }
    // What the call was handed may be the item as it was before it was made again.
    for earlier in traps::stands_for(at).iter().flat_map(|e| e.iter()) {
        if wanted.contains(earlier) {
            any = true;
            found.insert(*earlier);
        }
    }
    for v in within(v) {
        if !is_item(v) {
            any |= found_in(v, wanted, global, without, found);
        }
    }
    if !any {
        without.insert(at);
    }
    any
}

/// By address, the names of the collections with an item that holds it, for each of `wanted`.
fn in_items(
    collections: &Names,
    wanted: &HashSet<usize>,
    global: &Global,
) -> HashMap<usize, BTreeSet<String>> {
    let mut out: HashMap<usize, BTreeSet<String>> = HashMap::new();
    let mut without = HashSet::new();
    let mut items: HashMap<usize, HashSet<usize>> = HashMap::new();
    for (name, list) in collections.iter() {
        for item in within(list).into_iter().chain(items_in(list)) {
            let Some(at) = address(item) else { continue };
            let held = items.entry(at).or_insert_with(|| {
                let mut found = HashSet::new();
                found_in(item, wanted, global, &mut without, &mut found);
                found
            });
            for v in held.iter() {
                out.entry(*v).or_default().insert(name.clone());
            }
        }
    }
    out
}

/// A changed value to look for in the collections' items.
struct Left {
    /// The change's place in the list.
    change: usize,
    at: usize,
    /// The collections the call was handed, where only who reads one of those is taken to show the
    /// change: who reads it from an item otherwise is told apart ([`Change::lists`]).
    handed: Option<Vec<String>>,
}

/// Where what each of `writes` changed shows. One that changed only what no other page has is left
/// out. `later`: by page, what its later calls may change; the first of its changes has that too.
pub(crate) fn changes(
    writes: Vec<SharedWrite>,
    mut later: HashMap<usize, Vec<Later>>,
    shared: &Shared<'_>,
) -> Vec<Change> {
    if writes.is_empty() {
        return Vec::new();
    }
    let global = global_parts(shared.global.values());
    let mut twins = Twins::new(from_js(shared));
    let anew = shared.folders.iter().filter(|(_, anew)| *anew);
    let anew = global_parts(anew.flat_map(|(d, _)| d.values()));
    let changed = |twins: &mut Twins<'_>, v: &Value, at: usize| {
        let mut all = HashSet::from([at]);
        twins.add(v, at, &mut all);
        Changed {
            at: Arc::new(all),
            global: global.same.contains(&at),
            anew: anew.all.contains(&at),
            without: RefCell::default(),
        }
    };
    let names_of = |v: &Value| match v {
        Value::Array(l) => traps::collections_of(l),
        // value-wildcard-ok: a collection is a list.
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    // What is still to look for in the collections' items.
    let mut left: Vec<Left> = Vec::new();
    // The lists and objects that later calls were handed: the pages that show what the first page
    // to hand one over changed are all that could show it.
    let mut seen: HashSet<(usize, Option<usize>)> = HashSet::new();
    for w in writes {
        let mut change = Change {
            by: w.by,
            why: w.why,
            function: w.function,
            names: w.collections.into_iter().collect(),
            lists: Vec::new(),
            anywhere: w.other,
            in_module: false,
            may_have: BTreeSet::new(),
            values: Vec::new(),
            dates: Vec::new(),
        };
        if w.every_collection {
            let all = shared.collections.into_iter().flat_map(|c| c.keys());
            change.may_have.extend(all.cloned());
        }
        for time in w.dates {
            let mut date = ChangedDate {
                time,
                holders: Addresses::default(),
                of: HashSet::new(),
            };
            date.holders = holders(&date, shared.global);
            change.in_module |= w.required
                && twins
                    .js
                    .values()
                    .any(|v| within(v).into_iter().any(|v| date.is(v)));
            date.of = items_of(&date, w.by, shared);
            for (name, items) in shared.collections.into_iter().flat_map(|c| c.iter()) {
                let mut without = HashSet::new();
                let skip = |at| global.all.contains(&at);
                let mut held = |v: &Value| date.held_by(v, &skip, &mut without);
                if held(items) || items_in(items).into_iter().any(held) {
                    change.names.insert(name.clone());
                }
            }
            change.dates.push(date);
        }
        for v in &w.values {
            let made = if let Value::Array(l) = v {
                (shared.made)(l).map(Value::Array)
            } else {
                None
            };
            let v = made.as_ref().unwrap_or(v);
            let Some(at) = address(v) else { continue };
            change.in_module |=
                w.required && (twins.js.contains_key(&at) || anew.all.contains(&at));
            // What a computed text wrote onto a page is told by its keys
            // (`brrrty_js::functions::WroteOnto`).
            let of_item =
                |v: &Value| is_item(v) || matches!(v, Value::Object(o) if traps::is_item_data(o));
            if w.by == Writer::Data && of_item(v) {
                continue;
            }
            let names = names_of(v);
            if !names.is_empty() {
                change.names.extend(names);
            } else if global.same.contains(&at) {
                change.values.push(changed(&mut twins, v, at));
            } else if
            // `collections` itself.
            within(v).into_iter().any(|v| !names_of(v).is_empty()) {
                change.anywhere = true;
            } else {
                // In a page's own data, and so in its collection item.
                let wanted = HashSet::from([at]);
                let mut without = HashSet::new();
                let data = w.by.page().map(shared.page_data);
                let of_page = || {
                    let all = data.into_iter().flatten();
                    all.filter(|(k, _)| *k != "collections")
                };
                let own = of_page().any(|(_, v)| {
                    let found = &mut HashSet::new();
                    !is_item(v) && found_in(v, &wanted, &global, &mut without, found)
                });
                // 11ty copies an object for each page, unless a list has it.
                let mut parts = of_page().map(|(_, v)| v);
                let copied =
                    global.all.contains(&at) || own && !global_parts(&mut parts).same.contains(&at);
                if matches!(v, Value::Array(_)) || !copied {
                    change.values.push(changed(&mut twins, v, at));
                }
                let mut told = own;
                if let Value::Array(l) = v {
                    change
                        .lists
                        .push(Arc::new(HashSet::from([Arc::as_ptr(l) as usize])));
                    told |= shared.item_reads;
                }
                left.push(Left {
                    change: out.len(),
                    at,
                    handed: told.then(|| w.handed.clone()),
                });
            }
        }
        // By whether they are in the global data, and whether each template has its own.
        let mut groups: BTreeMap<(bool, bool), HashSet<usize>> = BTreeMap::new();
        let page = w.by.page();
        let template = page.map(shared.template);
        for l in page.and_then(|p| later.remove(&p)).unwrap_or_default() {
            let list = (shared.made)(&l.list).unwrap_or(l.list);
            let mut todo = vec![(Value::Array(list), l.copied)];
            while let Some((v, copied)) = todo.pop() {
                let Some(at) = address(&v).filter(|_| !is_item(&v) && names_of(&v).is_empty())
                else {
                    continue;
                };
                let of_template = anew.all.contains(&at);
                if !copied {
                    if !seen.insert((at, template.filter(|_| of_template))) {
                        continue;
                    }
                    if matches!(v, Value::Array(_)) {
                        let group = groups
                            .entry((global.same.contains(&at), of_template))
                            .or_default();
                        group.insert(at);
                        twins.add(&v, at, group);
                    }
                }
                todo.extend(within(&v).into_iter().map(|v| (v.clone(), false)));
            }
        }
        for ((global, anew), at) in groups {
            let at = Arc::new(at);
            if !global {
                change.lists.push(at.clone());
                if !shared.item_reads {
                    left.extend(at.iter().map(|at| Left {
                        change: out.len(),
                        at: *at,
                        handed: None,
                    }));
                }
            }
            change.values.push(Changed {
                at,
                global,
                anew,
                without: RefCell::default(),
            });
        }
        out.push(change);
    }
    if let Some(collections) = shared.collections.filter(|_| !left.is_empty()) {
        let held = in_items(collections, &left.iter().map(|l| l.at).collect(), &global);
        for l in left {
            let Some(names) = held.get(&l.at) else {
                continue;
            };
            let told = |n: &&String| l.handed.as_ref().is_none_or(|h| h.contains(n));
            let names = names.iter().filter(told).cloned();
            out[l.change].names.extend(names);
        }
    }
    out.retain(|c| {
        c.anywhere
            || c.in_module
            || !c.values.is_empty()
            || !c.dates.is_empty()
            || !c.names.is_empty()
            || !c.may_have.is_empty()
            || !c.lists.is_empty()
    });
    out
}
