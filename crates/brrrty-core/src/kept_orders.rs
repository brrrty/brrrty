//! Orders made up for a list in which some pages never change places.
//!
//! 11ty may add most pages of a site in any order, but some come one way round whatever loads first:
//! two pages of one folder, of which only the first has a tag that others share. [`any_orders`] puts
//! any page before any other, so a menu that shows such a pair would be refused for an order 11ty
//! never gives.
//!
//! Here each order keeps those pairs. Whichever pages a template keeps of the list, what these orders
//! must show of them is known, and orders are added until all of it is seen ([`Unseen`]):
//! - any page comes right after any other, with none between them but those that always are;
//! - any page is as near to the start and to the end as it can be. So no slice from either end always
//!   has it where it needn't;
//! - any page is between any two others.
//!
//! Each of these leaves out only what no order that keeps the pairs can show.

use std::cmp::Reverse;

use rayon::prelude::*;

use crate::load_orders::any_orders;

/// Which pages of a list always come before which: `first[a]` has those that come after `a`.
///
/// Page `a` only ever comes before a page with a higher number, so the list as it is keeps them all.
pub(crate) struct Kept {
    after: Vec<Bits>,
    before: Vec<Bits>,
    any: bool,
}

impl Kept {
    /// Those of `n` pages for which `always(a, b)`, with `a < b`, says that `a` comes before `b`, and
    /// those that follow from them: with `a` before `b` and `b` before `c`, `a` comes before `c`.
    pub fn of(n: usize, always: impl Fn(usize, usize) -> bool) -> Kept {
        let mut kept = Kept {
            after: vec![Bits::none(n); n],
            before: vec![Bits::none(n); n],
            any: false,
        };
        for a in (0..n).rev() {
            // What comes after each `b` is known by now.
            for b in (a + 1..n).filter(|&b| always(a, b)) {
                let further = kept.after[b].clone();
                kept.after[a].add(b);
                kept.after[a].add_all(&further);
                kept.any = true;
            }
            for b in kept.after[a].iter() {
                kept.before[b].add(a);
            }
        }
        kept
    }

    fn len(&self) -> usize {
        self.after.len()
    }

    /// The pages in the order [`any_orders`] is to number them: those that come before another from the
    /// start, and those that come after one from the middle. Most of its orders go from one side to the
    /// other and close in on the pages between, so where one pair is the wrong way round the others
    /// mostly are too, and turning the order in one place puts all of them right.
    fn seats(&self) -> Vec<usize> {
        let n = self.len();
        let none = Bits::none(n);
        let (mut first, mut second, mut others) = (Vec::new(), Vec::new(), Vec::new());
        for page in 0..n {
            match (
                self.before[page].within(&none),
                self.after[page].within(&none),
            ) {
                (true, true) => others.push(page),
                (true, false) => first.push(page),
                (false, _) => second.push(page),
            }
        }
        // The second of each pair as far along as the first.
        second.sort_by_key(|&p| self.before[p].iter().next());
        let fill = n.div_ceil(2).saturating_sub(first.len()).min(others.len());
        let rest = others.split_off(fill);
        [first, others, second, rest].concat()
    }

    /// `wanted` from place `from` on and then from its start, but that a page waits for those that come
    /// before it. It is mostly in pieces of `wanted`, so most pages keep the one next to them.
    fn turned(&self, wanted: &[usize], from: usize) -> Vec<usize> {
        let mut had = Bits::none(self.len());
        let mut order = Vec::with_capacity(self.len());
        let mut left: Vec<usize> = [&wanted[from..], &wanted[..from]].concat();
        while !left.is_empty() {
            left.retain(|&page| {
                let free = self.before[page].within(&had);
                if free {
                    had.add(page);
                    order.push(page);
                }
                !free
            });
        }
        order
    }
}

/// Orders of a list that keep those pairs, and show all else that can be told of it. The first is the
/// order it is in. `None` when that takes more than `most`: where much is kept, showing the rest can
/// take many times the orders of [`any_orders`].
pub(crate) fn orders_that_keep(kept: &Kept, most: usize) -> Option<Vec<Vec<usize>>> {
    let n = kept.len();
    if !kept.any {
        return Some(any_orders(n));
    }
    let mut unseen = Unseen::of(kept);
    let mut orders: Vec<Vec<usize>> = Vec::new();
    let mut parted = vec![0; n];
    let seats = kept.seats();
    let orders_of_seats = any_orders(n).into_iter().enumerate();
    // The first two are the list as it is and its reverse.
    let all = orders_of_seats.map(|(nth, order)| match nth {
        0 | 1 => order,
        _ => order.into_iter().map(|seat| seats[seat]).collect(),
    });
    for wanted in all {
        // Turned where that shows the most, and parts pages that were parted least: one order can't
        // make up for many that part the same page from its next.
        let as_it_is = kept.turned(&wanted, 0);
        let missed = |order: &[usize]| n + 1 - unseen.shown_by(order);
        let order = if as_it_is == wanted && missed(&wanted) == 0 {
            as_it_is
        } else {
            let turned = (0..n).into_par_iter().map(|from| {
                let order = kept.turned(&wanted, from);
                let cuts = cuts(&wanted, &order);
                let before: usize = cuts.iter().map(|&p| parted[p] * parted[p]).sum();
                // The most is a new one after each page but the last, and both ends.
                ((missed(&order) * 8 + before, from), order)
            });
            let best = turned.min_by_key(|(cost, _)| *cost);
            best.map_or(as_it_is, |(_, turned)| turned)
        };
        for page in cuts(&wanted, &order) {
            parted[page] += 1;
        }
        if unseen.note(&order) {
            orders.push(order);
        }
    }
    while let Some(stages) = unseen.stages_for_one() {
        // Each order has each page next to one other.
        let least = unseen.next.iter().map(Bits::count).max().unwrap_or(0);
        if orders.len() + least.max(1) > most {
            return None;
        }
        // One that shows many at once, or one made for this.
        let packed = (0..8).map(|nth| unseen.packed(nth));
        let best = packed.max_by_key(|o| unseen.shown_by(o));
        let best = best.filter(|o| unseen.shown_by(o) > 0);
        let order = best.unwrap_or_else(|| unseen.staged(&stages));
        if !unseen.note(&order) {
            // Each is made for something unseen, so this can't be.
            debug_assert!(false, "{order:?} shows nothing new");
            return None;
        }
        orders.push(order);
    }
    Some(orders)
}

/// The pages on either side of each place where `order` parts two that are side by side in `wanted`.
fn cuts(wanted: &[usize], order: &[usize]) -> Vec<usize> {
    let mut next = vec![usize::MAX; order.len()];
    for w in order.windows(2) {
        next[w[0]] = w[1];
    }
    let parted = wanted.windows(2).filter(|w| next[w[0]] != w[1]);
    parted.flatten().copied().collect()
}

/// What the orders made so far don't show, of all that some order can that keeps the pairs.
struct Unseen<'a> {
    kept: &'a Kept,
    /// By page: those that have still to come right after it.
    next: Vec<Bits>,
    /// By page: which of its first and its last place it still has to be in.
    places: Vec<Bits>,
    /// By page and a second one: the third ones it has still to be between the second and.
    between: Vec<Bits>,
}

impl<'a> Unseen<'a> {
    fn of(kept: &'a Kept) -> Unseen<'a> {
        let n = kept.len();
        let some = |holds: &dyn Fn(usize) -> bool| {
            let mut bits = Bits::none(n);
            (0..n).filter(|&i| holds(i)).for_each(|i| bits.add(i));
            bits
        };
        // Whether `a` can come before `b`.
        let can = |a: usize, b: usize| a != b && !kept.after[b].has(a);
        let next = (0..n).map(|a| some(&|b| can(a, b))).collect();
        let places = (0..n).map(|a| {
            let last = n - 1 - kept.after[a].count();
            some(&|place| place == kept.before[a].count() || place == last)
        });
        let places = places.collect();
        let mut between = Vec::with_capacity(n * n);
        for b in 0..n {
            for a in 0..n {
                let in_order = |a, c| can(a, b) && can(b, c) && can(a, c);
                between.push(some(&|c| in_order(a, c) || in_order(c, a)));
            }
        }
        Unseen {
            kept,
            next,
            places,
            between,
        }
    }

    /// How many pages come right after another, first or last for the first time in `order`.
    fn shown_by(&self, order: &[usize]) -> usize {
        let new = |w: &&[usize]| self.next[w[0]].has(w[1]);
        let ends = [0, order.len() - 1].map(|at| usize::from(self.places[order[at]].has(at)));
        order.windows(2).filter(new).count() + ends[0] + ends[1]
    }

    /// Whether `order` shows something new, which is then seen.
    fn note(&mut self, order: &[usize]) -> bool {
        let n = order.len();
        let mut new = false;
        let mut earlier = Bits::none(n);
        let mut later = Bits::none(n);
        order.iter().for_each(|&p| later.add(p));
        for (place, &page) in order.iter().enumerate() {
            later.remove(page);
            new |= self.places[page].remove(place);
            // Those after it, for as long as all between always are.
            let mut middle = Bits::none(n);
            for &next in &order[place + 1..] {
                if self.next[page].has(next) && middle.within(&self.kept.before[next]) {
                    new |= self.next[page].remove(next);
                }
                if !self.kept.after[page].has(next) {
                    break;
                }
                middle.add(next);
            }
            for (other, side) in [(&earlier, &later), (&later, &earlier)] {
                for a in other.iter() {
                    new |= self.between[page * n + a].remove_all(side);
                }
            }
            earlier.add(page);
        }
        new
    }

    /// The stages of an order that shows one thing still to be seen: each page's number, lowest first.
    fn stages_for_one(&self) -> Option<Vec<u8>> {
        let n = self.kept.len();
        let first = |of: &[Bits]| {
            let mut all = of.iter().enumerate();
            all.find_map(|(i, bits)| Some((i, bits.iter().next()?)))
        };
        let (before, after) = (&self.kept.before, &self.kept.after);
        if let Some((a, b)) = first(&self.next) {
            // What comes before either, `a`, those always between them, and `b`.
            let stage = |p: usize| match p {
                _ if p == a => 1,
                _ if p == b => 3,
                _ if before[b].has(p) && after[a].has(p) => 2,
                _ if before[b].has(p) || before[a].has(p) => 0,
                _ => 4,
            };
            return Some((0..n).map(stage).collect());
        }
        if let Some((page, place)) = first(&self.places) {
            // What comes before it, and as many more as make up its place: none or all.
            let more = place - before[page].count();
            let others: Vec<usize> = (0..n).collect();
            let others = self.kept.turned(&others, 0);
            let free = |p: &usize| *p != page && !before[page].has(*p) && !after[page].has(*p);
            let mut stages = vec![3; n];
            before[page].iter().for_each(|p| stages[p] = 0);
            stages[page] = 2;
            for p in others.into_iter().filter(free).take(more) {
                stages[p] = 1;
            }
            return Some(stages);
        }
        let (at, c) = first(&self.between)?;
        let (b, a) = (at / n, at % n);
        let can = |a: usize, b: usize| !after[b].has(a);
        let a = match can(a, b) && can(b, c) && can(a, c) {
            true => a,
            false => c,
        };
        // `a` and what must come before it or `b`, then `b`, then `c`. Any other goes to the side that
        // has `b` between it and the most that it still has to be between.
        let mut sides = [Bits::none(n), Bits::none(n)];
        let forced = |p: usize| p == a || before[a].has(p) || before[b].has(p);
        (0..n).for_each(|p| sides[usize::from(!forced(p))].add(p));
        sides[1].remove(b);
        for p in (0..n).filter(|&p| p != b && p != c && !forced(p)) {
            let unseen = &self.between[b * n + p];
            let better = unseen.common(&sides[1]) > unseen.common(&sides[0]);
            if better && before[p].within(&sides[0]) {
                sides[1].remove(p);
                sides[0].add(p);
            }
        }
        let stage = |p: usize| match p {
            _ if p == b => 1,
            _ if sides[0].has(p) => 0,
            _ => 2,
        };
        Some((0..n).map(stage).collect())
    }

    /// An order that brings together many of those that have still to be, from one that has still to
    /// be first to one that has still to be last: the `nth` of each.
    fn packed(&self, nth: usize) -> Vec<usize> {
        let n = self.kept.len();
        let (before, after) = (&self.kept.before, &self.kept.after);
        let pick = |at: &dyn Fn(usize) -> usize, not: Option<usize>| {
            let left = (0..n).filter(|&p| self.places[p].has(at(p)) && Some(p) != not);
            let left: Vec<usize> = left.collect();
            (!left.is_empty()).then(|| left[nth * 7 % left.len()])
        };
        let mut stages = vec![2; n];
        let last = pick(&|p| n - 1 - after[p].count(), None);
        if let Some(last) = last {
            stages[last] = 3;
            after[last].iter().for_each(|p| stages[p] = 4);
        }
        let first = pick(&|p| before[p].count(), last);
        if let Some(first) = first.filter(|&f| last.is_none_or(|l| !after[l].has(f))) {
            before[first].iter().for_each(|p| stages[p] = 0);
            stages[first] = 1;
        }
        self.staged(&stages)
    }

    /// An order in those stages, with as much in it that is still to be seen as comes easily.
    fn staged(&self, stages: &[u8]) -> Vec<usize> {
        let n = stages.len();
        let mut had = Bits::none(n);
        let mut left = Bits::none(n);
        (0..n).for_each(|p| left.add(p));
        let mut order: Vec<usize> = Vec::with_capacity(n);
        let mut comes_after = vec![0; n];
        for next in &self.next {
            next.iter().for_each(|p| comes_after[p] += 1);
        }
        while order.len() < n {
            let free = left.iter().filter(|&p| self.kept.before[p].within(&had));
            let best = free.min_by_key(|&p| {
                let follows = order.last().is_some_and(|l| self.next[*l].has(p));
                let to_come = self.next[p].common(&left);
                // One that others wait to be followed by is kept for those.
                let start = if follows { 0 } else { comes_after[p] };
                (stages[p], !follows, to_come == 0, start, Reverse(to_come))
            });
            // The first of those left waits for none of the others.
            let Some(page) = best else { break };
            left.remove(page);
            had.add(page);
            order.push(page);
        }
        order
    }
}

/// A set of small numbers.
#[derive(Clone)]
struct Bits(Vec<u64>);

impl Bits {
    /// None of those below `n`.
    fn none(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }

    fn add(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    fn has(&self, i: usize) -> bool {
        self.0[i / 64] >> (i % 64) & 1 == 1
    }

    fn add_all(&mut self, others: &Bits) {
        for (own, other) in self.0.iter_mut().zip(&others.0) {
            *own |= other;
        }
    }

    /// Whether it was there.
    fn remove(&mut self, i: usize) -> bool {
        let had = self.has(i);
        self.0[i / 64] &= !(1 << (i % 64));
        had
    }

    /// Whether any of them was there.
    fn remove_all(&mut self, others: &Bits) -> bool {
        let mut had = false;
        for (own, other) in self.0.iter_mut().zip(&others.0) {
            had |= *own & other != 0;
            *own &= !other;
        }
        had
    }

    fn within(&self, others: &Bits) -> bool {
        self.0.iter().zip(&others.0).all(|(a, b)| a & !b == 0)
    }

    /// How many are in both.
    fn common(&self, others: &Bits) -> usize {
        let both = self.0.iter().zip(&others.0);
        both.map(|(a, b)| (a & b).count_ones() as usize).sum()
    }

    fn count(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(at, &word)| {
            let mut word = word;
            std::iter::from_fn(move || {
                let bit = (word != 0).then(|| word.trailing_zeros() as usize)?;
                word &= word - 1;
                Some(at * 64 + bit)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_orders::tests::{numbers, told};

    /// Each order that keeps the pairs.
    fn every(kept: &Kept) -> Vec<Vec<usize>> {
        fn add(kept: &Kept, order: &mut Vec<usize>, all: &mut Vec<Vec<usize>>) {
            if order.len() == kept.len() {
                all.push(order.clone());
            }
            for p in 0..kept.len() {
                if !order.contains(&p) && kept.before[p].iter().all(|b| order.contains(&b)) {
                    order.push(p);
                    add(kept, order, all);
                    order.pop();
                }
            }
        }
        let mut all = Vec::new();
        add(kept, &mut Vec::new(), &mut all);
        all
    }

    /// Pairs that some orders of `n` pages agree on.
    fn some_kept(n: usize, orders: usize, any: &mut impl FnMut(usize) -> usize) -> Kept {
        let places: Vec<Vec<usize>> = (0..orders)
            .map(|_| {
                let mut place: Vec<usize> = (0..n).collect();
                // Some change little, so that more is kept.
                for _ in 0..any(2 * n) {
                    let at = any(n);
                    place.swap(at, any(n));
                }
                place
            })
            .collect();
        Kept::of(n, |a, b| places.iter().all(|p| p[a] < p[b]))
    }

    /// Against every order that keeps the pairs, whichever pages a template keeps.
    #[test]
    fn all_that_can_be_told_of_the_other_pages_is_seen() {
        let mut any = numbers(1142);
        let mut pairs = 0;
        for nth in 0..150 {
            let n = 1 + any(7);
            let orders = 1 + any(3);
            let kept = some_kept(n, orders, &mut any);
            pairs += usize::from(kept.any);
            let made = orders_that_keep(&kept, usize::MAX).unwrap();
            let real = every(&kept);
            assert_eq!(made[0], (0..n).collect::<Vec<_>>(), "{nth}");
            let one_of_them = made.iter().all(|o| real.contains(o));
            assert!(one_of_them, "{nth}: a pair the other way round");
            for some in 0..1usize << n {
                let shown: Vec<bool> = (0..n).map(|p| some >> p & 1 == 1).collect();
                let (real, made) = (told(&real, &shown), told(&made, &shown));
                assert_eq!(real, made, "{nth}: {shown:?}");
            }
        }
        assert!(pairs > 80, "{pairs}");
    }

    /// Each is a render of every page that reads the list, so few pairs must take few more, and many
    /// be given up on.
    #[test]
    fn keeping_a_few_pairs_takes_few_more_orders() {
        for n in [25, 60, 107] {
            let free = any_orders(n).len();
            let count = |kept: Kept, most| orders_that_keep(&kept, most).map(|o| o.len());
            let one = count(Kept::of(n, |a, b| (a, b) == (4, 5)), usize::MAX);
            let two = |a, b| (a, b) == (2, 3) || (a, b) == (n / 2, n / 2 + 7);
            let two = count(Kept::of(n, two), usize::MAX);
            let some = count(Kept::of(n, |a, b| b == a + 1 && a % 30 == 3), usize::MAX);
            println!("{n}: {free} with none kept, {one:?}, {two:?}, {some:?}");
            for made in [one, two, some] {
                assert!(made.unwrap() <= free + free / 8, "{n}: {made:?} of {free}");
            }
            // Folders of nine pages, each in file order.
            let much = Kept::of(n, |a, b| a / 9 == b / 9);
            assert_eq!(count(much, free + free / 8), None, "{n}");
        }
    }
}
