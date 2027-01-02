//! The build pipeline: discover, parse, resolve, render, write, copy.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use brrrty_js::Value;
use brrrty_liquid::{Engine, EngineOptions, Tz};
use brrrty_markdown::MarkdownRenderer;
use brrrty_nunjucks::EngineOptions as NunjucksOptions;
use indexmap::IndexMap;
use rayon::prelude::*;
use serde_json::Value as Json;

use brrrty_js::clock::StopGuard;

use crate::any_order::{self, Attempt, Names, Places};
use crate::collections::{self, Entry, ExcludeRule, Membership, Page, SETS_PAGES};
use crate::content::{self, ContentPage};
use crate::data::{
    Added, AfterCollections, Applied, BUILD_KEYS, ComputedPlan, DirDataIndex, GlobalData, JsCalls,
    JsSession, JsTemplateLoad, Local, OVERRIDE_PREFIX, PageWrite, clean_tags, config_global,
    frozen_keys, frozen_problem, is_js, js_help, js_object, key_line, load_global, lodash_get,
    merge, page_data, reserved_keys, reserved_problem, run_deferred, shared_array_problem,
};
use crate::discover::{PLUGIN_ONLY_EXTS, discover};
use crate::frontmatter::{Data, FrontJs, split_front_matter_js};
use crate::item_links::{OldItem, Remade};
use crate::layout::{ChainError, JsLayout, LayoutFile, Layouts};
use crate::load_orders::{SetOf, Site};
use crate::loader::FsLoader;
use crate::options::{BuildOptions, JsPosthtml, TemplateEngines, TransformPage};
use crate::options::{CustomExtension, CustomPermalink, custom_entry};
use crate::order::{DateSource, OrderEngine, OrderLayout, OrderTemplate, Timing};
use crate::page::{file_path_stem_of, file_slug_of, resolve_date};
use crate::page_reads::PageReads;
use crate::paginate::{Links, Spec};
use crate::passthrough::copy_passthrough_avoiding;
use crate::permalink::{
    ExtensionCheck, LateExtensions, Located, Locator, Permalink, PermalinkCompiler, moved_to,
    override_unsupported,
};
use crate::plugins::bundle::Render;
use crate::plugins::rss::FeedTemplate;
use crate::plugins::rss::feed::FeedError;
use crate::problem::{Problem, Severity, codes};
use crate::random::{Drawn, PageGuard};
use crate::render::{
    DataEngine, Engines, Job, Pipeline, body_line, empty_js_text, engines_for, js_override,
    names_js, override_engines, override_extension,
};
use crate::reorders::{self, LayoutMove, Reach, Rendered, View};
use crate::scan::ITEM;
use crate::shared_writes::Rendering;
use crate::survey::{Log, Mode};
use crate::templates::Langs;
use brrrty_js::functions::{Turn, Turns, UnitGuard};
use brrrty_js::runtime::{DataWait, LoadTime};
use brrrty_js::traps::{self, FollowWrites, LateReads, Outcome, Writer};

/// What a build did.
#[derive(Debug)]
pub struct BuildReport {
    pub written: usize,
    pub copied: usize,
    pub unchanged: usize,
    pub problems: Vec<Problem>,
    pub elapsed: Duration,
    /// The pages written, in no particular order.
    pub pages: Vec<WrittenPage>,
    /// Each passthrough file now in place: its source relative to the project folder, and
    /// its destination relative to the folder written to.
    pub passthrough: Vec<(PathBuf, PathBuf)>,
    /// Each `getBundleFileUrl` file written, relative to the folder written to, with a hash
    /// of its bytes (only meaningful within one run of the program).
    pub bundle_files: Vec<(PathBuf, u64)>,
    /// The build got as far as writing pages. False when it stopped before any page could
    /// be written: the folders or the settings are wrong, discovery failed, or `strict` met
    /// an error early.
    pub complete: bool,
    /// The templates, relative to the project folder, that had a page left unwritten because
    /// of a problem, in no particular order.
    pub refused: Vec<PathBuf>,
    /// What a [`survey`] build recorded; `None` for a plain build.
    pub survey: Option<crate::survey::Survey>,
    /// The files and folders the config and data scripts read, listed or checked, relative
    /// to the project folder and sorted: what the output depends on besides the sources.
    pub reads: Vec<PathBuf>,
    /// Each JavaScript data file the build saw, and what happened to it.
    pub js_files: Vec<(PathBuf, crate::data::JsFileState)>,
    /// The files Node loaded as code, absolute; `None` when it didn't run or can't tell.
    pub js_loaded: Option<Vec<PathBuf>>,
}

/// A page a build wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenPage {
    /// The template, relative to the project folder.
    pub source: PathBuf,
    /// Its `page.url`.
    pub url: String,
    /// Where it was written, relative to the folder written to.
    pub output: PathBuf,
    /// The `outputPath` a collection function set for it, as the function wrote it.
    pub moved_to: Option<String>,
    /// A hash of the bytes written, to tell whether another copy holds the same bytes
    /// without reading it. Only meaningful within one run of the program.
    pub hash: u64,
    /// 11ty writes it differently on every build: it, or a page whose
    /// output it shows, calls a random filter.
    pub random: bool,
    /// Its path is random too: a random filter placed it.
    pub random_path: bool,
}

/// The hash [`WrittenPage::hash`] holds for `bytes`.
pub fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

impl BuildReport {
    pub fn has_errors(&self) -> bool {
        self.problems
            .iter()
            .any(|p| matches!(p.severity, Severity::Error))
    }
}

/// True when `path` is lexically inside `base` and is not `base` itself.
pub(crate) fn is_inside(base: &Path, path: &Path) -> bool {
    let normalized = crate::options::normalize(path);
    normalized != base && normalized.starts_with(base)
}

/// Join `rel` onto `out`, refusing anything that is not a plain relative path.
fn contained_output_path(out: &Path, rel: &Path) -> Option<PathBuf> {
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let full = out.join(rel);
    is_inside(out, &full).then_some(full)
}

/// What every page of one template shares.
#[derive(Clone)]
struct Source {
    /// Relative to the input folder.
    input_path: PathBuf,
    /// The template's path relative to the project root.
    shown: PathBuf,
    /// The canonical file; `None` for a virtual template.
    real: Option<PathBuf>,
    body: String,
    /// What an item's `template.read()` gives when `rawInput` doesn't: the body before any
    /// preprocessor changed it, when one did (`page.rawInput` is the preprocessed text), and the
    /// body of a page with no `rawInput` at all.
    read_source: Option<String>,
    /// The page's own front matter, as `template.frontMatter.data` gives it.
    raw_front: Arc<IndexMap<String, Value>>,
    /// The keys of the data that come from the page's own front matter and from nowhere else, so
    /// that nothing in them is another page's too, lists included.
    own_keys: Vec<String>,
    /// The same whichever templates the site has: see [`own_of_page`].
    front_alone: Vec<String>,
    body_line: usize,
    engines: Engines,
    layouts: Vec<Arc<LayoutFile>>,
    /// How `eleventyExcludeFromCollections` is read.
    excludes: ExcludeRule,
    /// Whether the page uses layouts at all (`page_uses_layouts`).
    uses_layouts: bool,
    /// Keys left out of the data because Brrrty can't supply their value.
    withheld: Vec<(String, Withheld)>,
    /// The same keys, with why, for a function from JavaScript data that
    /// reads one.
    traps: Vec<(String, String)>,
    /// A feed `feedPlugin` adds: Brrrty renders its Nunjucks template itself.
    feed: Option<Arc<FeedTemplate>>,
}

fn holds_object(v: &Value) -> bool {
    match v {
        Value::Object(_) => true,
        Value::Array(list) => list.iter().any(holds_object),
        // value-wildcard-ok: a function can write into an object only.
        _ => false,
    }
}

/// The keys of an unpaginated page's data that a computed function may write into: they come from
/// its front matter alone (no other page has anything in them), hold an object, and don't place the
/// page.
fn own_of_page(source: &Source) -> Vec<String> {
    let placing = |k: &str| {
        matches!(
            k,
            "permalink"
                | "layout"
                | "tags"
                | "date"
                | "eleventyExcludeFromCollections"
                | "eleventyComputed"
                | "pagination"
                | "page"
                | "collections"
        )
    };
    source
        .front_alone
        .iter()
        .filter(|k| !placing(k) && source.raw_front.get(*k).is_some_and(holds_object))
        .cloned()
        .collect()
}

/// One page to write: a template, or one page pagination made from it.
struct Prepared {
    source: Arc<Source>,
    /// Where it is written; `None` for `permalink: false`, which is still a
    /// page of the collections.
    output_rel: Option<PathBuf>,
    /// Set when a config collection's function moved it from where its permalink put it.
    moved: Option<Moved>,
    data: IndexMap<String, Value>,
    /// Keys a failed collection callback wrote onto this page's item: left out of `data`, like the
    /// template's `withheld` ones, but for this page alone.
    lost: Vec<(String, Withheld)>,
    /// Why none of `data` is what 11ty has: a call that failed replaced it whole. The page isn't
    /// rendered.
    unknown: Option<Withheld>,
    /// `pagination.pageNumber` of a generated page.
    page_number: Option<usize>,
    /// What placing it (its permalink and computed data) did that makes
    /// its data random.
    drawn: Drawn,
    /// The layouts computed data chose, when they differ from the
    /// template's own.
    layouts: Option<Vec<Arc<LayoutFile>>>,
    /// Computed functions that read the collections, run once they exist.
    deferred: Vec<AfterCollections>,
    /// Keys computed data set that Nunjucks doesn't see (11ty 2.x).
    hidden: Vec<String>,
    /// Its place in each order of the names in `collections` its template
    /// paginates, when that order isn't known.
    places: Option<Places>,
}

/// A page a config collection's function moved (`item.outputPath = ...`).
struct Moved {
    /// Where its permalink put it, which `page.outputPath` still says.
    from: PathBuf,
    /// The path the function set, as it wrote it.
    to: String,
    /// Whether the site's 11ty has its transforms and HTML pass go by `to` rather than by
    /// `page.outputPath`.
    handed: bool,
}

impl Prepared {
    /// What this page's data lacks: the template's keys and its own.
    fn withheld(&self) -> Cow<'_, [(String, Withheld)]> {
        if self.lost.is_empty() {
            return Cow::Borrowed(&self.source.withheld);
        }
        Cow::Owned([self.source.withheld.as_slice(), &self.lost].concat())
    }

    fn withheld_keys(&self) -> impl Iterator<Item = &String> {
        let all = self.source.withheld.iter().chain(&self.lost);
        all.map(|(k, _)| k)
    }

    /// Why this page can't be rendered whatever it reads (see [`Prepared::unknown`]).
    fn unknown_problem(&self) -> Option<Problem> {
        let (what, why, fix) = match self.unknown.as_ref()? {
            Withheld::Callback(why) => (
                "a collection callback may have replaced this page's data before it failed",
                why,
                "Fix the problem reported for that collection in the config file.",
            ),
            Withheld::Computed(why) => (
                "a computed function may have replaced this page's data before one was refused",
                why,
                "Fix the problem reported for that computed function.",
            ),
            _ => return None,
        };
        let message = format!("{what}, so Brrrty doesn't have what 11ty has there: {why}");
        let problem = Problem::error(codes::DATA_UNSUPPORTED, message);
        Some(problem.with_path(&self.source.shown).following(fix))
    }

    /// The keys JavaScript can't read of this page's data, with why.
    fn traps(&self) -> Cow<'_, [(String, String)]> {
        if self.lost.is_empty() {
            return Cow::Borrowed(&self.source.traps);
        }
        let lost = self.lost.iter().map(|(k, w)| (k.clone(), w.trap_reason(k)));
        Cow::Owned(self.source.traps.iter().cloned().chain(lost).collect())
    }

    /// One of its lost keys that a function its content (or `layouts`) called read, or may have:
    /// `this.ctx` doesn't say that it lacks one.
    fn lost_key_read(&self, i: usize, layouts: bool) -> Option<&String> {
        if self.lost.is_empty() {
            return None;
        }
        let read = traps::vars_read(i, layouts);
        let mut keys = self.lost.iter().map(|(k, _)| k);
        keys.find(|k| read.all || read.reads(k))
    }

    /// The path transforms get, as 11ty spells it. Its extension is [`Prepared::page_extension`].
    fn transform_path(&self, page: &Value) -> Value {
        match &self.moved {
            Some(moved) if moved.handed => Value::String(moved.to.as_str().into()),
            _ => page.get("outputPath"),
        }
    }

    /// The extension of the path 11ty's HTML pass goes by: [`Prepared::transform_path`]'s.
    fn page_extension(&self) -> &str {
        self.moved
            .as_ref()
            .filter(|m| !m.handed)
            .map(|m| &m.from)
            .or(self.output_rel.as_ref())
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .unwrap_or("")
    }

    /// The layouts that wrap the page.
    fn layouts(&self) -> &[Arc<LayoutFile>] {
        self.layouts.as_deref().unwrap_or(&self.source.layouts)
    }

    /// The page as the collections first hold it: without the values a
    /// computed function sets once they are built.
    fn collection_page(&self) -> Page {
        // The item in a list is the one made in the first order, so it can't
        // say what differs between them (see `ItemsWithheld::add_page`).
        let varies = self
            .places
            .as_ref()
            .is_some_and(any_order::pagination_varies);
        if self.deferred.is_empty() && !varies {
            return Page::new(
                &self.data,
                self.page_number,
                self.source.read_source.as_deref(),
                &self.source.raw_front,
                self.source.excludes,
            );
        }
        let mut data = self.data.clone();
        for d in &self.deferred {
            data.shift_remove(d.root());
        }
        if varies {
            data.shift_remove("pagination");
        }
        Page::new(
            &data,
            self.page_number,
            self.source.read_source.as_deref(),
            &self.source.raw_front,
            self.source.excludes,
        )
    }

    /// The page as problems name it.
    fn label(&self) -> String {
        match self.page_number {
            Some(n) => format!("{} (pagination page {n})", self.source.shown.display()),
            None => self.source.shown.display().to_string(),
        }
    }
}

/// What loading one template gave.
enum Loaded {
    /// A template that loaded.
    Template(Box<Templ>),
    /// A problem with this page.
    Failed(Problem),
    /// A problem in a layout file, the same for every page that uses it.
    LayoutFailed(Problem),
    /// A problem in a data file, the same for every page it applies to.
    DataFailed(Problem),
}

/// A template that loaded.
struct Templ {
    /// Relative to the input folder.
    rel: PathBuf,
    membership: Membership,
    /// The template stays out of `collections.all`: 11ty reads the computed
    /// `eleventyExcludeFromCollections` of a template that isn't paginated
    /// and the raw value of one that is (its pages' computed data never
    /// reaches the template's own).
    all_excluded: bool,
    /// Computed data sets `tags`, which Brrrty can't follow into the
    /// collections yet.
    computed_tags: bool,
    /// What decides when 11ty adds the template to its map (see
    /// [`crate::order`]).
    order: OrderTemplate,
    /// The layouts its data names, by the names they are named with.
    order_layouts: Vec<(String, OrderLayout)>,
    /// The data files that apply to it and can change when 11ty adds it: the JavaScript ones,
    /// and those of an added format whose parser waits (relative to the input folder).
    order_data: Vec<PathBuf>,
    /// A JavaScript data file that didn't run applies to it.
    js_data_unrun: bool,
    pages: Pages,
    /// Why Brrrty can't date its pages. It has none, and the collections it
    /// is in are refused.
    date_problem: Option<Problem>,
}

impl Templ {
    /// Why Brrrty can't say where 11ty adds it, if that can move a name in `collections`.
    ///
    /// A config extension's page that stays out of `collections.all`, with no tags, pagination,
    /// imports or layout, moves none wherever it is added: it names no collection, and loads
    /// nothing another template waits for. eleventy-sass's `getData` pages are like that
    /// (`probes/1210-*` in brrrty/corpus: the same names with and without them). Its own place is
    /// as unknown as any other's: see [`OrderUnknown`].
    fn moves_names(&self) -> Option<&str> {
        let inert = matches!(self.order.engine, OrderEngine::Unmeasured(_))
            && self.order.layout.is_none()
            && self.all_excluded
            && !self.computed_tags
            && self.membership.tags.is_empty()
            && self.membership.pagination.is_none()
            && self.membership.imports.is_empty()
            && !self.membership.unknown_import;
        self.order.unplaced.as_deref().filter(|_| !inert)
    }
}

/// Why the order 11ty adds the templates in isn't known, as the refusals word it. `None`: it is.
/// These are two facts, and there is no third to ask for: a page whose place isn't known may still
/// leave every name in its place.
struct OrderUnknown {
    /// The order of the pages. Whatever follows it goes by this: the computed functions' calls,
    /// what they write onto other pages, the order a config collection is given its pages in.
    pages: Option<String>,
    /// The order of the names in `collections`, for what lists or paginates them. Known whenever
    /// that of the pages is, and where no order of the pages moves a name
    /// (`AddOrders::names_are_certain`).
    names: Option<String>,
}

impl OrderUnknown {
    fn of(templates: &[Templ], data: &DirDataIndex) -> OrderUnknown {
        // A file that waits as it loads holds all its templates up together: that moves none of them
        // where it covers every template.
        let mut waiting: Vec<&PathBuf> = templates.iter().flat_map(|t| &t.order_data).collect();
        waiting.retain(|f| data.waits(f) != DataWait::None);
        waiting.sort();
        waiting.dedup();
        let moves = |f: &&PathBuf| {
            data.waits(f) == DataWait::Call || !templates.iter().all(|t| t.order_data.contains(f))
        };
        let waiting = waiting.into_iter().find(moves).map(|f| slash_path(f));
        let clash = js_data_clash(templates);
        let why = |unplaced: Vec<&str>| {
            // Name what the site has: a `.11ty.js` template, or else the extension whose pages
            // Brrrty can't place.
            let js = unplaced.iter().find(|what| **what == JS_TEMPLATE);
            if let Some(what) = js.or(unplaced.first()) {
                return Some(format!(
                    "whose order 11ty decides by file-read timing on this site: it adds {what} to its template map when the file has loaded"
                ));
            }
            if let Some(file) = &waiting {
                return Some(format!(
                    "whose order 11ty decides by file-read timing on this site: it adds the templates of a data file that waits for something ({file}, as it loads, in its function or in its `addDataExtension` parser) when that is done, after pages that wait for less. Take the wait out, or sort the names in the filter"
                ));
            }
            clash.as_ref().map(|(a, b)| format!(
                "whose order 11ty decides by file-read timing on this site: it adds the templates of two JavaScript data files that cover different templates ({a} and {b}) when each file has loaded, and which loads first changes from build to build. Put the data in one file that covers both (or nest one inside the other), or sort the names in the filter"
            ))
        };
        let pages = templates.iter().filter_map(|t| t.order.unplaced.as_deref());
        OrderUnknown {
            pages: why(pages.collect()),
            names: why(templates.iter().filter_map(Templ::moves_names).collect()),
        }
    }
}

/// Two JavaScript data files that cover different templates, neither
/// covering all the other's: 11ty adds each one's templates when its file
/// has loaded, so the order of their templates changes from build to build.
/// Files that nest (a directory's and one inside it, or a template's and its
/// directory's) and one lone file load in the same order every time.
fn js_data_clash(templates: &[Templ]) -> Option<(String, String)> {
    let mut sets: Vec<&Vec<PathBuf>> = Vec::new();
    for t in templates {
        if !t.order_data.is_empty() && !sets.contains(&&t.order_data) {
            sets.push(&t.order_data);
        }
    }
    let shown = |p: &PathBuf| slash_path(p);
    for (i, a) in sets.iter().enumerate() {
        for b in &sets[i + 1..] {
            let a_in_b = a.iter().all(|f| b.contains(f));
            let b_in_a = b.iter().all(|f| a.contains(f));
            if !a_in_b && !b_in_a {
                let first = a.iter().find(|f| !b.contains(f))?;
                let second = b.iter().find(|f| !a.contains(f))?;
                return Some((shown(first), shown(second)));
            }
        }
    }
    None
}

/// The templates as `load_orders` sees them, in the order given.
fn load_site(
    templates: &[Templ],
    data: &DirDataIndex,
    layouts: HashMap<String, OrderLayout>,
    input_dir: String,
    timing: &'static Timing,
) -> Site {
    let mut files: Vec<&Vec<PathBuf>> = templates.iter().map(|t| &t.order_data).collect();
    files.sort();
    files.dedup();
    let set = |(i, t): (usize, &Templ)| {
        let alone = |f: &PathBuf| data.waits(f) == DataWait::Call;
        if t.order.unplaced.is_some() || t.order_data.iter().any(alone) {
            SetOf::Alone(i)
        } else if t.order_data.is_empty() {
            SetOf::NoFiles
        } else {
            files
                .binary_search(&&t.order_data)
                .map_or(SetOf::Alone(i), SetOf::Files)
        }
    };
    Site {
        templates: templates.iter().map(|t| t.order.clone()).collect(),
        sets: templates.iter().enumerate().map(set).collect(),
        layouts,
        input_dir,
        timing,
    }
}

/// The pages of a template: made, or waiting for the collections they
/// paginate.
enum Pages {
    /// Every page of the template, including ones with no output. Empty for
    /// empty pagination.
    Ready(Vec<Prepared>),
    Deferred(Box<Deferred>),
}

/// A template that paginates a collection: it can only be expanded once the
/// collections it reads exist, in 11ty's order.
struct Deferred {
    source: Arc<Source>,
    values: Data,
    plan: Option<ComputedPlan>,
    spec: Spec,
    rel: PathBuf,
    shown: PathBuf,
    data_engine: DataEngine,
    /// Where `permalink` and `pagination` come from, when not the page.
    permalink_from: Option<String>,
    permalink_line: Option<usize>,
    output_ext: Option<String>,
    custom: Option<String>,
    compiler: Option<PermalinkCompiler>,
    pagination_from: Option<String>,
    pagination_line: Option<usize>,
}

/// A template that has no file: an `addTemplate` call, or a feed the RSS plugin adds.
struct Virtual {
    content: String,
    data: Data,
    /// A feed's own template, which Brrrty renders itself.
    feed: Option<Arc<FeedTemplate>>,
    /// Its place among the virtual templates, in the order they were added.
    added: usize,
}

/// What every page shares while loading.
struct Shared<'a> {
    /// The date of a page with no file to date it. One for the whole build: 11ty's own
    /// `new Date()`s mostly fall in one millisecond, which leaves such pages in path
    /// order, and a date read per page would order them by thread timing.
    now: SystemTime,
    /// How the site's 11ty reads `eleventyExcludeFromCollections`.
    excludes: ExcludeRule,
    /// Whether the site's 11ty gives `pagination.before` its `javascriptFunctions` as `this`.
    before_gets_functions: bool,
    /// Whether the site's 11ty hides from Nunjucks what computed data sets over the template's
    /// data on a paginated page: 2.x.
    computed_hides: bool,
    /// Whether an `index` page's `fileSlug` drops its folder's date, as the site's 11ty does.
    strips_folder_date_from_slug: bool,
    /// `EleventyVersion::sets_page_date_first` for the site.
    sets_page_date_first: bool,
    /// `EleventyVersion::page_has_template_syntax` for the site.
    page_has_template_syntax: bool,
    /// `EleventyVersion::locates_paginated_pages_before_computed_data` for the site.
    locates_before_computed: bool,
    /// `EleventyVersion::lists_a_paginated_pages_own_keys_first` for the site.
    paginated_keys_first: bool,
    /// `EleventyVersion::page_has_raw_input` for the site.
    page_has_raw_input: bool,
    /// Whether the site's 11ty renders a computed array in place.
    computed_arrays_in_place: bool,
    langs: &'a Langs<'a>,
    /// `markdownTemplateEngine` and `htmlTemplateEngine`.
    template_engines: TemplateEngines,
    /// `setFrontMatterParsingOptions` with an excerpt.
    excerpt: Option<&'a crate::options::FrontMatterExcerpt>,
    input: &'a Path,
    input_rel: &'a Path,
    layouts: &'a Layouts<'a>,
    /// The output folder as 11ty spells it in `page.outputPath`.
    output_shown: String,
    /// Global data: `_data`, then `eleventy` and `pkg`.
    global: Data,
    /// Top-level global data keys Brrrty can't supply, and why.
    withheld: BTreeMap<String, Withheld>,
    /// Directory and template data files.
    dir_data: &'a DirDataIndex,
    data_dir: PathBuf,
    /// Virtual templates (the feeds), by their path in the input folder.
    virtuals: &'a HashMap<PathBuf, Virtual>,
    /// The survey being recorded, in a survey build.
    survey: Option<&'a Log>,
    /// Collection items whose `data` lacks keys Brrrty can't supply.
    items_withheld: Mutex<ItemsWithheld>,
    /// JavaScript templates loaded in Node, by path in the input folder,
    /// or why one can't be used.
    js_templates: &'a HashMap<PathBuf, Result<JsTemplate, Problem>>,
    /// `---js` front matter, evaluated.
    front_js: &'a FrontJs,
    /// Warnings found while pages are placed, for the report.
    warnings: Mutex<Vec<Problem>>,
    /// The custom extensions (`addExtension`) from the JS config.
    custom_extensions: &'a [crate::options::CustomExtension],
    /// `addPreprocessor` from the JS config.
    preprocessors: Option<&'a crate::options::JsPreprocessors>,
    /// `addUrlTransform` from the JS config.
    url_transforms: Option<&'a crate::options::JsUrlTransforms>,
    /// `addDateParsing` from the JS config.
    date_parsing: Option<&'a crate::options::JsDateParsing>,
    /// `setDateTimeZone` from the JS config.
    date_time_zone: Option<&'static brrrty_js::tz::Zone>,
    /// The permalinks without an extension, when the config's collections may move their pages.
    extensions: ExtensionCheck,
    late_extensions: Option<LateExtensions>,
    /// The site has an 11ty config file that didn't run, which may add collections.
    open_config: bool,
    /// See [`CollectionsState::rhai_config`].
    rhai_config: bool,
}

/// JavaScript templates loaded in Node, by path in the input folder, or why
/// one can't be used.
type JsTemplates = HashMap<PathBuf, Result<JsTemplate, Problem>>;

/// A JavaScript template loaded in the site's Node: its instance's id, and
/// its data, which 11ty takes as its front matter.
struct JsTemplate {
    id: brrrty_js::runtime::TemplateId,
    data: Data,
    /// A Markdown or HTML page loaded under the `markdownTemplateEngine` or
    /// `htmlTemplateEngine` extension, not a template of its own: its text and front matter are
    /// read as usual.
    pre: Option<Pre>,
    /// See [`brrrty_js::runtime::LoadedTemplate::own_text`].
    own_text: bool,
}

/// Which page format a custom engine runs on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pre {
    Markdown,
    Html,
    /// A page of a built-in format whose front matter `templateEngineOverride` names the
    /// extension.
    Override,
}

/// The filters 11ty's plugins add for every template language: the RSS
/// plugin's, or the HTML `<base>` plugin's two alone.
fn plugin_filters(
    rss: bool,
    html_base: Option<crate::plugins::rss::HtmlBase>,
    prefix: &str,
) -> Vec<(&'static str, brrrty_liquid::ArgsFilterFn)> {
    if rss {
        crate::plugins::rss::universal_filters()
    } else if let Some(plugin) = html_base {
        crate::plugins::rss::html_base_filters(plugin, prefix)
    } else {
        Vec::new()
    }
}

/// The I18n plugin's filters (and the locale-aware `getCollectionItem` ones it makes 11ty use).
fn i18n_filters(
    options: Option<&crate::plugins::i18n::Options>,
    map: &crate::plugins::i18n::Shared,
) -> Vec<(String, brrrty_liquid::ArgsFilterFn)> {
    use crate::plugins::i18n;
    let Some(o) = options else {
        return Vec::new();
    };
    vec![
        (o.url_filter.clone(), i18n::url_filter(map.clone())),
        (o.links_filter.clone(), i18n::links_filter(map.clone())),
        ("locale_page".to_string(), i18n::page_filter(map.clone())),
        (
            "getCollectionItem".to_string(),
            i18n::collection_item_filter(map.clone(), 0),
        ),
        (
            "getPreviousCollectionItem".to_string(),
            i18n::collection_item_filter(map.clone(), -1),
        ),
        (
            "getNextCollectionItem".to_string(),
            i18n::collection_item_filter(map.clone(), 1),
        ),
    ]
}

/// What Brrrty adds to the site's own LiquidJS besides the config's functions, for the worker's
/// `liquidRunner`: the filters Brrrty runs (11ty's own the config didn't replace, those from
/// brrrty.config.rhai and from the plugins, which replace the config's, as in the build's own
/// engine), the bundles, the highlighter's tag, and the tags it can't run there.
fn liquid_host(
    config: &crate::ConfigOptions,
    rss: bool,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    highlight: bool,
) -> Value {
    let prefix = config.path_prefix.as_deref();
    let map = crate::plugins::i18n::Shared::default();
    let of_config = |name: &str| {
        config
            .js_filters
            .iter()
            .any(|f| f.engine != crate::options::FilterEngine::Nunjucks && f.name == name)
    };
    let elevens = brrrty_js::eleventy_filters_with(prefix)
        .into_iter()
        .map(|(n, _)| n.to_string())
        .chain(["inputPathToUrl".to_string(), "renderTransforms".to_string()])
        // Refused when it is called, by name.
        .chain(config.render_plugin.then(|| "renderContent".to_string()))
        .chain(
            crate::plugins::collection_item::filters()
                .into_iter()
                .map(|(n, _)| n.to_string()),
        )
        .chain(
            i18n_filters(config.i18n.as_ref(), &map)
                .into_iter()
                .map(|(n, _)| n),
        )
        .filter(|n| !of_config(n));
    let later = config.filters.iter().map(|f| f.name.clone()).chain(
        plugin_filters(rss, config.html_base, prefix.unwrap_or("/"))
            .into_iter()
            .map(|(n, _)| n.to_string())
            .filter(|n| !config.replaced_filters.liquid.contains(n)),
    );
    let render_plugin: &[&str] = if config.render_plugin {
        &["renderTemplate", "renderFile"]
    } else {
        &[]
    };
    let list = |names: Vec<String>| {
        Value::Array(Arc::new(
            names.into_iter().map(|n| Value::String(n.into())).collect(),
        ))
    };
    let host: IndexMap<String, Value> = [
        ("filters", list(elevens.chain(later).collect())),
        ("i18n", Value::Bool(config.i18n.is_some())),
        (
            "bundles",
            list(bundles.map(|b| b.names()).unwrap_or_default()),
        ),
        ("highlight", Value::Bool(highlight)),
        (
            "refused",
            list(render_plugin.iter().map(|n| n.to_string()).collect()),
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    Value::Object(Arc::new(host))
}

/// The syntax highlighting plugin's `{% highlight args %}body{% endhighlight %}`, which LiquidJS
/// asks for from Node: `(args, body)`, each as written.
fn highlight_liquid_tag(
    plugin: &crate::plugins::syntaxhighlight::SyntaxHighlight,
) -> brrrty_liquid::ArgsFilterFn {
    use crate::plugins::syntaxhighlight::Error;
    let plugin = plugin.clone();
    Arc::new(move |input, args, _| {
        let body = args.first().cloned().unwrap_or(Value::Undefined);
        plugin
            .liquid_tag(&input.to_js_string(), &body.to_js_string())
            .map(|html| Value::String(html.into()))
            .map_err(|e| match e {
                Error::Unsupported(why) => format!(
                    "{}can't highlight this the way 11ty does: {why}",
                    brrrty_js::REFUSAL_PREFIX
                ),
                Error::Thrown(why) => why,
            })
    })
}

/// The syntax highlighting plugin's `highlight` JavaScript function.
fn highlight_js_function(
    plugin: &crate::plugins::syntaxhighlight::SyntaxHighlight,
) -> brrrty_liquid::ArgsFilterFn {
    use crate::plugins::syntaxhighlight::Error;
    let plugin = plugin.clone();
    Arc::new(move |input, args, _| {
        let all: Vec<Value> = std::iter::once(input.clone())
            .chain(args.iter().cloned())
            .collect();
        plugin
            .js_function(&all)
            .map(|html| Value::String(html.into()))
            .map_err(|e| match e {
                Error::Unsupported(why) => format!(
                    "{}can't highlight this the way 11ty does: {why}",
                    brrrty_js::REFUSAL_PREFIX
                ),
                Error::Thrown(why) => why,
            })
    })
}

/// The config's functions on a JavaScript template's `this`: the last registration of each
/// name, as 11ty's one map keeps it.
fn js_this_functions(
    registered: &[(String, crate::options::JsThis)],
    highlight: Option<&crate::plugins::syntaxhighlight::SyntaxHighlight>,
) -> IndexMap<String, crate::options::JsThis> {
    use crate::options::JsThis;
    registered
        .iter()
        .filter(|(_, f)| match f {
            JsThis::Node(_) | JsThis::Bundle => true,
            JsThis::Highlight => highlight.is_some_and(|p| p.has_js_function()),
        })
        .cloned()
        .collect()
}

/// Brrrty's filters by name, as a JavaScript template calls them on `this`:
/// 11ty's own, the config's, then the RSS plugin's, a later one replacing
/// an earlier one of the same name, as in the template engines. 11ty's
/// others (`getBundle`, ...) refuse the render.
///
/// A plugin's is here also when the JS config replaced it: Node runs what `this` has
/// (`JsSession::node_filters`), and that may call the plugin's, from `getFilter`.
fn js_filters(
    options: &crate::ConfigOptions,
    rss: bool,
    input_path_to_url: brrrty_liquid::ArgsFilterFn,
    plugin_own: Vec<(String, brrrty_liquid::ArgsFilterFn)>,
    bundles: Option<Arc<crate::plugins::bundle::Bundles>>,
) -> crate::data::JsFilters {
    let path_prefix = options.path_prefix.as_deref();
    type Run = Arc<dyn Fn(&Value, &[Value]) -> Result<Value, String> + Send + Sync>;
    let mut table: HashMap<String, Run> = HashMap::new();
    for (name, f) in brrrty_js::eleventy_filters_with(path_prefix) {
        let run: Run =
            Arc::new(move |input, args| f(input, args, &brrrty_js::FilterEnv::new(Tz::Local)));
        table.insert(name.to_string(), run);
    }
    // 11ty's own comes first, so the config's filter of the same name wins.
    for (name, f) in crate::plugins::collection_item::filters() {
        let run: Run =
            Arc::new(move |input, args| f(input, args, &brrrty_liquid::FilterCtx::new(Tz::Local)));
        table.insert(name.to_string(), run);
    }
    table.insert(
        "inputPathToUrl".to_string(),
        Arc::new(move |input, args| {
            input_path_to_url(input, args, &brrrty_liquid::FilterCtx::new(Tz::Local))
        }),
    );
    // The bundles' paired shortcodes, which `javascriptFunctions` holds as `css`, `js`, ...: the
    // worker asks for them as `bundle:<name>`, and for `addToPage` as `addToPage:<name>`. A
    // template's `this.css` is `bundleThis:<name>`, answered below with its own refusals.
    let managers = bundles.clone();
    if let Some(b) = bundles {
        for name in b.names() {
            let (b, n) = (b.clone(), name.clone());
            table.insert(
                format!("bundle:{name}"),
                Arc::new(move |input, args| {
                    let all: Vec<Value> = std::iter::once(input.clone())
                        .chain(args.iter().cloned())
                        .collect();
                    b.add_from_js(&n, &all).map(|()| Value::String("".into()))
                }),
            );
        }
    }
    let args_filters = plugin_own
        .into_iter()
        .chain(
            options
                .filters
                .iter()
                .map(|f| (f.name.clone(), f.run.clone())),
        )
        .chain(
            plugin_filters(rss, options.html_base, path_prefix.unwrap_or("/"))
                .into_iter()
                .map(|(n, f)| (n.to_string(), f)),
        );
    for (name, f) in args_filters {
        // A filter that reads `this.page` asks for the caller's (`functions::this_page`).
        let run: Run =
            Arc::new(move |input, args| f(input, args, &brrrty_liquid::FilterCtx::new(Tz::Local)));
        table.insert(name, run);
    }
    Arc::new(move |name: &str, args: &[Value]| {
        if let Some(bundle) = name.strip_prefix(brrrty_js::runtime::ADD_TO_PAGE) {
            return match &managers {
                Some(b) => b.add_to_page(bundle, args).map(|()| Value::Undefined),
                None => Err("calls `addToPage`, and no bundle is added".to_string()),
            };
        }
        if let Some(bundle) = name.strip_prefix(brrrty_js::runtime::BUNDLE_THIS) {
            return match &managers {
                Some(b) => b
                    .add_from_this(bundle, args)
                    .map(|()| Value::String("".into())),
                None => Err(format!("calls `this.{bundle}`, and no bundle is added")),
            };
        }
        let Some(f) = table.get(name) else {
            return Err(format!(
                "calls `this.{name}`, one of the filters 11ty gives a JavaScript template, which Brrrty doesn't have yet"
            ));
        };
        let (input, rest) = match args.split_first() {
            Some((first, rest)) => (first.clone(), rest),
            None => (Value::Undefined, &[][..]),
        };
        f(&input, rest).map_err(|why| match why.strip_prefix(brrrty_js::REFUSAL_PREFIX) {
            Some(rest) => format!("calls `this.{name}`, and Brrrty {rest}"),
            None => format!(
                "calls `this.{name}`, which fails here ({why}); in 11ty the error is thrown inside the template"
            ),
        })
    })
}

/// A JavaScript template's or layout's data as front matter, or why it
/// can't be: a part of it that can't cross exactly. A Buffer the worker kept is no such part: a
/// page is refused only if something outside Node reads it.
fn js_template_data(d: &brrrty_js::runtime::Decoded, shown: &Path) -> Result<Data, Problem> {
    let (value, rest) = crate::data::keep_in_node(d, shown);
    if let Some((at, what)) = crate::data::first_unusable(&rest) {
        return Err(Problem::error(
            codes::JS_DATA_VALUE,
            format!(
                "this template's `data` holds {what} at {}, which can't cross from JavaScript to Brrrty exactly",
                brrrty_js::runtime::path_text(&at)
            ),
        )
        .with_path(shown)
        .with_help("Give `data` plain values there: objects, arrays, strings, numbers, booleans, null or Dates. For a luxon DateTime, use .toJSDate() or a formatted string."));
    }
    Ok(match value {
        Value::Object(o) => Arc::unwrap_or_clone(o),
        _ => Data::new(),
    })
}

/// A virtual template of an extension that takes its files' content from their module.
fn unread_virtual_template(shown: &Path, ext: &str) -> Problem {
    Problem::error(
        codes::JS_TEMPLATE_INVALID,
        format!("a virtual template (`addTemplate`) of the `{ext}` extension, which aliases `11ty.js` or imports its files: 11ty doesn't read its content as text, and Brrrty can't follow that yet"),
    )
    .with_path(shown)
    .with_help("put the template in a file")
}

/// The layout a page's data names, when it is a name.
fn layout_name(data: &Data) -> Option<String> {
    match data.get("layout") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
        _ => None,
    }
}

/// Load every JavaScript template (`templates`, relative to the input
/// folder) in Node, after telling it the names on `this` (`filters`); then
/// the JavaScript layouts some page uses: those `names` (the layouts the
/// other pages and the data name) and the templates' own data name, and
/// the layouts those name in turn, as 11ty imports a layout only when a
/// page asks for it. `None` when JavaScript doesn't run.
#[allow(clippy::too_many_arguments)]
fn load_js_templates(
    js: &mut JsSession<'_>,
    input: &Path,
    input_rel: &Path,
    root: &Path,
    templates: &[PathBuf],
    config: &crate::options::ConfigOptions,
    layouts: &Layouts<'_>,
    names: Vec<String>,
    js_fallback: &HashMap<PathBuf, String>,
    virtuals: &HashMap<PathBuf, Virtual>,
) -> Option<(JsTemplates, crate::layout::JsLayouts)> {
    let any_js_layout = !layouts.js_files().is_empty();
    if !js.on() || (templates.is_empty() && !any_js_layout) {
        return None;
    }
    let mut pages = HashMap::new();
    let mut names = names;
    for rel in templates {
        let shown = input_rel.join(rel);
        // A page whose body is an extension's source: its override names one, or it is a
        // Markdown or HTML page under a custom `markdownTemplateEngine`.
        let overridden = front_override(config, layouts.front_js(), &input.join(rel), rel)
            .filter(|_| !virtuals.contains_key(rel))
            .map(|ext| (ext, Pre::Override));
        if let Some((ext, kind)) = overridden.or_else(|| pre_extension(config, rel)) {
            let r = match load_custom_page(
                js,
                layouts.front_js(),
                &input.join(rel),
                &shown,
                ext,
                false,
                config.front_matter_excerpt.as_ref(),
                virtuals.get(rel),
            ) {
                Ok(Some((JsTemplateLoad::Loaded(t), _))) => Ok(JsTemplate {
                    id: t.id,
                    data: Data::new(),
                    pre: Some(kind),
                    own_text: t.own_text,
                }),
                Ok(Some((JsTemplateLoad::Failed(p), _))) | Err(p) => Err(p),
                Ok(Some((JsTemplateLoad::Unavailable, _))) | Ok(None) => return None,
            };
            pages.insert(rel.clone(), r);
            continue;
        }
        let loaded = match config.custom_extension(rel) {
            // Written as it is: nothing to load.
            Some(c) if c.writes_virtual && virtuals.contains_key(rel) => continue,
            // 11ty gives the `compile` of any other `11ty.js` alias (or of an entry that
            // imports its files) the content of a virtual template unread. Text no engine
            // would change is left to the render below; the rest is refused.
            Some(c) if !c.reads_text && virtuals.contains_key(rel) => {
                let content = &virtuals[rel].content;
                if content.contains("{{") || content.contains("{%") {
                    pages.insert(rel.clone(), Err(unread_virtual_template(&shown, &c.name)));
                }
                continue;
            }
            Some(c) => {
                match load_custom_page(
                    js,
                    layouts.front_js(),
                    &input.join(rel),
                    &shown,
                    &c.name,
                    false,
                    config.front_matter_excerpt.as_ref(),
                    virtuals.get(rel),
                ) {
                    Ok(Some((load, front))) => {
                        // The file's front matter is the template's data.
                        let own = match &load {
                            JsTemplateLoad::Loaded(t) => js_template_data(&t.data, &shown),
                            _ => Ok(Data::new()),
                        };
                        Ok((load, Some((front, own))))
                    }
                    Ok(None) => return None,
                    Err(p) => Err(p),
                }
            }
            None => Ok((js.load_template(&input.join(rel), &shown, false), None)),
        };
        let r = match loaded {
            Err(p) => Err(p),
            Ok((JsTemplateLoad::Loaded(t), front)) => match front {
                Some((front, own)) => own.map(|own| {
                    let mut data = front;
                    data.extend(own);
                    JsTemplate {
                        id: t.id,
                        data,
                        pre: None,
                        own_text: t.own_text,
                    }
                }),
                None => js_template_data(&t.data, &shown).map(|data| JsTemplate {
                    id: t.id,
                    data,
                    pre: None,
                    own_text: t.own_text,
                }),
            },
            Ok((JsTemplateLoad::Failed(p), _)) => Err(p),
            Ok((JsTemplateLoad::Unavailable, _)) => return None,
        };
        if let Ok(t) = &r {
            names.extend(layout_name(&t.data).or_else(|| js_fallback.get(rel).cloned()));
        }
        pages.insert(rel.clone(), r);
    }
    let mut found = HashMap::new();
    if !any_js_layout {
        return Some((pages, found));
    }
    // Follow the names, a wave at a time, each wave's files in path order.
    let mut seen: HashSet<PathBuf> = HashSet::new();
    while !names.is_empty() {
        let mut files: Vec<PathBuf> = names
            .drain(..)
            .filter_map(|n| layouts.find_file(&n))
            .filter(|f| seen.insert(f.clone()))
            .collect();
        files.sort();
        for full in files {
            let file_name = full
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_js = crate::page::without_js_extension(&file_name).is_some();
            let custom = config
                .custom_extension(Path::new(&file_name.to_lowercase()))
                .map(|c| c.name.clone());
            // A virtual one is never loaded in Node: the lookup refuses those languages.
            if layouts.is_virtual(&full) || (!is_js && custom.is_none()) {
                // Another language's layout names the next by its front matter.
                names.extend(layouts.parent_of(&full));
                continue;
            }
            let shown = crate::options::root_relative(root, &full);
            let r = match &custom {
                Some(ext) => {
                    match load_custom_page(
                        js,
                        layouts.front_js(),
                        &full,
                        &shown,
                        ext,
                        true,
                        config.front_matter_excerpt.as_ref(),
                        None,
                    ) {
                        Ok(Some((JsTemplateLoad::Loaded(t), front))) => {
                            js_template_data(&t.data, &shown).map(|own| {
                                let mut data = front;
                                data.extend(own);
                                JsLayout {
                                    id: t.id,
                                    data,
                                    load: t.load,
                                }
                            })
                        }
                        Ok(Some((JsTemplateLoad::Failed(p), _))) | Err(p) => Err(p),
                        Ok(Some((JsTemplateLoad::Unavailable, _))) | Ok(None) => return None,
                    }
                }
                None => match js.load_template(&full, &shown, true) {
                    JsTemplateLoad::Loaded(t) => {
                        js_template_data(&t.data, &shown).map(|data| JsLayout {
                            id: t.id,
                            data,
                            load: t.load,
                        })
                    }
                    JsTemplateLoad::Failed(p) => Err(p),
                    JsTemplateLoad::Unavailable => return None,
                },
            };
            if let Ok(l) = &r {
                names.extend(layout_name(&l.data));
            }
            let real = full.canonicalize().unwrap_or_else(|_| full.clone());
            found.insert(real, r);
        }
    }
    Some((pages, found))
}

/// Whether `file` has the extension of Markdown files. 11ty makes its Markdown engine for it
/// whatever the file's `templateEngineOverride` or the config's `addExtension` say.
fn is_md(file: &Path) -> bool {
    file.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Whether the layouts `names` name, or those they name in turn, include a Markdown one. `js`
/// holds the JavaScript layouts' own data.
fn names_md_layout(
    mut names: Vec<String>,
    layouts: &Layouts<'_>,
    js: &crate::layout::JsLayouts,
) -> bool {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    while let Some(name) = names.pop() {
        let Some(file) = layouts.find_file(&name).filter(|f| seen.insert(f.clone())) else {
            continue;
        };
        if is_md(&file) {
            return true;
        }
        let real = file.canonicalize().unwrap_or_else(|_| file.clone());
        names.extend(match js.get(&real) {
            Some(Ok(l)) => layout_name(&l.data),
            Some(Err(_)) => None,
            None => layouts.parent_of(&file),
        });
    }
    false
}

/// Whether `rel`, in the input folder, is inside the includes or layouts folder, when that
/// folder isn't the input folder or one around it.
fn in_template_folder(input: &Path, config: &crate::options::ConfigOptions, rel: &Path) -> bool {
    let normalize = crate::options::normalize;
    let path = normalize(&input.join(rel));
    [config.includes_dir(), config.layouts_dir()]
        .iter()
        .map(|d| normalize(&input.join(d)))
        .any(|d| !input.starts_with(&d) && path.starts_with(&d))
}

/// The layout the front matter of `file` names.
fn front_layout(file: &Path, front_js: &FrontJs) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let (front, _) = crate::frontmatter::split_front_matter_js(&text, front_js, file).ok()?;
    layout_name(&front)
}

/// The layout a virtual template names: its `addTemplate` data is over its front matter.
fn virtual_layout(page: &Virtual, file: &Path, front_js: &FrontJs) -> Option<String> {
    // A front matter that can't be read is reported when the page loads.
    let mut front = crate::frontmatter::split_front_matter_js(&page.content, front_js, file)
        .map(|(front, _)| front)
        .unwrap_or_default();
    front.extend(page.data.clone());
    layout_name(&front)
}

/// The custom extension that the front matter `templateEngineOverride` of the page at `rel`
/// (the file `full`) names, when it is a page of a built-in format: it loads in Node before
/// the data cascade runs.
fn front_override<'a>(
    config: &'a crate::options::ConfigOptions,
    front_js: &FrontJs,
    full: &Path,
    rel: &Path,
) -> Option<&'a str> {
    if config.custom_extensions.is_empty()
        || config.custom_extension(rel).is_some()
        || is_js_template(rel)
    {
        return None;
    }
    let text = fs::read_to_string(full).ok()?;
    if !text.contains("templateEngineOverride") {
        return None;
    }
    let (front, _) = crate::frontmatter::split_front_matter_js(&text, front_js, full).ok()?;
    let over = front.get("templateEngineOverride")?;
    let (i, _) = override_extension(over, &config.custom_extensions)?;
    let c = &config.custom_extensions[i];
    c.reads_text.then_some(c.name.as_str())
}

/// The custom extension that renders the Markdown or HTML page at `rel` first, when
/// `markdownTemplateEngine` or `htmlTemplateEngine` names one.
fn pre_extension<'a>(
    config: &'a crate::options::ConfigOptions,
    rel: &Path,
) -> Option<(&'a str, Pre)> {
    use crate::options::FormatEngine::Custom;
    let ext = rel.extension()?.to_str()?.to_ascii_lowercase();
    let (Custom(i), kind) = (match ext.as_str() {
        "md" => (config.template_engines.markdown, Pre::Markdown),
        "html" => (config.template_engines.html, Pre::Html),
        _ => return None,
    }) else {
        return None;
    };
    Some((config.custom_extensions[i].name.as_str(), kind))
}

/// The text of a file of a custom extension, its front matter, and its body after an excerpt.
fn read_custom_text(
    front_js: &FrontJs,
    full: &Path,
    shown: &Path,
    excerpt: Option<&crate::options::FrontMatterExcerpt>,
    virt: Option<&Virtual>,
) -> Result<(String, Data, String), Problem> {
    let text = match virt {
        Some(v) => v.content.clone(),
        None => {
            let bytes = fs::read(full).map_err(|e| {
                Problem::error(codes::TEMPLATE_UNREADABLE, format!("cannot read file: {e}"))
                    .with_path(shown)
            })?;
            String::from_utf8(bytes).map_err(|_| {
                Problem::error(codes::TEMPLATE_NOT_UTF8, "file is not valid UTF-8")
                    .with_path(shown)
                    .with_help("save the file as UTF-8")
            })?
        }
    };
    let (mut front, body) =
        split_front_matter_js(&text, front_js, full).map_err(|p| p.with_path(shown))?;
    // 11ty reads a custom format through gray-matter too, so it compiles the excerpted body.
    let excerpted = excerpt
        .map(|opts| crate::frontmatter::apply_excerpt(&mut front, &text, body, opts))
        .transpose()
        .map_err(|p| p.with_path(shown))?
        .flatten();
    let body = excerpted.unwrap_or_else(|| body.to_string());
    Ok((text, front, body))
}

/// Read a file of a custom extension (`addExtension`), or take a virtual template's content,
/// split its front matter off and load it in Node with the rest as its content. `Ok(None)`:
/// Node is unavailable.
#[allow(clippy::too_many_arguments)]
fn load_custom_page(
    js: &mut JsSession<'_>,
    front_js: &FrontJs,
    full: &Path,
    shown: &Path,
    ext: &str,
    layout: bool,
    excerpt: Option<&crate::options::FrontMatterExcerpt>,
    virt: Option<&Virtual>,
) -> Result<Option<(JsTemplateLoad, Data)>, Problem> {
    let (_, front, body) = read_custom_text(front_js, full, shown, excerpt, virt)?;
    match js.load_custom_template(full, shown, ext, &body, layout) {
        JsTemplateLoad::Unavailable => Ok(None),
        load => Ok(Some((load, front))),
    }
}

/// The `data` objects of collection items that lack keys Brrrty can't
/// supply, registered so a read of one of those keys through the item (a
/// collection loop, a pagination alias) is caught as a read of the key
/// itself is: see [`traps::withhold`]. Unregistered when dropped.
#[derive(Default)]
struct ItemsWithheld {
    /// Held so no other object takes their address while registered.
    held: Vec<Arc<IndexMap<String, Value>>>,
    /// Why each key is withheld, from the first page that withholds it.
    reasons: BTreeMap<String, Withheld>,
}

impl ItemsWithheld {
    /// Register the items made for `pages`, one each, in order. A key a
    /// page computes after the collections is withheld until then.
    fn add(&mut self, items: &[Page], pages: &[Prepared]) {
        for (item, page) in items.iter().zip(pages) {
            self.add_page(&item.item, page);
        }
    }

    /// Register the item made for `page`.
    fn add_page(&mut self, item: &Value, page: &Prepared) {
        let mut withheld = page.withheld().into_owned();
        for d in &page.deferred {
            let root = d.root().to_string();
            if !withheld.iter().any(|(k, _)| *k == root) {
                withheld.push((root, Withheld::AfterCollections));
            }
        }
        // Left out of the item: see `Prepared::collection_page`.
        if page
            .places
            .as_ref()
            .is_some_and(any_order::pagination_varies)
        {
            withheld.push(("pagination".to_string(), Withheld::NameOrder));
        }
        // Those the page has no other reason to withhold.
        let empty: Arc<[String]> = page
            .deferred
            .iter()
            .filter(|d| d.is_empty_until_run())
            .map(|d| d.root().to_string())
            .filter(|k| !page.source.withheld.iter().any(|(w, _)| w == k))
            .collect();
        if let Some(data) = self.add_item(item, &withheld) {
            let empty = traps::EmptyKeys {
                keys: empty,
                at_start: page.deferred.iter().all(AfterCollections::is_set_empty),
            };
            traps::withhold_empty_until_run(data, empty);
        }
    }

    /// Register one item's `data` as lacking `withheld`, and give its id when it was.
    fn add_item(&mut self, item: &Value, withheld: &[(String, Withheld)]) -> Option<usize> {
        if withheld.is_empty() {
            return None;
        }
        let Value::Object(item) = item else {
            return None;
        };
        let Some(Value::Object(data)) = item.get("data") else {
            return None;
        };
        // One made again may lack more already.
        let before = traps::withheld_keys(data);
        let before = before.iter().flat_map(|keys| keys.iter());
        let more = before.filter(|k| !withheld.iter().any(|(w, _)| w == *k));
        let keys: Arc<[String]> = (withheld.iter().map(|(k, _)| k))
            .chain(more)
            .cloned()
            .collect();
        traps::withhold(traps::object_id(data), keys);
        self.held.push(data.clone());
        for (k, w) in withheld {
            self.reasons.entry(k.clone()).or_insert_with(|| w.clone());
        }
        Some(traps::object_id(data))
    }
}

impl Drop for ItemsWithheld {
    fn drop(&mut self) {
        for data in &self.held {
            traps::release(traps::object_id(data));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a data key has no value.
#[derive(Clone, PartialEq, Eq)]
enum Withheld {
    /// This JavaScript data file sets it.
    Js(PathBuf),
    /// This JavaScript data file ran, and a part of its value at `at` can't
    /// cross to Brrrty exactly (it is `what`).
    JsValue {
        file: PathBuf,
        at: Vec<brrrty_js::runtime::PathPart>,
        what: String,
    },
    /// A global data file under it failed to load, and was reported.
    Failed,
    /// A computed function that reads the collections sets it, once they
    /// are built.
    AfterCollections,
    /// It differs with the order of the names in `collections`, which 11ty
    /// doesn't keep from build to build.
    NameOrder,
    /// Computed functions of other pages add to it in the order of the pages, which 11ty doesn't
    /// keep from build to build.
    PageOrder,
    /// A collection callback wrote it and then failed, with why.
    Callback(String),
    /// A computed function wrote it, and that one or a later one was refused, with why.
    Computed(String),
    /// This tag of a page's Liquid counted in it (see [`Counted`]).
    Counter(&'static str),
}

/// What `increment` and `decrement` left in the data of pages in the collections: the keys, with
/// the tag, by the page's file and its number in a pagination. In 11ty a page's item has them from
/// its render on. Only the render tells them, and the items are made before it: where one may have
/// been read, the build is made again with those keys missing from the items.
type Counted = BTreeMap<(PathBuf, Option<usize>), BTreeMap<String, &'static str>>;

impl Withheld {
    /// Why a function from JavaScript data can't read `key`.
    fn trap_reason(&self, key: &str) -> String {
        match self {
            Withheld::Js(file) => format!(
                "reads `{key}` from {}, a JavaScript data file that didn't run",
                file.display()
            ),
            Withheld::JsValue { file, at, what } => format!(
                "reads `{key}` from {}, whose {} is {what}, which can't cross from JavaScript to Brrrty exactly",
                file.display(),
                brrrty_js::runtime::path_text(at)
            ),
            Withheld::Failed => format!("reads `{key}`, whose data file failed to load"),
            Withheld::Callback(why) if why.contains(SETS_PAGES) => {
                format!("reads `{key}`, which a collection callback wrote: {why}")
            }
            Withheld::Callback(why) => {
                format!("reads `{key}`, which a collection callback wrote before it failed: {why}")
            }
            Withheld::Computed(why) => {
                format!(
                    "reads `{key}`, which a computed function wrote before one was refused: {why}"
                )
            }
            Withheld::AfterCollections => format!(
                "reads `{key}` of another page's `data`, which a computed function sets after the collections are built, and 11ty runs those in no fixed order"
            ),
            Withheld::PageOrder => format!(
                "reads `{key}` of a page that other pages' computed functions add to, in an order 11ty changes from build to build"
            ),
            Withheld::NameOrder => format!(
                "reads `{key}` of a page made from the names in `collections`, whose order 11ty changes from build to build"
            ),
            Withheld::Counter(tag) => {
                let name = key.split('`').next().unwrap_or(key);
                format!(
                    "reads `{key}`, which `{{% {tag} {name} %}}` counts in there: 11ty has the count in that page's `data`, and Brrrty doesn't"
                )
            }
        }
    }
}

impl Shared<'_> {
    /// Refuse every page when a global key Brrrty can't supply changes how
    /// pages are built.
    fn check_withheld(&self) -> Result<(), Problem> {
        for (key, why) in &self.withheld {
            let clean = key.strip_prefix(OVERRIDE_PREFIX).unwrap_or(key);
            if !BUILD_KEYS.contains(&clean) {
                continue;
            }
            return Err(match why {
                Withheld::Js(file) => Problem::error(
                    codes::DATA_JS_UNSUPPORTED,
                    format!(
                        "this JavaScript data file sets `{key}`, which changes how every page is built"
                    ),
                )
                .with_path(file)
                .with_help(js_help(file)),
                Withheld::JsValue { file, at, what } => {
                    crate::data::value_problem(&format!("`{key}`"), file, at, what)
                        .with_path(file)
                }
                Withheld::Failed => Problem::error(
                    codes::DATA_UNSUPPORTED,
                    format!(
                        "global data key `{key}` comes from a data file that failed to load, which changes how every page is built"
                    ),
                )
                .with_path(&self.data_dir)
                .following("Fix the data file errors reported above."),
                // Only a page's own data, never a global key.
                Withheld::AfterCollections
                | Withheld::NameOrder
                | Withheld::PageOrder
                | Withheld::Callback(_)
                | Withheld::Computed(_)
                | Withheld::Counter(_) => {
                    continue;
                },
            });
        }
        Ok(())
    }
}

/// 11ty's spelling of a folder: `./src/`, `../x/`, or an absolute path, with
/// a trailing slash.
fn dot_dir(p: &Path) -> String {
    let joined = p
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if p.is_absolute() {
        let shown = p.display().to_string();
        return format!("{}/", shown.trim_end_matches('/'));
    }
    if joined.is_empty() {
        "./".to_string()
    } else if joined == ".." || joined.starts_with("../") {
        format!("{joined}/")
    } else {
        format!("./{joined}/")
    }
}

/// A folder as 11ty before 3.0.0-alpha.6 spells the output folder in an `outputPath`: as the
/// config or `--output` wrote it, through the `normalize-path` package, which only joins
/// repeated slashes and drops those at the end (`toPath` in 2.0.1 `src/TemplatePermalink.js`).
/// With a trailing slash; `None` for an empty path.
fn written_dir(p: &Path) -> Option<String> {
    let written = p.to_str().filter(|s| !s.is_empty())?;
    let mut shown = String::with_capacity(written.len() + 1);
    for c in written.chars().chain(['/']) {
        let c = if c == '\\' { '/' } else { c };
        if c != '/' || !shown.ends_with('/') {
            shown.push(c);
        }
    }
    Some(shown)
}

fn slash_path(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Where 11ty finds a page's date (`Template.getMappedDate`): the file's
/// times for `Last Modified`, `Created`, and a page with no truthy `date`
/// whose input path has no `YYYY-MM-DD` in it; `git` for the `git` forms. A
/// date in the data, or the first such date in the input path
/// (`./posts/2020-03-04-x.md`, `./2020-03-04/x.md`), needs no disk.
fn page_date(date: Option<&Value>, input_path: &str) -> DateSource {
    match date {
        Some(Value::String(s)) if !s.is_empty() => match s.to_lowercase().as_str() {
            "last modified" | "created" => DateSource::File,
            "git last modified" | "git created" => DateSource::Git,
            _ => DateSource::Known,
        },
        Some(v) if v.js_truthy() => DateSource::Known,
        _ if has_path_date(input_path) => DateSource::Known,
        _ => DateSource::File,
    }
}

/// `/(\d{4}-\d{2}-\d{2})/` matches somewhere in `path`.
fn has_path_date(path: &str) -> bool {
    let b = path.as_bytes();
    let shape = b"dddd-dd-dd";
    b.windows(shape.len()).any(|w| {
        w.iter().zip(shape).all(|(c, s)| match s {
            b'd' => c.is_ascii_digit(),
            _ => c == s,
        })
    })
}

/// `folder` under the input folder `input` (`./src/`), as 11ty writes its
/// `directories`: with `..` resolved and a trailing slash.
fn dir_under(input: &str, folder: &str) -> String {
    let joined = crate::options::normalize(&Path::new(input).join(folder));
    let shown = joined.to_string_lossy().replace('\\', "/");
    if input.starts_with("./") && !shown.starts_with("..") {
        format!("./{shown}/")
    } else {
        format!("{shown}/")
    }
}

/// The data 11ty gives every page: `eleventy`, then `pkg` (the project's
/// `package.json`, or `{}`).
fn globals(opts: &BuildOptions, root: &Path, input_rel: &Path) -> (Data, String) {
    let input = dot_dir(input_rel);
    let output = crate::options::normalize(&opts.output);
    let output_shown = dot_dir(&output);
    // 11ty's `directories`: `layouts` only when the config sets it.
    let mut directories = serde_json::Map::new();
    directories.insert("input".into(), input.clone().into());
    directories.insert(
        "data".into(),
        dir_under(&input, opts.config.data_dir()).into(),
    );
    directories.insert(
        "includes".into(),
        dir_under(&input, opts.config.includes_dir()).into(),
    );
    if let Some(layouts) = &opts.config.layouts {
        directories.insert("layouts".into(), dir_under(&input, layouts).into());
    }
    directories.insert("output".into(), output_shown.clone().into());
    let eleventy_version = brrrty_js::eleventy_version(root);
    let eleventy = serde_json::json!({
        "version": eleventy_version.coerced(),
        "generator": eleventy_version.generator(),
        "env": {
            "source": "cli",
            "runMode": opts.run_mode.as_str(),
            "root": root.display().to_string(),
        },
        "directories": directories,
    });
    let pkg = fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Json>(&t).ok())
        .filter(Json::is_object)
        .unwrap_or_else(|| Json::Object(Default::default()));
    let mut g = Data::new();
    g.insert("eleventy".to_string(), Value::from_json(&eleventy));
    g.insert("pkg".to_string(), Value::from_json(&pkg));
    // `directories` is 3.x's, and always has the `./`.
    let output_paths_under = if eleventy_version.output_paths_start_with_dot() {
        output_shown
    } else {
        written_dir(&opts.output).unwrap_or(output_shown)
    };
    (g, output_paths_under)
}

/// What 11ty hands an exported data function: the config's global data, then
/// `eleventy` laid out as 11ty lays it out (`env.config` when the project
/// has an 11ty config file; `directories` with every key 11ty lists, those
/// it doesn't set as `undefined`).
fn js_argument(initial: &Data, root: &Path) -> Value {
    let mut arg = initial.clone();
    if let Some(Value::Object(e)) = initial.get("eleventy") {
        let mut eleventy = Data::new();
        for (k, v) in e.iter() {
            let v = match (k.as_str(), v) {
                ("env", Value::Object(env)) => {
                    let mut out = Data::new();
                    for key in ["source", "runMode"] {
                        if let Some(v) = env.get(key) {
                            out.insert(key.into(), v.clone());
                        }
                    }
                    if let Some(config) = [
                        ".eleventy.js",
                        "eleventy.config.js",
                        "eleventy.config.mjs",
                        "eleventy.config.cjs",
                    ]
                    .iter()
                    .map(|f| root.join(f))
                    .find(|f| f.exists())
                    {
                        out.insert(
                            "config".into(),
                            Value::String(config.to_string_lossy().as_ref().into()),
                        );
                    }
                    for (key, v) in env.iter() {
                        if !out.contains_key(key) {
                            out.insert(key.clone(), v.clone());
                        }
                    }
                    Value::Object(Arc::new(out))
                }
                ("directories", Value::Object(dirs)) => {
                    let mut out = Data::new();
                    for key in [
                        "input",
                        "inputFile",
                        "inputGlob",
                        "data",
                        "includes",
                        "layouts",
                        "output",
                    ] {
                        out.insert(
                            key.into(),
                            dirs.get(key).cloned().unwrap_or(Value::Undefined),
                        );
                    }
                    Value::Object(Arc::new(out))
                }
                _ => v.clone(),
            };
            eleventy.insert(k.clone(), v);
        }
        arg.insert("eleventy".into(), Value::Object(Arc::new(eleventy)));
    }
    Value::Object(Arc::new(arg))
}

fn at(p: Problem, line: Option<usize>) -> Problem {
    match line {
        Some(l) => p.at(l, 1),
        None => p,
    }
}

/// Load one template: its front matter, layouts, data and output path.
/// Problems carry paths relative to the project root.
fn load(shared: &Shared<'_>, rel: &Path) -> Loaded {
    match load_page(shared, rel) {
        Ok(l) => l,
        Err(p) => Loaded::Failed(p),
    }
}

/// Whether the page at `rel` uses layouts at all: an extension with `useLayouts: false`
/// never looks one up. Every layout lookup goes through `layout_chain`, which takes this.
fn page_uses_layouts(shared: &Shared<'_>, rel: &Path) -> bool {
    custom_of(shared, rel).is_none_or(|c| c.use_layouts)
}

/// The layout chain `layout` names, for the page at `shown`; empty when the page
/// doesn't `uses_layouts` (see `page_uses_layouts`), whatever `layout` says.
fn layout_chain(
    shared: &Shared<'_>,
    uses_layouts: bool,
    layout: Option<&Value>,
    shown: &Path,
    text: &str,
) -> Result<Result<Vec<Arc<LayoutFile>>, Loaded>, Problem> {
    match layout {
        _ if !uses_layouts => Ok(Ok(Vec::new())),
        None => Ok(Ok(Vec::new())),
        Some(v) if !v.js_truthy() => Ok(Ok(Vec::new())),
        Some(Value::String(name)) => match shared.layouts.chain(name, shown, text) {
            Ok(chain) => Ok(Ok(chain)),
            Err(ChainError::Page(p)) => Err(p),
            Err(ChainError::Layout(p)) => Ok(Err(Loaded::LayoutFailed(p))),
        },
        Some(other) => Err(at(
            Problem::error(
                codes::LAYOUT_INVALID,
                format!(
                    "`layout` must be a layout name, found {}",
                    crate::data::json_text(other)
                ),
            )
            .with_path(shown)
            .with_help("write the layout's name, like `layout: base`"),
            key_line(text, "layout"),
        )),
    }
}

/// Every string in `value`, with its key path from `path`: the values 11ty renders as
/// templates under `permalink` and `eleventyComputed`.
fn template_strings(
    path: &str,
    value: &Value,
    line: Option<usize>,
    out: &mut Vec<(String, String, Option<usize>)>,
) {
    match value {
        Value::String(s) => out.push((path.to_string(), s.to_string(), line)),
        Value::Object(o) => {
            for (k, v) in o.iter() {
                template_strings(&format!("{path}.{k}"), v, line, out);
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                template_strings(&format!("{path}[{i}]"), v, line, out);
            }
        }
        _ => {}
    }
}

/// The problem for `tags` that are neither a string nor a list.
fn tags_problem(bad: &Value) -> Problem {
    Problem::error(
        codes::TAGS_INVALID,
        format!(
            "`tags` must be a string or a list, found {}",
            crate::data::json_text(bad)
        ),
    )
    .with_help("11ty stops the whole build here.")
}

/// Where a page's merged `key` comes from, for messages: `None` for front
/// matter, else the data file, layout or data folder.
fn source_of(
    key: &str,
    front: &Data,
    local: &Local,
    layouts: &[Arc<LayoutFile>],
    data_dir: &Path,
) -> Option<String> {
    if front.contains_key(key) {
        return None;
    }
    if let Some(file) = local.source.get(key) {
        return Some(file.display().to_string());
    }
    if let Some(l) = layouts.iter().find(|l| l.data.contains_key(key)) {
        return Some(format!("layout {}", l.shown.display()));
    }
    Some(data_dir.display().to_string())
}

/// Load one template. A page whose layout Brrrty can't render and that
/// fails for another reason too reports only the layout's problem, once for
/// all its pages, as it did before the layout became placeable.
fn load_page(shared: &Shared<'_>, rel: &Path) -> Result<Loaded, Problem> {
    let mut blocked = None;
    let loaded = load_page_inner(shared, rel, &mut blocked);
    if let Some(log) = shared.survey {
        let shown = shared.input_rel.join(rel);
        match (&loaded, &blocked) {
            (Err(p), _) | (Ok(Loaded::DataFailed(p)), _) | (Ok(Loaded::LayoutFailed(p)), None) => {
                log.stopped(&shown, p)
            }
            _ => {}
        }
    }
    match (loaded, blocked) {
        (Err(hidden), Some(layout)) => {
            // The layout is reported for the page; a survey keeps the page's own problem too.
            if let Some(log) = shared.survey {
                log.problem(&shared.input_rel.join(rel), &hidden);
            }
            Ok(Loaded::LayoutFailed(layout))
        }
        (other, _) => other,
    }
}

/// The custom extension that renders the Markdown or HTML page at `rel` first (see
/// [`pre_extension`]) and the page's file, where its permalink and computed strings are
/// rendered with that extension's `compile`.
fn pre_page_extension(shared: &Shared<'_>, rel: &Path) -> Option<(String, PathBuf)> {
    use crate::options::FormatEngine::Custom;
    let ext = rel.extension()?.to_str()?.to_ascii_lowercase();
    let Custom(i) = (match ext.as_str() {
        "md" => shared.template_engines.markdown,
        "html" => shared.template_engines.html,
        _ => return None,
    }) else {
        return None;
    };
    let full = shared.input.join(rel);
    Some((
        shared.custom_extensions[i].name.clone(),
        full.canonicalize().unwrap_or(full),
    ))
}

/// The custom extension and file of the page at `rel` when 11ty renders its permalink strings
/// through that extension's own `compile`.
fn compiled_permalink_extension(shared: &Shared<'_>, rel: &Path) -> Option<PermalinkCompiler> {
    let c = custom_of(shared, rel).filter(|c| c.permalink == CustomPermalink::Compile)?;
    let full = shared.input.join(rel);
    Some(PermalinkCompiler::Own {
        ext: c.name.clone(),
        file: full.canonicalize().unwrap_or(full),
    })
}

/// The `page.outputFileExtension` of the template at `rel`: its custom extension's
/// `outputFileExtension`, else `html`. The permalink's `output_ext` is the same value.
fn page_output_ext<'a>(shared: &'a Shared<'_>, rel: &Path) -> &'a str {
    custom_of(shared, rel).map_or("html", |c| c.output.as_str())
}

/// The file of the template at `rel` when its custom extension's `compileOptions.permalink` is a
/// function: its permalinks render in Node.
fn permalink_hook(shared: &Shared<'_>, rel: &Path) -> Option<PathBuf> {
    custom_of(shared, rel).filter(|c| c.permalink == CustomPermalink::Function)?;
    let full = shared.input.join(rel);
    Some(full.canonicalize().unwrap_or(full))
}

/// The custom extension (`addExtension`) of the template or layout at `rel`, if it has one
/// ([`custom_entry`]).
fn custom_of<'a>(shared: &'a Shared<'_>, rel: &Path) -> Option<&'a CustomExtension> {
    let name = rel.file_name()?.to_string_lossy();
    custom_entry(&name, shared.custom_extensions)
}

/// A page's date: a moment, or the Invalid Date an `addDateParsing` callback (or the page's data)
/// gave it, which 11ty accepts as it is.
#[derive(Clone, Copy)]
enum PageDate {
    At(chrono::DateTime<chrono::Utc>),
    Invalid,
}

impl PageDate {
    fn value(self) -> Value {
        match self {
            PageDate::At(d) => Value::Date(d.fixed_offset().into()),
            PageDate::Invalid => Value::Date(brrrty_js::JsDate::INVALID),
        }
    }

    /// The same moment at whole milliseconds, as JavaScript holds it.
    fn whole_ms(self) -> PageDate {
        match self {
            PageDate::At(d) => PageDate::At(
                chrono::DateTime::from_timestamp_millis(d.timestamp_millis()).unwrap_or(d),
            ),
            PageDate::Invalid => PageDate::Invalid,
        }
    }
}

/// The `page` keys 11ty's `Template.addPage` fills in (3.1.8 `src/Template.js:443-450`), after any
/// `page` keys of the page's own. `date` is set only once the page has one: the `addDateParsing`
/// callbacks see `page` without it. Before 3.0.0-alpha.15 `date` comes first (`addPageDate`,
/// 2.0.1 `src/Template.js:413`). The one place these keys are built, so no caller drops one.
fn add_page_keys(
    shared: &Shared<'_>,
    data: &Data,
    input_name: &str,
    rel: &Path,
    syntax: &str,
    date: Option<PageDate>,
) -> IndexMap<String, Value> {
    let mut page = match data.get("page") {
        Some(Value::Object(own)) => js_object(own),
        _ => IndexMap::new(),
    };
    let string = |s: String| Value::String(s.into());
    let date_first = shared.sets_page_date_first;
    if let Some(date) = date.filter(|_| date_first) {
        page.insert("date".into(), date.value());
    }
    page.insert("inputPath".into(), string(input_name.to_string()));
    let custom = shared.custom_extensions;
    let slug = file_slug_of(rel, custom, shared.strips_folder_date_from_slug);
    page.insert("fileSlug".into(), string(slug));
    page.insert(
        "filePathStem".into(),
        string(file_path_stem_of(rel, custom)),
    );
    let output_ext = page_output_ext(shared, rel);
    page.insert("outputFileExtension".into(), string(output_ext.into()));
    if shared.page_has_template_syntax {
        page.insert("templateSyntax".into(), string(syntax.to_string()));
    }
    if let Some(date) = date.filter(|_| !date_first) {
        page.insert("date".into(), date.value());
    }
    page
}

fn load_page_inner(
    shared: &Shared<'_>,
    rel: &Path,
    blocked: &mut Option<Problem>,
) -> Result<Loaded, Problem> {
    let shown = shared.input_rel.join(rel);
    let full = shared.input.join(rel);
    let virt = shared.virtuals.get(rel);
    // A JavaScript template has no text: its data is its front matter.
    let mut pre = None;
    let js = match shared.js_templates.get(rel) {
        Some(Ok(t)) if t.pre.is_some() => {
            pre = t.pre.map(|k| (t.id, k));
            None
        }
        Some(Ok(t)) => Some(t),
        Some(Err(p)) => return Err(p.clone()),
        None if is_js_template(rel) => return Err(unsupported_template(&shown)),
        None => None,
    };
    let text = match virt {
        _ if js.is_some() => String::new(),
        // A virtual template's text and data come from the config.
        Some(f) => f.content.clone(),
        None => {
            let bytes = fs::read(&full).map_err(|e| {
                Problem::error(codes::TEMPLATE_UNREADABLE, format!("cannot read file: {e}"))
                    .with_path(&shown)
            })?;
            String::from_utf8(bytes).map_err(|_| {
                Problem::error(codes::TEMPLATE_NOT_UTF8, "file is not valid UTF-8")
                    .with_path(&shown)
                    .with_help("save the file as UTF-8")
            })?
        }
    };
    // A virtual template 11ty writes as it is has no front matter to split off.
    let as_written = virt.is_some_and(|f| f.feed.is_none())
        && js.is_none()
        && custom_of(shared, rel).is_some_and(|c| c.writes_virtual);
    let (mut front, body) = match js {
        Some(t) => (t.data.clone(), ""),
        None if as_written => (Data::new(), text.as_str()),
        None => {
            split_front_matter_js(&text, shared.front_js, &full).map_err(|p| p.with_path(&shown))?
        }
    };
    // The line the body starts on is the source's, before an excerpt separator leaves it.
    let source_body_line = body_line(&text, body);
    let excerpted = match (shared.excerpt, js) {
        (Some(opts), None) if !as_written => {
            crate::frontmatter::apply_excerpt(&mut front, &text, body, opts)
                .map_err(|p| p.with_path(&shown))?
        }
        _ => None,
    };
    let body = excerpted.as_deref().unwrap_or(body);
    if let Some(f) = virt {
        // `Object.assign(frontMatterData, virtualTemplateData)`.
        for (k, v) in &f.data {
            front.insert(k.clone(), v.clone());
        }
    }
    // What 11ty's `template.frontMatter.data` gives: the front matter alone, before the cascade,
    // `tags` cleaning or computed data.
    let raw_front = Arc::new(front.clone());

    // 11ty refuses reserved names and bad `tags` anywhere in the data, and
    // additions to its frozen `eleventy` and `pkg`.
    let reserved = reserved_keys(&front);
    if !reserved.is_empty() {
        let key = reserved[0].split('.').next().unwrap_or("");
        return Err(at(
            reserved_problem(&reserved).with_path(&shown),
            key_line(&text, key),
        ));
    }
    if let Err(bad) = clean_tags(&mut front) {
        return Err(at(
            tags_problem(&bad).with_path(&shown),
            key_line(&text, "tags"),
        ));
    }
    let frozen = frozen_keys(&front);
    if let Some(key) = frozen.first() {
        return Err(at(
            frozen_problem(&frozen).with_path(&shown),
            key_line(&text, key),
        ));
    }
    if let Err(p) = shared.check_withheld() {
        return Ok(Loaded::DataFailed(p));
    }
    let local = match shared.dir_data.local(rel) {
        Ok(l) => l,
        Err(p) => return Ok(Loaded::DataFailed(p.clone())),
    };

    // The layout whose front matter joins the data is the first truthy
    // `layout` of front matter, data files and global data; the one that
    // wraps the page is the merged `layout` (probed).
    // An extension with `useLayouts: false` never looks a layout up: neither chain is
    // resolved, so no layout front matter joins the data and a missing layout is fine.
    let uses_layouts = page_uses_layouts(shared, rel);
    let data_layout = [
        front.get("layout"),
        local.data.get("layout"),
        shared.global.get("layout"),
    ]
    .into_iter()
    .flatten()
    .find(|v| v.js_truthy());
    let data_layouts = match layout_chain(shared, uses_layouts, data_layout, &shown, &text)? {
        Ok(chain) => chain,
        Err(loaded) => return Ok(loaded),
    };
    let mut layout_data = Data::new();
    for layout in data_layouts.iter().rev() {
        let mut d = layout.data.clone();
        let reserved = reserved_keys(&d);
        if !reserved.is_empty() {
            return Ok(Loaded::LayoutFailed(
                reserved_problem(&reserved).with_path(&layout.shown),
            ));
        }
        if let Err(bad) = clean_tags(&mut d) {
            return Ok(Loaded::LayoutFailed(
                tags_problem(&bad).with_path(&layout.shown),
            ));
        }
        let frozen = frozen_keys(&d);
        if !frozen.is_empty() {
            return Ok(Loaded::LayoutFailed(
                frozen_problem(&frozen).with_path(&layout.shown),
            ));
        }
        merge(&mut layout_data, &d);
    }
    layout_data.shift_remove("layout");

    // What the site's code gave it may keep and give again.
    let own_front = virt.is_none() && js.is_none() && !shared.front_js.gave(&full);
    let elsewhere = |k: &str| {
        let sources = [&shared.global, &layout_data, &local.data];
        sources.iter().any(|d| {
            d.contains_key(k)
                || (d.keys()).any(|o| o.strip_prefix(crate::data::OVERRIDE_PREFIX) == Some(k))
        }) || shared.withheld.iter().any(|(w, _)| w == k)
            || local.js.iter().any(|(w, _)| w == k)
            || local.js_values.iter().any(|j| j.key == k)
    };
    let front_alone: Vec<String> = front
        .keys()
        .filter(|k| own_front && !elsewhere(k))
        .cloned()
        .collect();
    let own_keys = match shared.langs.js_liquid {
        Some(_) => front_alone.clone(),
        None => Vec::new(),
    };
    let mut data = page_data(&shared.global, &layout_data, &local.data, &front);
    traps::note_own(&data);
    if let Some(log) = shared.survey
        && data.contains_key("pagination")
    {
        log.paginates(&shown);
    }

    let layouts = match data.get("layout") {
        v if v == data_layout => data_layouts.clone(),
        v => match layout_chain(shared, uses_layouts, v, &shown, &text)? {
            Ok(chain) => chain,
            Err(loaded) => return Ok(loaded),
        },
    };
    *blocked = layouts.iter().find_map(|l| l.unrenderable()).cloned();
    if let Some(log) = shared.survey {
        log.layouts(&shown, layouts.iter().map(|l| l.shown.clone()).collect());
    }

    // Keys whose value Brrrty can't know are left out, so a page that reads
    // one is caught when it renders.
    let mut withheld: Vec<(String, Withheld)> = shared
        .withheld
        .iter()
        .map(|(k, w)| (k.clone(), w.clone()))
        .collect();
    for (key, file) in &local.js {
        withheld.retain(|(k, _)| k != key);
        withheld.push((key.clone(), Withheld::Js(file.clone())));
    }
    for j in &local.js_values {
        withheld.retain(|(k, _)| k != &j.key);
        withheld.push((
            j.key.clone(),
            Withheld::JsValue {
                file: j.file.clone(),
                at: j.at.clone(),
                what: j.what.clone(),
            },
        ));
    }
    for (key, _) in &withheld {
        data.shift_remove(key);
    }

    let source = |key: &str| source_of(key, &front, &local, &data_layouts, &shared.data_dir);
    let meta = fs::metadata(&full).ok().filter(|_| virt.is_none());
    // A virtual template has no file: 11ty dates it `new Date()`.
    let (created, changed) = match &meta {
        // With no creation time (Node's birthtimeMs 0), 11ty dates the page
        // by the build time, for `Last Modified` too.
        Some(m) => match crate::birth::created(&full, m) {
            Some(c) => (c, crate::birth::changed(m)),
            None => (shared.now, shared.now),
        },
        None if virt.is_some() => (shared.now, shared.now),
        None => (SystemTime::UNIX_EPOCH, SystemTime::UNIX_EPOCH),
    };
    let ext = rel
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut over = data.get("templateEngineOverride");
    // An override that names an `addExtension` format: its engines, unless it names the
    // page's own, which changes nothing.
    let mut by_extension = None;
    let mut override_permalink = None;
    if let Some(o) = over
        && let Some((i, markdown)) = override_extension(o, shared.custom_extensions)
    {
        by_extension = extension_override(
            shared,
            &shared.custom_extensions[i],
            markdown,
            &data,
            rel,
            js.map(|t| t.id),
            pre,
            virt.is_some(),
        )
        .map_err(|p| {
            at(
                p.with_path(&shown),
                key_line(&text, "templateEngineOverride"),
            )
        })?;
        if by_extension.is_none() {
            over = None;
        }
        // With `md` too, and on the other formats, 11ty uses a computed permalink as written.
        if matches!(by_extension, Some((Engines::HtmlJs(_), _)))
            && custom_of(shared, rel).is_none()
            && matches!(ext.as_str(), "md" | "html")
        {
            override_permalink = Some(PermalinkCompiler::Override {
                ext: shared.custom_extensions[i].name.clone(),
            });
        }
    }
    let js_import = over.is_some_and(names_js);
    let loaded_in_node = js.is_some();
    // With an override 11ty renders a custom extension's file as the text it is, with the
    // override's engine: the extension's `compile` never runs.
    let custom = js.and_then(|_| custom_of(shared, rel));
    let custom_text = match (custom, over.filter(|_| by_extension.is_none())) {
        (Some(c), Some(over)) => {
            check_custom_override(c, over, &data, shared).map_err(|p| p.with_path(&shown))?;
            Some(
                read_custom_text(shared.front_js, &full, &shown, shared.excerpt, virt)
                    .map(|(text, _, body)| (text, body))?,
            )
        }
        _ => None,
    };
    let js = js.filter(|_| custom_text.is_none());
    let (text, body, source_body_line) = match &custom_text {
        Some((text, body)) => (
            text.as_str(),
            body.as_str(),
            split_front_matter_js(text, shared.front_js, &full)
                .map_or(source_body_line, |(_, b)| body_line(text, b)),
        ),
        None => (text.as_str(), body, source_body_line),
    };
    let pre_ext = pre_page_extension(shared, rel).filter(|_| js.is_none() && over.is_none());
    // With an override, its engine renders the permalink, not the extension's `compile`.
    let compiled_permalink = compiled_permalink_extension(shared, rel).filter(|_| over.is_none());
    let over_problem = |p: Problem| {
        at(
            p.with_path(&shown),
            key_line(text, "templateEngineOverride"),
        )
    };
    // What 11ty's `getKey` gives for the file, without an override: an extension's own name.
    let custom_syntax = || custom.map(|c| c.name.clone());
    let own_name = || custom_of(shared, rel).map_or_else(String::new, |c| c.name.clone());
    let mut js_text = None;
    let (mut engines, syntax, js_data_engine) = if let Some((engines, syntax)) = by_extension {
        (engines, syntax, Some(DataEngine::raw()))
    } else {
        match (js, over) {
            (Some(t), Some(over)) => {
                let o = js_override(t.id, t.own_text, over, shared.template_engines)
                    .map_err(over_problem)?;
                js_text = o.text;
                (o.engines, o.syntax, Some(o.data_engine))
            }
            (Some(t), None) => (
                Engines::Js(t.id),
                custom_syntax().unwrap_or_else(|| "11ty.js".to_string()),
                Some(DataEngine::raw()),
            ),
            // `templateEngineOverride` picks 11ty's own engines, not the custom one.
            (None, over) => match (pre, over) {
                (Some((id, Pre::Markdown)), None) => {
                    (Engines::MarkdownJs(id), "md".to_string(), None)
                }
                (Some((id, Pre::Html)), None) => (Engines::HtmlJs(id), "html".to_string(), None),
                (_, None) if as_written => (Engines::Raw, own_name(), Some(DataEngine::raw())),
                // An override renders the whole text. Computed strings come first, so which
                // engine they get depends on what 11ty rendered before them.
                (_, Some(over)) if as_written => {
                    let mut computed = Vec::new();
                    if let Some(v) = data.get("eleventyComputed") {
                        template_strings("eleventyComputed", v, None, &mut computed);
                    }
                    if let Some((key, _, _)) = computed.first() {
                        return Err(Problem::error(
                        codes::TEMPLATE_ENGINE_UNSUPPORTED,
                        format!("`templateEngineOverride` on a virtual template of an `11ty.js` alias with a computed string (`{key}`), which Brrrty doesn't follow yet"),
                    )
                    .with_path(&shown)
                    .with_help("Remove `templateEngineOverride` from this template's data."));
                    }
                    let (engines, syntax) = override_engines(over).map_err(over_problem)?;
                    let data_engine = DataEngine::js_overridden(over, shared.template_engines)
                        .map_err(over_problem)?;
                    (engines, syntax.unwrap_or_else(own_name), Some(data_engine))
                }
                (_, Some(over)) if custom.is_some() => {
                    let (engines, syntax) = override_engines(over).map_err(over_problem)?;
                    let syntax = syntax.or_else(custom_syntax).unwrap_or_default();
                    // 11ty uses the page's permalink as the extension says, or as written.
                    (engines, syntax, Some(DataEngine::raw()))
                }
                _ => {
                    let (engines, syntax) =
                        engines_for(&ext, over, shared.template_engines).map_err(over_problem)?;
                    (engines, syntax, None)
                }
            },
        }
    };
    // A page Brrrty can't date is refused on its own: it keeps its place in
    // the order, and only the collections it is in are refused.
    // 11ty's `addDateParsing` callbacks see the date first (`this.page` is what the page has by now),
    // and what they return is the date value it reads.
    let mut dated = std::borrow::Cow::Borrowed(&data);
    if let Some(parsing) = shared.date_parsing {
        let input_name = format!("{}{}", dot_dir(shared.input_rel), slash_path(rel));
        let page = Value::Object(Arc::new(add_page_keys(
            shared,
            &data,
            &input_name,
            rel,
            &syntax,
            None,
        )));
        let given = data.get("date");
        match (parsing.run)(&input_name, given, &page) {
            Ok(Some(value)) => {
                dated.to_mut().insert("date".into(), value);
            }
            Ok(None) => {}
            Err(why) => {
                return Err(Problem::error(
                    codes::JS_DATA_FUNCTION,
                    why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                        .unwrap_or(&why)
                        .to_string(),
                )
                .with_path(&shown));
            }
        }
    }
    let resolved = if matches!(dated.get("date"), Some(Value::Date(d)) if d.time().is_none()) {
        // 11ty keeps an Invalid Date as the page's date.
        Ok(None)
    } else {
        resolve_date(
            &dated,
            &shown,
            created,
            changed,
            shared.date_time_zone,
            &|w| crate::page::git_date(&full, w),
        )
        .map(Some)
    };
    let (date, date_problem) = match resolved {
        Ok(d) => (d.map_or(PageDate::Invalid, PageDate::At), None),
        Err(p) => {
            let p = p.with_path(&shown);
            let p = if front.get("date").is_some_and(Value::js_truthy) {
                at(p, key_line(text, "date"))
            } else if let Some(from) = data
                .get("date")
                .filter(|v| v.js_truthy())
                .and_then(|_| source("date"))
            {
                Problem {
                    message: format!("{} (`date` from {from})", p.message),
                    ..p
                }
            } else {
                p
            };
            (
                PageDate::At(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH),
                Some(p),
            )
        }
    };
    if let Some(log) = shared.survey {
        log.lang(
            &shown,
            match engines {
                Engines::Raw
                | Engines::Js(_)
                | Engines::MarkdownJs(_)
                | Engines::HtmlJs(_)
                | Engines::JsMarkdown(_) => None,
                Engines::Template(l) => Some(l),
                Engines::Markdown { pre } => pre,
            },
        );
    }
    let data_engine = match js_data_engine {
        Some(e) => e,
        None => DataEngine::new(&ext, over, shared.template_engines).map_err(over_problem)?,
    };
    if let Some(log) = shared.survey {
        let mut strings = Vec::new();
        for key in ["permalink", "eleventyComputed"] {
            if let Some(v) = data.get(key) {
                let line = if front.contains_key(key) {
                    key_line(text, key)
                } else {
                    None
                };
                template_strings(key, v, line, &mut strings);
            }
        }
        log.data_strings(&shown, data_engine.lang, strings);
    }

    // 11ty's `Template.runPreprocessors`, on the merged data and the text after the front
    // matter: they may skip the page, replace its text, or change its data.
    let input_name = format!("{}{}", dot_dir(shared.input_rel), slash_path(rel));
    let mut skipped = false;
    let mut preprocessed = None;
    let mut js_replaced = false;
    if let Some(pre) = shared.preprocessors {
        let picked: Vec<usize> = pre
            .entries
            .iter()
            .enumerate()
            .filter(|(_, (_, exts))| exts.iter().any(|e| e == "*" || input_name.ends_with(e)))
            .map(|(i, _)| i)
            .collect();
        if !picked.is_empty() {
            let names = picked
                .iter()
                .map(|i| format!("`{}`", pre.entries[*i].0))
                .collect::<Vec<_>>()
                .join(", ");
            let refuse =
                |why: String| Problem::error(codes::JS_DATA_FUNCTION, why).with_path(&shown);
            if let Some((key, w)) = withheld.first() {
                return Err(refuse(format!(
                    "the preprocessor {names} reads this page's data, which lacks `{key}`: it {}",
                    w.trap_reason(key)
                )));
            }
            // 11ty's `addPage` has filled in these `page` keys by now (not `url` or
            // `outputPath`), so the preprocessors read them.
            let own_page = data.get("page").cloned();
            // JavaScript dates hold whole milliseconds, so the comparison below sees no change.
            let date_ms = date.whole_ms();
            let given_page = add_page_keys(shared, &data, &input_name, rel, &syntax, Some(date_ms));
            let given_page = Value::Object(Arc::new(given_page));
            let mut given = data.clone();
            given.insert("page".into(), given_page.clone());
            let out =
                (pre.run)(&input_name, &given, body, js.map(|t| t.id), &picked).map_err(|why| {
                    refuse(
                        why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                            .unwrap_or(&why)
                            .to_string(),
                    )
                })?;
            skipped = out.skipped;
            // A skipped page is dropped, so what else changed doesn't matter.
            let mut after = out.data;
            if !skipped {
                let changed = after
                    .iter()
                    .filter(|(k, v)| *k != "page" && data.get(*k) != Some(*v));
                if let Some((at, what)) = crate::data::shaping_withheld(changed) {
                    return Err(refuse(format!(
                        "the preprocessor {names} sets {} to {what}, which can't cross from JavaScript to Brrrty exactly",
                        brrrty_js::runtime::path_text(&at)
                    )));
                }
                // The layout and engine are chosen before the preprocessors run here.
                for key in ["layout", "templateEngineOverride"] {
                    if after.get(key) != data.get(key) {
                        return Err(refuse(format!(
                            "the preprocessor {names} changed `{key}`, which Brrrty doesn't follow yet"
                        )));
                    }
                }
                if after.get("page") != Some(&given_page) {
                    return Err(refuse(format!(
                        "the preprocessor {names} changed `page`, which Brrrty doesn't follow yet"
                    )));
                }
            }
            // `page` is filled in again below, after the page's own keys.
            after.shift_remove("page");
            if let Some(own) = own_page {
                after.insert("page".into(), own);
            }
            data = after;
            // A JavaScript template's content is its instance: a string the preprocessors
            // return becomes its whole output, as 11ty's `JavaScript.compile` renders it.
            match out.js_content {
                crate::options::JsContent::Same => {
                    preprocessed = js.is_none().then_some(out.content)
                }
                crate::options::JsContent::Text(_) if js_text.is_some() => {
                    return Err(refuse(format!(
                        "the preprocessor {names} replaced the content of this JavaScript template, whose `templateEngineOverride` runs Liquid on it, which Brrrty doesn't model yet"
                    )));
                }
                crate::options::JsContent::Text(text) => {
                    engines = match engines {
                        Engines::JsMarkdown(_) => Engines::Markdown { pre: None },
                        _ => Engines::Raw,
                    };
                    js_replaced = true;
                    preprocessed = Some(text);
                }
                crate::options::JsContent::Other(what) => {
                    return Err(refuse(format!(
                        "the preprocessor {names} replaced this JavaScript template's content with {what}, which Brrrty doesn't model yet"
                    )));
                }
            }
        }
    }
    let unpreprocessed = preprocessed.is_some().then_some(body);
    let body = preprocessed.as_deref().unwrap_or(body);
    if js.is_none() && virt.is_none() && body.is_empty() && js_import {
        return Err(empty_js_text("this page has no text").with_path(&shown));
    }

    // `page`, in the order 11ty fills it in, after any `page` keys of the
    // page's own.
    let mut page = add_page_keys(shared, &data, &input_name, rel, &syntax, Some(date));
    // A JavaScript template's `rawInput` is 11ty's instance object: a
    // marker, which traps a read.
    if shared.page_has_raw_input {
        page.insert(
            "rawInput".into(),
            match js {
                Some(_) if !js_replaced => Value::Undefined,
                _ => Value::String(body.into()),
            },
        );
    }
    // 11ty renders a computed string with the page's own engine: the extension's `compile`.
    let extension = js
        .is_some()
        .then(|| custom_of(shared, rel))
        .flatten()
        .map(|c| {
            let full = shared.input.join(rel);
            (c.name.clone(), full.canonicalize().unwrap_or(full))
        });
    // A page under a custom `markdownTemplateEngine` or `htmlTemplateEngine` renders its
    // permalink and computed strings through that engine's `compile` the same way.
    let extension = extension.or_else(|| pre_ext.clone());
    let plan = if renders_render_data(&shared.global, data.contains_key("pagination"))
        && data.contains_key("renderData")
    {
        computed_plan(
            &with_render_data(&data),
            &shown,
            text,
            data_engine,
            shared.langs.nunjucks,
            extension,
            shared.computed_arrays_in_place,
        )?
    } else {
        computed_plan(
            &data,
            &shown,
            text,
            data_engine,
            shared.langs.nunjucks,
            extension,
            shared.computed_arrays_in_place,
        )?
    };
    let mut values = js_object(&data);
    values.insert("page".into(), Value::Object(Arc::new(page)));
    // 11ty puts `collections` here, after the page's own data and before
    // computed values. It is filled in once every page is placed; until then
    // reading it counts as undefined.
    values.insert("collections".into(), Value::Undefined);
    let membership = Membership::of(&values, shared.excludes);

    // The permalink renders with the page's data, before `page.url` and
    // `page.outputPath` exist. With computed data, 11ty runs it as the
    // entries that set them, in their place in the order.
    let from = |key: &str| {
        if data.contains_key(key) && !front.contains_key(key) {
            source(key)
        } else {
            None
        }
    };
    let traps: Vec<(String, String)> = withheld
        .iter()
        .map(|(k, w)| (k.clone(), w.trap_reason(k)))
        .collect();
    let locator = Locator {
        langs: shared.langs,
        data_engine,
        computed: plan.is_some(),
        rel,
        shown: &shown,
        output_shown: &shared.output_shown,
        url_transforms: shared.url_transforms,
        from: from("permalink"),
        line: front
            .contains_key("permalink")
            .then(|| key_line(text, "permalink"))
            .flatten(),
        subdir: None,
        traps: &traps,
        collections: None,
        output_ext: Some(page_output_ext(shared, rel)).filter(|o| *o != "html"),
        custom: custom_of(shared, rel).map(|c| c.name.as_str()),
        added: shared.custom_extensions,
        hook: permalink_hook(shared, rel),
        compiler: pre_ext
            .clone()
            .map(|(ext, file)| PermalinkCompiler::First { ext, file })
            .or(compiled_permalink)
            .or(override_permalink),
        extensions: shared.extensions,
        late: shared.late_extensions.as_ref(),
    };
    let source = Arc::new(Source {
        excludes: shared.excludes,
        input_path: rel.to_path_buf(),
        shown: shown.clone(),
        real: virt.is_none().then(|| full.clone()),
        body: js_text.unwrap_or(body).to_string(),
        read_source: unpreprocessed
            // With no `rawInput` to read it from (before 11ty 3.0.0-alpha.5), the item's
            // `template.read()` takes the body from here.
            .or_else(|| (!shared.page_has_raw_input && js.is_none()).then_some(body))
            .map(str::to_string),
        raw_front,
        own_keys,
        front_alone,
        body_line: source_body_line,
        engines,
        layouts,
        uses_layouts,
        withheld,
        traps: traps.clone(),
        feed: virt.and_then(|f| f.feed.clone()),
    });
    let values_paginated = values.contains_key("pagination");
    // Computed `tags` decide membership per page; Brrrty can't follow them
    // into the collection graph yet (`eleventyExcludeFromCollections` it can).
    let computed_tags = plan.as_ref().is_some_and(|p| p.sets_root("tags"));
    let spec = Spec::new(&values, shared.before_gets_functions).map_err(|p| {
        pagination_problem(p, from("pagination"), key_line(text, "pagination"), &shown)
    })?;
    let order_files = shared.dir_data.files(rel);
    let js_files = || order_files.iter().filter(|f| is_js(&f.to_string_lossy()));
    let order_data: Vec<PathBuf> = order_files
        .iter()
        .filter(|f| is_js(&f.to_string_lossy()) || shared.dir_data.waits(f) != DataWait::None)
        .cloned()
        .collect();
    // One that didn't run may set `tags` or `date`: the collections can't
    // be known at all.
    let js_data_unrun = js_files().any(|f| !shared.dir_data.ran(f));
    let includes = shared.layouts.dir_shown();
    let mut order_layouts: Vec<(String, OrderLayout)> = Vec::new();
    let mut name = match data_layout {
        Some(Value::String(s)) => Some(s.to_string()),
        _ => None,
    };
    for layout in &data_layouts {
        let Some(spelled) = name.take() else { break };
        let parent = match layout.data.get("layout") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        };
        order_layouts.push((
            spelled,
            OrderLayout {
                normalized: slash_path(
                    layout
                        .shown
                        .strip_prefix(&includes)
                        .unwrap_or(&layout.shown),
                ),
                engine: engine_of(shared, &layout.shown),
                parent: parent.clone(),
                load: layout.load,
            },
        ));
        name = parent;
    }
    // A page a plain config extension compiles is read like any other file, so
    // 11ty adds it at a known step. A `.11ty.js` template waits on `import()`,
    // and other extensions' data reads weren't measured, for the page or for a
    // layout in its chain: their place is unknown.
    let engine = engine_of(shared, rel);
    let unplaced = match &engine {
        OrderEngine::Extension(_) if virt.is_none() => None,
        OrderEngine::Extension(name) | OrderEngine::Unmeasured(name) if loaded_in_node => {
            Some(format!("a page a config extension compiles (`.{name}`)"))
        }
        _ if loaded_in_node => Some(JS_TEMPLATE.to_string()),
        _ => None,
    }
    .or_else(|| {
        order_layouts.iter().find_map(|(_, l)| match &l.engine {
            OrderEngine::Unmeasured(name) => Some(format!(
                "a page whose layout a config extension compiles (`.{name}`)"
            )),
            _ => None,
        })
    });
    let order_template = OrderTemplate {
        rel: rel.to_path_buf(),
        data_files: order_files.len(),
        layout: order_layouts.first().map(|(n, _)| n.clone()),
        no_layouts: matches!(&engine, OrderEngine::Extension(name)
            if shared.custom_extensions.iter().any(|c| c.name == *name && !c.use_layouts)),
        // A virtual template never reads the disk for its date; a
        // JavaScript template waits on `import()` whatever its date.
        date: if virt.is_some() {
            DateSource::Known
        } else if unplaced.is_some() {
            // Goes with the pages that wait.
            DateSource::Git
        } else {
            page_date(
                data.get("date"),
                &format!("{}{}", dot_dir(shared.input_rel), slash_path(rel)),
            )
        },
        added_last: virt.map(|v| v.added),
        unplaced,
        engine,
    };
    let templ = |pages: Pages| {
        let raw = membership.left_out();
        let all_excluded = match &pages {
            Pages::Ready(p) if !values_paginated => p
                .first()
                .map_or(raw, |first| shared.excludes.leaves_out(&first.data)),
            _ => raw,
        };
        Ok(Loaded::Template(Box::new(Templ {
            rel: rel.to_path_buf(),
            membership: membership.clone(),
            all_excluded,
            computed_tags,
            order: order_template.clone(),
            order_layouts: order_layouts.clone(),
            order_data,
            js_data_unrun,
            pages,
            date_problem: date_problem.clone(),
        })))
    };
    if date_problem.is_some() || skipped {
        return templ(Pages::Ready(Vec::new()));
    }
    let Some(spec) = spec else {
        let place = Place {
            shared,
            plan: plan.as_ref(),
            locator: &locator,
            source: &source,
        };
        let mut undefined = BTreeSet::new();
        let unit = UnitGuard::enter(format!("1 load {}", shown.display()));
        let draws = PageGuard::enter(&shown, format!("place {}", shown.display()));
        let mine = traps::swap_own_keys(own_of_page(&source));
        let located = place.locate(values, &locator, &mut undefined, None);
        traps::swap_own_keys(mine);
        let drawn = draws.finish();
        drop(unit);
        let Applied {
            data,
            permalink,
            deferred,
            hidden,
            front,
        } = located?;
        let source = if front.is_empty() {
            source.clone()
        } else {
            let mut written = Source::clone(&source);
            let raw = Arc::make_mut(&mut written.raw_front);
            raw.extend(front);
            Arc::new(written)
        };
        place.check_undefined(&undefined)?;
        let layouts = place.computed_layouts(&data)?;
        let output_rel = match permalink {
            Permalink::Write { output_rel, .. } => Some(output_rel),
            Permalink::Skip => None,
        };
        return templ(Pages::Ready(vec![Prepared {
            source,
            output_rel,
            moved: None,
            data,
            page_number: None,
            lost: Vec::new(),
            unknown: None,
            drawn,
            layouts,
            deferred,
            hidden,
            places: None,
        }]));
    };
    let pagination_line = key_line(text, "pagination");
    if membership.pagination.is_some()
        || spec.path.first().map(String::as_str) == Some("collections")
    {
        // Needs the collections: expanded once they are built.
        check_collection_target(
            &spec,
            &membership,
            from("pagination"),
            pagination_line,
            &shown,
        )?;
        return templ(Pages::Deferred(Box::new(Deferred {
            source: source.clone(),
            values,
            plan,
            spec,
            rel: rel.to_path_buf(),
            shown: shown.clone(),
            data_engine,
            permalink_from: from("permalink"),
            permalink_line: locator.line,
            output_ext: locator.output_ext.map(str::to_string),
            custom: locator.custom.map(str::to_string),
            compiler: locator.compiler.clone(),
            pagination_from: from("pagination"),
            pagination_line,
        })));
    }
    let place = Place {
        shared,
        plan: plan.as_ref(),
        locator: &locator,
        source: &source,
    };
    let pages = place.paginate(&spec, &values, None).map_err(|p| {
        if p.path.is_some() {
            p
        } else {
            pagination_problem(p, from("pagination"), pagination_line, &shown)
        }
    })?;
    templ(Pages::Ready(pages))
}

/// What 11ty refuses or Brrrty can't follow in a `pagination.data` that
/// reads collections.
fn check_collection_target(
    spec: &Spec,
    membership: &Membership,
    from: Option<String>,
    line: Option<usize>,
    shown: &Path,
) -> Result<(), Problem> {
    let key = spec.key();
    let fail = |p: Problem| pagination_problem(p, from.clone(), line, shown);
    if membership.pagination.is_none() {
        return Err(fail(
            Problem::error(
                codes::PAGINATION_UNSUPPORTED,
                format!("Brrrty can't tell which collection `{key}` reads"),
            )
            .with_help("Write it as `collections.name` or `collections[\"name\"]`."),
        ));
    }
    // 11ty's own check, which only knows the dotted spelling.
    for tag in membership.publishes_tags() {
        if key == format!("collections.{tag}") {
            return Err(fail(Problem::error(
                codes::PAGINATION_INVALID,
                format!(
                    "pagination circular reference: `{key}` iterates over both the `{tag}` collection and also supplies pages to that collection"
                ),
            )
            .with_help("11ty stops the whole build here.")));
        }
    }
    Ok(())
}

/// A pagination problem, placed at `pagination:` in the front matter, or
/// naming the data file or layout it comes from.
fn pagination_problem(
    mut p: Problem,
    from: Option<String>,
    line: Option<usize>,
    shown: &Path,
) -> Problem {
    match from {
        Some(from) => p.message = format!("{} (`pagination` from {from})", p.message),
        None => p = at(p, line),
    }
    p.with_path(shown)
}

/// How one template's pages are placed: their permalinks, `page.url` and
/// `page.outputPath`, and computed data.
struct Place<'a, 'b> {
    shared: &'a Shared<'b>,
    plan: Option<&'a ComputedPlan>,
    locator: &'a Locator<'a>,
    source: &'a Arc<Source>,
}

/// `data` with `page.url` and `page.outputPath` set from `found`, at the
/// end of `page`, as 11ty sets them.
fn with_location(mut data: Data, found: &Located) -> Data {
    if let Some(Value::Object(page)) = data.get_mut("page") {
        let page = Arc::make_mut(page);
        page.insert("url".into(), found.url.clone());
        page.insert("outputPath".into(), found.output_path.clone());
    }
    data
}

/// `data` with the keys of its `page` that the template's own `template` (also a `page`) lacks
/// first: how 11ty's `ProxyWrap` listed a paginated page's before 3.1.1, those set for that page
/// (`url`, `outputPath` and computed ones), then the template's.
fn own_page_keys_first(mut data: Data, template: Option<&Value>) -> Data {
    if let (Some(Value::Object(page)), Some(Value::Object(template))) =
        (data.get_mut("page"), template)
    {
        let (shared, mut keys): (IndexMap<_, _>, IndexMap<_, _>) = (page.iter())
            .map(|(k, v)| (k.clone(), v.clone()))
            .partition(|(k, _)| template.contains_key(k));
        keys.extend(shared);
        *page = Arc::new(keys);
    }
    data
}

impl Place<'_, '_> {
    /// The layouts a computed `layout` chose, as 11ty renders the page with
    /// the `layout` of its final data. `None` when nothing computes it.
    fn computed_layouts(&self, data: &Data) -> Result<Option<Vec<Arc<LayoutFile>>>, Problem> {
        if !self.plan.is_some_and(|p| p.sets_root("layout")) {
            return Ok(None);
        }
        match layout_chain(
            self.shared,
            self.source.uses_layouts,
            data.get("layout"),
            &self.source.shown,
            "",
        )? {
            Ok(chain) => Ok(Some(chain)),
            Err(Loaded::LayoutFailed(p) | Loaded::Failed(p) | Loaded::DataFailed(p)) => Err(p),
            Err(Loaded::Template(_)) => Ok(None),
        }
    }

    /// Locate the page with `locator` and set `page.url` and
    /// `page.outputPath`: computed data does it as its first entries, in
    /// their place in the order.
    fn locate(
        &self,
        values: Data,
        locator: &Locator<'_>,
        undefined: &mut BTreeSet<String>,
        fallback: Option<&Data>,
    ) -> Result<Applied, Problem> {
        match self.plan {
            Some(plan) => plan.apply(
                self.shared.langs,
                locator.shown,
                &values,
                undefined,
                locator,
                fallback,
            ),
            None => {
                let found = locator.locate(&values, undefined)?;
                Ok(Applied {
                    data: with_location(values, &found),
                    permalink: found.permalink,
                    deferred: Vec::new(),
                    hidden: Vec::new(),
                    front: Vec::new(),
                })
            }
        }
    }

    /// A permalink or computed value that read data Brrrty can't supply
    /// would put the page in the wrong place.
    fn check_undefined(&self, undefined: &BTreeSet<String>) -> Result<(), Problem> {
        let items = lock(&self.shared.items_withheld);
        match missing_data_problem(
            undefined,
            &self.source.withheld,
            &self.shared.data_dir,
            CollectionsState {
                items_withheld: Some(&items.reasons),
                has_config: self.shared.open_config,
                rhai_config: self.shared.rhai_config,
                ..CollectionsState::default()
            },
        ) {
            Some(problem) => Err(problem.with_path(&self.source.shown)),
            None => Ok(()),
        }
    }

    /// The pages pagination makes, as `Pagination.getPageTemplates` does:
    /// every page is located first, then each gets `pagination.hrefs` and
    /// `pagination.links` and runs its computed data. An error on any page
    /// refuses them all, since every page lists every other.
    fn paginate(
        &self,
        spec: &Spec,
        values: &Data,
        expand_from: Option<&Data>,
    ) -> Result<Vec<Prepared>, Problem> {
        let root = spec.path.first().map(String::as_str).unwrap_or("");
        if self.source.withheld.iter().any(|(k, _)| k == root) {
            self.check_undefined(&BTreeSet::from([root.to_string()]))?;
        }
        // 11ty crashes on `permalink: {}` here (`templateRender has not yet
        // initialized`).
        let permalink = match values.get("permalink") {
            None | Some(Value::Null | Value::Undefined) => match values.get("eleventyComputed") {
                Some(Value::Object(c)) => c.get("permalink"),
                _ => None,
            },
            v => v,
        };
        if matches!(permalink, Some(Value::Object(o)) if o.is_empty()) {
            return Err(Problem::error(
                codes::PERMALINK_INVALID,
                "`permalink: {}` with pagination stops 11ty",
            )
            .with_path(&self.source.shown)
            .with_help(
                "11ty stops the whole build here. Remove `permalink`, or give each page its own.",
            ));
        }
        // Without a permalink to place them, pages after the first get a
        // folder named by their number.
        let has_permalink = values.get("permalink").is_some_and(Value::js_truthy)
            || matches!(values.get("eleventyComputed"), Some(Value::Object(c))
                if c.get("permalink").is_some_and(Value::js_truthy));

        let paging = match spec.expand(expand_from.unwrap_or(values)) {
            Ok(paging) => paging,
            Err(problem) => {
                // A message that printed a part that can't cross recorded the
                // refusal: that is the problem to report, not the message.
                let hits: BTreeSet<String> = traps::take().into_iter().collect();
                self.check_undefined(&hits)?;
                return Err(problem);
            }
        };
        let base = paging.base(values);
        // What 11ty 2.x's paginated page has only from the template's data: not its own
        // `pagination`, `page` and alias. A key Brrrty withholds is there too.
        let fallback = (self.shared.computed_hides && self.plan.is_some()).then(|| {
            let mut under = values.clone();
            for (key, _) in &self.source.withheld {
                under
                    .entry(key.clone())
                    .or_insert_with(|| Value::Refused("withheld".into()));
            }
            for own in [Some("pagination"), Some("page"), paging.alias_root()] {
                under.shift_remove(own.unwrap_or_default());
            }
            under
        });
        let on_page = |n: usize| {
            move |mut p: Problem| {
                p.message = format!("{} (pagination page {n})", p.message);
                p.with_path(&self.source.shown)
            }
        };

        // Every page's first location, for `hrefs` and `links`.
        type First = (Located, BTreeSet<String>, Drawn);
        // A page (none for `permalink: false`) and what it read undefined.
        type Generated = (Option<Prepared>, BTreeSet<String>);
        let stopped = brrrty_js::clock::stopped();
        let first: Vec<Result<First, Problem>> = (0..paging.len())
            .into_par_iter()
            .map(|n| {
                let _unit =
                    UnitGuard::enter(format!("2 place {} {n}", self.source.shown.display()));
                let _clock = StopGuard::at(stopped);
                let draws = PageGuard::enter(
                    &self.source.shown,
                    format!("place {} {n}", self.source.shown.display()),
                );
                let data = paging.page_data(&base, n, None).map_err(on_page(n))?;
                let locator = Locator {
                    subdir: (n > 0 && !has_permalink).then_some(n),
                    ..self.locator.clone()
                };
                let mut undefined = BTreeSet::new();
                let found = locator.locate(&data, &mut undefined).map_err(on_page(n))?;
                Ok((found, undefined, draws.finish()))
            })
            .collect();
        let first: Vec<First> = first.into_iter().collect::<Result<_, _>>()?;
        let mut undefined = BTreeSet::new();
        for (_, u, _) in &first {
            undefined.extend(u.iter().cloned());
        }
        self.check_undefined(&undefined)?;
        let links = Links::new(
            first.iter().map(|(f, _, _)| f.url.clone()).collect(),
            first
                .iter()
                .filter_map(|(f, _, _)| f.link.clone())
                .map(|l| Value::String(l.into()))
                .collect(),
        );

        // The arrays 11ty renders in the one `eleventyComputed` of these pages: the first page
        // renders them, and each later one renders what it left there.
        let arrays: Vec<&[String]> =
            (self.plan.iter().flat_map(|plan| plan.shared_arrays())).collect();
        let make =
            |n: usize, (found, _, placed): First, shared: Option<&Value>| -> Result<_, Problem> {
                let _unit = UnitGuard::enter(format!("3 page {} {n}", self.source.shown.display()));
                let _clock = StopGuard::at(stopped);
                let draws = PageGuard::enter(
                    &self.source.shown,
                    format!("page {} {n}", self.source.shown.display()),
                );
                let mut data = paging
                    .page_data(&base, n, Some(&links))
                    .map_err(on_page(n))?;
                if let Some(shared) = shared {
                    data.insert("eleventyComputed".into(), shared.clone());
                }
                // 11ty sets `page.url` and `page.outputPath` from the first
                // location; computed data runs them again in its order.
                let keys_first = |data: Data| {
                    if self.shared.paginated_keys_first {
                        own_page_keys_first(data, values.get("page"))
                    } else {
                        data
                    }
                };
                // (before 2.0.0-canary.9 only where there is none).
                let data = if self.plan.is_some() && !self.shared.locates_before_computed {
                    data
                } else {
                    keys_first(with_location(data, &found))
                };
                let mut undefined = BTreeSet::new();
                let Applied {
                    data,
                    permalink,
                    deferred,
                    hidden,
                    front: _,
                } = match self.plan {
                    None => Applied {
                        front: Vec::new(),
                        data,
                        permalink: found.permalink,
                        deferred: Vec::new(),
                        hidden: Vec::new(),
                    },
                    Some(_) => {
                        let locator = Locator {
                            subdir: (n > 0 && !has_permalink).then_some(n),
                            ..self.locator.clone()
                        };
                        self.locate(data, &locator, &mut undefined, fallback.as_ref())
                            .map_err(on_page(n))?
                    }
                };
                let data = keys_first(data);
                let output_rel = match permalink {
                    Permalink::Write { output_rel, .. } => Some(output_rel),
                    Permalink::Skip => None,
                };
                let mut drawn = placed;
                drawn.add(draws.finish());
                // A page of a collection reads the collections.
                drawn.touched |= expand_from.is_some();
                drawn.reads.all |= expand_from.is_some();
                let layouts = self.computed_layouts(&data).map_err(on_page(n))?;
                let page = Some(Prepared {
                    source: self.source.clone(),
                    output_rel,
                    moved: None,
                    data,
                    page_number: Some(n),
                    lost: Vec::new(),
                    unknown: None,
                    drawn,
                    layouts,
                    deferred,
                    hidden,
                    places: None,
                });
                Ok((page, undefined))
            };
        let mut first = first.into_iter().enumerate();
        let mut pages: Vec<Result<Generated, Problem>> = Vec::with_capacity(paging.len());
        let mut shared = None;
        if !arrays.is_empty()
            && let Some((n, located)) = first.next()
        {
            let (page, u) = make(n, located, None)?;
            shared = page
                .as_ref()
                .and_then(|p| p.data.get("eleventyComputed"))
                .cloned();
            pages.push(Ok((page, u)));
        }
        pages.par_extend(
            (first.collect::<Vec<_>>())
                .into_par_iter()
                .map(|(n, located)| make(n, located, shared.as_ref())),
        );
        let mut out = Vec::with_capacity(pages.len());
        let mut undefined = BTreeSet::new();
        for page in pages {
            let (page, u) = page?;
            undefined.extend(u);
            out.extend(page);
        }
        self.check_undefined(&undefined)?;
        if let Some(first) = &shared {
            for path in arrays {
                let rendered = |own: &Value| match own {
                    Value::Object(o) => lodash_get(o, path),
                    // value-wildcard-ok: `eleventyComputed` is an object where there is a plan.
                    _ => None,
                };
                let same = |p: &Prepared| {
                    p.data.get("eleventyComputed").and_then(rendered) == rendered(first)
                };
                if !out.iter().all(same) {
                    return Err(shared_array_problem(path).with_path(&self.source.shown));
                }
            }
        }
        if let (Some(plan), Some(under)) = (self.plan, &fallback)
            && let Some(key) = plan
                .shared_between_pages(under, out.iter().map(|p| (&p.data, p.deferred.as_slice())))
        {
            return Err(Problem::error(
                codes::COMPUTED_UNSUPPORTED,
                format!(
                    "computed key `{key}` is inside data every page of this pagination shares on 11ty 2.x, so 11ty shows one page's value on all of them"
                ),
            )
            .with_path(&self.source.shown)
            .with_help("Compute a key the template's data doesn't have already, or upgrade the site to 11ty 3, which gives each page its own."));
        }
        // 11ty keeps one write flag for all of a template's pages
        // (`Template.behavior`, which pagination's clones share): a page
        // whose permalink function gives `false` (or `{ build: false }`)
        // leaves the whole template unwritten (probed). A computed
        // permalink that does it makes 11ty write `false` as a path, and
        // stop.
        let skipped = out.iter().filter(|p| p.output_rel.is_none()).count();
        if skipped > 0 && skipped < out.len() {
            let plain = !matches!(
                values.get("permalink"),
                None | Some(Value::Null | Value::Undefined)
            );
            if !plain {
                return Err(Problem::error(
                    codes::PERMALINK_INVALID,
                    "the computed `permalink` gives `false` for some pages of this paginated template and a path for others, which 11ty tries to write as a path",
                )
                .with_path(&self.source.shown)
                .with_help("11ty stops the whole build here (\"The \\\"path\\\" argument must be of type string\"). Return `false` for every page, or set `permalink` itself rather than in `eleventyComputed`."));
            }
            for p in &mut out {
                p.output_rel = None;
            }
            lock(&self.shared.warnings).push(
                Problem::warning(
                    codes::PERMALINK_FALSE_PAGE,
                    format!(
                        "the `permalink` function gives `false` for {skipped} of this template's {} pages, so 11ty writes none of them, and says nothing",
                        out.len()
                    ),
                )
                .with_path(&self.source.shown)
                .with_help("11ty keeps one write setting for all the pages of a template. Give every page a path, or `false` to every page."),
            );
        }
        Ok(out)
    }
}

impl Deferred {
    /// Expand a template that paginates the names in `collections` in
    /// several orders of them: its pages, when every order makes the same
    /// ones. `unsure` names the collections whose pages aren't known yet
    /// where 11ty makes them.
    fn run_in_any_order(
        &self,
        shared: &Shared<'_>,
        so_far: &IndexMap<String, Value>,
        unsure: &BTreeSet<String>,
    ) -> Result<Option<Vec<Prepared>>, Problem> {
        let mut known = so_far.clone();
        for name in unsure {
            if let Some(v) = known.get_mut(name) {
                *v = Value::Refused(
                    "contents depend on the order 11ty adds its templates in".into(),
                );
            }
        }
        fn made(run: &[Prepared]) -> Vec<any_order::Made<'_>> {
            run.iter()
                .map(|p| any_order::Made {
                    output: p.output_rel.as_deref(),
                    data: &p.data,
                })
                .collect()
        }
        // The pages' data may hold the time, which isn't what is compared.
        let _clock = StopGuard::now();
        let mut runs: Vec<Vec<Prepared>> = Vec::new();
        // Every run warns of the same things: the first one's stay.
        let mut warned = None;
        for names in any_order::reordered(&known) {
            runs.push(self.run(shared, &names)?);
            let mut warnings = lock(&shared.warnings);
            let len = *warned.get_or_insert(warnings.len());
            warnings.truncate(len);
        }
        // Computed functions that read the collections run later, once.
        if runs.iter().flatten().any(|p| !p.deferred.is_empty()) {
            return Ok(None);
        }
        let compared: Vec<_> = runs.iter().map(|run| made(run)).collect();
        let Some(places) = any_order::match_pages(&compared) else {
            return Ok(None);
        };
        let mut pages = runs.swap_remove(0);
        for (page, places) in pages.iter_mut().zip(places) {
            page.places = Some(places);
        }
        Ok(Some(pages))
    }

    /// Expand the template with the collections made so far.
    fn run(
        &self,
        shared: &Shared<'_>,
        so_far: &Arc<IndexMap<String, Value>>,
    ) -> Result<Vec<Prepared>, Problem> {
        let collections = Value::Object(so_far.clone());
        // As in the pages: a name that isn't there may be one the 11ty config adds.
        let _open = shared
            .open_config
            .then(|| OpenGuard::new(brrrty_js::traps::object_id(so_far)));
        let locator = Locator {
            langs: shared.langs,
            data_engine: self.data_engine,
            computed: self.plan.is_some(),
            rel: &self.rel,
            shown: &self.shown,
            output_shown: &shared.output_shown,
            url_transforms: shared.url_transforms,
            from: self.permalink_from.clone(),
            line: self.permalink_line,
            subdir: None,
            traps: &self.source.traps,
            collections: Some(&collections),
            output_ext: self.output_ext.as_deref(),
            custom: self.custom.as_deref(),
            added: shared.custom_extensions,
            hook: permalink_hook(shared, &self.rel),
            compiler: self.compiler.clone(),
            extensions: shared.extensions,
            late: shared.late_extensions.as_ref(),
        };
        let place = Place {
            shared,
            plan: self.plan.as_ref(),
            locator: &locator,
            source: &self.source,
        };
        let mut target = self.values.clone();
        target.insert("collections".into(), collections.clone());
        place
            .paginate(&self.spec, &self.values, Some(&target))
            .map_err(|p| {
                if p.path.is_some() {
                    p
                } else {
                    pagination_problem(
                        p,
                        self.pagination_from.clone(),
                        self.pagination_line,
                        &self.shown,
                    )
                }
            })
    }
}

/// Whether the installed 11ty renders `renderData` values. 0.5 to 0.10 did it
/// only in `getRenderedData()`, which the build calls for pagination pages;
/// 0.11 and 0.12 moved it into computed data, so every page; 1.0.x kept that.
/// 2.0 dropped it.
/// (In 0.11/0.12 it runs after the first computed round, so an
/// `eleventyComputed` value reading `renderData.x` sees the raw string there;
/// Brrrty gives it the rendered one. Rare, left as is.)
fn renders_render_data(global: &Data, paginated: bool) -> bool {
    let Some(Value::Object(e)) = global.get("eleventy") else {
        return false;
    };
    let Some(Value::String(v)) = e.get("version") else {
        return false;
    };
    let mut parts = v.split('.');
    match parts.next() {
        Some("0") => {}
        Some("1") => return true,
        _ => return false,
    }
    let minor: u32 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    minor >= 11 || paginated
}

/// `data` with its `renderData` also a computed entry: 11ty before 1.0
/// rendered those values like `eleventyComputed` ones.
fn with_render_data(data: &Data) -> Data {
    let mut out = data.clone();
    let mut computed = IndexMap::new();
    if let Some(Value::Object(o)) = out.get("eleventyComputed") {
        computed.clone_from(o);
    }
    if let Some(render) = data.get("renderData") {
        computed.insert("renderData".into(), render.clone());
    }
    out.insert("eleventyComputed".into(), Value::Object(Arc::new(computed)));
    out
}

/// The engines and `page.templateSyntax` of a page whose `templateEngineOverride` names the
/// `addExtension` format `c`, with `md` too when `markdown`: its `compile` makes the text, as
/// 11ty's. `None` when that is the page's own extension and no `md`, so the override changes
/// nothing. `own` is the page's template in Node, `pre` the source loaded for a built-in
/// format.
#[allow(clippy::too_many_arguments)]
fn extension_override(
    shared: &Shared<'_>,
    c: &crate::options::CustomExtension,
    markdown: bool,
    data: &Data,
    rel: &Path,
    own: Option<brrrty_js::runtime::TemplateId>,
    pre: Option<(brrrty_js::runtime::TemplateId, Pre)>,
    is_virtual: bool,
) -> Result<Option<(Engines, String)>, Problem> {
    let refuse = |why: String| Err(override_unsupported(&c.name, &why));
    if is_virtual {
        return refuse("this is a virtual template".to_string());
    }
    if !c.reads_text {
        return refuse("it is an alias of `11ty.js` or imports its files".to_string());
    }
    if !c.use_layouts && data.get("layout").is_some_and(Value::js_truthy) {
        return refuse("it has `useLayouts: false` and the page has a layout".to_string());
    }
    if c.output != page_output_ext(shared, rel) {
        return refuse("its `outputFileExtension` is not the page's".to_string());
    }
    let mut computed = Vec::new();
    for key in ["eleventyComputed", "renderData"] {
        if let Some(v) = data.get(key)
            && (key == "eleventyComputed"
                || renders_render_data(&shared.global, data.contains_key("pagination")))
        {
            template_strings(key, v, None, &mut computed);
        }
    }
    if let Some((key, _, _)) = computed.first() {
        return refuse(format!("the page has a computed string (`{key}`)"));
    }
    let own_extension = custom_of(shared, rel).map(|own| own.name.as_str());
    if own_extension == Some(c.name.as_str()) && !markdown {
        return Ok(None);
    }
    // 11ty renders a permalink with whichever engine the template has by then.
    if matches!(
        data.get("permalink"),
        Some(Value::String(_) | Value::Array(_) | Value::Object(_))
    ) {
        return refuse("the page has a `permalink` string".to_string());
    }
    let input_name = format!("{}{}", dot_dir(shared.input_rel), slash_path(rel));
    if shared.preprocessors.is_some_and(|p| {
        p.entries
            .iter()
            .any(|(_, exts)| exts.iter().any(|e| e == "*" || input_name.ends_with(e)))
    }) {
        return refuse("a preprocessor runs on the page".to_string());
    }
    let id = match (own_extension, own, pre) {
        (Some(own_name), Some(id), _) if own_name == c.name => id,
        (None, None, Some((id, Pre::Override))) => id,
        (None, None, _) => {
            return refuse("it is not in the page's own front matter".to_string());
        }
        _ => return refuse("the page has an engine of its own".to_string()),
    };
    Ok(Some(if markdown {
        (
            Engines::MarkdownJs(id),
            format!("{},md", c.name.to_lowercase()),
        )
    } else {
        (Engines::HtmlJs(id), c.name.to_lowercase())
    }))
}

/// What Brrrty can't follow of a `templateEngineOverride` on a file of the custom extension `c`.
///
/// 11ty swaps the page's engine for the override's the first time it compiles one of its strings,
/// so which engine a computed value or permalink gets, and whether the extension's options still
/// count, depends on what ran before it.
fn check_custom_override(
    c: &crate::options::CustomExtension,
    over: &Value,
    data: &Data,
    shared: &Shared<'_>,
) -> Result<(), Problem> {
    let refuse = |why: String| {
        Err(Problem::error(
            codes::TEMPLATE_ENGINE_UNSUPPORTED,
            format!("`templateEngineOverride` on a page of the `.{}` extension: {why}, which Brrrty doesn't follow yet", c.name),
        )
        .with_help("Remove `templateEngineOverride` from this page's data."))
    };
    if !c.reads_text {
        return refuse(
            "it is an alias of `11ty.js` or imports its files, so 11ty gives the override's engine an object, not text".to_string(),
        );
    }
    if !c.use_layouts && data.get("layout").is_some_and(Value::js_truthy) {
        return refuse(
            "the extension has `useLayouts: false`, and with an override 11ty wraps the page in its layout anyway".to_string(),
        );
    }
    let mut computed = Vec::new();
    for key in ["eleventyComputed", "renderData"] {
        if let Some(v) = data.get(key)
            && (key == "eleventyComputed"
                || renders_render_data(&shared.global, data.contains_key("pagination")))
        {
            template_strings(key, v, None, &mut computed);
        }
    }
    if let Some((key, _, _)) = computed.first() {
        return refuse(format!("it has a computed string (`{key}`)"));
    }
    if c.permalink == CustomPermalink::Function
        && DataEngine::new("", Some(over), shared.template_engines)?.is_custom()
    {
        return refuse(
            "the extension has a `compileOptions.permalink` function, and `markdownTemplateEngine` is a custom engine".to_string(),
        );
    }
    Ok(())
}

/// For each paginated template whose pages made different values of an array they share on 11ty
/// ([`AfterCollections::is_shared_array`]): its first page, and the array's path.
fn differing_shared_arrays(pages: &[Prepared], refused: &[bool]) -> Vec<(usize, Vec<String>)> {
    let mut firsts: HashMap<*const Source, usize> = HashMap::new();
    let mut found: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (i, p) in pages.iter().enumerate() {
        if refused[i] || p.page_number.is_none() {
            continue;
        }
        for d in p.deferred.iter().filter(|d| d.is_shared_array()) {
            let first = *firsts.entry(Arc::as_ptr(&p.source)).or_insert(i);
            if lodash_get(&pages[first].data, d.path()) != lodash_get(&p.data, d.path()) {
                found.entry(first).or_insert_with(|| d.path().to_vec());
            }
        }
    }
    found.into_iter().collect()
}

/// The page's computed data, if it has any: refused when 11ty would abort,
/// or when it sets something Brrrty can't follow yet.
fn computed_plan(
    data: &Data,
    shown: &Path,
    text: &str,
    engine: DataEngine,
    nunjucks: &brrrty_nunjucks::Engine,
    extension: Option<(String, std::path::PathBuf)>,
    arrays_in_place: bool,
) -> Result<Option<ComputedPlan>, Problem> {
    let line = key_line(text, "eleventyComputed");
    if let Some(Value::Object(computed)) = data.get("eleventyComputed") {
        let reserved = reserved_keys(computed);
        if !reserved.is_empty() {
            return Err(at(reserved_problem(&reserved).with_path(shown), line));
        }
    }
    ComputedPlan::new(data, engine, nunjucks, extension, arrays_in_place, shown)
        .map_err(|p| at(p.with_path(shown), line))
}

/// What the order check finds decides what this build of `root` writes. Whether the check was left
/// out: then the build stops here, and `rerun` has it made again with the check.
fn needs_check(root: &Path, rerun: &std::sync::atomic::AtomicBool) -> bool {
    let lacking = brrrty_js::order_check::needed(root);
    if lacking {
        crate::trace::note(|| {
            "the build is made again with the order check: what it finds decides a page".into()
        });
        rerun.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    brrrty_js::order_check::decided(root);
    lacking
}

/// Whether what computed functions write onto other pages can be followed on this site: no function
/// reads Brrrty's own copy of the collections.
fn writes_followable(pages: &[Prepared]) -> bool {
    // 11ty runs every page's first such value before any page's second, and Brrrty a page at a
    // time. A string is rendered with Brrrty's copy of the collections, which hasn't the writes yet.
    pages
        .iter()
        .all(|p| p.deferred.len() <= 1 && p.deferred.iter().all(AfterCollections::is_function))
}

/// What the page at an index added to another page's data.
type AddedBy = (usize, PageWrite, Added);

/// Puts together what each page's function added to other pages' data, where the order 11ty runs
/// them in isn't known. 11ty starts them all at once, in the order of the pages, and they go on a
/// promise step at a time: what they add to one list is in the order of the steps, then of the
/// pages. `before`: whether 11ty has one page before another, when it always does or never.
///
/// Gives the values, and those that change from build to build: each with two pages that add to it.
fn put_together(
    added: Vec<AddedBy>,
    before: impl Fn(usize, usize) -> Option<bool>,
) -> (Vec<PageWrite>, Vec<(PageWrite, [usize; 2])>) {
    let mut values: IndexMap<([String; 3], String), Vec<AddedBy>> = IndexMap::new();
    for by in added {
        let page = by.1.page.each_ref().map(written_name);
        values.entry((page, by.1.key.clone())).or_default().push(by);
    }
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    for mut by in values.into_values() {
        // One that only made the list, for others to add to, may come anywhere.
        let made_only =
            |(_, w, how): &AddedBy| how.list && matches!(&w.value, Value::Array(l) if l.is_empty());
        if by.iter().any(|b| !made_only(b)) {
            by.retain(|b| !made_only(b));
        }
        // The pages are in the order Brrrty takes for the one 11ty has, which `before` knows too.
        by.sort_by_key(|(page, _, how)| (how.step, *page));
        let in_order = |a: &AddedBy, b: &AddedBy| {
            let both_known = a.2.list && b.2.list && a.2.step.is_some() && b.2.step.is_some();
            both_known && (a.2.step < b.2.step || before(a.0, b.0) == Some(true))
        };
        let clash = by.windows(2).find(|w| !in_order(&w[0], &w[1]));
        let clash = clash.map(|w| [w[0].0, w[1].0]);
        let mut by = by.into_iter();
        let Some((_, mut first, _)) = by.next() else {
            continue;
        };
        if let Some(clash) = clash {
            unknown.push((first, clash));
            continue;
        }
        let rest: Vec<Value> = by
            .flat_map(|(_, w, _)| {
                let Value::Array(l) = w.value else {
                    return Vec::new();
                };
                l.as_ref().clone()
            })
            .collect();
        if let Value::Array(list) = &mut first.value {
            Arc::make_mut(list).extend(rest);
        }
        known.push(first);
    }
    (known, unknown)
}

/// The index of each page by what the worker tells it by. `None`: two pages have the same.
fn pages_by_name(pages: &[Prepared]) -> HashMap<[String; 3], Option<usize>> {
    let mut by_name: HashMap<[String; 3], Option<usize>> = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        if let Some(page) = p.data.get("page") {
            let key = ["inputPath", "url", "outputPath"].map(|k| written_name(&page.get(k)));
            by_name
                .entry(key)
                .and_modify(|at| *at = None)
                .or_insert(Some(i));
        }
    }
    by_name
}

fn written_name(v: &Value) -> String {
    format!("{v:?}")
}

/// What computed functions wrote onto pages before one was refused, that one's own writes included.
/// 11ty keeps it, so the pages lack it here, and what reads it is refused.
#[derive(Default)]
struct Losses {
    by_name: Option<HashMap<[String; 3], Option<usize>>>,
    seen: HashSet<(usize, bool, String)>,
    /// The pages that lack something.
    pages: BTreeSet<usize>,
    /// Those whose collection items don't say so yet, and the keys of the item itself.
    unseen: BTreeSet<usize>,
    own: BTreeMap<usize, Vec<String>>,
}

impl Losses {
    /// Takes `onto` out of the pages. `at`: the page whose function was refused. The keys that the
    /// functions of the pages after it set are given back: those replace what was written, where
    /// the order of the pages is known.
    fn take(
        &mut self,
        pages: &mut [Prepared],
        onto: Vec<brrrty_js::functions::WroteOnto>,
        why: &str,
        reasons: &mut BTreeMap<String, Withheld>,
        at: Option<usize>,
    ) -> Vec<brrrty_js::functions::WroteOnto> {
        let mut later = Vec::new();
        for w in onto {
            if collections::keeps_lost(w.in_data, &w.key) {
                continue;
            }
            let by_name = self.by_name.get_or_insert_with(|| pages_by_name(pages));
            let named = by_name.get(&w.page.each_ref().map(written_name)).copied();
            // Where it can't tell which page, it may be any.
            let on = match named.flatten() {
                Some(i) => i..i + 1,
                None => 0..pages.len(),
            };
            let mut wait = false;
            for i in on {
                let p = &mut pages[i];
                if w.in_data
                    && at.is_some_and(|at| i > at)
                    && p.deferred.iter().any(|d| d.root() == w.key)
                {
                    wait = true;
                    continue;
                }
                if !self.seen.insert((i, w.in_data, w.key.clone())) {
                    continue;
                }
                self.pages.insert(i);
                self.unseen.insert(i);
                if w.in_data {
                    p.data.shift_remove(&w.key);
                    p.lost
                        .push((w.key.clone(), Withheld::Computed(why.to_string())));
                } else {
                    if w.key == "data" {
                        p.unknown = Some(Withheld::Computed(why.to_string()));
                    }
                    self.own.entry(i).or_default().push(w.key.clone());
                }
            }
            reasons
                .entry(w.key.clone())
                .or_insert_with(|| Withheld::Computed(why.to_string()));
            if wait {
                later.push(w);
            }
        }
        later
    }
}

/// What [`remake_collections`] changes of the collections' items, by the index of their pages.
struct ItemChanges<'a> {
    /// Pages whose data did.
    changed: &'a BTreeSet<usize>,
    /// Those of them, in order, whose computed functions all ran. An item lacks what the others'
    /// set.
    computed: &'a [usize],
    /// Keys whose value isn't known.
    lacking: &'a BTreeMap<usize, Vec<String>>,
    /// Keys of the item itself that it lacks from now on.
    lost_own: BTreeMap<usize, Vec<String>>,
    /// Keys the page has and its item lacks from now on, besides those it lacks already.
    counted: &'a BTreeMap<usize, Vec<String>>,
}

/// Makes the items of `changes` again from their pages' data, and gives every holder of one the new
/// one: the collections (given back), the pages' data and `in_orders`. `items`: each page's item, by
/// address and itself.
fn remake_collections(
    prepared: &mut [Prepared],
    old: &IndexMap<String, Value>,
    remade: &mut Remade,
    withheld: &mut ItemsWithheld,
    mut changes: ItemChanges<'_>,
    items: (&mut [Option<usize>], &mut [Option<Value>]),
    in_orders: &mut BTreeMap<String, any_order::Lists>,
) -> Arc<IndexMap<String, Value>> {
    let (page_item, page_items) = items;
    let old_items: Vec<OldItem> = page_items
        .iter()
        .zip(&*prepared)
        .enumerate()
        .map(|(i, (item, p))| {
            let changed = changes.changed.contains(&i);
            let unset = match changes.computed.binary_search(&i) {
                Ok(_) => &[][..],
                Err(_) => &p.deferred,
            };
            OldItem {
                versions: item.iter().cloned().collect(),
                data: changed.then(|| {
                    let mut data = p.data.clone();
                    for d in unset {
                        data.shift_remove(d.root());
                    }
                    for k in changes.counted.get(&i).into_iter().flatten() {
                        data.shift_remove(k);
                    }
                    // Left out, as `Page::new` does.
                    data.insert("collections".to_string(), Value::Undefined);
                    data
                }),
                output_path: None,
                own: IndexMap::new(),
                lost_data: Vec::new(),
                unlisted: None,
                lost_own: changes.lost_own.remove(&i).unwrap_or_default(),
                lacks: changed.then(|| {
                    let lacking = changes.lacking.get(&i).into_iter().flatten();
                    let counted = changes.counted.get(&i).into_iter().flatten();
                    let keys = p.withheld_keys().chain(lacking).chain(counted).cloned();
                    keys.chain(unset.iter().map(|d| d.root().to_string()))
                        .collect()
                }),
            }
        })
        .collect();
    for (i, new) in remade.remake(&old_items).into_iter().enumerate() {
        if let Some(Value::Object(o)) = &new {
            page_item[i] = Some(traps::object_id(o));
            page_items[i] = new;
        }
    }
    let mut rebuilt = old.clone();
    for v in rebuilt.values_mut() {
        remade.update(v);
    }
    let rebuilt = Arc::new(rebuilt);
    // An item made again is withheld from as the one before it.
    for (p, item) in prepared.iter().zip(&*page_items) {
        if let (Some(_), Some(item)) = (&p.places, item) {
            withheld.add_page(item, p);
        }
    }
    for list in in_orders.values_mut().flat_map(|l| &mut l.lists) {
        remade.update(list);
    }
    for p in prepared {
        // Every other holder of an item (`pagination.items`, data
        // copied from them) takes the late one too.
        for (k, v) in &mut p.data {
            if k != "collections" {
                remade.update(v);
            }
        }
        for place in p.places.iter_mut().flatten() {
            place.update(remade);
        }
        p.data
            .insert("collections".to_string(), Value::Object(rebuilt.clone()));
    }
    // A call handed one of these is known to work on a collection, as before.
    traps::set_collection_lists(&rebuilt);
    rebuilt
}

/// Puts what a computed function wrote onto pages in their data, noting which in `written`, and the
/// keys in `keys`.
/// `Err`: why it can't be.
fn apply_writes(
    pages: &mut [Prepared],
    writes: Vec<PageWrite>,
    written: &mut BTreeSet<usize>,
    keys: &mut BTreeSet<String>,
) -> Result<(), String> {
    let by_name = pages_by_name(pages);
    for w in writes {
        let Some(&Some(j)) = by_name.get(&w.page.each_ref().map(written_name)) else {
            return Err("and Brrrty can't tell which page".to_string());
        };
        let target = &mut pages[j];
        if target.source.withheld.iter().any(|(k, _)| *k == w.key)
            || target.deferred.iter().any(|d| d.root() == w.key)
        {
            return Err(format!(
                "and the own `{}` of {} isn't one Brrrty has yet",
                w.key,
                target.source.shown.display()
            ));
        }
        keys.insert(w.key.clone());
        target.data.insert(w.key, w.value);
        written.insert(j);
    }
    Ok(())
}

/// What a page's reads of `collections` are checked against.
#[derive(Clone, Copy, Default)]
struct CollectionsState<'a> {
    /// Why the collections can't be built, when they can't.
    gap: Option<&'a Gap>,
    /// The site has an 11ty config file, which may add collections.
    has_config: bool,
    /// The collections come from Brrrty's own config file: it names every
    /// collection the config adds, so listing them is fine.
    rhai_config: bool,
    /// Collections left out because a page Brrrty can't date is in them,
    /// with that page's input path.
    poisoned: Option<&'a BTreeMap<String, String>>,
    /// The config's collections that failed, with why.
    broken: Option<&'a BTreeMap<String, Problem>>,
    /// Why each key collection items' `data` lacks is withheld.
    items_withheld: Option<&'a BTreeMap<String, Withheld>>,
}

/// A page that shows an order Brrrty doesn't know. `why`: as [`brrrty_js::traps::unordered`] has it.
fn order_problem(why: &str) -> Problem {
    let what = if why.starts_with("reads ") {
        format!("this page {why}")
    } else {
        format!("this page lists the names in `collections`, {why}")
    };
    Problem::error(codes::DATA_UNSUPPORTED, what).with_help(
        "11ty's output here changes with the order its files load; Brrrty refuses the page rather than guess it. Read one collection by name (`collections.post`), which is sorted by date and the same every time.",
    )
}

/// The problem for a read of a config collection that failed.
fn broken_problem(what: String, problem: &Problem) -> Problem {
    Problem::error(
        codes::DATA_UNSUPPORTED,
        format!("{what}, which failed: {}", problem.message),
    )
    .with_help("Fix the problem reported for that collection in the config file.")
}

/// The problem for a read of a collection that holds `by`, a page Brrrty
/// left out: it can't date it, or it paginates a collection that failed.
fn poisoned_problem(what: String, by: &str) -> Problem {
    let by = by.strip_prefix("./").unwrap_or(by);
    Problem::error(
        codes::DATA_UNSUPPORTED,
        format!(
            "{what}, which holds {by}, a page Brrrty couldn't build, so it can't tell the order"
        ),
    )
    .with_help("Fix the problem reported for that page.")
}

/// The problem for a page that read collection data Brrrty can't give.
fn collections_problem(
    undefined: &BTreeSet<String>,
    state: CollectionsState<'_>,
) -> Option<Problem> {
    let gap = state.gap;
    use brrrty_js::traps::{ITEM_PREFIX, OPEN_PREFIX};
    let item = |k: &str| undefined.contains(&format!("{ITEM_PREFIX}{k}"));
    if item("templateContent") || item("content") {
        return Some(
            Problem::error(
                codes::CONTENT_UNAVAILABLE,
                "this page reads `templateContent` or `content` of a collection item Brrrty can't give it: in a permalink or computed value that is before 11ty renders any content, and in a template, an item a config function returned doesn't carry its content yet",
            )
            .with_help(
                "In a permalink or computed value, 11ty stops the whole build (\"Tried to use templateContent too early\"). For an item a JavaScript function returned, read the content from the collection item itself, not from the function's result.",
            ),
        );
    }
    if item("template") {
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                "this page reads `template` of a collection item, 11ty's internal template object",
            )
            .with_help("Brrrty supports `template.parsed` and `template.fileSlugStr` only; read the item's `data`, `url` or `inputPath` instead."),
        );
    }
    if item("rawInput") {
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                "this page reads `rawInput` of a JavaScript template's page, which in 11ty is the template's instance object, not text",
            )
            .with_help("Brrrty has no equivalent; read the page's data or `url`."),
        );
    }
    if item("collections") {
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                "this page reads `data.collections` of a collection item, which Brrrty doesn't build yet",
            )
            .with_help("Read `collections` directly instead."),
        );
    }
    if let Some(why) = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::traps::ORDER_PREFIX))
    {
        return Some(order_problem(why));
    }
    let empty = BTreeMap::new();
    let poisoned = state.poisoned.unwrap_or(&empty);
    let no_broken = BTreeMap::new();
    let broken = state.broken.unwrap_or(&no_broken);
    for name in undefined.iter().filter_map(|n| n.strip_prefix(OPEN_PREFIX)) {
        if name == "*" {
            if let Some((tag, by)) = poisoned.iter().next() {
                return Some(poisoned_problem(
                    format!("this page lists every collection, including `collections.{tag}`"),
                    by,
                ));
            }
            if let Some((tag, problem)) = broken.iter().next() {
                return Some(broken_problem(
                    format!("this page lists every collection, including `collections.{tag}`"),
                    problem,
                ));
            }
        } else if let Some(problem) = broken.get(name) {
            let problem = broken_problem(format!("this page reads `collections.{name}`"), problem);
            let mut tried = undefined.iter();
            return Some(
                match tried.find_map(|n| n.strip_prefix(any_order::TRIED_PREFIX)) {
                    Some(why) => problem.with_help(why),
                    None => problem,
                },
            );
        } else if let Some(by) = poisoned.get(name) {
            return Some(poisoned_problem(
                format!("this page reads `collections.{name}`"),
                by,
            ));
        }
    }
    // Without a config file, a name that isn't a collection is undefined,
    // as it is in 11ty.
    if let Some(name) = undefined
        .iter()
        .filter_map(|n| n.strip_prefix(OPEN_PREFIX))
        .filter(|n| !(state.rhai_config && *n == "*"))
        .find(|_| state.has_config)
    {
        let what = if name == "*" {
            "this page lists every collection".to_string()
        } else {
            format!("this page reads `collections.{name}`, which is not a tag collection")
        };
        let help = if state.rhai_config {
            format!(
                "If your 11ty config adds `{name}` with `addCollection`, port it to brrrty.config.rhai with `config.add_collection`."
            )
        } else {
            "Brrrty doesn't read your 11ty config; port it to brrrty.config.rhai, where `config.add_collection` adds a collection.".to_string()
        };
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                format!("{what}, and this site has an 11ty config file that may add collections"),
            )
            .with_help(help),
        );
    }
    if undefined.contains("collections") {
        return Some(match gap {
            Some(g) => {
                let p = Problem::error(
                    codes::DATA_UNSUPPORTED,
                    format!("this page uses `collections`, but {}", g.why),
                );
                if g.follows {
                    p.following("Fix the problems reported above.")
                } else if let Some(help) = g.help {
                    p.with_help(help)
                } else {
                    p
                }
            }
            None => Problem::error(
                codes::DATA_UNSUPPORTED,
                "a permalink, `pagination` or computed value reads `collections`, which Brrrty doesn't support there yet",
            )
            .with_help("Read `collections` in the page itself, or set the value in front matter. 11ty makes a computed value that names a collection (`collections.post`) once they are all there; it runs any other read (`collections[tag]`) before that, on the ones it has so far."),
        });
    }
    None
}

/// The problem for a page that read data Brrrty doesn't supply yet.
///
/// A function from JavaScript data that failed is only the answer when nothing else is: whatever
/// else the page couldn't read gave it `undefined`, and the function may have thrown on that,
/// where 11ty hands it the real value. So a new reason belongs in [`unread_data_problem`].
fn missing_data_problem(
    undefined: &BTreeSet<String>,
    withheld: &[(String, Withheld)],
    data_dir: &Path,
    state: CollectionsState<'_>,
) -> Option<Problem> {
    unread_data_problem(undefined, withheld, data_dir, state)
        .or_else(|| failed_function_problem(undefined))
}

/// The problem for a page that used a function from JavaScript data Brrrty couldn't call, or
/// that threw.
fn failed_function_problem(undefined: &BTreeSet<String>) -> Option<Problem> {
    let why = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::functions::FUNCTION_PREFIX))?;
    Some(
        Problem::error(codes::JS_DATA_FUNCTION, why.to_string()).with_help(
            "11ty runs this in its own JavaScript, where Brrrty can't follow it. Call the function with plain values, or move the call into the data file.",
        ),
    )
}

/// The problem for a page that read a value Brrrty couldn't give it: everything
/// [`missing_data_problem`] reports but a failed function.
fn unread_data_problem(
    undefined: &BTreeSet<String>,
    withheld: &[(String, Withheld)],
    data_dir: &Path,
    state: CollectionsState<'_>,
) -> Option<Problem> {
    // Without its collections a page hands a function `undefined` where 11ty hands it a list, so
    // what the function then does says nothing about 11ty (brrrty#1129).
    if state.gap.is_some()
        && undefined.contains("collections")
        && let Some(p) = collections_problem(undefined, state)
    {
        return Some(p);
    }
    if let Some(why) = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::functions::MAP_PREFIX))
    {
        return Some(
            Problem::error(codes::JS_DATA_VALUE, why.to_string()).with_help(
                "Brrrty can't follow a JavaScript Map through this filter. Convert it in the data file: `Object.fromEntries(map)` or `[...map]`.",
            ),
        );
    }
    // A `URL` from a JavaScript function used as more than printed text.
    if let Some(why) = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::functions::URL_PREFIX))
    {
        return Some(
            Problem::error(codes::JS_DATA_VALUE, why.to_string()).with_help(
                "A URL a filter returns can only be printed here. Return `url.href`, or the part you need (`url.pathname`), from the filter as text.",
            ),
        );
    }
    // An object with a `toString()` from JavaScript data used as more than printed text.
    if let Some(why) = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::functions::PRINTABLE_PREFIX))
    {
        return Some(
            Problem::error(codes::JS_DATA_VALUE, why.to_string()).with_help(
                "An object from JavaScript data with a `toString()` can only be printed here, as its text. Give the page a string from the data file (`String(object)`, or the part you need).",
            ),
        );
    }
    // A part of a JavaScript data file that can't cross, which the page used.
    if let Some(why) = undefined
        .iter()
        .find_map(|n| n.strip_prefix(brrrty_js::functions::REFUSED_PREFIX))
    {
        return Some(Problem::error(codes::JS_DATA_VALUE, why.to_string()).with_help(
            "Give the data file plain values there: objects, arrays, strings, numbers, booleans, null or Dates. Or read only the plain parts of the data in the page. For a luxon DateTime, use .toJSDate() or a formatted string.",
        ));
    }
    if let Some(p) = collections_problem(undefined, state) {
        return Some(p);
    }
    // Keys read through a collection item's `data`, which lacks them as
    // the page's own data does.
    let through_items: Vec<(String, Withheld)> = undefined
        .iter()
        .filter_map(|n| n.strip_prefix(traps::WITHHELD_PREFIX))
        // One the page lacks too is told of below. A name it only has no value for isn't.
        .filter(|k| !(undefined.contains(*k) && withheld.iter().any(|(w, _)| w == k)))
        .map(|k| {
            let why = withheld
                .iter()
                .find(|(w, _)| w == k)
                .map(|(_, w)| w.clone())
                .or_else(|| state.items_withheld.and_then(|m| m.get(k)).cloned())
                .unwrap_or(Withheld::Failed);
            // Shown as "`v` of another page's `data`".
            (format!("{k}` of another page's `data"), why)
        })
        .collect();
    let used: Vec<&(String, Withheld)> = withheld
        .iter()
        .filter(|(k, _)| undefined.contains(k.as_str()))
        .chain(through_items.iter())
        .collect();
    if used.is_empty() {
        return None;
    }
    let names = |list: &[&(String, Withheld)]| {
        list.iter()
            .map(|(k, _)| format!("`{k}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some((key, Withheld::JsValue { file, at, what })) = used
        .iter()
        .copied()
        .find(|(_, w)| matches!(w, Withheld::JsValue { .. }))
    {
        return Some(crate::data::value_problem(
            &format!("`{key}`"),
            file,
            at,
            what,
        ));
    }
    let mut files: Vec<&PathBuf> = Vec::new();
    for (_, w) in &used {
        if let Withheld::Js(f) = w
            && !files.contains(&f)
        {
            files.push(f);
        }
    }
    if let Some(first) = files.first() {
        let js: Vec<&(String, Withheld)> = used
            .iter()
            .copied()
            .filter(|(_, w)| matches!(w, Withheld::Js(_)))
            .collect();
        let list = files
            .iter()
            .map(|f| f.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let noun = if files.len() == 1 {
            "a JavaScript data file"
        } else {
            "JavaScript data files"
        };
        return Some(
            Problem::error(
                codes::DATA_JS_UNSUPPORTED,
                format!("this page uses {} from {list}, {noun}", names(&js)),
            )
            .with_help(js_help(first)),
        );
    }
    // Every other variant gets its own reason: none borrows another's.
    let mut failed: Vec<&(String, Withheld)> = Vec::new();
    let mut refused_late: Vec<&(String, Withheld)> = Vec::new();
    let mut ordered: Vec<&(String, Withheld)> = Vec::new();
    let mut added_to: Vec<&(String, Withheld)> = Vec::new();
    for entry in &used {
        match &entry.1 {
            Withheld::Failed => failed.push(entry),
            Withheld::AfterCollections => refused_late.push(entry),
            Withheld::NameOrder => ordered.push(entry),
            Withheld::PageOrder => added_to.push(entry),
            Withheld::Js(_)
            | Withheld::JsValue { .. }
            | Withheld::Callback(_)
            | Withheld::Computed(_)
            | Withheld::Counter(_) => {}
        }
    }
    if let Some((key, Withheld::Callback(why))) = used
        .iter()
        .copied()
        .find(|(_, w)| matches!(w, Withheld::Callback(_)))
    {
        // A key read through an item is named "`k` of another page's `data`" above.
        let key = key.split('`').next().unwrap_or(key);
        if why.contains(SETS_PAGES) {
            let what = format!("this page reads `{key}`, which a collection callback wrote: {why}");
            return Some(
                Problem::error(codes::DATA_UNSUPPORTED, what)
                    .with_help("Read the other page from the collection itself."),
            );
        }
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                format!("this page reads `{key}`, which a collection callback wrote before it failed, so Brrrty doesn't have what 11ty has there: {why}"),
            )
            .following("Fix the problem reported for that collection in the config file."),
        );
    }
    if let Some((key, why @ Withheld::Counter(_))) = used
        .iter()
        .copied()
        .find(|(_, w)| matches!(w, Withheld::Counter(_)))
    {
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                format!("this page {}", why.trap_reason(key)),
            )
            .with_help("11ty builds this page; Brrrty can't match it yet. Don't read the counter from `data` (count again where you need the number, with `forloop.index0` or `assign` and `plus`), or count with `assign` and `plus` in the page that counts."),
        );
    }
    if let Some((key, Withheld::Computed(why))) = used
        .iter()
        .copied()
        .find(|(_, w)| matches!(w, Withheld::Computed(_)))
    {
        let key = key.split('`').next().unwrap_or(key);
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                format!("this page reads `{key}`, which a computed function wrote onto a page before one was refused, so Brrrty doesn't have what 11ty has there: {why}"),
            )
            .following("Fix the problem reported for that computed function."),
        );
    }
    if failed.is_empty() && !added_to.is_empty() {
        return Some(Problem::error(
            codes::DATA_UNSUPPORTED,
            format!(
                "this page uses {} of a page that other pages' computed functions add to, in an order 11ty changes from build to build on this site",
                names(&added_to)
            ),
        ));
    }
    if failed.is_empty() && !ordered.is_empty() {
        return Some(Problem::error(
            codes::DATA_UNSUPPORTED,
            format!(
                "this page uses {} of a page made from the names in `collections`, whose order 11ty changes from build to build on this site",
                names(&ordered)
            ),
        ));
    }
    if failed.is_empty() {
        return Some(
            Problem::error(
                codes::DATA_UNSUPPORTED,
                format!(
                    "this page uses {}, which a computed function sets after the collections are built, for a page that was refused",
                    names(&refused_late)
                ),
            )
            .following("Fix the problems reported above."),
        );
    }
    Some(
        Problem::error(
            codes::DATA_UNSUPPORTED,
            format!(
                "this page uses {} from {}, which has a data file that failed to load",
                names(&failed),
                data_dir.display()
            ),
        )
        .following("Fix the data file errors reported above."),
    )
}

/// One problem per distinct layout or data file problem, saying how many
/// pages it stopped. `noun` names what the pages use.
fn shared_problems(found: Vec<Problem>, noun: &str) -> Vec<Problem> {
    let mut counted: Vec<(Problem, usize)> = Vec::new();
    for p in found {
        match counted.iter_mut().find(|(q, _)| *q == p) {
            Some((_, n)) => *n += 1,
            None => counted.push((p, 1)),
        }
    }
    counted
        .into_iter()
        .map(|(mut p, n)| {
            let pages = if n == 1 {
                format!("1 page uses this {noun} and was not written.")
            } else {
                format!("{n} pages use this {noun} and were not written.")
            };
            p.help = Some(match p.help.take() {
                Some(h) if h.ends_with('.') => format!("{h} {pages}"),
                Some(h) => format!("{h}. {pages}"),
                None => pages,
            });
            p
        })
        .collect()
}

/// Which reads of a collection's item show nothing else of the item.
struct PlainReads<'a> {
    collections: Option<&'a IndexMap<String, Value>>,
    /// 11ty's own items, by address.
    items: HashSet<usize>,
    /// The keys, of an item or of its `data`, that the config's functions wrote onto items.
    written: &'a BTreeSet<String>,
}

impl PlainReads<'_> {
    /// Whether `read` of an item of the collection `name` is a property, or a key of its `data`, that
    /// holds no list or object on any of the items, whoever gave it. An item the config made can
    /// have a getter there, and so can one that a function wrote the key onto.
    fn has(&self, name: &str, read: &[String]) -> bool {
        let (of_data, key) = match read {
            [data, key, ..] if data == "data" => (true, key),
            [key, ..] => match key.as_str() {
                "url" | "date" | "inputPath" | "outputPath" | "fileSlug" | "filePathStem" => {
                    (false, key)
                }
                // The item's data as a whole, or its content.
                _ => return false,
            },
            [] => return false,
        };
        // These hold items.
        if self.written.contains(key) || (of_data && (key == "collections" || key == "pagination"))
        {
            return false;
        }
        let plain = |v: &Value| {
            let Value::Object(item) = v else {
                return false;
            };
            let holder = if of_data {
                let Some(Value::Object(data)) = item.get("data") else {
                    return false;
                };
                data
            } else {
                item
            };
            self.items.contains(&traps::object_id(item)) && traps::is_plain(holder, key)
        };
        match self.collections.and_then(|c| c.get(name)) {
            Some(Value::Array(l)) => l.iter().all(plain),
            // value-wildcard-ok: 11ty's collections are lists.
            _ => false,
        }
    }
}

/// Whether a template that shows `path` (see `TextReads::shown`) may show the computed key `key`
/// (dotted): the path leads to it or into it, from the page's data or from the `data` of a
/// collection item. A read of a whole collection may: a function it is handed to sees its items'
/// data. How many items it has shows nothing of them, and neither does a plain read of an item.
fn may_show(path: &[String], key: &str, plain: &PlainReads<'_>) -> bool {
    let leads = |path: &[String]| path.iter().zip(key.split('.')).all(|(p, k)| p == k);
    let in_data =
        |path: &[String]| (0..path.len()).any(|i| path[i] == "data" && leads(&path[i + 1..]));
    if let [item, collection, read @ ..] = path
        && item == ITEM
    {
        return in_data(read) || !plain.has(collection, read);
    }
    let collection = path.first().is_some_and(|p| p == "collections")
        && !(path.len() == 3 && matches!(path[2].as_str(), "length" | "size"));
    collection || leads(path) || in_data(path)
}

/// The warning on a `{% highlight %}` at `line` of `template` whose code plugin 2.0's Liquid
/// tag leaves out, as it does in 11ty.
fn dropped_code_warning(
    langs: &Langs<'_>,
    prepared: &[Prepared],
    template: &str,
    line: usize,
) -> Problem {
    let name = Path::new(template);
    // A page's and a layout's lines count from their body.
    let (path, offset) = prepared
        .iter()
        .find_map(|p| {
            if p.source.shown == name {
                return Some((p.source.shown.clone(), p.source.body_line));
            }
            let l = p.layouts().iter().find(|l| l.shown == name)?;
            Some((l.shown.clone(), l.body_line))
        })
        .unwrap_or_else(|| {
            let shown = name
                .is_absolute()
                .then(|| langs.liquid_loader.shown(name))
                .flatten();
            (shown.unwrap_or_else(|| name.to_path_buf()), 0)
        });
    Problem::warning(
        codes::SYNTAX_HIGHLIGHT_EMPTY,
        "`{% highlight %}` writes an empty block, so the code in it isn't on the page",
    )
    .with_path(path)
    .at(line + offset, 1)
    .with_help(
        "11ty writes the same with this version of @11ty/eleventy-plugin-syntaxhighlight. Version 3.2.2 or later writes the code",
    )
}

/// Sort by path then code, and in strict mode keep only up to the first error.
fn finish(mut report: BuildReport, strict: bool, start: Instant) -> BuildReport {
    crate::trace::phase("build done");
    sort_problems(&mut report, strict);
    report.elapsed = start.elapsed();
    report
}

/// [`finish`]'s order, and in strict mode only up to the first error.
fn sort_problems(report: &mut BuildReport, strict: bool) {
    // A problem another causes comes after it, wherever their paths sort.
    report.problems.sort_by(|a, b| {
        a.follows
            .cmp(&b.follows)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.code.cmp(b.code))
            .then_with(|| a.message.cmp(&b.message))
    });
    if strict
        && let Some(i) = report
            .problems
            .iter()
            .position(|p| matches!(p.severity, Severity::Error))
    {
        report.problems.truncate(i + 1);
    }
}

/// Remove `<out>/.brrrty-serve`, and nothing else: only that exact name, only directly
/// inside the output folder. A symlink by that name is removed, never followed. A folder a
/// live `brrrty serve` holds is left alone, with a note.
fn remove_serve_staging(out: &Path) -> Option<Problem> {
    let staging = out.join(crate::options::SERVE_STAGING_DIR);
    let meta = fs::symlink_metadata(&staging).ok()?;
    if meta.is_dir()
        && let Some(pid) = crate::serve_lock::serve_lock_holder(&staging)
    {
        let by = if pid.is_empty() {
            String::new()
        } else {
            format!(" (process {pid})")
        };
        return Some(
            Problem::info(
                codes::SERVE_STAGING_IN_USE,
                format!(
                    "left {} alone: a running `brrrty serve`{by} is using it",
                    staging.display()
                ),
            )
            .with_help("it is removed when that session stops; don't deploy while it runs"),
        );
    }
    let removed = if meta.is_dir() {
        fs::remove_dir_all(&staging)
    } else {
        fs::remove_file(&staging)
    };
    let e = removed.err()?;
    Some(
        Problem::warning(
            codes::SERVE_STAGING_LEFT,
            format!(
                "could not remove {} that a stopped `brrrty serve` left in the output folder: {e}",
                staging.display()
            ),
        )
        .with_help("delete it by hand so it isn't deployed with the site"),
    )
}

/// Stack for each render thread. Deeply nested Markdown and Liquid recurse
/// deeply; the default 2 MiB is not enough for 10,000 nested blockquotes.
const RENDER_STACK: usize = 16 * 1024 * 1024;

/// How many pages are on their way for each render thread where their calls into Node may wait.
const WAITING: usize = 4;

/// Collect `pages`, whose calls into Node may wait, on more threads than the cores have work for.
/// 11ty has all of them on their way at once: with a thread for each core, few would wait at a time.
/// Where the pages must come one after another, or the threads can't start, the render threads do it.
fn collect_waiting<T: Send>(
    pages: impl ParallelIterator<Item = T>,
    calls: Option<Arc<JsCalls>>,
) -> Vec<T> {
    on_waiting_threads(calls, || pages.collect())
}

fn on_waiting_threads<T: Send>(calls: Option<Arc<JsCalls>>, run: impl FnOnce() -> T + Send) -> T {
    let threads = rayon::current_num_threads();
    let pool = (threads > 1).then(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads * WAITING)
            .stack_size(RENDER_STACK)
            .build()
    });
    let Some(Ok(pool)) = pool else {
        return run();
    };
    pool.broadcast(|_| JsCalls::install_here(calls.clone()));
    let out = pool.install(run);
    // The threads end by themselves, some time later: none may still hold the runtime then.
    pool.broadcast(|_| JsCalls::install_here(None));
    out
}

/// [`collect_waiting`] of `run` over the pages `first` and `rest`, each with its place in what comes
/// back. `rest` starts once every page of `first` has called what `run` is given, or is done.
/// Nothing blocks until then: a thread that did could hold up the very page it waits for.
fn collect_first<U: Send>(
    first: Vec<(usize, usize)>,
    rest: Vec<(usize, usize)>,
    calls: Option<Arc<JsCalls>>,
    run: impl Fn(usize, &dyn Fn()) -> U + Sync,
) -> Vec<U> {
    let left = std::sync::atomic::AtomicUsize::new(first.len());
    let out = Mutex::new(Vec::with_capacity(first.len() + rest.len()));
    let (left, out, rest, run) = (&left, &out, &rest, &run);
    on_waiting_threads(calls, || {
        rayon::scope_fifo(|s| {
            for (at, page) in first {
                s.spawn_fifo(move |s| {
                    let told = std::cell::Cell::new(false);
                    let passed = || {
                        if told.replace(true)
                            || left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) != 1
                        {
                            return;
                        }
                        for &(at, page) in rest {
                            s.spawn_fifo(move |_| {
                                let made = run(page, &|| ());
                                lock(out).push((at, made));
                            });
                        }
                    };
                    let made = run(page, &passed);
                    passed();
                    lock(out).push((at, made));
                });
            }
        });
    });
    let mut out = std::mem::take(&mut *lock(out));
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, made)| made).collect()
}

/// Build the site described by `opts`.
/// The local time zone can't be used: `TZ` names no zone in the bundled
/// tz data, or `/etc/localtime` can't be read as one.
/// The first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is set (an empty value counts)
/// and doesn't make Node's default locale exactly `en-US`, by
/// [`brrrty_js::locale::default_locale_check`]: `(name, value)`. Every set one is
/// checked, not only the first: which one wins differs between platforms (on macOS,
/// `LC_ALL=C LANG=fr_FR.UTF-8` gives `und-FR`). `LC_TIME` and `LANGUAGE` don't set
/// Node's default locale.
pub fn locale_mismatch(get: impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| {
        let v = get(k)?;
        brrrty_js::locale::default_locale_check(Some((k, &v)))
            .is_err()
            .then(|| (k.to_string(), v))
    })
}

/// How 11ty formats a date with `%x` (`toLocaleDateString()`) in the locale `value`,
/// when Node has been checked for it: 15 March 2024.
fn locale_sample(value: &str) -> Option<&'static str> {
    if value.is_empty() {
        return Some("M03 for %B, as Node reads an empty value as `und`");
    }
    let base = value.split(['.', '@']).next().unwrap_or_default();
    match base {
        "en_GB" | "en_AU" => Some("15/03/2024"),
        "en_CA" => Some("2024-03-15"),
        "en_IN" | "en_IE" => Some("15/3/2024"),
        "de_DE" => Some("15.3.2024"),
        "fr_FR" => Some("15/03/2024"),
        _ => None,
    }
}

/// What a message says about the locale `name=value`.
pub fn locale_message(name: &str, value: &str) -> String {
    let tag = value
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .replace('_', "-");
    let shown = if value.is_empty() {
        format!("{name} is set but empty, so")
    } else {
        format!("{name}={value}, so")
    };
    match locale_sample(value) {
        Some(s) if value.is_empty() => format!(
            "{shown} 11ty formats dates for the locale `und` ({s}); Brrrty uses en-US (March, 3/15/2024)"
        ),
        Some(s) => format!(
            "{shown} 11ty formats dates like %x in {tag} ({s}); Brrrty uses en-US (3/15/2024)"
        ),
        None => format!(
            "{shown} 11ty formats dates like %c, %x and %X in {tag}; Brrrty uses en-US (3/15/2024)"
        ),
    }
}

/// The warning when 11ty, run in this environment, would format dates in a locale
/// other than en-US.
fn locale_problem() -> Option<Problem> {
    let (name, value) = locale_mismatch(|k| std::env::var(k).ok())?;
    Some(
        Problem::warning(
            codes::LOCALE_DIFFERS,
            format!("In this environment, {}", locale_message(&name, &value)),
        )
        .with_help(
            "Liquid's %c, %x and %X, and toLocaleString(), format with Node's default locale, so a page that uses them differs from 11ty's run in this environment. Build with LANG=en_US.UTF-8 (and LC_ALL, LC_MESSAGES unset or the same) to compare with 11ty.",
        ),
    )
}

pub fn tz_problem(message: String) -> Problem {
    Problem::error(codes::TZ_INVALID, message).with_help(
        "set TZ to a zone name such as America/Chicago, the zone your 11ty builds run in",
    )
}

pub fn build(opts: &BuildOptions, markdown: &dyn MarkdownRenderer) -> BuildReport {
    build_with(opts, markdown, Mode::default())
}

/// [`build`], for a process that ends after it. The pages' data isn't freed: with a large computed
/// value on every page that takes over a second, and the end of the process does it at once.
pub fn build_last(opts: &BuildOptions, markdown: &dyn MarkdownRenderer) -> BuildReport {
    let mode = Mode {
        last: true,
        ..Mode::default()
    };
    build_with(opts, markdown, mode)
}

/// Build the site described by `opts` the way `brrrty doctor` looks at it:
/// the report is what [`build`] reports, plus a [`crate::Survey`] of every
/// refusal per template, including the ones a plain build stops before
/// reaching. With `dry_run`, nothing is written: no pages, no passthrough
/// copies, and nothing is removed from the output folder.
pub fn survey(opts: &BuildOptions, markdown: &dyn MarkdownRenderer, dry_run: bool) -> BuildReport {
    build_with(
        opts,
        markdown,
        Mode {
            survey: true,
            dry_run,
            last: false,
        },
    )
}

/// Held for a whole build: what a build notes as it goes (see [`brrrty_js::traps`]) is kept for
/// the process, so two at once would read each other's.
static ONE_BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn build_with(opts: &BuildOptions, markdown: &dyn MarkdownRenderer, mode: Mode) -> BuildReport {
    // A build that panicked leaves nothing the next one doesn't clear.
    let _one = ONE_BUILD.lock().unwrap_or_else(|e| e.into_inner());
    let start = Instant::now();
    match rayon::ThreadPoolBuilder::new()
        .stack_size(RENDER_STACK)
        .build()
    {
        Ok(pool) => {
            let mut report = pool.install(|| build_in_pool(opts, markdown, start, mode));
            report.reads = opts.config.reads.paths();
            // Warnings the config's scripts raised while pages rendered.
            let late = opts.config.late_problems.all();
            if !late.is_empty() {
                report.problems.extend(late);
                sort_problems(&mut report, opts.strict);
            }
            report
        }
        Err(e) => {
            let report = BuildReport {
                written: 0,
                copied: 0,
                unchanged: 0,
                problems: vec![Problem::error(
                    codes::BUILD_THREADS_FAILED,
                    format!("cannot start the render threads: {e}"),
                )],
                elapsed: Duration::ZERO,
                pages: Vec::new(),
                passthrough: Vec::new(),
                bundle_files: Vec::new(),
                complete: false,
                refused: Vec::new(),
                survey: None,
                reads: Vec::new(),
                js_files: Vec::new(),
                js_loaded: None,
            };
            finish(report, opts.strict, start)
        }
    }
}

/// The reruns the JavaScript runtime may ask for: the walk, the walk with one wrapper of each list
/// for every render, the serial one, the one with the order check that was left out (see
/// [`brrrty_js::order_check`]), the one that follows what tags write (see [`brrrty_js::follow`]),
/// the one that refuses late reads (see [`brrrty_js::order_check::refuse_late_reads`]), and a spare.
const MAX_RERUNS: u32 = 7;

/// [`build_once`] until no page meets a language that changes a grammar
/// the build didn't know would change. Each pass knows of more changed
/// grammars, and there are finitely many, so this ends.
fn build_in_pool(
    opts: &BuildOptions,
    markdown: &dyn MarkdownRenderer,
    start: Instant,
    mode: Mode,
) -> BuildReport {
    let mut found = Vec::new();
    let mut counted = Counted::new();
    // Set when the JavaScript runtime asks for the build to be run again:
    // it took a shortcut it can't stand behind for this site (see
    // `RuntimeFailure::again`), and the next one it starts here won't.
    let rerun = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Each kind of rerun happens once, in any order (see `MAX_RERUNS`).
    let mut reruns = 0;
    let files = RerunFiles(opts.root_dir().ok());
    // Whether this run could begin: a later one starts with the config loaded again.
    let mut begun = Ok(());
    let stopped = &opts.config.js_stopped;
    stopped.begin();
    loop {
        let mut again = Vec::new();
        let mut learns = false;
        // A build the replay check found order-dependent runs again with
        // one render thread, so the pages' calls come in 11ty's order.
        let serial = opts
            .root_dir()
            .is_ok_and(|root| brrrty_js::serial::requested(&root));
        #[allow(deprecated)] // `breadth_first` is what keeps spawned pages in order
        let report = if serial {
            match rayon::ThreadPoolBuilder::new()
                .num_threads(1)
                .breadth_first() // spawned pages run in order, as 11ty renders them
                .stack_size(RENDER_STACK)
                .build()
            {
                Ok(pool) => pool.install(|| {
                    build_once(
                        opts,
                        markdown,
                        start,
                        mode,
                        &found,
                        &mut again,
                        (&rerun, &begun, &mut learns, &mut counted),
                    )
                }),
                Err(_) => build_once(
                    opts,
                    markdown,
                    start,
                    mode,
                    &found,
                    &mut again,
                    (&rerun, &begun, &mut learns, &mut counted),
                ),
            }
        } else {
            build_once(
                opts,
                markdown,
                start,
                mode,
                &found,
                &mut again,
                (&rerun, &begun, &mut learns, &mut counted),
            )
        };
        // Not one of the reruns below: it ends by itself (see `StoppedCallbacks::start_over`, and
        // `counted`, which grows each time, by names the templates have).
        if learns {
            crate::trace::note(|| {
                "the build is made again: a collection callback that Brrrty stops may write onto pages, or a counter in a page's data may have been read"
                    .into()
            });
            begun = files.again(opts);
            continue;
        }
        if reruns < MAX_RERUNS && rerun.swap(false, std::sync::atomic::Ordering::SeqCst) {
            reruns += 1;
            begun = files.again(opts);
            continue;
        }
        if rerun.load(std::sync::atomic::Ordering::SeqCst) {
            // No rerun left: the next build must not start serial.
            if let Ok(root) = opts.root_dir() {
                brrrty_js::serial::clear(&root);
            }
        }
        if again.is_empty() {
            // With the check it may pass: a function may count on what a call in the check left, and
            // pages that are rendered one at a time from the start may be refused where they
            // aren't side by side.
            if report.has_errors()
                && reruns < MAX_RERUNS
                && files
                    .0
                    .as_deref()
                    .is_some_and(brrrty_js::order_check::failed)
            {
                let first = report
                    .problems
                    .iter()
                    .find(|p| matches!(p.severity, Severity::Error));
                crate::trace::note(|| {
                    let why = first.map_or_else(String::new, ToString::to_string);
                    format!("the build is made again with the order check: it failed: {why}")
                });
                reruns += 1;
                begun = files.again(opts);
                continue;
            }
            return report;
        }
        crate::trace::note(|| {
            "the build is made again: a page met a language that changes a grammar".into()
        });
        found.extend(again);
        begun = files.again(opts);
    }
}

/// The build's files (see [`brrrty_js::rerun`]), from its first run to its last.
struct RerunFiles(Option<PathBuf>);

impl RerunFiles {
    /// Begin the next run as the first one began: from the project's files as they were, and
    /// then with the config loaded, which may write pages, data and more. The two are one step, so
    /// that nothing of the build can read the project's files in between. The new worker waits
    /// in the config's slot, where the first run's did, for the handlers and the pages.
    fn again(&self, opts: &BuildOptions) -> Result<(), String> {
        if let Some(root) = &self.0 {
            brrrty_js::rerun::again(root);
        }
        let (Some(started), Some(starter)) = (&opts.config.js_started, &opts.js.start) else {
            return Ok(());
        };
        let slot = || started.0.lock().unwrap_or_else(|e| e.into_inner());
        // A worker the last run left there loaded the config before the files were moved. The
        // starter takes from the slot itself: don't hold the lock across it.
        drop(slot().take());
        let runtime = starter(opts.run_mode)?;
        *slot() = Some(runtime);
        Ok(())
    }
}

impl Drop for RerunFiles {
    fn drop(&mut self) {
        if let Some(root) = &self.0 {
            brrrty_js::rerun::end(root);
        }
    }
}

/// Builds with the plugin refusing what `found` changes, besides what the
/// scan finds. When rendering meets a language that changes grammars and
/// neither knew of, nothing is written: `again` gets the languages, and
/// the build has to be redone with them.
fn build_once(
    opts: &BuildOptions,
    markdown: &dyn MarkdownRenderer,
    start: Instant,
    mode: Mode,
    found: &[crate::plugins::syntaxhighlight::scan::Found],
    again: &mut Vec<crate::plugins::syntaxhighlight::scan::Found>,
    // The runtime's ask for another pass, whether this pass could begin, and what is set when it was
    // only for what the config's collection callbacks write, or for what is added to the last.
    (rerun, begun, learns, counted): (
        &Arc<std::sync::atomic::AtomicBool>,
        &Result<(), String>,
        &mut bool,
        &mut Counted,
    ),
) -> BuildReport {
    brrrty_js::traps::clear_shared_writes();
    brrrty_js::functions::take_yaml_apart();
    brrrty_js::traps::follow_item_keys(opts.config.js_liquid.is_some());
    let mut report = BuildReport {
        written: 0,
        copied: 0,
        unchanged: 0,
        problems: Vec::new(),
        elapsed: Duration::ZERO,
        pages: Vec::new(),
        passthrough: Vec::new(),
        bundle_files: Vec::new(),
        complete: false,
        refused: Vec::new(),
        survey: None,
        reads: Vec::new(),
        js_files: Vec::new(),
        js_loaded: None,
    };
    let strict = opts.strict;
    let log_owned = mode.survey.then(Log::default);
    let log = log_owned.as_ref();
    let has_error = |r: &BuildReport| r.has_errors();

    if let Err(p) = opts.validate() {
        report.problems.push(p);
        return finish(report, strict, start);
    }
    if let Err(message) = brrrty_js::clock::source_date_epoch() {
        report.problems.push(
            Problem::error(codes::SOURCE_DATE_EPOCH_INVALID, message)
                .with_help("set it to whole seconds since 1970, or unset it to use the clock"),
        );
        return finish(report, strict, start);
    }
    if let Err(message) = brrrty_js::tz::check_local() {
        report.problems.push(tz_problem(message));
        return finish(report, strict, start);
    }
    report.problems.extend(locale_problem());
    report.problems.extend(opts.config.problems.iter().cloned());
    // `brrrty init` left parts of the 11ty config unported: any page could differ from
    // 11ty's, so every page is refused once rendered (to find its other problems too).
    let unported = opts.config.unported.as_ref();
    report.problems.extend(unported.cloned());
    // A config file may add collections. Brrrty's own config can't yet, and
    // when there is one, 11ty's config is not read, so it isn't reported.
    let mut has_config = opts.config.file.is_some();
    if let Ok(root) = opts.root_dir() {
        for name in [
            "eleventy.config.js",
            "eleventy.config.cjs",
            "eleventy.config.mjs",
            ".eleventy.js",
        ] {
            if root.join(name).is_file() {
                has_config = true;
                if opts.config.file.is_some() {
                    continue;
                }
                report.problems.push(
                    Problem::warning(
                        codes::ELEVENTY_CONFIG_IGNORED,
                        "Brrrty doesn't read your 11ty config yet",
                    )
                    .with_path(name)
                    .with_help(
                        "Pass your input folder and passthrough paths as flags, like --input src --passthrough src/images.",
                    ),
                );
            }
        }
    }
    let (root, input, out) = match (opts.root_dir(), opts.input_dir(), opts.write_dir()) {
        (Ok(r), Ok(i), Ok(o)) => (r, i, o),
        (Err(p), _, _) | (_, Err(p), _) | (_, _, Err(p)) => {
            report.problems.push(p);
            return finish(report, strict, start);
        }
    };
    // 11ty before 3.0.0 keeps the blanks before a line break in a quoted YAML scalar.
    let fm_delimiters = crate::options::FrontMatterDelimiters {
        keep_fold_blanks: brrrty_js::eleventy_version(&root).major() < 3,
        ..opts.config.front_matter_delimiters.clone()
    };
    // A plain build owns the whole output folder, so a serve session's staging folder left
    // there (by a session that was killed) goes. A serve build writes elsewhere and leaves it.
    if opts.write_to.is_none()
        && !mode.dry_run
        && let Some(p) = remove_serve_staging(&out)
    {
        report.problems.push(p);
    }
    // Pages are tracked relative to the input folder; problems report them relative to the
    // root, through the input folder as spelled (11ty finds path dates in that spelling too).
    let input_rel = match opts.input_rel() {
        Ok(r) => r,
        Err(p) => {
            report.problems.push(p);
            return finish(report, strict, start);
        }
    };

    // The config's `beforeBuild` and `eleventy.before` handlers run before 11ty reads the
    // templates (Eleventy.js emits them before `writer.write()` globs the input folder), so
    // what they write into the input folder is built. A survey or dry run writes nothing, so
    // it runs none.
    // One decision for both the before and the after events: with handlers registered and
    // pages to write, they run, or the build is refused by name. A dry run or a survey (which
    // write nothing) runs none of the site's handlers. It renders the pages though, so it runs
    // what a plugin's handler only loads for that (`beforeSurvey`, see the worker's `on`).
    let writes = !mode.dry_run && !mode.survey;
    let events = match &opts.config.js_events {
        None => None,
        Some(e) => match &opts.config.js_started {
            Some(started) if opts.js.mode == crate::options::JsData::Node => Some((e, started)),
            _ if !writes => None,
            _ => {
                report.problems.push(
                    Problem::error(
                        codes::CONFIG_ERROR,
                        "the config registers eleventy.before / eleventy.after handlers (`eleventyConfig.on`), which need JavaScript to run, and JavaScript data is off",
                    )
                    .with_help("Run with `--js-data node` (or `config.set_js_data(\"node\")`). Nothing was written."),
                );
                return finish(report, strict, start);
            }
        },
    };
    if let Err(why) = begun {
        report.problems.push(
            Problem::error(codes::CONFIG_ERROR, why.clone()).with_help("Nothing was written."),
        );
        return finish(report, strict, start);
    }
    let before: &[&str] = if writes {
        &["beforeBuild", "eleventy.before"]
    } else {
        &["beforeSurvey"]
    };
    // The events with handlers that a survey didn't run, for doctor to name.
    let mut unrun_handlers = None;
    if let Some((e, started)) = events {
        match (e.run)(before, None, Some(started)) {
            Ok(unrun) => unrun_handlers = unrun.filter(|_| !writes),
            Err(why) => {
                report.problems.push(
                    Problem::error(codes::CONFIG_ERROR, why).with_help("Nothing was written."),
                );
                return finish(report, strict, start);
            }
        }
    }
    let events = events.filter(|_| writes).map(|(e, _)| e);

    let mut discovery = match discover(opts) {
        Ok(d) => d,
        Err(p) => {
            report.problems.push(p);
            return finish(report, strict, start);
        }
    };
    report.problems.extend(discovery.warnings.iter().cloned());
    // JavaScript templates run in Node when JavaScript is on; otherwise each
    // is refused, naming the switch.
    let js_wanted = opts.js.mode == crate::options::JsData::Node;
    if !js_wanted {
        refuse_javascript(&discovery.unsupported, &input_rel, log, &mut report);
    }
    // 11ty skips these silently unless a plugin adds them; say so once per extension.
    let mut by_ext: std::collections::BTreeMap<String, Vec<&PathBuf>> = Default::default();
    for path in &discovery.plugin_only {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if let Some(ext) = PLUGIN_ONLY_EXTS.iter().find(|x| name.ends_with(*x)) {
            by_ext.entry((*ext).to_string()).or_default().push(path);
        }
    }
    for (ext, paths) in by_ext {
        report.problems.push(
            Problem::warning(
                codes::TEMPLATE_PLUGIN_ONLY,
                format!(
                    "{} `{ext}` {} skipped: in 11ty these are templates only when a plugin adds them",
                    paths.len(),
                    if paths.len() == 1 { "file" } else { "files" }
                ),
            )
            .with_path(input_rel.join(paths[0])),
        );
    }
    if strict && has_error(&report) {
        return finish(report, strict, start);
    }

    let mut engine = Engine::new(EngineOptions {
        strict_filters: true,
        timezone: Tz::Local,
    });
    engine.set_timezone_offset(opts.config.liquid_timezone_offset);
    engine.set_js_truthy(brrrty_js::eleventy_version(&root).liquid_uses_js_truthiness());
    engine.set_eleventy_globals(brrrty_js::eleventy_version(&root).liquid_gives_globals());
    engine.set_exp_truthiness(brrrty_js::liquidjs_exp_truthiness(&root));
    engine.set_truncation(brrrty_js::liquidjs_truncation(&root));
    engine.set_sizing(brrrty_js::liquidjs_sizing(&root));
    engine.set_default_zone(
        opts.config
            .date_time_zone
            .as_deref()
            .and_then(|name| brrrty_js::tz::Zone::named(name).map(|z| (name.to_string(), z))),
    );
    engine.set_first_last_need_an_array(brrrty_js::liquidjs_first_last_need_an_array(&root));
    engine.register_eleventy_filters_with(opts.config.path_prefix.as_deref());
    for s in &opts.config.js_liquid_shortcodes {
        engine.register_shortcode(&s.name, s.paired, s.run.clone());
    }
    let bundles = (!opts.config.js_bundles.is_empty())
        .then(|| crate::plugins::bundle::Bundles::new(&opts.config.js_bundles));
    if let Some(b) = &bundles {
        b.set_output(out.clone(), !mode.dry_run);
    }
    if let Some(b) = &bundles {
        b.register_liquid(&mut engine);
    }
    // 11ty's own `inputPathToUrl` filter needs the content map, built once the pages' URLs are.
    // Registered first: the config's filter of the same name replaces it, as in 11ty.
    let shared_map: crate::plugins::input_path_to_url::Shared = Default::default();
    engine.register_args_filter(
        "inputPathToUrl",
        crate::plugins::input_path_to_url::filter(shared_map.clone()),
    );
    // 11ty's own `renderTransforms` filter runs the site's transforms on any string; the build
    // opens the hook once the transforms can run.
    let transforms_hook = crate::plugins::render_transforms::Hook::default();
    let transforms_filter = || crate::plugins::render_transforms::filter(transforms_hook.clone());
    engine.register_args_filter("renderTransforms", transforms_filter());
    for (name, f) in crate::plugins::collection_item::filters() {
        engine.register_args_filter(name, f);
    }
    let i18n_map: crate::plugins::i18n::Shared = Default::default();
    for (name, f) in i18n_filters(opts.config.i18n.as_ref(), &i18n_map) {
        engine.register_args_filter(&name, f);
    }
    // 11ty's `RenderPlugin`, for Liquid here and Nunjucks below. Its tags reach the engines
    // through `render_hook`, opened once the pipeline exists. Before the config's filters: one
    // of them is here only when it was added after the plugin's of the same name, and replaces it.
    let render_hook = crate::plugins::render::Hook::default();
    if opts.config.render_plugin {
        crate::plugins::render::register_liquid(&mut engine, &render_hook);
    }
    for f in &opts.config.js_filters {
        if f.engine != crate::options::FilterEngine::Nunjucks {
            engine.register_args_filter(&f.name, f.run.clone());
        }
    }
    for f in &opts.config.filters {
        engine.register_args_filter(&f.name, f.run.clone());
    }
    // The syntax highlighting plugin, refusing the grammars a language some
    // file names could change for the pages 11ty renders after it.
    let highlight = opts.config.syntax_highlight.as_ref().map(|p| {
        let mut all = crate::plugins::syntaxhighlight::scan::scan(
            &input,
            &input_rel,
            &out,
            crate::plugins::syntaxhighlight::scan::Context {
                grammars: p.options.grammars,
                diff_plugin: p.options.diff_plugin,
                engines: opts.config.template_engines,
                liquid_tag: p.options.has_format("liquid"),
                nunjucks_tag: p.options.has_format("njk"),
                trim_blocks: opts.config.nunjucks_lex.trim_blocks,
                global_data: &opts.config.global_data,
                includes: Path::new(opts.config.includes_dir()),
                layouts: Path::new(opts.config.layouts_dir()),
                data: Path::new(opts.config.data_dir()),
                yaml_engine: opts.config.front_matter_yaml_js,
                delimiters: &fm_delimiters,
            },
        );
        all.extend(found.iter().cloned());
        p.with_mutations(&all)
    });
    // The templates and lines of the `{% highlight %}` tags whose code was left out.
    let dropped_code: Arc<Mutex<BTreeSet<(String, usize)>>> = Arc::default();
    // `{% highlight %}`, from the syntax highlighting plugin.
    // A paired `highlight` shortcode of the site's own replaces the plugin's tag, as the later
    // registration does in 11ty: it gets the evaluated language, and the fence it returns is
    // what the Markdown highlighter then highlights.
    let user_highlight = opts
        .config
        .js_liquid_shortcodes
        .iter()
        .any(|s| s.paired && s.name == "highlight");
    if let Some(plugin) = &highlight
        && plugin.options.has_format("liquid")
        && !user_highlight
    {
        let plugin = Arc::new(plugin.clone());
        let dropped_code = dropped_code.clone();
        engine.register_raw_block(
            "highlight",
            Arc::new(move |at, args: &str, body: &str| {
                use brrrty_liquid::{ErrorKind, TagError};
                if plugin.liquid_tag_drops(body) {
                    lock(&dropped_code).insert((at.template.to_string(), at.line));
                }
                plugin.liquid_tag(args, body).map_err(|e| {
                    let (code, message, help) = e.parts("this `{% highlight %}`");
                    TagError {
                        kind: if code == codes::SYNTAX_HIGHLIGHT_UNSUPPORTED {
                            ErrorKind::Unsupported
                        } else {
                            ErrorKind::TagFailed
                        },
                        message,
                        help: Some(help.to_string()),
                    }
                })
            }),
        );
    }
    // 11ty runs a config's plugins after the config, so a plugin's filters
    // win over the config's own of the same name.
    let rss = opts.config.rss_filters || !opts.config.feeds.is_empty();
    if rss {
        for (name, f) in crate::plugins::rss::universal_filters() {
            if !opts.config.replaced_filters.liquid.contains(name) {
                engine.register_args_filter(name, f);
            }
        }
    }
    if let Some(plugin) = opts.config.html_base.filter(|_| !rss) {
        for (name, f) in crate::plugins::rss::html_base_filters(
            plugin,
            opts.config.path_prefix.as_deref().unwrap_or("/"),
        ) {
            if !opts.config.replaced_filters.liquid.contains(name) {
                engine.register_args_filter(name, f);
            }
        }
    }
    // 11ty gives Nunjucks the same filters, and the RSS plugin's
    // Nunjucks-only ones.
    let mut nunjucks = brrrty_nunjucks::Engine::new(NunjucksOptions {
        timezone: Tz::Local,
        autoescape: opts.config.nunjucks_autoescape.unwrap_or(true),
        lex: opts.config.nunjucks_lex,
    });
    nunjucks.enable_set_async();
    let root = opts.root_dir().unwrap_or_else(|_| opts.root.clone());
    nunjucks.set_escape_backslash(brrrty_js::nunjucks_escapes_backslash(&root));
    nunjucks.set_waits_everywhere(brrrty_js::eleventy_version(&root).nunjucks_waits_everywhere());
    if opts.config.render_plugin {
        crate::plugins::render::register_nunjucks(&mut nunjucks, &render_hook);
    }
    // Registered first: a later filter of the same name replaces it, as in 11ty.
    nunjucks.register_filter(
        "inputPathToUrl",
        crate::filters::shared(
            "inputPathToUrl",
            crate::plugins::input_path_to_url::filter(shared_map.clone()),
            false,
        ),
    );
    nunjucks.register_filter(
        "renderTransforms",
        crate::filters::shared("renderTransforms", transforms_filter(), false),
    );
    nunjucks.mark_async_filter("renderTransforms");
    for (name, f) in crate::plugins::collection_item::filters() {
        nunjucks.register_filter(name, crate::filters::shared(name, f, false));
    }
    for (name, f) in i18n_filters(opts.config.i18n.as_ref(), &i18n_map) {
        nunjucks.register_filter(&name, crate::filters::shared(&name, f, false));
        // They read the content map, which is made before any page renders.
        nunjucks.mark_steady_filter(&name);
    }
    crate::filters::register_nunjucks_filters(
        &mut nunjucks,
        &opts.config.js_filters,
        &opts.config.filters,
        rss.then_some(opts.config.rss_version),
        opts.config.html_base,
        opts.config.path_prefix.as_deref(),
        &opts.config.replaced_filters.nunjucks,
    );
    if let Some(b) = &bundles {
        b.register(&mut nunjucks);
    }
    // The syntax highlighting plugin's paired `highlight` shortcode, which a shortcode of the
    // site's own of that name replaces (registered below).
    if let Some(plugin) = &highlight
        && plugin.options.has_format("njk")
    {
        let plugin = Arc::new(plugin.clone());
        nunjucks.register_shortcode(
            "highlight",
            true,
            Arc::new(move |body, args, _env| {
                use crate::plugins::syntaxhighlight::Error;
                let body = body.to_js_string().to_string();
                plugin
                    .nunjucks_tag(args, &body)
                    .map(|html| brrrty_js::Value::String(html.into()))
                    .map_err(|e| {
                        let prefix = match e {
                            Error::Unsupported(_) => brrrty_nunjucks::HIGHLIGHT_UNSUPPORTED_PREFIX,
                            Error::Thrown(_) => brrrty_nunjucks::HIGHLIGHT_FAILED_PREFIX,
                        };
                        format!("{prefix}{}", e.parts("this `{% highlight %}`").1)
                    })
            }),
        );
    }
    crate::filters::register_nunjucks_shortcodes(&mut nunjucks, &opts.config.js_shortcodes);
    for (name, value) in &opts.config.nunjucks_globals {
        nunjucks.add_global(name, value.clone());
    }
    let includes_rel = opts.config.includes_dir();
    let includes = input.join(includes_rel);
    let includes = includes.canonicalize().unwrap_or(includes);
    let texts: crate::texts::Texts = matches!(opts.js.node, Some(Ok(_))).then(Default::default);
    let loader = FsLoader::new(
        includes.clone(),
        input_rel.join(includes_rel),
        input.clone(),
        input_rel.clone(),
    )
    .in_project(root.clone())
    .noting(texts.clone());
    let nunjucks_loader = FsLoader::nunjucks(includes, input_rel.join(includes_rel), root.clone())
        .noting(texts.clone());
    let mut webc_components = brrrty_webc::Components::new();
    if let Some(dir) = opts.config.webc_components_dir(&root)
        && dir.is_dir()
        && let Err(e) = webc_components.add_dir(&dir)
    {
        report.problems.push(
            Problem::error(
                crate::problem::codes::WEBC_RENDER,
                format!("could not read the WebC components folder: {e}"),
            )
            .with_path(crate::options::root_relative(&root, &dir)),
        );
    }
    let webc = brrrty_webc::Webc::new(root.clone(), webc_components);
    let webc_runtime_help = match (&opts.js.mode, &opts.js.node) {
        (crate::options::JsData::Node, Some(Err(m))) => format!(
            "JavaScript data is on, but it can't run: {}. Install Node 18 or later, or set BRRRTY_NODE to its path.",
            m.message
        ),
        _ => "Turn on JavaScript data with `--js-data node`, or `config.set_js_data(\"node\")` in brrrty.config.rhai, or add a JS config.".to_string(),
    };
    // What LiquidJS gets from Brrrty when it renders a template with a custom tag, in Node.
    let js_liquid = opts.config.js_liquid.as_ref().map(|js| {
        let own_highlight = highlight
            .as_ref()
            .is_some_and(|p| p.options.has_format("liquid"))
            && !user_highlight;
        let host = liquid_host(&opts.config, rss, bundles.as_deref(), own_highlight);
        crate::templates::LiquidInNode::new(js, host)
    });
    let langs = Langs {
        texts: texts.clone(),
        js_liquid,
        webc_runtime_help,
        bundles: bundles.as_deref(),
        webc: &webc,
        liquid: &engine,
        liquid_loader: &loader,
        nunjucks: &nunjucks,
        nunjucks_loader: &nunjucks_loader,
        js_njk: opts.config.js_njk.as_ref(),
    };
    let template_engines = opts.config.template_engines;
    // A feed's entries go through the same transforms as a written page (`renderTransforms`).
    // They can be slow (a plugin that encodes images), so a draft goes without: nothing of it is
    // kept.
    let entry_fn = |html: &str, page: &Value, base: &Value| -> Result<String, FeedError> {
        if brrrty_js::traps::is_draft() {
            return Ok(html.to_string());
        }
        let out = match page.get("outputPath") {
            Value::String(s) => s.to_string(),
            v if !v.js_truthy() => String::new(),
            v => v.to_js_string(),
        };
        let extension = out.rsplit('.').next().unwrap_or("").to_string();
        let map = opts
            .config
            .input_path_to_url
            .then(|| shared_map.get())
            .flatten();
        run_transforms(
            &opts.config,
            bundles.as_deref(),
            map,
            html.to_string(),
            &TransformPage {
                page,
                output_path: page.get("outputPath"),
                base_href: base.clone(),
            },
            &extension,
        )
        .map_err(|f| {
            if f.code == codes::FEED_UNSUPPORTED {
                let input_path = match page.get("inputPath") {
                    Value::String(s) => s.to_string(),
                    _ => "(unknown input file)".to_string(),
                };
                FeedError::Unsupported {
                    input_path,
                    why: f.message,
                }
            } else {
                FeedError::Failed(f.message)
            }
        })
    };
    let feed_entry_fn =
        |html: &str, page: &Value, base: &str| entry_fn(html, page, &Value::String(base.into()));
    let entry_transforms: Option<&crate::plugins::rss::feed::EntryTransforms<'_>> =
        (!opts.config.js_transforms.is_empty()
            || opts.config.js_posthtml.is_some()
            || opts.config.id_attribute
            || opts.config.input_path_to_url
            || bundles.is_some())
        .then_some(&feed_entry_fn);
    let pipeline = Pipeline {
        langs: &langs,
        markdown,
        highlight: highlight.as_ref().filter(|p| p.options.has_format("md")),
        rules: opts.config.markdown_rules.as_ref().map(|r| r.0.as_ref()),
        js_markdown: opts.config.js_markdown.as_ref(),
        entry_transforms,
        layout_content_keys: brrrty_js::eleventy_version(&root).layout_content_keys(),
        escape_backslash: brrrty_js::nunjucks_escapes_backslash(&root),
    };
    let nested = crate::plugins::render::Nested {
        pipeline: &pipeline,
        root: &root,
        engines: template_engines,
        custom_extensions: &opts.config.custom_extensions,
    };
    // Open from here, not only while pages render: a computed or `permalink` text can call
    // `renderFile` too.
    // Open from here, not only while pages render: a computed or `permalink` text can call
    // `renderFile` too.
    let _render_guard = opts.config.render_plugin.then(|| render_hook.open(&nested));
    let mut layouts = Layouts::new(
        &langs,
        template_engines,
        input.clone(),
        input_rel.clone(),
        PathBuf::from(opts.config.layouts_dir()),
        opts.config.layout_aliases.clone(),
        opts.config.layout_extensions(),
    );
    layouts.set_excerpt(opts.config.front_matter_excerpt.clone());
    layouts.set_custom_extensions(
        opts.config
            .custom_extensions
            .iter()
            .map(|c| c.name.clone())
            .collect(),
    );
    let data_dir = input_rel.join(opts.config.data_dir());
    let (globals, output_shown) = globals(opts, &root, &input_rel);
    // 11ty sets the config's `addGlobalData` values, adds its `eleventy`
    // data, and merges that over `_data` (deeply); then it replaces `pkg`
    // outright with the project's package.json.
    let mut initial = match config_global(&opts.config.global_data) {
        Ok(d) => d,
        Err(p) => {
            let file = opts.config.file.clone().unwrap_or_default();
            report.problems.push(p.with_path(file));
            Data::new()
        }
    };
    let reserved = reserved_keys(&initial);
    if !reserved.is_empty() {
        let file = opts.config.file.clone().unwrap_or_default();
        report
            .problems
            .push(reserved_problem(&reserved).with_path(file));
        for key in &reserved {
            initial.shift_remove(key.split('.').next().unwrap_or(key));
        }
    }
    if let Some(v) = globals.get("eleventy") {
        initial.insert("eleventy".to_string(), v.clone());
    }
    let initial = js_object(&initial);
    let i18n_own = i18n_filters(opts.config.i18n.as_ref(), &i18n_map);
    let js_this = js_this_functions(&opts.config.js_this, highlight.as_ref());
    let js_names: Vec<String> = {
        let mut names: Vec<String> = brrrty_js::eleventy_version(&root)
            .filter_names()
            .iter()
            .map(|s| s.to_string())
            .collect();
        let config = js_this
            .keys()
            .cloned()
            .chain(opts.config.filters.iter().map(|f| f.name.clone()));
        let plugin = plugin_filters(
            rss,
            opts.config.html_base,
            opts.config.path_prefix.as_deref().unwrap_or("/"),
        )
        .into_iter()
        .map(|(n, _)| n.to_string());
        // The names come from the same list the table is built from, so a
        // filter in the table is always on `this`.
        let i18n = i18n_own.iter().map(|(n, _)| n.clone());
        // The bundle plugin's own two, which 2.x has only when the site adds it.
        let bundle = bundles
            .iter()
            .flat_map(|_| ["getBundle".to_string(), "getBundleFileUrl".to_string()]);
        for n in i18n.chain(config).chain(plugin).chain(bundle) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    };
    let i18n_names: Vec<String> = i18n_own.iter().map(|(n, _)| n.clone()).collect();
    // The plugins' own functions that no later registration replaced: Brrrty runs them.
    let native_this = js_this.iter().filter_map(|(name, f)| match f {
        crate::options::JsThis::Node(_) | crate::options::JsThis::Bundle => None,
        crate::options::JsThis::Highlight => highlight
            .as_ref()
            .map(|p| (name.clone(), highlight_js_function(p))),
    });
    let js_filter_fns = js_filters(
        &opts.config,
        rss,
        crate::plugins::input_path_to_url::filter(shared_map.clone()),
        i18n_own
            .into_iter()
            .chain(native_this)
            .chain(
                highlight
                    .as_ref()
                    .map(|p| ("{% highlight %}".to_string(), highlight_liquid_tag(p))),
            )
            .chain([("renderTransforms".to_string(), transforms_filter())])
            .collect(),
        bundles.clone(),
    );
    let mut js = JsSession::new(&opts.js, opts.run_mode, &root, js_argument(&initial, &root));
    js.filters = Some((js_names, js_filter_fns.clone()));
    // A filter of the same name added in Rhai or by a plugin replaces the
    // config's, as in the template engines.
    let plugin_names: Vec<&str> = plugin_filters(
        rss,
        opts.config.html_base,
        opts.config.path_prefix.as_deref().unwrap_or("/"),
    )
    .into_iter()
    .map(|(n, _)| n)
    .filter(|n| !opts.config.replaced_filters.javascript.contains(*n))
    .collect();
    js.node_filters = js_this
        .iter()
        .filter(|(name, _)| {
            !opts.config.filters.iter().any(|c| &c.name == *name)
                && !plugin_names.contains(&name.as_str())
        })
        .filter_map(|(name, f)| match f {
            crate::options::JsThis::Node(handle) => Some((name.clone(), *handle)),
            crate::options::JsThis::Highlight | crate::options::JsThis::Bundle => None,
        })
        .collect();
    js.bundle_this = js_this
        .iter()
        .filter(|(_, f)| **f == crate::options::JsThis::Bundle)
        .map(|(name, _)| name.clone())
        .collect();
    // 11ty's own `url`, `slug` and `slugify` run in Node unless the table has another filter of
    // that name (a config's, a plugin's, the i18n plugin's).
    js.twins = brrrty_js::runtime::Twins {
        names: ["slug", "slugify", "url"]
            .into_iter()
            .filter(|n| {
                !opts.config.filters.iter().any(|c| c.name == *n)
                    && !plugin_names.contains(n)
                    && !i18n_names.iter().any(|i| i == n)
            })
            .map(str::to_string)
            .collect(),
        path_prefix: opts
            .config
            .path_prefix
            .clone()
            .unwrap_or_else(|| "/".into()),
    };
    js.again = rerun.clone();
    js.check_ports = log.is_some();
    let GlobalData {
        value: user_value,
        js_keys,
        js_values,
        notes: data_notes,
        problems: data_problems,
        unavailable,
    } = load_global(
        &input,
        opts.config.data_dir(),
        &root,
        opts.config.data.as_ref(),
        &initial,
        &mut js,
        &opts.config.data_extensions,
    );
    report.problems.extend(data_notes);
    report.problems.extend(data_problems);
    if let Some(p) = js.failed.take() {
        report.problems.push(p);
        return finish(report, strict, start);
    }
    let user_data = match user_value {
        Value::Object(o) => Arc::unwrap_or_clone(o),
        _ => Data::new(),
    };
    let withheld: BTreeMap<String, Withheld> = unavailable
        .into_iter()
        .map(|key| {
            let value = js_values.iter().find(|r| r.key_path.first() == Some(&key));
            let js = js_keys.iter().find(|r| r.key_path.first() == Some(&key));
            let why = match (value, js) {
                (_, Some(r)) => Withheld::Js(r.file.clone()),
                (Some(v), None) => Withheld::JsValue {
                    file: v.file.clone(),
                    at: v.at.clone(),
                    what: v.what.clone(),
                },
                (None, None) => Withheld::Failed,
            };
            (key, why)
        })
        .collect();
    let mut global = Data::new();
    merge(&mut global, &user_data);
    merge(&mut global, &initial);
    if let Some(v) = globals.get("pkg") {
        global.insert("pkg".to_string(), v.clone());
    }
    // JavaScript templates load with the others when JavaScript runs: their
    // directory data is found the same way.
    let mut loadable: Vec<PathBuf> = discovery.templates.clone();
    if js_wanted {
        loadable.extend(discovery.unsupported.iter().cloned());
    }
    // The feeds' virtual templates come after every file, as 11ty adds
    // them. One that has a file's path is refused, as 11ty refuses it.
    let mut virtuals: HashMap<PathBuf, Virtual> = HashMap::new();
    let on_disk: HashSet<PathBuf> = loadable
        .iter()
        .chain(&discovery.unsupported)
        // A format `templateFormats` lists but no engine builds is a file 11ty's check sees too.
        .chain(&discovery.copies)
        .cloned()
        .collect();
    // 11ty warns about a virtual template in a format the project doesn't list, or that no engine
    // builds, and builds nothing for it. A file at an unlisted path isn't a conflict: 11ty copies
    // it as it is.
    let mut unlisted = |rel: &Path, report: &mut BuildReport| {
        let name = rel.file_name().unwrap_or_default().to_string_lossy();
        if crate::discover::template_kind(&opts.config, &name).is_some() {
            return false;
        }
        let formats = match &opts.config.template_formats {
            Some(f) => f.join(", "),
            None => "liquid, md, njk, html, 11ty.js".to_string(),
        };
        let copied = input.join(rel).is_file();
        if copied && !discovery.copies.iter().any(|c| c == rel) {
            discovery.copies.push(rel.to_path_buf());
        }
        let (why, help) = if opts.config.is_copy_extension(&name) {
            (
                format!(
                    "no engine builds its format, though the project's template formats ({formats}) list it"
                ),
                "add an engine for the format with `addExtension`, or give the template another path",
            )
        } else {
            (
                format!("its format isn't one of the project's template formats ({formats})"),
                "add its format to `templateFormats`, or call `addTemplateFormats`",
            )
        };
        report.problems.push(
            Problem::warning(
                codes::TEMPLATE_FORMAT_UNLISTED,
                format!(
                    "a virtual template (`addTemplate`) isn't built: {why}{}",
                    if copied {
                        "; the file at the same path is copied as it is"
                    } else {
                        ""
                    }
                ),
            )
            .with_path(input_rel.join(rel))
            .with_help(help),
        );
        true
    };
    let mut added: HashSet<PathBuf> = HashSet::new();
    for (added_at, t) in opts.config.virtual_templates.iter().enumerate() {
        let rel = PathBuf::from(&t.input_path);
        if on_disk.contains(&rel) {
            report.problems.push(
                Problem::error(
                    codes::TEMPLATE_UNREADABLE,
                    format!(
                        "a virtual template (`addTemplate`) has the same path as a file: `{}`",
                        t.input_path
                    ),
                )
                .with_path(input_rel.join(&rel))
                .with_help("11ty stops the whole build here (\"A virtual template had the same path as a file on the file system\"). Give it another path, or rename the file."),
            );
            continue;
        }
        // A later call with the same path replaces nothing in 11ty: it stops the build.
        if !added.insert(rel.clone()) {
            report.problems.push(
                Problem::error(
                    codes::TEMPLATE_UNREADABLE,
                    format!(
                        "Virtual template conflict: you can\u{2019}t add multiple virtual templates that have the same inputPath: {}",
                        t.input_path
                    ),
                )
                .with_path(input_rel.join(&rel)),
            );
            continue;
        }
        // Any virtual template can be a layout. 11ty writes none from the includes and
        // layouts folders, in a listed format or not.
        layouts.add_virtual(&rel, t.content.clone(), t.data.clone());
        if in_template_folder(&input, &opts.config, &rel) {
            continue;
        }
        if unlisted(&rel, &mut report) {
            continue;
        }
        loadable.push(rel.clone());
        virtuals.insert(
            rel,
            Virtual {
                content: t.content.clone(),
                data: t.data.clone(),
                feed: None,
                added: added_at,
            },
        );
    }
    let feeds_at = opts.config.virtual_templates.len();
    for (n, feed) in opts.config.feeds.iter().enumerate() {
        let rel = PathBuf::from(&feed.input_path);
        if on_disk.contains(&rel) {
            report.problems.push(
                Problem::error(
                    codes::FEED_UNSUPPORTED,
                    format!(
                        "a feed's virtual template has the same path as a file: `{}`",
                        feed.input_path
                    ),
                )
                .with_path(input_rel.join(&rel))
                .with_help("11ty stops the whole build here (\"A virtual template had the same path as a file on the file system\"). Give the feed another `input_path`, or rename the file."),
            );
            continue;
        }
        if unlisted(&rel, &mut report) {
            continue;
        }
        loadable.push(rel.clone());
        virtuals.insert(
            rel,
            Virtual {
                content: feed.content(),
                data: feed.data.clone(),
                // With a filter of the site's own in it, Nunjucks renders the plugin's template.
                feed: (!crate::filters::site_has_filter_of(&feed.template, &opts.config))
                    .then(|| feed.template.clone()),
                added: feeds_at + n,
            },
        );
    }
    let dir_data = DirDataIndex::load(
        &input,
        &input_rel,
        &loadable,
        opts.config.data.as_ref(),
        &initial,
        &mut js,
        crate::data::ConfigFormats {
            data: &opts.config.data_extensions,
            templates: &opts.config.custom_extensions,
        },
    );
    report.problems.extend(dir_data.notes.iter().cloned());
    report.problems.extend(dir_data.warnings.iter().cloned());
    if let Some(p) = js.failed.take() {
        report.problems.push(p);
        return finish(report, strict, start);
    }
    // 11ty's passthrough copy is under way by now, so code that writes into the output folder
    // finds the folders it has made. Where `copy_passthrough_avoiding` copies nothing, or 11ty's
    // copy is only emulated, make none.
    if writes && unported.is_none() && opts.run_mode == crate::options::RunMode::Build {
        crate::passthrough::make_target_parents(opts);
    }
    // `---js` front matter runs now, in file order, in the one session: the pages read what it
    // made.
    let mut front_js = FrontJs::new(opts.config.front_matter_yaml_js, fm_delimiters.clone());
    if js_wanted {
        let pages = loadable
            .iter()
            .filter(|rel| !is_js_template(rel))
            .map(|rel| input.join(rel));
        let files: Vec<PathBuf> = pages.chain(layouts.files()).collect();
        for full in files {
            let yaml_engine = opts.config.front_matter_yaml_js;
            // A virtual template's own text, never that of a file it replaces.
            let text = match layouts.virtual_text(&full) {
                Some(text) => Some(text.to_string()),
                None => read_if_script_front_matter(&full, yaml_engine, &fm_delimiters),
            };
            let Some(text) = text else {
                continue;
            };
            let shown = crate::options::root_relative(&root, &full);
            // 11ty's own form of the path, built as `page.inputPath` is: the input folder as
            // spelled, then the file below it. Files outside it (a layouts folder elsewhere)
            // are relative to where 11ty runs, `./` first.
            let input_path = match full.strip_prefix(&input) {
                Ok(below) => format!("{}{}", dot_dir(&input_rel), slash_path(below)),
                Err(_) => {
                    let s = slash_path(&shown);
                    if shown.is_absolute() || s.starts_with("../") {
                        s
                    } else {
                        format!("./{s}")
                    }
                }
            };
            // The config's own YAML parser reads a plain front matter block.
            if yaml_engine
                && let Some(block) =
                    crate::frontmatter::front_matter_yaml_block(&text, &fm_delimiters)
            {
                match js.front_matter_yaml(block, &full, &shown, &input_path) {
                    Some(r) => {
                        front_js.insert(&full, &text, r);
                        continue;
                    }
                    None => break,
                }
            }
            let Some(code) = crate::frontmatter::front_matter_script(&text, &fm_delimiters) else {
                continue;
            };
            match js.front_matter(code, &full, &shown, &input_path) {
                Some(r) => {
                    front_js.insert(&full, &text, r);
                }
                None => break,
            }
        }
    }
    layouts.set_front_js(front_js.clone());
    // The config's markdown library is set up before any page's call when 11ty reads a `.md`
    // file: a template, or a layout some page uses.
    let md_template = discovery
        .templates
        .iter()
        .chain(&discovery.unsupported)
        .any(|t| is_md(t));
    let ask_md_layouts = opts.config.js_markdown.is_some()
        && !md_template
        && layouts.files().iter().any(|f| is_md(f));
    let mut used_layouts: Vec<String> = Vec::new();
    let mut js_fallback: HashMap<PathBuf, String> = HashMap::new();
    // JavaScript templates and layouts load now, with the data: their
    // instances stay in Node for the renders.
    let js_loaded = if js_wanted {
        // The layouts the other pages and the data name: only a JavaScript
        // layout some page uses is imported, as in 11ty.
        // 11ty imports only the layout each template's data names first
        // (`frontMatter.layout || local.layout || global.layout`), and the
        // chain from there.
        let mut names: Vec<String> = Vec::new();
        if ask_md_layouts || !layouts.js_files().is_empty() {
            for rel in &loadable {
                let fallback = dir_data
                    .local(rel)
                    .ok()
                    .and_then(|local| layout_name(&local.data))
                    .or_else(|| layout_name(&global));
                if is_js_template(rel) {
                    // Its own data, when it names one, comes first.
                    if let Some(f) = fallback {
                        js_fallback.insert(rel.clone(), f);
                    }
                    continue;
                }
                let front = match virtuals.get(rel) {
                    Some(f) => virtual_layout(f, &input.join(rel), layouts.front_js()),
                    None => front_layout(&input.join(rel), layouts.front_js()),
                };
                names.extend(front.or(fallback));
            }
        }
        used_layouts.clone_from(&names);
        // The Markdown pages a custom `markdownTemplateEngine` runs load in Node too, and so
        // do the virtual templates (`addTemplate`) an extension compiles, after the files.
        let virtual_pages = loadable.iter().filter(|rel| {
            virtuals.get(*rel).is_some_and(|v| v.feed.is_none())
                && (opts.config.custom_extension(rel).is_some()
                    || pre_extension(&opts.config, rel).is_some())
        });
        let to_load: Vec<PathBuf> = discovery
            .unsupported
            .iter()
            .cloned()
            .chain(
                discovery
                    .templates
                    .iter()
                    .filter(|t| {
                        pre_extension(&opts.config, t).is_some()
                            || front_override(&opts.config, layouts.front_js(), &input.join(t), t)
                                .is_some()
                    })
                    .cloned(),
            )
            .chain(virtual_pages.cloned())
            .collect();
        load_js_templates(
            &mut js,
            &input,
            &input_rel,
            &root,
            &to_load,
            &opts.config,
            &layouts,
            names,
            &js_fallback,
            &virtuals,
        )
    } else {
        None
    };
    if let Some(p) = js.failed.take() {
        report.problems.push(p);
        return finish(report, strict, start);
    }
    let md_layout;
    let js_templates: HashMap<PathBuf, Result<JsTemplate, Problem>> = match js_loaded {
        Some((pages, found)) => {
            for (rel, page) in &pages {
                if let Ok(t) = page {
                    used_layouts
                        .extend(layout_name(&t.data).or_else(|| js_fallback.get(rel).cloned()));
                }
            }
            md_layout = ask_md_layouts && names_md_layout(used_layouts, &layouts, &found);
            layouts.set_js(found);
            pages
        }
        // Refused one by one as they load.
        None => {
            md_layout = ask_md_layouts && names_md_layout(used_layouts, &layouts, &HashMap::new());
            HashMap::new()
        }
    };
    // What the JavaScript data read inside the project: `serve` rebuilds when one changes.
    for p in js.reads() {
        if p.is_relative() {
            opts.config.reads.add(p);
        }
    }
    // The pages call the functions in the data through the runtime, from
    // every render thread.
    // WebC expressions run there too, in a site with no JS file to start it.
    // JS data on means the runtime is wanted, whatever renders (a page, a
    // component or a layout may hold expressions), so there is no second list.
    if js_wanted {
        js.start();
    }
    if let Some(md) = &opts.config.js_markdown
        && (md_template || md_layout)
    {
        js.set_up_markdown(md.library);
    }
    let js_calls = js.take_calls();
    if let Some(p) = js.failed.take() {
        report.problems.push(p);
        return finish(report, strict, start);
    }
    // The filters a JavaScript template calls on `this` are Brrrty's own,
    // the ones its Liquid and Nunjucks get.
    if let Some(c) = &js_calls {
        c.set_filters(js_filter_fns.clone());
    }
    let js_hooks = matches!(&opts.js.node, Some(Ok(n)) if n.load_hooks);
    {
        let c = js_calls.clone();
        rayon::broadcast(move |_| JsCalls::install_here(c.clone()));
    }
    let _uninstall = UninstallCalls;
    // JavaScript data is on, but there is no Node to run it in.
    if let Some(missing) = js.missing()
        && (!js_keys.is_empty()
            || dir_data.has_js()
            || !discovery.unsupported.is_empty()
            || !layouts.js_files().is_empty())
    {
        let code = if missing.too_old {
            codes::JS_DATA_NODE_OLD
        } else {
            codes::JS_DATA_NODE_MISSING
        };
        report.problems.push(
            Problem::error(
                code,
                format!(
                    "JavaScript data is on, but it can't run: {}",
                    missing.message
                ),
            )
            .with_help("Install Node 18 or later, set BRRRTY_NODE to its path, or port the data files to Rhai: `brrrty init` lists which it can translate. Pages that need them are refused; the rest build."),
        );
    }
    // JavaScript templates that don't run, which the collections lack.
    let javascript: Vec<PathBuf> = if js_wanted {
        Vec::new()
    } else {
        discovery.unsupported.clone()
    };
    let javascript = &javascript;
    let shared = Shared {
        now: match brrrty_js::clock::source_date_epoch() {
            Ok(Some(ms)) => SystemTime::UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64),
            _ => SystemTime::now(),
        },
        computed_hides: brrrty_js::eleventy_version(&root).major() == 2,
        strips_folder_date_from_slug: brrrty_js::eleventy_version(&root)
            .strips_folder_date_from_slug(),
        sets_page_date_first: brrrty_js::eleventy_version(&root).sets_page_date_first(),
        page_has_template_syntax: brrrty_js::eleventy_version(&root).page_has_template_syntax(),
        locates_before_computed: brrrty_js::eleventy_version(&root)
            .locates_paginated_pages_before_computed_data(),
        paginated_keys_first: brrrty_js::eleventy_version(&root)
            .lists_a_paginated_pages_own_keys_first(),
        page_has_raw_input: brrrty_js::eleventy_version(&root).page_has_raw_input(),
        computed_arrays_in_place: brrrty_js::eleventy_version(&root)
            .renders_computed_arrays_in_place(),
        excludes: ExcludeRule::of(&brrrty_js::eleventy_version(&root)),
        before_gets_functions: brrrty_js::eleventy_version(&root)
            .pagination_before_gets_functions(),
        langs: &langs,
        template_engines,
        excerpt: opts.config.front_matter_excerpt.as_ref(),
        input: &input,
        input_rel: &input_rel,
        layouts: &layouts,
        output_shown,
        global,
        withheld,
        dir_data: &dir_data,
        data_dir: data_dir.clone(),
        virtuals: &virtuals,
        survey: log,
        items_withheld: Mutex::new(ItemsWithheld::default()),
        js_templates: &js_templates,
        front_js: &front_js,
        warnings: Mutex::new(Vec::new()),
        custom_extensions: &opts.config.custom_extensions,
        preprocessors: opts.config.js_preprocessors.as_ref(),
        date_parsing: opts.config.js_date_parsing.as_ref(),
        url_transforms: opts.config.js_url_transforms.as_ref(),
        extensions: ExtensionCheck::of(&brrrty_js::eleventy_version(&root)),
        late_extensions: (opts.config.js_started.is_some() && !opts.config.collections.is_empty())
            .then(LateExtensions::default),
        open_config: has_config && opts.config.js_started.is_none(),
        rhai_config: opts.config.file.is_some(),
        date_time_zone: opts
            .config
            .date_time_zone
            .as_deref()
            .and_then(brrrty_js::tz::Zone::named),
    };

    crate::trace::phase("data and setup done");
    let loaded: Vec<Loaded> = loadable.par_iter().map(|rel| load(&shared, rel)).collect();
    crate::trace::phase("templates loaded");
    let stop = js_stop(js_calls.as_ref());
    if !stop.is_empty() {
        report.problems.extend(stop);
        return finish(report, strict, start);
    }
    let mut templates: Vec<Templ> = Vec::new();
    let mut from_layouts = Vec::new();
    let mut from_data = Vec::new();
    let mut unbuilt = 0usize;
    for (rel, item) in loadable.iter().zip(loaded) {
        match item {
            Loaded::Template(t) => templates.push(*t),
            Loaded::Failed(p) => {
                unbuilt += 1;
                report.refused.push(input_rel.join(rel));
                if let Some(log) = log {
                    log.problem(&input_rel.join(rel), &p);
                }
                report.problems.push(p);
            }
            Loaded::LayoutFailed(p) => {
                unbuilt += 1;
                report.refused.push(input_rel.join(rel));
                if let Some(log) = log {
                    log.problem(&input_rel.join(rel), &p);
                }
                from_layouts.push(p);
            }
            Loaded::DataFailed(p) => {
                unbuilt += 1;
                report.refused.push(input_rel.join(rel));
                if let Some(log) = log {
                    log.problem(&input_rel.join(rel), &p);
                }
                from_data.push(p);
            }
        }
    }
    report
        .problems
        .extend(shared_problems(from_data, "data file"));
    // Layout problems are counted once, with the pages refused when they
    // would be written.
    let mut layout_refusals = from_layouts;
    if strict && (has_error(&report) || !layout_refusals.is_empty()) {
        report
            .problems
            .extend(shared_problems(layout_refusals, "layout"));
        return finish(report, strict, start);
    }

    // Collections: every page of every template, in the order 11ty adds
    // templates to its map.
    let mut order_layouts: HashMap<String, OrderLayout> = HashMap::new();
    for t in &templates {
        for (name, layout) in &t.order_layouts {
            order_layouts
                .entry(name.clone())
                .or_insert_with(|| layout.clone());
        }
    }
    let eleventy_major = brrrty_js::eleventy_version(&root).major();
    let node_major = || opts.node_major.as_ref().and_then(|n| (n.0)());
    unplace_js_layouts(
        &mut templates,
        &dir_data,
        &order_layouts,
        &slash_path(&input_rel),
        eleventy_major,
        node_major,
    );
    let order_inputs: Vec<OrderTemplate> = templates.iter().map(|t| t.order.clone()).collect();
    let js_data_unrun = templates.iter().filter(|t| t.js_data_unrun).count();
    // 11ty adds a template whose data waits on `import()` (a JavaScript
    // template, or local JavaScript data) when the file has loaded: its
    // place in the template map, and so whatever follows that order, is
    // file-read timing. Brrrty builds the collections, whose contents
    // don't depend on it, and refuses the reads that do.
    let mut order_unknown = OrderUnknown::of(&templates, &dir_data);
    // Why a collection read while 11ty places the pages is a trap. That goes by the order of the
    // pages too, so it stays where only the names turn out to be known.
    let partly_filled = order_unknown.names.clone();
    let mut by_index: Vec<Option<Templ>> = templates.into_iter().map(Some).collect();
    let placed = crate::order::entry_order_on_node(
        &order_inputs,
        &order_layouts,
        &slash_path(&input_rel),
        eleventy_major,
        node_major,
    );
    if crate::trace::enabled() {
        crate::order::trace_keys(&order_inputs, &placed);
    }
    let templates: Vec<Templ> = placed
        .into_iter()
        .filter_map(|i| by_index[i].take())
        .collect();
    let load_site = order_unknown.pages.is_some().then(|| {
        load_site(
            &templates,
            &dir_data,
            order_layouts,
            slash_path(&input_rel),
            Timing::on_node(eleventy_major, node_major),
        )
    });
    let config_names: HashSet<String> = opts
        .config
        .collections
        .iter()
        .map(|c| c.name.clone())
        .collect();
    let mut gap = collections_gap(
        unbuilt,
        javascript.len(),
        templates.iter().any(|t| t.computed_tags),
        js_data_unrun,
        js_wanted,
    )
    .or_else(|| {
        imports_gap(
            &templates,
            &input_rel,
            has_config && opts.config.js_started.is_none(),
            &config_names,
        )
        .map(|why| Gap {
            why,
            follows: false,
            help: None,
        })
    });
    let input_dot = dot_dir(&input_rel);
    let mut slots: Vec<Slot> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    // Each template's collection items, in page order: a page's content is
    // what its item's `templateContent` reads.
    let mut slot_items: Vec<Vec<Value>> = Vec::new();
    // The items whose data changed after they were made, for as long as a page may read them.
    let mut remade = Remade::default();
    // The keys the config's functions wrote onto collection items, or their `data`.
    let mut item_keys: BTreeSet<String> = BTreeSet::new();
    // Every template's input path: 11ty's content map has them all, pages or not.
    let mut template_inputs: Vec<String> = Vec::new();
    for t in templates {
        let input_path = format!("{input_dot}{}", slash_path(&t.rel));
        template_inputs.push(input_path.clone());
        let (pages, slot) = match t.pages {
            Pages::Ready(p) => {
                let items: Vec<Page> = p.iter().map(|x| x.collection_page()).collect();
                lock(&shared.items_withheld).add(&items, &p);
                slot_items.push(items.iter().map(|x| x.item.clone()).collect());
                (Some(items), Slot::Ready(p))
            }
            Pages::Deferred(d) => {
                slot_items.push(Vec::new());
                (None, Slot::Deferred(d))
            }
        };
        let poison = t.date_problem.is_some();
        report.problems.extend(t.date_problem);
        entries.push(Entry {
            input_path,
            membership: t.membership,
            all_excluded: t.all_excluded,
            pages,
            poison,
        });
        slots.push(slot);
    }
    let mut collections_value: Option<Arc<IndexMap<String, Value>>> = None;
    // The orders 11ty may add the templates in, when that isn't known.
    let mut add_orders: Option<Arc<collections::AddOrders>> = None;
    // Collections left out because a page Brrrty can't date is in them.
    let mut poisoned: BTreeMap<String, String> = BTreeMap::new();
    // The config's collections that failed.
    let mut broken: BTreeMap<String, Problem> = BTreeMap::new();
    let mut only_the_list: BTreeSet<String> = BTreeSet::new();
    // The lists of those that follow the order 11ty adds the pages in.
    let mut in_orders: BTreeMap<String, any_order::Lists> = BTreeMap::new();
    let mut made: Vec<Option<Vec<Prepared>>> = slots.iter().map(|_| None).collect();
    // Each template's place in 11ty's order, which is file order until the
    // collections give the real one.
    let mut template_order: Vec<usize> = (0..slots.len()).collect();
    // A page is tried in several orders (see `any_order`) only while no
    // function is known to keep state between calls: the extra calls would
    // change what the later pages get.
    let tries_orders = !brrrty_js::serial::keeps_state(&root);
    // The templates whose pages are in some collection.
    let in_collections: Vec<bool> = entries
        .iter()
        .map(|e| !e.all_excluded || !e.membership.publishes().is_empty())
        .collect();
    // Whether all of a template's pages are in them, or only its first.
    let adds_all: Vec<bool> = entries.iter().map(|e| e.membership.add_all).collect();
    let publishes: Vec<Vec<String>> = entries.iter().map(|e| e.membership.publishes()).collect();
    // The collections that hold pages made from the names in an order that
    // isn't known.
    let mut held: BTreeSet<String> = BTreeSet::new();
    // The collection each deferred template paginates.
    let targets: Vec<Option<String>> = entries
        .iter()
        .map(|e| e.membership.pagination.clone())
        .collect();
    // The pages a config collection's function moved where 11ty can't write.
    let mut misplaced: Vec<Problem> = Vec::new();
    if gap.is_none() {
        let graphs = collections::Graphs::of(&brrrty_js::eleventy_version(&root));
        add_orders = load_site.map(|site| {
            let config = &opts.config.collections;
            Arc::new(collections::AddOrders::new(site, &entries, config, graphs))
        });
        if order_unknown.names.is_some()
            && add_orders.as_ref().is_some_and(|o| o.names_are_certain())
        {
            order_unknown.names = None;
        }
        let built = collections::build(
            entries,
            &opts.config.collections,
            order_unknown
                .pages
                .as_deref()
                .zip(add_orders.as_ref())
                .map(|(why, orders)| collections::Unordered {
                    why,
                    orders,
                    names: order_unknown.names.is_some(),
                    // The pages that only such a result lets Brrrty build may be what the replay
                    // check found, and a build that failed it too would be made once more.
                    tries_some: tries_orders,
                }),
            graphs,
            |name| opts.config.js_stopped.follows_order(name),
            // Why each key a failed callback wrote is left out of the items.
            |key, why| {
                lock(&shared.items_withheld)
                    .reasons
                    .entry(key.to_string())
                    .or_insert_with(|| Withheld::Callback(why.to_string()));
            },
            |i, so_far, names| {
                let Slot::Deferred(d) = &slots[i] else {
                    return Ok(Vec::new());
                };
                if let Some(t) = targets[i].as_deref()
                    && held.contains(t)
                    && let Some(why) = &order_unknown.names
                {
                    return Err(pagination_problem(
                        Problem::error(
                            codes::DATA_UNSUPPORTED,
                            format!("this page paginates `collections.{t}`, which holds the pages made from the names in `collections`, {why}"),
                        )
                        .with_help("Set `eleventyExcludeFromCollections: true` on the template that makes a page per name."),
                        d.pagination_from.clone(),
                        d.pagination_line,
                        &d.shown,
                    ));
                }
                // Paginating the whole object lists every key: refused where
                // listing them is.
                if targets[i].as_deref() == Some("[keys]") {
                    let refused = |why: String, help: &str| {
                        pagination_problem(
                            Problem::error(codes::DATA_UNSUPPORTED, why).with_help(help),
                            d.pagination_from.clone(),
                            d.pagination_line,
                            &d.shown,
                        )
                    };
                    if has_config && opts.config.file.is_none() {
                        return Err(refused(
                            "this page paginates every collection, and this site has an 11ty config file that may add collections".to_string(),
                            "Brrrty doesn't read your 11ty config; port it to brrrty.config.rhai, where `config.add_collection` adds a collection.",
                        ));
                    }
                    if let Some(why) = &order_unknown.names {
                        let refused = |help| {
                            refused(
                                format!("this page paginates the names in `collections`, {why}"),
                                help,
                            )
                        };
                        let known = names
                            // A function that keeps state, or the I18n plugin's map of
                            // pages, may follow the order the pages come in.
                            .filter(|_| tries_orders && opts.config.i18n.is_none())
                            .map(|unsure| {
                                let unsure = unsure.union(&held).cloned().collect();
                                d.run_in_any_order(&shared, so_far, &unsure)
                            })
                            .transpose()?
                            .flatten();
                        let Some(pages) = known else {
                            return Err(refused(
                                "11ty's key order here changes with the order its files load, and these pages (their paths or their data) change with it; Brrrty refuses them rather than guess. Paginate one collection by name (`collections.post`), which is sorted by date and the same every time.",
                            ));
                        };
                        // The config's own collections never hold them: a function that asks
                        // for these pages is refused (see `collections::build`).
                        let tags = publishes[i].iter();
                        held.extend(tags.filter(|t| !config_names.contains(*t)).cloned());
                        let items: Vec<Page> = pages.iter().map(|p| p.collection_page()).collect();
                        lock(&shared.items_withheld).add(&items, &pages);
                        slot_items[i] = items.iter().map(|x| x.item.clone()).collect();
                        made[i] = Some(pages);
                        return Ok(items);
                    }
                }
                // With the order unknown, the template gets the one collection
                // it paginates, which is complete whatever the order (every
                // template that adds to it comes first in 11ty's graph); any
                // other is a snapshot that depends on the order, and reading it
                // traps.
                let partial = partly_filled.as_ref().filter(|_| targets[i].as_deref() != Some("[keys]")).map(|why| {
                let mut only = IndexMap::new();
                if let Some(t) = targets[i].as_deref()
                    && let Some(v) = so_far.get(t)
                {
                    only.insert(t.to_string(), v.clone());
                }
                let only = Arc::new(only);
                let guard = PartialGuard::new(
                    brrrty_js::traps::object_id(&only),
                    format!("reads a collection other than the one it paginates while 11ty places its pages, and 11ty fills those in an order {}", why.strip_prefix("whose order ").unwrap_or(why)),
                );
                (only, guard)
            });
                let pages = match &partial {
                    Some((only, _)) => d.run(&shared, only)?,
                    None => d.run(&shared, so_far)?,
                };
                drop(partial);
                let items: Vec<Page> = pages.iter().map(|p| p.collection_page()).collect();
                lock(&shared.items_withheld).add(&items, &pages);
                slot_items[i] = items.iter().map(|x| x.item.clone()).collect();
                made[i] = Some(pages);
                Ok(items)
            },
        );
        // The runtime's own ask for another pass comes first: it ended this one.
        if !rerun.load(std::sync::atomic::Ordering::SeqCst) {
            let stopped = &opts.config.js_stopped;
            // What a stopped callback writes isn't known in a pass that is made again to learn it,
            // so a result that fails its second try there may pass in the next one.
            if stopped.start_over() || stopped.found_to_follow_order(&built.follow_order) {
                *learns = true;
                return report;
            }
        }
        for (place, &i) in built.order.iter().enumerate() {
            template_order[i] = place;
        }
        // What the config's collections wrote onto their items is on the pages too, and every
        // holder of an item has it as it is now.
        // It also holds what is registered of a collection that is an object.
        remade = built.remade;
        if !built.written.is_empty() {
            for w in built.written.values() {
                item_keys.extend(w.own.keys().chain(w.data.keys()).cloned());
                item_keys.extend(w.output_path.iter().map(|_| "outputPath".to_string()));
            }
            let hands_moved =
                brrrty_js::eleventy_version(&root).transforms_get_the_items_output_path();
            for ((slot, made), items) in slots.iter_mut().zip(&mut made).zip(&mut slot_items) {
                let pages = match (slot, made) {
                    (Slot::Ready(p), _) => p,
                    (Slot::Deferred(_), Some(p)) => p,
                    (Slot::Deferred(_), None) => continue,
                };
                for (p, item) in pages.iter_mut().zip(items) {
                    let written = match &*item {
                        Value::Object(first) => built.written.get(&traps::object_id(first)),
                        _ => None,
                    };
                    if let Some(written) = written {
                        p.data.extend(written.data.clone());
                        for (key, why) in &written.lost_data {
                            p.data.shift_remove(key);
                            p.lost.push((key.clone(), Withheld::Callback(why.clone())));
                        }
                        let whole = written.lost_own.get("data");
                        p.unknown = whole.map(|why| Withheld::Callback(why.clone()));
                    }
                    for v in p.data.values_mut() {
                        remade.update(v);
                    }
                    for place in p.places.iter_mut().flatten() {
                        place.update(&mut remade);
                    }
                    remade.update(item);
                    // A page that isn't written (`permalink: false`) stays so.
                    if let Some(path) = written.and_then(|w| w.output_path.as_ref())
                        && p.output_rel.is_some()
                    {
                        match moved_to(
                            &p.source.shown,
                            &shared.output_shown,
                            path,
                            shared.extensions.allows(&p.data),
                        ) {
                            Ok(to) => {
                                p.moved = p.output_rel.replace(to).map(|from| Moved {
                                    from,
                                    to: path.clone(),
                                    handed: hands_moved,
                                });
                            }
                            Err(problem) => misplaced.push(problem),
                        }
                    }
                }
            }
        }
        let clean = !built.incomplete;
        // A config collection that failed is reported once, where the
        // config says.
        report.problems.extend(built.broken.values().cloned());
        for (i, name) in built.refused {
            if let Slot::Deferred(d) = &slots[i] {
                // Paginating the whole object names the first collection left out.
                let (name, what) = if name == "[keys]" {
                    let first = built
                        .broken
                        .keys()
                        .chain(built.poisoned.keys())
                        .next()
                        .cloned()
                        .unwrap_or_default();
                    let what = format!(
                        "this page paginates every collection, including `collections.{first}`"
                    );
                    (first, what)
                } else {
                    let what = format!("this page paginates `collections.{name}`");
                    (name, what)
                };
                let problem = match (built.broken.get(&name), built.unlisted.get(&name)) {
                    (Some(p), _) => broken_problem(what, p),
                    (None, Some(why)) => order_problem(why),
                    (None, None) => {
                        let by = built.poisoned.get(&name).map_or("", |s| s.as_str());
                        poisoned_problem(what, by)
                    }
                };
                report.problems.push(pagination_problem(
                    problem,
                    d.pagination_from.clone(),
                    d.pagination_line,
                    &d.shown,
                ));
            }
        }
        poisoned = built.poisoned;
        broken = built.broken;
        only_the_list = built.only_the_list;
        in_orders = built.in_orders;
        // Every object answers for these names, so a read of one traps nothing.
        in_orders.retain(|name, _| !OBJECT_MEMBERS.contains(&name.as_str()));
        for (i, problem) in built.failed {
            if let (Some(log), Slot::Deferred(d)) = (log, &slots[i]) {
                log.problem(&d.shown, &problem);
            }
            match blocking_layout(&slots[i]) {
                Some(layout) => {
                    note_layout(log, &slots[i], &layout);
                    layout_refusals.push(layout)
                }
                None => report.problems.push(problem),
            }
        }
        for i in built.skipped {
            if let Some(layout) = blocking_layout(&slots[i]) {
                note_layout(log, &slots[i], &layout);
                layout_refusals.push(layout);
            } else if let Slot::Deferred(d) = &slots[i] {
                report.problems.push(
                    Problem::error(
                        codes::PAGINATION_UNSUPPORTED,
                        "this page paginates a collection, but another template that paginates a collection failed first",
                    )
                    .with_path(&d.shown)
                    .following("Fix the problem reported above."),
                );
            }
        }
        if clean && built.order_blind {
            gap = Some(Gap {
                why: "an Invalid Date makes the date sort depend on the order 11ty adds templates in, which on this site is file-read timing (a .11ty.js template), so the collections' order can't be known".to_string(),
                follows: false,
                help: Some("Give the pages with an Invalid Date a valid date (an `addDateParsing` callback that returns undefined for them), or remove the .11ty.js templates."),
            });
        } else if clean {
            brrrty_js::traps::set_collection_lists(&built.collections);
            collections_value = Some(built.collections);
        } else {
            gap = Some(Gap {
                why: "a template that paginates a collection failed, so the collections would be missing its pages".to_string(),
                follows: true,
                help: None,
            });
        }
    } else if let Some(g) = &gap {
        for slot in &slots {
            if let Some(layout) = blocking_layout(slot) {
                note_layout(log, slot, &layout);
                layout_refusals.push(layout);
            } else if let Slot::Deferred(d) = slot {
                let p = Problem::error(
                    codes::PAGINATION_UNSUPPORTED,
                    format!("this page paginates a collection, but {}", g.why),
                )
                .with_path(&d.shown);
                report.problems.push(if g.follows {
                    p.following("Fix the problems reported above.")
                } else if let Some(help) = g.help {
                    p.with_help(help)
                } else {
                    p
                });
            }
        }
    }
    // 11ty checks that every path has an extension once the collections are made: a page whose
    // permalink has none is refused here unless a collection's function moved it.
    if let Some(late) = &shared.late_extensions {
        for (slot, made) in slots.iter().zip(&made) {
            let pages = match (slot, made) {
                (Slot::Ready(p), _) | (Slot::Deferred(_), Some(p)) => p,
                (Slot::Deferred(_), None) => continue,
            };
            for p in pages {
                let Some(Value::Object(page)) = p.data.get("page") else {
                    continue;
                };
                if p.moved.is_none()
                    && let Some(Value::String(url)) = page.get("url")
                    && let Some(problem) = late.problem(&p.source.shown, url)
                {
                    misplaced.push(problem);
                }
            }
        }
    }
    if !misplaced.is_empty() {
        let bad: BTreeSet<PathBuf> = misplaced.iter().filter_map(|p| p.path.clone()).collect();
        for (slot, made) in slots.iter_mut().zip(&mut made) {
            let pages = match (slot, made) {
                (Slot::Ready(p), _) | (Slot::Deferred(_), Some(p)) => p,
                (Slot::Deferred(_), None) => continue,
            };
            if pages.first().is_some_and(|p| bad.contains(&p.source.shown)) {
                pages.clear();
            }
        }
        for problem in misplaced {
            let path = problem.path.clone().unwrap_or_default();
            // With the collections refused for another problem, no function had its say.
            let problem = match &gap {
                Some(g) if problem.code == codes::PERMALINK_NO_EXTENSION => Problem::error(
                    codes::PERMALINK_NO_EXTENSION,
                    format!("{}, and whether a collection function of your config moves the page isn't known: {}", problem.message, g.why),
                )
                .with_path(&path)
                .following("Fix the problems reported above."),
                _ => problem,
            };
            if let Some(log) = log {
                log.problem(&path, &problem);
            }
            report.problems.push(problem);
        }
        gap = gap.or_else(|| collections_gap(bad.len(), 0, false, 0, js_wanted));
        collections_value = None;
        report.refused.extend(bad);
    }
    let mut prepared: Vec<Prepared> = Vec::new();
    // For each page: its template's place in 11ty's order, and its item.
    let mut page_template: Vec<usize> = Vec::new();
    let mut page_item: Vec<Option<usize>> = Vec::new();
    // The template of each page, by its place among the files.
    let mut page_entry: Vec<usize> = Vec::new();
    // Whether each page is in some collection.
    let mut page_in_collections: Vec<bool> = Vec::new();
    // The item each page has in the collections.
    let mut page_items: Vec<Option<Value>> = Vec::new();
    for (i, (slot, made)) in slots.into_iter().zip(made).enumerate() {
        let pages = match slot {
            Slot::Ready(p) => p,
            Slot::Deferred(_) => made.unwrap_or_default(),
        };
        for (n, _) in pages.iter().enumerate() {
            page_template.push(template_order[i]);
            page_entry.push(i);
            page_in_collections.push(in_collections[i] && (n == 0 || adds_all[i]));
            // Registered even when the collections are refused: a page that
            // paginated one before that still holds its items.
            let item = match slot_items[i].get(n) {
                Some(Value::Object(o)) => Some(traps::object_id(o)),
                _ => None,
            };
            page_item.push(item);
            page_items.push(slot_items[i].get(n).cloned());
        }
        prepared.extend(pages);
    }
    // The registered `collections` object makes a read of a name that isn't
    // a tag a trap when the site's config may add collections.
    let open_for = |c: &Arc<IndexMap<String, Value>>| {
        // A config that ran in Node adds its collections where Brrrty
        // sees them (one it can't run refuses every page).
        ((has_config && opts.config.js_started.is_none())
            || !poisoned.is_empty()
            || !broken.is_empty())
        .then(|| OpenGuard::new(brrrty_js::traps::object_id(c)))
    };
    // With the order unknown, listing the names traps.
    let unordered_for = |c: &Arc<IndexMap<String, Value>>| {
        order_unknown
            .names
            .as_ref()
            .map(|why| UnorderedGuard::new(brrrty_js::traps::object_id(c), why.clone()))
    };
    // A render that reads the collections may show a random page's data.
    let watched_for =
        |c: &Arc<IndexMap<String, Value>>| WatchGuard::new(brrrty_js::traps::object_id(c));
    // The `collections` the pages hold.
    let mut page_collections = collections_value.clone();
    let mut _open = collections_value.as_ref().and_then(open_for);
    let mut _unordered = collections_value.as_ref().and_then(unordered_for);
    let mut _watched = collections_value.as_ref().map(watched_for);
    for p in &mut prepared {
        match &collections_value {
            Some(c) => {
                p.data
                    .insert("collections".to_string(), Value::Object(c.clone()));
            }
            // A JavaScript template or layout keeps the key, in its place,
            // as a marker it can't read (see `render::js_traps`).
            None if matches!(
                p.source.engines,
                Engines::Js(_)
                    | Engines::MarkdownJs(_)
                    | Engines::HtmlJs(_)
                    | Engines::JsMarkdown(_)
            ) || p
                .layouts()
                .iter()
                .any(|l| matches!(l.kind, crate::layout::Kind::Js(_))) =>
            {
                p.data.insert("collections".to_string(), Value::Undefined);
            }
            None => {
                p.data.shift_remove("collections");
            }
        }
    }
    // Computed functions that read the collections run now, as 11ty's
    // `resolveRemainingComputedData` does once they are made. A page's data
    // is final here, and its collection item takes the same data.
    if prepared.iter().any(|p| !p.deferred.is_empty()) {
        let mut refused: Vec<bool> = vec![false; prepared.len()];
        let mut late: Vec<usize> = Vec::new();
        // Pages a computed function wrote onto.
        let mut written: BTreeSet<usize> = BTreeSet::new();
        // Whether a function wrote onto a page.
        let mut wrote = false;
        // A function failed after writes: what the later ones would see isn't known.
        let mut lost = false;
        // What each function wrote onto pages, followed or not, and why the first that was refused was.
        let mut onto = Vec::new();
        let mut first_refused: Option<String> = None;
        let mut losses = Losses::default();
        brrrty_js::functions::take_wrote_onto();
        // Where writes can't be followed they aren't at all: each function that writes is refused.
        // Where the order isn't known, that needs the replay check, which makes the calls all at
        // once as 11ty does: a build it found a difference in is made again without following.
        let mut follow = writes_followable(&prepared)
            && (order_unknown.pages.is_none()
                || add_orders.is_some() && tries_orders && opts.js.order_check);
        let checked = follow && order_unknown.pages.is_some();
        // What each page's function added to other pages' data, in that case.
        let mut added: Vec<AddedBy> = Vec::new();
        // What one finds under a key that another page's sets. With a template string among them,
        // how long each page's take isn't what the order check sees.
        let late_reads = if !brrrty_js::eleventy_version(&root).starts_computed_at_once() {
            LateReads::No
        } else if opts.js.order_check
            && !brrrty_js::order_check::late_reads_refused(&root)
            && (prepared.iter().flat_map(|p| &p.deferred)).all(AfterCollections::is_function)
        {
            LateReads::Steps
        } else {
            LateReads::Start
        };
        // Where the order is known, these calls are in 11ty's order, so what one leaves for the
        // next is what it is there: they stay in that order in the replay check.
        let calls = (follow && order_unknown.pages.is_none())
            .then(|| brrrty_js::functions::Unit::new("4 computed"));
        // What they all wrote comes back with the last call, for Brrrty needs it only then.
        let last = prepared.iter().rposition(|p| !p.deferred.is_empty());
        for i in 0..prepared.len() {
            if prepared[i].deferred.is_empty() {
                continue;
            }
            // 11ty's later functions find what a refused one wrote.
            if !lost
                && let Some(old) = &page_collections
                && !losses.unseen.is_empty()
            {
                let changed = std::mem::take(&mut losses.unseen);
                let rebuilt = remake_collections(
                    &mut prepared,
                    old,
                    &mut remade,
                    &mut lock(&shared.items_withheld),
                    ItemChanges {
                        changed: &changed,
                        computed: &[],
                        lacking: &BTreeMap::new(),
                        lost_own: std::mem::take(&mut losses.own),
                        counted: &BTreeMap::new(),
                    },
                    (&mut page_item, &mut page_items),
                    &mut in_orders,
                );
                _open = open_for(&rebuilt);
                _unordered = unordered_for(&rebuilt);
                _watched = Some(watched_for(&rebuilt));
                page_collections = Some(rebuilt);
            }
            let mut writes = None;
            let page_traps = prepared[i].traps().into_owned();
            let p = &mut prepared[i];
            let result = if lost {
                Err(Problem::error(
                    codes::DATA_UNSUPPORTED,
                    "a computed function before this page's failed after one wrote onto other pages' data",
                )
                .with_path(&p.source.shown)
                .following("Fix the problem reported above."))
            } else if collections_value.is_some() {
                let _unit = match &calls {
                    Some(calls) => UnitGuard::resume(calls),
                    None => UnitGuard::enter(format!("4 computed {}", p.label())),
                };
                let before = brrrty_js::traps::swap_reads(Default::default());
                // A function is handed the data whole, and what it reads of it isn't seen.
                let unseen = p.deferred.iter().any(AfterCollections::is_function);
                brrrty_js::traps::swap_computed_page(Some(i));
                let ran = run_deferred(
                    &mut p.data,
                    &p.deferred,
                    &page_traps,
                    shared.langs,
                    &p.source.shown,
                    match follow {
                        false => FollowWrites::No,
                        true if order_unknown.pages.is_some() => FollowWrites::Add,
                        true if last == Some(i) => FollowWrites::Send,
                        true => FollowWrites::Note,
                    },
                    late_reads,
                    &mut writes,
                    &mut p.hidden,
                );
                brrrty_js::traps::swap_computed_page(None);
                let mut reads = brrrty_js::traps::swap_reads(before);
                let shows = order_unknown
                    .names
                    .as_ref()
                    .filter(|_| held.iter().any(|n| unseen || reads.reads(n)));
                brrrty_js::traps::swap_reads({
                    reads.add(brrrty_js::traps::swap_reads(Default::default()));
                    reads
                });
                ran.and_then(|undefined| {
                    if let Some(why) = shows {
                        return Err(Problem::error(
                            codes::DATA_UNSUPPORTED,
                            format!("a computed function reads a collection that holds the pages made from the names in `collections`, {why}"),
                        )
                        .with_path(&p.source.shown)
                        .with_help("Set `eleventyExcludeFromCollections: true` on the template that makes a page per name."));
                    }
                    // The same check every other render gets.
                    let items_withheld = lock(&shared.items_withheld).reasons.clone();
                    let state = CollectionsState {
                        gap: gap.as_ref(),
                        has_config,
                        rhai_config: opts.config.file.is_some(),
                        poisoned: Some(&poisoned),
                        broken: Some(&broken),
                        items_withheld: Some(&items_withheld),
                    };
                    match missing_data_problem(&undefined, &p.withheld(), &data_dir, state) {
                        Some(problem) => Err(problem.with_path(&p.source.shown)),
                        None => Ok(()),
                    }
                })
            } else {
                let why = gap
                    .as_ref()
                    .map_or("the collections can't be built for this site", |g| {
                        g.why.as_str()
                    });
                let mut problem = Problem::error(
                    codes::DATA_UNSUPPORTED,
                    format!("a computed function reads `collections`, but {why}"),
                )
                .with_path(&p.source.shown);
                if gap.as_ref().is_some_and(|g| g.follows) {
                    problem = problem.following("Fix the problems reported above.");
                }
                Err(problem)
            };
            wrote |= writes.is_some();
            onto.extend(brrrty_js::functions::take_wrote_onto());
            let result = result.and_then(|()| {
                let mut writes = writes.unwrap_or_default();
                if order_unknown.pages.is_some() {
                    added.extend(writes.drain(..).filter_map(|w| Some((i, w.added?, w))).map(|(i, how, w)| (i, w, how)));
                }
                // Empty but for the last call's.
                if writes.is_empty() {
                    return Ok(());
                }
                let shown = prepared[i].source.shown.clone();
                apply_writes(&mut prepared, writes, &mut written, &mut item_keys).map_err(|why| {
                    Problem::error(
                        codes::DATA_UNSUPPORTED,
                        format!("a computed function writes onto other pages' data, {why}"),
                    )
                    .with_path(&shown)
                    .with_help("Build the list in a collection (`addCollection`) instead, and read it from there.")
                })
            });
            match result {
                Ok(()) => late.push(i),
                Err(e) => {
                    lost |= wrote;
                    let why = first_refused.get_or_insert_with(|| e.message.clone());
                    let reasons = &mut lock(&shared.items_withheld).reasons;
                    onto = losses.take(&mut prepared, onto, why, reasons, Some(i));
                    // The worker's copies are as they were before this call, or `lost`.
                    follow = false;
                    let p = &prepared[i];
                    // Counted as a refused page of its template, as any
                    // other refusal is.
                    if let Some(log) = log {
                        log.refused(&p.source.shown);
                        log.problem(&p.source.shown, &e);
                    }
                    report.problems.push(e);
                    refused[i] = true;
                }
            }
        }
        // The arrays made just now that the pages of a pagination share on 11ty: all at once, so
        // every page shows what the last one wrote.
        for (at, path) in differing_shared_arrays(&prepared, &refused) {
            let source = prepared[at].source.clone();
            let problem = shared_array_problem(&path).with_path(&source.shown);
            let why = problem.message.clone();
            for (i, p) in prepared.iter_mut().enumerate() {
                if !Arc::ptr_eq(&p.source, &source) {
                    continue;
                }
                refused[i] = true;
                p.data.shift_remove(&path[0]);
                p.lost
                    .push((path[0].clone(), Withheld::Computed(why.clone())));
            }
            (lock(&shared.items_withheld).reasons)
                .entry(path[0].clone())
                .or_insert(Withheld::Computed(why));
            if let Some(log) = log {
                log.refused(&source.shown);
                log.problem(&source.shown, &problem);
            }
            report.problems.push(problem);
        }
        let read_late = js_calls.as_ref().is_some_and(|c| c.computed_read_late());
        if (checked && wrote || read_late) && needs_check(&root, rerun) {
            return finish(report, strict, start);
        }
        // 11ty starts every page's function at once, so what one that waits finds afterwards, and
        // what a page's second finds, is what all of them left: the order check starts them so too.
        // Where they wrote, in each order 11ty may; else in two, which its replays take with no more
        // loads. The second also finds a variable that only the first page of one order looks at
        // (brrrty#1367), so where the order isn't known it is tried whatever the functions did.
        // Where they waited, or a page has two, one for each other page 11ty may start last comes
        // after those, in a Node already loaded.
        let second_key = prepared.iter().any(|p| {
            let functions = p.deferred.iter().filter(|d| d.is_function());
            functions.count() > 1
        });
        // Where one failed after writes, only what they find of each other's keys is still looked at.
        if (!lost || read_late)
            && let Some(c) = &js_calls
        {
            let pages: Vec<usize> = (0..prepared.len())
                .filter(|&i| !prepared[i].deferred.is_empty())
                .collect();
            let at_once = !added.is_empty() || second_key || c.computed_waited();
            match (&add_orders, &order_unknown.pages) {
                (Some(orders), Some(_)) if added.is_empty() => {
                    let other = orders.other_page_order(&pages, &page_entry);
                    if at_once {
                        let (other, further) = other.unzip();
                        c.starts(std::iter::once(pages).chain(other).collect());
                        c.starts_again(further.unwrap_or_default());
                    } else if let Some((other, _)) = other {
                        // The build's order has nothing to show here, as its calls were made in it
                        // and none went on after another began: the pages' names give a third.
                        let mut by_name = pages;
                        by_name.sort_by_cached_key(|&i| prepared[i].label());
                        c.starts(vec![by_name, other]);
                    }
                }
                (Some(orders), Some(_)) => c.starts(orders.start_orders(&pages, &page_entry)),
                // Known: these calls were made in it.
                _ if at_once => c.starts(vec![pages]),
                _ => {}
            }
        }
        // The keys of pages whose value changes from build to build.
        let mut in_any_order: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        if let (Some(orders), Some(why)) = (&add_orders, &order_unknown.pages)
            && !lost
        {
            let (known, unknown) =
                put_together(added, |a, b| match (page_entry[a], page_entry[b]) {
                    (x, y) if x == y => Some(a < b),
                    (x, y) => orders.always_before(x, y),
                });
            let by_name = pages_by_name(&prepared);
            let mut problems: Vec<(Option<usize>, Problem)> = Vec::new();
            for (w, [a, b]) in unknown {
                let at = by_name.get(&w.page.each_ref().map(written_name)).copied();
                let at = at.flatten();
                let [a, b] = [a, b].map(|p| prepared[p].source.shown.display().to_string());
                let on = at.unwrap_or(0);
                problems.push((
                    at,
                    Problem::error(
                        codes::DATA_UNSUPPORTED,
                        format!("computed functions add to this page's `{}` from {a} and {b}, {why}", w.key),
                    )
                    .with_path(&prepared[on].source.shown)
                    .with_help("Build the list in a collection (`addCollection`) from a sorted one instead, and read it from there."),
                ));
                if let Some(at) = at {
                    in_any_order.entry(at).or_default().push(w.key);
                }
            }
            if let Err(why) = apply_writes(&mut prepared, known, &mut written, &mut item_keys) {
                problems.push((
                    last,
                    Problem::error(
                        codes::DATA_UNSUPPORTED,
                        format!("a computed function writes onto other pages' data, {why}"),
                    )
                    .with_path(&prepared[last.unwrap_or(0)].source.shown)
                    .with_help("Build the list in a collection (`addCollection`) instead, and read it from there."),
                ));
            }
            for (at, problem) in problems {
                if let Some(at) = at {
                    refused[at] = true;
                }
                if let (Some(log), Some(path)) = (log, &problem.path) {
                    log.refused(path);
                    log.problem(path, &problem);
                }
                report.problems.push(problem);
            }
            // A page that shows it on this one's item is refused too.
            for key in in_any_order.values().flatten() {
                lock(&shared.items_withheld)
                    .reasons
                    .entry(key.clone())
                    .or_insert(Withheld::PageOrder);
            }
        }
        // 11ty keeps what the functions wrote, the refused one too: what reads that is refused.
        if let Some(why) = first_refused {
            let reasons = &mut lock(&shared.items_withheld).reasons;
            losses.take(&mut prepared, onto, &why, reasons, None);
        }
        written.extend(losses.pages);
        written.extend(&late);
        written.extend(in_any_order.keys());
        if let Some(old) = &page_collections {
            let rebuilt = remake_collections(
                &mut prepared,
                old,
                &mut remade,
                &mut lock(&shared.items_withheld),
                ItemChanges {
                    changed: &written,
                    computed: &late,
                    lacking: &in_any_order,
                    lost_own: losses.own,
                    counted: &BTreeMap::new(),
                },
                (&mut page_item, &mut page_items),
                &mut in_orders,
            );
            _open = open_for(&rebuilt);
            _unordered = unordered_for(&rebuilt);
            _watched = Some(watched_for(&rebuilt));
            page_collections = Some(rebuilt);
        }
        // A refused page isn't written.
        let mut keep = refused.iter().map(|r| !r);
        prepared.retain(|_| keep.next().unwrap_or(true));
        let mut keep = refused.iter().map(|r| !r);
        page_template.retain(|_| keep.next().unwrap_or(true));
        let mut keep = refused.iter().map(|r| !r);
        page_item.retain(|_| keep.next().unwrap_or(true));
        let mut keep = refused.iter().map(|r| !r);
        page_items.retain(|_| keep.next().unwrap_or(true));
        let mut keep = refused.iter().map(|r| !r);
        page_in_collections.retain(|_| keep.next().unwrap_or(true));
        let mut keep = refused.iter().map(|r| !r);
        page_entry.retain(|_| keep.next().unwrap_or(true));
    }
    // From here on pages render, and a page's item has what it counted.
    if let Some(old) = &page_collections
        && !counted.is_empty()
    {
        let mut keys: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (i, p) in prepared.iter().enumerate() {
            let Some(own) = counted.get(&(p.source.shown.clone(), p.page_number)) else {
                continue;
            };
            keys.insert(i, own.keys().cloned().collect());
            let reasons = &mut lock(&shared.items_withheld).reasons;
            for (key, tag) in own {
                reasons.entry(key.clone()).or_insert(Withheld::Counter(tag));
            }
        }
        let all: Vec<usize> = (0..prepared.len()).collect();
        let rebuilt = remake_collections(
            &mut prepared,
            old,
            &mut remade,
            &mut lock(&shared.items_withheld),
            ItemChanges {
                changed: &keys.keys().copied().collect(),
                computed: &all,
                lacking: &BTreeMap::new(),
                lost_own: BTreeMap::new(),
                counted: &keys,
            },
            (&mut page_item, &mut page_items),
            &mut in_orders,
        );
        _open = open_for(&rebuilt);
        _unordered = unordered_for(&rebuilt);
        _watched = Some(watched_for(&rebuilt));
        page_collections = Some(rebuilt);
    }
    if let Some(handlers) = &opts.config.js_content_map {
        // The build has failed already; what it still writes may lack the missing pages' URLs.
        let in_a_page = |p: &Problem| {
            p.severity == Severity::Error
                && p.path.as_ref().is_some_and(|f| f.starts_with(&input_rel))
        };
        let lacks = !report.refused.is_empty() || report.problems.iter().any(in_a_page);
        if !mode.survey && lacks {
            report.problems.push(Problem::warning(
                codes::CONFIG_ERROR,
                "the config's `eleventy.contentMap` handler is given the URLs without those of the pages that failed, so what it makes of them may differ from 11ty's",
            ));
        }
        let (templates, other) = content_map_of(
            &template_inputs,
            &template_order,
            prepared.iter().zip(&page_template),
            order_unknown
                .pages
                .is_some()
                .then_some(add_orders.as_deref()),
        );
        if let Err(why) = (handlers.run)(templates, other) {
            report
                .problems
                .push(Problem::error(codes::CONFIG_ERROR, why).with_help("Nothing was written."));
            return finish(report, strict, start);
        }
    }
    // 11ty runs each page's `eleventyDataSchema` once every page's data is
    // final, before any content renders; a throw stops the build.
    if let Some(calls) = &js_calls {
        for p in &prepared {
            if let Some(Value::Function(f)) = p.data.get("eleventyDataSchema") {
                // The whole `collections` object can't cross to a function:
                // a schema that reads it is refused instead.
                let mut data = p.data.clone();
                data.shift_remove("collections");
                let mut traps = p.traps().into_owned();
                traps.push((
                    "collections".to_string(),
                    "reads `collections`, which Brrrty doesn't pass to a data schema yet"
                        .to_string(),
                ));
                let _unit = UnitGuard::enter(format!("4 schema {}", p.label()));
                if let Err(e) =
                    calls.data_schema(&Value::Object(Arc::new(data)), &traps, *f, &p.source.shown)
                {
                    report.problems.push(e);
                    return finish(report, strict, start);
                }
            }
        }
    }
    if strict && (has_error(&report) || !layout_refusals.is_empty()) {
        report
            .problems
            .extend(shared_problems(layout_refusals, "layout"));
        return finish(report, strict, start);
    }

    report
        .problems
        .extend(std::mem::take(&mut *lock(&shared.warnings)));
    // Detect outputs that two or more pages claim.
    let mut by_output: BTreeMap<&Path, Vec<&Prepared>> = BTreeMap::new();
    for p in &prepared {
        if let Some(output) = &p.output_rel {
            by_output.entry(output.as_path()).or_default().push(p);
        }
    }
    let mut colliding: BTreeSet<PathBuf> = BTreeSet::new();
    for (output, pages) in &by_output {
        if pages.len() > 1 {
            let list: Vec<String> = pages.iter().map(|p| p.label()).collect();
            report.problems.push(
                Problem::error(
                    codes::OUTPUT_COLLISION,
                    format!(
                        "{} pages write to {}: {}",
                        pages.len(),
                        output.display(),
                        list.join(", ")
                    ),
                )
                .with_path(&pages[0].source.shown)
                .with_help("give each page a unique permalink"),
            );
            colliding.insert(output.to_path_buf());
        }
    }
    // A page that shares its output with another is not written, but its
    // content is still rendered for the pages that read it.
    let writes = |p: &Prepared| {
        p.output_rel
            .as_ref()
            .is_some_and(|o| !colliding.contains(o))
    };
    // A page whose layout Brrrty can't render yet is refused when it would
    // be written; its content still serves the pages that read it.
    let unsupported_layout =
        |p: &Prepared| p.layouts().iter().find_map(|l| l.unrenderable()).cloned();
    if strict && has_error(&report) {
        return finish(report, strict, start);
    }

    crate::trace::phase("collections and data ready");
    crate::trace::note(|| {
        format!(
            "{} values were looked at for collection items",
            remade.looked_at()
        )
    });
    if let Some(c) = &js_calls {
        c.data_done();
    }
    // Render every page's content in 11ty's dependency order, then the
    // layouts, which can read any page's content.
    let transforms_run = |html: &str, page: &Value, base: &Value| {
        entry_fn(html, page, base).map_err(|e| match e {
            FeedError::Failed(why) | FeedError::Unsupported { why, .. } => why,
        })
    };
    let _transforms_guard = transforms_hook.open(&transforms_run);
    // Each JavaScript template's first page's `page`, which 11ty's first
    // render of it keeps as `this.page` for every page.
    let mut first_pages: HashMap<*const Source, &Value> = HashMap::new();
    for p in &prepared {
        if matches!(p.source.engines, Engines::Js(_) | Engines::JsMarkdown(_))
            && let Some(page) = p.data.get("page")
        {
            first_pages.entry(Arc::as_ptr(&p.source)).or_insert(page);
        }
    }
    // The orders to try a page in that depends on the order of the names in
    // `collections`, when 11ty's isn't known.
    let known_lists: BTreeSet<String> = in_orders.keys().cloned().collect();
    for (name, l) in &in_orders {
        brrrty_js::traps::add_collection_lists(name, &l.lists);
    }
    let tried_guards = Mutex::new(Vec::new());
    let guard_tried = |c: &Arc<IndexMap<String, Value>>, whole: bool| {
        // One with every list lacks only what no order gives.
        let lacks =
            !whole || !poisoned.is_empty() || broken.keys().any(|n| !known_lists.contains(n));
        let open = lacks.then(|| open_for(c)).flatten();
        let unordered = (!whole).then(|| unordered_for(c)).flatten();
        lock(&tried_guards).push((open, unordered, watched_for(c)));
    };
    let guard_reordered = |c: &Arc<IndexMap<String, Value>>| guard_tried(c, true);
    let names = order_unknown
        .names
        .as_ref()
        .or(order_unknown.pages.as_ref())
        .filter(|_| tries_orders)
        .map(|why| Names {
            why: why.clone(),
            collections: {
                let mut variants = page_collections
                    .as_ref()
                    .filter(|_| order_unknown.names.is_some())
                    .map(|c| any_order::reordered(c));
                if let Some(variants) = variants.as_mut().filter(|_| !held.is_empty()) {
                    let mut templates: BTreeMap<usize, Vec<any_order::Kept<'_>>> = BTreeMap::new();
                    for ((p, item), &t) in prepared.iter().zip(&page_items).zip(&page_template) {
                        if let (Some(places), Some(item)) = (&p.places, item) {
                            templates
                                .entry(t)
                                .or_default()
                                .push(any_order::Kept { item, places });
                        }
                    }
                    let templates: Vec<_> = templates.into_values().collect();
                    any_order::rearrange(variants, &held, &templates);
                }
                variants
            },
            held: held.clone(),
            unsettled: page_collections
                .as_ref()
                .filter(|_| !in_orders.is_empty())
                .map(|c| any_order::Unsettled {
                    base: c.clone(),
                    max_calls: any_order::max_calls(prepared.len()),
                    max_tries: any_order::max_tries(prepared.len()),
                    traps: Arc::new(
                        known_lists
                            .iter()
                            .map(|n| format!("{}{n}", traps::OPEN_PREFIX))
                            .collect(),
                    ),
                    lists: std::mem::take(&mut in_orders),
                    guard: &guard_tried,
                    made: Mutex::default(),
                }),
        });
    let _names_open: Vec<_> = names
        .iter()
        .flat_map(|n| n.collections.iter().flatten())
        .map(|c| (open_for(c), watched_for(c)))
        .collect();
    let page_traps: Vec<Cow<'_, [(String, String)]>> =
        prepared.iter().map(Prepared::traps).collect();
    let jobs: Vec<ContentPage<'_>> = prepared
        .iter()
        .enumerate()
        .map(|(i, p)| ContentPage {
            job: Job {
                shown: &p.source.shown,
                real: p.source.real.as_deref(),
                body: &p.source.body,
                body_line: p.source.body_line,
                engines: p.source.engines,
                data: &p.data,
                hidden: &p.hidden,
                layouts: p.layouts(),
                feed: p.source.feed.as_deref(),
                first: first_pages.get(&Arc::as_ptr(&p.source)).copied(),
                traps: &page_traps[i],
                gap: gap.as_ref().map(|g| g.why.as_str()),
                in_collections: page_in_collections[i],
                own_keys: &p.source.own_keys,
            },
            template: page_template[i],
            page_number: p.page_number,
            item: page_item[i],
            places: p.places.as_ref(),
            unknown: p.unknown_problem(),
            renderable: content::renderable(&p.data),
            placed: matches!(
                engine_of(&shared, &p.source.shown),
                OrderEngine::Extension(_)
            ),
        })
        .collect();
    let items_withheld = lock(&shared.items_withheld).reasons.clone();
    let state = CollectionsState {
        gap: gap.as_ref(),
        has_config,
        rhai_config: opts.config.file.is_some(),
        poisoned: Some(&poisoned),
        broken: Some(&broken),
        items_withheld: Some(&items_withheld),
    };
    let check = |i: usize, undefined: &BTreeSet<String>| {
        let src = &prepared[i].source;
        missing_data_problem(undefined, &prepared[i].withheld(), &data_dir, state)
            .map(|p| p.with_path(&src.shown))
    };
    // 11ty's content map for the InputPathToUrlTransformPlugin: each template's pages' URLs
    // by input path, `false` (a `permalink: false` page) printed as JavaScript does.
    let content_map_built = {
        let mut map = crate::plugins::input_path_to_url::ContentMap::new(dot_dir(shared.input_rel));
        for input_path in &template_inputs {
            map.known(input_path);
        }
        for p in &prepared {
            let page = p.data.get("page");
            let get = |k: &str| page.map(|pg| pg.get(k));
            let Some(Value::String(input_path)) = get("inputPath") else {
                continue;
            };
            let url = match get("url") {
                Some(Value::String(u)) => u.to_string(),
                _ => "false".to_string(),
            };
            map.push(&input_path, url);
            if p.places.as_ref().is_some_and(any_order::first_varies) {
                map.unplaced(&input_path);
            }
        }
        map
    };
    let _ = shared_map.set(content_map_built);
    if let Some(o) = &opts.config.i18n {
        // In 11ty's order, not the sources': the last `permalink: false` page
        // is the one its URL map keeps.
        let mut ordered: Vec<(usize, &Prepared)> =
            page_template.iter().copied().zip(&prepared).collect();
        ordered.sort_by_key(|(place, _)| *place);
        let pages: Vec<(String, String)> = ordered
            .iter()
            .filter_map(|(_, p)| {
                let page = p.data.get("page")?;
                let Value::String(input_path) = page.get("inputPath") else {
                    return None;
                };
                let url = match page.get("url") {
                    Value::String(u) => u.to_string(),
                    _ => "false".to_string(),
                };
                Some((url, input_path.to_string()))
            })
            .collect();
        let custom: Vec<String> = opts
            .config
            .custom_extensions
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let _ = i18n_map.set(crate::plugins::i18n::LocaleMap::new(
            o.clone(),
            &template_inputs,
            &pages,
            &custom,
        ));
    }
    // Where 11ty's order of the pages is known, a filter may reorder a list they share.
    let mut turns = page_collections
        .as_ref()
        .filter(|_| order_unknown.pages.is_none() && names.is_none() && js_calls.is_some())
        .map(|c| {
            let followed = reorders::Followed {
                collections: c.clone(),
                held: opts
                    .config
                    .collections
                    .iter()
                    .filter(|c| c.holds_list)
                    .map(|c| c.name.clone())
                    .collect(),
                guard: &guard_reordered,
            };
            reorders::Turns::new(followed, jobs.len())
        });
    // One that doesn't may have code that 11ty highlights.
    let all_pages_render =
        !has_error(&report) && report.refused.is_empty() && layout_refusals.is_empty();
    let surely_before = |a: usize, b: usize| match (&add_orders, &order_unknown.pages) {
        (_, None) => page_template[a] < page_template[b],
        (Some(orders), Some(_)) => orders.always_visited_before(page_entry[a], page_entry[b]),
        (None, Some(_)) => false,
    };
    let contents = content::render_all(
        content::With {
            surely_before: &surely_before,
            pipeline: &pipeline,
            names: names.as_ref(),
            check: &check,
            bundles: bundles.as_deref(),
            library_in_order: all_pages_render
                && order_unknown.pages.is_none()
                && names.is_none()
                && highlight.as_ref().is_some_and(|p| p.changes_grammars()),
        },
        highlight.as_ref(),
        &jobs,
        turns.as_mut(),
    );
    if let Some(c) = &js_calls {
        c.contents_done();
    }
    let stale = turns.as_ref().map_or(Vec::new(), |t| t.stale.clone());
    let settled = contents.settled_source();
    // The layouts render once every page's content has: they are given the lists that left.
    let layout_data: Vec<Option<Data>> = prepared
        .iter()
        .map(|p| {
            let turns = turns.as_mut().filter(|t| !t.last.is_empty())?;
            (!p.layouts().is_empty()).then(|| turns.reorders.data(&p.data, &turns.last))
        })
        .collect();
    let turns = turns.map(Mutex::new);
    let layout_moves: Mutex<Vec<LayoutMove>> = Mutex::default();

    // Each result names the page whose problem explains it, if another; a
    // layout Brrrty can't render is reported once for all its pages.
    enum Refused {
        Page(Problem, Option<usize>),
        Layout(Problem),
        /// A JavaScript template gave `undefined`: 11ty writes nothing, and
        /// says nothing. The warning says so.
        Empty(usize, Option<Problem>),
    }
    impl From<(Problem, Option<usize>)> for Refused {
        fn from((p, other): (Problem, Option<usize>)) -> Refused {
            Refused::Page(p, other)
        }
    }
    type Written = Result<(usize, u64), Refused>;
    // Every page is rendered before any is written: highlighting may only
    // now have met a language that changes grammars, which the scan didn't
    // see, and then the build is redone instead.
    type Ready<'p> = Result<(usize, PathBuf, String, &'p Path, LayoutDrawn), Refused>;
    // A survey records a page refused for another page's missing content as needing that
    // page, not as a blocker of its own.
    let note = |log: &Log, shown: &Path, p: &Problem, other: Option<usize>| match other {
        Some(j) => log.needs(shown, p, &prepared[j].source.shown),
        None => log.problem(shown, p),
    };
    let content_map = opts
        .config
        .input_path_to_url
        .then(|| shared_map.get())
        .flatten();
    let no_writes = crate::templates::Writes::default();
    /// What the renders of one page's layouts read.
    #[derive(Default)]
    struct LayoutNotes {
        through: std::cell::RefCell<traps::Reads>,
        /// They may have read the collections where Brrrty doesn't see it.
        unseen: std::cell::Cell<bool>,
        /// By layout, in the last render.
        chain: std::cell::RefCell<Vec<crate::render::LayoutReads>>,
    }
    let has_js_layout = |p: &Prepared| {
        let js = |l: &Arc<LayoutFile>| matches!(l.kind, crate::layout::Kind::Js(_));
        p.layouts().iter().any(js)
    };
    let run_layouts =
        |i: usize, job: &Job<'_>, content: &Value, follow: bool, notes: &LayoutNotes| {
            let p = &prepared[i];
            // A JavaScript layout may read the collections, in Node.
            let may_read = has_js_layout(p);
            let mut tries = 0;
            // Each try is a render of its own to the replay check.
            let _unit = names
                .is_some()
                .then(|| UnitGuard::enter_layouts(format!("6 layout {}", p.label()), i));
            let _own = brrrty_js::functions::OwnPageGuard::enter(job.data);
            let _guard = traps::install(settled.clone());
            // A function that reads an item's content the worker wasn't sent
            // yet reads it as pending; every page has rendered by now, so the
            // layouts run again, with the content sent this time.
            loop {
                let before = traps::swap_reads(Default::default());
                let handed = traps::swap_handed(false);
                let unnamed = traps::swap_unnamed(false);
                let others = traps::swap_reorders(follow.then(Vec::new));
                traps::swap_item_data(turns.is_some());
                let adding = bundles.as_deref().map(|b| b.start(Render::Layouts(i)));
                notes.chain.borrow_mut().clear();
                let rendered = pipeline.layouts(
                    job,
                    content,
                    contents.reversed(i),
                    contents.writes(i).unwrap_or(&no_writes),
                    &mut notes.chain.borrow_mut(),
                );
                drop(adding);
                notes.through.borrow_mut().add(traps::swap_item_data(false));
                let made = traps::swap_reorders(others).unwrap_or_default();
                let unseen = traps::swap_handed(handed) || may_read;
                let unnamed = traps::swap_unnamed(unnamed);
                notes.unseen.set(notes.unseen.get() || unnamed);
                // What this render read, then back with what came before.
                let mine = traps::swap_reads(Default::default());
                let held = names
                    .as_ref()
                    .is_some_and(|n| n.shows(&mine) || unseen && !n.held.is_empty());
                let mut all = before;
                all.add(mine);
                traps::swap_reads(all);
                let reads = traps::take_item_reads();
                if reads.iter().any(|(_, o)| *o == Outcome::Pending) && tries < 2 {
                    tries += 1;
                    continue;
                }
                let attempt = Attempt {
                    result: rendered,
                    reads,
                    held,
                    more: (),
                };
                break (attempt, made);
            }
        };
    /// A page in whose layouts a filter reordered a list, to be rendered once more: do they give the
    /// same from the order they left? 11ty makes no such render, so it waits until every page is done.
    struct Repeat {
        page: usize,
        /// What the page gave, unless that failed.
        first: Option<(String, Option<Value>)>,
        added: Option<crate::plugins::bundle::Added>,
        /// `None` when what they did can't be followed.
        left: Option<(LayoutMove, Data)>,
    }
    let repeats: Mutex<Vec<Repeat>> = Mutex::default();
    let added = |i: usize| bundles.as_deref().map(|b| b.added(Render::Layouts(i)));
    let layout_job = |i: usize| Job {
        data: layout_data[i].as_ref().unwrap_or(jobs[i].job.data),
        ..jobs[i].job
    };
    let pages: Vec<usize> = (0..prepared.len())
        .filter(|&i| writes(&prepared[i]))
        .collect();
    // With many pages, the last of the config's transforms run once every page's layouts have: the
    // order check can then run them at the same time.
    let apart = last_stage(&opts.config).is_some()
        && pages.len() >= APART_FROM
        && js_calls.as_ref().is_some_and(|c| c.can_plan(&[]));
    // By page, the render those transforms belong to, and whether they are given a Buffer.
    let rests: Vec<OnceLock<(brrrty_js::functions::Unit, bool)>> =
        (0..prepared.len()).map(|_| OnceLock::new()).collect();
    let transform_failed = |f: TransformFail, shown: &Path| {
        let mut problem = Problem::error(f.code, f.message).with_path(shown);
        if let Some(help) = f.help {
            problem = problem.with_help(help);
        }
        if let Some(log) = log {
            log.problem(shown, &problem);
        }
        Refused::Page(problem, None)
    };
    // `wait`: the last transforms don't run here. `passed` is called when the layouts have run.
    let layouts = |i: usize, wait: bool, passed: &dyn Fn()| -> Ready<'_> {
        let p = &prepared[i];
        crate::data::page_begins();
        let _unit = UnitGuard::enter_layouts(format!("6 layout {}", p.label()), i);
        let _own = brrrty_js::functions::OwnPageGuard::enter(&p.data);
        let draws = PageGuard::enter(&p.source.shown, format!("layout {}", p.label()));
        if let Some(problem) = unsupported_layout(p) {
            // A survey also records what the page's content would have been refused for.
            if let Some(log) = log {
                log.problem(&p.source.shown, &problem);
                if let Err((hidden, other)) = contents.content(i) {
                    note(log, &p.source.shown, &hidden, other);
                }
            }
            return Err(Refused::Layout(problem));
        }
        let src = &p.source;
        let shown = &src.shown;
        let output_rel = p.output_rel.as_deref().unwrap_or(Path::new(""));
        let Some(dest) = contained_output_path(&out, output_rel) else {
            return Err(Refused::Page(
                Problem::error(
                    codes::OUTPUT_ESCAPES,
                    format!(
                        "{} would be written outside the output folder",
                        output_rel.display()
                    ),
                )
                .with_path(shown),
                None,
            ));
        };
        let content = contents.content(i).inspect_err(|(p, other)| {
            if let Some(log) = log {
                note(log, shown, p, *other);
            }
        })?;
        // A JavaScript layout may read the collections, in Node.
        let may_read = has_js_layout(p);
        let notes = LayoutNotes::default();
        let run = |job: &Job<'_>, follow| run_layouts(i, job, content, follow, &notes);
        // Layouts that reorder a list are checked (see [`crate::reorders`]).
        let render = |job: &Job<'_>| {
            let Some(turns) = &turns else {
                return run(job, false).0;
            };
            let (first, made) = run(job, true);
            if made.is_empty() {
                return first;
            }
            // Its lists were its own, so this is what 11ty gives, whatever it would give next.
            // Nothing runs again: that could change what the site's code keeps.
            if made.iter().any(|r| r.by_render) {
                let mut turns = lock(turns);
                let last = turns.last.clone();
                let all = made.iter().all(|r| r.by_render);
                let unit = brrrty_js::functions::unit().map(|u| u.id);
                if let (true, Some(unit)) = (all, unit)
                    && let Some(mut moved) = turns.reorders.layout_move(i, &last, &made)
                {
                    moved.rendered = Some(Rendered {
                        unit,
                        layouts: notes.chain.take(),
                    });
                    lock(&layout_moves).push(moved);
                    return first;
                }
                let why = "a layout of this page changes the data it is given (it sorts or reverses a list in place), which 11ty's other layouts then see changed; Brrrty can't follow that here";
                traps::note_shared_write(traps::SharedWrite {
                    by: Writer::Page(i),
                    why: why.to_string(),
                    function: None,
                    handed: Vec::new(),
                    collections: Vec::new(),
                    every_collection: false,
                    required: false,
                    values: made.iter().map(|r| Value::Array(r.list.clone())).collect(),
                    dates: Vec::new(),
                    other: false,
                });
                let problem = Problem::error(codes::DATA_UNSUPPORTED, why)
                    .with_path(shown)
                    .with_help("Sort or reverse a copy (`[...list].reverse()`).");
                return Attempt {
                    result: Err((problem, Default::default())),
                    ..first
                };
            }
            let left = {
                let mut turns = lock(turns);
                let last = turns.last.clone();
                turns.reorders.layout_move(i, &last, &made).map(|m| {
                    let data = turns.reorders.data(&p.data, &m.left);
                    (m, data)
                })
            };
            let gave = first.result.as_ref().ok();
            lock(&repeats).push(Repeat {
                page: i,
                first: gave.map(|o| (o.html.clone(), o.js.clone())),
                added: added(i),
                left,
            });
            first
        };
        let places = p.places.as_ref().filter(|_| !p.layouts().is_empty());
        let Attempt {
            result: rendered,
            reads,
            ..
        } = any_order::render(names.as_ref(), &layout_job(i), places, render);
        let mut drawn = draws.finish();
        let seen = drawn.reads.clone();
        drawn.touched |= may_read;
        drawn.reads.all |= may_read;
        let layout_drawn = LayoutDrawn {
            drawn,
            seen,
            unseen: notes.unseen.get(),
            through: notes.through.take(),
            reads: reads
                .iter()
                .filter_map(|(id, _)| contents.page_of(*id))
                .collect(),
            inside: match &rendered {
                Ok(r) => r.writes.inside().map(str::to_string).collect(),
                Err(_) => Vec::new(),
            },
        };
        if let Some(j) = reads
            .iter()
            .find(|(_, o)| *o == Outcome::Refused)
            .and_then(|(id, _)| contents.page_of(*id))
        {
            let problem = contents.needs_problem(i, j);
            if let Some(log) = log {
                note(log, shown, &problem, Some(j));
            }
            return Err(Refused::Page(problem, Some(j)));
        }
        // A read of something Brrrty can't give is why the layouts failed,
        // not the error the missing value caused.
        let mut rendered = rendered.map_err(|(p, undefined)| {
            let p = check(i, &undefined).unwrap_or(p);
            if let Some(log) = log {
                log.problem(shown, &p);
            }
            (p, None)
        })?;
        // 11ty's HTML pass (posthtml) prints the `undefined` of a template (a custom extension's
        // `compile`, an `.11ty.js` `render`) as text, so
        // the page is written with it; without such a pass nothing is written.
        if matches!(rendered.js, Some(Value::Undefined))
            && html_pass_runs(
                &opts.config,
                bundles.as_deref(),
                content_map,
                p.page_extension(),
            )
        {
            if opts
                .config
                .js_transforms
                .iter()
                .any(|t| t.stage == crate::options::TransformStage::First)
            {
                let (what, func) = if opts
                    .config
                    .custom_extension(&prepared[i].source.input_path)
                    .is_some()
                {
                    ("custom template's", "compile")
                } else {
                    ("template's", "render")
                };
                let p = Problem::error(
                        codes::JS_DATA_FUNCTION,
                        format!("this {what} `{func}` gave `undefined`: 11ty hands a real `undefined` to the config's integer-named transforms, and Brrrty can't run them on it"),
                    )
                    .with_path(shown)
                    .with_help(format!("Return a string from `{func}`, or `permalink: false` to keep the page out of the output."));
                if let Some(log) = log {
                    log.problem(shown, &p);
                }
                return Err(Refused::Page(p, None));
            }
            rendered.html = "undefined".to_string();
            rendered.js = None;
        }
        // What a JavaScript template or layout gave, when it isn't text.
        if let Some(value) = &rendered.js {
            if matches!(value, Value::Undefined) {
                // A custom template whose `compile` returned `undefined` is skipped on
                // purpose (the documented way to leave Sass partials out): no warning.
                let input_path = &prepared[i].source.input_path;
                if opts.config.custom_extension(input_path).is_some() {
                    return Err(Refused::Empty(i, None));
                }
                let p = Problem::warning(
                        codes::JS_TEMPLATE_EMPTY,
                        "this template's `render` gave `undefined`, so no file is written for it, as in 11ty (which says nothing)",
                    )
                    .with_path(shown)
                    .with_help("Return a string, or set `permalink: false` to keep the page out of the output on purpose.");
                return Err(Refused::Empty(i, Some(p)));
            }
            let p = Problem::error(
                    codes::JS_TEMPLATE_VALUE,
                    format!(
                        "this template's `render` gave {}, which 11ty can't write: it stops the whole build (\"The return value from the render function for the 11ty.js template was not a String or Buffer\")",
                        js_kind(value)
                    ),
                )
                .with_path(shown)
                .with_help("Return a string, or give the page a layout, which prints what `render` gave.");
            if let Some(log) = log {
                log.problem(shown, &p);
            }
            return Err(Refused::Page(p, None));
        }
        if let Some(problem) =
            missing_data_problem(&rendered.undefined, &p.withheld(), &data_dir, state)
        {
            let problem = problem.with_path(shown);
            if let Some(log) = log {
                log.problem(shown, &problem);
            }
            return Err(Refused::Page(problem, None));
        }
        if let Some(problem) = unported {
            if let Some(log) = log {
                log.problem(shown, problem);
            }
            return Err(Refused::Page(problem.clone(), None));
        }
        // The transform pass 11ty runs on a written page: see `run_transforms`.
        let page = p.data.get("page").cloned().unwrap_or(Value::Undefined);
        // 11ty hands the page's first transform the Buffer its render resolved to, unless a
        // layout wrapped it.
        let buffer = p.layouts().is_empty() && contents.buffered(i);
        let on = TransformPage {
            page: &page,
            output_path: p.transform_path(&page),
            base_href: Value::Undefined,
        };
        passed();
        let html = first_transforms(
            &opts.config,
            bundles.as_deref(),
            content_map,
            rendered.html,
            &on,
            p.page_extension(),
            false,
            buffer,
        )
        .and_then(|(html, buffer)| {
            if wait && let Some(unit) = brrrty_js::functions::unit() {
                let _ = rests[i].set((unit, buffer));
                return Ok(html);
            }
            last_transforms(
                &opts.config,
                bundles.as_deref(),
                html,
                &on,
                false,
                buffer,
                None,
            )
        })
        .map_err(|f| transform_failed(f, shown))?;
        Ok((i, dest, html, shown.as_path(), layout_drawn))
    };
    let has_image =
        |i: usize| matches!(contents.content(i), Ok(Value::String(s)) if s.contains("<img"));
    let lay_out = |pages: &[usize], wait: bool| -> Vec<Ready<'_>> {
        // A posthtml plugin may wait (eleventy-img's transform does, for its images), and so may
        // the config's transforms, where they run here.
        let transforms = !wait && last_stage(&opts.config).is_some();
        let waits = opts.config.js_posthtml.is_some() || transforms;
        // Images are encoded beside Node's own work, so the pages that have some get to their
        // transforms before the others start: else the build may end with nothing to do but wait
        // for one (a page's every call waits behind what the other pages keep Node busy with). In
        // 11ty all pages are on their way together. A single render thread keeps to 11ty's order.
        if waits && rayon::current_num_threads() > 1 {
            let (first, rest): (Vec<_>, Vec<_>) =
                (pages.iter().copied().enumerate()).partition(|&(_, i)| has_image(i));
            if !first.is_empty() && !rest.is_empty() {
                let run = |i, passed: &dyn Fn()| layouts(i, wait, passed);
                return collect_first(first, rest, js_calls.clone(), run);
            }
        }
        let laid = pages.par_iter().map(|&i| layouts(i, wait, &|| ()));
        if waits {
            collect_waiting(laid, js_calls.clone())
        } else {
            laid.collect()
        }
    };
    crate::data::pages_begin(pages.len());
    let ready = if apart {
        // The page after its last transforms, called when it is their turn.
        let last = |r, turn: Option<Turn>| {
            let (i, dest, html, shown, drawn): (usize, PathBuf, String, &Path, LayoutDrawn) = r;
            let Some((unit, buffer)) = rests[i].get() else {
                return Ok((i, dest, html, shown, drawn));
            };
            let p = &prepared[i];
            let _unit = UnitGuard::resume(unit);
            let _own = brrrty_js::functions::OwnPageGuard::enter(&p.data);
            let page = p.data.get("page").cloned().unwrap_or(Value::Undefined);
            let on = TransformPage {
                page: &page,
                output_path: p.transform_path(&page),
                base_href: Value::Undefined,
            };
            let html = last_transforms(
                &opts.config,
                bundles.as_deref(),
                html,
                &on,
                false,
                *buffer,
                turn,
            )
            .map_err(|f| transform_failed(f, shown))?;
            Ok((i, dest, html, shown, drawn))
        };
        let plan = |(i, _, html, _, _): &(usize, PathBuf, String, &Path, LayoutDrawn)| {
            let (Some((unit, buffer)), p) = (rests[*i].get(), &prepared[*i]) else {
                return;
            };
            let _unit = UnitGuard::resume(unit);
            let _own = brrrty_js::functions::OwnPageGuard::enter(&p.data);
            let page = p.data.get("page").cloned().unwrap_or(Value::Undefined);
            let on = TransformPage {
                page: &page,
                output_path: p.transform_path(&page),
                base_href: Value::Undefined,
            };
            let stage = last_stage(&opts.config);
            if let Some(t) = stage.and_then(|s| transforms_at(&opts.config, s).next()) {
                (t.plan)(html, &on, *buffer);
            }
        };
        let plans = || {
            let stage = last_stage(&opts.config);
            (stage.and_then(|s| transforms_at(&opts.config, s).next())).is_some_and(|t| (t.plans)())
        };
        let unit =
            |r: &(usize, PathBuf, String, &Path, LayoutDrawn)| rests[r.0].get().map(|(u, _)| u.id);
        last_transforms_of(&pages, lay_out, js_calls.clone(), unit, plans, plan, last)
    } else {
        lay_out(&pages, false)
    };
    let repeats = repeats.into_inner().unwrap_or_else(|e| e.into_inner());
    let refused: HashMap<usize, Problem> = repeats
        .into_par_iter()
        .filter_map(|r| {
            let (i, p) = (r.page, &prepared[r.page]);
            let content = contents.content(i).ok()?;
            let label = format!("layout {}", p.label());
            let _unit = UnitGuard::enter_layouts(format!("6 {label}"), i);
            // Nothing it gives is used, so its calls aren't the replay check's either.
            if let Some(u) = brrrty_js::functions::unit() {
                brrrty_js::functions::supersede(u.id);
            }
            let _draws = PageGuard::enter(&p.source.shown, label);
            let notes = LayoutNotes::default();
            let job = layout_job(i);
            if let Some((moved, data)) = r.left {
                let (again, more) = run_layouts(i, &Job { data: &data, ..job }, content, true, &notes);
                let same = more.is_empty()
                    && matches!((&r.first, &again.result), (Some((html, js)), Ok(b)) if *html == b.html && *js == b.js)
                    && r.added == added(i);
                if same {
                    lock(&layout_moves).push(moved);
                    return None;
                }
            }
            // Refused as any other change to the data, which the pages that show the list hear of.
            let problem = match run_layouts(i, &job, content, false, &notes).0.result {
                Err((problem, undefined)) => check(i, &undefined).unwrap_or(problem),
                Ok(_) => Problem::error(
                    codes::DATA_UNSUPPORTED,
                    "a layout of this page reorders a list in place in some of its renders and not in others, which Brrrty can't follow",
                )
                .with_path(&p.source.shown)
                .with_help("Sort a copy in the filter (`[...list].sort()`)."),
            };
            Some((i, problem))
        })
        .collect();
    let mut ready = ready;
    for r in ready.iter_mut() {
        if let Ok((i, ..)) = r
            && let Some(problem) = refused.get(i)
        {
            if let Some(log) = log {
                log.problem(&prepared[*i].source.shown, problem);
            }
            *r = Err(Refused::Page(problem.clone(), None));
        }
    }
    crate::trace::phase("pages rendered");
    if let Some(plugin) = &highlight {
        let unforeseen = plugin.unforeseen();
        if !unforeseen.is_empty() {
            *again = unforeseen;
            return report;
        }
    }
    // What a page counted is in its item's `data` in 11ty.
    let mut more = false;
    for (i, p) in prepared.iter().enumerate() {
        let Some(writes) = contents.writes(i).filter(|_| page_in_collections[i]) else {
            continue;
        };
        for (key, tag) in writes.counters() {
            // A read of a key the page has isn't noted.
            if !p.data.contains_key(key) && !traps::item_data_missed(key) {
                continue;
            }
            let own = counted.entry((p.source.shown.clone(), p.page_number));
            more |= own.or_default().insert(key.to_string(), tag).is_none();
        }
    }
    if more {
        *learns = true;
        return report;
    }
    // Every template has rendered. One that looked at a property a call set on a collection item saw
    // the item without it (see `itemDrops` in the worker).
    if let (Some(c), Some(why)) = (&js_calls, traps::item_write_seen()) {
        c.item_write_seen(&why);
        report.problems.extend(js_stop(js_calls.as_ref()));
        return finish(report, strict, start);
    }
    // Which pages 11ty writes differently on every build.
    let mut layout_drawn: Vec<Option<LayoutDrawn>> = (0..prepared.len()).map(|_| None).collect();
    for (i, _, _, _, d) in ready.iter_mut().flatten() {
        layout_drawn[*i] = Some(std::mem::take(d));
    }
    // What the templates of a page read of their data.
    let site = || crate::scan::Site {
        langs: &langs,
        own: (opts.config.js_filters.iter().map(|f| f.name.clone()))
            .chain(opts.config.js_shortcodes.iter().map(|s| s.name.clone()))
            .chain(
                opts.config
                    .js_liquid_shortcodes
                    .iter()
                    .map(|s| s.name.clone()),
            )
            .collect(),
    };
    let page_reads = std::cell::RefCell::new(PageReads::new(site()));
    // A computed function's list or object that changed after its call has its old value here, so
    // the build stops where a page shows its key (brrrty#1388).
    if let Some(c) = &js_calls {
        let mut reads = PageReads::showing(site());
        let plain = PlainReads {
            collections: page_collections.as_deref(),
            items: page_item.iter().flatten().copied().collect(),
            written: &item_keys,
        };
        c.check_returned(|changed| {
            let mut shows = |i: usize, key: &str| {
                let source = &prepared[i].source;
                let own = reads.page(&source.engines, source.real.as_deref(), &source.body);
                let layouts = reads.layouts(prepared[i].layouts());
                [(own, false), (layouts, true)]
                    .into_iter()
                    .any(|(paths, layouts)| {
                        let by_functions = traps::vars_read(i, layouts);
                        let name = key.split('.').next().unwrap_or(key);
                        by_functions.all
                            || by_functions.reads(name)
                            || paths.is_none_or(|p| p.iter().any(|p| may_show(p, key, &plain)))
                    })
            };
            let shown = changed.iter().find(|(key, _)| {
                // A function may get the items from anywhere, a pagination over them say, so
                // what it read of their data is told by the worker, not by the templates.
                traps::item_vars_read(key.split('.').next().unwrap_or(key))
                    || (0..prepared.len()).any(|i| shows(i, key))
            });
            shown.map(|(_, why)| why.clone())
        });
    }
    // Which pages can show a list, whoever changed it.
    let mut reach = Reach::new(page_collections.clone().unwrap_or_default());
    let mut layout_moves = layout_moves.into_inner().unwrap_or_else(|e| e.into_inner());
    // A function whose results depended on the order of calls makes any
    // page's result from it differ from 11ty's: write nothing.
    let mut lacks_check = false;
    let stale_layouts = reorders::prove(
        &mut layout_moves,
        |i| {
            Some(View {
                data: &prepared[i].data,
                reads: &|_| true,
                through: &layout_drawn[i].as_ref()?.through,
            })
        },
        &mut reach,
        |left| {
            // Whether a page is refused is for the check to say.
            if !left.is_empty() && opts.js.order_check && needs_check(&root, rerun) {
                lacks_check = true;
                return left.to_vec();
            }
            (js_calls.as_ref())
                .map_or_else(Vec::new, |c| c.verify(left, texts.as_deref(), js_hooks))
        },
    );
    if lacks_check {
        return finish(report, strict, start);
    }
    let stop = js_stop(js_calls.as_ref());
    if !stop.is_empty() {
        report.problems.extend(stop);
        return finish(report, strict, start);
    }
    // For the record of the order check, which a build with the check turned off doesn't keep. Before
    // Node 22.15 the list takes a while to make.
    if opts.js.order_check {
        report.js_loaded = js_calls.as_ref().and_then(|c| c.loaded());
    }
    if let Some(c) = &js_calls {
        for p in c.reads(js_hooks) {
            if p.is_relative() {
                opts.config.reads.add(p);
            }
        }
    }
    // A page's call may have added the first `after` handler.
    let late =
        opts.config.js_late_events.as_ref().filter(|_| {
            !mode.dry_run && !mode.survey && js_calls.is_some() && !report.has_errors()
        });
    let events = events.or_else(|| match late.map(|l| (l, (l.added)())) {
        Some((l, Ok(true))) => Some(&l.events),
        Some((_, Err(why))) => {
            report
                .problems
                .push(Problem::error(codes::CONFIG_ERROR, why));
            None
        }
        _ => None,
    });
    let _keeping = js_calls
        .as_ref()
        .filter(|_| !mode.dry_run && !mode.survey && !report.has_errors())
        .and_then(|c| c.keep_calls());
    // Nothing more is asked of the JavaScript runtime: it winds down while
    // the pages are written.
    // With `after` handlers to run, it stays up until the pages are written.
    let mut _closing = js_calls
        .as_ref()
        .filter(|_| events.is_none())
        .map(|c| c.close());
    // A call that changed the data it was given was refused, but 11ty keeps the change for
    // the pages after it: one of those that reads the collections (which hold the data) may
    // show it, so it is refused too rather than written with the unchanged data.
    //
    // The layouts of all pages render side by side in 11ty, after every page's content. One that
    // reorders a list (`layout_moves`) is fine where every other layout that reads it leaves it in
    // the same order.
    let mut turns = turns.map(|t| t.into_inner().unwrap_or_else(|e| e.into_inner()));
    for r in ready.iter_mut() {
        let Ok((i, _, _, shown, _)) = r else { continue };
        let (i, shown) = (*i, *shown);
        let Some(turns) = &mut turns else { break };
        // What reaches a list another way than the pages' own data and collections shows it in
        // another order than 11ty does (see `Turns::reached`).
        let kept = layout_moves
            .iter()
            .find(|m| m.page == i && !turns.reorders.layout_move_holds(m));
        let what = if let Some(m) = kept {
            format!(
                "{} sorts a list in place that a function was given before and may have kept, and 11ty shows that function the new order",
                m.function.as_deref().unwrap_or("a function")
            )
        } else if stale_layouts.contains(&i) {
            "one of its layouts sorts or reverses a list in place that another of them reads, and 11ty shows that one the new order".to_string()
        } else if let Some((_, f)) = stale.iter().find(|(j, _)| *j == i) {
            format!(
                "it reads a list through the `data` of a collection item, and {} sorts that list in place",
                f.as_deref().unwrap_or("a function")
            )
        } else if let Some(l) = &layout_drawn[i]
            && turns.reorders.layout_through(&turns.last, &l.through)
        {
            "its layout reads a list through the `data` of a collection item, and a function sorts that list in place on another page".to_string()
        } else {
            continue;
        };
        let problem = Problem::error(
            codes::DATA_UNSUPPORTED,
            format!("{what}: Brrrty can't follow that order there"),
        )
        .with_path(shown)
        .with_help("Sort a copy in the filter (`[...list].sort()`).");
        if let Some(log) = log {
            log.problem(shown, &problem);
        }
        *r = Err(Refused::Page(problem, None));
    }
    if !layout_moves.is_empty() {
        for r in ready.iter_mut() {
            let Ok((i, _, _, shown, _)) = r else { continue };
            let (i, shown) = (*i, *shown);
            let Some(drawn) = layout_drawn[i]
                .as_ref()
                .filter(|_| !prepared[i].layouts().is_empty())
            else {
                continue;
            };
            let view = View {
                data: &prepared[i].data,
                reads: &|n| drawn.shows(n),
                through: &drawn.through,
            };
            let own = layout_moves.iter().find(|m| m.page == i);
            let Some((m, name)) = layout_moves
                .iter()
                .filter(|m| m.page != i)
                .find_map(|m| Some((m, m.differs(own, &view, &mut reach)?)))
            else {
                continue;
            };
            let problem = Problem::error(
                codes::DATA_UNSUPPORTED,
                format!(
                    "{} the collection `{name}`, and a layout of {} sorts it in place with {}: 11ty renders the layouts of all pages side by side, so which order this page shows isn't known",
                    if drawn.shows(name) {
                        "a layout of this page reads"
                    } else {
                        "the data of this page holds"
                    },
                    prepared[m.page].source.shown.display(),
                    m.function.as_deref().unwrap_or("a function")
                ),
            )
            .with_path(shown)
            .with_help("Sort a copy in the filter (`[...list].sort()`).");
            if let Some(log) = log {
                log.problem(shown, &problem);
            }
            *r = Err(Refused::Page(problem, None));
        }
    }
    // What a tag wrote inside an object of its page's data is there for whatever reads that object
    // later: through the collections, or where the site's code kept it. Which page wrote it is known
    // here, and not who read it when: so the page is refused if anything did, as for a write to the
    // key itself. Looked at again once the `eleventy.after` handlers have run.
    let inside_writes: Vec<(usize, Vec<String>)> = (0..prepared.len())
        .filter_map(|i| {
            let in_layouts = layout_drawn[i].iter().flat_map(|l| &l.inside).cloned();
            let keys: Vec<String> = contents
                .writes(i)
                .into_iter()
                .flat_map(|w| w.inside().map(str::to_string).collect::<Vec<_>>())
                .chain(in_layouts)
                .collect();
            (!keys.is_empty()).then_some((i, keys))
        })
        .collect();
    let read_elsewhere = |i: usize, keys: &[String]| -> Option<Problem> {
        let kept = || match prepared[i].data.get("page").map(|p| p.get("inputPath")) {
            Some(Value::String(path)) => traps::kept_write_read(&path),
            // value-wildcard-ok: every page has one, and one that hasn't can't be asked about
            _ => true,
        };
        let through = keys
            .iter()
            .find(|k| page_in_collections[i] && traps::item_key_read(k));
        let why = match through {
            Some(key) => format!(
                "a tag here writes inside `{key}` in the page's data, which is read through `collections` in this site"
            ),
            None if kept() => format!(
                "a tag here writes inside `{}` in the page's data, and the site's code keeps an object from there that it reads later, where 11ty shows the change",
                keys.join("`, `")
            ),
            None => return None,
        };
        Some(
            Problem::error(codes::DATA_UNSUPPORTED, why)
                .with_path(&prepared[i].source.shown)
                .with_help(crate::render::WRITES_INSIDE_HELP),
        )
    };
    let mut unwritten_refusals: Vec<Problem> = Vec::new();
    for (i, keys) in &inside_writes {
        let Some(problem) = read_elsewhere(*i, keys) else {
            continue;
        };
        if let Some(log) = log {
            log.problem(&prepared[*i].source.shown, &problem);
        }
        let of = |r: &&mut Ready<'_>| matches!(r, Ok((j, ..)) if j == i);
        match ready.iter_mut().find(of) {
            Some(r) => *r = Err(Refused::Page(problem, None)),
            // 11ty renders a page without output too.
            None if !writes(&prepared[*i]) => unwritten_refusals.push(problem),
            None => {}
        }
    }
    // Marks the pages that show the content of a marked one too.
    let mark_readers = |shown_in: &mut Vec<bool>| {
        loop {
            let more: Vec<usize> = (0..prepared.len())
                .filter(|&i| !shown_in[i])
                .filter(|&i| {
                    let read = contents.random(i).map_or(&[][..], |(_, read)| read);
                    read.iter().any(|&j| shown_in[j])
                })
                .collect();
            if more.is_empty() {
                break;
            }
            for i in more {
                shown_in[i] = true;
            }
        }
    };
    // 11ty takes a page's layout from its data when it renders. Its content is as it was.
    for r in ready.iter_mut() {
        let Ok((i, _, _, shown, _)) = r else { continue };
        if !prepared[*i].lost.iter().any(|(k, _)| k == "layout") {
            continue;
        }
        let Some(problem) = check(*i, &BTreeSet::from(["layout".to_string()])) else {
            continue;
        };
        if let Some(log) = log {
            log.problem(shown, &problem);
        }
        *r = Err(Refused::Page(problem, None));
    }
    // What a refused call wrote onto a page isn't there, and a function that read it wasn't told.
    if prepared.iter().any(|p| !p.lost.is_empty()) {
        let key_of = |i: usize| prepared[i].lost_key_read(i, false);
        let mut lacking: Vec<bool> = (0..prepared.len()).map(|i| key_of(i).is_some()).collect();
        mark_readers(&mut lacking);
        for r in ready.iter_mut() {
            let Ok((i, _, _, shown, _)) = r else { continue };
            let (i, shown) = (*i, *shown);
            let of_layouts = layout_drawn[i].as_ref().map_or(&[][..], |l| &l.reads);
            let of_layouts = of_layouts.iter().find(|&&j| lacking[j]);
            let problem = match key_of(i).or_else(|| prepared[i].lost_key_read(i, true)) {
                Some(key) => check(i, &BTreeSet::from([key.clone()])),
                None if lacking[i] || of_layouts.is_some() => Some(
                    Problem::error(
                        codes::DATA_UNSUPPORTED,
                        "this page shows the content of one that reads what a refused function wrote",
                    )
                    .with_path(shown)
                    .following("Fix the problem reported above."),
                ),
                None => None,
            };
            let Some(problem) = problem else { continue };
            if let Some(log) = log {
                log.problem(shown, &problem);
            }
            *r = Err(Refused::Page(problem, None));
        }
    }
    // A page that rendered in the end wasn't refused: the call was made again, with the content of
    // other pages it had read too early.
    let mut shared_writes = traps::shared_writes();
    if !shared_writes.is_empty() {
        let rendered: HashSet<usize> = ready.iter().flatten().map(|(i, ..)| *i).collect();
        shared_writes.retain(|w| w.by.page().is_none_or(|page| !rendered.contains(&page)));
    }
    let content_paths = |i: usize| {
        let source = &prepared[i].source;
        let mut reads = page_reads.borrow_mut();
        reads.page(&source.engines, source.real.as_deref(), &source.body)
    };
    // Its length alone gives nothing of the collection that a call could change.
    let only_the_length = |i: usize, name: &str| {
        let by_functions = traps::vars_read(i, false);
        !by_functions.reads("collections")
            && content_paths(i).is_some_and(|paths| {
                let mut of = paths.iter().filter(|p| p[0] == "collections").peekable();
                of.peek().is_some()
                    && of.all(|p| match p.get(1) {
                        Some(n) if n == name => p.get(2).is_some_and(|k| k == "length"),
                        Some(_) => true,
                        None => false,
                    })
            })
    };
    // Whether page `i` may render after `page`: any may where 11ty's order isn't known.
    let may_follow = |i: usize, by: Writer| match by {
        Writer::Data => true,
        Writer::Page(page) => i > page || order_unknown.pages.is_some() && i != page,
    };
    let shown_of = |by: Writer| match by {
        Writer::Data => "a computed value".to_string(),
        Writer::Page(page) => prepared[page].source.shown.display().to_string(),
    };
    // 11ty goes on to the page's later calls, and they may change what they are handed. They
    // aren't run, which would give a function a value that is missing or old (brrrty#1440): the
    // templates are read instead.
    let mut later = HashMap::new();
    for i in shared_writes.iter().filter_map(|w| w.by.page()) {
        later.entry(i).or_insert_with(|| {
            let p = &prepared[i];
            // With its content made, it was refused in its layouts.
            let chain = contents.random(i).is_some().then(|| p.layouts());
            let mut reads = page_reads.borrow_mut();
            let handed = reads.handed(
                &p.source.engines,
                p.source.real.as_deref(),
                &p.source.body,
                chain,
            );
            handed
                .iter()
                .filter_map(|h| crate::shared_writes::later(&p.data, h))
                .collect()
        });
    }
    let shared_calls = crate::shared_writes::changes(
        shared_writes,
        later,
        &crate::shared_writes::Shared {
            global: &shared.global,
            collections: page_collections.as_ref(),
            made: &|list| turns.as_ref().and_then(|t| t.reorders.made(list)),
            item_reads: turns.is_some(),
            page_data: &|i| &prepared[i].data,
            reads: &|i, name| {
                // The layouts of a refused page may have none to tell.
                let layouts = match &layout_drawn[i] {
                    Some(l) => l.shows(name),
                    None => !prepared[i].layouts().is_empty(),
                };
                layouts || contents.shows(i, name) && !only_the_length(i, name)
            },
            folders: dir_data.ran_data().collect(),
            template: &|i| Arc::as_ptr(&prepared[i].source) as usize,
        },
    );
    if !shared_calls.is_empty() {
        for r in ready.iter_mut() {
            let Ok((i, _, _, shown, _)) = r else { continue };
            let (i, shown) = (*i, *shown);
            let content_reads =
                |name: &str| prepared[i].drawn.reads.reads(name) || contents.shows(i, name);
            let content = View {
                data: &prepared[i].data,
                reads: &content_reads,
                through: contents.through(i),
            };
            // Its layouts render after the content of every page.
            let drawn = layout_drawn[i]
                .as_ref()
                .filter(|_| !prepared[i].layouts().is_empty());
            let layouts = drawn.map(|l| (l, |n: &str| l.shows(n)));
            let layouts = layouts.as_ref().map(|(l, reads)| View {
                data: &prepared[i].data,
                reads,
                through: &l.through,
            });
            let hit = shared_calls
                .iter()
                .filter(|c| c.by != Writer::Page(i))
                .find_map(|call| {
                    let content = may_follow(i, call.by).then_some(&content);
                    let mut views = content.into_iter().chain(layouts.as_ref());
                    let the_collection = |name: &str| {
                        let reads = content_reads(name) || drawn.is_some_and(|l| l.shows(name));
                        let how = if reads {
                            "this page reads"
                        } else {
                            "the data of this page holds"
                        };
                        format!("{how} the collection `{name}`")
                    };
                    let changed = views.find_map(|view| {
                        let name = call.names.iter().find(|n| reach.shows_collection(view, n));
                        if let Some(name) = name {
                            return Some(the_collection(name));
                        }
                        let list = call.lists.iter().any(|l| reach.shows_in_items(view, l));
                        list.then(|| "this page reads a list from another page's data".to_string())
                    });
                    if let Some(what) = changed {
                        return Some((call, what, true));
                    }
                    // A reorder leaves the length, so a page that reads no more than that of a
                    // list 11ty may have reordered is written.
                    let past_length = |n: &str| content_reads(n) && !only_the_length(i, n);
                    let content = content.map(|view| View {
                        reads: &past_length,
                        ..*view
                    });
                    let mut views = content.iter().chain(layouts.as_ref());
                    let name = views.find_map(|view| {
                        let mut names = call.may_have.iter();
                        names.find(|n| reach.shows_collection(view, n))
                    })?;
                    Some((call, the_collection(name), false))
                });
            if let Some((call, what, known)) = hit {
                let problem = Problem::error(
                    codes::DATA_UNSUPPORTED,
                    format!(
                        "{what}, and {} {} it with {} ({}), which 11ty then shows to the pages after it: {}",
                        shown_of(call.by),
                        if known { "changed" } else { "may have changed" },
                        call.function.as_deref().unwrap_or("a function"),
                        if known {
                            "it sorts or changes the list it is given"
                        } else {
                            "it was refused where 11ty hands it `collections`"
                        },
                        call.why
                    ),
                )
                .with_path(shown)
                .with_help("Sort or change a copy in the filter (`[...list].sort()`).");
                if let Some(log) = log {
                    log.problem(shown, &problem);
                }
                *r = Err(Refused::Page(problem, None));
            }
        }
    }
    // The others that show what changed, told by what their templates read of their data. Layouts
    // render after every page's content.
    let mut looked_for = HashSet::new();
    for call in &shared_calls {
        if !call.anywhere && !call.in_module && call.values.is_empty() && call.dates.is_empty() {
            continue;
        }
        let source = call.by.page().map(|page| &prepared[page].source);
        // `shared_calls` has the first page's first.
        if !looked_for.insert((source.map(Arc::as_ptr), call.key())) {
            continue;
        }
        let mut shows = |i: usize, layouts: bool| {
            let page = &prepared[i];
            let by_functions = traps::vars_read(i, layouts);
            let paths = if by_functions.all {
                None
            } else if layouts {
                page_reads.borrow_mut().layouts(page.layouts())
            } else {
                content_paths(i)
            };
            let paths = paths.map(|mut p| {
                if !by_functions.names.is_empty() {
                    let named = by_functions.names.iter().map(|n| {
                        if n == traps::PAGE_DATE {
                            vec!["page".to_string(), "date".to_string()]
                        } else {
                            vec![n.clone()]
                        }
                    });
                    Arc::make_mut(&mut p).extend(named);
                }
                p
            });
            let through = if layouts {
                layout_drawn[i].as_ref().map(|l| &l.through)
            } else {
                Some(contents.through(i))
            };
            let in_items = through.is_some_and(|through| {
                let view = View {
                    data: &page.data,
                    reads: &|_| false,
                    through,
                };
                call.addresses().any(|v| reach.shows_in_items(&view, v))
            });
            in_items
                || call.in_module && traps::ran_js(i, layouts)
                || call.shown_by(&Rendering {
                    data: &page.data,
                    paths: paths.as_deref(),
                    same_template: source.is_some_and(|s| Arc::ptr_eq(s, &page.source)),
                    item_reads: turns.is_some(),
                })
        };
        let mut shown_in: Vec<bool> = (0..prepared.len())
            .map(|i| may_follow(i, call.by) && shows(i, false))
            .collect();
        mark_readers(&mut shown_in);
        for r in ready.iter_mut() {
            let Ok((i, _, _, shown, _)) = r else { continue };
            let (i, shown) = (*i, *shown);
            let in_layouts = |i: usize| {
                let read = layout_drawn[i].as_ref().map_or(&[][..], |l| &l.reads);
                read.iter().any(|&j| shown_in[j])
            };
            // The page's transforms run in the render of its layouts, which a page without one has
            // too.
            if !shown_in[i] && !in_layouts(i) && !shows(i, true) {
                continue;
            }
            let by = shown_of(call.by);
            let problem = Problem::error(
                codes::DATA_UNSUPPORTED,
                format!(
                    "{by} changed data that pages share, with {}, which 11ty then shows to what it renders afterwards, and this page may show it: {}",
                    call.function.as_deref().unwrap_or("a function"),
                    call.why
                ),
            )
            .with_path(shown)
            .following("Fix the problem reported above.");
            if let Some(log) = log {
                log.problem(shown, &problem);
            }
            *r = Err(Refused::Page(problem, None));
        }
    }
    if !shared_calls.is_empty() {
        crate::trace::looks();
    }
    let randomness = random_pages(&prepared, &contents, &layout_drawn);
    // Written on the writer threads: see `io_threads`.
    let results: Vec<Written> = crate::io_threads::install(|| {
        ready
            .into_par_iter()
            .map(|r| -> Written {
                let (i, dest, html, shown, _) = r?;
                if mode.dry_run {
                    return Ok((i, content_hash(html.as_bytes())));
                }
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).map_err(|e| {
                        (
                            Problem::error(
                                codes::WRITE_FAILED,
                                format!("cannot create folder: {e}"),
                            )
                            .with_path(shown),
                            None,
                        )
                    })?;
                }
                let hash = content_hash(html.as_bytes());
                fs::write(&dest, html).map_err(|e| {
                    (
                        Problem::error(codes::WRITE_FAILED, format!("cannot write output: {e}"))
                            .with_path(shown),
                        None,
                    )
                })?;
                Ok((i, hash))
            })
            .collect()
    });
    // The pages of one template often fail the same way: say it once. A page
    // that isn't written reports its own problem only when another page's
    // problem points to it.
    let problem_key = |p: &Problem| {
        format!(
            "{}|{:?}|{:?}|{:?}|{}",
            p.code, p.path, p.line, p.column, p.message
        )
    };
    // The unported config's error is in the report already.
    let mut seen: BTreeSet<String> = unported.map(problem_key).into_iter().collect();
    let mut report_problem = |report: &mut BuildReport, p: Problem| {
        if seen.insert(problem_key(&p)) {
            report.problems.push(p);
        }
    };
    let mut pointed: Vec<usize> = Vec::new();
    let mut from_layouts = layout_refusals;
    let mut written_pages: HashSet<usize> = HashSet::new();
    // Pages 11ty writes nothing for either: their `render` gave `undefined`.
    let mut empty_pages: HashSet<usize> = HashSet::new();
    for r in results {
        match r {
            Ok((i, hash)) => {
                written_pages.insert(i);
                report.written += 1;
                let p = &prepared[i];
                let url = match p.data.get("page") {
                    Some(Value::Object(page)) => match page.get("url") {
                        Some(Value::String(u)) => u.to_string(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                report.pages.push(WrittenPage {
                    source: p.source.shown.clone(),
                    url,
                    output: p.output_rel.clone().unwrap_or_default(),
                    moved_to: p.moved.as_ref().map(|m| m.to.clone()),
                    hash,
                    random: randomness[i].is_some(),
                    random_path: randomness[i].as_ref().is_some_and(|r| r.path),
                });
            }
            Err(Refused::Page(p, other)) => {
                report_problem(&mut report, p);
                pointed.extend(other);
            }
            Err(Refused::Layout(p)) => from_layouts.push(p),
            Err(Refused::Empty(i, p)) => {
                empty_pages.insert(i);
                if let Some(p) = p {
                    report_problem(&mut report, p);
                }
            }
        }
    }
    report
        .problems
        .extend(shared_problems(from_layouts, "layout"));
    report
        .problems
        .extend(random_notes(&prepared, &randomness, &written_pages));
    // 11ty renders a page without output too, and what a custom Liquid tag writes there is in other
    // pages: its refusal counts, whether or not a page reads its content.
    pointed.extend(
        (0..prepared.len())
            .filter(|&i| !writes(&prepared[i]) && pipeline.runs_liquid_tag(&jobs[i].job)),
    );
    let mut explained: BTreeSet<usize> = BTreeSet::new();
    while let Some(j) = pointed.pop() {
        if writes(&prepared[j]) || !contents.renders(j) || !explained.insert(j) {
            continue;
        }
        if let Err((p, other)) = contents.content(j) {
            report_problem(&mut report, p);
            pointed.extend(other);
        }
    }
    // Nor does an error 11ty has too need a reader: it stops its build. What only Brrrty can't
    // render changes no page here, and stays unsaid.
    for (j, p) in prepared.iter().enumerate() {
        if !writes(p)
            && contents.renders(j)
            && let Err((problem, _)) = contents.content(j)
            && crate::data::site_code_threw(&problem)
        {
            report_problem(&mut report, problem);
        }
    }
    for p in unwritten_refusals {
        report_problem(&mut report, p);
    }
    for (template, line) in lock(&dropped_code).iter() {
        report
            .problems
            .push(dropped_code_warning(&langs, &prepared, template, *line));
    }
    if strict && has_error(&report) {
        return finish(report, strict, start);
    }

    // Every page with somewhere to go that didn't get there was refused.
    let mut refused: BTreeSet<&Path> = prepared
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            p.output_rel.is_some() && !written_pages.contains(i) && !empty_pages.contains(i)
        })
        .map(|(_, p)| p.source.shown.as_path())
        .collect();
    refused.extend(report.refused.iter().map(PathBuf::as_path));
    let refused: Vec<PathBuf> = refused.into_iter().map(Path::to_path_buf).collect();
    report.refused = refused;
    if let Some(log) = log {
        for (i, p) in prepared.iter().enumerate() {
            if p.output_rel.is_none() {
                continue;
            }
            if written_pages.contains(&i) || empty_pages.contains(&i) {
                log.written(&p.source.shown);
            } else {
                log.refused(&p.source.shown);
            }
        }
        for t in &report.refused {
            log.refused_at_least_once(t);
        }
        // Problems the build reports at a template's own path refused it too.
        for p in &report.problems {
            if let Some(path) = &p.path
                && matches!(p.severity, Severity::Error)
                && report.refused.contains(path)
            {
                log.problem(path, p);
            }
        }
    }

    // A template that gave nothing (a custom `compile` returning `undefined`) writes no file, so
    // a passthrough copy of the same path stays.
    let pages: HashMap<PathBuf, PathBuf> = prepared
        .iter()
        .enumerate()
        .filter(|(i, p)| !empty_pages.contains(i) && writes(p) && unsupported_layout(p).is_none())
        .map(|(_, p)| p)
        .filter_map(|p| {
            p.output_rel
                .as_ref()
                .map(|o| (out.join(o), input_rel.join(&p.source.input_path)))
        })
        .collect();
    // With the config unported, a passthrough copy may be a file 11ty processes: copy none.
    let pt = match unported {
        Some(_) => crate::passthrough::PassthroughResult {
            copied: 0,
            unchanged: 0,
            files: Vec::new(),
            problems: Vec::new(),
        },
        None => copy_passthrough_avoiding(opts, &discovery.copies, &pages, mode.dry_run),
    };
    report.passthrough = pt.files;
    if let Some(b) = &bundles {
        report.bundle_files = b.files();
    }
    report.copied = pt.copied;
    report.unchanged = pt.unchanged;
    report.problems.extend(pt.problems);
    report.complete = true;
    report.js_files = std::mem::take(&mut js.files);
    // Everything the build writes is there, and the order check is over.
    let output = opts.output_dir().unwrap_or_else(|_| out.clone());
    brrrty_js::rerun::settle(&root, &[&out, &output]);
    // A collection that is refused, and whose callback did nothing else, shows only where one
    // looks at `collections`. A page that asks for the name in any way, or lists the names, is
    // refused with an error of its own (`OpenGuard`, and `PartialGuard` while the collections are
    // made). Every object answers for the names in `OBJECT_MEMBERS`, so those trap nothing.
    let trapped = |name: &&String| !OBJECT_MEMBERS.contains(&name.as_str());
    let refusals = only_the_list.iter().filter(trapped);
    for (name, refusal) in refusals.filter_map(|n| Some((n, broken.get(n)?))) {
        for p in &mut report.problems {
            if p.path == refusal.path && p.message == refusal.message {
                p.severity = Severity::Warning;
                let which = if known_lists.contains(name) {
                    "only a page that shows the order of this collection, or makes too many calls to tell, is refused"
                } else {
                    "only a page that reads this collection is refused"
                };
                p.help = Some(which.to_string());
            }
        }
    }
    // `afterBuild` and `eleventy.after`: once every page is written, with the pages (11ty's
    // `results`). 11ty doesn't emit them when the build failed.
    if let Some(e) = events {
        if !report.has_errors() {
            let results = event_results(&report.pages, &out, &root, &shared.output_shown);
            match (e.run)(&["afterBuild", "eleventy.after"], Some(results), None) {
                Ok(None) => {}
                Ok(Some(unsure)) => report.problems.push(
                    Problem::warning(codes::CONFIG_ERROR, unsure).with_help(
                        "If the handler writes this to a file, the file's order may not be 11ty's. A sorted copy (`[...list].sort()`) is the same in any order and doesn't give this warning.",
                    ),
                ),
                Err(why) => report.problems.push(
                    Problem::error(codes::CONFIG_ERROR, why)
                        .with_help("The pages were written before the handler failed."),
                ),
            }
            // The handlers may read what the pages' tags wrote, and got it as it was before.
            for (i, keys) in &inside_writes {
                if let Some(problem) = read_elsewhere(*i, keys) {
                    report.problems.push(problem);
                }
            }
        }
        _closing = js_calls.as_ref().map(|c| c.close());
    }
    let js_keys: BTreeMap<String, PathBuf> = shared
        .withheld
        .iter()
        .filter_map(|(k, w)| match w {
            Withheld::Js(f) => Some((k.clone(), f.clone())),
            Withheld::JsValue { .. }
            | Withheld::Failed
            | Withheld::AfterCollections
            | Withheld::NameOrder
            | Withheld::PageOrder
            | Withheld::Callback(_)
            | Withheld::Computed(_)
            | Withheld::Counter(_) => None,
        })
        .collect();
    let mut report = finish(report, strict, start);
    if let Some(log) = log_owned {
        let mut templates = log.finish();
        // Every refused page waits on the unported config, whatever else refused it.
        if let Some(u) = unported {
            for t in templates.values_mut() {
                if t.refused > 0 && !t.problems.contains(u) {
                    t.problems.push(u.clone());
                }
            }
        }
        crate::scan::Scanner::new(&langs, template_engines, &root, &js_keys, &fm_delimiters)
            .add_findings(&mut templates);
        report.survey = Some(crate::survey::Survey {
            templates,
            js_keys,
            unrun_handlers,
        });
    }
    // One that may be made again in this process makes room for the next.
    if mode.last && !report.has_errors() && !rerun.load(std::sync::atomic::Ordering::SeqCst) {
        // A list or object that is still held is never freed, nor is what it holds.
        for p in &prepared {
            std::mem::forget(p.data.clone());
        }
        std::mem::forget((page_collections.clone(), page_items.clone()));
        remade.never_free();
        crate::trace::note(|| {
            let pages = prepared.len();
            format!("the data of {pages} pages is left for the process to end with")
        });
    }
    report
}

/// What the `eleventy.contentMap` handlers get (see [`crate::options::ContentMapFn`]). `inputs`: every
/// template's input path, with its place in 11ty's order in `order`. `pages`: each with its
/// template's place, a template's own in their order. `unknown`: the order isn't known, with the
/// orders there may be, if they can be told.
fn content_map_of<'p>(
    inputs: &[String],
    order: &[usize],
    pages: impl Iterator<Item = (&'p Prepared, &'p usize)>,
    unknown: Option<Option<&collections::AddOrders>>,
) -> (Vec<Value>, Option<Vec<usize>>) {
    let list = |l: Vec<Value>| Value::Array(Arc::new(l));
    // By the template's place.
    let mut urls: Vec<Vec<Value>> = vec![Vec::new(); inputs.len()];
    for (p, &place) in pages {
        let url = match p.data.get("page").map(|page| page.get("url")) {
            Some(Value::String(u)) => Value::String(u.clone()),
            // value-wildcard-ok: a `permalink: false` page, whose URL is `false`.
            _ => Value::Bool(false),
        };
        let first = match p.data.get("pagination").map(|p| p.get("items")) {
            Some(Value::Array(items)) => items.first().cloned(),
            // value-wildcard-ok: a page's pagination items are a list.
            _ => None,
        };
        let group = first
            .map(|item| item.get("eleventyPaginationGroupNumber").clone())
            .filter(Value::js_truthy)
            .unwrap_or(Value::Number(0.0));
        urls[place].push(list(vec![url, group]));
    }
    let mut placed: Vec<usize> = (0..inputs.len()).collect();
    placed.sort_by_key(|&i| order[i]);
    let templates = placed
        .iter()
        .map(|&i| {
            let urls = std::mem::take(&mut urls[order[i]]);
            list(vec![Value::String(inputs[i].as_str().into()), list(urls)])
        })
        .collect();
    let other = unknown.and_then(|orders| match orders {
        Some(orders) => {
            let every: Vec<usize> = (0..inputs.len()).collect();
            let (other, _) = orders.other_page_order(&placed, &every)?;
            Some(other.into_iter().map(|i| order[i]).collect())
        }
        None => Some((0..inputs.len()).rev().collect()),
    });
    (templates, other)
}

/// The `results` 11ty gives `eleventy.after` handlers: one object per page written, with its
/// `inputPath`, `outputPath` and `url` as 11ty names them, and `file`, the page's file in `out`,
/// which the worker reads its `content` from before any handler runs (`pagesWritten`): sending
/// the text of every page takes far longer. `outputPath` is under the output folder as named
/// (`output_shown`, like `page.outputPath`), not as `out` resolves it: a symlink may be on the
/// way there. A page a collection function moved has the path as the function set it.
fn event_results(
    pages: &[WrittenPage],
    out: &Path,
    root: &Path,
    output_shown: &str,
) -> Vec<brrrty_js::Value> {
    use brrrty_js::Value;
    let dotted = |p: &Path| {
        let p = p.strip_prefix(root).unwrap_or(p);
        if p.is_absolute() {
            p.display().to_string()
        } else {
            format!("./{}", p.display())
        }
    };
    pages
        .iter()
        .map(|page| {
            let mut o = indexmap::IndexMap::new();
            o.insert(
                "inputPath".to_string(),
                Value::String(dotted(&page.source).as_str().into()),
            );
            let output_path = match &page.moved_to {
                Some(set) => set.clone(),
                None => format!("{output_shown}{}", slash_path(&page.output)),
            };
            o.insert(
                "outputPath".to_string(),
                Value::String(output_path.as_str().into()),
            );
            o.insert("url".to_string(), Value::String(page.url.as_str().into()));
            let file = out.join(&page.output);
            let file = std::path::absolute(&file).unwrap_or(file);
            // A path that isn't Unicode can't be sent: the text is.
            let (key, text) = match file.to_str() {
                Some(file) => ("file", file.to_string()),
                None => {
                    let read = fs::read(&file).unwrap_or_default();
                    ("content", String::from_utf8_lossy(&read).into_owned())
                }
            };
            o.insert(key.to_string(), Value::String(text.as_str().into()));
            Value::Object(Arc::new(o))
        })
        .collect()
}

/// What a page's layout render did that makes it random, and the pages
/// whose content it read.
#[derive(Debug, Default)]
struct LayoutDrawn {
    drawn: Drawn,
    /// What they read of the `collections`, as far as is known: a custom extension's layout says so.
    seen: traps::Reads,
    /// They may have read the collections where Brrrty doesn't see it.
    unseen: bool,
    /// The lists and objects they read from collection items' data.
    through: traps::Reads,
    reads: Vec<usize>,
    /// The keys of the page's data whose object their tags wrote inside.
    inside: Vec<String>,
}

impl LayoutDrawn {
    /// Whether they read the collection `name`, or may have.
    fn shows(&self, name: &str) -> bool {
        self.unseen || self.seen.reads(name)
    }
}

/// How a page shows another page's random output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    /// It reads that page's content.
    Content,
    /// It reads the collections, which hold that page's random data.
    Collections,
}

/// Why 11ty writes a page differently on every build.
#[derive(Debug, Clone)]
struct Randomness {
    /// The random filters the page calls itself.
    filters: BTreeSet<String>,
    /// When it calls none: the page whose random output it shows, and how.
    from: Option<(usize, Via)>,
    /// Its path is random.
    path: bool,
}

/// For each page, why its output is random, if it is.
///
/// A page is random when it calls a random filter while it is placed (its
/// permalink and computed data), while its content renders, or in its
/// layouts. Another page shows that output when it reads the content of a
/// page whose content is random, or, once some page's data is random, when
/// it reads the collections at all, which hold every page's data: a
/// conservative rule, since which item it reads isn't tracked. A JavaScript
/// template or layout and a feed count as reading them.
fn random_pages(
    prepared: &[Prepared],
    contents: &crate::content::Contents,
    layouts: &[Option<LayoutDrawn>],
) -> Vec<Option<Randomness>> {
    let n = prepared.len();
    let content = |i: usize| contents.random(i);
    // The first page whose data is random.
    let data_from = (0..n).find(|&i| !prepared[i].drawn.filters.is_empty());
    let by_collections =
        |touched: bool| data_from.filter(|_| touched).map(|j| (j, Via::Collections));
    // Whose random output each page's content shows; itself when it calls
    // a random filter, or its data is random.
    let mut content_from: Vec<Option<(usize, Via)>> = vec![None; n];
    let mut placed_from: Vec<Option<(usize, Via)>> = vec![None; n];
    for i in 0..n {
        placed_from[i] = if prepared[i].drawn.filters.is_empty() {
            by_collections(prepared[i].drawn.touched)
        } else {
            Some((i, Via::Content))
        };
        if let Some((d, _)) = content(i) {
            content_from[i] = if !d.filters.is_empty() {
                Some((i, Via::Content))
            } else {
                placed_from[i]
            };
        }
    }
    // Content that shows random content is random too; then content that
    // read the collections, and what shows that.
    let spread = |content_from: &mut Vec<Option<(usize, Via)>>| loop {
        let mut changed = false;
        for i in 0..n {
            if content_from[i].is_some() {
                continue;
            }
            if let Some((_, reads)) = content(i)
                && let Some(&j) = reads.iter().find(|&&j| content_from[j].is_some())
            {
                content_from[i] = Some((j, Via::Content));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    };
    spread(&mut content_from);
    for (i, from) in content_from.iter_mut().enumerate() {
        if from.is_none()
            && let Some((d, _)) = content(i)
        {
            *from = by_collections(d.touched);
        }
    }
    spread(&mut content_from);
    (0..n)
        .map(|i| {
            let mut filters = prepared[i].drawn.filters.clone();
            if let Some((d, _)) = content(i) {
                filters.extend(d.filters.iter().cloned());
            }
            if let Some(l) = &layouts[i] {
                filters.extend(l.drawn.filters.iter().cloned());
            }
            let path = placed_from[i].is_some();
            if !filters.is_empty() {
                return Some(Randomness {
                    filters,
                    from: None,
                    path,
                });
            }
            let from = content_from[i].or(placed_from[i]).or_else(|| {
                let l = layouts[i].as_ref()?;
                l.reads
                    .iter()
                    .find(|&&j| content_from[j].is_some())
                    .map(|&j| (j, Via::Content))
                    .or_else(|| by_collections(l.drawn.touched))
            })?;
            Some(Randomness {
                filters,
                from: Some(from),
                path,
            })
        })
        .collect()
}

/// One `random-output` note for each template with a written page that is
/// random.
fn random_notes(
    prepared: &[Prepared],
    randomness: &[Option<Randomness>],
    written: &HashSet<usize>,
) -> Vec<Problem> {
    let seeded = crate::random::seeded();
    // By template: whether the page noted calls a random filter itself.
    let mut notes: BTreeMap<&Path, (bool, Problem)> = BTreeMap::new();
    let mut order: Vec<usize> = written.iter().copied().collect();
    order.sort_unstable();
    for i in order {
        let Some(r) = &randomness[i] else { continue };
        let shown = prepared[i].source.shown.as_path();
        let own = !r.filters.is_empty();
        // A page that calls a random filter itself says so, over one that
        // only shows another's.
        if notes
            .get(shown)
            .is_some_and(|(noted_own, _)| *noted_own || !own)
        {
            continue;
        }
        let message = match r.from {
            None => {
                let names: Vec<String> = r.filters.iter().map(|f| format!("`{f}`")).collect();
                let (kind, list) = match names.len() {
                    1 => ("the random filter", names[0].clone()),
                    _ => ("the random filters", names.join(" and ")),
                };
                format!(
                    "this page calls {kind} {list}, so 11ty writes it differently on every build"
                )
            }
            Some((j, Via::Content)) => format!(
                "this page shows the content of {}, which a random filter makes, so 11ty writes it differently on every build too",
                prepared[j].source.shown.display()
            ),
            Some((j, Via::Collections)) => format!(
                "this page reads `collections`, which hold the data of {}, which a random filter makes, so 11ty may write it differently on every build too",
                prepared[j].source.shown.display()
            ),
        };
        let help = if seeded {
            format!(
                "nothing to fix: any result a random filter gives is one 11ty could have written. {} is set, so Brrrty draws the same numbers on every build with that seed and this version of Brrrty",
                crate::random::SEED_VAR
            )
        } else {
            format!(
                "nothing to fix: any result a random filter gives is one 11ty could have written. To get the same pages from every Brrrty build, set {} (Brrrty's own; 11ty has no seed)",
                crate::random::SEED_VAR
            )
        };
        notes.insert(
            shown,
            (
                own,
                Problem::info(codes::RANDOM_OUTPUT, message)
                    .with_path(shown)
                    .with_help(help),
            ),
        );
    }
    notes.into_values().map(|(_, p)| p).collect()
}

/// What a JavaScript value is, for a message: "a number (42)".
fn js_kind(v: &Value) -> String {
    match v {
        Value::Null => "`null`".to_string(),
        Value::Bool(b) => format!("a boolean ({b})"),
        Value::Number(_) => format!("a number ({})", v.to_js_string()),
        Value::Array(_) => "an array".to_string(),
        Value::Object(_) => "an object".to_string(),
        Value::Date(d) if d.time().is_none() => "an Invalid Date".to_string(),
        Value::Date(_) => "a Date".to_string(),
        Value::Map(_) => "a Map".to_string(),
        Value::Function(_) => "a function".to_string(),
        Value::Url(_) => "a URL".to_string(),
        Value::Printable(_) => "an object with a `toString()`".to_string(),
        Value::Refused(what) => format!("a value that can't cross ({what})"),
        Value::String(_) => "a string".to_string(),
        Value::Undefined => "`undefined`".to_string(),
    }
}

/// How a refusal names a JavaScript template 11ty adds when it has loaded.
const JS_TEMPLATE: &str = "a JavaScript template (.11ty.js)";

/// How a refusal names a page whose JavaScript layout [`unplace_js_layouts`] can't time.
const JS_LAYOUT: &str = "a page whose JavaScript layout waits for something as it loads (a module it imports, or a promise)";
/// The same for one 11ty may import once or twice.
const JS_LAYOUT_TWICE: &str =
    "a page whose JavaScript layout is named in two ways (with and without its extension, say)";

/// Marks the pages whose place in 11ty's order follows how a JavaScript layout loads
/// ([`crate::order::unsteady_layouts`]), where another way would change the order.
fn unplace_js_layouts(
    templates: &mut [Templ],
    data: &DirDataIndex,
    layouts: &HashMap<String, OrderLayout>,
    input_dir: &str,
    eleventy_major: u64,
    node_major: impl FnOnce() -> Option<u32>,
) {
    let unsteady = crate::order::unsteady_layouts(layouts);
    if unsteady.is_empty() {
        return;
    }
    // Beside pages whose own place isn't known there is no one order to compare with.
    if OrderUnknown::of(templates, data).pages.is_none() {
        let inputs: Vec<OrderTemplate> = templates.iter().map(|t| t.order.clone()).collect();
        let timing = Timing::on_node(eleventy_major, node_major);
        // A JavaScript data file may wait for something outside too, and so may the layout: which
        // is done first isn't known.
        let clash = templates.iter().any(|t| !t.order_data.is_empty())
            && layouts.values().any(|l| l.load == LoadTime::Outside);
        if !clash
            && crate::order::one_order_however_layouts_load(&inputs, layouts, input_dir, timing)
        {
            return;
        }
    }
    for t in templates {
        let mut own = t.order_layouts.iter().filter(|(n, _)| unsteady.contains(n));
        if t.order.unplaced.is_none()
            && let Some((_, first)) = own.next()
        {
            let slow = first.load != LoadTime::Known || own.any(|(_, l)| l.load != LoadTime::Known);
            let why = if slow { JS_LAYOUT } else { JS_LAYOUT_TWICE };
            t.order.unplaced = Some(why.to_string());
            // Goes with the pages that wait.
            t.order.date = DateSource::Git;
        }
    }
}

/// The engine 11ty loads for the template or layout file at `path`.
fn engine_of(shared: &Shared<'_>, path: &Path) -> OrderEngine {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    OrderEngine::of(&name, shared.custom_extensions)
}

/// Whether `rel` is a JavaScript template (`.11ty.js`, `.cjs`, `.mjs`).
fn is_js_template(rel: &Path) -> bool {
    rel.file_name()
        .is_some_and(|n| crate::page::without_js_extension(&n.to_string_lossy()).is_some())
}

/// The problem for a JavaScript template while JavaScript doesn't run.
fn unsupported_template(shown: &Path) -> Problem {
    Problem::error(
        codes::TEMPLATE_UNSUPPORTED,
        "this JavaScript template doesn't run while JavaScript is off",
    )
    .with_path(shown)
    .with_help(crate::layout::JS_OFF_HELP)
}

/// Refuse every JavaScript template in `paths`: JavaScript doesn't run.
fn refuse_javascript(
    paths: &[PathBuf],
    input_rel: &Path,
    log: Option<&Log>,
    report: &mut BuildReport,
) {
    for path in paths {
        let shown = input_rel.join(path);
        let p = unsupported_template(&shown);
        // A JavaScript template can make any number of pages: a survey counts it as one,
        // and says there may be more.
        if let Some(log) = log {
            log.problem(&shown, &p);
            log.paginates(&shown);
            log.stopped(&shown, &p);
            log.refused_at_least_once(&shown);
        }
        report.problems.push(p);
    }
}

/// The problem of a layout Brrrty can't render, when a template that
/// paginates a collection uses one: it is refused for that layout.
fn blocking_layout(slot: &Slot) -> Option<Problem> {
    match slot {
        Slot::Deferred(d) => d
            .source
            .layouts
            .iter()
            .find_map(|l| l.unrenderable())
            .cloned(),
        Slot::Ready(_) => None,
    }
}

/// Record in a survey that a layout refused the template in `slot`.
fn note_layout(log: Option<&Log>, slot: &Slot, layout: &Problem) {
    if let (Some(log), Slot::Deferred(d)) = (log, slot) {
        log.problem(&d.shown, layout);
    }
}

/// Which template page a slot holds while the collections are built.
enum Slot {
    Ready(Vec<Prepared>),
    Deferred(Box<Deferred>),
}

/// Why the collections can't be built when a template's
/// `eleventyImport.collections` can't be followed: 11ty names an entry that
/// is a date in the local time zone, and an entry that names a collection
/// the 11ty config may add moves the template to a later stage of 11ty's
/// graph.
fn imports_gap(
    templates: &[Templ],
    input_rel: &Path,
    has_config: bool,
    config_names: &HashSet<String>,
) -> Option<String> {
    let shown = |t: &Templ| input_rel.join(&t.rel).display().to_string();
    if let Some(t) = templates.iter().find(|t| t.membership.unknown_import) {
        return Some(format!(
            "{} lists a date in `eleventyImport.collections`, which 11ty names in the local time zone",
            shown(t)
        ));
    }
    if !has_config {
        return None;
    }
    let tags: HashSet<&str> = templates
        .iter()
        .flat_map(|t| t.membership.tags.iter().map(String::as_str))
        .collect();
    // Only a string names a config collection (11ty looks it up in a Set).
    let known = |name: &str, string: bool| {
        let stage = ["[basic]", "[userconfig]", "[keys]"].contains(&name);
        name == "all" || tags.contains(name) || (string && (stage || config_names.contains(name)))
    };
    let imports = templates.iter().find_map(|t| {
        let (name, _) = t
            .membership
            .imports
            .iter()
            .find(|(name, string)| !known(name, *string))?;
        Some(format!(
            "{} imports `{name}` with `eleventyImport.collections`, which is not a tag collection and may be one your 11ty config adds",
            shown(t)
        ))
    });
    // A page that paginates a name no page tags and the config doesn't
    // add would paginate an empty collection; 11ty's config may add it.
    // A path into a config collection (`meta.posts.tags`) reads that one.
    imports.or_else(|| {
        templates.iter().find_map(|t| {
            let name = t.membership.pagination.as_deref()?;
            let first = name.split('.').next().unwrap_or(name);
            if name == "[keys]" || known(name, true) || config_names.contains(first) {
                return None;
            }
            Some(format!(
                "{} paginates `collections.{name}`, which is not a tag collection and may be one your 11ty config adds",
                shown(t)
            ))
        })
    })
}

/// Why the collections can't be built, when they can't. A collection built
/// without a page would be wrong, so every read of `collections` is refused.
fn collections_gap(
    unbuilt: usize,
    javascript: usize,
    computed_tags: bool,
    js_data_unrun: usize,
    js_on: bool,
) -> Option<Gap> {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            one.to_string()
        } else {
            many.to_string()
        }
    };
    let follows = |why: String| Gap {
        why,
        follows: true,
        help: None,
    };
    let root = |why: String| Gap {
        why,
        follows: false,
        help: None,
    };
    if unbuilt > 0 {
        return Some(follows(format!(
            "{unbuilt} {} could not be built, so the collections would be missing {}",
            plural(unbuilt, "template", "templates"),
            plural(unbuilt, "its page", "their pages")
        )));
    }
    if javascript > 0 {
        return Some(follows(format!(
            "{javascript} JavaScript {} and JavaScript is off, so the collections would be missing {}",
            plural(
                javascript,
                "template (.11ty.js) is in the site",
                "templates (.11ty.js) are in the site"
            ),
            plural(javascript, "its pages", "their pages")
        )));
    }
    if js_data_unrun > 0 && js_on {
        // On, but it couldn't run (no Node, or Node stopped): that problem
        // is reported on its own.
        return Some(follows(format!(
            "{js_data_unrun} {} a JavaScript data file that couldn't run, which may set its `tags` or `date`, so the collections would be missing or misplace {}",
            plural(js_data_unrun, "template uses", "templates use"),
            plural(js_data_unrun, "its page", "their pages")
        )));
    }
    if js_data_unrun > 0 {
        return Some(Gap {
            help: Some(
                "Turn JavaScript data on (`config.set_js_data(\"node\");` in brrrty.config.rhai, or --js-data=node) so the files run, or port them to `.11tydata.rhai` or `.11tydata.json` and delete the `.js` ones.",
            ),
            ..root(format!(
                "{js_data_unrun} {} a JavaScript data file that doesn't run, which may set its `tags` or `date`, so the collections would be missing or misplace {}",
                plural(js_data_unrun, "template uses", "templates use"),
                plural(js_data_unrun, "its page", "their pages")
            ))
        });
    }
    computed_tags.then(|| {
        root(
            "computed data sets `tags`, which Brrrty can't follow into the collections yet"
                .to_string(),
        )
    })
}

/// Why the collections can't be built, and whether that's a knock-on of
/// another problem (a template that failed) or the root cause itself.
struct Gap {
    why: String,
    /// The pages wait on problems reported elsewhere.
    follows: bool,
    /// What fixes it, when it's the root cause.
    help: Option<&'static str>,
}

/// Unregisters the open `collections` object when the build ends.
/// Takes the JavaScript runtime off the render threads when the build
/// ends, so Node stops with it.
struct UninstallCalls;

impl Drop for UninstallCalls {
    fn drop(&mut self) {
        rayon::broadcast(|_| JsCalls::install_here(None));
    }
}

/// The problems that stop the build: the JavaScript runtime stopped, or a
/// function gave different results for the same data.
fn js_stop(calls: Option<&Arc<JsCalls>>) -> Vec<Problem> {
    calls.map(|c| c.stop_problems()).unwrap_or_default()
}

/// Registers an object as [`brrrty_js::traps::unordered`] until dropped.
struct UnorderedGuard(usize);

impl UnorderedGuard {
    fn new(id: usize, why: String) -> UnorderedGuard {
        brrrty_js::traps::unordered(id, why);
        UnorderedGuard(id)
    }
}

impl Drop for UnorderedGuard {
    fn drop(&mut self) {
        brrrty_js::traps::ordered(self.0);
    }
}

/// Registers an object as [`brrrty_js::traps::partial`] until dropped.
struct PartialGuard(usize);

impl PartialGuard {
    fn new(id: usize, why: String) -> PartialGuard {
        brrrty_js::traps::partial(id, why);
        PartialGuard(id)
    }
}

impl Drop for PartialGuard {
    fn drop(&mut self) {
        brrrty_js::traps::ordered(self.0);
    }
}

/// The names on JavaScript's `Object.prototype`.
const OBJECT_MEMBERS: [&str; 12] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
];

struct OpenGuard(usize);

impl OpenGuard {
    fn new(id: usize) -> OpenGuard {
        brrrty_js::traps::open(id);
        OpenGuard(id)
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        brrrty_js::traps::close(self.0);
    }
}

/// Watches an object (see [`brrrty_js::traps::watch`]) until dropped.
struct WatchGuard(usize);

impl WatchGuard {
    fn new(id: usize) -> WatchGuard {
        brrrty_js::traps::watch(id);
        WatchGuard(id)
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        brrrty_js::traps::unwatch(self.0);
    }
}

/// Why the transform pass of a page (or of a feed's entry) stopped.
pub(crate) struct TransformFail {
    code: &'static str,
    message: String,
    help: Option<&'static str>,
}

impl TransformFail {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        TransformFail {
            code,
            message: message.into(),
            help: None,
        }
    }
}

/// Whether Brrrty's own posthtml plugins (bundles, heading ids, links to source files) run on a
/// page. The one place that decides it: `run_transforms` and `html_pass_runs` both ask here.
fn native_posthtml(
    config: &crate::options::ConfigOptions,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    content_map: Option<&crate::plugins::input_path_to_url::ContentMap>,
    is_html: bool,
) -> bool {
    is_html && (bundles.is_some_and(|b| b.prunes()) || config.id_attribute || content_map.is_some())
}

/// Whether 11ty's HTML pass (posthtml) runs on a page with this output extension: Brrrty's own
/// plugins (on HTML), or a posthtml plugin from the config for that extension. It asks the same
/// two things `run_transforms` builds its steps from (`native_posthtml`, `plugins_for`).
fn html_pass_runs(
    config: &crate::options::ConfigOptions,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    content_map: Option<&crate::plugins::input_path_to_url::ContentMap>,
    extension: &str,
) -> bool {
    native_posthtml(config, bundles, content_map, extension == "html")
        || !plugins_for(config.js_posthtml.as_ref(), extension).is_empty()
}

/// The config's posthtml plugins (indexes into `JsPosthtml::plugins`) for an output extension.
fn plugins_for(js: Option<&JsPosthtml>, extension: &str) -> Vec<usize> {
    js.map(|js| {
        js.plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.extensions.iter().any(|e| e == extension))
            .map(|(i, _)| i)
            .collect()
    })
    .unwrap_or_default()
}

/// The transforms 11ty runs over a page's text, in its order: the config's integer-named
/// transforms, the bundle plugin's, one posthtml pass (Brrrty's own plugins in Rust, the
/// config's in Node, then the URL callbacks), then the config's own transforms, the `delayed`
/// bundles (those with a selector among them) and the plugins' transforms. `on` is the page they are for, `extension` its output
/// path's. This is the pass of a string given to `renderTransforms` (a feed's entry, say); a written
/// page's is the same in two halves, [`first_transforms`] and [`last_transforms`].
pub(crate) fn run_transforms(
    config: &crate::options::ConfigOptions,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    content_map: Option<&crate::plugins::input_path_to_url::ContentMap>,
    html: String,
    on: &TransformPage<'_>,
    extension: &str,
) -> Result<String, TransformFail> {
    let (html, buffer) = first_transforms(
        config,
        bundles,
        content_map,
        html,
        on,
        extension,
        true,
        false,
    )?;
    last_transforms(config, bundles, html, on, true, buffer, None)
}

/// Call `t` on `html`. `buffer`: the content is a Buffer 11ty hands the first transform as it is;
/// what a transform returns is text from then on.
fn run_transform(
    t: &crate::options::JsConfigTransform,
    html: &str,
    on: &TransformPage<'_>,
    buffer: &mut bool,
    turn: Option<Turn>,
) -> Result<String, TransformFail> {
    (t.run)(html, on, std::mem::take(buffer), turn).map_err(|why| {
        TransformFail::new(
            codes::JS_DATA_FUNCTION,
            why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                .unwrap_or(&why)
                .to_string(),
        )
    })
}

fn transforms_at(
    config: &crate::options::ConfigOptions,
    stage: crate::options::TransformStage,
) -> impl Iterator<Item = &crate::options::JsConfigTransform> {
    config
        .js_transforms
        .iter()
        .filter(move |t| t.stage == stage)
}

/// How many pages a build has at least that runs their last transforms apart.
const APART_FROM: usize = 64;

/// How many of those run before the others are planned: they show whether that is any use.
const FIRST: usize = 16;

/// `pages` after `lay_out` ran their layouts and `last` their last transforms. When nothing speaks
/// against it, `plan` tells the runtime of those first, so that the order check runs them at the
/// same time (where it can: `plans`). Only for that are the pages' texts all held until the last
/// layout has run: else each page's transforms run right after its layouts (`lay_out` with `false`).
fn last_transforms_of<R: Send + Sync, E: Send + Sync>(
    pages: &[usize],
    lay_out: impl Fn(&[usize], bool) -> Vec<Result<R, E>>,
    calls: Option<Arc<JsCalls>>,
    unit: impl Fn(&R) -> Option<u64> + Sync,
    plans: impl Fn() -> bool,
    plan: impl Fn(&R),
    last: impl Fn(R, Option<Turn>) -> Result<R, E> + Sync,
) -> Vec<Result<R, E>> {
    let (first, rest) = pages.split_at(pages.len().min(FIRST));
    let run = |pages: Vec<Result<R, E>>| -> Vec<Result<R, E>> {
        // A transform may wait too: a site's own that makes images does, for each of them.
        let pages = (pages.into_par_iter()).map(|r| r.and_then(|r| last(r, None)));
        collect_waiting(pages, calls.clone())
    };
    let first = lay_out(first, true);
    let shown: Vec<u64> = first.iter().flatten().filter_map(&unit).collect();
    // What the layouts did says nothing about the transforms.
    let planning = calls.as_deref().filter(|c| c.can_plan(&[]));
    let mut done = run(first);
    let Some(planning) = planning.filter(|c| plans() && c.can_plan(&shown)) else {
        done.extend(lay_out(rest, false));
        return done;
    };
    let rest = lay_out(rest, true);
    let order = Some(planning).filter(|c| c.can_plan(&[])).and_then(|c| {
        rest.iter().flatten().for_each(plan);
        c.check_planned()
    });
    let Some(order) = order else {
        done.extend(run(rest));
        return done;
    };
    // The replays take them in one order, so the build sends them in the reverse of it, though
    // several are on their way at a time.
    let places: HashMap<u64, usize> = order.iter().enumerate().map(|(n, u)| (*u, n)).collect();
    let mut queue: Vec<(usize, usize, Result<R, E>)> = (rest.into_iter().enumerate())
        .map(|(at, r)| {
            let unit = r.as_ref().ok().and_then(&unit);
            let place = unit.and_then(|u| places.get(&u).copied());
            (place.unwrap_or(usize::MAX), at, r)
        })
        .collect();
    queue.sort_by_key(|(place, ..)| *place);
    let turns = Arc::new(Turns::default());
    let queue = Mutex::new(queue.into_iter());
    let takers = (0..rayon::current_num_threads() * WAITING)
        .into_par_iter()
        .with_max_len(1)
        .flat_map_iter(|_| {
            std::iter::from_fn(|| {
                let (place, at, r) = lock(&queue).next()?;
                // Held to its end: one that makes no call still lets the next go.
                let turn = (place != usize::MAX).then(|| Turn::new(&turns, place));
                Some((at, r.and_then(|r| last(r, turn))))
            })
        });
    let mut out: Vec<(usize, Result<R, E>)> = collect_waiting(takers, calls.clone());
    out.sort_by_key(|(at, _)| *at);
    done.extend(out.into_iter().map(|(_, r)| r));
    done
}

/// The stage of the config's transforms that [`last_transforms`] runs, when there is one.
fn last_stage(config: &crate::options::ConfigOptions) -> Option<crate::options::TransformStage> {
    use crate::options::TransformStage::{Config, Plugin};
    [Plugin, Config]
        .into_iter()
        .find(|s| transforms_at(config, *s).next().is_some())
}

/// [`run_transforms`] but for its last calls into Node, which are [`last_transforms`]'s: the text
/// they are given, and `buffer` for them. `entry`: the text is `renderTransforms`'s, not a page's.
#[allow(clippy::too_many_arguments)]
fn first_transforms(
    config: &crate::options::ConfigOptions,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    content_map: Option<&crate::plugins::input_path_to_url::ContentMap>,
    mut html: String,
    on: &TransformPage<'_>,
    extension: &str,
    entry: bool,
    mut buffer: bool,
) -> Result<(String, bool), TransformFail> {
    use crate::options::TransformStage;
    let mut run_js = |t: &crate::options::JsConfigTransform, html: &str| {
        run_transform(t, html, on, &mut buffer, None)
    };
    let page_string = |key: &str| match on.page.get(key) {
        Value::String(u) => u.to_string(),
        _ => String::new(),
    };
    // A feed's entry has no bundle of its own: it gets the bundles' HTML steps
    // (pruning, `eleventy:keep`, `eleventy:ignore`, the pluck) and the code its post collected,
    // and what it plucks goes into its post's bundle, ahead of what the post's page adds.
    let _adding = bundles.map(|_| crate::plugins::bundle::adding_to(on.page.get("url")));
    // 11ty runs the bundle plugin's transform (placeholders resolved), then its HTML
    // transformer (one posthtml pass: the bundle's pruning, then IdAttributePlugin),
    // then the config's transforms, in order.
    for t in transforms_at(config, TransformStage::First) {
        html = run_js(t, &html)?;
    }
    let is_html = extension == "html";
    if let Some(b) = bundles {
        html = if entry {
            b.resolve_entry(on.page, html)
                .map_err(|why| TransformFail::new(codes::FEED_UNSUPPORTED, why))?
        } else {
            b.resolve(on.page, html)
                .map_err(|why| TransformFail::new(codes::WRITE_FAILED, why))?
        };
    }
    // 11ty runs every posthtml plugin in one pass, by descending priority, then the URL
    // callbacks. Brrrty's own (heading ids, the bundles' pruning, links to source
    // files) run in Rust; the config's run in Node. Each contiguous run of one kind is a
    // group.
    let native = native_posthtml(config, bundles, content_map, is_html);
    let steps = posthtml_steps(
        config.js_posthtml.as_ref(),
        extension,
        (
            is_html && (bundles.is_some_and(|b| b.prunes()) || config.id_attribute),
            bundles.is_some_and(|b| b.prunes()),
        ),
        is_html && content_map.is_some(),
    );
    for step in steps {
        let pass: Result<String, String> = match step {
            PosthtmlStep::Node(picked) => match &config.js_posthtml {
                Some(js) => (js.run)(&html, on, &picked).map_err(|why| {
                    why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                        .unwrap_or(&why)
                        .to_string()
                }),
                None => Ok(html.clone()),
            },
            PosthtmlStep::Native(parts) if native => {
                let input_path = page_string("inputPath");
                crate::plugins::rss::posthtml::parse(&html).and_then(|mut tree| {
                    if let Some(b) = bundles.filter(|_| parts.prune) {
                        b.prune_tree(&mut tree);
                        if is_html {
                            b.pluck_tree(&page_string("url"), &mut tree);
                        }
                    }
                    if parts.ids && config.id_attribute {
                        crate::plugins::id_attribute::apply(&mut tree, &input_path)?;
                    }
                    // The URL callbacks run after the posthtml plugins.
                    if let Some(map) = content_map.filter(|_| parts.urls) {
                        crate::plugins::input_path_to_url::apply(&mut tree, map, &input_path)?;
                    }
                    Ok(crate::plugins::rss::posthtml::render(
                        &tree,
                        crate::plugins::rss::posthtml::Closing::Default,
                    ))
                })
            }
            PosthtmlStep::Native(_) => continue,
        };
        html = pass.map_err(|why| TransformFail::new(codes::PLUGIN_FAILED, why))?;
    }
    // The HTML `<base>` plugin's URL callback runs last (priority -2), as 11ty has it with
    // `this.baseHref || opts.baseHref`: with any base `renderTransforms` was given, `/` too, else
    // when the plugin's own isn't `/` (a `pathPrefix`, or `baseHref: ""`).
    let given = on
        .base_href
        .js_truthy()
        .then(|| on.base_href.to_js_string());
    let page_url = page_string("url");
    let prefix = config.path_prefix.as_deref().unwrap_or("/");
    let html_base = match &given {
        Some(base) => {
            config
                .has_html_base()
                .then_some((base.as_str(), prefix, Some(page_url.as_str())))
        }
        None => config.html_base.and_then(|plugin| {
            let href = plugin.href(prefix);
            (href != "/").then_some((href, prefix, None))
        }),
    };
    if let Some((base, prefix, page_url)) = html_base.filter(|_| is_html) {
        let mut tree = crate::plugins::rss::posthtml::parse(&html)
            .map_err(|why| TransformFail::new(codes::PLUGIN_FAILED, why))?;
        crate::plugins::rss::urls::transform(&mut tree, &mut |u, _, _| {
            let u = u.trim_matches(crate::plugins::rss::posthtml::js_space);
            // A delayed bundle's placeholder is a URL like any other here, as in 11ty.
            crate::plugins::rss::base::transform_url_with(u, base, prefix, page_url)
        })
        .map_err(|why| TransformFail::new(codes::PLUGIN_FAILED, why))?;
        html = crate::plugins::rss::posthtml::render(
            &tree,
            crate::plugins::rss::posthtml::Closing::Default,
        );
    }
    if last_stage(config) == Some(TransformStage::Plugin) {
        for t in transforms_at(config, TransformStage::Config) {
            html = run_js(t, &html)?;
        }
        html = finish_delayed(bundles, on, html, entry)?;
    }
    Ok((html, buffer))
}

fn finish_delayed(
    bundles: Option<&crate::plugins::bundle::Bundles>,
    on: &TransformPage<'_>,
    html: String,
    entry: bool,
) -> Result<String, TransformFail> {
    match bundles {
        Some(b) => b
            .finish_delayed(on.page, html, entry)
            .map_err(|why| TransformFail::new(codes::WRITE_FAILED, why)),
        None => Ok(html),
    }
}

/// What is left of [`run_transforms`] after [`first_transforms`]. The first call waits for `turn`.
fn last_transforms(
    config: &crate::options::ConfigOptions,
    bundles: Option<&crate::plugins::bundle::Bundles>,
    mut html: String,
    on: &TransformPage<'_>,
    entry: bool,
    mut buffer: bool,
    mut turn: Option<Turn>,
) -> Result<String, TransformFail> {
    use crate::options::TransformStage;
    let _adding = bundles.map(|_| crate::plugins::bundle::adding_to(on.page.get("url")));
    let last = last_stage(config);
    for t in last.into_iter().flat_map(|s| transforms_at(config, s)) {
        html = run_transform(t, &html, on, &mut buffer, turn.take())?;
    }
    if last == Some(TransformStage::Plugin) {
        return Ok(html);
    }
    finish_delayed(bundles, on, html, entry)
}

/// Which of Brrrty's own plugins a [`PosthtmlStep::Native`] step runs.
#[derive(Debug, PartialEq, Clone, Copy)]
struct NativeParts {
    /// The bundles' pruning (priority 0, first in 11ty's list).
    prune: bool,
    /// The heading ids (priority 0, where the config added the IdAttributePlugin).
    ids: bool,
    /// The URL callbacks (after every plugin).
    urls: bool,
}

impl NativeParts {
    const ALL: NativeParts = NativeParts {
        prune: true,
        ids: true,
        urls: true,
    };
    const URLS: NativeParts = NativeParts {
        prune: false,
        ids: false,
        urls: true,
    };
}

/// One group of 11ty's posthtml pass for a page.
#[derive(Debug, PartialEq)]
enum PosthtmlStep {
    /// Some of Brrrty's own plugins and URL callbacks, in Rust.
    Native(NativeParts),
    /// The config's plugins (indexes into `JsPosthtml::plugins`), in Node, in 11ty's order.
    Node(Vec<usize>),
}

/// The groups of a page's posthtml pass, in order. `native` is whether Brrrty has plugins of its
/// own here (heading ids or the bundles' pruning; with the bundles' flag), `urls` whether it has
/// URL callbacks (they run after every plugin). 11ty's list at priority 0 reads: the bundles'
/// pruning first (added by the default config), then the config's plugins in the order added,
/// the IdAttributePlugin among them where the config added it. Positive priorities run before
/// all of that.
fn posthtml_steps(
    js: Option<&JsPosthtml>,
    extension: &str,
    (native, bundles): (bool, bool),
    urls: bool,
) -> Vec<PosthtmlStep> {
    use PosthtmlStep::{Native, Node};
    let mut mine = plugins_for(js, extension);
    if mine.is_empty() {
        return vec![Native(NativeParts::ALL)];
    }
    let js = js.expect("some plugins");
    let plugin = |i: usize| &js.plugins[i];
    // 11ty keeps each extension's plugins sorted by descending priority, ties as added.
    mine.sort_by(|a, b| {
        plugin(*b)
            .priority
            .partial_cmp(&plugin(*a).priority)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(plugin(*a).seq.cmp(&plugin(*b).seq))
    });
    if !native {
        // Only the URL callbacks, if any, are Brrrty's: they run last.
        return vec![Node(mine), Native(NativeParts::URLS)];
    }
    let high = mine
        .iter()
        .take_while(|i| plugin(**i).priority > 0.0)
        .count();
    let mut rest = mine.split_off(high);
    // Priority-0 plugins added before the IdAttributePlugin run between the pruning and the ids.
    let between = match js.id_attribute_seq {
        Some(seq) => rest
            .iter()
            .take_while(|i| plugin(**i).priority == 0.0 && plugin(**i).seq < seq)
            .count(),
        None => 0,
    };
    let after = rest.split_off(between);
    let mut steps = Vec::new();
    // Without the pruning between them, `mine` and `rest` are one posthtml pass.
    if between > 0 && !bundles {
        mine.extend(std::mem::take(&mut rest));
    }
    if !mine.is_empty() {
        steps.push(Node(mine));
    }
    if between == 0 {
        steps.push(Native(NativeParts {
            prune: bundles,
            ids: true,
            urls: after.is_empty(),
        }));
    } else {
        if bundles {
            steps.push(Native(NativeParts {
                prune: true,
                ids: false,
                urls: false,
            }));
        }
        if !rest.is_empty() {
            steps.push(Node(rest));
        }
        steps.push(Native(NativeParts {
            prune: false,
            ids: true,
            urls: after.is_empty(),
        }));
    }
    if !after.is_empty() {
        steps.push(Node(after));
        // The URL callbacks run after every plugin: a pass of their own.
        if urls {
            steps.push(Native(NativeParts::URLS));
        }
    }
    steps
}

/// The text of `file` when it opens with `---` and a letter (a front matter language), read
/// without the cost of reading every file whole. `any_block`: any `---` opener (the config
/// parses plain YAML blocks too).
/// `delimiters` are the config's front matter fences.
fn read_if_script_front_matter(
    file: &Path,
    any_block: bool,
    delimiters: &crate::options::FrontMatterDelimiters,
) -> Option<String> {
    use std::io::Read;
    if delimiters.is_custom() {
        // A custom fence: check the opener plus a language or space after it.
        let open = delimiters.open.as_bytes();
        let mut head = vec![0u8; open.len() + 4];
        let mut f = fs::File::open(file).ok()?;
        let mut n = 0;
        while n < head.len() {
            match f.read(&mut head[n..]).ok()? {
                0 => break,
                k => n += k,
            }
        }
        let head = &head[..n];
        let head = head.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(head);
        if !(head.starts_with(open) || any_block) {
            return None;
        }
        return fs::read_to_string(file).ok();
    }
    let mut head = [0u8; 8];
    let mut f = fs::File::open(file).ok()?;
    let n = f.read(&mut head).ok()?;
    let head = &head[..n];
    let head = head.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(head);
    if !(head.starts_with(b"---")
        && (head
            .get(3)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b' '))
        || any_block)
    {
        return None;
    }
    fs::read_to_string(file).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(plugins: &[(&str, f64, u64)], id_attribute_seq: Option<u64>) -> JsPosthtml {
        JsPosthtml {
            plugins: plugins
                .iter()
                .map(|(e, priority, seq)| crate::JsPosthtmlPlugin {
                    extensions: e.split(',').map(str::to_string).collect(),
                    priority: *priority,
                    seq: *seq,
                })
                .collect(),
            id_attribute_seq,
            run: std::sync::Arc::new(|h, _, _| Ok(h.to_string())),
        }
    }

    /// 11ty's one posthtml pass, split into Brrrty's groups and the config's.
    #[test]
    fn posthtml_groups_follow_priority_and_order_added() {
        use PosthtmlStep::{Native, Node};
        let all = NativeParts::ALL;
        let urls = NativeParts::URLS;
        let parts = |prune, ids, urls| Native(NativeParts { prune, ids, urls });
        // Only Node plugins: priority, then order added; the URL callbacks (if any) last.
        let j = js(
            &[
                ("html", -1.0, 0),
                ("html,css", 5.0, 1),
                ("css", 9.0, 2),
                ("html", 0.0, 3),
            ],
            None,
        );
        assert_eq!(
            posthtml_steps(Some(&j), "html", (false, false), false),
            vec![Node(vec![1, 3, 0]), Native(urls)]
        );
        assert_eq!(
            posthtml_steps(Some(&j), "css", (false, false), false),
            vec![Node(vec![2, 1]), Native(urls)]
        );
        // Nothing for this extension: Brrrty's pass alone, as before.
        assert_eq!(
            posthtml_steps(Some(&j), "xml", (true, false), true),
            vec![Native(all)]
        );
        assert_eq!(
            posthtml_steps(None, "html", (true, false), true),
            vec![Native(all)]
        );
        // Heading ids at seq 2: seq 1 and priority 5 before, seq 3 and priority -1 after.
        let j = js(
            &[
                ("html", 0.0, 1),
                ("html", 5.0, 4),
                ("html", 0.0, 3),
                ("html", -1.0, 0),
            ],
            Some(2),
        );
        assert_eq!(
            posthtml_steps(Some(&j), "html", (true, false), false),
            vec![
                Node(vec![1, 0]),
                parts(false, true, false),
                Node(vec![2, 3])
            ]
        );
        // Never two Node steps in a row: each is a round trip into Node.
        for ext in ["html", "css", "xml"] {
            for flags in [(true, true), (true, false), (false, true), (false, false)] {
                for urls in [true, false] {
                    let steps = posthtml_steps(Some(&j), ext, flags, urls);
                    assert!(
                        !steps.windows(2).any(|w| matches!(w, [Node(_), Node(_)])),
                        "{ext} {flags:?} {urls}: {steps:?}"
                    );
                }
            }
        }
        // The link rewriting runs after every plugin: a pass of its own after the last Node.
        assert_eq!(
            posthtml_steps(Some(&j), "html", (true, false), true).last(),
            Some(&Native(urls))
        );
        // With the bundles: the pruning runs first at priority 0, then the config's priority-0
        // plugins added before the ids (11ty 3.1.8 probes `posthtml-prune-order-ids`), then the
        // ids, then the rest.
        assert_eq!(
            posthtml_steps(Some(&j), "html", (true, true), false),
            vec![
                Node(vec![1]),
                parts(true, false, false),
                Node(vec![0]),
                parts(false, true, false),
                Node(vec![2, 3])
            ]
        );
        let j = js(&[("html", 3.0, 0)], None);
        assert_eq!(
            posthtml_steps(Some(&j), "html", (true, true), true),
            vec![Node(vec![0]), parts(true, true, true)]
        );
        // 11ty 3.1.8 probes: the pruning (priority 0) runs before a config's priority-0 plugin.
        let j = js(&[("html", 0.0, 0)], None);
        assert_eq!(
            posthtml_steps(Some(&j), "html", (true, true), false),
            vec![parts(true, true, false), Node(vec![0])]
        );
    }

    /// From `Template.getMappedDate`: which pages read their date from disk.
    #[test]
    fn the_locale_must_be_en_us_in_every_variable_node_may_take() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let m = |p| locale_mismatch(env(p)).map(|(n, v)| format!("{n}={v}"));
        assert_eq!(m(&[]), None);
        assert_eq!(m(&[("LANG", "en_US.UTF-8")]), None);
        assert_eq!(m(&[("LANG", "C.UTF-8")]), None);
        assert_eq!(m(&[("LC_ALL", "POSIX"), ("LANG", "C")]), None);
        assert_eq!(
            m(&[("LANG", "en_GB.UTF-8")]).as_deref(),
            Some("LANG=en_GB.UTF-8")
        );
        assert_eq!(
            m(&[("LANG", "en_CA.UTF-8")]).as_deref(),
            Some("LANG=en_CA.UTF-8")
        );
        assert_eq!(m(&[("LANG", "")]).as_deref(), Some("LANG="));
        assert_eq!(
            m(&[("LC_ALL", ""), ("LANG", "en_US.UTF-8")]).as_deref(),
            Some("LC_ALL=")
        );
        assert_eq!(
            m(&[("LC_ALL", "C"), ("LANG", "fr_FR.UTF-8")]).as_deref(),
            Some("LANG=fr_FR.UTF-8")
        );
        assert_eq!(
            m(&[("LC_MESSAGES", "de_DE.UTF-8"), ("LANG", "en_US.UTF-8")]).as_deref(),
            Some("LC_MESSAGES=de_DE.UTF-8")
        );
        // LC_TIME and LANGUAGE don't set Node's default locale.
        assert_eq!(m(&[("LC_TIME", "fr_FR.UTF-8"), ("LANGUAGE", "fr")]), None);
        assert_eq!(
            locale_message("LANG", "en_GB.UTF-8"),
            "LANG=en_GB.UTF-8, so 11ty formats dates like %x in en-GB (15/03/2024); Brrrty uses en-US (3/15/2024)"
        );
        assert!(locale_message("LANG", "").contains("`und` (M03"));
    }

    #[test]
    fn which_pages_read_their_date_from_disk() {
        let s = |t: &str| Value::String(t.into());
        let plain = "./src/a.md";
        let dated_path = "./src/posts/2020-03-04-a.md";
        for (date, path) in [
            (Some(s("2020-01-01")), plain),
            (None, dated_path),
            (None, "./2021-05-06/c.html"),
            (Some(s("")), dated_path),
            (Some(Value::Bool(false)), dated_path),
        ] {
            assert_eq!(page_date(date.as_ref(), path), DateSource::Known, "{path}");
        }
        for (date, path) in [
            (None, plain),
            (None, "./src/2020-3-04-a.md"),
            (Some(s("")), plain),
            (Some(s("Last Modified")), dated_path),
            (Some(s("created")), dated_path),
        ] {
            assert_eq!(page_date(date.as_ref(), path), DateSource::File, "{path}");
        }
        for special in ["git Last Modified", "GIT CREATED"] {
            assert_eq!(page_date(Some(&s(special)), dated_path), DateSource::Git);
        }
    }

    #[test]
    fn contained_output_path_accepts_plain_relative_paths() {
        let out = Path::new("/site/_site");
        assert_eq!(
            contained_output_path(out, Path::new("a/b/index.html")),
            Some(PathBuf::from("/site/_site/a/b/index.html"))
        );
    }

    #[test]
    fn contained_output_path_refuses_escapes() {
        let out = Path::new("/site/_site");
        for bad in ["../x.html", "a/../../x.html", "/etc/passwd", "", "."] {
            assert_eq!(contained_output_path(out, Path::new(bad)), None, "{bad}");
        }
    }

    /// The worker reads the pages itself: sending them took a second for 7,000 pages, whether or
    /// not a handler looks at them (brrrty#1175).
    #[test]
    fn after_handlers_are_sent_where_the_pages_are_not_the_pages() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.html"), "the page's text").unwrap();
        let page = WrittenPage {
            source: PathBuf::from("src/a.md"),
            url: "/a.html".to_string(),
            output: PathBuf::from("a.html"),
            moved_to: None,
            hash: 0,
            random: false,
            random_path: false,
        };
        let sent = event_results(&[page], t.path(), Path::new("/site"), "./_site/");
        let [brrrty_js::Value::Object(o)] = &sent[..] else {
            panic!("{sent:?}");
        };
        assert!(!format!("{o:?}").contains("the page's text"), "{o:?}");
        let file = t.path().join("a.html").display().to_string();
        assert_eq!(
            o.get("file"),
            Some(&brrrty_js::Value::String(file.as_str().into()))
        );
    }
}
