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
//! give the same and reorder nothing. A page this can't be said of is refused, as is a reorder
//! of a list that the site's code may hold itself, or that a JavaScript template may read, whose
//! place among the pages isn't known.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{self, Reorder};
use indexmap::IndexMap;

use crate::frontmatter::Data;

type List = Arc<Vec<Value>>;
type Names = Arc<IndexMap<String, Value>>;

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
    /// Gives the site's own templates and code ([`texts`]).
    pub texts: &'a (dyn Fn() -> Vec<PathBuf> + Sync),
}

/// The site's files that may read a collection item's data: its templates, wherever they are in the
/// folder `root` but for `out`, and of its code (`loaded`) what the build loaded.
pub(crate) fn texts(
    root: &Path,
    out: &Path,
    custom: &[String],
    loaded: Vec<PathBuf>,
) -> Vec<PathBuf> {
    const TEMPLATES: [&str; 5] = ["njk", "liquid", "html", "md", "webc"];
    const CODE: [&str; 6] = ["js", "cjs", "mjs", "ts", "jsx", "tsx"];
    let of = |path: &Path, exts: &[&str]| {
        path.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| exts.contains(&x))
    };
    let from = out.to_path_buf();
    let mut found: Vec<PathBuf> = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .filter_entry(move |e| {
            e.file_name() != "node_modules" && e.file_name() != ".git" && e.path() != from
        })
        .build()
        .filter_map(Result::ok)
        .map(ignore::DirEntry::into_path)
        .filter(|p| {
            let name = p.to_string_lossy();
            of(p, &TEMPLATES) || custom.iter().any(|c| name.ends_with(&format!(".{c}")))
        })
        .collect();
    found.extend(
        loaded
            .into_iter()
            .filter(|p| of(p, &CODE) && !p.components().any(|c| c.as_os_str() == "node_modules"))
            .map(|p| root.join(p)),
    );
    found
}

/// Whether one of `texts` reads the key `key` of something's `data`, as `item.data.key` does. The
/// data of the collection items keeps a data file's list in the order it was made in, whatever the
/// pages' own data has, so such a list isn't followed.
fn read_through_items(texts: &[PathBuf], key: &str) -> bool {
    texts
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .any(|text| reads_key_of_data(&text, key))
}

/// Whether `text` has `data.key`, `data?.key`, `data["key"]` or the like, also after `["data"]`.
fn reads_key_of_data(text: &str, key: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices("data").any(|(i, d)| {
        if text[..i].ends_with(word) {
            return false;
        }
        let rest = text[i + d.len()..].trim_start_matches(['"', '\'', '`', ']', ' ', '?', '\n']);
        let rest = rest.trim_start_matches(['.', '[', '"', '\'', '`', ' ', '\n']);
        rest.strip_prefix(key)
            .is_some_and(|after| !after.starts_with(word))
    })
}

/// What is known of a list that was reordered.
struct Known {
    made: List,
    /// The collections it is; none for a list of a data file.
    names: Vec<String>,
}

pub(crate) struct Reorders<'a> {
    followed: Followed<'a>,
    /// Each list met, by every order it was in.
    known: HashMap<usize, Arc<Known>>,
    copies: Vec<(Orders, Names)>,
    /// What [`read_through_items`] said, by key.
    through_items: HashMap<String, bool>,
}

/// What a page is, to [`Reorders::plan`].
pub(crate) struct Seen<'a> {
    pub data: &'a Data,
    /// The page may show the collection, or its render doesn't say.
    pub reads: &'a dyn Fn(&str) -> bool,
    pub made: &'a [Reorder],
    /// A JavaScript template, whose place among the others isn't known.
    pub unplaced: bool,
    /// 11ty starts its render, gives up and starts again: what it reorders, it may twice.
    pub twice: bool,
}

impl<'a> Reorders<'a> {
    pub fn new(followed: Followed<'a>) -> Reorders<'a> {
        Reorders {
            followed,
            known: HashMap::new(),
            copies: Vec::new(),
            through_items: HashMap::new(),
        }
    }

    /// The list `r` reordered, when it is one all pages share and nothing else holds.
    fn known(&mut self, r: &Reorder) -> Option<Arc<Known>> {
        let known = match self.known.get(&at(&r.list)) {
            Some(k) => k.clone(),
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
                    let key = traps::plain_data_key(&r.list)?;
                    let texts = self.followed.texts;
                    let through = self
                        .through_items
                        .entry(key)
                        .or_insert_with_key(|key| read_through_items(&texts(), key));
                    if *through {
                        return None;
                    }
                }
                let k = Arc::new(Known {
                    made: r.list.clone(),
                    names,
                });
                self.known.insert(at(&r.list), k.clone());
                k
            }
        };
        self.known.insert(at(&r.after), known.clone());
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
            lists.extend(k.names.iter().map(|n| (at(&k.made), n.clone())));
        }
        Some(LayoutMove {
            page,
            left,
            lists,
            function: made.first().and_then(|r| r.function.clone()),
        })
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

    /// Whether a page that isn't `i` and has no known place may read a list `i` reordered.
    fn unplaced(&mut self, i: usize, pages: &[Seen<'_>]) -> bool {
        let made = pages[i].made;
        pages[i].unplaced
            || pages[i].twice
            || made.iter().any(|r| {
                let Some(k) = self.known(r) else { return true };
                pages.iter().any(|p| {
                    p.unplaced && (k.names.is_empty() || k.names.iter().any(|n| (p.reads)(n)))
                })
            })
    }

    /// Whether a page with `data` that `reads` can tell `a` from `b`.
    fn shows(&self, reads: &dyn Fn(&str) -> bool, a: &Orders, b: &Orders) -> bool {
        a.0.iter().chain(&b.0).any(|(list, _)| {
            !a.agree(b, *list)
                && self
                    .known
                    .get(list)
                    .is_none_or(|k| k.names.is_empty() || k.names.iter().any(|n| reads(n)))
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
            } else if let Some(new) = replaced(v, orders, 0) {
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
                    (
                        n.clone(),
                        replaced(v, orders, MAX_DEPTH).unwrap_or(v.clone()),
                    )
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
    /// Each by where its list is, and its name.
    lists: Vec<(usize, String)>,
    pub function: Option<String>,
}

impl LayoutMove {
    /// The first of these collections that the layouts of another page `reads` and don't leave in
    /// the same order; `own` is what they reorder.
    pub fn differs(&self, own: Option<&LayoutMove>, reads: &dyn Fn(&str) -> bool) -> Option<&str> {
        let same = |l: &(usize, String)| {
            own.is_some_and(|o| o.lists.contains(l) && o.left.agree(&self.left, l.0))
        };
        self.lists
            .iter()
            .find(|l| reads(&l.1) && !same(l))
            .map(|(_, n)| n.as_str())
    }
}

/// How deep in a page's data a list is looked for.
const MAX_DEPTH: usize = 32;

/// `v` with the lists in it in `orders`, if it holds any of them. At [`MAX_DEPTH`], only `v` itself.
fn replaced(v: &Value, orders: &Orders, depth: usize) -> Option<Value> {
    match v {
        Value::Array(l) => {
            if let Some(now) = orders.get(at(l)) {
                return Some(Value::Array(now.clone()));
            }
            if depth >= MAX_DEPTH {
                return None;
            }
            let mut out: Option<Vec<Value>> = None;
            for (i, x) in l.iter().enumerate() {
                if let Some(new) = replaced(x, orders, depth + 1) {
                    out.get_or_insert_with(|| l.to_vec())[i] = new;
                }
            }
            out.map(|l| Value::Array(Arc::new(l)))
        }
        Value::Object(o) if depth < MAX_DEPTH => {
            let mut out: Option<IndexMap<String, Value>> = None;
            for (i, x) in o.values().enumerate() {
                if let Some(new) = replaced(x, orders, depth + 1)
                    && let Some((_, slot)) =
                        out.get_or_insert_with(|| (**o).clone()).get_index_mut(i)
                {
                    *slot = new;
                }
            }
            out.map(|o| Value::Object(Arc::new(o)))
        }
        // value-wildcard-ok: only lists and objects from a JSON file hold a list to follow.
        _ => None,
    }
}

/// Where the renders are: see [`Turns::next`].
enum Stage {
    /// Each page is given the lists the ones before it left.
    Settling,
    /// Each page that reordered a list is rendered from the order it left: what it gave before.
    Checking(Vec<(usize, Option<Value>)>),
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
        }
    }

    /// Page `i`'s data, when it isn't its own.
    pub fn data(&self, i: usize) -> Option<&Data> {
        self.data[i].as_ref()
    }

    pub fn follows(&self, i: usize) -> bool {
        !self.refused[i]
    }

    fn start(&mut self, i: usize, orders: Orders, own: &Data) {
        self.data[i] = (!orders.is_empty()).then(|| self.reorders.data(own, &orders));
        self.starts[i] = orders;
    }

    /// After a round: the pages to render again, none when all are as 11ty has them. `turns` is
    /// the pages in 11ty's order, and `content` what a page gave.
    pub fn next(
        &mut self,
        turns: &[usize],
        pages: &[Seen<'_>],
        content: &dyn Fn(usize) -> Option<Value>,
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
                    if self.reorders.shows(pages[i].reads, &self.starts[i], &start) {
                        again.push(i);
                    }
                    self.start(i, start, pages[i].data);
                }
                if !again.is_empty() {
                    self.stage = Stage::Settling;
                    return again;
                }
                let bad: Vec<usize> = changers
                    .iter()
                    .copied()
                    .filter(|&i| {
                        self.reorders.unplaced(i, pages)
                            || self
                                .reorders
                                .after(&self.starts[i], pages[i].made)
                                .is_none()
                            || content(i).is_none()
                    })
                    .collect();
                if !bad.is_empty() {
                    return self.refuse(&bad, pages);
                }
                let mut before = Vec::new();
                for i in changers {
                    before.push((i, content(i)));
                    if let Some(left) = self.reorders.after(&self.starts[i], pages[i].made) {
                        self.start(i, left, pages[i].data);
                    }
                }
                let again = before.iter().map(|(i, _)| *i).collect();
                self.stage = Stage::Checking(before);
                again
            }
            Stage::Checking(before) => {
                let bad: Vec<usize> = before
                    .into_iter()
                    .filter(|(i, was)| !pages[*i].made.is_empty() || content(*i) != *was)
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
            self.start(i, Orders::default(), pages[i].data);
        }
        again
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_of_a_key_of_data_is_found() {
        for text in [
            "{{ p.data.nums.list }}",
            "p.data?.nums",
            "p.data[\"nums\"]",
            "p['data']['nums']",
            "p.data?.[`nums`]",
        ] {
            assert!(reads_key_of_data(text, "nums"), "{text}");
        }
        for text in [
            "{{ nums.list }}",
            "p.data.numbers",
            "metadata.nums",
            "data.x.nums",
        ] {
            assert!(!reads_key_of_data(text, "nums"), "{text}");
        }
    }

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
        let Some(Value::Array(out)) = replaced(&v, &orders, 0) else {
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
        assert!(replaced(&v, &orders, 0).is_none());
    }
}
