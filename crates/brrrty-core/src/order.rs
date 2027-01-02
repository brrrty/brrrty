//! The order 11ty 3.1.8, and 4.x, add templates to their template map.
//!
//! That one order seeds 11ty's dependency graph, so it decides the order of
//! `collections` keys, what a collection pagination sees, and the order
//! content renders in. It is not the file order: 11ty finds every template
//! with one glob, then loads all their data at once
//! (`TemplateWriter._addToTemplateMapFullBuild`), and `TemplateMap.add`
//! adds each one when its `getData()` settles. So the order is the order
//! those promises settle in, and that comes from the await structure of the
//! code:
//!
//! 1. `Template.#getData` first awaits the template's own and directory
//!    data files (`TemplateData.getTemplateDirectoryData`). JSON is read
//!    synchronously, so this is 3 microtasks plus 3 per data file. Then
//!    every template waits for global data, whose first load reads the disk
//!    (a glob of `_data`). That is a barrier: every template resumes from
//!    it, in the order it got there, which is fewer data files first, then
//!    the glob's order (shallowest first, then by path).
//! 2. After the barrier there is no I/O, only microtasks, so a simulated
//!    microtask queue gives the exact order. Four kinds of promise are
//!    shared between templates, each made by whoever asks first:
//!    - the template engine for each language (`TemplateEngineManager
//!      .getEngine`), which takes 10 microtasks for Liquid, 17 for HTML and
//!      25 for Markdown: asked for by every template first thing, and by
//!      each layout file for its own language;
//!    - per layout: its front matter, the layout map (its chain, read one
//!      layout after another), and its data (`TemplateLayout`).
//!
//!    A template with a layout waits for that layout's data; one whose
//!    layout chain is longer, or whose layouts nobody asked for yet, waits
//!    longer.
//! 3. Layouts are cached (`LayoutCache`) by the name as written, joined to
//!    the input folder, and each new layout is also registered under its
//!    path in `_includes`, replacing what was there. So `layout: post` and
//!    `layout: post.liquid` share a layout only sometimes; this is
//!    simulated as it happens.
//! 4. A page with `date: Created` and the like, or with no `date` and no
//!    `YYYY-MM-DD` in its input path, then reads the file's dates from the
//!    disk, so those pages come after all the others, in the order they
//!    asked. A date in the file or folder name needs no disk.
//!
//! A JavaScript layout loads with `import()`, but Node reads the file without waiting for the
//! disk, so that takes a fixed number of microtasks too ([`Timing::js_front_matter`]). What the
//! layout itself waits for as it loads adds to them ([`OrderLayout::load`]). 11ty keeps
//! the import by its URL, which has the time in it: a layout named in two ways is imported once if
//! both ask in the same millisecond, as they nearly always do.
//!
//! Using a shared promise through one async wrapper resumes 2 microtasks
//! after it settles, or 3 after the call if it has already settled. The
//! other step counts were measured on 11ty itself: the simulation gives
//! every template's exact settle time on 79 random sites, and the order
//! 11ty builds with on 230 more.
//!
//! 11ty 4 (measured on 4.0.0-alpha.12) has the same structure with other
//! step counts ([`Timing`]), and reads a file's dates synchronously: a page
//! with no date, or `Last Modified` or `Created`, keeps its place, 2
//! microtasks later. Only the `git` forms still wait.
//!
//! What can't be predicted is real I/O. The glob's walk order is the
//! warm-disk order (a first run on files just written can differ), the
//! undated pages finish in the order the disk answers, and a JavaScript
//! data file loads with `import()`. The first two are 11ty's own
//! randomness; for the last, `load_orders` has the orders that can come of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use brrrty_js::runtime::LoadTime;

use crate::options::{CustomExtension, custom_entry, first_extension};

/// The engine 11ty loads for a template or layout file. Pages and layouts with an equal
/// engine share its promise (`TemplateEngineManager.engineCache`), so this is worked out in
/// one place, [`OrderEngine::of`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OrderEngine {
    Markdown,
    Html,
    Nunjucks,
    Liquid,
    /// `.11ty.js`, `.11ty.cjs`, `.11ty.mjs`.
    JavaScript,
    /// A config extension with a plain `compile` (and the WebC plugin's, which is one), by
    /// its full name: 11ty adds its pages at a measured step.
    Extension(String),
    /// A config extension whose data reads weren't measured (`getData`, `read: false`, an
    /// alias of `11ty.js`), or a file no engine is known for: its place isn't known.
    Unmeasured(String),
}

impl OrderEngine {
    /// The engine of the file `name`, by [`first_extension`] (so `a.mod.css` is a `css`
    /// file when `css` was added before `mod.css`).
    pub fn of(name: &str, custom: &[CustomExtension]) -> OrderEngine {
        let name = name.to_lowercase();
        let ext = first_extension(&name, custom.iter().map(|c| c.name.as_str()));
        if let Some(c) = custom_entry(&name, custom) {
            return if c.plain_data {
                OrderEngine::Extension(c.name.clone())
            } else {
                OrderEngine::Unmeasured(c.name.clone())
            };
        }
        match ext {
            Some("md") => OrderEngine::Markdown,
            Some("html") => OrderEngine::Html,
            Some("njk") => OrderEngine::Nunjucks,
            Some("liquid") => OrderEngine::Liquid,
            Some(_) => OrderEngine::JavaScript,
            None if name.ends_with(".webc") => OrderEngine::Extension("webc".to_string()),
            None => {
                OrderEngine::Unmeasured(name.rsplit('.').next().unwrap_or_default().to_string())
            }
        }
    }

    /// What the engine waits for while it loads: from the first
    /// `TemplateEngineManager.getEngine(name)` call to its cached promise settling (`import()`
    /// of the already-loaded engine module, then the constructor). Measured with
    /// `tools/order-calibration` (`events.mjs -v`: "call engine" to "settle engine"), per 11ty
    /// major in `timing`.
    fn load(&self, timing: &Timing) -> Load {
        match self {
            OrderEngine::Liquid => Load::Hops(timing.liquid),
            OrderEngine::Html => Load::Hops(timing.html),
            OrderEngine::Nunjucks => Load::Hops(timing.nunjucks),
            OrderEngine::Markdown => Load::Hops(timing.markdown),
            // Measured for a layout: a page of one is never placed (`OrderTemplate::unplaced`).
            OrderEngine::JavaScript => Load::Hops(timing.javascript),
            // An unmeasured one is never placed, so its step doesn't count.
            OrderEngine::Extension(_) | OrderEngine::Unmeasured(_) => Load::CustomClass,
        }
    }
}

/// How an engine loads.
enum Load {
    /// This many microtasks.
    Hops(usize),
    /// Through the class every config extension shares (`getCustomEngineClass`): on 3.x, 18
    /// microtasks for the first one, 4 once the class has loaded.
    CustomClass,
}

/// The microtasks between the awaits of one 11ty major, each measured with
/// `tools/order-calibration` on that major, and for 3.x on a Node major.
pub(crate) struct Timing {
    /// What each built-in engine takes to load, when a template asks first.
    liquid: usize,
    html: usize,
    nunjucks: usize,
    markdown: usize,
    javascript: usize,
    /// [`FRONT_MATTER`] of a JavaScript layout: its `import()`, then its data.
    js_front_matter: usize,
    /// The part of it that is the `import()`.
    js_import: usize,
    /// How much sooner an engine loads when a layout is the first to ask.
    late_saving: usize,
    /// `import("./Custom.js")` (`TemplateEngineManager._CustomEngine`).
    custom_class: usize,
    /// How much sooner a page of an engine with `useLayouts: false` is added:
    /// 4.x doesn't await any layout data for it.
    no_layouts_saving: usize,
    /// `Template.#getData`: from resuming after the template's engine (in
    /// `getTemplateRender`) to calling `layout.getData()`: the rest of reading
    /// its front matter and the second `getTemplateRender`.
    to_layout: usize,
    /// `Template.#getData` with no layout: from resuming after the engine to
    /// `TemplateMap.add` pushing the entry (merge, `addPage`, `getMappedDate`,
    /// `getTemplateMapEntries`).
    plain: usize,
    /// From resuming after `layout.getData()` to `TemplateMap.add` pushing the
    /// entry.
    after_layout: usize,
    /// What reading a file's dates adds ([`DateSource::File`]). `None` when 11ty
    /// reads them asynchronously: those pages come after all the others.
    file_date: Option<usize>,
}

const ELEVENTY_3: Timing = Timing {
    liquid: 10,
    html: 17,
    nunjucks: 17,
    markdown: 25,
    javascript: 21,
    js_front_matter: 29,
    js_import: 11,
    late_saving: 0,
    custom_class: 15,
    no_layouts_saving: 0,
    to_layout: 13,
    plain: 19,
    after_layout: 6,
    file_date: None,
};

/// 3.x on Node 22 (measured on 3.1.8, `probes/order-*` in brrrty/corpus): every `import()`
/// an engine loads with takes longer than on Node 24. The other steps are the same.
/// Before 22.12 or so the imports read the disk, so no order holds there.
const ELEVENTY_3_NODE_22: Timing = Timing {
    liquid: 11,
    html: 27,
    nunjucks: 24,
    markdown: 44,
    javascript: 33,
    js_front_matter: 32,
    js_import: 14,
    custom_class: 25,
    ..ELEVENTY_3
};

/// Measured on Node 24, as 3.x's first ones are (on Node 26 every engine takes 10). Only
/// `to_layout + after_layout` is pinned down: the calibration can't tell the
/// splits between them apart.
const ELEVENTY_4: Timing = Timing {
    liquid: 12,
    html: 23,
    nunjucks: 27,
    markdown: 27,
    javascript: 25,
    js_front_matter: 29,
    js_import: 11,
    late_saving: 2,
    custom_class: 21,
    no_layouts_saving: 1,
    to_layout: 13,
    plain: 27,
    after_layout: 14,
    file_date: Some(2),
};

impl Timing {
    /// The timing of the 11ty of this major version, on Node 24.
    pub(crate) fn of(major: u64) -> &'static Timing {
        if major >= 4 { &ELEVENTY_4 } else { &ELEVENTY_3 }
    }

    /// The timing on Node 22, where it is known to differ from [`Timing::of`]. Only 3.x:
    /// before it, engines load with `require()`, so the order doesn't depend on Node
    /// (measured on 1.0.2 and 2.0.1), and 4.x is only measured on Node 24.
    fn on_node_22(major: u64) -> Option<&'static Timing> {
        (major == 3).then_some(&ELEVENTY_3_NODE_22)
    }

    /// The timing of the 11ty of this major version on the Node `node_major` finds, which is only
    /// asked when it matters.
    pub(crate) fn on_node(major: u64, node_major: impl FnOnce() -> Option<u32>) -> &'static Timing {
        Timing::on_node_22(major)
            .filter(|_| node_major() == Some(22))
            .unwrap_or_else(|| Timing::of(major))
    }
}

/// `TemplateContent.#getFrontMatterData` of a layout file: from resuming
/// after the layout's engine to its front matter promise settling (reading
/// and parsing the file). The same in 3.x and 4.x. A JavaScript layout's:
/// [`Timing::js_front_matter`].
const FRONT_MATTER: usize = 10;

/// From resuming after a JavaScript layout's engine to its `import()`. Not pinned down: it only
/// tells whether a second import of the file finds the first one done.
const JS_TO_IMPORT: usize = 6;

/// Where 11ty finds a page's date (`Template.getMappedDate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DateSource {
    /// A `date` in its data, or a `YYYY-MM-DD` in its input path: no disk.
    Known,
    /// The file's own times: no date at all, `Last Modified` or `Created`.
    File,
    /// `git Last Modified` or `git Created`: a `git` process.
    Git,
}

/// One template, as the order sees it.
#[derive(Clone)]
pub(crate) struct OrderTemplate {
    /// Relative to the input folder.
    pub rel: PathBuf,
    /// Its JSON template and directory data files.
    pub data_files: usize,
    /// The layout its data names, as written (front matter, then data
    /// files, then global data).
    pub layout: Option<String>,
    /// Its engine is a config extension's with `useLayouts: false`.
    pub no_layouts: bool,
    pub date: DateSource,
    /// A virtual template (`addTemplate`, a feed) has its place among them, in the order they
    /// were added: 11ty appends them to the glob's list of files, after every file.
    pub added_last: Option<usize>,
    /// What it is, when 11ty's place for it isn't known: a JavaScript template
    /// waits on its `import()` before 11ty can add it, so it goes with the pages
    /// that read the disk, and an unmeasured extension's page or layout may do
    /// the same (see `build.rs`, `OrderUnknown`).
    pub unplaced: Option<String>,
    /// The engine its front matter needs.
    pub engine: OrderEngine,
}

impl OrderTemplate {
    /// Whether 11ty reads the page's date from the disk, so adds it after all those it doesn't.
    pub(crate) fn waits(&self, timing: &Timing) -> bool {
        match self.date {
            DateSource::Known => false,
            DateSource::File => timing.file_date.is_none(),
            DateSource::Git => true,
        }
    }

    /// The order templates pass the barrier of the global data in, when none has a JavaScript data
    /// file: fewer data files first, then the files in the glob's order, then the virtual
    /// templates in the order they were added.
    pub(crate) fn barrier_key(&self) -> (usize, Option<usize>, (usize, &Path)) {
        (self.data_files, self.added_last, walk_key(&self.rel))
    }
}

/// A layout file, by a name as written.
#[derive(Clone)]
pub(crate) struct OrderLayout {
    /// Its path in `_includes`, which 11ty also caches it under.
    pub normalized: String,
    /// The engine its front matter needs.
    pub engine: OrderEngine,
    /// The `layout` its front matter names, as written.
    pub parent: Option<String>,
    /// What loading a JavaScript one waits for. More than its own file takes at least the
    /// measured steps, and how many more isn't known.
    pub load: LoadTime,
}

/// The glob's order: shallowest first, then by path.
fn walk_key(rel: &Path) -> (usize, &Path) {
    (rel.components().count(), rel)
}

/// [`entry_order`] for the 11ty of this major version on the Node `node_major` finds. Node is
/// only asked (it costs a process) when its major would change the order, which it can only
/// do on 3.x ([`Timing::on_node_22`]).
pub(crate) fn entry_order_on_node(
    templates: &[OrderTemplate],
    layouts: &HashMap<String, OrderLayout>,
    input_dir: &str,
    eleventy_major: u64,
    node_major: impl FnOnce() -> Option<u32>,
) -> Vec<usize> {
    let order = |timing| entry_order(templates, layouts, input_dir, timing);
    let usual = order(Timing::of(eleventy_major));
    let Some(timing_on_22) = Timing::on_node_22(eleventy_major) else {
        return usual;
    };
    let on_22 = order(timing_on_22);
    if on_22 != usual && node_major() == Some(22) {
        on_22
    } else {
        usual
    }
}

/// The indexes of `templates` in the order 11ty adds them to its map.
/// `layouts` resolves every layout name the templates and layouts use;
/// `input_dir` is the input folder as 11ty spells it (`.`, `src`).
pub(crate) fn entry_order(
    templates: &[OrderTemplate],
    layouts: &HashMap<String, OrderLayout>,
    input_dir: &str,
    timing: &'static Timing,
) -> Vec<usize> {
    let mut every: Vec<usize> = (0..templates.len()).collect();
    every.sort_by(|&a, &b| templates[a].barrier_key().cmp(&templates[b].barrier_key()));
    let run = add_batches(templates, layouts, input_dir, timing, &[every], false);
    run.added
}

/// The names of the JavaScript layouts whose load can go in more than one way: those that
/// wait for more than their own file, and those with two names, which 11ty imports
/// once or twice by the clock.
pub(crate) fn unsteady_layouts(layouts: &HashMap<String, OrderLayout>) -> HashSet<String> {
    let twice = |l: &OrderLayout| {
        l.engine == OrderEngine::JavaScript
            && layouts
                .values()
                .filter(|o| o.normalized == l.normalized)
                .count()
                > 1
    };
    layouts
        .iter()
        .filter(|(_, l)| l.load != LoadTime::Known || twice(l))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Whether the templates are added in one order however the [`unsteady_layouts`] load. With
/// several that wait for more than their own file it isn't worked out: each may take its own time,
/// so the answer is no. The same where one waits for something [outside](LoadTime::Outside) and
/// a page for the disk: either may be done first.
pub(crate) fn one_order_however_layouts_load(
    templates: &[OrderTemplate],
    layouts: &HashMap<String, OrderLayout>,
    input_dir: &str,
    timing: &'static Timing,
) -> bool {
    let slow = layouts
        .values()
        .filter(|l| l.load != LoadTime::Known)
        .count();
    let outside = layouts.values().any(|l| l.load == LoadTime::Outside);
    if slow > 1 || (outside && templates.iter().any(|t| t.waits(timing))) {
        return false;
    }
    let mut every: Vec<&OrderTemplate> = templates.iter().collect();
    every.sort_by_key(|t| t.barrier_key());
    // Templates that wait for the same things are added in the order they start, so if another
    // comes between two of them it does between the first and the last.
    let mut ends: Vec<(&OrderTemplate, Option<&OrderTemplate>)> = Vec::new();
    for t in every {
        let same = |o: &OrderTemplate| {
            (&o.layout, &o.engine, o.no_layouts, o.date)
                == (&t.layout, &t.engine, t.no_layouts, t.date)
        };
        match ends.iter_mut().find(|(first, _)| same(first)) {
            Some((_, last)) => *last = Some(t),
            None => ends.push((t, None)),
        }
    }
    let ends: Vec<OrderTemplate> = ends
        .into_iter()
        .flat_map(|(first, last)| std::iter::once(first).chain(last))
        .cloned()
        .collect();
    let mut started: Vec<usize> = (0..ends.len()).collect();
    started.sort_by_key(|&t| ends[t].barrier_key());
    let run = |longer: usize, own_imports: bool| {
        let mut sim = Sim::new(&ends, layouts, input_dir, timing);
        sim.longer = longer;
        sim.own_imports = own_imports;
        sim.start(&started, false);
        let (first, last): (Vec<usize>, Vec<usize>) =
            sim.done.iter().partition(|t| !ends[**t].waits(timing));
        ([first, last], sim.now)
    };
    let (order, rounds) = run(0, false);
    // Past the end of all else the order stays the same: pages that wait for the disk come after
    // any number of microtasks, and there are none beside a layout that waits for more. All else
    // may end later than it did here when it has to load an engine itself that the layout asked
    // for first.
    let engines = timing.markdown + timing.html + timing.nunjucks + timing.custom_class;
    let longest = if slow == 0 { 0 } else { rounds + engines };
    (0..=longest)
        .into_par_iter()
        .all(|longer| [false, true].iter().all(|own| run(longer, *own).0 == order))
}

/// `BRRRTY_JS_TRACE`: what the order saw. One line per distinct set of
/// order inputs (data files, layout, dated, engine, added last), with how
/// many templates have it and where the first and last of them landed in
/// the order, then the inputs of the first ten templates added.
pub(crate) fn trace_keys(templates: &[OrderTemplate], order: &[usize]) {
    type Key = (usize, Option<String>, DateSource, bool, OrderEngine, bool);
    let key = |t: &OrderTemplate| -> Key {
        (
            t.data_files,
            t.layout.clone(),
            t.date,
            t.added_last.is_some(),
            t.engine.clone(),
            t.no_layouts,
        )
    };
    let mut groups: Vec<(Key, usize, usize, usize)> = Vec::new();
    for (pos, &i) in order.iter().enumerate() {
        let k = key(&templates[i]);
        match groups.iter_mut().find(|g| g.0 == k) {
            Some(g) => {
                g.1 += 1;
                g.3 = pos;
            }
            None => groups.push((k, 1, pos, pos)),
        }
    }
    for ((files, layout, date, last, engine, no_layouts), n, first, end) in &groups {
        eprintln!(
            "brrrty: order inputs: data_files={files} layout={layout:?} date={date:?} added_last={last} engine={engine:?} no_layouts={no_layouts}: {n} templates, first at {first}, last at {end} in the order"
        );
    }
    for &i in order.iter().take(10) {
        let t = &templates[i];
        eprintln!(
            "brrrty: order entry: {} data_files={} layout={:?} date={:?} (order entry)",
            t.rel.display(),
            t.data_files,
            t.layout,
            t.date
        );
    }
}

/// The microtasks a data file takes to read (see the module's docs).
const DATA_FILE: usize = 3;

/// What templates load that others then find loaded: an engine, or what is read of a layout.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Loads {
    Engine(String),
    Layout(&'static str, String),
}

/// Some templates as 11ty adds them when their data files load in several goes.
pub(crate) struct Batches {
    /// The templates in the order 11ty adds them.
    pub added: Vec<usize>,
    /// What they loaded.
    pub loads: Vec<Loads>,
}

/// The order 11ty adds the templates of `batches` in, when those of one batch have their data at the
/// same time, and those of the next only when nothing is left to do for the batch before. An
/// `import()` waits for the disk and all else for microtasks, so two batches never mix (but for the
/// pages that read the disk for their date, whose order isn't known: they end their batch here).
///
/// Each batch has its templates in the order their data is there. Templates that load late find the engines and layouts that earlier ones asked for. `apart`: the
/// templates of a batch after the first don't meet at the barrier of the global data any more, so one
/// with more data files comes later by the time those take.
pub(crate) fn add_batches(
    templates: &[OrderTemplate],
    layouts: &HashMap<String, OrderLayout>,
    input_dir: &str,
    timing: &'static Timing,
    batches: &[Vec<usize>],
    apart: bool,
) -> Batches {
    let mut sim = Sim::new(templates, layouts, input_dir, timing);
    let mut added = Vec::new();
    for (n, batch) in batches.iter().enumerate() {
        sim.start(batch, apart && n > 0);
        let done = std::mem::take(&mut sim.done);
        let (first, last): (Vec<_>, Vec<_>) =
            done.into_iter().partition(|t| !templates[*t].waits(timing));
        added.extend(first.into_iter().chain(last));
    }
    let loads = sim
        .shared
        .keys()
        .map(|s| {
            let layout = |what, i: &usize| Loads::Layout(what, sim.names[*i].clone());
            match s {
                Shared::Engine(e) => Loads::Engine(format!("{:?}", sim.engines[*e])),
                Shared::CustomClass => Loads::Engine(String::new()),
                Shared::FrontMatter(i) => layout("front matter", i),
                Shared::Import(i) => layout("import", i),
                Shared::Map(i) => layout("map", i),
                Shared::Data(i) => layout("data", i),
            }
        })
        .collect();
    Batches { added, loads }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Shared {
    Engine(usize),
    CustomClass,
    FrontMatter(usize),
    /// The `import()` of a JavaScript layout, by the first instance of its file.
    Import(usize),
    Map(usize),
    Data(usize),
}

#[derive(Clone, Copy)]
enum Kind {
    Template(usize),
    Engine(usize),
    CustomClass,
    FrontMatter(usize),
    Import(usize),
    /// The layout being read.
    Map(usize),
    Data(usize),
}

struct Proc {
    kind: Kind,
    step: usize,
    /// The promise it settles, if shared.
    promise: Option<usize>,
}

struct Promise {
    done: bool,
    /// What to queue when it settles.
    subs: Vec<Job>,
}

enum Job {
    /// Resume the process `n` microtasks from when this job was queued.
    Delay(usize, usize),
    /// The thenable job of an async wrapper (`async f() { return cached }`)
    /// around a shared promise: one microtask after the call. If the promise
    /// has settled, its caller resumes 2 microtasks later (call + 3);
    /// otherwise it subscribes. Checked with `tools/order-calibration`.
    Thenable(usize, usize),
    /// A subscriber's reaction to a settled shared promise: the wrapper
    /// settles, and its caller resumes one microtask later (settle + 2).
    Reaction(usize),
}

/// What a process does next.
enum Next {
    Hop(usize),
    /// Through one async wrapper.
    Use(Shared),
    /// The promise itself: one microtask after it settles, or from now if it has.
    Await(Shared),
    Done,
}

/// A layout instance.
struct Instance {
    engine: usize,
    parent: Option<String>,
    /// Its path in `_includes`.
    file: String,
    /// The microtasks of its `import()`, for a JavaScript one.
    import: Option<usize>,
}

struct Sim<'a> {
    templates: &'a [OrderTemplate],
    layouts: &'a HashMap<String, OrderLayout>,
    input_dir: &'a str,
    timing: &'static Timing,
    /// Past the templates' first calls: an engine asked for now is one only a
    /// layout needs.
    running: bool,
    /// With the round each runs in.
    queue: VecDeque<(usize, Job)>,
    /// The round it is: how many microtasks one after another led here.
    now: usize,
    /// How many more microtasks the layouts take that wait for more than their own file.
    longer: usize,
    /// Whether each name of a JavaScript layout imports it anew.
    own_imports: bool,
    procs: Vec<Proc>,
    promises: Vec<Promise>,
    shared: HashMap<Shared, usize>,
    engines: Vec<OrderEngine>,
    /// `LayoutCache`: key to layout instance.
    cache: HashMap<String, usize>,
    instances: Vec<Instance>,
    /// The name each was asked for by.
    names: Vec<String>,
    /// Templates, in the order their data settles.
    done: Vec<usize>,
}

impl<'a> Sim<'a> {
    fn new(
        templates: &'a [OrderTemplate],
        layouts: &'a HashMap<String, OrderLayout>,
        input_dir: &'a str,
        timing: &'static Timing,
    ) -> Sim<'a> {
        Sim {
            templates,
            layouts,
            input_dir,
            timing,
            running: false,
            queue: VecDeque::new(),
            now: 0,
            longer: 0,
            own_imports: false,
            procs: Vec::new(),
            promises: Vec::new(),
            shared: HashMap::new(),
            engines: Vec::new(),
            cache: HashMap::new(),
            instances: Vec::new(),
            names: Vec::new(),
            done: Vec::new(),
        }
    }

    /// Start `templates`, one after another, and run until nothing is left to do.
    /// `apart`: see [`add_batches`].
    fn start(&mut self, templates: &[usize], apart: bool) {
        let all = self.templates;
        let files = templates.iter().map(|&t| all[t].data_files);
        let least = files.min().unwrap_or(0);
        self.running = false;
        for &t in templates {
            let p = self.new_proc(Kind::Template(t), None);
            match (all[t].data_files - least) * DATA_FILE {
                n if apart && n > 0 => self.push(Job::Delay(n, p)),
                _ => self.advance(p),
            }
        }
        self.running = true;
        self.run();
    }

    fn engine_id(&mut self, engine: &OrderEngine) -> usize {
        match self.engines.iter().position(|e| e == engine) {
            Some(i) => i,
            None => {
                self.engines.push(engine.clone());
                self.engines.len() - 1
            }
        }
    }

    /// `TemplateLayout.getTemplate`: the cached layout for `name`, or a new
    /// one registered under its full key and its path in `_includes`.
    fn layout(&mut self, name: &str) -> Option<usize> {
        let full = match self.input_dir {
            "" | "." | "./" => name.to_string(),
            dir => format!("{}/{name}", dir.trim_end_matches('/')),
        };
        if let Some(&i) = self.cache.get(&full) {
            return Some(i);
        }
        let info = self.layouts.get(name)?.clone();
        let engine = self.engine_id(&info.engine);
        let i = self.instances.len();
        let longer = match info.load {
            LoadTime::Known => 0,
            LoadTime::Longer | LoadTime::Outside => self.longer,
        };
        self.instances.push(Instance {
            engine,
            parent: info.parent,
            file: info.normalized.clone(),
            import: (info.engine == OrderEngine::JavaScript)
                .then_some(self.timing.js_import + longer),
        });
        self.names.push(name.to_string());
        self.cache.insert(full, i);
        self.cache.insert(info.normalized, i);
        Some(i)
    }

    fn new_proc(&mut self, kind: Kind, promise: Option<usize>) -> usize {
        self.procs.push(Proc {
            kind,
            step: 0,
            promise,
        });
        self.procs.len() - 1
    }

    /// The shared promise `s`, made (and its process started) on first use.
    fn shared(&mut self, s: Shared) -> usize {
        if let Some(&p) = self.shared.get(&s) {
            return p;
        }
        self.promises.push(Promise {
            done: false,
            subs: Vec::new(),
        });
        let promise = self.promises.len() - 1;
        self.shared.insert(s, promise);
        let kind = match s {
            Shared::Engine(e) => Kind::Engine(e),
            Shared::CustomClass => Kind::CustomClass,
            Shared::FrontMatter(i) => Kind::FrontMatter(i),
            Shared::Import(i) => Kind::Import(i),
            Shared::Map(i) => Kind::Map(i),
            Shared::Data(i) => Kind::Data(i),
        };
        let proc = self.new_proc(kind, Some(promise));
        self.advance(proc);
        promise
    }

    /// The next instruction of process `p`, moving it on a step.
    fn step(&mut self, p: usize) -> Next {
        let step = self.procs[p].step;
        self.procs[p].step += 1;
        let timing = self.timing;
        match self.procs[p].kind {
            Kind::Template(t) => {
                let layout = self.templates[t].layout.clone();
                match (step, layout) {
                    (0, _) => {
                        let e = self.engine_id(&self.templates[t].engine);
                        Next::Use(Shared::Engine(e))
                    }
                    (1, None) if self.templates[t].no_layouts => {
                        Next::Hop(timing.plain - timing.no_layouts_saving)
                    }
                    (1, None) => Next::Hop(timing.plain),
                    (1, Some(_)) => Next::Hop(timing.to_layout),
                    (2, Some(name)) => match self.layout(&name) {
                        Some(i) => Next::Use(Shared::Data(i)),
                        None => Next::Hop(timing.after_layout),
                    },
                    (3, Some(_)) => Next::Hop(timing.after_layout),
                    (step, layout) => {
                        let reading = if layout.is_some() { 4 } else { 2 };
                        match (self.templates[t].date, timing.file_date) {
                            (DateSource::File, Some(n)) if step == reading => Next::Hop(n),
                            _ => {
                                self.done.push(t);
                                Next::Done
                            }
                        }
                    }
                }
            }
            Kind::Engine(e) => match (self.engines[e].load(timing), step) {
                (Load::Hops(n), 0) if self.running => Next::Hop(n - timing.late_saving),
                (Load::Hops(n), 0) => Next::Hop(n),
                (Load::CustomClass, 0) => Next::Use(Shared::CustomClass),
                (Load::CustomClass, 1) => Next::Hop(1),
                _ => Next::Done,
            },
            Kind::CustomClass => match step {
                0 if self.running => Next::Hop(timing.custom_class - timing.late_saving),
                0 => Next::Hop(timing.custom_class),
                _ => Next::Done,
            },
            Kind::FrontMatter(i) => match (step, self.instances[i].import) {
                (0, _) => Next::Use(Shared::Engine(self.instances[i].engine)),
                (1, None) => Next::Hop(FRONT_MATTER),
                (1, Some(_)) => Next::Hop(JS_TO_IMPORT),
                (2, Some(_)) => {
                    let file = &self.instances[i].file;
                    let first = self.instances.iter().position(|o| o.file == *file);
                    Next::Await(Shared::Import(match first {
                        Some(first) if !self.own_imports => first,
                        _ => i,
                    }))
                }
                (3, Some(_)) => {
                    // One is the await's own.
                    Next::Hop(timing.js_front_matter - JS_TO_IMPORT - timing.js_import - 1)
                }
                _ => Next::Done,
            },
            Kind::Import(i) => match (step, self.instances[i].import) {
                (0, Some(n)) => Next::Hop(n),
                _ => Next::Done,
            },
            Kind::Map(i) => {
                // Read the layout's front matter, move on a microtask, then
                // (`#getTemplateLayoutMap`, on resuming) look up the parent.
                if step == 0 {
                    Next::Use(Shared::FrontMatter(i))
                } else if step % 2 == 1 {
                    // `#getTemplateLayoutMap` resumes one microtask after
                    // `getTemplateLayoutMapEntry` settles.
                    Next::Hop(1)
                } else {
                    match self.instances[i]
                        .parent
                        .clone()
                        .and_then(|n| self.layout(&n))
                    {
                        Some(parent) => {
                            self.procs[p].kind = Kind::Map(parent);
                            Next::Use(Shared::FrontMatter(parent))
                        }
                        None => Next::Done,
                    }
                }
            }
            Kind::Data(i) => match step {
                0 => Next::Use(Shared::Map(i)),
                _ => Next::Done,
            },
        }
    }

    /// Run process `p` until it waits (`await` runs the async function at
    /// once until its first await).
    fn advance(&mut self, p: usize) {
        match self.step(p) {
            Next::Hop(n) => self.push(Job::Delay(n, p)),
            Next::Use(s) => {
                let promise = self.shared(s);
                self.push(Job::Thenable(promise, p));
            }
            Next::Await(s) => {
                let promise = self.shared(s);
                if self.promises[promise].done {
                    self.push(Job::Delay(1, p));
                } else {
                    self.promises[promise].subs.push(Job::Delay(1, p));
                }
            }
            Next::Done => self.settle(p),
        }
    }

    fn settle(&mut self, p: usize) {
        if let Some(promise) = self.procs[p].promise {
            self.promises[promise].done = true;
            for job in std::mem::take(&mut self.promises[promise].subs) {
                self.push(job);
            }
        }
    }

    fn push(&mut self, job: Job) {
        self.queue.push_back((self.now + 1, job));
    }

    fn run(&mut self) {
        while let Some((round, job)) = self.queue.pop_front() {
            self.now = round;
            match job {
                Job::Delay(1, p) => self.advance(p),
                Job::Delay(n, p) => self.push(Job::Delay(n - 1, p)),
                Job::Thenable(promise, p) => {
                    if self.promises[promise].done {
                        self.push(Job::Delay(2, p));
                    } else {
                        self.promises[promise].subs.push(Job::Reaction(p));
                    }
                }
                Job::Reaction(p) => self.push(Job::Delay(1, p)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(rel: &str, data_files: usize, layout: Option<&str>) -> OrderTemplate {
        OrderTemplate {
            rel: PathBuf::from(rel),
            data_files,
            layout: layout.map(str::to_string),
            no_layouts: false,
            date: DateSource::Known,
            added_last: None,
            unplaced: None,
            engine: OrderEngine::of(rel, &[]),
        }
    }

    fn layouts(list: &[(&str, Option<&str>)]) -> HashMap<String, OrderLayout> {
        let mut m = HashMap::new();
        for (file, parent) in list {
            let info = OrderLayout {
                normalized: file.to_string(),
                engine: OrderEngine::of(file, &[]),
                parent: parent.map(str::to_string),
                load: LoadTime::Known,
            };
            m.insert(file.to_string(), info.clone());
            let stem = file.split('.').next().unwrap_or(file);
            m.entry(stem.to_string()).or_insert(info);
        }
        m
    }

    fn order(templates: &[OrderTemplate], l: &HashMap<String, OrderLayout>) -> Vec<String> {
        entry_order(templates, l, ".", Timing::of(3))
            .into_iter()
            .map(|i| templates[i].rel.display().to_string())
            .collect()
    }

    /// Measured (each template's settle time on 11ty's microtask queue):
    /// no layout, Liquid 31, HTML 38, Markdown 46; data files hold a
    /// template back within its time; a layout 51, a chain of two 55.
    #[test]
    fn data_files_and_languages() {
        let l = layouts(&[("l.liquid", None), ("chain.liquid", Some("l.liquid"))]);
        let ts = [
            t("a.md", 0, None),
            t("a1.liquid", 0, None),
            t("a2.liquid", 1, None),
            t("b.liquid", 0, None),
            t("c.html", 0, None),
            t("c1.liquid", 0, Some("chain.liquid")),
            t("l1.liquid", 0, Some("l.liquid")),
            t("l2.md", 0, Some("l.liquid")),
            t("d/x.liquid", 1, None),
            t("d/y.md", 1, None),
            t("e/z.liquid", 0, None),
        ];
        assert_eq!(
            order(&ts, &l),
            [
                "a1.liquid",
                "b.liquid",
                "e/z.liquid",
                "a2.liquid",
                "d/x.liquid",
                "c.html",
                "a.md",
                "d/y.md",
                "l1.liquid",
                "l2.md",
                "c1.liquid"
            ]
        );
    }

    /// Measured: a chain whose parent nobody asked for yet settles after a
    /// plain layout; `layout: post` makes a new layout that takes over
    /// `post.liquid` for every template that asks after it.
    #[test]
    fn layout_cache_and_chains() {
        let l = layouts(&[("post.liquid", None)]);
        let ts = [
            t("a9.md", 0, Some("post")),
            t("b8.liquid", 0, None),
            t("c2.md", 0, Some("post.liquid")),
            t("keys.liquid", 0, None),
            t("docs/Post3.liquid", 2, Some("post.liquid")),
            t("docs/c5.md", 1, Some("post.liquid")),
            t("a/b/b6.md", 1, Some("post.liquid")),
            t("posts/2020/a0.md", 2, None),
        ];
        assert_eq!(
            order(&ts, &l),
            [
                "b8.liquid",
                "keys.liquid",
                "posts/2020/a0.md",
                "docs/Post3.liquid",
                "a9.md",
                "c2.md",
                "docs/c5.md",
                "a/b/b6.md"
            ]
        );
    }

    /// Measured: a Markdown layout costs the Markdown engine's load unless a
    /// Markdown template asked for it first.
    #[test]
    fn a_layout_shares_the_engine_of_its_language() {
        let l = layouts(&[("l.md", None)]);
        let alone = [t("a.liquid", 0, Some("l.md")), t("z.liquid", 0, None)];
        assert_eq!(order(&alone, &l), ["z.liquid", "a.liquid"]);
        let shared = [
            t("a.liquid", 0, Some("l.md")),
            t("m.md", 0, None),
            t("n.html", 0, None),
        ];
        // n settles at 38, m at 46, a at 51.
        assert_eq!(order(&shared, &l), ["n.html", "m.md", "a.liquid"]);
    }

    /// Measured: the Nunjucks engine loads as fast as HTML's, for a
    /// template (`z.njk` at 38, with `h.html`) and for a layout (`b` at 51).
    #[test]
    fn nunjucks_takes_its_place() {
        let l = layouts(&[("n.njk", None)]);
        let ts = [
            t("a.md", 0, None),
            t("b.liquid", 0, Some("n.njk")),
            t("h.html", 0, None),
            t("y.liquid", 0, None),
            t("z.njk", 0, None),
        ];
        assert_eq!(
            order(&ts, &l),
            ["y.liquid", "h.html", "z.njk", "a.md", "b.liquid"]
        );
    }

    /// The first extension that ends the name wins: built-in ones, then the config's in the
    /// order it added them. The part after the last dot alone would mix up `mod.css` and `css`.
    #[test]
    fn a_file_has_the_engine_of_the_first_extension_that_ends_its_name() {
        let custom = |names: &[(&str, bool)]| -> Vec<CustomExtension> {
            names
                .iter()
                .map(|(name, plain_data)| CustomExtension {
                    name: name.to_string(),
                    output: "html".to_string(),
                    permalink: crate::options::CustomPermalink::AsWritten,
                    use_layouts: true,
                    plain_data: *plain_data,
                    reads_text: true,
                    writes_virtual: false,
                })
                .collect()
        };
        let ext = |s: &str| OrderEngine::Extension(s.to_string());
        let long_first = custom(&[("mod.css", true), ("css", true), ("js", false)]);
        assert_eq!(OrderEngine::of("a.mod.css", &long_first), ext("mod.css"));
        assert_eq!(OrderEngine::of("A.CSS", &long_first), ext("css"));
        let short_first = custom(&[("css", true), ("mod.css", true)]);
        assert_eq!(OrderEngine::of("a.mod.css", &short_first), ext("css"));
        assert_eq!(
            OrderEngine::of("app.js", &long_first),
            OrderEngine::Unmeasured("js".to_string())
        );
        assert_eq!(
            OrderEngine::of("app.11ty.js", &long_first),
            OrderEngine::JavaScript
        );
        assert_eq!(OrderEngine::of("p.webc", &[]), ext("webc"));
    }

    /// Measured on 4.0.0-alpha.12 (Node 24): the same structure with other step
    /// counts. No layout: Liquid 41, HTML 52, Markdown 56; every layout 61.
    #[test]
    fn eleventy_4_timing() {
        let l = layouts(&[("main.liquid", None), ("post.md", None)]);
        let ts = [
            t("c0.liquid", 0, Some("main")),
            t("keys.liquid", 0, None),
            t("q3.md", 0, Some("main.liquid")),
            t("x6.html", 0, None),
            t("docs/b3.html", 0, None),
            t("posts/z15.md", 0, None),
            t("x4.liquid", 1, Some("post")),
            t("docs/a1.html", 1, Some("main")),
            t("docs/x2.md", 1, Some("main")),
            t("docs/c3.md", 2, Some("main")),
            t("posts/2020/c6.html", 2, Some("post.md")),
        ];
        let order: Vec<String> = entry_order(&ts, &l, ".", Timing::of(4))
            .into_iter()
            .map(|i| ts[i].rel.display().to_string())
            .collect();
        assert_eq!(
            order,
            [
                "keys.liquid",
                "x6.html",
                "docs/b3.html",
                "posts/z15.md",
                "c0.liquid",
                "docs/a1.html",
                "q3.md",
                "docs/x2.md",
                "docs/c3.md",
                "x4.liquid",
                "posts/2020/c6.html"
            ]
        );
    }

    /// Pages that read their date from the disk come last.
    #[test]
    fn undated_pages_come_last() {
        let l = layouts(&[]);
        let mut ts = [t("a.liquid", 0, None), t("b.md", 0, None)];
        ts[0].date = DateSource::File;
        assert_eq!(order(&ts, &l), ["b.md", "a.liquid"]);
    }

    /// Measured on 3.1.8 (`probe/1019-js-layouts` in brrrty/corpus): a page with a JavaScript
    /// layout is added at 90 on Node 24, and at 106 on Node 22, where Markdown pages ask for it last.
    #[test]
    fn a_javascript_layout_takes_its_import() {
        let l = layouts(&[
            ("j.11ty.js", None),
            ("l.md", None),
            ("m.liquid", Some("k.html")),
            ("k.html", None),
            ("p.liquid", Some("j.11ty.js")),
            ("q.md", Some("j.11ty.js")),
        ]);
        let rest = [
            t("b.liquid", 0, Some("l.md")),
            t("c.liquid", 0, Some("m.liquid")),
            t("d.md", 0, None),
        ];
        let on = |pages: &[OrderTemplate], timing| -> String {
            let ts = [pages, &rest].concat();
            let order = entry_order(&ts, &l, ".", timing);
            let names = order.iter().map(|&i| ts[i].rel.display().to_string());
            names.collect::<Vec<_>>().join(" ")
        };
        let j = Some("j.11ty.js");
        let many = [
            t("a.liquid", 0, j),
            t("a2.md", 0, j),
            t("a3.html", 0, j),
            t("e/a4.liquid", 0, j),
        ];
        assert_eq!(
            on(&many, &ELEVENTY_3),
            "d.md b.liquid c.liquid a.liquid e/a4.liquid a3.html a2.md"
        );
        assert_eq!(
            on(&many, &ELEVENTY_3_NODE_22),
            "d.md c.liquid b.liquid a.liquid e/a4.liquid a3.html a2.md"
        );
        assert_eq!(
            on(&many, &ELEVENTY_4),
            "d.md b.liquid c.liquid a.liquid e/a4.liquid a3.html a2.md"
        );
        let parents = [
            t("a.liquid", 0, Some("q.md")),
            t("a1.liquid", 0, Some("p.liquid")),
            t("a2.liquid", 0, j),
            t("a3.liquid", 0, Some("q.md")),
        ];
        assert_eq!(
            on(&parents, &ELEVENTY_3),
            "d.md b.liquid c.liquid a2.liquid a.liquid a3.liquid a1.liquid"
        );
        assert_eq!(
            on(&parents, &ELEVENTY_3_NODE_22),
            "d.md b.liquid c.liquid a2.liquid a1.liquid a.liquid a3.liquid"
        );
    }

    /// The first and last page of each kind say whether another load time changes the order: here
    /// a page of another kind comes between the two that have the slow layout, or after them.
    #[test]
    fn a_longer_load_is_tried_until_it_changes_the_order() {
        let mut l = layouts(&[
            ("j.11ty.js", None),
            ("i.11ty.js", None),
            ("n.liquid", Some("m.liquid")),
            ("m.liquid", Some("k.html")),
            ("k.html", None),
        ]);
        let same = |ts: &[OrderTemplate], l: &HashMap<String, OrderLayout>| {
            one_order_however_layouts_load(ts, l, ".", &ELEVENTY_3)
        };
        let slow = Some("j.11ty.js");
        let early = [
            t("a.liquid", 0, slow),
            t("b.md", 0, None),
            t("c.md", 0, slow),
        ];
        let late = [t("a.liquid", 0, slow), t("e.liquid", 0, Some("n.liquid"))];
        assert!(same(&late, &l), "no layout may take longer");
        l.retain(|name, _| name.contains('.'));
        l.get_mut("j.11ty.js").unwrap().load = LoadTime::Longer;
        assert!(same(&early, &l));
        assert!(!same(&late, &l));
        l.get_mut("i.11ty.js").unwrap().load = LoadTime::Longer;
        assert!(!same(&early, &l), "two may each take their own time");
    }

    /// A module's imports take microtasks, so a page that waits for the disk is still last. What a
    /// top-level `await` waits for may take longer than the disk.
    #[test]
    fn a_layout_that_waits_for_something_outside_races_with_the_disk() {
        let mut l = layouts(&[("j.11ty.js", None)]);
        let mut ts = [t("a.liquid", 0, Some("j.11ty.js")), t("b.md", 0, None)];
        for (load, date, on_3, on_4) in [
            (LoadTime::Longer, DateSource::File, true, true),
            (LoadTime::Longer, DateSource::Git, true, true),
            (LoadTime::Outside, DateSource::Known, true, true),
            // 4.x doesn't wait for a file's dates.
            (LoadTime::Outside, DateSource::File, false, true),
            (LoadTime::Outside, DateSource::Git, false, false),
        ] {
            l.get_mut("j.11ty.js").unwrap().load = load;
            ts[1].date = date;
            let same = |timing| one_order_however_layouts_load(&ts, &l, ".", timing);
            assert_eq!(same(&ELEVENTY_3), on_3, "{load:?} {date:?} on 3.x");
            assert_eq!(same(&ELEVENTY_3_NODE_22), on_3, "{load:?} {date:?} on 22");
            assert_eq!(same(&ELEVENTY_4), on_4, "{load:?} {date:?} on 4.x");
        }
    }

    /// Measured (seed 1, site 30 of `jslayouts`): the second name of a layout shares the first
    /// one's import, so its pages come before those of a layout asked for in between. Not when the
    /// clock ticked, so the order isn't known then.
    #[test]
    fn a_javascript_layout_with_two_names_is_imported_once() {
        let l = layouts(&[("note.11ty.js", None), ("post.11ty.js", None)]);
        let own_pages = [
            t("a.liquid", 0, Some("note.11ty.js")),
            t("b.liquid", 0, Some("post.11ty.js")),
            t("c.liquid", 0, Some("note")),
        ];
        assert_eq!(order(&own_pages, &l), ["a.liquid", "c.liquid", "b.liquid"]);
        let same = |ts: &[OrderTemplate]| one_order_however_layouts_load(ts, &l, ".", &ELEVENTY_3);
        assert!(!same(&own_pages));
        assert!(same(&[
            own_pages[0].clone(),
            own_pages[2].clone(),
            t("d.md", 0, None)
        ]));
        let mut names: Vec<String> = unsteady_layouts(&l).into_iter().collect();
        names.sort();
        assert_eq!(names, ["note", "note.11ty.js", "post", "post.11ty.js"]);
    }
}
