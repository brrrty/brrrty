//! The orders 11ty may add templates in when that follows how fast JavaScript data files load.
//!
//! What moves is a *set* of templates: those that the same JavaScript data files cover, or one alone
//! (a JavaScript template; a page whose data function waits for something, which 11ty calls once for
//! each page). The sets whose data is there before 11ty's global data are added together; they start
//! in the order their files have loaded in, after the templates that have none. Each other set is
//! added whole, after them, when its files have loaded. Within a set the order isn't fixed: a
//! page waits for its engine and layouts, and those may be loaded by then. So every order here is made
//! of runs of the simulation in `order` ([`add_batches`]), and none by moving pages about.
//!
//! With few sets these are all the orders there are ([`every_order`]). With more, they are put
//! together so that what a page can tell of a list is covered ([`covering_orders`]).
//!
//! 11ty's graph then takes the templates in that order and brings the pages of a tag together, which
//! `collections` does with each order. That can undo what is covered, so with many sets a list that
//! follows the order is tried in orders made up for its own pages where the graph moves those
//! ([`any_orders`]), or stays refused (see `OtherOrders::cover`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use crate::order::{DateSource, Loads, OrderLayout, OrderTemplate, Timing, add_batches};

/// Up to this many sets of data files, every order is given.
const FEW: usize = 4;
/// Unless there are more orders than this.
const MANY: usize = 128;

/// More ways than this for the other sets to change what one finds loaded, and there is no answer.
const MOST_WAYS: usize = 64;

/// The templates of a site, and what moves.
pub(crate) struct Site {
    pub templates: Vec<OrderTemplate>,
    pub layouts: HashMap<String, OrderLayout>,
    pub input_dir: String,
    pub timing: &'static Timing,
    /// The set of each template.
    pub sets: Vec<SetOf>,
}

/// What a template moves with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum SetOf {
    /// No JavaScript data file: it never loads late.
    NoFiles,
    /// The templates of this set of data files.
    Files(usize),
    /// On its own, by its index.
    Alone(usize),
}

/// The orders, as indexes into the templates.
pub(crate) struct Orders {
    /// The first is the opposite of another, which tells most results that follow the order at once.
    pub orders: Vec<Vec<usize>>,
    /// These are all there are. If not, what they cover ([`covering_orders`]) holds only as long as
    /// 11ty's graph doesn't move the pages.
    pub every: bool,
}

/// The orders to try. `None`: there are too many to say what can happen.
pub(crate) fn load_orders(site: &Site) -> Option<Orders> {
    let mut sets: BTreeMap<SetOf, Vec<usize>> = BTreeMap::new();
    for (i, set) in site.sets.iter().enumerate() {
        sets.entry(*set).or_default().push(i);
    }
    let first = sets.remove(&SetOf::NoFiles).unwrap_or_default();
    let placed = site
        .templates
        .iter()
        .all(|t| t.unplaced.is_none() && !t.waits(site.timing));
    let sets: Vec<Vec<usize>> = sets.into_values().collect();
    if placed && sets.len() <= FEW {
        let orders = once_each(every_order(site, &first, &sets));
        if orders.len() <= MANY {
            return Some(Orders {
                orders,
                every: true,
            });
        }
    }
    Some(Orders {
        orders: once_each(covering_orders(site, first, sets)?),
        every: false,
    })
}

/// Orders 11ty may really add the templates in, a sample when there are many: to tell which of two
/// pages always comes first after 11ty's graph. [`load_orders`] can't tell that, as it also has orders
/// 11ty never gives. `None`: some template has no place that is known.
pub(crate) fn real_orders(site: &Site) -> Option<Vec<Vec<usize>>> {
    let known = |t: &OrderTemplate| t.unplaced.is_none() && !t.waits(site.timing);
    for t in site.templates.iter().filter(|t| !known(t)).take(400) {
        eprintln!("KEPT unknown {:?} unplaced {:?} date {:?}", t.rel, t.unplaced, t.date);
    }
    let mut sets: BTreeMap<SetOf, Vec<usize>> = BTreeMap::new();
    for (i, set) in site.sets.iter().enumerate() {
        sets.entry(*set).or_default().push(i);
    }
    let first = sets.remove(&SetOf::NoFiles).unwrap_or_default();
    let sets: Vec<Vec<usize>> = sets.into_values().collect();
    Some(once_each(some_orders(
        site,
        &first,
        &sets,
        sets.len() > FEW_PAIRS,
    )?))
}

/// Up to this many sets, any two of them are the first ones in some of [`some_orders`].
const FEW_PAIRS: usize = 12;

/// Some of [`every_order`]. The graph starts at the first template and follows its tags, and those of
/// what it finds, each to its pages in the order they were added. So each set is the first, with any
/// two others both ways round after it; with few sets, any two are the first ones. And each set comes
/// late after what can change the order of its own pages ([`ways_before`]). `many`: take no more of
/// them than a site of many sets can have. `None`: that is too much.
fn some_orders(
    site: &Site,
    first: &[usize],
    sets: &[Vec<usize>],
    many: bool,
) -> Option<Vec<Vec<usize>>> {
    let n = sets.len();
    // Each with how many of its sets load early.
    let mut rows: Vec<(Vec<usize>, usize)> = Vec::new();
    let usual: BTreeSet<usize> = match !many && n <= FEW + 2 {
        true => (0..=n).collect(),
        false => [0, 1, n / 2, n].into(),
    };
    let mut start = |with: &[usize], early: &BTreeSet<usize>| {
        let rest = (0..n).filter(|s| !with.contains(s));
        let row: Vec<usize> = with.iter().copied().chain(rest.clone()).collect();
        let back: Vec<usize> = with.iter().copied().chain(rest.rev()).collect();
        for row in [row, back] {
            rows.extend(early.iter().map(|&e| (row.clone(), e)));
        }
    };
    for a in 0..n {
        start(&[a], &usual);
        if !many {
            (0..n)
                .filter(|b| *b != a)
                .for_each(|b| start(&[a, b], &usual));
        }
    }
    let has_first = !first.is_empty();
    let own = std::iter::once(first).filter(|_| has_first);
    let blocks: Vec<Vec<Block>> = own
        .chain(sets.iter().map(|s| &s[..]))
        .map(|s| blocks(site, s))
        .collect();
    let ways: Vec<Vec<Vec<usize>>> = (0..n)
        .into_par_iter()
        .map(|s| match blocks[s + usize::from(has_first)].len() {
            // Its own pages have one order.
            0 | 1 => Some(Vec::new()),
            _ => ways_before(site, &blocks, s + usize::from(has_first), has_first),
        })
        .collect::<Option<_>>()?;
    for (s, ways) in ways.iter().enumerate() {
        for by in ways {
            let by = by.iter().filter(|b| !has_first || **b > 0);
            let by: Vec<usize> = by.map(|b| b - usize::from(has_first)).collect();
            let with: Vec<usize> = by.iter().copied().chain([s]).collect();
            start(&with, &[0, by.len()].into());
        }
    }
    for row in neighbour_rows(n).into_iter().chain(set_orders(n)) {
        rows.extend(usual.iter().map(|&e| (row.clone(), e)));
    }
    let mut seen = HashSet::new();
    rows.retain(|row| seen.insert(row.clone()));
    let uneven = sets.iter().any(|s| uneven(site, s));
    let run = |(row, early): &(Vec<usize>, usize)| -> Vec<Vec<usize>> {
        let (now, late) = row.split_at(*early);
        let run = |apart: bool| {
            let batch = early_batch(site, first, now.iter().map(|&s| &sets[s]), !apart);
            let late = late.iter().map(|&s| started(site, &sets[s]));
            let batches: Vec<_> = std::iter::once(batch).chain(late).collect();
            added(site, &batches, apart)
        };
        let apart = [false, true].into_iter().filter(|a| !a || uneven);
        apart.map(run).collect()
    };
    Some(rows.par_iter().flat_map_iter(run).collect())
}

fn once_each(mut orders: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let mut seen = HashSet::new();
    orders.retain(|o| seen.insert(o.clone()));
    orders
}

/// The templates of `set` in the order they have their data, when its JavaScript has loaded.
fn started(site: &Site, set: &[usize]) -> Vec<usize> {
    let mut set = set.to_vec();
    set.sort_by(|&a, &b| {
        let key = |t: usize| site.templates[t].barrier_key();
        key(a).cmp(&key(b))
    });
    set
}

/// The templates that pass the barrier of the global data, in order: `first`, which waits for no
/// JavaScript, then `sets`, as their files have loaded. `at_once`: they load so close together that a
/// page with one more data file comes after those of the next set that have fewer.
fn early_batch<'a>(
    site: &Site,
    first: &[usize],
    sets: impl Iterator<Item = &'a Vec<usize>>,
    at_once: bool,
) -> Vec<usize> {
    let mut late: Vec<usize> = sets.flat_map(|s| started(site, s)).collect();
    if at_once {
        late.sort_by_key(|&t| site.templates[t].data_files);
    }
    let mut batch = started(site, first);
    batch.extend(late);
    batch
}

/// The order of `batches`; see [`add_batches`].
fn added(site: &Site, batches: &[Vec<usize>], apart: bool) -> Vec<usize> {
    add_batches(
        &site.templates,
        &site.layouts,
        &site.input_dir,
        site.timing,
        batches,
        apart,
    )
    .added
}

/// Whether the templates of a set that loads late may come by the number of their data files: a JSON
/// one read after the `import()` holds its page back, and one read before it doesn't.
fn uneven(site: &Site, set: &[usize]) -> bool {
    let files = |t: &usize| site.templates[*t].data_files;
    set.iter().any(|t| files(t) != files(&set[0]))
}

/// Every order: any of `sets` early, with `first`, and the others late, one after another. Which of
/// the early ones has its files first matters too.
fn every_order(site: &Site, first: &[usize], sets: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let all: Vec<usize> = (0..sets.len()).collect();
    let uneven = sets.iter().any(|s| uneven(site, s));
    let mut schedules: Vec<(Vec<Vec<usize>>, bool)> = Vec::new();
    for order in permutations(&all).into_iter().rev() {
        for early in (0..=sets.len()).rev() {
            let (now, late) = order.split_at(early);
            for apart in [false, true] {
                if apart && !uneven {
                    continue;
                }
                let now = now.iter().map(|&s| &sets[s]);
                let batch = early_batch(site, first, now, !apart);
                let late = late.iter().map(|&s| started(site, &sets[s]));
                schedules.push((std::iter::once(batch).chain(late).collect(), apart));
            }
        }
    }
    schedules
        .par_iter()
        .map(|(batches, apart)| added(site, batches, *apart))
        .collect()
}

fn permutations(of: &[usize]) -> Vec<Vec<usize>> {
    if of.is_empty() {
        return vec![Vec::new()];
    }
    (0..of.len())
        .flat_map(|i| {
            let mut rest = of.to_vec();
            let head = rest.remove(i);
            permutations(&rest).into_iter().map(move |mut p| {
                p.insert(0, head);
                p
            })
        })
        .collect()
}

/// What the templates of a set do while they load, for those that do the same: pages of one class
/// wait for the same things as long, so they are always added in their own order.
type Class = (Option<String>, String, bool, usize, bool, DateSource);

fn class(site: &Site, t: usize) -> Class {
    let t = &site.templates[t];
    (
        t.layout.clone(),
        format!("{:?}", t.engine),
        t.no_layouts,
        t.data_files,
        t.added_last,
        t.date,
    )
}

/// Some templates that are added one right after the other in any order: those of one class in a set.
/// Only when the set loads late can pages of another class come between them, and only of that set.
type Block = Vec<usize>;

/// Orders of many sets, too many to give all of. No sample proves anything of an arbitrary template,
/// but whichever pages it keeps of a list, in these:
/// - any block comes right after any other, is first, and is last ([`neighbour_rows`]);
/// - any block is between any two others ([`set_orders`]), so no two are always side by side;
/// - a set whose blocks mix when it loads late does so in each way it can ([`late_orders`]). What is
///   beside it then is also beside the first or the last page of a block.
///
/// Which blocks of a set are first follows what every other set asks for, and when, so none is taken
/// as known: a page may be refused for an order 11ty never gives. The other way round isn't possible
/// for the above.
fn covering_orders(
    site: &Site,
    first: Vec<usize>,
    sets: Vec<Vec<usize>>,
) -> Option<Vec<Vec<usize>>> {
    let sets: Vec<Vec<Block>> = std::iter::once(&first)
        .chain(&sets)
        .filter(|s| !s.is_empty())
        .map(|s| blocks(site, s))
        .collect();
    let mut orders: Vec<Vec<usize>> = Vec::new();
    // Beside a template that can't be placed, no order is taken as known, so all are reversed.
    if site.templates.iter().any(|t| t.unplaced.is_some()) {
        orders.push((0..site.templates.len()).rev().collect());
    }
    let every: Vec<&Block> = sets.iter().flatten().collect();
    let rows = neighbour_rows(every.len());
    for row in rows.iter().rev().chain(&set_orders(every.len())) {
        orders.push(row.iter().flat_map(|&b| every[b]).copied().collect());
    }
    let late: Vec<Vec<Vec<usize>>> = (0..sets.len())
        .into_par_iter()
        .map(|s| late_orders(site, &sets, s, !first.is_empty()))
        .collect::<Option<_>>()?;
    for way in 0..late.iter().map(Vec::len).max().unwrap_or(0) {
        let sets = late.iter().zip(&sets);
        let own = sets.flat_map(|(late, set)| match late.get(way % late.len().max(1)) {
            Some(mixed) => mixed.clone(),
            None => set.concat(),
        });
        orders.push(own.collect());
    }
    Some(orders)
}

/// The templates of `set` by class, each in the order they start.
fn blocks(site: &Site, set: &[usize]) -> Vec<Block> {
    let mut blocks: Vec<(Class, Block)> = Vec::new();
    for t in started(site, set) {
        let class = class(site, t);
        match blocks.iter_mut().find(|(c, _)| *c == class) {
            Some((_, block)) => block.push(t),
            None => blocks.push((class, vec![t])),
        }
    }
    blocks.into_iter().map(|(_, block)| block).collect()
}

/// Which sets to have before set `s` when it loads late, for each of the things that can decide how it
/// mixes its blocks: which of what it needs is loaded by then, by all that came before it together.
/// `None`: more than [`MOST_WAYS`].
fn ways_before(
    site: &Site,
    sets: &[Vec<Block>],
    s: usize,
    has_first: bool,
) -> Option<Vec<Vec<usize>>> {
    let loads = |set: &Vec<Block>| -> BTreeSet<Loads> {
        let run = add_batches(
            &site.templates,
            &site.layouts,
            &site.input_dir,
            site.timing,
            &[one_of_each(set)],
            false,
        );
        run.loads.into_iter().collect()
    };
    let needs = loads(&sets[s]);
    // What can be loaded, with sets that load it.
    let mut found: BTreeMap<BTreeSet<Loads>, Vec<usize>> = BTreeMap::new();
    if has_first {
        found.insert(&loads(&sets[0]) & &needs, vec![0]);
    } else {
        found.insert(BTreeSet::new(), Vec::new());
    }
    for (o, other) in sets.iter().enumerate() {
        if o == s || has_first && o == 0 {
            continue;
        }
        let theirs = &loads(other) & &needs;
        let more: Vec<_> = found
            .iter()
            .map(|(loaded, by)| {
                let by = by.iter().copied().chain([o]).collect::<Vec<_>>();
                (loaded | &theirs, by)
            })
            .collect();
        for (loaded, by) in more {
            found.entry(loaded).or_insert(by);
        }
        if found.len() > MOST_WAYS {
            return None;
        }
    }
    Some(found.into_values().collect())
}

/// The first template of each block of `set`.
fn one_of_each(set: &Vec<Block>) -> Vec<usize> {
    set.iter().map(|b| b[0]).collect()
}

/// The orders in which set `s` mixes its blocks when it loads late (see [`ways_before`]).
fn late_orders(
    site: &Site,
    sets: &[Vec<Block>],
    s: usize,
    has_first: bool,
) -> Option<Vec<Vec<usize>>> {
    // A set with no JavaScript data file never loads late.
    if sets[s].len() < 2 || has_first && s == 0 {
        return Some(Vec::new());
    }
    let set = started(site, &sets[s].concat());
    let mut orders: Vec<Vec<usize>> = Vec::new();
    for by in ways_before(site, sets, s, has_first)? {
        let before: Vec<usize> = by.iter().flat_map(|&o| one_of_each(&sets[o])).collect();
        let batches = [before, set.clone()];
        for apart in [false, true] {
            if apart && !uneven(site, &set) {
                continue;
            }
            let order = added(site, &batches, apart).split_off(batches[0].len());
            if sets[s].iter().any(|block| parted(&order, block)) {
                orders.push(order);
            }
        }
    }
    Some(once_each(orders))
}

/// Whether the pages of `block` aren't one right after the other in `order`.
fn parted(order: &[usize], block: &[usize]) -> bool {
    !order.windows(block.len()).any(|w| w == block)
}

/// Orders of `n` sets in which any set comes right after any other, is first, and is last. Among
/// fewer sets, whichever a template keeps, that still holds.
///
/// They are the rows of a zigzag, `0, n-1, 1, n-2, ...` with each number added to all of it: every
/// set starts one, and no two rows have the same set after the same one. That takes an even number,
/// so an odd one has an extra set that is then left out.
fn neighbour_rows(n: usize) -> Vec<Vec<usize>> {
    let even = n.next_multiple_of(2);
    (0..even)
        .map(|row| {
            (0..even)
                .map(|i| if i % 2 == 0 { i / 2 } else { even - 1 - i / 2 })
                .map(|set| (set + row) % even)
                .filter(|set| *set < n)
                .collect()
        })
        .collect()
}

/// Orders of `n` sets in which any set is between any two others, so that no two are always side by
/// side. Among fewer sets, whichever a template keeps, that still holds.
/// [`crate::any_order::orders`] adds that no slice of the sets always has the same ones.
fn set_orders(n: usize) -> Vec<Vec<usize>> {
    // Two sets differ in some bit of their number. With the sets that have it after those that
    // don't, a third set is on the side of one of the two, and between them either as the sets are
    // or with each side reversed.
    let halves = (0..usize::BITS - n.saturating_sub(1).leading_zeros()).flat_map(|bit| {
        let side = |set: &usize| set >> bit & 1;
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(side);
        let mut reversed: Vec<usize> = (0..n).rev().collect();
        reversed.sort_by_key(side);
        [order, reversed]
    });
    let all: Vec<usize> = (0..n).collect();
    let mut orders = crate::any_order::orders(&all);
    orders.extend(halves);
    orders
}

/// Orders of `n` pages, each of which may be anywhere: what [`covering_orders`] has for blocks, with
/// each page a block of its own. The first is the order they are in, the second its reverse.
pub(crate) fn any_orders(n: usize) -> Vec<Vec<usize>> {
    let usual: Vec<usize> = (0..n).collect();
    let reverse = usual.iter().rev().copied().collect();
    let mut orders = vec![usual, reverse];
    orders.extend(set_orders(n));
    orders.extend(neighbour_rows(n));
    once_each(orders)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::order::OrderEngine;
    use std::path::PathBuf;

    /// A site of `pages` (path, layout), each folder a set, with the `layouts` (file, its layout).
    pub(crate) fn site(pages: &[(&str, &str)], layouts: &[(&str, &str)]) -> Site {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        let folder = |p: &str| p.split_once('/').map(|(f, _)| f.to_string());
        let folders: BTreeSet<String> = pages.iter().filter_map(|(p, _)| folder(p)).collect();
        Site {
            templates: pages
                .iter()
                .map(|(rel, layout)| OrderTemplate {
                    rel: PathBuf::from(rel),
                    data_files: usize::from(folder(rel).is_some()),
                    layout: some(layout),
                    no_layouts: false,
                    date: DateSource::Known,
                    added_last: false,
                    unplaced: None,
                    engine: OrderEngine::of(rel, &[]),
                })
                .collect(),
            layouts: layouts
                .iter()
                .map(|(file, parent)| {
                    let layout = OrderLayout {
                        normalized: file.to_string(),
                        engine: OrderEngine::of(file, &[]),
                        parent: some(parent),
                    };
                    (file.to_string(), layout)
                })
                .collect(),
            input_dir: "src".to_string(),
            timing: Timing::of(3),
            sets: pages
                .iter()
                .map(|(rel, _)| {
                    let at = |f: String| folders.iter().position(|o| *o == f);
                    let set = folder(rel).and_then(at);
                    set.map_or(SetOf::NoFiles, SetOf::Files)
                })
                .collect(),
        }
    }

    /// The orders, by the pages' paths without their extensions.
    fn names(site: &Site, orders: &[Vec<usize>]) -> BTreeSet<String> {
        let name = |t: &usize| {
            let rel = site.templates[*t].rel.with_extension("");
            rel.to_string_lossy().into_owned()
        };
        let line = |o: &Vec<usize>| o.iter().map(name).collect::<Vec<_>>().join(" ");
        orders.iter().map(line).collect()
    }

    fn all(site: &Site) -> BTreeSet<String> {
        names(site, &load_orders(site).expect("orders").orders)
    }

    /// The review's fixtures: `b` in the order its engines and layouts load, and in file order.
    #[test]
    fn a_set_that_loads_late_comes_in_file_order() {
        let of = |site: &Site, folder: &str| -> BTreeSet<String> {
            let own = |o: &String| {
                let own = o.split(' ').filter(|p| p.starts_with(folder));
                own.collect::<Vec<_>>().join(" ")
            };
            all(site).iter().map(own).collect()
        };
        let pages = [
            "a/1.liquid",
            "a/2.html",
            "a/3.md",
            "b/1.md",
            "b/2.html",
            "b/3.liquid",
        ];
        let languages = site(&pages.map(|p| (p, "")), &[]);
        let both = |x: &str, y: &str| BTreeSet::from([x.to_string(), y.to_string()]);
        assert_eq!(of(&languages, "b/"), both("b/3 b/2 b/1", "b/1 b/2 b/3"));
        let (long, short) = ("long1.njk", "short.njk");
        let layouts = site(
            &[
                ("a/1.njk", long),
                ("a/2.njk", short),
                ("b/1.njk", long),
                ("b/2.njk", short),
            ],
            &[
                (long, "long2.njk"),
                ("long2.njk", "long3.njk"),
                ("long3.njk", short),
                (short, ""),
            ],
        );
        assert_eq!(of(&layouts, "b/"), both("b/2 b/1", "b/1 b/2"));
    }

    /// Every order 11ty 3.1.8 gave when each data file took 0, 150 or 300 ms to import, in every
    /// combination, twice: https://github.com/brrrty/corpus/actions/runs/51796222694
    #[test]
    fn the_orders_have_every_one_11ty_gave() {
        let mut site = mix();
        // `a/5.json`.
        site.templates[6].data_files += 1;
        let real = [
            "a/3 a/2 n1 a/sub/4 a/5 n2 a/1 b/2 b/1 b/3 c/2 c/3 c/1",
            "a/3 a/2 n1 a/sub/4 a/5 n2 a/1 c/2 c/3 c/1 b/2 b/1 b/3",
            "a/3 a/2 n1 a/sub/4 b/2 a/5 b/1 n2 b/3 a/1 c/2 c/3 c/1",
            "a/3 c/2 a/2 n1 a/sub/4 a/5 n2 c/1 a/1 c/3 b/2 b/1 b/3",
            "a/3 c/2 a/2 n1 a/sub/4 b/2 a/5 b/1 n2 b/3 a/1 c/3 c/1",
            "c/2 n1 b/2 b/1 n2 b/3 c/3 c/1 a/2 a/3 a/sub/4 a/1 a/5",
            "c/2 n1 n2 c/1 c/3 a/2 a/3 a/sub/4 a/1 a/5 b/2 b/1 b/3",
            "c/2 n1 n2 c/1 c/3 b/2 b/1 b/3 a/2 a/3 a/sub/4 a/1 a/5",
            "n1 b/2 b/1 n2 b/3 a/3 a/sub/4 a/1 a/5 a/2 c/2 c/3 c/1",
            "n1 b/2 b/1 n2 b/3 c/2 c/3 c/1 a/2 a/3 a/sub/4 a/1 a/5",
            "n1 n2 a/sub/4 a/5 a/3 a/2 a/1 b/2 b/1 b/3 c/2 c/3 c/1",
            "n1 n2 a/sub/4 a/5 a/3 a/2 a/1 c/2 c/3 c/1 b/2 b/1 b/3",
            "n1 n2 b/2 b/1 b/3 a/3 a/sub/4 a/1 a/5 a/2 c/2 c/3 c/1",
            "n1 n2 b/2 b/1 b/3 c/2 c/3 c/1 a/2 a/3 a/sub/4 a/1 a/5",
            "n1 n2 c/2 c/3 c/1 a/2 a/3 a/sub/4 a/1 a/5 b/2 b/1 b/3",
        ];
        let tried = all(&site);
        let missed: Vec<_> = real.iter().filter(|o| !tried.contains(**o)).collect();
        assert!(missed.is_empty(), "{missed:#?} of {tried:#?}");
        // Three sets in each order, any of the first ones early, and `a/5` held back or not.
        assert!(tried.len() <= 2 * 24, "{}", tried.len());
    }

    fn mix() -> Site {
        site(
            &[
                ("n1.md", ""),
                ("n2.njk", "base.njk"),
                ("a/1.md", "post.liquid"),
                ("a/2.html", ""),
                ("a/3.liquid", ""),
                ("a/sub/4.md", ""),
                ("a/5.md", ""),
                ("b/1.liquid", "base.njk"),
                ("b/2.md", ""),
                ("b/3.njk", "post.liquid"),
                ("c/1.html", "other.md"),
                ("c/2.njk", ""),
                ("c/3.md", "post.liquid"),
            ],
            &[
                ("base.njk", ""),
                ("post.liquid", "base.njk"),
                ("other.md", "base.njk"),
            ],
        )
    }

    /// A function that gives a promise it doesn't wait for moves nothing:
    /// https://github.com/brrrty/corpus/actions/runs/51795610319
    #[test]
    fn two_sets_have_the_orders_11ty_gave() {
        let pages = ["a/1.md", "a/2.liquid", "b/1.md", "b/2.md", "b/3.liquid"];
        let site = site(&pages.map(|p| (p, "")), &[]);
        let real = [
            "a/2 a/1 b/1 b/2 b/3",
            "a/2 b/3 a/1 b/1 b/2",
            "b/3 b/1 b/2 a/1 a/2",
        ];
        let tried = all(&site);
        for order in real {
            assert!(tried.contains(order), "{order}");
        }
    }

    /// The orders put together for many sets, checked against every order there is: whichever pages a
    /// template keeps, if one can come right after another, before it, first, last or between two
    /// others in 11ty, it does in one of these.
    #[test]
    fn what_can_be_told_of_a_list_is_covered() {
        let mut any = numbers(7);
        for nth in 0..60 {
            let site = match nth {
                0 => mix(),
                1 => languages(4),
                _ => some_site(&mut any),
            };
            let (real, tried) = real_and_tried(&site);
            for _ in 0..12 {
                let most = any(4);
                let kept: Vec<bool> = site.templates.iter().map(|_| any(4) >= most).collect();
                let (real, tried) = (told(&real, &kept), told(&tried, &kept));
                let missed: Vec<_> = real.difference(&tried).collect();
                assert!(missed.is_empty(), "{nth}: {missed:?} of {kept:?}");
            }
        }
    }

    /// The same numbers below `n` each time, from `seed`.
    pub(crate) fn numbers(mut seed: u64) -> impl FnMut(usize) -> usize {
        move |n| {
            for (left, by) in [(true, 13), (false, 7), (true, 17)] {
                seed ^= if left { seed << by } else { seed >> by };
            }
            (seed % n as u64) as usize
        }
    }

    /// Every order there is, and those that are put together for many sets.
    pub(crate) fn real_and_tried(site: &Site) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
        let (first, sets) = split(site);
        let real = every_order(site, &first, &sets);
        (real, covering_orders(site, first, sets).expect("orders"))
    }

    /// The sample that tells which pairs are kept.
    pub(crate) fn sampled(site: &Site, many: bool) -> Vec<Vec<usize>> {
        let (first, sets) = split(site);
        some_orders(site, &first, &sets, many).expect("few ways")
    }

    /// What can be told of the pages kept: `[a, b]` one right after the other, `[a, b, c]` in that
    /// order, `[a]` first, and `[a, a]` last.
    pub(crate) fn told(orders: &[Vec<usize>], kept: &[bool]) -> BTreeSet<Vec<usize>> {
        let mut told = BTreeSet::new();
        for order in orders {
            let own: Vec<usize> = order.iter().copied().filter(|t| kept[*t]).collect();
            told.extend(own.windows(2).map(<[usize]>::to_vec));
            told.extend(own.first().map(|t| vec![*t]));
            told.extend(own.last().map(|t| vec![*t, *t]));
            for (i, b) in own.iter().enumerate() {
                for a in &own[..i] {
                    // Which of the two outer ones is first doesn't count.
                    told.extend(own[i + 1..].iter().map(|c| vec![*a.min(c), *b, *a.max(c)]));
                }
            }
        }
        told
    }

    /// Two to four sets, and maybe pages without data files, of any language, layout and depth.
    pub(crate) fn some_site(any: &mut impl FnMut(usize) -> usize) -> Site {
        some_site_of(4, any)
    }

    /// The same, of up to so many sets.
    pub(crate) fn some_site_of(most: usize, any: &mut impl FnMut(usize) -> usize) -> Site {
        let layouts = [
            ("base.njk", ""),
            ("post.liquid", "base.njk"),
            ("other.md", "base.njk"),
            ("deep.html", "post.liquid"),
        ];
        let folders = ["", "s0/", "s1/", "s2/", "s3/", "s4/", "s5/"];
        let mut pages: Vec<(String, &str)> = Vec::new();
        for folder in &folders[any(2)..most - 1 + any(3)] {
            for i in 0..1 + any(3) {
                let language = ["md", "njk", "liquid", "html"][any(4)];
                let layout = ["", "", "base.njk", "post.liquid", "other.md", "deep.html"][any(6)];
                let sub = if folder.is_empty() {
                    ""
                } else {
                    ["", "", "sub/"][any(3)]
                };
                pages.push((format!("{folder}{sub}{i}.{language}"), layout));
            }
        }
        let pages: Vec<(&str, &str)> = pages.iter().map(|(p, l)| (&**p, *l)).collect();
        let mut site = site(&pages, &layouts);
        if any(3) == 0 {
            let t = any(site.templates.len());
            site.templates[t].data_files += 1;
        }
        site
    }

    /// The templates without data files, and the sets.
    fn split(site: &Site) -> (Vec<usize>, Vec<Vec<usize>>) {
        let mut sets: BTreeMap<SetOf, Vec<usize>> = BTreeMap::new();
        for (i, set) in site.sets.iter().enumerate() {
            sets.entry(*set).or_default().push(i);
        }
        let first = sets.remove(&SetOf::NoFiles).unwrap_or_default();
        (first, sets.into_values().collect())
    }

    /// `n` sets of a page in each of three languages, half of them in the order their engines load.
    fn languages(n: usize) -> Site {
        let of = |s: usize| match s % 2 {
            0 => ["1.liquid", "2.html", "3.md"],
            _ => ["1.md", "2.html", "3.liquid"],
        };
        let paths: Vec<String> = (0..n)
            .flat_map(|s| of(s).map(|p| format!("s{s:02}/{p}")))
            .collect();
        let pages: Vec<(&str, &str)> = paths.iter().map(|p| (&**p, "")).collect();
        site(&pages, &[])
    }

    /// `n` sets of three pages in one language.
    fn plain(n: usize) -> Site {
        let paths: Vec<String> = (0..n * 3)
            .map(|i| format!("s{:02}/{i:03}.md", i / 3))
            .collect();
        let pages: Vec<(&str, &str)> = paths.iter().map(|p| (&**p, "")).collect();
        site(&pages, &[])
    }

    /// Which sets a template keeps isn't known, so the orders must do for any of them. Two that are
    /// one right after the other among all sets are so among any that are kept, and one that is
    /// between two others is between them whatever else is kept.
    #[test]
    fn any_two_sets_are_side_by_side_in_one_order_and_apart_in_another() {
        for n in (5..=24).chain([33, 40]) {
            let site = plain(n);
            let orders = load_orders(&site).expect("orders").orders;
            let places: Vec<Vec<usize>> = orders
                .iter()
                .map(|o| {
                    let mut at = vec![0; n];
                    for (place, pages) in o.chunks(3).enumerate() {
                        // Pages of one set, in file order.
                        assert!(pages.is_sorted() && pages[2] - pages[0] == 2, "{o:?}");
                        at[pages[0] / 3] = place;
                    }
                    at
                })
                .collect();
            let some = |test: &dyn Fn(&[usize]) -> bool| places.iter().any(|at| test(at));
            for x in 0..n {
                assert!(some(&|at| at[x] == 0), "{x} of {n} is never first");
                assert!(some(&|at| at[x] == n - 1), "{x} of {n} is never last");
                for y in (0..n).filter(|y| *y != x) {
                    assert!(
                        some(&|at| at[x] + 1 == at[y]),
                        "of {n} sets, {y} never comes right after {x}"
                    );
                    for z in (y + 1..n).filter(|z| *z != x) {
                        assert!(
                            some(&|at| (at[y] < at[x]) != (at[z] < at[x])),
                            "of {n} sets, {x} is never between {y} and {z}"
                        );
                    }
                }
            }
        }
    }

    /// The rest of the cost is per order, so how many there are is known.
    #[test]
    fn the_orders_grow_with_the_sets_and_no_faster() {
        let count = |site: Site| load_orders(&site).expect("orders").orders.len();
        assert_eq!(
            [2, 4, 6, 30, 300].map(|n| count(plain(n))),
            [2, 24, 16, 46, 328]
        );
        let layout = |n: usize| {
            let mut site = languages(n);
            for t in &mut site.templates {
                t.layout = Some("l.njk".to_string());
            }
            let layout = OrderLayout {
                normalized: "l.njk".to_string(),
                engine: OrderEngine::Nunjucks,
                parent: None,
            };
            site.layouts.insert("l.njk".to_string(), layout);
            site
        };
        assert_eq!([2, 4, 6, 30].map(|n| count(layout(n))), [4, 96, 34, 112]);
        assert_eq!([2, 4, 6, 30].map(|n| count(languages(n))), [4, 96, 34, 112]);
    }
}
