//! Lists a filter sorts or reverses in place.
//!
//! 11ty hands every page the same lists, so a page whose filter runs `list.sort(...)` leaves the
//! collection, or the list from a data file, in that order for the pages rendered after it.
//! Brrrty's pages render side by side and its values never change. So each page is rendered with
//! the lists as 11ty would have them when its turn comes: first as they were made, and again,
//! where a page before it reordered one it reads, with the order that page left. This goes on
//! until every page had the lists it should.
//!
//! What a page prints between its start and its own sort isn't known to see one order or the
//! other. So a page that reorders a list is rendered from the order it leaves too, and must then
//! give the same, to its content and to the bundles, and reorder nothing. A page this can't be said
//! of is refused, as is a reorder of a list that the site's code may hold itself
//! ([`traps::is_held_list`]), that a page read through a collection item's data
//! ([`traps::swap_item_data`]), or that a JavaScript template may read, whose place among the pages
//! isn't known.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{self, Reads, Reorder};
use indexmap::IndexMap;

use crate::frontmatter::Data;
use crate::plugins::bundle::Added;
use crate::render::LayoutReads;

pub(crate) type List = Arc<Vec<Value>>;
pub(crate) type Names = Arc<IndexMap<String, Value>>;

/// How often the pages may be rendered again before the pages that reorder lists are refused.
const MAX_ROUNDS: usize = 8;

fn at(list: &List) -> usize {
    Arc::as_ptr(list) as usize
}

/// Whether two orders of one list are the same.
fn same_order(a: &List, b: &List) -> bool {
    let same = |a: &Value, b: &Value| {
        if let (Value::Object(a), Value::Object(b)) = (a, b) {
            Arc::ptr_eq(a, b)
        } else if let (Value::Array(a), Value::Array(b)) = (a, b) {
            Arc::ptr_eq(a, b)
        } else {
            a == b
        }
    };
    Arc::ptr_eq(a, b) || a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b))
}

/// The lists that aren't in the order they were made in, by where that one is.
#[derive(Clone, Default)]
pub(crate) struct Orders(Vec<(usize, List)>);

impl Orders {
    fn get(&self, list: usize) -> Option<&List> {
        self.0.iter().find(|(l, _)| *l == list).map(|(_, o)| o)
    }

    fn set(&mut self, list: &List, now: List) {
        self.0.retain(|(l, _)| *l != at(list));
        if !same_order(list, &now) {
            self.0.push((at(list), now));
            self.0.sort_by_key(|(l, _)| *l);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `list` is in the same order in both.
    fn agree(&self, other: &Orders, list: usize) -> bool {
        match (self.get(list), other.get(list)) {
            (None, None) => true,
            (Some(a), Some(b)) => same_order(a, b),
            _ => false,
        }
    }
}

/// Which lists' reorders can be followed.
pub(crate) struct Followed<'a> {
    /// The pages' `collections`.
    pub collections: Names,
    /// Those whose list the config may hold itself, and change or read later.
    pub held: HashSet<String>,
    /// Registers a copy of `collections`, so reads of it are seen.
    pub guard: &'a (dyn Fn(&Names) + Sync),
}

/// What a page's render read, for [`Reach`].
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    /// The page's data, with the lists as they were made.
    pub data: &'a Data,
    /// The page may have read the collection, or its render doesn't say.
    pub reads: &'a dyn Fn(&str) -> bool,
    /// The lists and objects it read from collection items' data.
    pub through: &'a Reads,
}

/// Which lists a page can show. The one answer to that: whether a page renders again, which layouts
/// and JavaScript templates a reorder concerns and which pages a refused one does all ask here.
///
/// It is decided by the list, not by its name: a page's data can hold a collection's list anywhere
/// (a computed value, an item of a pagination), and reads of that aren't seen.
pub(crate) struct Reach {
    /// The pages' `collections`.
    collections: Names,
    /// Whether the list (first) is in the list or object (second), both by address. The pages' data
    /// and the collections hold all of them for as long as this is used.
    inside: HashMap<(usize, usize), bool>,
    /// Whether a collection item's data holds a list under a key, or (`None`) under any.
    in_items: HashMap<(usize, Option<String>), bool>,
    /// The same for any of some lists or objects, by the address of the set, which is kept.
    any_in_items: HashMap<(usize, Option<String>), (Addresses, bool)>,
}

/// The addresses of lists and objects.
pub(crate) type Addresses = Arc<HashSet<usize>>;

impl Reach {
    pub fn new(collections: Names) -> Reach {
        Reach {
            collections,
            inside: HashMap::new(),
            in_items: HashMap::new(),
            any_in_items: HashMap::new(),
        }
    }

    /// Whether the page can show the list made at `list`, which is the collections `names` (none: a
    /// list of a data file, which every page's data holds).
    fn shows(&mut self, page: &View<'_>, list: usize, names: &[String]) -> bool {
        names.is_empty()
            || names.iter().any(|n| (page.reads)(n))
            || self.through_items(list, page.through)
            || page
                .data
                .iter()
                .any(|(k, v)| k != "collections" && self.holds(v, list))
    }

    /// Whether the page can show the collection `name`.
    pub fn shows_collection(&mut self, page: &View<'_>, name: &str) -> bool {
        let list = match self.collections.get(name) {
            Some(Value::Array(l)) => at(l),
            // value-wildcard-ok: no list to find in the data; the page may still have read it.
            _ => return (page.reads)(name),
        };
        self.shows(page, list, &[name.to_string()])
    }

    /// Whether `v` holds the list, outside the data of a collection item: a render's reads of that
    /// are seen (see [`Reach::through_items`]).
    fn holds(&mut self, v: &Value, list: usize) -> bool {
        let here = match v {
            Value::Array(l) if at(l) == list => return true,
            Value::Array(l) => at(l),
            Value::Object(o) if Arc::as_ptr(o) as usize == list => return true,
            Value::Object(o) if traps::is_item_data(o) => return false,
            Value::Object(o) => Arc::as_ptr(o) as usize,
            Value::Refused(r) => return r.held().any(|x| self.holds(x, list)),
            // value-wildcard-ok: nothing else holds a list to follow.
            _ => return false,
        };
        if let Some(known) = self.inside.get(&(list, here)) {
            return *known;
        }
        let found = if let Value::Array(l) = v {
            l.iter().any(|x| self.holds(x, list))
        } else if let Value::Object(o) = v {
            o.values().any(|x| self.holds(x, list))
        } else {
            false
        };
        self.inside.insert((list, here), found);
        found
    }

    /// Whether the page read any of these from a collection item's data. They are looked for
    /// together, however many they are.
    pub fn shows_in_items(&mut self, page: &View<'_>, any: &Addresses) -> bool {
        if any.is_empty() {
            return false;
        }
        if page.through.all {
            return self.item_holds_any(any, None);
        }
        let mut names = page.through.names.iter();
        names.any(|k| self.item_holds_any(any, Some(k)))
    }

    fn item_holds_any(&mut self, any: &Addresses, key: Option<&str>) -> bool {
        let asked = (Arc::as_ptr(any) as usize, key.map(str::to_string));
        if let Some((_, known)) = self.any_in_items.get(&asked) {
            return *known;
        }
        crate::trace::looked(1);
        let mut without = HashSet::new();
        let found = item_data_any(&self.collections, key, &mut |v| {
            holds_any(v, any, &mut without)
        });
        self.any_in_items.insert(asked, (any.clone(), found));
        found
    }

    /// Whether a render that `read` this of the collection items' data had the list from there.
    fn through_items(&mut self, list: usize, read: &Reads) -> bool {
        if read.all {
            return self.item_holds(list, None);
        }
        read.names.iter().any(|k| self.item_holds(list, Some(k)))
    }

    /// Whether the data of any collection item holds the list under `key` (`None`: under any).
    fn item_holds(&mut self, list: usize, key: Option<&str>) -> bool {
        let asked = (list, key.map(str::to_string));
        if let Some(known) = self.in_items.get(&asked) {
            return *known;
        }
        let collections = self.collections.clone();
        let found = item_data_any(&collections, key, &mut |v| self.holds(v, list));
        self.in_items.insert(asked, found);
        found
    }
}

/// Whether `is` is true of a value in the data of a collection item, under `key` (`None`: any).
fn item_data_any(
    collections: &Names,
    key: Option<&str>,
    is: &mut dyn FnMut(&Value) -> bool,
) -> bool {
    let mut seen = HashSet::new();
    let lists = collections.values().filter_map(|c| {
        if let Value::Array(l) = c {
            Some(l)
        } else {
            None
        }
    });
    lists.flat_map(|items| items.iter()).any(|item| {
        let Value::Object(data) = item.get("data") else {
            return false;
        };
        if !seen.insert(Arc::as_ptr(&data) as usize) {
            return false;
        }
        let links = traps::links(&data);
        // What it links to is `undefined` in the data itself.
        let mut held = data.iter().chain(links.iter().flat_map(|l| l.iter()));
        held.any(|(k, v)| key.is_none_or(|key| key == k) && is(v))
    })
}

/// [`Reach::holds`] for any of `wanted`. `without` remembers what holds none.
fn holds_any(v: &Value, wanted: &HashSet<usize>, without: &mut HashSet<usize>) -> bool {
    let here = match v {
        Value::Array(l) => at(l),
        Value::Object(o) => Arc::as_ptr(o) as usize,
        Value::Refused(r) => return r.held().any(|x| holds_any(x, wanted, without)),
        // value-wildcard-ok: nothing else holds a list to follow.
        _ => return false,
    };
    if wanted.contains(&here) {
        return true;
    }
    if matches!(v, Value::Object(o) if traps::is_item_data(o)) || !without.insert(here) {
        return false;
    }
    // One that holds any ends the search, so what was looked in before holds none.
    if let Value::Array(l) = v {
        l.iter().any(|x| holds_any(x, wanted, without))
    } else if let Value::Object(o) = v {
        o.values().any(|x| holds_any(x, wanted, without))
    } else {
        false
    }
}

/// What is known of a list that was reordered.
struct Known {
    made: List,
    /// The collections it is; none for a list of a data file.
    names: Vec<String>,
}

pub(crate) struct Reorders<'a> {
    followed: Followed<'a>,
    /// Each list met, by every order it was in. Each of those is held here, so its address stays
    /// its own.
    known: HashMap<usize, (List, Arc<Known>)>,
    copies: Vec<(Orders, Names)>,
    pub reach: Reach,
}

/// What a page is, to [`Reorders::plan`].
pub(crate) struct Seen<'a> {
    pub view: View<'a>,
    pub made: &'a [Reorder],
    /// A JavaScript template, whose place among the others isn't known.
    pub unplaced: bool,
    /// 11ty starts its render, gives up and starts again: what it reorders, it may twice.
    pub twice: bool,
}

/// What a page's render gave, wherever it went.
#[derive(Clone, PartialEq)]
pub(crate) struct Given {
    pub content: Value,
    /// To the bundles.
    pub added: Added,
}

impl<'a> Reorders<'a> {
    pub fn new(followed: Followed<'a>) -> Reorders<'a> {
        Reorders {
            reach: Reach::new(followed.collections.clone()),
            followed,
            known: HashMap::new(),
            copies: Vec::new(),
        }
    }

    /// The list `r` reordered, when it is one all pages share and nothing else holds.
    fn known(&mut self, r: &Reorder) -> Option<Arc<Known>> {
        let known = match self.known.get(&at(&r.list)) {
            Some((_, k)) => k.clone(),
            None => {
                let names: Vec<String> = self
                    .followed
                    .collections
                    .iter()
                    .filter(|(_, v)| matches!(v, Value::Array(l) if Arc::ptr_eq(l, &r.list)))
                    .map(|(n, _)| n.clone())
                    .collect();
                if names.iter().any(|n| self.followed.held.contains(n)) {
                    return None;
                }
                if names.is_empty() {
                    traps::plain_data_key(&r.list)?;
                }
                let k = Arc::new(Known {
                    made: r.list.clone(),
                    names,
                });
                self.known.insert(at(&r.list), (r.list.clone(), k.clone()));
                k
            }
        };
        self.known
            .insert(at(&r.after), (r.after.clone(), known.clone()));
        Some(known)
    }

    /// The lists `made` left, starting from `orders`; `None` when a list isn't one to follow.
    pub fn after(&mut self, orders: &Orders, made: &[Reorder]) -> Option<Orders> {
        let mut orders = orders.clone();
        for r in made {
            let k = self.known(r)?;
            orders.set(&k.made, r.after.clone());
        }
        Some(orders)
    }

    /// What the layouts of `page` did, starting from `orders`; `None` when it can't be followed.
    /// (Which pages' layouts read a list of a data file isn't known.)
    pub fn layout_move(
        &mut self,
        page: usize,
        orders: &Orders,
        made: &[Reorder],
    ) -> Option<LayoutMove> {
        let left = self.after(orders, made)?;
        let mut lists = Vec::new();
        for r in made {
            let k = self.known(r)?;
            if k.names.is_empty() {
                return None;
            }
            lists.push((at(&k.made), k.names.clone()));
        }
        Some(LayoutMove {
            page,
            left,
            lists,
            unproven: false,
            rendered: None,
            function: made.first().and_then(|r| r.function.clone()),
        })
    }

    /// The list that `list` is an order of, as it was made.
    pub fn made(&self, list: &List) -> Option<List> {
        self.known.get(&at(list)).map(|(_, k)| k.made.clone())
    }

    /// The lists each page of `turns` (in 11ty's order) starts with, and the ones left at the
    /// end.
    fn plan(&mut self, turns: &[usize], pages: &[Seen<'_>]) -> (Vec<Orders>, Orders) {
        let mut now = Orders::default();
        let mut starts = vec![Orders::default(); pages.len()];
        for &i in turns {
            starts[i] = now.clone();
            if let Some(left) = self.after(&now, pages[i].made) {
                now = left;
            }
        }
        (starts, now)
    }

    /// Whether the site's code may have kept the list, in any order it was in.
    fn is_held(&self, k: &Arc<Known>) -> bool {
        self.known
            .iter()
            .any(|(list, (_, of))| Arc::ptr_eq(of, k) && traps::is_held_list(*list))
    }

    /// Whether a layout that `read` this of the collection items' data had a list from there that
    /// the pages left in another order.
    pub fn layout_through(&mut self, last: &Orders, read: &Reads) -> bool {
        last.0
            .iter()
            .any(|(list, _)| self.reach.through_items(*list, read))
    }

    /// Whether the lists a layout reordered are none the site's code may have kept.
    pub fn layout_move_holds(&self, m: &LayoutMove) -> bool {
        m.lists
            .iter()
            .all(|(list, _)| self.known.get(list).is_some_and(|(_, k)| !self.is_held(k)))
    }

    /// Whether a page that isn't `i` and has no known place may read a list `i` reordered.
    fn unplaced(&mut self, i: usize, pages: &[Seen<'_>]) -> bool {
        let made = pages[i].made;
        pages[i].unplaced
            || pages[i].twice
            || made.iter().any(|r| {
                let Some(k) = self.known(r) else { return true };
                pages
                    .iter()
                    .any(|p| p.unplaced && self.reach.shows(&p.view, at(&k.made), &k.names))
            })
    }

    /// Whether a page can tell `a` from `b`.
    fn tells(&mut self, page: &View<'_>, a: &Orders, b: &Orders) -> bool {
        let (known, reach) = (&self.known, &mut self.reach);
        a.0.iter().chain(&b.0).any(|(list, _)| {
            !a.agree(b, *list)
                && known
                    .get(list)
                    .is_none_or(|(_, k)| reach.shows(page, *list, &k.names))
        })
    }

    /// `data` with its lists in `orders`.
    pub fn data(&mut self, data: &Data, orders: &Orders) -> Data {
        let mut out = data.clone();
        for (key, v) in &mut out {
            if key == "collections" {
                if matches!(v, Value::Object(c) if Arc::ptr_eq(c, &self.followed.collections)) {
                    *v = Value::Object(self.names(orders));
                }
            } else if orders.0.iter().any(|(l, _)| self.reach.holds(v, *l))
                && let Some(new) = replaced(v, orders)
            {
                *v = new;
            }
        }
        out
    }

    fn names(&mut self, orders: &Orders) -> Names {
        let same = |o: &Orders| {
            o.0.len() == orders.0.len() && orders.0.iter().all(|(l, _)| o.agree(orders, *l))
        };
        if let Some((_, c)) = self.copies.iter().find(|(o, _)| same(o)) {
            return c.clone();
        }
        let copy: Names = Arc::new(
            self.followed
                .collections
                .iter()
                .map(|(n, v)| {
                    let now = match v {
                        Value::Array(l) => orders.get(at(l)).cloned().map(Value::Array),
                        // value-wildcard-ok: only the list of a collection is followed.
                        _ => None,
                    };
                    (n.clone(), now.unwrap_or_else(|| v.clone()))
                })
                .collect(),
        );
        for (n, v) in copy.iter() {
            if !matches!((v, self.followed.collections.get(n)), (Value::Array(a), Some(Value::Array(b))) if Arc::ptr_eq(a, b))
            {
                traps::add_collection_lists(n, std::slice::from_ref(v));
            }
        }
        (self.followed.guard)(&copy);
        self.copies.push((orders.clone(), copy.clone()));
        copy
    }
}

/// Collections a page's layouts reordered.
pub(crate) struct LayoutMove {
    pub page: usize,
    pub left: Orders,
    /// Where each one's list is, and its names.
    lists: Vec<(usize, Vec<String>)>,
    /// They aren't known to give the same where another layout left the lists as they do
    /// (`list.reverse()` doesn't).
    unproven: bool,
    /// Set where custom extensions' renders reordered them, each on lists of its own.
    pub rendered: Option<Rendered>,
    pub function: Option<String>,
}

/// The one render of a page's layouts, which is the one 11ty makes. The page is not rendered again to
/// see whether it gives the same from the order it left: that would run the site's code once more
/// than 11ty does. The replay check finds out, in a Node of its own
/// ([`brrrty_js::runtime::JsRuntime::verify_with`]).
pub(crate) struct Rendered {
    /// [`brrrty_js::functions::Unit::id`].
    pub unit: u64,
    /// By layout, innermost first.
    pub layouts: Vec<LayoutReads>,
}

impl LayoutMove {
    /// Whether several of the page's own layouts can show a list they reordered: the outer ones were
    /// given it as it was before the inner ones. `page` is what all of them read.
    fn shows_own(&self, page: &View<'_>, reach: &mut Reach) -> bool {
        let Some(r) = &self.rendered else {
            return false;
        };
        self.lists.iter().any(|(list, names)| {
            let shows = r.layouts.iter().filter(|l| {
                let reads = |n: &str| l.reads.reads(n);
                let view = View {
                    reads: &reads,
                    ..*page
                };
                reach.shows(&view, *list, names)
            });
            shows.count() > 1
        })
    }

    /// Whether every layout of the page that can show a list they reordered is one the replay check
    /// can give another order.
    fn provable(&self, page: &View<'_>, reach: &mut Reach) -> bool {
        let Some(r) = &self.rendered else {
            return true;
        };
        r.layouts.iter().filter(|l| !l.own_lists).all(|l| {
            let reads = |n: &str| l.reads.reads(n);
            let view = View {
                reads: &reads,
                ..*page
            };
            !self
                .lists
                .iter()
                .any(|(list, names)| reach.shows(&view, *list, names))
        })
    }

    fn shares(&self, other: &LayoutMove) -> bool {
        self.page != other.page
            && self
                .lists
                .iter()
                .any(|(l, _)| other.lists.iter().any(|(o, _)| o == l))
    }

    /// The first of these collections that the layouts of another `page` can show and don't leave
    /// in the same order; `own` is what they reorder.
    pub fn differs(
        &self,
        own: Option<&LayoutMove>,
        page: &View<'_>,
        reach: &mut Reach,
    ) -> Option<&str> {
        let same = |l: &(usize, Vec<String>)| {
            !self.unproven
                && own.is_some_and(|o| {
                    !o.unproven && o.lists.contains(l) && o.left.agree(&self.left, l.0)
                })
        };
        self.lists
            .iter()
            .find(|l| !same(l) && reach.shows(page, l.0, &l.1))
            .and_then(|(_, n)| n.first())
            .map(String::as_str)
    }
}

/// Settles which of `moves` give the same from the order they leave, where that matters. Where custom
/// extensions' layouts of several pages reorder one list, none does: 11ty runs them side by side, so
/// one that waits may see another reorder the list halfway, which no replay shows. `view` is
/// what a page's layouts read, and `verify` runs the replay check, as
/// [`brrrty_js::runtime::JsRuntime::verify_with`] does. Gives the pages whose own outer layouts may
/// show a list as it was before their inner ones reordered it.
pub(crate) fn prove<'v>(
    moves: &mut [LayoutMove],
    view: impl Fn(usize) -> Option<View<'v>>,
    reach: &mut Reach,
    verify: impl FnOnce(&[u64]) -> Vec<u64>,
) -> Vec<usize> {
    let mut ask = Vec::new();
    let mut own = Vec::new();
    for i in 0..moves.len() {
        let m = &moves[i];
        let (Some(r), Some(page)) = (&m.rendered, view(m.page)) else {
            continue;
        };
        let shows_own = m.shows_own(&page, reach);
        let shared = moves.iter().any(|o| m.shares(o));
        if !shows_own && !shared {
            continue;
        }
        if shows_own {
            own.push(m.page);
        }
        let provable = m.provable(&page, reach);
        if provable {
            // Refused or not: what it leaves in the site's code reaches other pages.
            ask.push(r.unit);
        }
        moves[i].unproven = shared || !provable;
    }
    let other = verify(&ask);
    for m in moves.iter_mut() {
        m.unproven |= m.rendered.as_ref().is_some_and(|r| other.contains(&r.unit));
    }
    own.retain(|p| moves.iter().any(|m| m.page == *p && m.unproven));
    own
}

/// `v` with the lists in it in `orders`, if it holds any of them where [`Reach::holds`] finds them.
fn replaced(v: &Value, orders: &Orders) -> Option<Value> {
    match v {
        Value::Array(l) => {
            if let Some(now) = orders.get(at(l)) {
                return Some(Value::Array(now.clone()));
            }
            let mut out: Option<Vec<Value>> = None;
            for (i, x) in l.iter().enumerate() {
                if let Some(new) = replaced(x, orders) {
                    out.get_or_insert_with(|| l.to_vec())[i] = new;
                }
            }
            out.map(|l| Value::Array(Arc::new(l)))
        }
        Value::Refused(r) => r.replace_held(|x| replaced(x, orders)).map(Value::Refused),
        Value::Object(o) if !traps::is_item_data(o) => {
            let mut out: Option<IndexMap<String, Value>> = None;
            for (i, x) in o.values().enumerate() {
                if let Some(new) = replaced(x, orders)
                    && let Some((_, slot)) =
                        out.get_or_insert_with(|| (**o).clone()).get_index_mut(i)
                {
                    *slot = new;
                }
            }
            out.map(|o| Value::Object(Arc::new(o)))
        }
        // An item's data keeps the order a list was made in.
        // value-wildcard-ok: nothing else holds a list to follow.
        _ => None,
    }
}

/// Where the renders are: see [`Turns::next`].
enum Stage {
    /// Each page is given the lists the ones before it left.
    Settling,
    /// Each page that reordered a list is rendered from the order it left: what it gave before.
    Checking(Vec<(usize, Option<Given>)>),
    Done,
}

/// The content renders of all pages, in rounds.
pub(crate) struct Turns<'a> {
    pub reorders: Reorders<'a>,
    stage: Stage,
    rounds: usize,
    /// The lists each page starts with.
    starts: Vec<Orders>,
    /// Its data with those, when they aren't as made.
    data: Vec<Option<Data>>,
    /// Pages whose reorders are refused.
    refused: Vec<bool>,
    /// The lists once every page's content is rendered: what the layouts are given.
    pub last: Orders,
    /// The pages that read a list through a collection item's data, whose reorder is refused for
    /// that: they show it in the order it was made in. With what the function is called.
    pub stale: Vec<(usize, Option<String>)>,
}

impl<'a> Turns<'a> {
    pub fn new(followed: Followed<'a>, pages: usize) -> Turns<'a> {
        Turns {
            reorders: Reorders::new(followed),
            stage: Stage::Settling,
            rounds: 0,
            starts: vec![Orders::default(); pages],
            data: vec![None; pages],
            refused: vec![false; pages],
            last: Orders::default(),
            stale: Vec::new(),
        }
    }

    /// Whether what page `i` did to a list can't be followed for how else the list is reached: the
    /// site's code may have kept it, or a page read it through a collection item's data.
    fn reached(&mut self, i: usize, pages: &[Seen<'_>]) -> bool {
        let mut reached = false;
        for r in pages[i].made {
            let Some(k) = self.reorders.known(r) else {
                continue;
            };
            reached |= self.reorders.is_held(&k);
            for (j, p) in pages.iter().enumerate() {
                if self
                    .reorders
                    .reach
                    .through_items(at(&k.made), p.view.through)
                {
                    reached = true;
                    self.stale.push((j, r.function.clone()));
                }
            }
        }
        reached
    }

    /// Page `i`'s data, when it isn't its own.
    pub fn data(&self, i: usize) -> Option<&Data> {
        self.data[i].as_ref()
    }

    /// Whether every page was rendered before.
    pub fn again(&self) -> bool {
        self.rounds > 0
    }

    pub fn follows(&self, i: usize) -> bool {
        !self.refused[i]
    }

    fn start(&mut self, i: usize, orders: Orders, own: &Data) {
        self.data[i] = (!orders.is_empty()).then(|| self.reorders.data(own, &orders));
        self.starts[i] = orders;
    }

    /// After a round: the pages to render again, none when all are as 11ty has them. `turns` is
    /// the pages in 11ty's order, and `given` what a page gave.
    pub fn next(
        &mut self,
        turns: &[usize],
        pages: &[Seen<'_>],
        given: &dyn Fn(usize) -> Option<Given>,
    ) -> Vec<usize> {
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Done => Vec::new(),
            Stage::Settling => {
                let changers: Vec<usize> = (0..pages.len())
                    .filter(|&i| !pages[i].made.is_empty())
                    .collect();
                if changers.is_empty() && self.starts.iter().all(Orders::is_empty) {
                    return Vec::new();
                }
                self.rounds += 1;
                if self.rounds > MAX_ROUNDS {
                    return self.refuse(&changers, pages);
                }
                let (starts, last) = self.reorders.plan(turns, pages);
                self.last = last;
                let mut again = Vec::new();
                for (i, start) in starts.into_iter().enumerate() {
                    if self.reorders.tells(&pages[i].view, &self.starts[i], &start) {
                        again.push(i);
                    }
                    self.start(i, start, pages[i].view.data);
                }
                if !again.is_empty() {
                    self.stage = Stage::Settling;
                    return again;
                }
                let bad: Vec<usize> = changers
                    .iter()
                    .copied()
                    .filter(|&i| {
                        self.reached(i, pages)
                            || self.reorders.unplaced(i, pages)
                            || self
                                .reorders
                                .after(&self.starts[i], pages[i].made)
                                .is_none()
                            || given(i).is_none()
                    })
                    .collect();
                if !bad.is_empty() {
                    return self.refuse(&bad, pages);
                }
                let mut before = Vec::new();
                // A render whose lists are its own showed each as it was at that moment.
                for i in changers {
                    if pages[i].made.iter().all(|r| r.by_render) {
                        continue;
                    }
                    before.push((i, given(i)));
                    if let Some(left) = self.reorders.after(&self.starts[i], pages[i].made) {
                        self.start(i, left, pages[i].view.data);
                    }
                }
                let again = before.iter().map(|(i, _)| *i).collect();
                self.stage = Stage::Checking(before);
                again
            }
            Stage::Checking(before) => {
                let bad: Vec<usize> = before
                    .into_iter()
                    .filter(|(i, was)| !pages[*i].made.is_empty() || given(*i) != *was)
                    .map(|(i, _)| i)
                    .collect();
                if bad.is_empty() {
                    return Vec::new();
                }
                self.refuse(&bad, pages)
            }
        }
    }

    /// Refuse the reorders of `bad`, and start over with the lists as they were made.
    fn refuse(&mut self, bad: &[usize], pages: &[Seen<'_>]) -> Vec<usize> {
        for &i in bad {
            self.refused[i] = true;
        }
        self.stage = Stage::Settling;
        self.last = Orders::default();
        let again: Vec<usize> = (0..pages.len())
            .filter(|&i| !self.starts[i].is_empty() || bad.contains(&i))
            .collect();
        for &i in &again {
            self.start(i, Orders::default(), pages[i].view.data);
        }
        again
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_reordered_wherever_the_data_holds_it() {
        let list: List = Arc::new(vec![Value::Number(2.0), Value::Number(1.0)]);
        let now: List = Arc::new(vec![Value::Number(1.0), Value::Number(2.0)]);
        let mut orders = Orders::default();
        orders.set(&list, now.clone());
        let mut o = IndexMap::new();
        o.insert("other".to_string(), Value::Bool(true));
        o.insert("l".to_string(), Value::Array(list.clone()));
        let v = Value::Array(Arc::new(vec![Value::Object(Arc::new(o))]));
        let Some(Value::Array(out)) = replaced(&v, &orders) else {
            panic!("not replaced");
        };
        let Value::Object(o) = &out[0] else {
            panic!("not an object");
        };
        assert_eq!(o.get("other"), Some(&Value::Bool(true)));
        assert!(matches!(o.get("l"), Some(Value::Array(l)) if Arc::ptr_eq(l, &now)));
        // Back in the order it was made in, it is no change.
        orders.set(&list, Arc::new(list.to_vec()));
        assert!(orders.is_empty());
        assert!(replaced(&v, &orders).is_none());
    }
}
