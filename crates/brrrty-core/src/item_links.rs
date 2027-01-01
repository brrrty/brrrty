//! New versions of collection items whose data changed after they were made: what a config
//! collection wrote onto them, or a computed function set.
//!
//! In 11ty an item is the live page, one object for all that hold it, and items may lead to each
//! other in circles (`nextPost`, `prevPost`). A [`Value`] is a tree that doesn't change, so a
//! change makes a new item, which takes the place of the old one in everything that holds it
//! ([`Remade::update`]). What an item's data holds of other items is kept beside it
//! ([`traps::link`]), not in it: so each item is made once, however many lead to it, and is the
//! same object by every way to it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use brrrty_js::functions::Inside;
use brrrty_js::{Value, copies, traps};
use indexmap::IndexMap;

use crate::collections::{SwapMemo, swap_items};

type Object = Arc<IndexMap<String, Value>>;

fn object(v: &Value) -> Option<&Object> {
    if let Value::Object(o) = v {
        Some(o)
    } else {
        None
    }
}

fn data_of(item: &Value) -> Option<&Object> {
    object(object(item)?.get("data")?)
}

/// The linked `data` objects ([`traps::link`]), unregistered when dropped.
#[derive(Default)]
struct Linked(Vec<Object>);

impl Linked {
    fn add(&mut self, data: Object, links: IndexMap<String, Value>) {
        traps::link(traps::object_id(&data), Arc::new(links));
        // Held so no other object takes its address while registered.
        self.0.push(data);
    }

    /// Give every link to an item in `swaps` the one that stands for it now.
    fn update(&self, swaps: &HashMap<usize, Value>, seen: &mut SwapMemo) {
        for data in &self.0 {
            let Some(links) = traps::links(data) else {
                continue;
            };
            let mut new: Option<IndexMap<String, Value>> = None;
            for (k, v) in links.iter() {
                if let Some(v) = swap_items(v, swaps, seen) {
                    new.get_or_insert_with(|| links.as_ref().clone())
                        .insert(k.clone(), v);
                }
            }
            if let Some(new) = new {
                traps::link(traps::object_id(data), Arc::new(new));
            }
        }
    }
}

impl Drop for Linked {
    fn drop(&mut self) {
        for data in &self.0 {
            traps::unlink(traps::object_id(data));
        }
    }
}

/// The `data` objects that lack keys ([`traps::withhold`]), released when dropped.
#[derive(Default)]
struct Lacking(Vec<Object>);

impl Drop for Lacking {
    fn drop(&mut self) {
        for data in &self.0 {
            traps::release(traps::object_id(data));
        }
    }
}

/// The items and `data` objects that stand for earlier ones ([`traps::stand_for`]), until dropped.
#[derive(Default)]
struct Standing {
    objects: Vec<Object>,
    /// Each time some did ([`traps::all_stand`]).
    times: Vec<usize>,
}

impl Standing {
    /// `now` is what each of `before` is from now on, and what those stood for.
    fn add(&mut self, now: &Object, before: &[&Object]) {
        let mut earlier: Vec<usize> = Vec::new();
        for id in before.iter().map(|o| traps::object_id(o)) {
            earlier.push(id);
            if let Some(more) = traps::stands_for(id) {
                earlier.extend(more.iter().copied());
                traps::stand_down(id);
            }
        }
        earlier.sort_unstable();
        earlier.dedup();
        traps::stand_for(traps::object_id(now), earlier.into());
        self.objects.push(now.clone());
    }
}

impl Drop for Standing {
    fn drop(&mut self) {
        for at in &self.times {
            traps::forget_standing(*at);
        }
        for o in &self.objects {
            traps::stand_down(traps::object_id(o));
        }
    }
}

/// An item [`Remade::remake`] may make anew.
pub(crate) struct OldItem {
    /// Every version of it that something may still hold; the last is the newest.
    pub versions: Vec<Value>,
    /// Its data from now on, when that changed.
    pub data: Option<IndexMap<String, Value>>,
    /// Its `outputPath`, when that changed.
    pub output_path: Option<String>,
    /// Properties set on the item itself.
    pub own: IndexMap<String, Value>,
    /// The keys its data lacks from now on ([`traps::withhold`]), when they are others.
    pub lacks: Option<Vec<String>>,
    /// Keys its data lacks besides, and keys the item itself lacks: what a failed callback wrote.
    pub lost_data: Vec<String>,
    pub lost_own: Vec<String>,
    /// Why the item can't be listed from now on ([`traps::unordered`]). One that couldn't be before
    /// still can't.
    pub unlisted: Option<String>,
}

/// `keys` and `lost`, or `None` when there are none.
fn with_lost(keys: Option<Arc<[String]>>, lost: &[String]) -> Option<Arc<[String]>> {
    let mut all: Vec<String> = keys.iter().flat_map(|k| k.iter().cloned()).collect();
    all.extend(
        lost.iter()
            .filter(|k| !all.contains(k))
            .cloned()
            .collect::<Vec<_>>(),
    );
    (!all.is_empty()).then(|| all.into())
}

/// What was made of a value, by its address and what is left out. The value is held too: no other
/// takes its address then.
type Carved = HashMap<(usize, Inside), (Value, Option<Value>)>;

/// Makes values that lack some keys inside them, each once: pages may have one object, and have one
/// after it too.
pub(crate) struct Carver {
    holders: Holders,
    made: Carved,
}

impl Carver {
    /// `versions`: every version of every collection item.
    pub fn new<'a>(versions: impl Iterator<Item = &'a Value>) -> Carver {
        Carver {
            holders: Holders::of(versions),
            made: HashMap::new(),
        }
    }
}

/// The items made anew.
#[derive(Default)]
pub(crate) struct Remade {
    /// The newest version of each item, and of its `data`, by the [`traps::object_id`] of each
    /// version before it.
    swaps: HashMap<usize, Value>,
    /// What `swaps` made of each value it was applied to, so that a list two pages hold stays one.
    seen: SwapMemo,
    linked: Linked,
    lacking: Lacking,
    standing: Standing,
    /// Every version replaced, so that no other value takes its address.
    held: Vec<Value>,
    /// How many values were looked at for items before `seen` was new, for the trace.
    looked_at: usize,
}

impl Remade {
    /// `v` without the keys that `lost` names inside it: a read of one, or a listing of the object it would
    /// be in, is a trap ([`traps::withhold`]). `None` where that can't be done: something on the way
    /// isn't an object, or `v` holds an item, and is made again with it. Or `v` has one of the keys:
    /// a function can list an object's names without a trap, and gets those it lacks last, which
    /// is right only for new ones.
    pub fn without(&mut self, v: &Value, lost: &Inside, by: &mut Carver) -> Option<Value> {
        object(v)?;
        if by.holders.holds_item(v) {
            return None;
        }
        self.carve(v, lost, by)
    }

    fn carve(&mut self, v: &Value, lost: &Inside, by: &mut Carver) -> Option<Value> {
        let id = if let Value::Object(o) = v {
            traps::object_id(o)
        } else if let Value::Array(l) = v {
            Arc::as_ptr(l) as usize
        } else {
            return None;
        };
        let at = (id, lost.clone());
        if let Some((_, made)) = by.made.get(&at) {
            return made.clone();
        }
        let made = match lost {
            Inside::Whole => None,
            Inside::Paths(paths) => object(v).and_then(|o| self.carve_object(o, paths, by)),
            Inside::Anywhere(names) => self.carve_all(v, names, lost, by),
        };
        by.made.insert(at, (v.clone(), made.clone()));
        made
    }

    /// `v`, an object or a list, where every object in it lacks each of `names` that it doesn't have.
    /// `None` also where one has one of them.
    fn carve_all(
        &mut self,
        v: &Value,
        names: &BTreeSet<String>,
        lost: &Inside,
        by: &mut Carver,
    ) -> Option<Value> {
        let mut inner = |v: &Value| match v {
            Value::Object(_) | Value::Array(_) => self.carve(v, lost, by),
            Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Date(_) => Some(v.clone()),
            // What was set in one of these isn't seen.
            Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_) => None,
        };
        if let Value::Array(l) = v {
            let made: Option<Vec<Value>> = l.iter().map(inner).collect();
            return made.map(|l| Value::Array(Arc::new(l)));
        }
        let o = object(v)?;
        if traps::is_guarded_object(o)
            || traps::links(o).is_some()
            || names.iter().any(|k| o.contains_key(k))
        {
            return None;
        }
        let mut new = IndexMap::with_capacity(o.len());
        for (k, v) in o.iter() {
            new.insert(k.clone(), inner(v)?);
        }
        let new = Arc::new(new);
        let lacks: Vec<String> = names.iter().cloned().collect();
        if let Some(keys) = with_lost(traps::withheld_keys(o), &lacks) {
            traps::withhold(traps::object_id(&new), keys);
            self.lacking.0.push(new.clone());
        }
        Some(Value::Object(new))
    }

    fn carve_object(
        &mut self,
        o: &Object,
        paths: &[Vec<String>],
        by: &mut Carver,
    ) -> Option<Value> {
        if traps::is_guarded_object(o) || traps::links(o).is_some() {
            return None;
        }
        let known = traps::withheld_keys(o);
        let mut lost: Vec<String> = Vec::new();
        let mut deeper: BTreeMap<&String, Vec<Vec<String>>> = BTreeMap::new();
        for path in paths {
            match path.as_slice() {
                [] => return None,
                [k] => lost.push(k.clone()),
                [k, rest @ ..] => deeper.entry(k).or_default().push(rest.to_vec()),
            }
        }
        if lost.iter().any(|k| o.contains_key(k)) {
            return None;
        }
        let mut new = o.as_ref().clone();
        for (k, rest) in deeper {
            if lost.contains(k) || known.as_ref().is_some_and(|known| known.contains(k)) {
                continue;
            }
            let inner = self.carve(o.get(k)?, &Inside::Paths(rest), by)?;
            new.insert(k.clone(), inner);
        }
        let new = Arc::new(new);
        if let Some(keys) = with_lost(known, &lost) {
            traps::withhold(traps::object_id(&new), keys);
            self.lacking.0.push(new.clone());
        }
        Some(Value::Object(new))
    }

    /// Make anew the items of `old` whose data changed, and those whose own data holds items (a
    /// page that paginates a collection). The new item of each, if it has one.
    pub fn remake(&mut self, old: &[OldItem]) -> Vec<Option<Value>> {
        let mut holders = Holders::of(old.iter().flat_map(|item| &item.versions));
        self.swaps.clear();
        self.looked_at = self.looked_at();
        self.seen.forget();
        let mut links: Vec<(Object, IndexMap<String, Value>)> = Vec::new();
        let mut out = Vec::with_capacity(old.len());
        for item in old {
            let made = self.remake_one(item, &mut holders);
            out.push(made.map(|(new, data, l)| {
                if !l.is_empty() {
                    links.push((data, l));
                }
                new
            }));
        }
        self.looked_at += holders.visits;
        // Only now does every item have the one that stands for it.
        for (data, mut l) in links {
            for v in l.values_mut() {
                self.update(v);
            }
            self.linked.add(data, l);
        }
        self.linked.update(&self.swaps, &mut self.seen);
        let items: Vec<Value> = out.iter().flatten().cloned().collect();
        if !items.is_empty() {
            self.standing.times.push(traps::all_stand(items));
        }
        out
    }

    fn remake_one(
        &mut self,
        old: &OldItem,
        holders: &mut Holders,
    ) -> Option<(Value, Object, IndexMap<String, Value>)> {
        let now = object(old.versions.last()?)?;
        // One whose data is lost ([`OldItem::lost_own`]) stays without.
        let has_data = now.contains_key("data");
        let none = Object::default();
        let now_data = old.versions.iter().rev().find_map(data_of).unwrap_or(&none);
        let mut links = IndexMap::new();
        for (k, v) in old.data.as_ref().unwrap_or(now_data) {
            if k != "collections" && holders.holds_item(v) {
                links.insert(k.clone(), v.clone());
            }
        }
        if old.data.is_none()
            && old.output_path.is_none()
            && old.own.is_empty()
            && old.lost_own.is_empty()
            && links.is_empty()
        {
            // The newest one stays.
            let (now, before) = old.versions.split_last()?;
            self.replace(before, now, now_data);
            return None;
        }
        let mut data = old.data.as_ref().unwrap_or(now_data).clone();
        // What it links to is a key of it still, in its place.
        for k in links.keys() {
            data.insert(k.clone(), Value::Undefined);
        }
        if old.data.is_none()
            && let Some(more) = traps::links(now_data)
        {
            for (k, v) in more.iter() {
                links.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        let data = Arc::new(data);
        let lacks = match &old.lacks {
            Some(keys) => Some(keys.as_slice().into()),
            None => traps::withheld_keys(now_data),
        };
        if let Some(keys) = with_lost(lacks, &old.lost_data) {
            traps::withhold(traps::object_id(&data), keys);
            self.lacking.0.push(data.clone());
        }
        let mut item = now.as_ref().clone();
        if has_data {
            item.insert("data".to_string(), Value::Object(data.clone()));
        }
        item.extend(old.own.iter().map(|(k, v)| (k.clone(), v.clone())));
        if let Some(path) = &old.output_path {
            item.insert(
                "outputPath".to_string(),
                Value::String(path.as_str().into()),
            );
        }
        for k in &old.lost_own {
            item.shift_remove(k);
        }
        let lacks = with_lost(traps::withheld_keys(now), &old.lost_own);
        let item = Arc::new(item);
        if let Some(keys) = lacks {
            traps::withhold(traps::object_id(&item), keys);
            self.lacking.0.push(item.clone());
        }
        match &old.unlisted {
            Some(why) => self.seen.unlisted.add(&item, why, false),
            None => self.seen.unlisted.carry(now, &item),
        }
        let item = Value::Object(item);
        self.replace(&old.versions, &item, &data);
        let before: Vec<&Object> = old.versions.iter().filter_map(object).collect();
        if let Some(item) = object(&item) {
            self.standing.add(item, &before);
        }
        let before: Vec<&Object> = old.versions.iter().filter_map(data_of).collect();
        self.standing.add(&data, &before);
        Some((item, data, links))
    }

    /// `item`, whose data is `data`, stands for each of `versions` from now on.
    fn replace(&mut self, versions: &[Value], item: &Value, data: &Object) {
        for v in versions {
            if let Some(o) = object(v) {
                self.swaps.insert(traps::object_id(o), item.clone());
            }
            if let Some(d) = data_of(v) {
                self.swaps
                    .insert(traps::object_id(d), Value::Object(data.clone()));
            }
            self.held.push(v.clone());
        }
    }

    /// `v`, a collection that is an object, can't be listed from now on.
    pub fn unlisted(&mut self, v: &Value, unlisted: crate::options::Unlisted) {
        if let Value::Object(o) = v {
            self.seen.unlisted.add(o, &unlisted.why, unlisted.partial);
        }
    }

    /// Keep every version of every item for as long as the process runs.
    pub fn never_free(&self) {
        std::mem::forget((self.held.clone(), self.swaps.clone()));
    }

    /// How many values were looked at for items, for the trace.
    pub fn looked_at(&self) -> usize {
        self.looked_at + self.seen.visits
    }

    /// Make the items in `v` the newest ones, wherever in it they are.
    pub fn update(&mut self, v: &mut Value) {
        if self.swaps.is_empty() {
            return;
        }
        if let Some(new) = swap_items(v, &self.swaps, &mut self.seen) {
            *v = new;
        }
    }
}

/// Whether it is known without a look that no collection item is in `v`: it is a page's own copy of
/// what a function gave every page, and all in it was made for it. Other pages' data has theirs, so
/// this is asked of whatever a walk meets.
pub(crate) fn holds_none(v: &Value) -> bool {
    copies::original(v).is_some()
}

/// Which values hold a collection item.
#[derive(Default)]
struct Holders {
    /// The [`traps::object_id`] of every version of every item, and of its `data`.
    items: HashSet<usize>,
    /// The answer for each list and object seen, by address (each is held by a page's data).
    seen: HashMap<usize, bool>,
    /// How many values it looked at.
    visits: usize,
}

impl Holders {
    /// `versions`: every version of every item.
    fn of<'a>(versions: impl Iterator<Item = &'a Value>) -> Holders {
        let objects = versions.flat_map(|v| [object(v), data_of(v)]).flatten();
        Holders {
            items: objects.map(|o| traps::object_id(o)).collect(),
            ..Holders::default()
        }
    }

    fn holds_item(&mut self, v: &Value) -> bool {
        self.visits += 1;
        let at = if let Value::Object(o) = v {
            traps::object_id(o)
        } else if let Value::Array(l) = v {
            Arc::as_ptr(l) as usize
        } else if let Value::Refused(r) = v {
            return r.held().any(|x| self.holds_item(x));
        } else {
            return false;
        };
        if self.items.contains(&at) {
            return true;
        }
        if let Some(known) = self.seen.get(&at) {
            return *known;
        }
        let holds = if holds_none(v) {
            false
        } else if let Value::Object(o) = v {
            o.iter()
                .any(|(k, x)| k != "collections" && self.holds_item(x))
        } else if let Value::Array(l) = v {
            l.iter().any(|x| self.holds_item(x))
        } else {
            false
        };
        self.seen.insert(at, holds);
        holds
    }
}
