//! Pages that come out the same whatever the order of the names in
//! `collections`.
//!
//! On some sites 11ty's order of those names changes from build to build
//! (see `build.rs`, `order_unknown`). A page that lists them may still be
//! the same every time: it sorts them, counts them, or is one of the pages
//! a template makes per name and doesn't show its neighbours. So a page
//! that asks for the order is rendered once in each of several orders, and
//! is refused only when the results differ.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::traps::{ORDER_PREFIX, Outcome};
use indexmap::IndexMap;

use crate::frontmatter::Data;
use crate::problem::Problem;
use crate::render::{Job, Output};

/// How many orders a page is tried in.
pub(crate) const ORDERS: usize = 4;

/// `list` as it is, in reverse, and dealt out in two piles and in three. The
/// reverse swaps every two entries; the piles move the entry in the middle,
/// which the reverse leaves where it is.
pub(crate) fn orders<T: Clone>(list: &[T]) -> [Vec<T>; ORDERS] {
    let pile = |from: usize, of: usize| list.iter().skip(from).step_by(of).cloned();
    [
        list.to_vec(),
        list.iter().rev().cloned().collect(),
        pile(1, 2).chain(pile(0, 2)).collect(),
        pile(1, 3).chain(pile(2, 3)).chain(pile(0, 3)).collect(),
    ]
}

/// `collections` with its names in each of the orders.
pub(crate) fn reordered(c: &IndexMap<String, Value>) -> [Arc<IndexMap<String, Value>>; ORDERS] {
    reordered_by(c, |_| true)
}

/// `collections` with the names `kept` in each of the orders, and the others
/// after them. An entry that moves among all the names may still have as
/// many kept ones before it as it had, so what lists only some of the names
/// is tried with those in mind.
pub(crate) fn reordered_by(
    c: &IndexMap<String, Value>,
    kept: impl Fn(&str) -> bool,
) -> [Arc<IndexMap<String, Value>>; ORDERS] {
    let (listed, others): (Vec<&String>, Vec<&String>) = c.keys().partition(|n| kept(n));
    orders(&listed).map(|names| {
        Arc::new(
            names
                .into_iter()
                .chain(others.iter().copied())
                .filter_map(|n| Some((n.clone(), c.get(n)?.clone())))
                .collect(),
        )
    })
}

/// The names the pages in `run` are made from.
pub(crate) fn names_of(run: &[Made<'_>]) -> HashSet<String> {
    let mut names = HashSet::new();
    for page in run {
        if let Some(Value::Object(p)) = page.data.get("pagination")
            && let Some(Value::Array(items)) = p.get("items")
        {
            for item in items.iter() {
                if let Value::String(s) = item {
                    names.insert(s.to_string());
                }
            }
        }
    }
    names
}

/// What a page of a template that paginates the names has in one order.
#[derive(Clone)]
pub(crate) struct PagePlace {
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
        let by_output: HashMap<PathBuf, &Made<'_>> = run
            .iter()
            .filter_map(|m| Some((m.output?.to_path_buf(), m)))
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
            let twin = by_output.get(page.output?)?;
            if !same_but_pagination(page.data, twin.data) {
                return None;
            }
            places.push(PagePlace {
                pagination: twin.data.get("pagination")?.clone(),
                first: first.clone(),
            });
        }
    }
    Some(places)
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
    pub collections: Option<[Arc<IndexMap<String, Value>>; ORDERS]>,
}

/// One render of a page's content or layouts.
pub(crate) struct Attempt<T> {
    pub result: Result<Output, (Problem, BTreeSet<String>)>,
    /// The collection items whose content it read.
    pub reads: Vec<(usize, Outcome)>,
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
        if !first.asks_order(&names.why) {
            return first;
        }
        refusal = Some(first);
    }
    // They may print the time, which isn't what the tries are to show.
    let _clock = brrrty_js::clock::StopGuard::now();
    let mut kept: Option<Attempt<T>> = None;
    for n in 0..ORDERS {
        let mut data = job.data.clone();
        if let (Some(c), Some(names)) = (data.get_mut("collections"), &names.collections) {
            *c = Value::Object(names[n].clone());
        }
        let place = places.and_then(|p| p.get(n));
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
            "{ORDER_PREFIX}reads its place among the pages made from the names in `collections` (like `pagination.pageNumber` or `pagination.href.next`), {why}"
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
