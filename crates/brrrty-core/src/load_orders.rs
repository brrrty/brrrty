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
//! `collections` does with each order.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rayon::prelude::*;

use crate::order::{Loads, OrderLayout, OrderTemplate, Timing, add_batches};

/// Up to this many sets of data files, every order is given.
const FEW: usize = 4;
/// Unless there are more orders than this.
const MANY: usize = 128;

/// More ways than this for the other sets to change the order within one (or two), and there is no
/// answer.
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

/// The orders, as indexes into the templates. The first is the opposite of another, which tells most
/// results that follow the order at once. `None`: there are too many to say what can happen.
pub(crate) fn load_orders(site: &Site) -> Option<Vec<Vec<usize>>> {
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
            return Some(orders);
        }
    }
    Some(once_each(covering_orders(site, first, sets)?))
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
    let run = add_batches(
        &site.templates,
        &site.layouts,
        &site.input_dir,
        site.timing,
        batches,
        apart,
    );
    run.added.into_iter().map(|(t, _)| t).collect()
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
type Class = (Option<String>, String, bool, usize, bool, bool);

fn class(site: &Site, t: usize) -> Class {
    let t = &site.templates[t];
    (
        t.layout.clone(),
        format!("{:?}", t.engine),
        t.no_layouts,
        t.data_files,
        t.waits(site.timing),
        matches!(t.date, crate::order::DateSource::Known),
    )
}

/// One order the pages of a set can come in among themselves.
#[derive(Clone)]
struct Inner {
    pages: Vec<usize>,
    /// What others may have loaded when the set loads late and comes out like this. Empty when it
    /// does so early only.
    after: Vec<BTreeSet<usize>>,
}

struct Set {
    pages: Vec<usize>,
    /// One page of each class.
    classes: Vec<usize>,
    /// What it loads.
    loads: BTreeSet<usize>,
    /// It never loads late.
    first: bool,
    /// It never loads early, and may be adding its page long after it loaded a layout.
    unplaced: bool,
    inner: Vec<Inner>,
}

/// Orders of many sets, too many to give all of. No sample proves anything of an arbitrary template,
/// but in these, whichever sets it keeps:
/// - any set comes right after any other ([`neighbour_rows`]), in each order the two can have within
///   themselves then, and is first in one and last in one;
/// - any set is between any two others in one ([`set_orders`]), so no two are always side by side;
/// - any two sets that mix when they load early do, in each way they can, whichever has its files
///   first.
///
/// One order may join what 11ty does on different days (two pairs that both load early, say), so a
/// page may be refused for one that 11ty never gives; the other way round isn't possible for the above.
fn covering_orders(
    site: &Site,
    first: Vec<usize>,
    sets: Vec<Vec<usize>>,
) -> Option<Vec<Vec<usize>>> {
    let has_first = !first.is_empty();
    let mut names: HashMap<Loads, usize> = HashMap::new();
    let mut all: Vec<Set> = Vec::new();
    for (n, pages) in std::iter::once(first).chain(sets).enumerate() {
        if pages.is_empty() {
            continue;
        }
        let mut seen = HashSet::new();
        let classes: Vec<usize> = pages
            .iter()
            .copied()
            .filter(|&t| seen.insert(class(site, t)))
            .collect();
        let loads = loads_of(site, &classes, &mut names);
        all.push(Set {
            first: n == 0,
            unplaced: pages.iter().any(|&t| site.templates[t].unplaced.is_some()),
            pages: started(site, &pages),
            classes,
            loads,
            inner: Vec::new(),
        });
    }
    let early = Early::new(site, &all, &mut names);
    let inner: Vec<Vec<Inner>> = (0..all.len())
        .into_par_iter()
        .map(|s| inner_orders(site, &all, s, has_first, &early))
        .collect::<Option<_>>()?;
    for (set, inner) in all.iter_mut().zip(inner) {
        set.inner = inner;
    }
    let n = all.len();
    let rows = neighbour_rows(n);
    let mut orders: Vec<Vec<usize>> = Vec::new();
    // Beside a template that can't be placed, no order is taken as known, so all are reversed.
    if all.iter().any(|s| s.unplaced) {
        orders.push((0..site.templates.len()).rev().collect());
    }
    let (none, some): (Vec<&Set>, Vec<&Set>) =
        all.iter().filter(|s| !s.unplaced).partition(|s| s.first);
    let none: Vec<usize> = none.iter().flat_map(|s| &s.pages).copied().collect();
    let batch = early_batch(site, &none, some.iter().map(|s| &s.pages), true);
    let mut base = added(site, &[batch], false);
    base.extend(all.iter().filter(|s| s.unplaced).flat_map(|s| &s.pages));
    orders.push(base);
    for row in &rows {
        whole(&all, row, &mut orders);
    }
    for row in set_orders(n) {
        orders.push(
            row.iter()
                .flat_map(|&s| &all[s].inner[0].pages)
                .copied()
                .collect(),
        );
    }
    // Every two sets that follow each other in a row, loaded early together: the first and second, the
    // third and fourth; and the second and third, the fourth and fifth.
    let pairs: Vec<(usize, usize)> = (0..n)
        .flat_map(|a| (0..n).map(move |b| (a, b)))
        .filter(|&(a, b)| a != b && may_mix(&all[a], &all[b]))
        .collect();
    let mixed: HashMap<(usize, usize), Vec<Vec<usize>>> = pairs
        .into_par_iter()
        .map(|(a, b)| {
            let ways = early.ways(site, &all, &[a, b])?;
            let ways: Vec<Vec<usize>> = ways
                .into_iter()
                .filter(|w| parted(w, &all[a].pages))
                .collect();
            Some(((a, b), ways))
        })
        .filter(|m| m.as_ref().is_none_or(|(_, ways)| !ways.is_empty()))
        .collect::<Option<_>>()?;
    for row in &rows {
        for from in 0..2 {
            let (alone, rest) = row.split_at(from.min(n));
            let chunks: Vec<&[usize]> = std::iter::once(alone).chain(rest.chunks(2)).collect();
            let ways = |chunk: &[usize]| match *chunk {
                [a, b] => mixed.get(&(a, b)),
                _ => None,
            };
            let most = chunks.iter().filter_map(|c| ways(c)).map(Vec::len).max();
            for way in 0..most.unwrap_or(0) {
                let mut order = Vec::new();
                for chunk in &chunks {
                    match ways(chunk) {
                        Some(w) => order.extend(&w[way % w.len()]),
                        None => {
                            for &s in *chunk {
                                let inner = &all[s].inner;
                                order.extend(&inner[way % inner.len()].pages);
                            }
                        }
                    }
                }
                orders.push(order);
            }
        }
    }
    Some(orders)
}

/// What `pages` load, by number.
fn loads_of(site: &Site, pages: &[usize], names: &mut HashMap<Loads, usize>) -> BTreeSet<usize> {
    let run = add_batches(
        &site.templates,
        &site.layouts,
        &site.input_dir,
        site.timing,
        &[pages.to_vec()],
        false,
    );
    run.loads
        .into_iter()
        .map(|l| {
            let next = names.len();
            *names.entry(l).or_insert(next)
        })
        .collect()
}

/// Whether the pages of `set` aren't one right after the other in `order`.
fn parted(order: &[usize], set: &[usize]) -> bool {
    let set: HashSet<usize> = set.iter().copied().collect();
    let own = order.iter().map(|t| set.contains(t));
    let own: Vec<bool> = own.collect();
    own.windows(2).filter(|w| w[0] != w[1]).count() > 1
}

/// Whether two sets can be anything but one after the other when they load early.
fn may_mix(a: &Set, b: &Set) -> bool {
    if a.unplaced || b.unplaced {
        return false;
    }
    // One class is added in one go.
    a.classes.len() > 1 || b.classes.len() > 1
}

/// How other sets that load early change the order of some.
struct Early {
    /// The first set, when it has no data files: it loads early with every other.
    base: Vec<usize>,
    /// What each class of each set loads, with its page.
    classes: Vec<Vec<(usize, BTreeSet<usize>)>>,
    /// The engine each class asks for at once.
    engines: Vec<Vec<BTreeSet<usize>>>,
}

impl Early {
    fn new(site: &Site, all: &[Set], names: &mut HashMap<Loads, usize>) -> Early {
        let mut classes = Vec::new();
        let mut engines = Vec::new();
        for set in all {
            let mut own = Vec::new();
            let mut asked = Vec::new();
            for &t in &set.classes {
                let loads = loads_of(site, &[t], names);
                let engine = names
                    .get(&Loads::Engine(format!("{:?}", site.templates[t].engine)))
                    .copied();
                asked.push(engine.into_iter().filter(|e| loads.contains(e)).collect());
                own.push((t, loads));
            }
            classes.push(own);
            engines.push(asked);
        }
        Early {
            base: all
                .iter()
                .find(|s| s.first)
                .map(|s| s.classes.clone())
                .unwrap_or_default(),
            classes,
            engines,
        }
    }

    /// The orders the pages of the sets `of` can come in, all loaded early, their files in that order,
    /// whatever other sets do.
    ///
    /// Another set can only make what these wait for come sooner: a layout, or a layout's engine (a
    /// page's own engine is asked for at once by the page). So when all the others together change no
    /// page's turn, none of them does. Else every choice of those that can is tried.
    fn ways(&self, site: &Site, all: &[Set], of: &[usize]) -> Option<Vec<Vec<usize>>> {
        // A set with no JavaScript data file starts first in any case.
        let mut of = of.to_vec();
        of.sort_by_key(|&s| !all[s].first);
        let uneven = of.len() > 1 && of.iter().any(|&s| uneven(site, &all[s].pages));
        let mut ways = self.ways_started(site, all, &of, false)?;
        if uneven {
            ways.extend(self.ways_started(site, all, &of, true)?);
        }
        Some(once_each(ways))
    }

    /// [`Early::ways`] with `at_once` as in [`early_batch`].
    fn ways_started(
        &self,
        site: &Site,
        all: &[Set],
        of: &[usize],
        at_once: bool,
    ) -> Option<Vec<Vec<usize>>> {
        let own: Vec<usize> = of.iter().flat_map(|&s| &all[s].pages).copied().collect();
        let (none, some): (Vec<usize>, Vec<usize>) = of.iter().partition(|&&s| all[s].first);
        let first = if none.is_empty() {
            &self.base
        } else {
            &all[none[0]].pages
        };
        let mine: HashSet<usize> = own.iter().copied().collect();
        let with = |others: &[usize]| -> Vec<(usize, usize)> {
            let mut batch = early_batch(site, first, some.iter().map(|&s| &all[s].pages), at_once);
            batch.extend(others);
            let run = add_batches(
                &site.templates,
                &site.layouts,
                &site.input_dir,
                site.timing,
                &[batch],
                false,
            );
            let own = run.added.into_iter().filter(|(t, _)| mine.contains(t));
            own.collect()
        };
        let order = |run: Vec<(usize, usize)>| run.into_iter().map(|(t, _)| t).collect();
        let alone = with(&[]);
        if own.len() == 1 {
            return Some(vec![own]);
        }
        let others: Vec<usize> = (0..all.len())
            .filter(|s| !of.contains(s) && !all[*s].first && !all[*s].unplaced)
            .collect();
        let helpers: Vec<usize> = others
            .iter()
            .flat_map(|&s| self.classes[s].iter().map(|(t, _)| *t))
            .collect();
        if with(&helpers) == alone {
            return Some(vec![order(alone)]);
        }
        // What they wait for, and what those that load it wait for in turn.
        let asked: BTreeSet<usize> = of
            .iter()
            .flat_map(|&s| self.engines[s].iter().flatten().copied())
            .collect();
        let mut wanted: BTreeSet<usize> = of
            .iter()
            .flat_map(|&s| &all[s].loads)
            .filter(|l| !asked.contains(l))
            .copied()
            .collect();
        loop {
            let more: Vec<usize> = others
                .iter()
                .flat_map(|&s| &self.classes[s])
                .filter(|(_, loads)| !loads.is_disjoint(&wanted))
                .flat_map(|(_, loads)| loads)
                .filter(|l| !asked.contains(l) && !wanted.contains(l))
                .copied()
                .collect();
            if more.is_empty() {
                break;
            }
            wanted.extend(more);
        }
        // Sets that do the same to these are one choice.
        let mut choices: Vec<Vec<usize>> = Vec::new();
        let mut known: HashSet<BTreeSet<Class>> = HashSet::new();
        for &s in &others {
            let able: Vec<usize> = self.classes[s]
                .iter()
                .filter(|(_, loads)| !loads.is_disjoint(&wanted))
                .map(|(t, _)| *t)
                .collect();
            if !able.is_empty() && known.insert(able.iter().map(|&t| class(site, t)).collect()) {
                choices.push(able);
            }
        }
        if 1usize
            .checked_shl(choices.len() as u32)
            .is_none_or(|ways| ways > MOST_WAYS)
        {
            return None;
        }
        let mut ways: Vec<Vec<usize>> = vec![order(alone)];
        for some in 1..1usize << choices.len() {
            let chosen = (0..choices.len()).filter(|c| some >> c & 1 == 1);
            let others: Vec<usize> = chosen.flat_map(|c| &choices[c]).copied().collect();
            let way = order(with(&others));
            if !ways.contains(&way) {
                ways.push(way);
            }
        }
        Some(ways)
    }
}

/// The orders the pages of set `s` can come in among themselves. When it loads late, that is decided
/// by which of the things it needs are loaded by then: what each of the sets before it left, together.
fn inner_orders(
    site: &Site,
    all: &[Set],
    s: usize,
    has_first: bool,
    early: &Early,
) -> Option<Vec<Inner>> {
    let set = &all[s];
    let mut inner: Vec<Inner> = Vec::new();
    let mut add = |pages: Vec<usize>, after: Option<&BTreeSet<usize>>| {
        let at = match inner.iter().position(|i| i.pages == pages) {
            Some(at) => at,
            None => {
                inner.push(Inner {
                    pages,
                    after: Vec::new(),
                });
                inner.len() - 1
            }
        };
        inner[at].after.extend(after.cloned());
    };
    if !set.first {
        // What can be loaded, with sets that load it.
        let own = |other: &Set| -> BTreeSet<usize> { &other.loads & &set.loads };
        let mut found: BTreeMap<BTreeSet<usize>, Vec<usize>> = BTreeMap::new();
        found.insert(
            if has_first {
                own(&all[0])
            } else {
                BTreeSet::new()
            },
            if has_first { vec![0] } else { Vec::new() },
        );
        if set.classes.len() > 1 {
            for (o, other) in all.iter().enumerate() {
                if o == s || other.first {
                    continue;
                }
                let theirs = own(other);
                let more: Vec<_> = found
                    .iter()
                    .map(|(loaded, by)| {
                        let mut by = by.clone();
                        by.push(o);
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
        }
        for (loaded, by) in &found {
            let mut batches: Vec<Vec<usize>> = by.iter().map(|&o| all[o].classes.clone()).collect();
            if batches.is_empty() {
                batches.push(Vec::new());
            }
            let before: usize = batches.iter().map(Vec::len).sum();
            batches.push(set.pages.clone());
            for apart in [false, true] {
                if !apart || uneven(site, &set.pages) {
                    add(added(site, &batches, apart).split_off(before), Some(loaded));
                }
            }
        }
    }
    if !set.unplaced {
        for way in early.ways(site, all, &[s])? {
            add(way, None);
        }
    }
    Some(inner)
}

/// The sets of `row` whole, one after another, as often as it takes for each two that follow each other
/// to be in every order they can have then.
fn whole(all: &[Set], row: &[usize], orders: &mut Vec<Vec<usize>>) {
    // Which of its orders `next` can have when it comes after `set`.
    let after = |set: usize, next: usize| -> Vec<usize> {
        let (set, next) = (&all[set], &all[next]);
        let there = &set.loads & &next.loads;
        let fits =
            |i: &Inner| next.first || i.after.iter().any(|l| set.unplaced || there.is_subset(l));
        let fit: Vec<usize> = (0..next.inner.len())
            .filter(|&i| fits(&next.inner[i]))
            .collect();
        if fit.is_empty() { vec![0] } else { fit }
    };
    let mut wanted: HashSet<(usize, usize, usize)> = HashSet::new();
    for (at, w) in row.windows(2).enumerate() {
        for next in after(w[0], w[1]) {
            wanted.extend((0..all[w[0]].inner.len()).map(|own| (at, own, next)));
        }
    }
    if row.len() == 1 {
        let inner = &all[row[0]].inner;
        orders.extend(inner.iter().map(|i| i.pages.clone()));
        return;
    }
    let order = |chosen: &[usize]| -> Vec<usize> {
        let sets = row.iter().zip(chosen);
        sets.flat_map(|(&s, &i)| &all[s].inner[i].pages)
            .copied()
            .collect()
    };
    // Each time round has at least the first pair that is wanted: nothing before it is, so its first
    // set is free to be as that pair wants it.
    while !wanted.is_empty() {
        let mut chosen: Vec<usize> = Vec::new();
        for (at, &s) in row.iter().enumerate() {
            let score = |&i: &usize| {
                let before = at > 0 && wanted.contains(&(at - 1, chosen[at - 1], i));
                let next = (0..row.get(at + 1).map_or(0, |&n| all[n].inner.len()))
                    .any(|n| wanted.contains(&(at, i, n)));
                (before, next)
            };
            // The first of the best.
            let best = (0..all[s].inner.len()).rev().max_by_key(score);
            chosen.push(best.unwrap_or(0));
        }
        for at in 0..row.len() - 1 {
            wanted.remove(&(at, chosen[at], chosen[at + 1]));
        }
        orders.push(order(&chosen));
    }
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::order::{DateSource, OrderEngine};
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
        names(site, &load_orders(site).expect("orders"))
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

    /// The orders put together for many sets, checked against every order there is: whichever two
    /// pages a list has, whether one comes right after the other, and which of three is between the
    /// other two, is as in 11ty in some order for each way it is in 11ty.
    #[test]
    fn what_can_be_told_of_a_list_is_covered() {
        for site in [mix(), languages(4)] {
            let mut sets: BTreeMap<SetOf, Vec<usize>> = BTreeMap::new();
            for (i, set) in site.sets.iter().enumerate() {
                sets.entry(*set).or_default().push(i);
            }
            let first = sets.remove(&SetOf::NoFiles).unwrap_or_default();
            let sets: Vec<Vec<usize>> = sets.into_values().collect();
            let real = every_order(&site, &first, &sets);
            let tried = covering_orders(&site, first.clone(), sets.clone()).expect("orders");
            // Whichever sets a template keeps.
            let every: Vec<&Vec<usize>> = std::iter::once(&first).chain(&sets).collect();
            for keep in 1..1usize << every.len() {
                let kept: HashSet<usize> = (0..every.len())
                    .filter(|s| keep >> s & 1 == 1)
                    .flat_map(|s| every[s])
                    .copied()
                    .collect();
                let told = |orders: &[Vec<usize>]| {
                    let (mut next, mut order, mut ends) =
                        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
                    for o in orders {
                        let own: Vec<usize> =
                            o.iter().copied().filter(|t| kept.contains(t)).collect();
                        next.extend(own.windows(2).map(|w| (w[0], w[1])));
                        ends.extend(own.first().map(|t| (*t, true)));
                        ends.extend(own.last().map(|t| (*t, false)));
                        for (i, x) in own.iter().enumerate() {
                            order.extend(own[i + 1..].iter().map(|y| (*x, *y)));
                        }
                    }
                    (next, order, ends)
                };
                let (real, tried) = (told(&real), told(&tried));
                let shown = |p: Vec<(usize, usize)>| {
                    names(
                        &site,
                        &p.iter().map(|(x, y)| vec![*x, *y]).collect::<Vec<_>>(),
                    )
                };
                let missed = real.0.difference(&tried.0).copied().collect();
                assert_eq!(shown(missed), BTreeSet::new(), "side by side, {keep:b}");
                let missed = real.1.difference(&tried.1).copied().collect();
                assert_eq!(shown(missed), BTreeSet::new(), "before, {keep:b}");
                assert!(real.2.is_subset(&tried.2), "first or last, {keep:b}");
            }
        }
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
            let orders = load_orders(&site).expect("orders");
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
        let count = |site: Site| load_orders(&site).expect("orders").len();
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
        assert_eq!([2, 4, 6, 30].map(|n| count(layout(n))), [4, 96, 41, 167]);
        assert_eq!([2, 4, 6, 30].map(|n| count(languages(n))), [4, 96, 41, 167]);
    }
}
