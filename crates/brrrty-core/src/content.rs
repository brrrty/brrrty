//! Every page's content without its layouts, the way 11ty 3.1.8 makes
//! `templateContent` (`TemplateMap.populateContentDataInMap`).
//!
//! 11ty renders the content of each page one at a time, in the order of its
//! dependency graph, each template's pages in order. Reading the content of
//! a page that isn't rendered yet throws; the template stops there (the
//! pages before stay rendered) and is tried again once, after every other
//! template, in the same order. If a page still reads missing content, 11ty
//! stops the whole build ("contains a circular reference (using
//! collections) to its own templateContent"). Layouts render after all of
//! this, so a layout can read any page's content, its own page's included.
//!
//! Brrrty renders in parallel instead. A page that reads content not
//! rendered yet is a draft: it waits for those pages and renders again when
//! they are done. Each page's content is rendered once and shared, along
//! with the list of pages it read. Then the two passes 11ty would make are
//! replayed from those lists, without rendering anything, to find the pages
//! 11ty would stop on. Those are refused; everything else gets exactly the
//! content 11ty gives it.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use brrrty_js::Value;
use brrrty_js::functions::GivenLists;
use brrrty_js::traps::{self, Content, ContentSource, MayLack, Missing, Outcome, Reads, Reorder};

use crate::any_order::{self, Attempt, Names, Places};
use crate::plugins::bundle::{Bundles, Render};
use crate::plugins::syntaxhighlight::{
    CLASS_TWICE, Error, Record, Recording, Stage, SyntaxHighlight, YAML_ORDER_APART, YamlBefore,
    class_twice,
};
use crate::problem::{Problem, codes};
use crate::render::{Engines, Job, Output, Pipeline, highlight_problem};
use crate::reorders::{Given, Seen, Turns, View};
use crate::templates::{Lang, Writes};

/// One page, as the content renderer sees it.
pub(crate) struct ContentPage<'a> {
    pub job: Job<'a>,
    /// The template's place in 11ty's order.
    pub template: usize,
    pub page_number: Option<usize>,
    /// The page's collection item ([`traps::object_id`]), if it has one.
    pub item: Option<usize>,
    /// Its place in each order of the names it is made from, when that
    /// order isn't known.
    pub places: Option<&'a Places>,
    /// Why its data isn't known, and it is refused with no render.
    pub unknown: Option<Problem>,
    /// 11ty renders it: false for a `permalink` map without `build`.
    pub renderable: bool,
    /// A custom extension's `compile` renders it, at a known place in 11ty's order.
    pub placed: bool,
}

impl ContentPage<'_> {
    /// The page as other pages' problems name it.
    fn label(&self) -> String {
        match self.page_number {
            Some(n) => format!("{} (pagination page {n})", self.job.shown.display()),
            None => self.job.shown.display().to_string(),
        }
    }
}

/// How rendering a page's content ended.
enum State {
    Done {
        content: Value,
        /// Its render reversed the page's `pagination.items` in place, so
        /// its layouts must see the new order.
        reversed: bool,
        /// What its render changed in the page's data, for its layouts.
        writes: Box<Writes>,
        /// Its render resolved to a Buffer (an `addExtension` render function or an async
        /// `11ty.js` `render`).
        buffer: bool,
        /// The pages whose content it read, in the order it read them.
        reads: Vec<usize>,
        /// What its syntax highlighting needs from the pages 11ty renders
        /// before it, and loads for the ones after.
        highlight: Record,
        /// What its render did that makes its content random.
        drawn: crate::random::Drawn,
    },
    /// The page's own problem.
    Failed(Problem),
    /// It read the content of a page that failed or that 11ty doesn't
    /// render.
    Needs(usize),
    /// It waits for content that never comes: these pages.
    Blocked(Vec<usize>),
    /// 11ty doesn't render it.
    Unrendered,
}

/// Content that is final.
enum Final {
    Done(Value),
    Refused,
}

/// The content every page has rendered so far, for pages rendering now.
struct Live {
    ids: Arc<HashMap<usize, usize>>,
    renderable: Vec<bool>,
    /// Each page's [`ContentPage::template`].
    templates: Arc<[usize]>,
    cells: Vec<OnceLock<Final>>,
    /// Each page's item (0 for a page without one).
    items: Vec<usize>,
    /// The items whose content became ready, in order.
    ready: Mutex<Vec<usize>>,
}

impl ContentSource for Live {
    fn ready_since(&self, from: usize) -> Vec<usize> {
        let ready = lock(&self.ready);
        ready.get(from..).map(<[usize]>::to_vec).unwrap_or_default()
    }

    fn content(&self, item: usize) -> Option<Content> {
        let &i = self.ids.get(&item)?;
        if !self.renderable[i] {
            return Some(Content::Refused);
        }
        Some(match self.cells[i].get() {
            Some(Final::Done(v)) => Content::Ready(v.clone()),
            Some(Final::Refused) => Content::Refused,
            None => Content::Pending,
        })
    }
}

/// The content 11ty has once every page's content is rendered: what
/// layouts read.
struct Settled {
    ids: Arc<HashMap<usize, usize>>,
    content: Vec<Option<Value>>,
}

impl ContentSource for Settled {
    fn content(&self, item: usize) -> Option<Content> {
        let &i = self.ids.get(&item)?;
        Some(match &self.content[i] {
            Some(v) => Content::Ready(v.clone()),
            None => Content::Refused,
        })
    }
}

/// Why 11ty's two passes don't give a page its content.
enum Late {
    /// In the second pass, the page read this page's content before it
    /// existed.
    Read(usize),
    /// The page is never rendered: 11ty stopped before it.
    Unreached,
}

/// Every page's content, settled the way 11ty settles it.
pub(crate) struct Contents {
    ids: Arc<HashMap<usize, usize>>,
    labels: Vec<String>,
    shown: Vec<std::path::PathBuf>,
    page_numbers: Vec<Option<usize>>,
    renderable: Vec<bool>,
    states: Vec<State>,
    /// The page has its content once 11ty's two passes are done.
    settled: Vec<bool>,
    late: Vec<Option<Late>>,
    left: Vec<Left>,
    /// Its template is rendered in 11ty's second pass (too).
    twice: Vec<bool>,
}

/// What a page's last render left besides its content and what [`State::Done`] holds.
#[derive(Default)]
struct Left {
    /// The lists it reordered in place.
    made: Vec<Reorder>,
    /// What it read of the `collections`, as far as is known: a custom extension's render says so.
    seen: Reads,
    /// The lists and objects it read from collection items' data.
    through: Reads,
    /// The times and random numbers its functions read.
    draws: traps::Draws,
    /// Each try at it, to the replay check ([`brrrty_js::functions::Unit::id`]).
    units: Vec<u64>,
    /// The lists the config's filters gave each try.
    lists: Vec<GivenLists>,
    /// What it does, in any try, where 11ty has no content yet for a page it reads.
    missing: HashMap<usize, Missing>,
    /// The tries, to tell which of their calls 11ty makes too ([`note_retries`]).
    tries: Vec<brrrty_js::functions::Unit>,
}

/// What a page waits for, and the pages that wait for it.
struct Waits {
    /// For each page, the pages waiting for its content.
    waiters: HashMap<usize, Vec<usize>>,
    /// For each page, how many pages it still waits for.
    count: Vec<usize>,
    /// How many renders are running or about to.
    active: usize,
    /// The pages that render again only once nothing else does ([`Run::draft`]).
    last: Vec<bool>,
    /// Those of them whose content to wait for is there.
    parked: Vec<usize>,
}

impl Waits {
    /// The page has all the content it waited for: whether it can render again now. One that goes
    /// last is parked instead.
    fn wake(&mut self, i: usize) -> bool {
        if self.last[i] {
            self.parked.push(i);
            return false;
        }
        self.active += 1;
        true
    }

    /// A render ended: the parked pages to render now, if it was the last one running.
    fn ended(&mut self) -> Vec<usize> {
        self.active -= 1;
        if self.active > 0 {
            return Vec::new();
        }
        self.active = self.parked.len();
        std::mem::take(&mut self.parked)
    }
}

struct Run<'a, 'p> {
    with: With<'a>,
    pages: &'a [ContentPage<'p>],
    turns: Option<&'a Turns<'a>>,
    /// Whether pages had content before this pass, which Node may have.
    again: bool,
    left: Vec<Mutex<Left>>,
    live: Arc<Live>,
    waits: Mutex<Waits>,
    states: Vec<Mutex<Option<State>>>,
    /// Whether 11ty renders each page with YAML loaded before it.
    yaml: &'a [YamlBefore],
    /// The pages each waiting page waits for, for a page left blocked.
    pending: Vec<Mutex<Vec<usize>>>,
    /// The page to start once a page's first try is over ([`With::library_in_order`]).
    next: Vec<Mutex<Option<usize>>>,
}

impl Run<'_, '_> {
    /// Whether 11ty may render page `i` before it has the content of an item.
    fn may_lack(&self, i: usize) -> MayLack {
        let (ids, templates) = (self.live.ids.clone(), self.live.templates.clone());
        let surely_before = self.with.surely_before.clone();
        Arc::new(move |item| {
            ids.get(&item)
                .is_some_and(|&j| may_lack([(i, templates[i]), (j, templates[j])], &*surely_before))
        })
    }

    /// Render page `i`, which [`Waits::active`] counts already, and then what waited for it.
    fn render<'s>(&'s self, i: usize, scope: &rayon::Scope<'s>) {
        self.draft(i, scope);
        if let Some(j) = lock(&self.next[i]).take() {
            scope.spawn(move |s| self.render(j, s));
        }
        let parked = lock(&self.waits).ended();
        for j in parked {
            scope.spawn(move |s| self.render(j, s));
        }
    }

    /// One try at page `i`. A JavaScript template stops at the first content that isn't there, so
    /// a draft names only one page of all those it reads. Rendering again after each of them would
    /// take a render per page read, so a page whose second draft misses content too waits until
    /// nothing else renders, like the pages 11ty tries again after every other template. That
    /// can't leave a page waiting for good: once nothing renders, all the parked ones do.
    fn draft<'s>(&'s self, i: usize, scope: &rayon::Scope<'s>) {
        crate::data::page_begins();
        let page = &self.pages[i];
        if let Some(problem) = &page.unknown {
            return self.ended(i, State::Failed(problem.clone()), scope);
        }
        let job = Job {
            data: self.turns.and_then(|t| t.data(i)).unwrap_or(page.job.data),
            ..page.job
        };
        let follows = self.turns.is_some_and(|t| t.follows(i));
        let Attempt {
            result,
            reads,
            more: (highlight, mut drawn),
            ..
        } = any_order::render(self.with.names, &job, page.places, |job| {
            // Each try is a render of its own to the replay check.
            let _unit = brrrty_js::functions::UnitGuard::enter_page(
                format!("5 content {}", page.label()),
                i,
            );
            let mut before = std::mem::take(&mut *lock(&self.left[i]));
            if let Some(unit) = brrrty_js::functions::unit() {
                before.units.push(unit.id);
                before.lists.push(unit.lists.clone());
                before.tries.push(unit);
            }
            let draws =
                crate::random::PageGuard::enter(job.shown, format!("content {}", page.label()));
            let _guard = traps::install(self.live.clone());
            traps::start_missing(self.may_lack(i));
            let recording = Recording::start(self.yaml[i].clone());
            let own = brrrty_js::functions::OwnPageGuard::enter(job.data);
            let handed = traps::swap_handed(false);
            let unnamed = traps::swap_unnamed(false);
            let others = traps::swap_reorders(follows.then(Vec::new));
            traps::swap_item_data(self.turns.is_some());
            if let Some(turns) = self.turns {
                traps::start_draws(turns.again().then_some(before.draws));
            }
            let adding = self.with.bundles.map(|b| b.start(Render::Content(i)));
            let result = self.with.pipeline.content(job);
            drop(adding);
            let through = traps::swap_item_data(false);
            let drew = traps::finish_draws();
            let made = traps::swap_reorders(others).unwrap_or_default();
            let unseen = traps::swap_handed(handed) || job.may_read_collections_unseen();
            let unnamed = traps::swap_unnamed(unnamed) || job.feed.is_some();
            drop(own);
            let highlight = recording.finish();
            let drawn = draws.finish();
            let mut seen = drawn.reads.clone();
            seen.all |= unnamed;
            let mut missing = before.missing;
            for (id, what) in traps::finish_missing() {
                let Some(&j) = self.live.ids.get(&id).filter(|&&j| j != i) else {
                    continue;
                };
                if what == Missing::Passed {
                    missing.insert(j, what);
                } else {
                    missing.entry(j).or_insert(what);
                }
            }
            *lock(&self.left[i]) = Left {
                missing,
                made,
                seen,
                through,
                draws: drew,
                units: before.units,
                lists: before.lists,
                tries: before.tries,
            };
            Attempt {
                result,
                reads: traps::take_item_reads(),
                held: self
                    .with
                    .names
                    .is_some_and(|n| n.shows(&drawn.reads) || unseen && !n.held.is_empty()),
                more: (highlight, drawn),
            }
        });
        // A feed reads the collections; so may a JavaScript template, in Node.
        let may_read = self.pages[i].job.may_read_collections_unseen();
        drawn.touched |= may_read;
        drawn.reads.all |= may_read;

        let mut ready = Vec::new();
        let mut pending = Vec::new();
        let mut refused = None;
        for (id, outcome) in reads {
            let Some(&j) = self.live.ids.get(&id) else {
                continue;
            };
            match outcome {
                Outcome::Ready => {
                    if !ready.contains(&j) {
                        ready.push(j);
                    }
                }
                Outcome::Pending => {
                    if !pending.contains(&j) {
                        pending.push(j);
                    }
                }
                Outcome::Refused => {
                    refused.get_or_insert(j);
                }
            }
        }

        // A draft that waited for these pages, they are all done, and it read them as not there
        // again: the content can't be handed to the function that reads it. Rendering again would
        // never end.
        let mut stuck = None;
        if !pending.is_empty() {
            // A draft: wait for the content it read, then render again.
            let mut waits = lock(&self.waits);
            let mut count = 0;
            for &j in &pending {
                if self.live.cells[j].get().is_none() {
                    waits.waiters.entry(j).or_default().push(i);
                    count += 1;
                }
            }
            let mut again = pending.clone();
            again.sort_unstable();
            let mut before = lock(&self.pending[i]);
            let mut seen = before.clone();
            seen.sort_unstable();
            if count == 0 && seen == again {
                stuck = Some(pending[0]);
                if crate::trace::enabled() {
                    let labels: Vec<String> = pending
                        .iter()
                        .take(5)
                        .map(|&j| self.pages[j].label().to_string())
                        .collect();
                    eprintln!(
                        "brrrty: stuck: {} read {} items that stay not handed over, first: {}",
                        self.pages[i].job.shown.display(),
                        pending.len(),
                        labels.join(" ")
                    );
                }
            } else {
                waits.count[i] = count;
                waits.last[i] = !before.is_empty();
                *before = pending;
                drop(before);
                let now = count == 0 && waits.wake(i);
                drop(waits);
                if now {
                    scope.spawn(move |s| self.render(i, s));
                }
                return;
            }
        }

        let state = match (refused, result) {
            (_, _) if stuck.is_some() => {
                let label = &self.pages[stuck.unwrap_or(i)].label();
                State::Failed(
                    Problem::error(
                        codes::CONTENT_UNAVAILABLE,
                        format!(
                            "this page reads `templateContent` of {label}, which is rendered but could not be handed to the JavaScript function reading it"
                        ),
                    )
                    .with_path(self.pages[i].job.shown)
                    .with_help("Brrrty stopped rendering this page again and again. This is a gap in how Brrrty gives a function a collection item's content, not a problem in your site."),
                )
            }
            (Some(j), _) => State::Needs(j),
            (None, Err((p, undefined))) => match (self.with.check)(i, &undefined) {
                Some(named) => State::Failed(named),
                None => State::Failed(p),
            },
            (
                None,
                Ok(Output {
                    html,
                    undefined,
                    js,
                    reversed,
                    buffer,
                    writes,
                }),
            ) => match (self.with.check)(i, &undefined) {
                Some(p) => State::Failed(p),
                None => State::Done {
                    // What a JavaScript template gave, as it gave it.
                    content: js.unwrap_or_else(|| Value::String(html.into())),
                    reversed,
                    writes: Box::new(writes),
                    buffer,
                    reads: ready,
                    highlight,
                    drawn,
                },
            },
        };
        self.ended(i, state, scope);
    }

    /// Page `i` came to its last `state`: the pages that wait for it go on.
    fn ended<'s>(&'s self, i: usize, state: State, scope: &rayon::Scope<'s>) {
        let fin = match &state {
            State::Done { content, .. } => Final::Done(content.clone()),
            _ => Final::Refused,
        };
        *lock(&self.states[i]) = Some(state);
        let done = matches!(fin, Final::Done(_));
        if self.live.cells[i].set(fin).is_ok() && done && self.live.items[i] != 0 {
            if self.again {
                traps::note_content_changed(self.live.items[i]);
            }
            lock(&self.live.ready).push(self.live.items[i]);
        }

        let woken: Vec<usize> = {
            let mut waits = lock(&self.waits);
            let list = waits.waiters.remove(&i).unwrap_or_default();
            list.into_iter()
                .filter(|&j| {
                    waits.count[j] -= 1;
                    waits.count[j] == 0 && waits.wake(j)
                })
                .collect()
        };
        for j in woken {
            scope.spawn(move |s| self.render(j, s));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// See [`With::surely_before`].
pub(crate) type SurelyBefore = Arc<dyn Fn(usize, usize) -> bool + Send + Sync>;

/// Whether page `i` may come before page `j` has content, in 11ty's first pass.
fn may_lack(pages: [(usize, usize); 2], surely_before: &dyn Fn(usize, usize) -> bool) -> bool {
    let [(i, of_i), (j, of_j)] = pages;
    if of_i == of_j {
        j >= i
    } else {
        !surely_before(j, i)
    }
}

/// What every render of the pages uses.
#[derive(Clone, Copy)]
pub(crate) struct With<'a> {
    pub pipeline: &'a Pipeline<'a>,
    /// The orders to try a page in that depends on the names' order.
    pub names: Option<&'a Names<'a>>,
    /// Turns what a page read that nothing defined into its problem, if any.
    pub check: &'a (dyn Fn(usize, &BTreeSet<String>) -> Option<Problem> + Sync),
    pub bundles: Option<&'a Bundles>,
    /// Whether 11ty renders the first page's template before the second's in every order it may
    /// have.
    pub surely_before: &'a SurelyBefore,
    /// The pages the site's own markdown-it renders go one after another, in 11ty's order, which
    /// is known: some page changes a grammar in its Prism for the pages after it.
    pub library_in_order: bool,
}

impl With<'_> {
    /// Whether the page goes to the site's own markdown-it.
    fn uses_library(&self, page: &ContentPage<'_>) -> bool {
        self.pipeline.js_markdown.is_some()
            && match page.job.engines {
                Engines::Markdown { .. } | Engines::MarkdownJs(_) | Engines::JsMarkdown(_) => true,
                Engines::Raw | Engines::Template(_) | Engines::Js(_) | Engines::HtmlJs(_) => false,
            }
    }
}

/// Render the content of every page 11ty renders, in parallel.
/// `highlight` is the syntax highlighting plugin, for any language's templates.
pub(crate) fn render_all(
    with: With<'_>,
    highlight: Option<&SyntaxHighlight>,
    pages: &[ContentPage<'_>],
    mut turns: Option<&mut Turns<'_>>,
) -> Contents {
    let yaml_loads = highlight.map(SyntaxHighlight::yaml_loads);
    let enter = |stage| {
        if let Some(l) = yaml_loads {
            l.enter(stage);
        }
    };
    enter(Stage::Content);
    // Markdown's front matter is highlighted as YAML only when a page 11ty
    // renders before it loaded YAML. Which pages those are is known only
    // once the pages are rendered, so the pages with none are rendered again
    // with it as text, and the pages where that isn't known are refused.
    let mut yaml = vec![YamlBefore::Yes; pages.len()];
    // The previous pass and the pages it renders again: only the pages whose
    // flag flipped, and the pages that read their content, can render
    // differently. The rest keep their first render.
    let mut before: Option<(Contents, Vec<usize>)> = None;
    loop {
        let mut contents = render_pass(with, pages, &yaml, before.take(), turns.as_deref());
        let order = contents.replay(pages);
        let elsewhere = yaml_loads.and_then(|l| l.before_content());
        let needs = |i: usize| contents.needs_yaml(i);
        let unmet = contents.yaml_unmet(&order, pages, elsewhere.as_ref(), needs);
        let mut flipped: Vec<usize> = unmet
            .into_iter()
            .filter_map(|(i, unmet)| {
                // Each page flips once, so this ends.
                (yaml[i] == YamlBefore::Yes).then(|| {
                    yaml[i] = unmet;
                    i
                })
            })
            .collect();
        if !flipped.is_empty() {
            // The pages that read those are rendered again too, by when Node may have loaded YAML
            // that 11ty loads after them.
            let redo = contents.affected(&flipped);
            let readers = |i: usize| redo[i] && yaml[i] == YamlBefore::Yes;
            for (i, before) in contents.yaml_unmet(&order, pages, elsewhere.as_ref(), readers) {
                if before == YamlBefore::No {
                    yaml[i] = before;
                }
            }
        }
        if flipped.is_empty()
            && let Some(turns) = turns.as_deref_mut()
        {
            flipped = contents.next_turns(&order, pages, turns, with.bundles);
        }
        if flipped.is_empty() {
            if let Some(plugin) = highlight {
                contents.refuse_changed_grammars(with, plugin, &order, pages);
                contents.refuse_front_matter_apart(elsewhere.as_ref(), pages);
                contents.refuse_classes_twice(&order, plugin, pages);
            }
            contents.refuse_second_renders(pages);
            contents.refuse_second_counts(pages, &**with.surely_before);
            contents.refuse_caught(pages, &**with.surely_before);
            contents.refuse_kept_lists();
            enter(Stage::Layouts);
            return contents;
        }
        before = Some((contents, flipped));
    }
}

fn render_pass(
    with: With<'_>,
    pages: &[ContentPage<'_>],
    yaml: &[YamlBefore],
    before: Option<(Contents, Vec<usize>)>,
    turns: Option<&Turns<'_>>,
) -> Contents {
    let n = pages.len();
    let again = before.is_some();
    // The pages to render, and the states of the others from the pass before.
    let (redo, mut kept, mut left) = match before {
        Some((b, flipped)) => {
            let redo = b.affected(&flipped);
            (redo, b.states.into_iter().map(Some).collect(), b.left)
        }
        None => (
            vec![true; n],
            (0..n).map(|_| None).collect::<Vec<_>>(),
            (0..n).map(|_| Left::default()).collect(),
        ),
    };
    // All of them before any starts: a feed's render adds to the bundles of its posts, after them.
    if let Some(b) = with.bundles.filter(|_| redo.iter().any(|r| !r)) {
        let again: Vec<Render> = (0..n).filter(|&i| redo[i]).map(Render::Content).collect();
        b.drop_added(&again);
    }
    let ids: HashMap<usize, usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.item.map(|id| (id, i)))
        .collect();
    let ids = Arc::new(ids);
    let live = Arc::new(Live {
        ids: ids.clone(),
        renderable: pages.iter().map(|p| p.renderable).collect(),
        templates: pages.iter().map(|p| p.template).collect(),
        cells: (0..n).map(|_| OnceLock::new()).collect(),
        items: pages.iter().map(|p| p.item.unwrap_or(0)).collect(),
        ready: Mutex::new(Vec::new()),
    });
    let mut states: Vec<Mutex<Option<State>>> = Vec::with_capacity(n);
    for (i, slot) in kept.iter_mut().enumerate() {
        let state = if redo[i] { None } else { slot.take() };
        if let Some(State::Done { content, .. }) = &state {
            let _ = live.cells[i].set(Final::Done(content.clone()));
            if live.items[i] != 0 {
                lock(&live.ready).push(live.items[i]);
            }
        }
        states.push(Mutex::new(state));
    }
    // Before any starts: none may read the content another had, and nothing the earlier renders read
    // is used.
    if again {
        for i in (0..n).filter(|&i| redo[i]) {
            left[i].lists.clear();
            left[i].missing.clear();
            left[i].tries.clear();
            for unit in std::mem::take(&mut left[i].units) {
                brrrty_js::functions::supersede(unit);
            }
            if live.items[i] != 0 {
                traps::note_content_changed(live.items[i]);
            }
        }
    }
    // Those that go one after another, each started by the one before.
    let mut in_line: Vec<usize> = (0..n)
        .filter(|&i| with.library_in_order && with.uses_library(&pages[i]))
        .filter(|&i| pages[i].renderable && redo[i])
        .collect();
    in_line.sort_by_key(|&i| (pages[i].template, i));
    let mut follows = vec![false; n];
    let next: Vec<Mutex<Option<usize>>> = (0..n).map(|_| Mutex::default()).collect();
    for pair in in_line.windows(2) {
        *lock(&next[pair[0]]) = Some(pair[1]);
        follows[pair[1]] = true;
    }
    let run = Run {
        with,
        pages,
        turns,
        again,
        left: left.into_iter().map(Mutex::new).collect(),
        live,
        waits: Mutex::new(Waits {
            waiters: HashMap::new(),
            count: vec![0; n],
            active: (0..n).filter(|&i| pages[i].renderable && redo[i]).count(),
            last: vec![false; n],
            parked: Vec::new(),
        }),
        states,
        yaml,
        pending: (0..n).map(|_| Mutex::new(Vec::new())).collect(),
        next,
    };
    crate::data::pages_begin(lock(&run.waits).active);
    rayon::scope(|s| {
        for (i, p) in pages.iter().enumerate() {
            if p.renderable && redo[i] && !follows[i] {
                let run = &run;
                s.spawn(move |s| run.render(i, s));
            }
        }
    });

    let Run {
        states,
        pending,
        left,
        ..
    } = run;
    let left: Vec<Left> = left
        .into_iter()
        .map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect();
    // A pass made again doesn't follow 11ty's order.
    if !again {
        note_retries(pages, &left);
    }
    let states: Vec<State> = states
        .into_iter()
        .zip(pending)
        .zip(pages)
        .map(|((state, pending), page)| {
            let state = state.into_inner().unwrap_or_else(|e| e.into_inner());
            let pending = pending.into_inner().unwrap_or_else(|e| e.into_inner());
            match state {
                Some(s) => s,
                None if !page.renderable => State::Unrendered,
                None => State::Blocked(pending),
            }
        })
        .collect();
    Contents {
        ids,
        labels: pages.iter().map(ContentPage::label).collect(),
        shown: pages.iter().map(|p| p.job.shown.to_path_buf()).collect(),
        page_numbers: pages.iter().map(|p| p.page_number).collect(),
        renderable: pages.iter().map(|p| p.renderable).collect(),
        states,
        settled: vec![false; n],
        late: (0..n).map(|_| None).collect(),
        left,
        twice: vec![false; n],
    }
}

/// Tells the replay check which renders are the ones 11ty makes after every other page, when a build
/// that renders one page after another made the same calls as 11ty does: each such page is the only
/// one of its template (11ty stops and repeats a whole template), was tried twice, read the content that
/// wasn't there in a template, not in a function, and called nothing after it. Otherwise none, and the replay keeps each page's tries
/// together, which refuses a function that tells the difference.
fn note_retries(pages: &[ContentPage<'_>], left: &[Left]) {
    let retried: Vec<usize> = (0..pages.len())
        .filter(|&i| left[i].tries.len() > 1)
        .collect();
    if retried.is_empty() {
        return;
    }
    let mut templates: HashMap<usize, usize> = HashMap::new();
    for p in pages {
        *templates.entry(p.template).or_default() += 1;
    }
    let as_eleventy = |&i: &usize| {
        templates[&pages[i].template] == 1
            && matches!(&left[i].tries[..], [first, _] if !first.ran_past())
    };
    if retried.iter().all(as_eleventy) {
        for &i in &retried {
            brrrty_js::functions::note_retry(left[i].tries[1].id);
        }
    }
}

impl Contents {
    /// What page `i`'s content render did that makes it random, and the
    /// pages whose content it read; `None` when it has no content.
    pub fn random(&self, i: usize) -> Option<(&crate::random::Drawn, &[usize])> {
        match &self.states[i] {
            State::Done { drawn, reads, .. } => Some((drawn, reads)),
            _ => None,
        }
    }

    /// Whether page `i`'s render read the collection `name`, or may have.
    pub fn shows(&self, i: usize, name: &str) -> bool {
        self.left[i].seen.reads(name)
    }

    /// The lists and objects page `i`'s render read from collection items' data.
    pub fn through(&self, i: usize) -> &Reads {
        &self.left[i].through
    }

    /// The pages that render again when the pages `flipped` do: those, the
    /// pages with no content, and the pages that read the content of any of
    /// them, as far as that goes.
    fn affected(&self, flipped: &[usize]) -> Vec<bool> {
        let mut redo: Vec<bool> = self
            .states
            .iter()
            .map(|s| match s {
                State::Done { drawn, .. } => drawn.reads.all,
                State::Unrendered => false,
                _ => true,
            })
            .collect();
        for &i in flipped {
            redo[i] = true;
        }
        loop {
            let mut grew = false;
            for (i, s) in self.states.iter().enumerate() {
                if let State::Done { reads, .. } = s
                    && !redo[i]
                    && reads.iter().any(|&r| redo[r])
                {
                    redo[i] = true;
                    grew = true;
                }
            }
            if !grew {
                return redo;
            }
        }
    }

    /// Whether page `i` has front matter in Markdown before any YAML of its own.
    fn needs_yaml(&self, i: usize) -> bool {
        matches!(&self.states[i], State::Done { highlight, .. } if highlight.needs_yaml.is_some())
    }

    /// The `wanted` pages that no page 11ty renders before them
    /// (in `order`) loads YAML for, or where that isn't known.
    ///
    /// 11ty adds a JavaScript template to its template map when its
    /// `import()` finishes, so its place among the other templates is
    /// file-read timing: only YAML its own template loaded is surely there
    /// for it, and what it loads may or may not be there for the others.
    ///
    /// `elsewhere` is what YAML loaded outside the pages' content means for them.
    fn yaml_unmet(
        &self,
        order: &[usize],
        pages: &[ContentPage<'_>],
        elsewhere: Option<&YamlBefore>,
        wanted: impl Fn(usize) -> bool,
    ) -> Vec<(usize, YamlBefore)> {
        if elsewhere == Some(&YamlBefore::Yes) {
            return Vec::new();
        }
        let js = |i: usize| {
            matches!(
                pages[i].job.engines,
                Engines::Js(_) | Engines::JsMarkdown(_)
            )
        };
        let loads = |i: usize| matches!(&self.states[i], State::Done { highlight, .. } if highlight.loaded_yaml);
        let loaders: Vec<(usize, usize)> = order
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, i)| loads(i))
            .collect();
        let maybe = |i: usize| matches!(&self.states[i], State::Done { highlight, .. } if highlight.maybe_yaml);
        let mut unmet = Vec::new();
        for (at, &i) in order.iter().enumerate() {
            if !matches!(self.states[i], State::Done { .. }) || !wanted(i) {
                continue;
            }
            let template = pages[i].template;
            let own = |j: usize| pages[j].template == template;
            // A page whose place before this one is known.
            if loaders
                .iter()
                .take_while(|(place, _)| *place < at)
                .any(|&(_, j)| own(j) || (!js(i) && !js(j)))
            {
                continue;
            }
            // One whose place isn't.
            let unknown = loaders.iter().find(|&&(_, j)| !own(j) && (js(i) || js(j)));
            // One before it, or itself, that may have.
            let asked = (order.iter().enumerate())
                .find(|&(place, &j)| maybe(j) && (place <= at || js(i) || js(j)));
            let before = if let Some(&(_, j)) = unknown {
                YamlBefore::Unknown(format!(
                    "{} loads YAML, and which of the two 11ty renders first depends on how fast it loads its JavaScript templates",
                    self.labels[j]
                ))
            } else if let Some((_, &j)) = asked {
                YamlBefore::Unknown(format!(
                    "On {}, your 11ty config uses Prism's YAML without the plugin, and Brrrty can't tell whether that page is the first to load it",
                    self.labels[j]
                ))
            } else {
                elsewhere.cloned().unwrap_or(YamlBefore::No)
            };
            unmet.push((i, before));
        }
        unmet
    }

    /// 11ty's two passes, replayed from what each page read. Gives the
    /// pages in the order 11ty first renders their content.
    fn replay(&mut self, pages: &[ContentPage<'_>]) -> Vec<usize> {
        // Templates in 11ty's order, each with its pages in order.
        let mut order: Vec<usize> = (0..pages.len()).filter(|&i| pages[i].renderable).collect();
        order.sort_by_key(|&i| pages[i].template);
        let mut templates: Vec<Vec<usize>> = Vec::new();
        for i in order {
            match templates.last_mut() {
                Some(t) if pages[t[0]].template == pages[i].template => t.push(i),
                _ => templates.push(vec![i]),
            }
        }
        let missing = |settled: &[bool], i: usize, states: &[State]| match &states[i] {
            State::Done { reads, .. } => reads.iter().copied().find(|&r| !settled[r]),
            _ => None,
        };
        let done = |i: usize, states: &[State]| matches!(states[i], State::Done { .. });

        // First pass: a template stops at its first page that can't render.
        let mut rendered = Vec::new();
        let mut again = Vec::new();
        for (t, template) in templates.iter().enumerate() {
            for &i in template {
                if done(i, &self.states) && missing(&self.settled, i, &self.states).is_none() {
                    self.settled[i] = true;
                    rendered.push(i);
                } else {
                    again.push(t);
                    break;
                }
            }
        }
        // Second pass: where 11ty would stop the build, the page is refused
        // and the rest goes on.
        for t in again {
            for &i in &templates[t] {
                self.twice[i] = true;
                if !done(i, &self.states) {
                    continue;
                }
                match missing(&self.settled, i, &self.states) {
                    None if self.settled[i] => {}
                    None => {
                        self.settled[i] = true;
                        rendered.push(i);
                    }
                    Some(r) => self.late[i] = Some(Late::Read(r)),
                }
            }
        }
        for i in 0..pages.len() {
            if done(i, &self.states) && !self.settled[i] && self.late[i].is_none() {
                self.late[i] = Some(Late::Unreached);
            }
        }
        rendered
    }

    /// Refuses the pages whose tag changes their data in a template 11ty may render twice: the second
    /// render starts from what the first one wrote. It renders a template again when one of its pages
    /// shows content that isn't there yet. Whether it was there isn't always known (next to a
    /// JavaScript template), so showing any page's content counts. Only for pages out of the
    /// collections: the others are refused for any change a tag makes. For `increment` and
    /// `decrement` see [`Contents::refuse_second_counts`].
    fn refuse_second_renders(&mut self, pages: &[ContentPage<'_>]) {
        let changes = |s: &State| matches!(s, State::Done { writes, .. } if writes.changed_by_tag().is_some());
        if !self.states.iter().any(changes) {
            return;
        }
        // By template: a page that shows content (true), or that has no content here (false).
        let mut stops: HashMap<usize, (usize, bool)> = HashMap::new();
        for (i, state) in self.states.iter().enumerate() {
            let shows = match state {
                State::Unrendered => continue,
                State::Done { reads, .. } if reads.is_empty() => continue,
                State::Done { .. } | State::Needs(_) | State::Blocked(_) => true,
                State::Failed(_) => false,
            };
            let stop = stops.entry(pages[i].template).or_insert((i, shows));
            if shows && !stop.1 {
                *stop = (i, true);
            }
        }
        let own =
            |i: usize| matches!(&self.states[i], State::Done { reads, .. } if !reads.is_empty());
        let refused: Vec<(usize, Problem)> = (0..pages.len())
            .filter(|&i| changes(&self.states[i]))
            .filter_map(|i| {
                let &(_, shows) = stops.get(&pages[i].template)?;
                let why = if own(i) {
                    "the page shows the content of other pages (`templateContent`)"
                } else if shows {
                    "another page of its template shows the content of other pages (`templateContent`)"
                } else {
                    "another page of its template has a problem of its own"
                };
                let p = Problem::error(
                    codes::DATA_UNSUPPORTED,
                    self.on_page(i, format!(
                        "a tag here writes to the page's data, and {why}: 11ty may render it twice, the second time with what the first one wrote"
                    )),
                )
                .with_help("11ty builds this page; Brrrty can't match it yet. Have the tag write to the template's scope (`ctx.scopes[0]`) instead of `ctx.environments`, or show that content in a layout: layouts render once, after every page's content.");
                Some((i, self.at(i, p)))
            })
            .collect();
        for (i, p) in refused {
            self.states[i] = State::Failed(p);
        }
    }

    /// Refuses the pages where a function gives a value without content that 11ty may not have
    /// rendered yet, and nothing else on the page has 11ty render it again for that content: it keeps
    /// what the function gave.
    fn refuse_caught(
        &mut self,
        pages: &[ContentPage<'_>],
        surely_before: &(dyn Fn(usize, usize) -> bool + Sync),
    ) {
        let refused: Vec<(usize, Problem)> = (0..pages.len())
            .filter(|&i| matches!(self.states[i], State::Done { .. }))
            .filter_map(|i| {
                let caught = self.left[i].missing.iter().filter_map(|(&j, what)| match what {
                    Missing::Caught(name) => Some((j, name)),
                    Missing::Passed => None,
                });
                let (j, name) = caught
                    .filter(|&(j, _)| {
                        let place = |k: usize| (k, pages[k].template);
                        may_lack([place(i), place(j)], surely_before)
                    })
                    .min()?;
                // Nunjucks wraps the error of a filter or shortcode, and 11ty then stops the build.
                let again = match pages[i].job.engines {
                    Engines::Template(Lang::Nunjucks)
                    | Engines::Markdown {
                        pre: Some(Lang::Nunjucks),
                    } => "",
                    _ => " Or remove the `catch`: 11ty then renders this page again.",
                };
                let p = Problem::error(
                    codes::CONTENT_UNAVAILABLE,
                    format!(
                        "{name} reads `templateContent` of {} and catches errors, and 11ty may not have rendered that page yet: it then gives this page what the `catch` gives",
                        self.labels[j]
                    ),
                )
                .with_help(format!("To have 11ty render the other pages first, add `eleventyImport: {{ collections: [\"all\"] }}` (or the collections this page reads) to its front matter.{again}"));
                Some((i, self.at(i, p)))
            })
            .collect();
        for (i, p) in refused {
            self.states[i] = State::Failed(p);
        }
    }

    /// The pages 11ty may stop at in its first pass, because they show content that may not be there
    /// yet. It then renders their template again, from its first page. Only looked for in the
    /// templates of the pages `of`, and those of what they show.
    fn may_stop(
        &self,
        of: impl Iterator<Item = usize>,
        pages: &[ContentPage<'_>],
        surely_before: &(dyn Fn(usize, usize) -> bool + Sync),
    ) -> Vec<bool> {
        let mut stops: Vec<bool> = (self.states.iter())
            .map(|s| !matches!(s, State::Done { .. } | State::Unrendered))
            .collect();
        let mut by_template: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, p) in pages.iter().enumerate() {
            by_template.entry(p.template).or_default().push(i);
        }
        let mut templates: Vec<usize> = of.map(|i| pages[i].template).collect();
        let mut asked: HashSet<usize> = HashSet::new();
        let mut shows: Vec<(usize, &[usize])> = Vec::new();
        while let Some(t) = templates.pop() {
            if !asked.insert(t) {
                continue;
            }
            for &i in &by_template[&t] {
                if let State::Done { reads, .. } = &self.states[i] {
                    templates.extend(reads.iter().map(|&r| pages[r].template));
                    shows.push((i, reads));
                }
            }
        }
        // The first page of each template that may stop: it and those after it may have no content
        // until the second pass.
        let mut first: HashMap<usize, usize> = HashMap::new();
        loop {
            for (i, _) in stops.iter().enumerate().filter(|(_, stops)| **stops) {
                let f = first.entry(pages[i].template).or_insert(i);
                *f = i.min(*f);
            }
            let there = |r: usize, i: usize| {
                let before = if pages[r].template == pages[i].template {
                    r < i
                } else {
                    surely_before(r, i)
                };
                before && first.get(&pages[r].template).is_none_or(|&f| r < f)
            };
            let mut grew = false;
            for &(i, reads) in &shows {
                if !stops[i] && !reads.iter().all(|&r| there(r, i)) {
                    stops[i] = true;
                    grew = true;
                }
            }
            if !grew {
                return stops;
            }
        }
    }

    /// Refuses the pages with an `increment` or `decrement` that 11ty may render twice: the second
    /// render counts on from the first. Those are the pages of a template up to the last one that
    /// may stop ([`Contents::may_stop`]); the ones after it render once. A page that shows only
    /// content that is there before it, like the posts of a collection, isn't refused. The pages that
    /// show a refused one's content are refused with it.
    fn refuse_second_counts(
        &mut self,
        pages: &[ContentPage<'_>],
        surely_before: &(dyn Fn(usize, usize) -> bool + Sync),
    ) {
        let counter = |s: &State| match s {
            State::Done { writes, .. } => {
                (writes.counters().next()).map(|(key, tag)| format!("`{{% {tag} {key} %}}`"))
            }
            _ => None,
        };
        let counting: Vec<usize> = (0..pages.len())
            .filter(|&i| counter(&self.states[i]).is_some())
            .collect();
        if counting.is_empty() {
            return;
        }
        let stops = self.may_stop(counting.iter().copied(), pages, surely_before);
        let mut last: HashMap<usize, usize> = HashMap::new();
        for i in (0..pages.len()).filter(|&i| stops[i]) {
            let l = last.entry(pages[i].template).or_insert(i);
            *l = i.max(*l);
        }
        let mut refused = Vec::new();
        for i in counting {
            let Some(&stop) = last.get(&pages[i].template).filter(|&&stop| i <= stop) else {
                continue;
            };
            let Some(tag) = counter(&self.states[i]) else {
                continue;
            };
            let why = if stops[i] {
                "in a page that shows the content of other pages (`templateContent`)"
            } else if matches!(self.states[stop], State::Failed(_)) {
                "in a page, and another page of its template has a problem of its own"
            } else {
                "in a page, and another page of its template shows the content of other pages (`templateContent`)"
            };
            let p = Problem::error(
                codes::DATA_UNSUPPORTED,
                self.on_page(i, format!(
                    "{tag} counts {why}: 11ty may render it twice, and the second time counts on from the first"
                )),
            )
            .with_help("11ty builds this page; Brrrty can't match it yet. Count with `assign` and `plus` (`{% assign i = i | plus: 1 %}`) or `forloop.index0`, which start over in each render, or show that content in a layout: layouts render once, after every page's content.");
            refused.push((i, self.at(i, p)));
        }
        let gone = refused.iter().map(|(i, _)| *i).collect();
        for (i, p) in refused {
            self.states[i] = State::Failed(p);
        }
        self.refuse_readers(gone);
    }

    /// Refuses the pages that show the content of others and have a list a filter of the config
    /// keeps and the site reorders. 11ty may start such a page, stop at content that isn't there, and
    /// render it again after every other page, so the list's order follows when it stopped, which
    /// isn't known here.
    fn refuse_kept_lists(&mut self) {
        let mut refused = Vec::new();
        for (i, (state, left)) in self.states.iter().zip(&self.left).enumerate() {
            if !matches!(state, State::Done { reads, .. } if !reads.is_empty()) {
                continue;
            }
            if left.lists.iter().any(GivenLists::any_unsteady) {
                refused.push(i);
                continue;
            }
            // The order check may find more of them, in another order of the pages.
            for (&unit, lists) in left.units.iter().zip(&left.lists) {
                if !lists.is_empty() {
                    brrrty_js::functions::beside_content(unit);
                }
            }
        }
        for &i in &refused {
            let p = Problem::error(
                codes::DATA_UNSUPPORTED,
                self.on_page(i, "the page shows the content of other pages (`templateContent`), and a list that a filter of the config keeps between pages and that is sorted in place: 11ty may render the page twice, and the list's order then follows the pages in between".to_string()),
            )
            .with_help("11ty builds this page; Brrrty can't match it yet. Have the filters sort a copy (`[...list].sort(...)`), or show that content in a layout: layouts render once, after every page's content.");
            self.states[i] = State::Failed(self.at(i, p));
        }
        self.refuse_readers(refused);
    }

    /// Refuses the pages with a fence in a grammar that another page changes, which the site's own
    /// markdown-it highlighted, unless it was given every page's fences in 11ty's `order` and
    /// nothing else used its Prism.
    fn refuse_changed_grammars(
        &mut self,
        with: With<'_>,
        plugin: &SyntaxHighlight,
        order: &[usize],
        pages: &[ContentPage<'_>],
    ) {
        let library = |i: usize| match &self.states[i] {
            State::Done { highlight, .. } => &highlight.library[..],
            _ => &[],
        };
        let refused: Vec<(usize, Problem)> = (0..pages.len())
            .filter_map(|i| {
                let (language, e) = library(i).iter().find_map(|l| l.refused.clone())?;
                let file = pages[i].job.shown;
                Some((i, highlight_problem(e, &language, file, None)))
            })
            .collect();
        if refused.is_empty() {
            return;
        }
        let as_eleventy = || {
            // A page with a problem of its own may have fences that weren't highlighted.
            let all_done = (0..pages.len())
                .filter(|&i| pages[i].renderable && with.uses_library(&pages[i]))
                .all(|i| matches!(self.states[i], State::Done { .. }));
            // Each page once: 11ty may stop a page and start it again, and so does Brrrty, but
            // not at the same place.
            let mut renders = 0;
            let in_order = order.iter().filter(|&&i| !library(i).is_empty()).all(|&i| {
                let here = matches!(library(i), [only] if only.place == renders);
                renders += 1;
                here && !self.twice[i] && with.uses_library(&pages[i])
            });
            all_done
                && in_order
                && plugin.library_renders() == Some(renders)
                && (with.pipeline.js_markdown)
                    .is_some_and(|js| (js.highlighted_elsewhere)() == Ok(false))
        };
        if with.library_in_order && as_eleventy() {
            return;
        }
        let gone = refused.iter().map(|(i, _)| *i).collect();
        for (i, p) in refused {
            self.states[i] = State::Failed(p);
        }
        self.refuse_readers(gone);
    }

    /// Refuses the pages whose front matter in Markdown the config highlighted outside their own
    /// Markdown, in a filter, where it follows the order Node was asked in: unless no page loads
    /// YAML, or it was loaded before any page's content (`elsewhere`).
    fn refuse_front_matter_apart(
        &mut self,
        elsewhere: Option<&YamlBefore>,
        pages: &[ContentPage<'_>],
    ) {
        let loaded = self
            .states
            .iter()
            .any(|s| matches!(s, State::Done { highlight, .. } if highlight.loaded_yaml || highlight.maybe_yaml));
        let sure = |yaml: bool| match elsewhere {
            Some(YamlBefore::Yes) => yaml,
            Some(_) => false,
            None => !loaded && !yaml,
        };
        let mut gone = Vec::new();
        for (i, page) in pages.iter().enumerate() {
            let State::Done { highlight, .. } = &self.states[i] else {
                continue;
            };
            let Some((language, _)) = highlight.apart.as_ref().filter(|(_, yaml)| !sure(*yaml))
            else {
                continue;
            };
            let e = Error::Unsupported(YAML_ORDER_APART.into());
            let p = highlight_problem(e, language, page.job.shown, None);
            self.states[i] = State::Failed(p);
            gone.push(i);
        }
        self.refuse_readers(gone);
    }

    /// Refuses the pages with a code block in Markdown that 11ty may write the class of twice: see
    /// [`class_twice`]. `order` is the pages in 11ty's order, where a JavaScript template may come
    /// anywhere.
    fn refuse_classes_twice(
        &mut self,
        order: &[usize],
        plugin: &SyntaxHighlight,
        pages: &[ContentPage<'_>],
    ) {
        let record = |i: usize| match &self.states[i] {
            State::Done { highlight, .. } => Some(highlight),
            _ => None,
        };
        let Some(reloads) = (order.iter()).find_map(|&i| record(i)?.reloads.clone()) else {
            return;
        };
        let steps: Vec<(usize, &Record)> = (order.iter())
            .filter_map(|&i| record(i).filter(|r| !r.steps.is_empty()).map(|r| (i, r)))
            .collect();
        // One template's own pages are in order.
        let alone = (steps.iter()).all(|(i, _)| pages[*i].template == pages[steps[0].0].template);
        let js = |i: usize| {
            matches!(
                pages[i].job.engines,
                Engines::Js(_) | Engines::JsMarkdown(_)
            )
        };
        let by_page: Vec<_> = (steps.iter())
            .map(|(i, r)| (&*r.steps, !alone && js(*i)))
            .collect();
        let apart = plugin.yaml_loads().steps_apart();
        let mut gone: Vec<usize> = class_twice(&by_page, &apart, &reloads)
            .into_iter()
            .map(|at| steps[at].0)
            .collect();
        // Written in a filter, as often as Node's order of the pages had it.
        for (i, r) in &steps {
            if r.more_apart && !gone.contains(i) {
                gone.push(*i);
            }
        }
        for &i in &gone {
            let e = Error::Unsupported(CLASS_TWICE.into());
            let p = highlight_problem(e, "markdown", pages[i].job.shown, None);
            self.states[i] = State::Failed(p);
        }
        self.refuse_readers(gone);
    }

    /// Refuses the pages that show the content of one of the pages `gone`.
    fn refuse_readers(&mut self, mut gone: Vec<usize>) {
        while let Some(j) = gone.pop() {
            for (i, s) in self.states.iter_mut().enumerate() {
                if matches!(s, State::Done { reads, .. } if reads.contains(&j)) {
                    *s = State::Needs(j);
                    gone.push(i);
                }
            }
        }
    }

    /// The pages to render again, with lists reordered as the pages before them leave them:
    /// see [`Turns::next`]. `order` is the pages with content, in 11ty's order.
    fn next_turns(
        &self,
        order: &[usize],
        pages: &[ContentPage<'_>],
        turns: &mut Turns<'_>,
        bundles: Option<&Bundles>,
    ) -> Vec<usize> {
        // A page without content has its place too, among the ones of the pass it is in.
        let mut place = vec![usize::MAX; pages.len()];
        for (at, &i) in order.iter().enumerate() {
            place[i] = at;
        }
        let mut first: Vec<usize> = (0..pages.len())
            .filter(|&i| pages[i].renderable && !self.twice[i])
            .collect();
        first.sort_by_key(|&i| pages[i].template);
        let mut second: Vec<usize> = (0..pages.len())
            .filter(|&i| pages[i].renderable && self.twice[i])
            .collect();
        second.sort_by_key(|&i| (place[i], pages[i].template));
        first.extend(second);
        type Shows<'a> = Box<dyn Fn(&str) -> bool + 'a>;
        let reads: Vec<Shows<'_>> = self
            .states
            .iter()
            .zip(&self.left)
            .map(|(s, left)| -> Shows<'_> {
                match s {
                    State::Done { .. } => Box::new(|name| left.seen.reads(name)),
                    State::Unrendered => Box::new(|_| false),
                    _ => Box::new(|_| true),
                }
            })
            .collect();
        let seen: Vec<Seen<'_>> = pages
            .iter()
            .enumerate()
            .map(|(i, p)| Seen {
                view: View {
                    data: p.job.data,
                    reads: &*reads[i],
                    through: &self.left[i].through,
                },
                made: &self.left[i].made,
                unplaced: p.renderable
                    && matches!(p.job.engines, Engines::Js(_) | Engines::JsMarkdown(_))
                    && !p.placed,
                twice: self.twice[i],
            })
            .collect();
        turns.next(&first, &seen, &|i| match &self.states[i] {
            State::Done { content, .. } => Some(Given {
                content: content.clone(),
                added: bundles.map_or(Vec::new(), |b| b.added(Render::Content(i))),
            }),
            _ => None,
        })
    }

    /// The content layouts read: every page that has its content.
    pub fn settled_source(&self) -> Arc<dyn ContentSource> {
        Arc::new(Settled {
            ids: self.ids.clone(),
            content: self
                .states
                .iter()
                .zip(&self.settled)
                .map(|(s, &ok)| match s {
                    State::Done { content, .. } if ok => Some(content.clone()),
                    _ => None,
                })
                .collect(),
        })
    }

    /// The page an item is, by its [`traps::object_id`].
    pub fn page_of(&self, item: usize) -> Option<usize> {
        self.ids.get(&item).copied()
    }

    /// Whether page `i`'s own render resolved to a Buffer.
    pub fn buffered(&self, i: usize) -> bool {
        matches!(self.states[i], State::Done { buffer: true, .. })
    }

    /// Whether page `i`'s render reversed its chunk in place.
    pub fn reversed(&self, i: usize) -> bool {
        matches!(self.states[i], State::Done { reversed: true, .. })
    }

    /// What page `i`'s render changed in its data, if it rendered.
    pub fn writes(&self, i: usize) -> Option<&Writes> {
        match &self.states[i] {
            State::Done { writes, .. } => Some(writes),
            _ => None,
        }
    }

    /// Whether 11ty renders page `i` at all.
    pub fn renders(&self, i: usize) -> bool {
        self.renderable[i]
    }

    /// Page `i`'s content, or why it has none, and the page whose problem
    /// explains it, if another. Text, except what a JavaScript template
    /// gave that isn't (`undefined`, a number).
    pub fn content(&self, i: usize) -> Result<&Value, (Problem, Option<usize>)> {
        match &self.states[i] {
            State::Done { content, .. } if self.settled[i] => Ok(content),
            State::Done { .. } => Err(self.late_problem(i)),
            State::Failed(p) => Err((p.clone(), None)),
            State::Needs(j) => Err((self.needs_problem(i, *j), Some(*j))),
            State::Blocked(waits) => Err(self.blocked_problem(i, waits)),
            State::Unrendered => {
                let p = Problem::error(
                    codes::CONTENT_UNAVAILABLE,
                    self.on_page(
                        i,
                        "11ty doesn't render this page: its `permalink` map has no `build` key"
                            .to_string(),
                    ),
                );
                Err((self.at(i, p), None))
            }
        }
    }

    fn on_page(&self, i: usize, message: String) -> String {
        match self.page_numbers[i] {
            Some(n) => format!("{message} (pagination page {n})"),
            None => message,
        }
    }

    fn at(&self, i: usize, p: Problem) -> Problem {
        p.with_path(&self.shown[i])
    }

    /// Page `i` reads the content of page `j`, which has none.
    pub fn needs_problem(&self, i: usize, j: usize) -> Problem {
        let label = &self.labels[j];
        let p = if self.renderable[j] {
            Problem::error(
                codes::CONTENT_UNAVAILABLE,
                self.on_page(
                    i,
                    format!(
                        "this page reads `templateContent` of {label}, which could not be rendered"
                    ),
                ),
            )
            .with_help("Fix the problem reported for that page.")
        } else {
            Problem::error(
                codes::CONTENT_UNAVAILABLE,
                self.on_page(
                    i,
                    format!(
                        "this page reads `templateContent` of {label}, which 11ty doesn't render: its `permalink` map has no `build` key"
                    ),
                ),
            )
            .with_help(
                "11ty stops the whole build here (\"Tried to use templateContent on unrendered template\").",
            )
        };
        self.at(i, p)
    }

    fn late_problem(&self, i: usize) -> (Problem, Option<usize>) {
        match self.late[i] {
            Some(Late::Read(r)) if matches!(self.states[r], State::Done { .. }) => {
                let label = &self.labels[r];
                let p = Problem::error(
                    codes::CONTENT_UNAVAILABLE,
                    self.on_page(
                        i,
                        format!(
                            "this page reads `templateContent` of {label} before 11ty has rendered it"
                        ),
                    ),
                )
                .with_help(format!(
                    "11ty renders a page that reads content not rendered yet once more, after every other page. {label} is still not rendered then, so 11ty stops the whole build here. A layout can read it instead: layouts render after every page's content."
                ));
                (self.at(i, p), None)
            }
            Some(Late::Read(r)) => (self.needs_problem(i, r), Some(r)),
            _ => {
                // Not reached by the replay: an earlier failure in its own
                // template, which is reported for that page.
                let p = Problem::error(
                    codes::CONTENT_UNAVAILABLE,
                    self.on_page(
                        i,
                        "11ty never renders this page's content: it stops the build on another page first".to_string(),
                    ),
                )
                .following("Fix the problems reported above.");
                (self.at(i, p), None)
            }
        }
    }

    fn blocked_problem(&self, i: usize, waits: &[usize]) -> (Problem, Option<usize>) {
        if waits.contains(&i) {
            let p = Problem::error(
                codes::CONTENT_CYCLE,
                self.on_page(
                    i,
                    "this page reads its own `templateContent` through a collection".to_string(),
                ),
            )
            .with_help(
                "Skip the page itself when you loop, for example with `{% if p.url != page.url %}`.",
            );
            return (self.at(i, p), None);
        }
        if let Some(path) = self.cycle_from(i) {
            // Every page of one circle names it the same way, from its first
            // page, so the problem reads the same for each.
            let start = path
                .iter()
                .enumerate()
                .min_by_key(|(_, j)| **j)
                .map_or(0, |(k, _)| k);
            let mut ring: Vec<&str> = path[start..]
                .iter()
                .chain(&path[..start])
                .map(|&j| self.labels[j].as_str())
                .collect();
            ring.push(ring[0]);
            let p = Problem::error(
                codes::CONTENT_CYCLE,
                format!("`templateContent` reads go in a circle: {}", shorten(&ring)),
            )
            .with_help(
                "Change one of these pages so it doesn't read the next one's `templateContent`.",
            );
            return (self.at(i, p), None);
        }
        let j = waits.first().copied().unwrap_or(i);
        (self.needs_problem(i, j), Some(j))
    }

    /// The shortest circle of waiting pages from `i` back to `i`, as the
    /// pages along it, starting with `i`.
    fn cycle_from(&self, i: usize) -> Option<Vec<usize>> {
        let waits = |j: usize| match &self.states[j] {
            State::Blocked(w) => w.as_slice(),
            _ => &[],
        };
        let mut back: HashMap<usize, usize> = HashMap::new();
        let mut queue = VecDeque::from([i]);
        while let Some(j) = queue.pop_front() {
            for &k in waits(j) {
                if k == i {
                    let mut path = vec![j];
                    let mut at = j;
                    while let Some(&prev) = back.get(&at) {
                        path.push(prev);
                        at = prev;
                    }
                    path.reverse();
                    return Some(path);
                }
                if let std::collections::hash_map::Entry::Vacant(e) = back.entry(k) {
                    e.insert(j);
                    queue.push_back(k);
                }
            }
        }
        None
    }
}

/// A long circle of names as its first five, how many are left out, and
/// the last.
fn shorten(names: &[&str]) -> String {
    if names.len() <= 7 {
        return names.join(" -> ");
    }
    let left_out = names.len() - 6;
    format!(
        "{} -> ... {left_out} more -> {}",
        names[..5].join(" -> "),
        names[names.len() - 1]
    )
}

/// 11ty renders a page unless its `permalink` (or computed `permalink`) is
/// a map without a `build` key (`TemplateBehavior.setRenderViaDataCascade`).
pub(crate) fn renderable(data: &indexmap::IndexMap<String, Value>) -> bool {
    let mut keys: BTreeSet<&str> = BTreeSet::new();
    if let Some(Value::Object(p)) = data.get("permalink") {
        keys.extend(p.keys().map(String::as_str));
    }
    if let Some(Value::Object(c)) = data.get("eleventyComputed")
        && let Some(Value::Object(p)) = c.get("permalink")
    {
        keys.extend(p.keys().map(String::as_str));
    }
    keys.is_empty() || keys.contains("build")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_circles_are_shortened() {
        let names: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        let mut ring: Vec<&str> = names.iter().map(String::as_str).collect();
        ring.push("p0");
        assert_eq!(
            shorten(&ring),
            "p0 -> p1 -> p2 -> p3 -> p4 -> ... 5 more -> p0"
        );
        assert_eq!(shorten(&["a", "b", "a"]), "a -> b -> a");
    }
}
