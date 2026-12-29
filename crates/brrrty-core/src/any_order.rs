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
//! The same goes for a collection of the config's whose list follows the
//! order 11ty adds the pages in ([`Lists`]). A page that reads one is
//! rendered with the list each order gives.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brrrty_js::Value;
use brrrty_js::traps::{
    OPEN_PREFIX, ORDER_PREFIX, Outcome, Reads, Shared, TryGuard, Trying, object_id,
};
use indexmap::IndexMap;

use crate::frontmatter::Data;
use crate::item_links::Remade;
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
/// [`same_group`]). The orders a config collection's callback is tried in
/// have these too.
pub fn orders<T: Clone>(list: &[T]) -> Vec<Vec<T>> {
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

impl PagePlace {
    /// Bring the collection items in it up to date, as those in the page's data are.
    pub fn update(&mut self, remade: &mut Remade) {
        remade.update(&mut self.pagination);
        remade.update(&mut self.first);
    }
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

/// The lists a config collection may hold, by the order 11ty adds the pages in.
pub(crate) struct Lists {
    /// The different ones.
    pub lists: Vec<Value>,
    /// Which of them each order gives.
    pub by_order: Vec<usize>,
    /// The orders were made up for this list alone (`ListInOrders::any`), so which of them goes with
    /// which order of another list says nothing.
    pub made_up: bool,
}

type Collections = Arc<IndexMap<String, Value>>;

/// More orders than this, and a page that depends on them is refused untried, however few pages the
/// site has.
pub(crate) const MOST_TRIES: usize = 256;

/// The same for a site of `pages` pages. Each try is a render, so a large site has fewer.
pub(crate) fn max_tries(pages: usize) -> usize {
    (100_000 / pages.max(1)).clamp(128, MOST_TRIES)
}

/// The calls one page may take in all of its tries, on a site of `pages` pages; with more, it is
/// refused too. A layout with a hundred small filters would make millions on a large site. Calls that
/// are answered with what the same one gave before don't count.
pub(crate) fn max_calls(pages: usize) -> usize {
    (100_000 / pages.max(1)).clamp(200, 20_000)
}

/// How many times as many calls a page may take to functions known to keep nothing. One such call is
/// made once for all the pages that ask it, and pages that read one list mostly ask the same.
const KNOWN_CALLS: usize = 10;

/// The collections whose list follows the order 11ty adds the pages in, and
/// `collections` with their lists in each order.
pub(crate) struct Unsettled<'a> {
    /// `collections` without them.
    pub base: Collections,
    pub lists: BTreeMap<String, Lists>,
    /// See [`max_calls`].
    pub max_calls: usize,
    /// See [`max_tries`].
    pub max_tries: usize,
    /// The trap a read of each of them is.
    pub traps: Arc<BTreeSet<String>>,
    /// Sets the traps of a `collections` made here, for as long as the build
    /// renders. `whole` is said of one that lacks none of `lists`.
    pub guard: &'a (dyn Fn(&Collections, bool) + Sync),
    /// Those made, by the collections they have. Pages share them, so that
    /// JavaScript is sent each once.
    pub made: Mutex<HashMap<Asked, Option<Arc<Vec<Collections>>>>>,
}

/// What a page asked of the order.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Asked {
    /// The collections of [`Unsettled`] it reads.
    lists: BTreeSet<String>,
    /// The order of the names.
    names: bool,
}

impl Unsettled<'_> {
    /// `collections` in each order that differs in what was asked. A read of
    /// an unsettled collection that wasn't asked for is still a trap, so a
    /// page that takes another path in one of these is noticed. `None` when
    /// there are too many.
    fn tries(&self, asked: &Asked) -> Option<Arc<Vec<Collections>>> {
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(known) = made.get(asked) {
            return known.clone();
        }
        let tries = self.make(asked).map(Arc::new);
        made.insert(asked.clone(), tries.clone());
        tries
    }

    fn make(&self, asked: &Asked) -> Option<Vec<Collections>> {
        let read: Vec<(&String, &Lists)> = self
            .lists
            .iter()
            .filter(|(name, _)| asked.names || asked.lists.contains(*name))
            .collect();
        // Made when 11ty had added other pages: which order of the one goes
        // with which of the other isn't known.
        let mut real = read.iter().filter(|(_, l)| !l.made_up);
        let together = real.next().map_or(1, |(_, l)| l.by_order.len());
        if real.any(|(_, l)| l.by_order.len() != together) {
            return None;
        }
        // The orders of a list that has its own go with any of the others'.
        let orders = read.iter().map(|(_, l)| l.by_order.len()).max();
        let orders = orders.unwrap_or(1);
        let mut seen = HashSet::new();
        let mut tries: Vec<IndexMap<String, Value>> = Vec::new();
        for n in 0..orders {
            let which: Vec<usize> = read
                .iter()
                .map(|(_, l)| l.by_order[n % l.by_order.len()])
                .collect();
            if !seen.insert(which.clone()) {
                continue;
            }
            let mut c = self.base.as_ref().clone();
            for ((name, l), at) in read.iter().zip(which) {
                c.insert((*name).clone(), l.lists[at].clone());
            }
            tries.push(c);
        }
        let mut tries: Vec<Collections> = if asked.names {
            // Every list with the names as they are, then every order of the
            // names, each with one of the lists.
            let names: Vec<_> = tries.iter().map(reordered).collect();
            let most = names.first().map_or(0, Vec::len);
            let first = names.iter().filter_map(|n| n.first());
            let rest = (1..most).filter_map(|n| names[n % names.len()].get(n));
            first.chain(rest).cloned().collect()
        } else {
            tries.into_iter().map(Arc::new).collect()
        };
        if tries.len() > self.max_tries {
            return None;
        }
        tries.shrink_to_fit();
        for c in &tries {
            (self.guard)(c, asked.names);
        }
        Some(tries)
    }
}

/// The orders a build tries its pages in: of the names in `collections`, and
/// of the pages in some of them.
pub(crate) struct Names<'a> {
    /// Why the order isn't known, as the refusals word it.
    pub why: String,
    /// `collections` in each order, when the build has them.
    pub collections: Option<Vec<Collections>>,
    /// The collections that hold pages made from the names, so their order
    /// follows the names'.
    pub held: BTreeSet<String>,
    /// Set when some collections follow the order too.
    pub unsettled: Option<Unsettled<'a>>,
}

impl Names<'_> {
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

    /// Add what this render asked of `unsettled` to `asked`: whether that is
    /// anything new.
    fn asks_more(&self, why: &str, unsettled: &Unsettled<'_>, asked: &mut Asked) -> bool {
        let (message, undefined) = match &self.result {
            Ok(o) => ("", &o.undefined),
            Err((p, undefined)) => (p.message.as_str(), undefined),
        };
        let before = (asked.lists.len(), asked.names);
        for name in unsettled.lists.keys() {
            // A template's own read is noted by name, a function's in its refusal.
            let own = format!("{OPEN_PREFIX}{name}");
            let quoted = format!("`{own}`");
            if undefined.contains(&own)
                || message.contains(&quoted)
                || undefined.iter().any(|u| u.contains(&quoted))
            {
                asked.lists.insert(name.clone());
            }
        }
        let lists_names = |text: &str| text.contains("lists the names in `collections`");
        asked.names |= self.asks_order(why)
            || undefined.contains(&format!("{OPEN_PREFIX}*"))
            || lists_names(message)
            || undefined.iter().any(|u| lists_names(u));
        before != (asked.lists.len(), asked.names)
    }
}

/// Render `job` with `attempt`. When the page depends on the names' order
/// (it lists them, or has `places`), it is rendered in every order, and
/// refused when that shows.
pub(crate) fn render<T>(
    names: Option<&Names<'_>>,
    job: &Job<'_>,
    places: Option<&Places>,
    attempt: impl Fn(&Job<'_>) -> Attempt<T>,
) -> Attempt<T> {
    let Some(names) = names else {
        return attempt(job);
    };
    let mut refusal = None;
    if places.is_none() {
        if let Some(unsettled) = &names.unsettled {
            return in_every_order(names, unsettled, job, attempt);
        }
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

/// [`render`], for a build with unsettled collections. The first render lacks
/// them, to see whether the page asks for one. Once a render has, it is only
/// good for the refusal, and calls none of the site's functions any more: they
/// would throw for the missing list.
fn in_every_order<T>(
    names: &Names<'_>,
    unsettled: &Unsettled<'_>,
    job: &Job<'_>,
    attempt: impl Fn(&Job<'_>) -> Attempt<T>,
) -> Attempt<T> {
    let mut asked = Asked::default();
    // The render, and whether it hit a trap that asks for one more of them.
    let shared = Arc::new(Mutex::new(Shared::default()));
    let new_calls = std::cell::Cell::new(0);
    let known_calls = std::cell::Cell::new(0);
    let strayed = std::cell::Cell::new(false);
    let kept_calls = std::cell::Cell::new(0);
    let forget_last = || {
        let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
        shared.forget_last();
    };
    let attempt = |job: &Job<'_>, asked: &mut Asked, how: Trying| {
        let before = asked.lists.len();
        let guard = TryGuard::enter(unsettled.traps.clone(), how, shared.clone());
        let tried = attempt(job);
        for met in guard.met() {
            let name = met.strip_prefix(OPEN_PREFIX).unwrap_or(&met);
            asked.lists.insert(name.to_string());
        }
        new_calls.set(guard.new_calls());
        known_calls.set(guard.known_calls());
        strayed.set(guard.strayed());
        if how == Trying::Kept {
            kept_calls.set(guard.kept_calls());
        }
        (tried, asked.lists.len() > before)
    };
    let (first, _) = attempt(job, &mut asked, Trying::First);
    first.asks_more(&names.why, unsettled, &mut asked);
    if asked == Asked::default() {
        return first;
    }
    let _clock = brrrty_js::clock::StopGuard::now();
    // Again whenever a try reads another of them, which only adds to `asked`.
    'asked: loop {
        let Some(tries) = unsettled.tries(&asked) else {
            return refuse_reads(first, &asked, MANY_ORDERS);
        };
        let mut kept: Option<Attempt<T>> = None;
        // Until one of them asks a function that may keep something what the kept one didn't.
        let mut follows = true;
        for c in tries.iter() {
            let mut data = job.data.clone();
            if let Some(own) = data.get_mut("collections") {
                *own = Value::Object(c.clone());
            }
            let job = Job {
                data: &data,
                ..*job
            };
            // The one that is kept makes all its calls. The others are compared with it, and
            // needn't make those that are sure to give the same answer: see `Trying`.
            let compared = kept.is_some();
            let how = match (compared, follows) {
                (false, _) => Trying::Kept,
                (true, true) => Trying::Follows,
                (true, false) => Trying::Compared,
            };
            let (mut tried, mut more) = attempt(&job, &mut asked, how);
            if strayed.get() && !more {
                follows = false;
                // It is to make about as many calls as the kept one, and so are the tries after it.
                if kept_calls.get().saturating_mul(tries.len()) > unsettled.max_calls {
                    return refuse_reads(first, &asked, MANY_CALLS);
                }
                forget_last();
                (tried, more) = attempt(&job, &mut asked, Trying::Compared);
            }
            if compared && tried.result.is_err() && !more {
                forget_last();
                (tried, more) = attempt(&job, &mut asked, Trying::CallsAll);
            }
            if tried.asks_more(&names.why, unsettled, &mut asked) || more {
                continue 'asked;
            }
            // It waits for other pages' content, or fails whatever the order.
            if tried.result.is_err() || tried.reads.iter().any(|(_, o)| *o == Outcome::Pending) {
                return tried;
            }
            // Told by the calls of one page alone, so it's the same in every build.
            let calls = new_calls.get().max(known_calls.get() / KNOWN_CALLS);
            if compared && calls.saturating_mul(tries.len()) > unsettled.max_calls {
                return refuse_reads(first, &asked, MANY_CALLS);
            }
            match &kept {
                None => kept = Some(tried),
                Some(k) if same_output(k, &tried) => {}
                Some(_) => return refuse_reads(first, &asked, SHOWS),
            }
        }
        return kept.unwrap_or(first);
    }
}

/// `first`, which is refused for what was `asked`. It lacks those collections, and not every engine
/// notes that when a function fails over it, so they are named here: the build then says why they
/// are missing, not what that did to the render.
fn refuse_reads<T>(mut first: Attempt<T>, asked: &Asked, why: &str) -> Attempt<T> {
    let undefined = match &mut first.result {
        Ok(o) => &mut o.undefined,
        Err((_, undefined)) => undefined,
    };
    undefined.extend(asked.lists.iter().map(|n| format!("{OPEN_PREFIX}{n}")));
    undefined.insert(format!("{TRIED_PREFIX}{why}"));
    first
}

/// Prefix of what [`in_every_order`] notes on a page it gives up, like a trap; the rest is why, as the
/// page's error says it.
pub(crate) const TRIED_PREFIX: &str = "tried.";
const SHOWS: &str = "This page shows the order of that collection, which changes from build to build in 11ty. Sort it in the page, or in the config file.";
const MANY_ORDERS: &str = "Brrrty can't tell whether this page shows the order of that collection: there are too many orders to try. Sort it in the config file.";
const MANY_CALLS: &str = "Brrrty can't tell whether this page shows the order of that collection: trying each order takes too many calls to the site's functions. Sort it in the config file.";

fn same_output<T>(a: &Attempt<T>, b: &Attempt<T>) -> bool {
    match (&a.result, &b.result) {
        (Ok(a), Ok(b)) => {
            a.html == b.html
                && a.undefined == b.undefined
                && a.reversed == b.reversed
                && a.buffer == b.buffer
                && a.writes.changed() == b.writes.changed()
                && a.writes.iter().count() == b.writes.iter().count()
                && a.writes
                    .iter()
                    .zip(b.writes.iter())
                    .all(|((k, x), (l, y))| {
                        k == l
                            && match (x, y) {
                                (None, None) => true,
                                (Some(x), Some(y)) => same(x, y),
                                _ => false,
                            }
                    })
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
