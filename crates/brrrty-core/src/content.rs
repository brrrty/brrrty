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

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use brrrty_js::Value;
use brrrty_js::traps::{self, Content, ContentSource, Outcome};

use crate::any_order::{self, Attempt, Names, Places};
use crate::plugins::syntaxhighlight::{Record, Recording, Stage, SyntaxHighlight, YamlBefore};
use crate::problem::{Problem, codes};
use crate::render::{Engines, Job, Output, Pipeline, check_writes};
use crate::templates::Writes;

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
    /// 11ty renders it: false for a `permalink` map without `build`.
    pub renderable: bool,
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
        /// What its render changed in the page's data, for its layouts and the collections.
        writes: Writes,
        /// Its render resolved to a Buffer (an `addExtension` render function or an async
        /// `11ty.js` `render`).
        buffer: bool,
        /// The pages whose content it read, in the order it read them.
        reads: Vec<usize>,
        /// Those it read when it had already changed the page's data.
        changed_reads: BTreeSet<usize>,
        /// What its syntax highlighting needs from the pages 11ty renders
        /// before it, and loads for the ones after.
        highlight: Record,
        /// What its render did that makes its content random.
        drawn: crate::random::Drawn,
    },
    /// The page's own problem, and what its render changed in its data all the same.
    Failed(Problem, Writes),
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
    renders: Vec<Renders>,
}

/// When 11ty renders one page's content, as [`Contents::replay`] has it. A moment is the page's
/// place in the first pass, or that plus the number of pages in the second. Where Brrrty can't tell
/// (a JavaScript template's place, a page that failed here), it has the moments that can be.
#[derive(Default)]
struct Renders {
    /// The last moment it renders.
    last: usize,
    /// The first moment a render of it leaves its data changed.
    changed_from: Option<usize>,
    /// It renders twice, and the second time starts from data the first one changed.
    twice: Option<Twice>,
}

/// Why 11ty renders a page a second time.
#[derive(Clone, Copy)]
pub(crate) struct Twice {
    /// The page that stopped its template in the first pass.
    pub stopped: usize,
    /// The page whose content wasn't there yet.
    pub read: Option<usize>,
    /// Whether it surely stopped.
    pub sure: bool,
}

/// A page the first pass stops a template at, or may.
struct Stop {
    /// Its place among the template's pages.
    at: usize,
    why: Twice,
    /// Set when it had changed its data by then.
    changed: Option<Twice>,
}

/// What a page waits for, and the pages that wait for it.
struct Waits {
    /// For each page, the pages waiting for its content.
    waiters: HashMap<usize, Vec<usize>>,
    /// For each page, how many pages it still waits for.
    count: Vec<usize>,
}

struct Run<'a, 'p> {
    pipeline: &'a Pipeline<'a>,
    /// The orders to try a page in that depends on the names' order.
    names: Option<&'a Names<'a>>,
    pages: &'a [ContentPage<'p>],
    check: &'a (dyn Fn(usize, &BTreeSet<String>) -> Option<Problem> + Sync),
    live: Arc<Live>,
    waits: Mutex<Waits>,
    states: Vec<Mutex<Option<State>>>,
    /// Whether 11ty renders each page with YAML loaded before it.
    yaml: &'a [YamlBefore],
    /// The pages each waiting page waits for, for a page left blocked.
    pending: Vec<Mutex<Vec<usize>>>,
}

impl Run<'_, '_> {
    fn render<'s>(&'s self, i: usize, scope: &rayon::Scope<'s>) {
        let page = &self.pages[i];
        let Attempt {
            result,
            reads,
            more: (highlight, mut drawn, changed_reads),
            ..
        } = any_order::render(self.names, &page.job, page.places, |job| {
            // Each try is a render of its own to the replay check.
            let _unit = brrrty_js::functions::UnitGuard::enter_page(
                format!("5 content {}", page.label()),
                i,
            );
            let draws =
                crate::random::PageGuard::enter(job.shown, format!("content {}", page.label()));
            let _guard = traps::install(self.live.clone());
            let recording = Recording::start(self.yaml[i].clone());
            let own = brrrty_js::functions::OwnPageGuard::enter(job.data);
            let handed = traps::swap_handed(false);
            let result = self.pipeline.content(job);
            let unseen = traps::swap_handed(handed) || job.may_read_collections_unseen();
            drop(own);
            let highlight = recording.finish();
            let drawn = draws.finish();
            Attempt {
                result,
                reads: traps::take_item_reads(),
                held: self
                    .names
                    .is_some_and(|n| n.shows(&drawn.reads) || unseen && !n.held.is_empty()),
                more: (highlight, drawn, traps::take_changed_reads()),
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
                *before = pending;
                drop(before);
                drop(waits);
                if count == 0 {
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
                    Writes::default(),
                )
            }
            (Some(j), _) => State::Needs(j),
            (None, Err((p, undefined))) => match (self.check)(i, &undefined) {
                Some(named) => State::Failed(named, Writes::default()),
                None => State::Failed(p, Writes::default()),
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
            ) => match (self.check)(i, &undefined)
                .or_else(|| check_writes(&writes, page.job.shown).err())
            {
                Some(p) => State::Failed(p, writes),
                None => State::Done {
                    // What a JavaScript template gave, as it gave it.
                    content: js.unwrap_or_else(|| Value::String(html.into())),
                    reversed,
                    writes,
                    buffer,
                    reads: ready,
                    changed_reads: changed_reads
                        .iter()
                        .filter_map(|id| self.live.ids.get(id).copied())
                        .collect(),
                    highlight,
                    drawn,
                },
            },
        };
        let fin = match &state {
            State::Done { content, .. } => Final::Done(content.clone()),
            _ => Final::Refused,
        };
        *lock(&self.states[i]) = Some(state);
        let done = matches!(fin, Final::Done(_));
        if self.live.cells[i].set(fin).is_ok() && done && self.live.items[i] != 0 {
            lock(&self.live.ready).push(self.live.items[i]);
        }

        let woken: Vec<usize> = {
            let mut waits = lock(&self.waits);
            let list = waits.waiters.remove(&i).unwrap_or_default();
            list.into_iter()
                .filter(|&j| {
                    waits.count[j] -= 1;
                    waits.count[j] == 0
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

/// Render the content of every page 11ty renders, in parallel. `check`
/// turns what a page read that nothing defined into its problem, if any.
/// `highlight` is the syntax highlighting plugin, for any language's templates.
pub(crate) fn render_all(
    pipeline: &Pipeline<'_>,
    highlight: Option<&SyntaxHighlight>,
    names: Option<&Names<'_>>,
    pages: &[ContentPage<'_>],
    check: &(dyn Fn(usize, &BTreeSet<String>) -> Option<Problem> + Sync),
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
        let mut contents = render_pass(pipeline, names, pages, check, &yaml, before.take());
        let order = contents.replay(pages);
        let elsewhere = yaml_loads.and_then(|l| l.before_content());
        let unmet = contents.yaml_unmet(&order, pages, elsewhere.as_ref());
        let flipped: Vec<usize> = unmet
            .into_iter()
            .filter_map(|(i, unmet)| {
                // Each page flips once, so this ends.
                (yaml[i] == YamlBefore::Yes).then(|| {
                    yaml[i] = unmet;
                    i
                })
            })
            .collect();
        if flipped.is_empty() {
            enter(Stage::Layouts);
            return contents;
        }
        before = Some((contents, flipped));
    }
}

fn render_pass(
    pipeline: &Pipeline<'_>,
    names: Option<&Names<'_>>,
    pages: &[ContentPage<'_>],
    check: &(dyn Fn(usize, &BTreeSet<String>) -> Option<Problem> + Sync),
    yaml: &[YamlBefore],
    before: Option<(Contents, Vec<usize>)>,
) -> Contents {
    let n = pages.len();
    // The pages to render, and the states of the others from the pass before.
    let (redo, mut kept) = match before {
        Some((b, flipped)) => {
            let redo = b.affected(&flipped);
            (redo, b.states.into_iter().map(Some).collect())
        }
        None => (vec![true; n], (0..n).map(|_| None).collect::<Vec<_>>()),
    };
    let ids: HashMap<usize, usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.item.map(|id| (id, i)))
        .collect();
    let ids = Arc::new(ids);
    let live = Arc::new(Live {
        ids: ids.clone(),
        renderable: pages.iter().map(|p| p.renderable).collect(),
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
    let run = Run {
        pipeline,
        names,
        pages,
        check,
        live,
        waits: Mutex::new(Waits {
            waiters: HashMap::new(),
            count: vec![0; n],
        }),
        states,
        yaml,
        pending: (0..n).map(|_| Mutex::new(Vec::new())).collect(),
    };
    rayon::scope(|s| {
        for (i, p) in pages.iter().enumerate() {
            if p.renderable && redo[i] {
                let run = &run;
                s.spawn(move |s| run.render(i, s));
            }
        }
    });

    let Run {
        states, pending, ..
    } = run;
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
        renders: (0..n).map(|_| Renders::default()).collect(),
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

    /// The pages that need YAML loaded by a page 11ty renders before them
    /// (in `order`), when none does or that isn't known.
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
    ) -> Vec<(usize, YamlBefore)> {
        if elsewhere == Some(&YamlBefore::Yes) {
            return Vec::new();
        }
        let js = |i: usize| is_js(&pages[i]);
        let loads = |i: usize| matches!(&self.states[i], State::Done { highlight, .. } if highlight.loaded_yaml);
        let loaders: Vec<(usize, usize)> = order
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, i)| loads(i))
            .collect();
        let mut unmet = Vec::new();
        for (at, &i) in order.iter().enumerate() {
            let State::Done { highlight, .. } = &self.states[i] else {
                continue;
            };
            if highlight.needs_yaml.is_none() {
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
            unmet.push((
                i,
                match unknown {
                    Some(&(_, j)) => YamlBefore::Unknown(format!(
                        "{} loads YAML, and which of the two 11ty renders first depends on how fast it loads its JavaScript templates",
                        self.labels[j]
                    )),
                    None => elsewhere.cloned().unwrap_or(YamlBefore::No),
                },
            ));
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
        let mut place = 0;
        // The pages the first pass may or may not get to.
        let mut unsure = vec![false; pages.len()];
        for (t, template) in templates.iter().enumerate() {
            let stops = self.stops(template, pages, &unsure);
            self.time(template, &stops, place, pages, &mut unsure);
            place += template.len();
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

    /// Where the first pass stops `template`, now that it gets to it: each page it may stop at, up
    /// to the first where it surely does.
    fn stops(&self, template: &[usize], pages: &[ContentPage<'_>], unsure: &[bool]) -> Vec<Stop> {
        let mut stops: Vec<Stop> = Vec::new();
        for (at, &i) in template.iter().enumerate() {
            let why = |read, sure| Twice {
                stopped: i,
                read,
                sure,
            };
            let State::Done {
                reads,
                changed_reads,
                ..
            } = &self.states[i]
            else {
                stops.push(Stop {
                    at,
                    why: why(None, false),
                    changed: None,
                });
                continue;
            };
            let mut stop: Option<Stop> = None;
            for &r in reads {
                let own = pages[r].template == pages[i].template;
                let sure = own || !(is_js(&pages[i]) || is_js(&pages[r]) || unsure[r]);
                let there = if own { r < i } else { self.settled[r] };
                if sure && there {
                    continue;
                }
                let why = why(Some(r), sure);
                let stop = stop.get_or_insert(Stop {
                    at,
                    why,
                    changed: None,
                });
                if sure {
                    stop.why = why;
                }
                if changed_reads.contains(&r) {
                    stop.changed.get_or_insert(why);
                }
                if sure {
                    break;
                }
            }
            if let Some(stop) = stop {
                let sure = stop.why.sure;
                stops.push(stop);
                if sure {
                    break;
                }
            }
        }
        stops
    }

    /// Notes when the pages of `template` render, from where the first pass stops it. `place` is its
    /// first page's place in the pass.
    fn time(
        &mut self,
        template: &[usize],
        stops: &[Stop],
        place: usize,
        pages: &[ContentPage<'_>],
        unsure: &mut [bool],
    ) {
        let n = pages.len();
        let end = stops
            .last()
            .filter(|s| s.why.sure)
            .map_or(template.len(), |s| s.at);
        let mut stops_left = stops.iter().peekable();
        for (at, &i) in template.iter().enumerate() {
            let first = place + at;
            let changes = self.writes(i).is_some_and(|w| !w.is_empty());
            // Its own stop, then the first one after it.
            let own = stops_left.next_if(|s| s.at == at);
            let later = stops_left.peek();
            let changed_then_stops = own.and_then(|s| s.changed);
            unsure[i] = at < end && stops.first().is_some_and(|s| s.at <= at);
            self.renders[i] = Renders {
                last: match (is_js(&pages[i]), stops.is_empty()) {
                    (false, true) => first,
                    (false, false) => n + first,
                    (true, true) => n - 1,
                    (true, false) => 2 * n - 1,
                },
                changed_from: if changed_then_stops.is_some() || changes && at < end {
                    Some(first)
                } else {
                    changes.then_some(n + first)
                },
                twice: changed_then_stops.or(later.filter(|_| changes).map(|s| s.why)),
            };
        }
    }

    /// Whether 11ty leaves page `i`'s data changed by a render of its content, at any time.
    pub fn changes_data(&self, i: usize) -> bool {
        self.renders[i].changed_from.is_some()
    }

    /// Whether a render of page `i`'s content comes when page `of`'s has changed its data.
    pub fn renders_after_change(&self, i: usize, of: usize) -> bool {
        self.renders[of]
            .changed_from
            .is_some_and(|from| self.renders[i].last >= from)
    }

    /// Why 11ty's second render of page `i`'s content starts from data its first one changed, if it
    /// does. Brrrty renders it once, from the data as it was.
    pub fn renders_changed_data(&self, i: usize) -> Option<Twice> {
        self.renders[i].twice
    }

    /// The page as problems name it.
    pub fn label(&self, i: usize) -> &str {
        &self.labels[i]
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
            State::Done { writes, .. } | State::Failed(_, writes) => Some(writes),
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
            State::Failed(p, _) => Err((p.clone(), None)),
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

/// 11ty adds a JavaScript template to its template map when its `import()` finishes, so its place
/// among the other templates isn't known.
fn is_js(page: &ContentPage<'_>) -> bool {
    matches!(page.job.engines, Engines::Js(_) | Engines::JsMarkdown(_))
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
