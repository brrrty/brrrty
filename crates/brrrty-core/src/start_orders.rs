//! Which of the orders 11ty may start the pages' computed functions in the order check tries, where
//! there are too many to try each.
//!
//! `load_orders` then makes orders up, so that they cover what can be told of a list. Each costs the
//! check a Node of its own, which loads the site's data and makes every call again, and several show
//! what others do already. A call can only find what the calls before it left. So those are kept
//! that show, between them, all that any of them does of it:
//! - which page comes right before each page (a variable that holds the last one), which is first and
//!   which is last;
//! - how many groups of pages come before each (a count);
//! - which pages are between which others.

use std::collections::{HashMap, HashSet};

/// With more groups of pages that stay together than this, every order is tried.
const MOST_GROUPS: usize = 64;

/// Something an order shows, of the groups by their number.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    /// How many come before this one.
    Place(usize, usize),
    /// One right after the other. `None`: the start, or the end.
    Next(Option<usize>, Option<usize>),
    /// The second between the two others, whichever of those is first.
    Between(usize, usize, usize),
}

/// How many steps [`fewest`] may take.
const MOST_STEPS: usize = 50_000;

/// Those of `orders`, each of the same pages, that show all that any of them does: as few as can be
/// found. The first is one.
pub(crate) fn telling(orders: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let Some(groups) = groups(&orders).filter(|_| (3..=32).contains(&orders.len())) else {
        return orders;
    };
    // By what is shown, the orders that do, a bit each.
    let mut by: HashMap<Shown, u32> = HashMap::new();
    for (n, order) in groups.iter().enumerate() {
        for shown in shown(order) {
            *by.entry(shown).or_default() |= 1 << n;
        }
    }
    let mut each: Vec<u32> = by.into_values().filter(|of| of & 1 == 0).collect();
    each.sort_unstable_by_key(|of| (of.count_ones(), *of));
    // What takes one of some orders is there when something else takes one of fewer of them.
    let mut needs: Vec<u32> = Vec::new();
    for of in each {
        if !needs.iter().any(|n| n & of == *n) {
            needs.push(of);
        }
    }
    let kept = 1 | fewest(&needs);
    let numbered = orders.into_iter().enumerate();
    let kept = numbered.filter(|(n, _)| kept >> n & 1 == 1);
    kept.map(|(_, order)| order).collect()
}

/// The fewest orders that have one of each of `needs`.
fn fewest(needs: &[u32]) -> u32 {
    // The order most of the rest need, again and again, does, if not always with the fewest.
    let mut best = 0;
    loop {
        let left = needs.iter().filter(|n| *n & best == 0);
        let count = |order: &u32| left.clone().filter(|n| *n >> order & 1 == 1).count();
        match (0..32).rev().max_by_key(count).filter(|o| count(o) > 0) {
            Some(order) => best |= 1 << order,
            None => break,
        }
    }
    let mut steps = 0;
    fewer(needs, 0, &mut best, &mut steps);
    best
}

/// Look for fewer than `best` that have all of `kept`.
fn fewer(needs: &[u32], kept: u32, best: &mut u32, steps: &mut usize) {
    *steps += 1;
    if *steps > MOST_STEPS || kept.count_ones() >= best.count_ones() {
        return;
    }
    // One of the orders of the first need that has none yet: the needs with fewest come first.
    let Some(need) = needs.iter().find(|n| *n & kept == 0) else {
        *best = kept;
        return;
    };
    for order in (0..32).filter(|o| need >> o & 1 == 1) {
        fewer(needs, kept | 1 << order, best, steps);
    }
}

/// The orders by groups: pages that come one right after the other in all of them are one group.
/// `None` when there are too many.
fn groups(orders: &[Vec<usize>]) -> Option<Vec<Vec<usize>>> {
    let first = orders.first()?;
    let mut after: HashMap<usize, usize> = first.windows(2).map(|w| (w[0], w[1])).collect();
    for order in &orders[1..] {
        let theirs: HashMap<usize, usize> = order.windows(2).map(|w| (w[0], w[1])).collect();
        after.retain(|page, next| theirs.get(page) == Some(next));
    }
    // By the first page of each group, its number.
    let mut group: HashMap<usize, usize> = HashMap::new();
    let mut before = None;
    for &page in first {
        if before.is_none_or(|b| !after.contains_key(&b)) {
            group.insert(page, group.len());
        }
        before = Some(page);
    }
    let of = |order: &Vec<usize>| order.iter().filter_map(|p| group.get(p).copied()).collect();
    (group.len() <= MOST_GROUPS).then(|| orders.iter().map(of).collect())
}

fn shown(order: &[usize]) -> HashSet<Shown> {
    let mut out = HashSet::new();
    let mut last = None;
    for (at, &group) in order.iter().enumerate() {
        out.insert(Shown::Place(at, group));
        out.insert(Shown::Next(last, Some(group)));
        for &a in &order[..at] {
            let sides = order[at + 1..].iter();
            out.extend(sides.map(|&c| Shown::Between(a.min(c), group, a.max(c))));
        }
        last = Some(group);
    }
    out.insert(Shown::Next(last, None));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permutations(n: usize) -> Vec<Vec<usize>> {
        let Some(last) = n.checked_sub(1) else {
            return vec![Vec::new()];
        };
        let with = |p: Vec<usize>| {
            (0..n).map(move |at| {
                let mut p = p.clone();
                p.insert(at, last);
                p
            })
        };
        permutations(last).into_iter().flat_map(with).collect()
    }

    fn all_shown(orders: &[Vec<usize>]) -> HashSet<Shown> {
        orders.iter().flat_map(|o| shown(o)).collect()
    }

    /// Folders in some orders, each with pages that stay together.
    #[test]
    fn fewer_orders_show_the_same() {
        let whole = |o: &Vec<usize>| o.iter().flat_map(|f| f * 3..f * 3 + 3).collect();
        for (folders, every, most) in [(4, 1, 6), (5, 4, 12), (6, 23, 20)] {
            let some = permutations(folders).into_iter().step_by(every);
            let all: Vec<Vec<usize>> = some.map(|o| whole(&o)).collect();
            let some = telling(all.clone());
            assert!(some.len() <= most, "{} of {}", some.len(), all.len());
            assert_eq!(some[0], all[0]);
            assert!(some.iter().all(|o| all.contains(o)));
            // Of the pages themselves, too.
            assert!(all_shown(&some) == all_shown(&all));
        }
    }

    /// Two folders with JavaScript data files of their own beside pages of several kinds, which wait
    /// for different things (brrrty#1268).
    #[test]
    fn half_the_orders_made_up_for_a_blog_are_enough() {
        let kinds = [
            ("x/a", "md", "home.njk", 5),
            ("x/b", "md", "page.njk", 1),
            ("archive/", "md", "post.njk", 9),
            ("blog/", "md", "post.njk", 4),
            ("x/c", "njk", "home.njk", 8),
            ("x/d", "md", "home.njk", 4),
        ];
        let paths: Vec<(String, &str)> = kinds
            .iter()
            .flat_map(|(at, ext, layout, n)| {
                (0..*n).map(move |i| (format!("{at}{i}.{ext}"), *layout))
            })
            .collect();
        let pages: Vec<(&str, &str)> = paths.iter().map(|(p, l)| (&**p, *l)).collect();
        let layouts = [
            ("home.njk", "base.njk"),
            ("page.njk", "base.njk"),
            ("post.njk", "base.njk"),
            ("base.njk", ""),
        ];
        let mut site = crate::load_orders::tests::site(&pages, &layouts);
        for t in &mut site.templates {
            if t.rel.starts_with("x") && !t.rel.to_string_lossy().contains(['a', 'b']) {
                t.date = crate::order::DateSource::File;
            }
        }
        let all = crate::load_orders::load_orders(&site).expect("orders");
        assert!(!all.every);
        let some = telling(all.orders.clone());
        assert_eq!((all.orders.len(), some.len()), (16, 8));
        let next = |orders: &[Vec<usize>]| -> HashSet<Shown> {
            let shown = all_shown(orders).into_iter();
            shown.filter(|s| !matches!(s, Shown::Place(..))).collect()
        };
        assert!(next(&some) == next(&all.orders));
    }

    #[test]
    fn orders_that_each_show_something_are_all_kept() {
        for orders in [
            vec![vec![0, 1, 2]],
            vec![vec![0, 1, 2], vec![2, 1, 0]],
            vec![vec![0, 1, 2], vec![2, 0, 1], vec![1, 2, 0]],
        ] {
            assert_eq!(telling(orders.clone()), orders);
        }
    }

    /// A page of a folder that loads late may come between those of another.
    #[test]
    fn a_page_among_another_folders_is_a_group_of_its_own() {
        let orders = vec![vec![0, 1, 2, 3], vec![0, 3, 1, 2], vec![3, 0, 1, 2]];
        let of = groups(&orders).expect("few");
        assert_eq!(of, [vec![0, 1, 2], vec![0, 2, 1], vec![2, 0, 1]]);
    }
}
