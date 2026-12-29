//! Which orders of several lists a page is tried in together.
//!
//! A page may read two lists whose order 11ty doesn't fix, and pair them by position: a menu per
//! language, with a link to the page in the same place in the other one. Lists whose orders are
//! 11ty's go together by the order that gives them. One whose orders were made up for it alone goes
//! with no order of another, so these are put together until each of its pages has been in the same
//! place as each page of the other, counted from the start and from the end, and in a place before
//! and after it ([`together`]).

use std::collections::{BTreeSet, HashSet};

/// The orders of one list.
#[derive(Clone, Copy)]
pub(crate) struct Orders<'a> {
    /// The different ones, as the numbers of its pages.
    pub lists: &'a [Vec<usize>],
    /// Which of them each order gives.
    pub by_order: &'a [usize],
    /// See [`crate::ListInOrders::made_up`].
    pub made_up: bool,
}

/// Which of its lists each of `read` has in each try. `None`: more tries than `most`, or it isn't
/// known which orders go together.
pub(crate) fn together(read: &[Orders<'_>], most: usize) -> Option<Vec<Vec<usize>>> {
    let units = units(read)?;
    let mut pairs = Vec::new();
    for (b, second) in units.iter().enumerate() {
        for (a, first) in units[..b].iter().enumerate() {
            for &x in &first.of {
                for &y in &second.of {
                    if apart_by_chance(&read[x], &read[y]) {
                        return None;
                    }
                    pairs.push(Pair::of(read, (a, x), (b, y)));
                }
            }
        }
    }
    let mut unused: Vec<Vec<bool>> = units.iter().map(|u| vec![true; u.rows.len()]).collect();
    let mut tries: Vec<Vec<usize>> = Vec::new();
    let mut had = HashSet::new();
    // A long list has each page in each place once as its orders go by. So another list that stays as
    // it is meanwhile has each of its own beside each of them, and only its other orders are left.
    let longest = (0..units.len())
        .rev()
        .max_by_key(|&u| units[u].rows.len())?;
    let mut held: Vec<Option<usize>> = vec![None; units.len()];
    loop {
        // Every order of every list first, then what they left out.
        let mut chosen: Vec<Option<usize>> = vec![None; units.len()];
        if !unused.iter().flatten().any(|u| *u) {
            let Some((a, b)) = pairs.iter().find_map(|p| p.brings_a_missing_one(&units)) else {
                return Some(tries);
            };
            chosen[a.0] = Some(a.1);
            chosen[b.0] = Some(b.1);
        } else if let Some(row) = unused[longest].iter().position(|u| *u) {
            chosen[longest] = Some(row);
            for u in 0..units.len() {
                if u == longest || unused[u].contains(&true) {
                    continue;
                }
                if held[u].is_none() {
                    let left: Vec<usize> = (0..units[longest].rows.len())
                        .filter(|&r| unused[longest][r])
                        .collect();
                    let new = |&row: &usize| newly_beside(&pairs, &units, (u, row), longest, &left);
                    let rows = 0..units[u].rows.len();
                    held[u] = rows.max_by_key(|r| (new(r), std::cmp::Reverse(*r)));
                }
                chosen[u] = held[u];
            }
        }
        for u in 0..units.len() {
            if chosen[u].is_some() {
                continue;
            }
            let any_unused = unused[u].contains(&true);
            let new = |row: usize| -> usize {
                let with = pairs.iter().filter_map(|p| p.rows(u, row, &chosen));
                with.map(|(p, x, y)| p.newly(&units, x, y)).sum()
            };
            let rows = (0..units[u].rows.len()).filter(|&r| unused[u][r] || !any_unused);
            // The first of the best.
            let best = rows.map(|r| (new(r), std::cmp::Reverse(r))).max();
            chosen[u] = best.map(|(_, r)| r.0);
        }
        let chosen: Vec<usize> = chosen.into_iter().collect::<Option<_>>()?;
        for (unused, &row) in unused.iter_mut().zip(&chosen) {
            unused[row] = false;
        }
        for p in &mut pairs {
            p.note(&units, chosen[p.a.0], chosen[p.b.0]);
        }
        let mut which = vec![0; read.len()];
        for (unit, &row) in units.iter().zip(&chosen) {
            for (&l, &at) in unit.of.iter().zip(&unit.rows[row]) {
                which[l] = at;
            }
        }
        if had.insert(which.clone()) {
            tries.push(which);
        }
        if tries.len() > most {
            return None;
        }
    }
}

/// Whether a page of the one is in no place that a page of the other has, though it can be: one whose
/// orders are made up can be in any place from its first to its last, and these may skip some.
fn apart_by_chance(x: &Orders<'_>, y: &Orders<'_>) -> bool {
    // By page, the places it has, and those it can have.
    let places = |l: &Orders<'_>, end: bool| {
        let mut places: Vec<BTreeSet<usize>> = Vec::new();
        for list in l.lists {
            for (i, &page) in list.iter().enumerate() {
                places.resize_with(places.len().max(page + 1), BTreeSet::new);
                places[page].insert(if end { list.len() - 1 - i } else { i });
            }
        }
        let can = |had: &BTreeSet<usize>| match (l.made_up, had.first(), had.last()) {
            (true, Some(&first), Some(&last)) => (first..=last).collect(),
            _ => had.clone(),
        };
        let mut both: Vec<_> = places.into_iter().map(|had| (can(&had), had)).collect();
        both.sort();
        both.dedup();
        both
    };
    [false, true].iter().any(|&end| {
        let of_y = places(y, end);
        let of_x = places(x, end);
        let apart = |(can, had): &(BTreeSet<usize>, BTreeSet<usize>)| {
            let mut others = of_y.iter();
            others.any(|(can_y, had_y)| had.is_disjoint(had_y) && !can.is_disjoint(can_y))
        };
        of_x.iter().any(apart)
    })
}

/// How many are seen for the first time when unit `u` stays in the order `row` while `other` goes
/// through `rows`.
fn newly_beside(
    pairs: &[Pair],
    units: &[Unit<'_>],
    (u, row): (usize, usize),
    other: usize,
    rows: &[usize],
) -> usize {
    let mut new = HashSet::new();
    let mut chosen = vec![None; units.len()];
    for &r in rows {
        chosen[other] = Some(r);
        for (n, p) in pairs.iter().enumerate() {
            let Some((p, x, y)) = p.rows(u, row, &chosen) else {
                continue;
            };
            for (end, at) in p.beside(units, x, y).into_iter().enumerate() {
                let at = at.filter(|&at| p.missing[end][at]);
                new.extend(at.map(|at| (n, end, at)));
            }
        }
    }
    new.len()
}

/// Lists whose orders go together.
struct Unit<'a> {
    /// Which of those read.
    of: Vec<usize>,
    /// Which of its lists each of them has, by order.
    rows: Vec<Vec<usize>>,
    read: &'a [Orders<'a>],
}

impl Unit<'_> {
    /// List `l` in the order `row`.
    fn list(&self, l: usize, row: usize) -> &[usize] {
        let at = self.of.iter().position(|o| *o == l).unwrap_or(0);
        &self.read[l].lists[self.rows[row][at]]
    }

    /// The place each of `pages` has in list `l`, by order.
    fn places(
        &self,
        l: usize,
        pages: impl Iterator<Item = usize> + Clone,
    ) -> Vec<Vec<Option<usize>>> {
        let places = |row: usize| {
            let list = self.list(l, row);
            let mut places = vec![None; list.iter().max().map_or(0, |m| m + 1)];
            for (i, &page) in list.iter().enumerate() {
                places[page] = Some(i);
            }
            let place = |page: usize| places.get(page).copied().flatten();
            pages.clone().map(place).collect()
        };
        (0..self.rows.len()).map(places).collect()
    }
}

/// Those with 11ty's orders in one, and each of the others in its own.
fn units<'a>(read: &'a [Orders<'a>]) -> Option<Vec<Unit<'a>>> {
    let (made_up, real): (Vec<usize>, Vec<usize>) = (0..read.len()).partition(|&l| read[l].made_up);
    let mut of: Vec<Vec<usize>> = made_up.into_iter().map(|l| vec![l]).collect();
    if !real.is_empty() {
        of.insert(0, real);
    }
    let unit = |of: Vec<usize>| {
        let orders = read[of[0]].by_order.len();
        // Made when 11ty had added other pages: which order of the one goes with which of the other
        // isn't known.
        if of.iter().any(|&l| read[l].by_order.len() != orders) {
            return None;
        }
        let mut seen = HashSet::new();
        let rows = (0..orders).map(|n| of.iter().map(|&l| read[l].by_order[n]).collect());
        let rows = rows
            .filter(|r: &Vec<usize>| seen.insert(r.clone()))
            .collect();
        Some(Unit { of, rows, read })
    };
    of.into_iter().map(unit).collect()
}

/// Two lists whose orders say nothing of each other, and which of their pages have been in the same
/// place.
struct Pair {
    /// The unit of each, and the list.
    a: (usize, usize),
    b: (usize, usize),
    /// One more than the highest number of a page of `b`.
    width: usize,
    /// By the numbers of the two pages, from the start and then from the end: whether it is still to
    /// be seen.
    missing: [Vec<bool>; 2],
    /// By the same numbers: whether the page of `a` is still to be in a place before the other's, and
    /// in one after it. Nearly always seen by the time the others are, so no order is chosen for them
    /// until then.
    apart: [Vec<bool>; 2],
}

impl Pair {
    fn of(read: &[Orders<'_>], a: (usize, usize), b: (usize, usize)) -> Pair {
        let (x, y) = (&read[a.1], &read[b.1]);
        let width = |l: &Orders<'_>| l.lists.iter().flatten().max().map_or(0, |m| m + 1);
        let (height, width) = (width(x), width(y));
        // The pages each list has in each place.
        let places = |l: &Orders<'_>, end: bool| {
            let mut places: Vec<HashSet<usize>> = Vec::new();
            for list in l.lists {
                places.resize_with(places.len().max(list.len()), HashSet::new);
                for (i, &page) in list.iter().enumerate() {
                    let at = if end { list.len() - 1 - i } else { i };
                    places[at].insert(page);
                }
            }
            places
        };
        let missing = [false, true].map(|end| {
            let mut missing = vec![false; height * width];
            for (p, q) in places(x, end).iter().zip(&places(y, end)) {
                for a in p {
                    for b in q {
                        missing[a * width + b] = true;
                    }
                }
            }
            missing
        });
        // The first and the last place of each page.
        let ends = |l: &Orders<'_>, len: usize| {
            let mut ends: Vec<Option<(usize, usize)>> = vec![None; len];
            for list in l.lists {
                for (i, &page) in list.iter().enumerate() {
                    let (first, last) = ends[page].unwrap_or((i, i));
                    ends[page] = Some((first.min(i), last.max(i)));
                }
            }
            ends
        };
        let mut apart = [vec![false; height * width], vec![false; height * width]];
        let of_b = ends(y, width);
        for (a, p) in ends(x, height).into_iter().enumerate() {
            for (b, q) in of_b.iter().enumerate() {
                if let (Some(p), Some(q)) = (p, q) {
                    apart[0][a * width + b] = p.0 < q.1;
                    apart[1][a * width + b] = p.1 > q.0;
                }
            }
        }
        Pair {
            a,
            b,
            width,
            missing,
            apart,
        }
    }

    /// This pair and the rows of its two units, when one of them is `u` in the order `row` and the
    /// other has been `chosen`.
    fn rows(
        &self,
        u: usize,
        row: usize,
        chosen: &[Option<usize>],
    ) -> Option<(&Pair, usize, usize)> {
        if self.a.0 == u {
            Some((self, row, chosen[self.b.0]?))
        } else if self.b.0 == u {
            Some((self, chosen[self.a.0]?, row))
        } else {
            None
        }
    }

    /// The pages in the same place in these orders, as indexes into `missing`.
    fn beside<'a>(
        &self,
        units: &'a [Unit<'_>],
        x: usize,
        y: usize,
    ) -> [impl Iterator<Item = usize> + use<'a>; 2] {
        let a = units[self.a.0].list(self.a.1, x);
        let b = units[self.b.0].list(self.b.1, y);
        let width = self.width;
        let least = a.len().min(b.len());
        // The last of each, as many as both have, in the same places from the end.
        [(0, 0), (a.len() - least, b.len() - least)].map(|(i, j)| {
            let both = a[i..].iter().zip(&b[j..]);
            both.map(move |(a, b)| a * width + b)
        })
    }

    /// How many are seen for the first time in these orders.
    fn newly(&self, units: &[Unit<'_>], x: usize, y: usize) -> usize {
        let beside = self.beside(units, x, y);
        let both = beside.into_iter().zip(&self.missing);
        both.map(|(at, missing)| at.filter(|&at| missing[at]).count())
            .sum()
    }

    fn note(&mut self, units: &[Unit<'_>], x: usize, y: usize) {
        for (at, missing) in self.beside(units, x, y).into_iter().zip(&mut self.missing) {
            at.for_each(|at| missing[at] = false);
        }
        let (a, b) = (
            units[self.a.0].list(self.a.1, x),
            units[self.b.0].list(self.b.1, y),
        );
        for (i, p) in a.iter().enumerate() {
            for (j, q) in b.iter().enumerate() {
                if i != j {
                    self.apart[usize::from(i > j)][p * self.width + q] = false;
                }
            }
        }
    }

    /// Orders of the two units that show one still to be seen, and the most others.
    fn brings_a_missing_one(&self, units: &[Unit<'_>]) -> Option<((usize, usize), (usize, usize))> {
        let first =
            |of: &[Vec<bool>; 2]| (0..2).find_map(|n| Some((n, of[n].iter().position(|m| *m)?)));
        let beside = first(&self.missing);
        let (which, at) = beside.or_else(|| first(&self.apart))?;
        let place = |list: &[usize], page: usize| {
            let i = list.iter().position(|p| *p == page)?;
            let from_end = beside.is_some() && which == 1;
            Some(if from_end { list.len() - 1 - i } else { i })
        };
        // The orders of each that have the page, by its place.
        let rows = |(u, l): (usize, usize), page: usize| -> Vec<(usize, usize)> {
            let unit = &units[u];
            (0..unit.rows.len())
                .filter_map(|r| Some((place(unit.list(l, r), page)?, r)))
                .collect()
        };
        let (xs, ys) = (rows(self.a, at / self.width), rows(self.b, at % self.width));
        let shows = |i: usize, j: usize| match (beside, which) {
            (Some(_), _) => i == j,
            (None, 0) => i < j,
            (None, _) => i > j,
        };
        let both = xs.iter().flat_map(|&(i, x)| {
            let ys = ys.iter().filter(move |(j, _)| shows(i, *j));
            ys.map(move |&(_, y)| (x, y))
        });
        let (x, y) = match beside {
            Some(_) => both.max_by_key(|&(x, y)| self.newly(units, x, y)),
            // There are few left by now, so counting the first of them is enough to tell the best.
            None => {
                let left: Vec<usize> = (0..self.apart[which].len())
                    .filter(|&at| self.apart[which][at])
                    .take(256)
                    .collect();
                let of_a = units[self.a.0].places(self.a.1, left.iter().map(|at| at / self.width));
                let of_b = units[self.b.0].places(self.b.1, left.iter().map(|at| at % self.width));
                both.max_by_key(|&(x, y)| {
                    let both = of_a[x].iter().zip(&of_b[y]);
                    both.filter(|(i, j)| matches!((i, j), (Some(i), Some(j)) if shows(*i, *j)))
                        .count()
                })
            }
        }?;
        Some(((self.a.0, x), (self.b.0, y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ListInOrders;

    /// Two lists of any lengths: each page of the one is beside, before and after each of the other,
    /// in a number of tries that leaves room for long menus.
    #[test]
    fn any_two_pages_of_two_lists_are_in_the_same_place() {
        for (n, m) in [
            (1, 1),
            (1, 5),
            (2, 2),
            (3, 7),
            (6, 6),
            (9, 8),
            (25, 40),
            (60, 60),
        ] {
            let lists = [n, m].map(|n| ListInOrders::any(&(0..n).collect::<Vec<_>>()).unwrap());
            let read = lists.each_ref().map(|l| Orders {
                lists: &l.lists,
                by_order: &l.by_order,
                made_up: true,
            });
            let tries = together(&read, 10_000).unwrap();
            println!("{n} and {m}: {} tries", tries.len());
            for a in 0..n {
                for b in 0..m {
                    let place = |l: usize, page: usize, t: &[usize]| {
                        let list = &lists[l].lists[t[l]];
                        let at = list.iter().position(|p| *p == page).unwrap();
                        (at, list.len() - 1 - at)
                    };
                    let both = || tries.iter().map(|t| (place(0, a, t), place(1, b, t)));
                    assert!(both().any(|(x, y)| x.0 == y.0), "{a} {b} of {n} {m}");
                    assert!(both().any(|(x, y)| x.1 == y.1), "{a} {b} of {n} {m}");
                    if n > 1 && m > 1 {
                        assert!(both().any(|(x, y)| x.0 < y.0), "{a} {b} of {n} {m}");
                        assert!(both().any(|(x, y)| x.0 > y.0), "{a} {b} of {n} {m}");
                    }
                }
            }
            for (l, list) in lists.iter().enumerate() {
                let had: HashSet<usize> = tries.iter().map(|t| t[l]).collect();
                assert_eq!(had.len(), list.lists.len(), "every order of each");
            }
        }
    }

    /// A section's menu beside the main one takes few more tries than the long menu does alone, which
    /// a page has to be rendered in anyway.
    #[test]
    fn a_short_list_adds_few_tries_to_a_long_one() {
        for (n, m, most) in [(181, 6, 245), (6, 181, 245), (107, 6, 160), (100, 100, 145)] {
            let lists = [n, m].map(|n| ListInOrders::any(&(0..n).collect::<Vec<_>>()).unwrap());
            let read = lists.each_ref().map(|l| Orders {
                lists: &l.lists,
                by_order: &l.by_order,
                made_up: true,
            });
            let tries = together(&read, 10_000).unwrap().len();
            assert!(tries <= most, "{n} and {m}: {tries} tries");
        }
    }
}
