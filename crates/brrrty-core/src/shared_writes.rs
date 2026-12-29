//! What a refused call changed ([`traps::SharedWrite`]), and so which pages would show it.
//!
//! 11ty keeps the change, so a page that shows it can't be written with the old value. What the call
//! was handed doesn't say what it changed: that is told by the values it wrote to, each looked for
//! in the data pages share.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{self, SharedWrite};

use crate::frontmatter::Data;
use crate::reorders::{List, Names};

/// A refused call, and where what it changed shows.
pub(crate) struct Change {
    /// The page whose render made the call: its place in the build's list.
    pub page: usize,
    pub why: String,
    pub function: Option<String>,
    /// The collections that are, or hold, what it changed.
    pub names: BTreeSet<String>,
    /// The lists it changed that are in a page's own data: another page shows one only where it
    /// reads it from that page's collection item.
    pub lists: Vec<List>,
    /// It changed something that isn't known, or global data that isn't in `global`.
    pub anywhere: bool,
    /// The lists of the global data it changed.
    pub global: Vec<GlobalList>,
}

pub(crate) struct GlobalList {
    pub list: List,
    /// The keys of the pages' data that may give it.
    keys: Vec<String>,
}

impl GlobalList {
    fn new(list: &List, global: &Data) -> GlobalList {
        let at = Arc::as_ptr(list) as usize;
        let mut without = HashSet::new();
        let found = &mut HashSet::new();
        let wanted = HashSet::from([at]);
        let holds = |v: &Value, without: &mut HashSet<usize>, found: &mut HashSet<usize>| {
            found_in(v, &wanted, &Global::default(), without, found)
        };
        let of: Vec<&String> = global
            .iter()
            .filter(|(_, v)| holds(v, &mut without, found))
            .map(|(k, _)| k)
            .collect();
        // Two JavaScript files may export one list, which Brrrty has as two.
        let plain = of.iter().all(|k| traps::is_plain_key(k));
        let keys = global.keys().filter(|k| {
            of.contains(k)
                || !plain && !traps::is_plain_key(k) && !["eleventy", "pkg"].contains(&k.as_str())
        });
        GlobalList {
            list: list.clone(),
            keys: keys.cloned().collect(),
        }
    }

    /// Whether a page may show the list, going by what it is made of: its `texts`, which bring in no
    /// others, and its `data`. What its functions are handed is for the caller to look at.
    pub fn may_show(&self, texts: &[&str], data: &Data) -> bool {
        const BRINGS_IN: [&str; 5] = ["include", "import", "extends", "render", "layout"];
        let at = HashSet::from([Arc::as_ptr(&self.list) as usize]);
        let mut without = HashSet::new();
        texts.iter().any(|t| {
            BRINGS_IN.iter().any(|w| t.contains(w)) || self.keys.iter().any(|k| mentions(t, k))
        }) || data.iter().any(|(k, v)| {
            k != "collections"
                && !self.keys.contains(k)
                && found_in(
                    v,
                    &at,
                    &Global::default(),
                    &mut without,
                    &mut HashSet::new(),
                )
        })
    }
}

/// Whether `text` has `name` as a word of its own.
fn mentions(text: &str, name: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(part) && !text[at + name.len()..].starts_with(part))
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

fn global_parts(global: &Data) -> Global {
    let mut parts = Global::default();
    let mut seen = HashSet::new();
    let mut todo: Vec<(&Value, bool)> = global.values().map(|v| (v, false)).collect();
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
        for item in within(list) {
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
/// out.
pub(crate) fn changes(writes: Vec<SharedWrite>, shared: &Shared<'_>) -> Vec<Change> {
    if writes.is_empty() {
        return Vec::new();
    }
    let global = global_parts(shared.global);
    let names_of = |v: &Value| match v {
        Value::Array(l) => traps::collections_of(l),
        // value-wildcard-ok: a collection is a list.
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    // What is still to look for in the collections' items.
    let mut left: Vec<Left> = Vec::new();
    for w in writes {
        let mut change = Change {
            page: w.page,
            why: w.why,
            function: w.function,
            names: BTreeSet::new(),
            lists: Vec::new(),
            anywhere: w.other,
            global: Vec::new(),
        };
        for v in &w.values {
            let made = if let Value::Array(l) = v {
                (shared.made)(l).map(Value::Array)
            } else {
                None
            };
            let v = made.as_ref().unwrap_or(v);
            let Some(at) = address(v) else { continue };
            let names = names_of(v);
            if !names.is_empty() {
                change.names.extend(names);
            } else if let (true, Value::Array(l)) = (global.same.contains(&at), v) {
                change.global.push(GlobalList::new(l, shared.global));
            } else if global.same.contains(&at)
                // `collections` itself.
                || within(v).into_iter().any(|v| !names_of(v).is_empty())
            {
                change.anywhere = true;
            } else {
                // In a page's own data, and so in its collection item.
                let wanted = HashSet::from([at]);
                let mut without = HashSet::new();
                let own = (shared.page_data)(w.page)
                    .iter()
                    .filter(|(k, _)| *k != "collections")
                    .any(|(_, v)| {
                        let found = &mut HashSet::new();
                        !is_item(v) && found_in(v, &wanted, &global, &mut without, found)
                    });
                let mut told = own;
                if let Value::Array(l) = v {
                    change.lists.push(l.clone());
                    told |= shared.item_reads;
                }
                left.push(Left {
                    change: out.len(),
                    at,
                    handed: told.then(|| w.handed.clone()),
                });
            }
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
        c.anywhere || !c.global.is_empty() || !c.names.is_empty() || !c.lists.is_empty()
    });
    out
}
