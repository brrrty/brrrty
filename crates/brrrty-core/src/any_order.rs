//! Pages that come out the same whatever the order of the names in
//! `collections`.
//!
//! On some sites 11ty's order of those names changes from build to build
//! (see `build.rs`, `order_unknown`). A page that lists them may still be
//! the same every time: it sorts them, counts them, or is one of the pages
//! a template makes per name and doesn't show its neighbours. So a page
//! that asks for the order is rendered once in each of several orders, and
//! is refused only when the results differ.
//!
//! When the template that makes a page per name keeps them in the
//! collections, the order also shows in the lists that hold them (`all`, its
//! tags). Each of the orders then has those pages in its own places in them,
//! and a page that reads one of those lists is tried the same way.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{ORDER_PREFIX, Outcome, Reads, object_id};
use indexmap::IndexMap;

use crate::frontmatter::Data;
use crate::problem::Problem;
use crate::render::{Job, Output};

/// `list` in the orders a page is tried in, the first being its own.
///
/// Which entries a template keeps isn't known (it may map or slice them), so
/// these must do for any of them. The list is halved again and again, and
/// each order swaps the halves on one more level, from the pairs up to the
/// whole list (its reverse). Whichever entries are kept, each then changes
/// its place among them. To keep it, an entry would need as many of the
/// others before it after a level is swapped as it had, but the others it
/// parts from on that level are all on one side of it, and swap to the other.
/// By the same count, no slice of the kept ones holds the same entries in
/// every order, unless it holds them all.
///
/// The halves themselves stay together in all of these, so two more orders
/// deal the list out in two piles and in three. Those are a sample: entries
/// kept from a long list may still be paired up the same way every time (see
/// [`same_group`]).
pub(crate) fn orders<T: Clone>(list: &[T]) -> Vec<Vec<T>> {
    let len = list.len();
    let size = len.next_power_of_two();
    let mut tried: Vec<Vec<usize>> = (0..=size.trailing_zeros())
        .map(|level| {
            let swapped = (1usize << level) - 1;
            (0..size)
                .map(|i| i ^ swapped)
                .filter(|i| *i < len)
                .collect()
        })
        .collect();
    let pile = |from: usize, of: usize| (from..len).step_by(of);
    for dealt in [
        pile(1, 2).chain(pile(0, 2)).collect::<Vec<_>>(),
        pile(1, 3).chain(pile(2, 3)).chain(pile(0, 3)).collect(),
    ] {
        if !tried.contains(&dealt) {
            tried.push(dealt);
        }
    }
    tried
        .into_iter()
        .map(|order| order.into_iter().map(|i| list[i].clone()).collect())
        .collect()
}

/// `collections` with its names in each of the orders.
pub(crate) fn reordered(c: &IndexMap<String, Value>) -> Vec<Arc<IndexMap<String, Value>>> {
    let entries: Vec<(&String, &Value)> = c.iter().collect();
    orders(&entries)
        .into_iter()
        .map(|o| Arc::new(o.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
        .collect()
}

/// What a page of a template that paginates the names has in one order.
#[derive(Clone)]
pub(crate) struct PagePlace {
    /// Which of the template's pages it is: the first is 0.
    at: usize,
    pagination: Value,
    /// The `page` of the template's first page.
    first: Value,
}

/// One entry per order.
pub(crate) type Places = Vec<PagePlace>;

/// A page a template made, as [`match_pages`] compares it.
pub(crate) struct Made<'a> {
    pub output: Option<&'a Path>,
    pub data: &'a Data,
}

/// The place of each page of `runs[0]` in every order, where each run holds
/// the template's pages made in one order. `None` when the runs don't make
/// the same pages, but for their `pagination`.
pub(crate) fn match_pages(runs: &[Vec<Made<'_>>]) -> Option<Vec<Places>> {
    let base = runs.first()?;
    let mut places: Vec<Places> = base.iter().map(|_| Vec::new()).collect();
    for run in runs {
        let by_output: HashMap<PathBuf, (usize, &Made<'_>)> = run
            .iter()
            .enumerate()
            .filter_map(|(at, m)| Some((m.output?.to_path_buf(), (at, m))))
            .collect();
        if run.len() != base.len() || by_output.len() != run.len() {
            return None;
        }
        let first = run
            .first()
            .and_then(|m| m.data.get("page"))
            .cloned()
            .unwrap_or(Value::Undefined);
        for (page, places) in base.iter().zip(&mut places) {
            let &(at, twin) = by_output.get(page.output?)?;
            if !same_but_pagination(page.data, twin.data)
                || base.len() > 1 && !same_group(page.data, twin.data)
            {
                return None;
            }
            places.push(PagePlace {
                at,
                pagination: twin.data.get("pagination")?.clone(),
                first: first.clone(),
            });
        }
    }
    Some(places)
}

/// Whether the page's `pagination` is another one in another order.
pub(crate) fn pagination_varies(places: &Places) -> bool {
    places
        .windows(2)
        .any(|w| !same(&w[0].pagination, &w[1].pagination))
}

/// A page one of those templates made that has a collection item.
pub(crate) struct Kept<'a> {
    pub item: &'a Value,
    pub places: &'a Places,
}

/// `variants`, the collections in each order of the names, with the pages of
/// each of `templates` in that order's places in the lists under `held`. A
/// list has as many of them as before: all, or only the first.
pub(crate) fn rearrange(
    variants: &mut Vec<Arc<IndexMap<String, Value>>>,
    held: &BTreeSet<String>,
    templates: &[Vec<Kept<'_>>],
) {
    let orders = templates
        .iter()
        .flatten()
        .map(|k| k.places.len())
        .chain([variants.len()])
        .max()
        .unwrap_or(0);
    *variants = variants.iter().cycle().take(orders).cloned().collect();
    let id = |v: &Value| match v {
        Value::Object(o) => Some(object_id(o)),
        // value-wildcard-ok: only an object can be a collection item
        _ => None,
    };
    for (n, variant) in variants.iter_mut().enumerate() {
        let collections = Arc::make_mut(variant);
        for pages in templates {
            let mut in_order: Vec<(usize, &Kept<'_>)> = pages
                .iter()
                .filter_map(|k| Some((k.places.iter().cycle().nth(n)?.at, k)))
                .collect();
            in_order.sort_by_key(|(at, _)| *at);
            let ids: HashSet<usize> = pages.iter().filter_map(|k| id(k.item)).collect();
            let theirs = |v: &Value| id(v).is_some_and(|i| ids.contains(&i));
            for name in held {
                let Some(Value::Array(list)) = collections.get_mut(name) else {
                    continue;
                };
                if !list.iter().any(theirs) {
                    continue;
                }
                let mut next = in_order.iter();
                for slot in Arc::make_mut(list) {
                    if theirs(slot)
                        && let Some((_, k)) = next.next()
                    {
                        *slot = k.item.clone();
                    }
                }
            }
        }
    }
}

/// Whether two pages that hold several items hold the same ones, in the same
/// order. Which names share a page follows their order, and a page that sorts
/// its own would hide that where the orders tried happen to keep them
/// together.
fn same_group(a: &Data, b: &Data) -> bool {
    fn items(d: &Data) -> &[Value] {
        if let Some(Value::Object(p)) = d.get("pagination")
            && let Some(Value::Array(items)) = p.get("items")
        {
            return items;
        }
        &[]
    }
    let (x, y) = (items(a), items(b));
    x.len() < 2 && y.len() < 2 || x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
}

/// Whether the template's first page is another one in another order.
pub(crate) fn first_varies(places: &Places) -> bool {
    places.windows(2).any(|w| !same(&w[0].first, &w[1].first))
}

fn same_but_pagination(a: &Data, b: &Data) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|((k, x), (l, y))| k == l && (k == "pagination" || same(x, y)))
}

/// Equal values. Pages share most of their data, which is then not walked.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            Arc::ptr_eq(x, y)
                || x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            Arc::ptr_eq(x, y)
                || x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|((k, p), (l, q))| k == l && same(p, q))
        }
        // value-wildcard-ok: any other two values are compared whole
        _ => a == b,
    }
}

/// The orders a build tries its pages in.
pub(crate) struct Names {
    /// Why the order isn't known, as the refusals word it.
    pub why: String,
    /// `collections` in each order, when the build has them.
    pub collections: Option<Vec<Arc<IndexMap<String, Value>>>>,
    /// The collections that hold pages made from the names, so their order
    /// follows the names'.
    pub held: BTreeSet<String>,
}

impl Names {
    /// Whether a render that read `reads` may show the order in one of those.
    pub fn shows(&self, reads: &Reads) -> bool {
        self.held.iter().any(|n| reads.reads(n))
    }
}

/// One render of a page's content or layouts.
pub(crate) struct Attempt<T> {
    pub result: Result<Output, (Problem, BTreeSet<String>)>,
    /// The collection items whose content it read.
    pub reads: Vec<(usize, Outcome)>,
    /// It read a collection that holds pages made from the names.
    pub held: bool,
    pub more: T,
}

impl<T> Attempt<T> {
    fn asks_order(&self, why: &str) -> bool {
        let named = |u: &BTreeSet<String>| {
            u.iter()
                .any(|n| n.starts_with(ORDER_PREFIX) || n.contains(why))
        };
        match &self.result {
            Ok(o) => named(&o.undefined),
            Err((p, undefined)) => p.message.contains(why) || named(undefined),
        }
    }
}

/// Render `job` with `attempt`. When the page depends on the names' order
/// (it lists them, or has `places`), it is rendered in every order, and
/// refused when that shows.
pub(crate) fn render<T>(
    names: Option<&Names>,
    job: &Job<'_>,
    places: Option<&Places>,
    attempt: impl Fn(&Job<'_>) -> Attempt<T>,
) -> Attempt<T> {
    let Some(names) = names else {
        return attempt(job);
    };
    let mut refusal = None;
    if places.is_none() {
        let first = attempt(job);
        if !first.held && !first.asks_order(&names.why) {
            return first;
        }
        refusal = Some(first);
    }
    // They may print the time, which isn't what the tries are to show.
    let _clock = brrrty_js::clock::StopGuard::now();
    let mut kept: Option<Attempt<T>> = None;
    let listed = names.collections.as_deref().unwrap_or_default();
    // The pages may have been made before the last names were known, so in
    // fewer orders than there are now.
    let tries = listed.len().max(places.map_or(0, Vec::len));
    for n in 0..tries {
        let mut data = job.data.clone();
        if let (Some(c), Some(names)) = (data.get_mut("collections"), listed.iter().cycle().nth(n))
        {
            *c = Value::Object(names.clone());
        }
        let place = places.and_then(|p| p.iter().cycle().nth(n));
        if let Some(place) = place {
            data.insert("pagination".to_string(), place.pagination.clone());
        }
        let tried = attempt(&Job {
            data: &data,
            first: place.map(|p| &p.first).or(job.first),
            ..*job
        });
        // It waits for other pages' content, or fails whatever the order.
        if tried.result.is_err() || tried.reads.iter().any(|(_, o)| *o == Outcome::Pending) {
            return tried;
        }
        match &kept {
            None => kept = Some(tried),
            Some(k) if same_output(k, &tried) => {}
            Some(_) => {
                return refusal.or(kept).map_or(tried, |r| refuse(r, &names.why));
            }
        }
    }
    kept.or(refusal).unwrap_or_else(|| attempt(job))
}

fn same_output<T>(a: &Attempt<T>, b: &Attempt<T>) -> bool {
    match (&a.result, &b.result) {
        (Ok(a), Ok(b)) => {
            a.html == b.html
                && a.undefined == b.undefined
                && a.reversed == b.reversed
                && a.buffer == b.buffer
                && match (&a.js, &b.js) {
                    (None, None) => true,
                    (Some(x), Some(y)) => same(x, y),
                    _ => false,
                }
        }
        _ => false,
    }
}

/// `a`, refused for the order unless it is already.
fn refuse<T>(mut a: Attempt<T>, why: &str) -> Attempt<T> {
    if !a.asks_order(why)
        && let Ok(o) = &mut a.result
    {
        o.undefined.insert(format!(
            "{ORDER_PREFIX}shows the order of the pages made from the names in `collections` (in a collection that holds them, like `collections.all`, or through `pagination.pageNumber` or `pagination.href.next`), {why}"
        ));
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_moves_and_every_two_swap() {
        for n in 2..9 {
            let list: Vec<usize> = (0..n).collect();
            let tried = orders(&list);
            for x in 0..n {
                let at: Vec<usize> = tried
                    .iter()
                    .map(|o| o.iter().position(|y| *y == x).unwrap())
                    .collect();
                assert!(at.iter().any(|p| *p != at[0]), "{x} of {n}: {at:?}");
                for y in x + 1..n {
                    let before = |o: &Vec<usize>| {
                        o.iter().position(|v| *v == x) < o.iter().position(|v| *v == y)
                    };
                    assert!(tried.iter().any(before) && !tried.iter().all(before));
                }
            }
        }
    }

    /// What a template keeps of the names isn't known (it may map them), so
    /// the orders of all the names must do for any it keeps.
    #[test]
    fn a_kept_name_moves_among_the_kept_ones_whichever_are_kept() {
        for n in 2..11usize {
            let list: Vec<usize> = (0..n).collect();
            let tried = orders(&list);
            for kept in 0u32..1 << n {
                let ranked: Vec<Vec<usize>> = tried
                    .iter()
                    .map(|o| o.iter().copied().filter(|x| kept >> x & 1 == 1).collect())
                    .collect();
                let len = ranked[0].len();
                if len < 2 {
                    continue;
                }
                for place in 0..len {
                    let x = ranked[0][place];
                    assert!(
                        ranked.iter().any(|o| o[place] != x),
                        "{x} of {n} keeps its place among {:?}",
                        ranked[0]
                    );
                }
                // A slice of them isn't the same ones every time.
                for from in 0..len {
                    for to in from + 1..=len {
                        let slice = |o: &Vec<usize>| o[from..to].iter().copied().collect();
                        let first: BTreeSet<usize> = slice(&ranked[0]);
                        assert!(
                            to - from == len || ranked.iter().any(|o| slice(o) != first),
                            "{from}..{to} of {:?}",
                            ranked[0]
                        );
                    }
                }
            }
        }
    }

    /// Pages of two names each, the names of a page sorted when shown: no set
    /// of orders splits every two names, so the pages must hold the same
    /// names in the same places.
    #[test]
    fn pages_of_several_names_match_only_when_they_are_the_same_in_each_order() {
        let page = |items: [&str; 2]| -> Data {
            let items = items.iter().map(|i| Value::String((*i).into())).collect();
            let paging = IndexMap::from([("items".to_string(), Value::Array(Arc::new(items)))]);
            IndexMap::from([("pagination".to_string(), Value::Object(Arc::new(paging)))])
        };
        let matched = |a: [Data; 2], b: [Data; 2]| {
            let paths = [PathBuf::from("a/index.html"), PathBuf::from("c/index.html")];
            let runs = [&a, &b].map(|run| {
                run.iter()
                    .zip(&paths)
                    .map(|(data, path)| Made {
                        output: Some(path),
                        data,
                    })
                    .collect::<Vec<_>>()
            });
            match_pages(&runs).is_some()
        };
        let sorted = || [page(["a", "b"]), page(["c", "d"])];
        assert!(matched(sorted(), sorted()));
        assert!(!matched(sorted(), [page(["b", "a"]), page(["c", "d"])]));
    }
}
