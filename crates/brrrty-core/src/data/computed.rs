//! `eleventyComputed`: template-string values (Liquid or Nunjucks) rendered
//! against the page's data in 11ty's dependency order.
//!
//! Probed against 11ty 3.1.8 (`Template.addComputedData`, `ComputedData`):
//!
//! - Every leaf of the merged `eleventyComputed` object is one entry, named
//!   by its dotted path. Strings and arrays are template entries (an array is
//!   one entry, with every string inside rendered, nested objects and arrays
//!   too); an object recurses; anything else is set as it is.
//! - A template entry depends on another entry when one of its top-level
//!   `{{ }}` outputs starts with that entry's exact name: LiquidJS's
//!   `parseForSymbols` takes the text before the first `|`. Reads inside
//!   tags, in strings, through an index or of a parent object are not seen.
//!   Nunjucks's (`brrrty_nunjucks::Engine::symbols`) sees every variable, extended
//!   by `.name` steps. The language is the page's preprocessor's, by its
//!   extension, whatever its `templateEngineOverride`.
//! - The entries run in the order `dependency-graph` 1.0.0 gives, and a
//!   cycle aborts 11ty. Each result is stored with `lodash.set`.
//! - Entries read the data as it is when they run, so an entry the order
//!   puts later still holds its original value.
//! - Only an entry that names a `collections.x`, or reads one that does,
//!   waits for the collections (`isUsesStartsWith(entry, "collections.")`).
//!   `collections[tag]` and a bare `collections` run at once, on the
//!   collections made so far: a page that paginates one has some of them.
//! - `page.url` and `page.outputPath` are the first two entries, each a
//!   run of the permalink. They depend on a computed `permalink` (11ty finds
//!   that by running the permalink on marker data), so a plain permalink
//!   reading a computed key sees the key's original value, and a computed
//!   `permalink` reading `page.url` is a cycle.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::runtime::PageStep;
use brrrty_js::traps::{FollowWrites, LateReads};
use indexmap::IndexMap;

use super::js::Gave;
use crate::frontmatter::Data;
use crate::permalink::{Locator, Permalink};
use crate::problem::{Problem, codes};
use crate::render::DataEngine;
use crate::templates::{Lang, Langs, PageText, TplError, nunjucks_problem};

/// Top-level keys a computed value may not set: they change how the page is
/// built, or 11ty owns them. `date`, `tags` and `eleventyExcludeFromCollections`
/// are data only (probed: `page.date` keeps the original date).
const REFUSED_ROOTS: &[&str] = &[
    "templateEngineOverride",
    "eleventyComputed",
    "eleventyDataSchema",
    "pagination",
    "dynamicPermalink",
    "eleventyAllowMissingExtension",
    "permalinkBypassOutputDir",
    "eleventy",
    "pkg",
];

/// The computed entries of a page, and the order to run them in.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    /// What renders the values; with no language (`templateEngineOverride`
    /// of `html`, `""` or `false`), they are set as written (probed).
    engine: DataEngine,
    /// Every entry, in the order 11ty adds them: `page.url`,
    /// `page.outputPath`, then the keys in JavaScript key order.
    leaves: Vec<Leaf>,
    /// What each entry reads, when that is known without running anything:
    /// a template string's symbols. A function's reads are found per page,
    /// by running it on 11ty's proxy data.
    reads: Vec<Option<Vec<String>>>,
    /// The page's `permalink` is computed.
    computed_permalink: bool,
    /// The page's `permalink` is computed by a function or a template string, not set as a
    /// literal value.
    permalink_computed_by_code: bool,
    /// The order, when no entry is a function.
    order: Option<Vec<usize>>,
    /// The page is of a custom extension (`addExtension`), whose `compile` renders every string
    /// (11ty's `Custom.needsCompilation` is always true): its name and the page's file.
    extension: Option<(String, std::path::PathBuf)>,
    /// 11ty renders an array in place, in an `eleventyComputed` the pages of a pagination share
    /// (see [`brrrty_js::EleventyVersion::renders_computed_arrays_in_place`]).
    arrays_in_place: bool,
}

#[derive(Debug, Clone, Copy)]
enum PageEntry {
    Url,
    OutputPath,
}

/// A page's data with every computed value set, and where the permalink
/// put the page.
pub(crate) struct Applied {
    /// Keys of the front matter whose value a function wrote into.
    pub front: Vec<(String, Value)>,
    pub data: IndexMap<String, Value>,
    pub permalink: Permalink,
    /// The functions that read `collections`, to run once they are built.
    pub deferred: Vec<AfterCollections>,
    /// Keys set here that Nunjucks doesn't see (see [`hides`]).
    pub hidden: Vec<String>,
}

/// Whether setting a top-level key that holds `old` to what an entry `gave` hides it from Nunjucks. 11ty 2.x
/// gives a paginated page its data as a proxy of the page's own values over the template's,
/// without a `set` trap: a key only the template's data has is made non-enumerable by being set,
/// so Nunjucks, which copies the data, doesn't get it. Liquid and `data.key` in JavaScript still
/// do. lodash doesn't set a value equal to the one there: for a list or object, the same one, not
/// one with the same in it (probed on 1.0.2, 2.0.0, 2.0.1 and 3.0.0).
fn hides(old: Option<&Value>, gave: &Gave) -> bool {
    match (old, &gave.value) {
        (None, _) => false,
        (Some(Value::Undefined), Value::Undefined) | (Some(Value::Null), Value::Null) => false,
        (Some(Value::Bool(a)), Value::Bool(b)) => a != b,
        (Some(Value::Number(a)), Value::Number(b)) => a != b && !(a.is_nan() && b.is_nan()),
        (Some(Value::String(a)), Value::String(b)) => a != b,
        // value-wildcard-ok: two of different kinds, or lists and objects, which `kept` is about
        _ => !gave.kept,
    }
}

/// The keys of a page that setting them hides from Nunjucks (see [`hides`]).
struct Hiding<'a> {
    /// The template's data, on a page where that can happen.
    under: Option<&'a Data>,
    keys: Vec<String>,
}

impl Hiding<'_> {
    /// The template's value of the top-level key at `path`.
    fn under(&self, path: &[String]) -> Option<&Value> {
        match path {
            [key] => self.under?.get(key),
            _ => None,
        }
    }
}

/// Marks among the traps Node gets with a page's data, for what 11ty 2.x hides (see [`hides`]):
/// a hidden key is there, but not enumerable, so `{ ...data }` and `Object.keys` leave it out.
const HIDDEN_MARK: &str = "\0hidden";
/// A key a computed function may yet hide: Node does so when it sets a new value there.
const UNDER_MARK: &str = "\0under";

/// `traps` with the marks for the keys `hidden` and `under`.
pub(crate) fn marked<'a>(
    traps: Cow<'a, brrrty_js::Lacks>,
    hidden: &[String],
    under: &[String],
) -> Cow<'a, brrrty_js::Lacks> {
    if hidden.is_empty() && under.is_empty() {
        return traps;
    }
    let mut traps = traps.into_owned();
    traps.extend(hidden.iter().map(|k| (k.clone(), HIDDEN_MARK.to_string())));
    traps.extend(under.iter().map(|k| (k.clone(), UNDER_MARK.to_string())));
    Cow::Owned(traps)
}

/// `data` as Nunjucks gets it: without the keys in `hidden`.
pub(crate) fn without_hidden<'a>(data: &'a Data, hidden: &[String]) -> Cow<'a, Data> {
    let mut seen = Cow::Borrowed(data);
    for key in hidden {
        if seen.contains_key(key) {
            seen.to_mut().shift_remove(key);
        }
    }
    seen
}

/// A computed function that reads `collections`: 11ty runs it after the
/// collections are made (`resolveRemainingComputedData`), so Brrrty does too.
#[derive(Debug, Clone)]
pub(crate) struct AfterCollections {
    path: Vec<String>,
    key: String,
    what: Late,
    /// The template's data has the key this sets, on a page where that can hide it.
    clashes: bool,
    /// Until it runs, the key holds `""` in 11ty: see [`AfterCollections::is_empty_until_run`].
    empty: bool,
    /// The page computes something with a function: 11ty runs those on the page's data first, and
    /// sets every computed key it lacks to `""` for that (`ComputedDataProxy.getProxyData`).
    beside_function: bool,
}

/// What a deferred entry is.
#[derive(Debug, Clone)]
enum Late {
    Function(brrrty_js::FnHandle),
    /// A template string (or a list or map of them), rendered with the
    /// page's data once it has the collections.
    Template(Arc<Plan>, Value),
}

impl AfterCollections {
    /// The dotted path it sets, in parts.
    pub(crate) fn path(&self) -> &[String] {
        &self.path
    }

    /// The top-level data key it sets.
    pub(crate) fn root(&self) -> &str {
        &self.path[0]
    }

    /// Whether 11ty has `""` under [`AfterCollections::root`] while the collections are made:
    /// it sets the whole key, to a function or a string, and the page's data had no value there,
    /// which 11ty would keep. An object is shared with the page, so it later shows the value, and
    /// a list is `""` in one 11ty and its unrendered parts in another.
    pub(crate) fn is_empty_until_run(&self) -> bool {
        self.empty
    }

    /// Whether that `""` is in the page's data, for certain. A page that computes nothing with a
    /// function has nothing there instead (probed on 2.0.1, 3.0.0, 3.1.2 and 3.1.8).
    pub(crate) fn is_set_empty(&self) -> bool {
        self.empty && self.beside_function
    }

    /// Whether it is a JavaScript function, which gets the page's data itself.
    pub(crate) fn is_function(&self) -> bool {
        matches!(self.what, Late::Function(_))
    }

    /// Whether it is an array that 11ty renders in the one the pages of a pagination share.
    pub(crate) fn is_shared_array(&self) -> bool {
        matches!(&self.what, Late::Template(plan, Value::Array(_)) if plan.arrays_in_place)
    }
}

/// What a deferred function wrote onto the data of a page in its collections.
pub(crate) struct PageWrite {
    /// The item's `inputPath`, `url` and `outputPath`.
    pub page: [Value; 3],
    pub key: String,
    pub value: Value,
    /// Where the order of the calls isn't known, what this call added itself.
    pub added: Option<Added>,
}

/// How one call added to a page's data (see [`FollowWrites::Add`]).
#[derive(Clone, Copy)]
pub(crate) struct Added {
    /// How many promise steps after it started. `None`: not known.
    pub step: Option<u32>,
    /// The value is what it put at the end of a list.
    pub list: bool,
}

/// A key of the page's own data that a computed function wrote into, with its value now.
struct OwnWrite {
    key: String,
    value: Value,
    /// The write is inside a list, which the front matter shares with the data.
    listed: bool,
}

/// Takes what a function wrote into its page's own data off its result (see `followOwn` in the
/// worker).
fn take_own_writes(v: &mut Value) -> Vec<OwnWrite> {
    let Value::Object(o) = v else {
        return Vec::new();
    };
    let (Some(result), Some(Value::Array(list))) = (o.get("brrrty:result"), o.get("brrrty:own"))
    else {
        return Vec::new();
    };
    let writes = list
        .iter()
        .filter_map(|w| match w {
            Value::Array(w) => match w.as_slice() {
                [Value::String(key), value, Value::Bool(listed)] => Some(OwnWrite {
                    key: key.to_string(),
                    value: value.clone(),
                    listed: *listed,
                }),
                // value-wildcard-ok: the worker sends no other shape.
                _ => None,
            },
            // value-wildcard-ok: the worker sends no other shape.
            _ => None,
        })
        .collect();
    let result = result.clone();
    *v = result;
    writes
}

/// The computed value `computed` writes inside a list under `key`, after a write under it that wasn't
/// in one. 11ty's front matter has the write in the list only, and Brrrty has one value for the key.
fn both_writes(computed: &str, key: &str) -> Problem {
    Problem::error(
        codes::JS_DATA_FUNCTION,
        format!(
            "the function of computed key `{computed}` changes the data it is given: it writes inside a list in `{key}`, after another write into `{key}` outside a list, and 11ty's `template.frontMatter` then has only the write in the list; Brrrty can't follow that, so return a new value instead"
        ),
    )
}

/// A function's result, without what was written onto pages, which goes to `writes`: `Some` when
/// the worker says something was.
fn take_writes(v: Value, writes: &mut Option<Vec<PageWrite>>) -> Value {
    let Value::Object(o) = &v else {
        return v;
    };
    let (Some(result), Some(Value::Array(list))) = (o.get("brrrty:result"), o.get("brrrty:writes"))
    else {
        return v;
    };
    let writes = writes.get_or_insert_default();
    for w in list.iter() {
        if let Value::Array(w) = w
            && let [input, url, output, Value::String(key), value, how @ ..] = w.as_slice()
        {
            let added = if let [Value::Number(step), Value::Bool(list), _] = how {
                Some(Added {
                    step: (*step >= 0.0).then_some(*step as u32),
                    list: *list,
                })
            } else {
                None
            };
            writes.push(PageWrite {
                page: [input.clone(), url.clone(), output.clone()],
                key: key.to_string(),
                value: value.clone(),
                added,
            });
        }
    }
    result.clone()
}

/// Run the entries a page's computed data deferred, in order, on its data
/// with the collections in it, and set each result. Gives back what the
/// renders read as undefined, for the caller's `missing_data_problem` check, and puts what the
/// functions wrote onto pages in `writes` (see [`FollowWrites`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_deferred(
    data: &mut Data,
    deferred: &[AfterCollections],
    traps: &[(String, String)],
    langs: &Langs<'_>,
    shown: &Path,
    follow: FollowWrites,
    late_reads: LateReads,
    writes: &mut Option<Vec<PageWrite>>,
    hidden: &mut Vec<String>,
) -> Result<BTreeSet<String>, Problem> {
    let mut undefined = BTreeSet::new();
    if deferred.is_empty() {
        return Ok(undefined);
    }
    let calls = if deferred.iter().any(|d| matches!(d.what, Late::Function(_))) {
        Some(super::js_calls().ok_or_else(|| {
            Problem::error(
                codes::JS_DATA_FUNCTION,
                "this page's computed data has functions, and JavaScript data isn't running",
            )
            .with_path(shown)
        })?)
    } else {
        None
    };
    let mut page: Option<super::JsPage<'_>> = None;
    let mut at = 0;
    while at < deferred.len() {
        let d = &deferred[at];
        let set = |data: &mut Data, hidden: &mut Vec<String>, d: &AfterCollections, gave: Gave| {
            shapes_the_page(&d.path, &gave.value).map_err(|p| p.with_path(shown))?;
            if d.clashes && hides(data.get(d.root()), &gave) {
                hidden.push(d.key.clone());
            }
            set_path(data, &d.path, gave.value).map_err(|why| {
                unsupported(
                    format!("computed key `{}` can't be set: {why}", d.key),
                    format!(
                        "Compute the whole `{}` value instead, or set it in front matter.",
                        d.path[0]
                    ),
                )
                .with_path(shown)
            })
        };
        if let Late::Template(plan, value) = &d.what {
            let out = plan.render(
                value,
                &d.key,
                langs,
                shown,
                &without_hidden(
                    data,
                    if plan.engine.lang == Some(Lang::Nunjucks) && plan.extension.is_none() {
                        hidden
                    } else {
                        &[]
                    },
                ),
                None,
                &mut undefined,
                traps,
            )?;
            if d.is_shared_array() {
                let mut own = vec!["eleventyComputed".to_string()];
                own.extend(d.path.iter().cloned());
                let _ = set_path(data, &own, out.clone());
                if let Some(p) = page.as_mut() {
                    p.set(&own.join("."), &out);
                }
            }
            set(data, hidden, d, Gave::made(out.clone()))?;
            if let Some(p) = page.as_mut() {
                p.set(&d.key, &out);
            }
            at += 1;
            continue;
        }
        // This function and the ones right after it, in one round trip.
        let mut run: Vec<(brrrty_js::FnHandle, Option<&str>)> = Vec::new();
        let from = at;
        while let Some(AfterCollections {
            what: Late::Function(f),
            key,
            ..
        }) = deferred.get(at)
        {
            run.push((*f, Some(key.as_str())));
            at += 1;
        }
        if page.is_none() {
            let calls = calls.as_ref().expect("has functions");
            let under: Vec<String> = deferred[from..]
                .iter()
                .filter(|d| d.clashes)
                .map(|d| d.key.clone())
                .collect();
            let (p, _) = calls.page_with_vars(
                &Value::Object(Arc::new(data.clone())),
                &marked(Cow::Borrowed(traps), hidden, &under),
                &[],
                &[],
                shown,
            )?;
            page = Some(p);
        }
        let p = page.as_mut().expect("just made");
        let following = brrrty_js::traps::swap_follow_writes(follow);
        // Those after the page's first are told apart where they are sent (`LateReads::next`).
        let first = if from == 0 { late_reads } else { LateReads::No };
        let reading = brrrty_js::traps::swap_late_reads(first);
        let values = p.run(&run);
        brrrty_js::traps::swap_late_reads(reading);
        brrrty_js::traps::swap_follow_writes(following);
        let values = values.map_err(|(which, e)| match which {
            Some(n) => Problem {
                message: format!("{} (computing `{}`)", e.message, deferred[from + n].key),
                ..e
            },
            None => e,
        })?;
        for (d, gave) in deferred[from..at].iter().zip(values) {
            let value = take_writes(gave.value, writes);
            set(data, hidden, d, Gave { value, ..gave })?;
        }
    }
    if let Some(p) = page {
        p.finish()?;
    }
    Ok(undefined)
}

/// A page's data in Node, sent only once a function has to run there.
struct NodePage<'a> {
    calls: &'a super::JsCalls,
    base: &'a Data,
    locator: &'a Locator<'a>,
    /// The computed keys.
    keys: Vec<String>,
    shown: &'a Path,
    open: Option<super::JsPage<'a>>,
    /// What was set before it was sent.
    set: Vec<(String, Value)>,
}

impl<'a> NodePage<'a> {
    fn opened(&mut self, hiding: &Hiding<'_>) -> Result<&mut super::JsPage<'a>, Problem> {
        if self.open.is_none() {
            let traps = self.traps(hiding);
            let (mut p, _) = self.calls.page_with_vars(
                &Value::Object(Arc::new(self.base.clone())),
                &traps,
                &self.keys,
                &[],
                self.shown,
            )?;
            for (key, value) in self.set.drain(..) {
                p.set(&key, &value);
            }
            self.open = Some(p);
        }
        Ok(self.open.as_mut().expect("just made"))
    }

    /// The page's traps, with what is hidden so far and what may yet be. A key set before the
    /// data is sent is decided already.
    fn traps(&self, hiding: &Hiding<'_>) -> Cow<'a, brrrty_js::Lacks> {
        let under: Vec<String> = self
            .keys
            .iter()
            .filter(|k| {
                hiding.under.is_some_and(|u| u.contains_key(k.as_str()))
                    && !self.set.iter().any(|(set, _)| set == *k)
            })
            .cloned()
            .collect();
        marked(Cow::Borrowed(self.locator.traps), &hiding.keys, &under)
    }

    /// Set a dotted key of the page's data, wherever it is.
    fn set(&mut self, key: &str, value: &Value) {
        match self.open.as_mut() {
            Some(p) => p.set(key, value),
            None => self.set.push((key.to_string(), value.clone())),
        }
    }
}

/// Roots that decide where a page goes or which collections it is in: a
/// value computed after the collections can't change them.
const FIRST_PASS_ROOTS: &[&str] = &[
    "permalink",
    "layout",
    "tags",
    "date",
    "eleventyExcludeFromCollections",
];

/// What a template string rendered while its page is placed reads: the page's data, with the
/// collections made so far when 11ty has some there.
pub(crate) fn scope_with(data: &Data, so_far: Option<&Value>) -> Value {
    let mut scope = data.clone();
    if let Some(c) = so_far {
        scope.insert("collections".into(), c.clone());
    }
    Value::Object(Arc::new(scope))
}

/// Where the data's own `eleventyComputed` has the entry at `path`.
fn own_path(path: &[String]) -> Vec<String> {
    let mut own = vec!["eleventyComputed".to_string()];
    own.extend(path.iter().cloned());
    own
}

/// The computed array at `path`, which 11ty has one of for every page of a pagination, and which
/// pages would render differently: 11ty shows one page's text on the others.
pub(crate) fn shared_array_problem(path: &[String]) -> Problem {
    unsupported(
        format!(
            "computed key `{}` is an array, which 11ty renders in place for every page of this pagination at once, so it shows one page's text on the others",
            path.join(".")
        ),
        "Compute a string or a function for each page instead of an array.".to_string(),
    )
}

/// The problem with a computed value that can't cross, or holds a part that can't, under a key that
/// changes how the page is built. Under any other key, what reads it is refused.
fn shapes_the_page(path: &[String], value: &Value) -> Result<(), Problem> {
    match super::js::shaping_withheld(path.first().map(|root| (root, value)).into_iter()) {
        None => Ok(()),
        Some((_, what)) => Err(Problem::error(
            codes::JS_DATA_VALUE,
            format!(
                "computed key `{}` gives {what}, which can't cross from JavaScript to Brrrty exactly",
                path.join(".")
            ),
        )
        .with_help("Return plain values: objects, arrays, strings, numbers, booleans, null or Dates.")),
    }
}

fn unsupported(message: String, help: String) -> Problem {
    Problem::error(codes::COMPUTED_UNSUPPORTED, message).with_help(help)
}

impl Plan {
    /// The keys set inside a list or object `under` has. 11ty 2.x writes those into the one
    /// that every page of a pagination shares (see [`shared_between_pages`]).
    fn nested_under<'a>(&'a self, under: &'a Data) -> impl Iterator<Item = &'a [String]> {
        self.leaves.iter().filter_map(move |leaf| {
            let [root, _, ..] = leaf.path.as_slice() else {
                return None;
            };
            matches!(under.get(root), Some(Value::Object(_) | Value::Array(_)))
                .then_some(leaf.path.as_slice())
        })
    }

    /// The first key the pages of a pagination share on 11ty 2.x, and don't all set to the same
    /// value, so that all but the last would show another page's. `under` is the template's data;
    /// each page is its data with the computed values, and what it still has to compute.
    pub(crate) fn shared_between_pages<'a>(
        &self,
        under: &Data,
        pages: impl Iterator<Item = (&'a Data, &'a [AfterCollections])> + Clone,
    ) -> Option<String> {
        // One page shares with no other.
        pages.clone().nth(1)?;
        self.nested_under(under)
            .find(|path| {
                // A value made after the collections isn't known yet.
                let unknown = pages
                    .clone()
                    .any(|(_, later)| later.iter().any(|d| d.path() == *path));
                let mut values = pages.clone().map(|(data, _)| lodash_get(data, path));
                let first = values.next();
                unknown || values.any(|v| Some(v) != first)
            })
            .map(|path| path.join("."))
    }

    /// The dotted paths of the arrays that 11ty renders in the one the pages of a pagination
    /// share.
    pub(crate) fn shared_arrays(&self) -> impl Iterator<Item = &[String]> {
        self.leaves
            .iter()
            .filter(|l| self.arrays_in_place && matches!(l.value, Value::Array(_)))
            .map(|l| l.path.as_slice())
    }

    /// Whether an entry sets `root` at the top level of the data.
    pub fn sets_root(&self, root: &str) -> bool {
        self.leaves
            .iter()
            .any(|s| s.page.is_none() && s.path.first().map(String::as_str) == Some(root))
    }

    /// The plan for the merged `eleventyComputed` of a page, or `None` when
    /// there is nothing to compute (11ty ignores a value that isn't a plain
    /// object).
    ///
    /// `extension` is the custom extension (`addExtension`) of the page and its file: its
    /// `compile` renders every string, and what a string reads is found by running it on
    /// marker data, as 11ty does (`ComputedDataTemplateString.findVarsUsed`).
    pub fn new(
        data: &Data,
        engine: DataEngine,
        nunjucks: &brrrty_nunjucks::Engine,
        extension: Option<(String, std::path::PathBuf)>,
        arrays_in_place: bool,
        shown: &Path,
    ) -> Result<Option<Plan>, Problem> {
        let Some(Value::Object(computed)) = data.get("eleventyComputed") else {
            return Ok(None);
        };
        for (key, _) in Value::js_entries(computed) {
            if key == "permalink"
                && let Some(Value::Object(map)) = computed.get("permalink")
                && !map.is_empty()
            {
                return Err(unsupported(
                    "`eleventyComputed` key `permalink` as a map isn't supported yet".to_string(),
                    "Set the `permalink` map in front matter or a data file, or compute `permalink` as a string.".to_string(),
                ));
            }
            if REFUSED_ROOTS.contains(&key.as_str()) {
                return Err(unsupported(
                    format!("`eleventyComputed` key `{key}` isn't supported yet"),
                    format!("Set `{key}` in front matter or a data file instead of computing it."),
                ));
            }
        }
        let mut leaves = Vec::new();
        collect(computed, &mut Vec::new(), &mut leaves)?;
        let computed_permalink = leaves.iter().any(|l| l.path == ["permalink"]);
        // 11ty runs a function or a template string, and a literal value is set as it is.
        let permalink_computed_by_code = leaves.iter().any(|l| {
            l.path == ["permalink"] && matches!(l.value, Value::Function(_) | Value::String(_))
        });
        // 11ty adds `page.url` and `page.outputPath` before the keys.
        let own = |path: [&str; 2], entry| Leaf {
            path: path.map(String::from).to_vec(),
            value: Value::Null,
            page: Some(entry),
        };
        leaves.splice(
            0..0,
            [
                own(["page", "url"], PageEntry::Url),
                own(["page", "outputPath"], PageEntry::OutputPath),
            ],
        );

        let names: Vec<String> = leaves.iter().map(|l| l.path.join(".")).collect();
        let marked = extension.as_ref().map(|_| marker_data(&leaves, &names));
        let mut reads = Vec::with_capacity(leaves.len());
        for (leaf, name) in leaves.iter().zip(&names) {
            if leaf.page.is_some() {
                reads.push(Some(Vec::new()));
                continue;
            }
            let strings: Vec<&str> = match &leaf.value {
                Value::Function(_) => {
                    reads.push(None);
                    continue;
                }
                Value::String(s) => vec![s.as_ref()],
                Value::Array(_) if extension.is_some() => {
                    // 11ty runs a list as one unit and finds no reads in it, then compiles the
                    // marker output; Brrrty doesn't copy that.
                    return Err(unsupported(
                        format!(
                            "`eleventyComputed` key `{name}` is a list on a page of a custom extension, which isn't supported yet"
                        ),
                        format!("Compute `{name}` as a string or a function."),
                    ));
                }
                Value::Array(items) => items
                    .iter()
                    .filter_map(|v| match v {
                        Value::String(s) => Some(s.as_ref()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let mut symbols = Vec::new();
            for s in strings {
                match (&extension, &marked) {
                    (Some((ext, file)), Some(marked)) => {
                        symbols.extend(marker_reads(ext, file, s, marked, &names, shown))
                    }
                    _ => symbols.extend(symbols_of(engine, nunjucks, s, name)?),
                }
            }
            reads.push(Some(symbols));
        }
        let mut plan = Plan {
            engine,
            leaves,
            reads,
            computed_permalink,
            permalink_computed_by_code,
            order: None,
            extension,
            arrays_in_place,
        };
        if plan.reads.iter().all(Option::is_some) {
            let reads: Vec<Vec<String>> = plan.reads.iter().flatten().cloned().collect();
            plan.order = Some(plan.order_by(&reads)?);
        }
        Ok(Some(plan))
    }

    /// Whether an entry is a function, run in the page's JavaScript runtime.
    fn has_functions(&self) -> bool {
        self.order.is_none()
    }

    /// Split `order` into the entries to run now and the functions to run
    /// once the collections exist: those that name a `collections.x`, and
    /// what reads them.
    fn split_deferred(
        &self,
        order: Vec<usize>,
        reads: &[Vec<String>],
        shown: &Path,
    ) -> Result<(Vec<usize>, Vec<AfterCollections>), Problem> {
        let names: Vec<String> = self.leaves.iter().map(|l| l.path.join(".")).collect();
        let mut later: Vec<usize> = Vec::new();
        for &i in &order {
            let reads_collections = reads[i].iter().any(|r| r.starts_with("collections."));
            let after_one = reads[i]
                .iter()
                .any(|r| *r != names[i] && later.iter().any(|&j| names[j] == *r));
            if reads_collections || after_one {
                later.push(i);
            }
        }
        let beside_function = (self.leaves.iter()).any(|l| matches!(l.value, Value::Function(_)));
        let mut out = Vec::with_capacity(later.len());
        for &i in &later {
            let leaf = &self.leaves[i];
            let root = leaf.path[0].as_str();
            if FIRST_PASS_ROOTS.contains(&root) {
                return Err(unsupported(
                    format!(
                        "computed value `{}` reads `collections`, which Brrrty can't do for a value that places the page or picks its collections",
                        names[i]
                    ),
                    format!("Set `{root}` in front matter or a data file instead."),
                )
                .with_path(shown));
            }
            let what = match &leaf.value {
                Value::Function(f) => Late::Function(*f),
                // value-wildcard-ok: a function runs in JS; every other value is a template tree rendered as is
                other => Late::Template(Arc::new(self.clone()), other.clone()),
            };
            out.push(AfterCollections {
                path: leaf.path.clone(),
                key: names[i].clone(),
                what,
                clashes: false,
                empty: leaf.path.len() == 1
                    && matches!(leaf.value, Value::Function(_) | Value::String(_)),
                beside_function,
            });
        }
        let now = order.into_iter().filter(|i| !later.contains(i)).collect();
        Ok((now, out))
    }

    /// The order to run the entries in, from what each reads, as 11ty's
    /// `dependency-graph` gives it.
    fn order_by(&self, reads: &[Vec<String>]) -> Result<Vec<usize>, Problem> {
        let names: Vec<String> = self.leaves.iter().map(|l| l.path.join(".")).collect();
        let known: HashMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        let mut graph = Graph::default();
        for ((leaf, name), read) in self.leaves.iter().zip(&names).zip(reads) {
            graph.node(name);
            if leaf.page.is_some() {
                // A computed `permalink` is found by running the permalink
                // on marker data; a plain one isn't there to find.
                if self.computed_permalink {
                    let to = graph.node("permalink");
                    let from = graph.node(name);
                    graph.depend(from, to);
                }
                continue;
            }
            for symbol in read {
                if symbol != name && known.contains_key(symbol.as_str()) {
                    let to = graph.node(symbol);
                    let from = graph.node(name);
                    graph.depend(from, to);
                }
            }
        }
        let order = graph.order().map_err(|cycle| {
            let path: Vec<&str> = cycle.iter().map(|&i| graph.names[i].as_str()).collect();
            Problem::error(
                codes::COMPUTED_CYCLE,
                format!(
                    "computed values depend on each other in a loop: {}",
                    path.join(" -> ")
                ),
            )
            .with_help("Change one of these values so it doesn't read the next one.")
        })?;
        Ok(order
            .into_iter()
            .filter_map(|i| known.get(graph.names[i].as_str()).copied())
            .collect())
    }

    /// `base` with every computed value set, in order, and the permalink as
    /// the `page.outputPath` entry resolved it. Reads that nothing defines
    /// are added to `undefined`, like any other render.
    ///
    /// With function entries, the page's data is kept in the JavaScript
    /// runtime as 11ty keeps it: every computed key not set yet becomes
    /// `""` (a side effect of 11ty's proxy pass), each function is first
    /// run on proxy data to learn what it reads, which gives the order,
    /// then each runs on the page's data and its result is set there.
    pub fn apply(
        &self,
        langs: &Langs<'_>,
        shown: &Path,
        base: &IndexMap<String, Value>,
        undefined: &mut BTreeSet<String>,
        locator: &Locator<'_>,
        fallback: Option<&Data>,
    ) -> Result<Applied, Problem> {
        let mut data = super::plain::PageData::new(base.clone());
        let mut hiding = Hiding {
            under: fallback,
            keys: Vec::new(),
        };
        let nunjucks = self.engine.lang == Some(Lang::Nunjucks) && self.extension.is_none();
        let calls = if self.has_functions() {
            Some(super::js_calls().ok_or_else(|| {
                Problem::error(
                    codes::JS_DATA_FUNCTION,
                    "this page's computed data has functions, and JavaScript data isn't running",
                )
                .with_path(shown)
            })?)
        } else {
            None
        };
        let mut page = calls.as_deref().map(|calls| NodePage {
            calls,
            base,
            locator,
            keys: self.leaves.iter().map(|l| l.path.join(".")).collect(),
            shown,
            open: None,
            set: Vec::new(),
        });
        // The functions Brrrty works out by itself, by entry.
        let mut plain: Vec<Option<Arc<super::plain::Body>>> = vec![None; self.leaves.len()];
        let deferred;
        let order = match page.as_mut() {
            None => {
                let order = self.order.clone().unwrap_or_default();
                let reads: Vec<Vec<String>> = self.reads.iter().flatten().cloned().collect();
                let (now, later) = self.split_deferred(order, &reads, shown)?;
                deferred = later;
                now
            }
            Some(page) => {
                for leaf in &self.leaves {
                    if lodash_get(&data, &leaf.path).is_none() {
                        let empty = Gave::made(Value::String("".into()));
                        self.set(&mut data, &mut hiding, &leaf.path, empty, shown)?;
                    }
                }
                // What each entry reads. For the functions Brrrty can't follow, the page's data
                // and what each reads of it come in one round trip.
                let mut reads: Vec<Vec<String>> = Vec::with_capacity(self.leaves.len());
                let mut asked: Vec<(usize, brrrty_js::FnHandle)> = Vec::new();
                for (i, (leaf, read)) in self.leaves.iter().zip(&self.reads).enumerate() {
                    let mut found = read.clone().unwrap_or_default();
                    if let (None, Value::Function(f)) = (read, &leaf.value) {
                        // The items of a collection a page paginates are more than plain data.
                        let body = page
                            .calls
                            .plain_body(*f)
                            .filter(|_| locator.collections.is_none());
                        let ran = body
                            .as_ref()
                            .and_then(|b| b.run(&data, locator.traps, Some(&mut found)));
                        if ran.is_some() {
                            plain[i] = body;
                        } else {
                            asked.push((i, *f));
                        }
                    }
                    reads.push(found);
                }
                if !asked.is_empty() {
                    let functions: Vec<_> = asked.iter().map(|(_, f)| *f).collect();
                    let traps = page.traps(&hiding);
                    let (p, found) = page.calls.page_with_vars(
                        &Value::Object(Arc::new(base.clone())),
                        &traps,
                        &page.keys,
                        &functions,
                        shown,
                    )?;
                    page.open = Some(p);
                    for ((i, _), found) in asked.into_iter().zip(found) {
                        reads[i] = found;
                    }
                }
                let order = self.order_by(&reads).map_err(|e| e.with_path(shown))?;
                let (now, later) = self.split_deferred(order, &reads, shown)?;
                deferred = later;
                // Handing Node the collections is not free: only for a function that reads them now.
                let reads_now = |i: &usize| reads[*i].iter().any(|r| r == "collections");
                if locator.collections.is_some() && now.iter().any(reads_now) {
                    let data = scope_with(base, locator.collections);
                    let traps = page.traps(&hiding);
                    let (p, _) =
                        page.calls
                            .page_with_vars(&data, &traps, &page.keys, &[], shown)?;
                    page.open = Some(p);
                }
                now
            }
        };
        let mut permalink = None;
        let mut front = Vec::new();
        // The keys written into outside a list, whose value the front matter doesn't have.
        let mut unlisted = BTreeSet::new();
        let mut at = 0;
        while at < order.len() {
            let step = &self.leaves[order[at]];
            let key = step.path.join(".");
            if step.page.is_none()
                && matches!(step.value, Value::Function(_))
                && let Some(p) = page.as_mut()
            {
                // This function and the ones right after it, in one round trip: each runs on the
                // page's data in the runtime, and its result is set there for the next. What
                // Brrrty works out by itself is set between them, so that no other page's
                // functions run there in the meantime. Where no function before it goes to
                // Node, it needs no trip.
                let mut run: Vec<(usize, String, brrrty_js::FnHandle, Option<Value>)> = Vec::new();
                while let Some(&i) = order.get(at) {
                    let next = &self.leaves[i];
                    let (Value::Function(f), None) = (&next.value, next.page) else {
                        break;
                    };
                    let key = next.path.join(".");
                    let value = plain[i]
                        .as_ref()
                        .and_then(|b| b.run(&data, locator.traps, None))
                        .filter(super::plain::crosses);
                    match &value {
                        Some(value) => {
                            let gave = Gave::made(value.clone());
                            self.set(&mut data, &mut hiding, &next.path, gave, shown)?;
                        }
                        None => {
                            data.wait_for(&next.path);
                            // It may write into these: only Node has what is in them then.
                            for key in brrrty_js::traps::own_keys() {
                                data.wait_for(std::slice::from_ref(&key));
                            }
                        }
                    }
                    at += 1;
                    match value {
                        Some(value) if run.is_empty() => p.set(&key, &value),
                        value => run.push((i, key, *f, value)),
                    }
                }
                if run.is_empty() {
                    continue;
                }
                let steps: Vec<PageStep<'_>> = run
                    .iter()
                    .map(|(_, key, f, value)| match value {
                        Some(value) => PageStep::Set(key, value),
                        None => PageStep::Call(*f, Some(key)),
                    })
                    .collect();
                let values =
                    p.opened(&hiding)?
                        .run_steps(&steps)
                        .map_err(|(which, e)| match which {
                            Some(n) => Problem {
                                message: format!("{} (computing `{}`)", e.message, run[n].1),
                                ..e
                            },
                            None => e,
                        })?;
                for (n, ((i, _, _, known), mut gave)) in run.iter().zip(values).enumerate() {
                    if known.is_none() {
                        for write in take_own_writes(&mut gave.value) {
                            let key = std::slice::from_ref(&write.key);
                            let made = Gave::made(write.value.clone());
                            self.set(&mut data, &mut hiding, key, made, shown)?;
                            if !write.listed {
                                unlisted.insert(write.key);
                            } else if unlisted.contains(&write.key) {
                                return Err(both_writes(&run[n].1, &write.key).with_path(shown));
                            } else {
                                front.push((write.key, write.value));
                            }
                        }
                        let path = &self.leaves[*i].path;
                        self.set(&mut data, &mut hiding, path, gave, shown)?;
                    }
                }
                continue;
            }
            at += 1;
            let value = if let Some(entry) = step.page {
                // 11ty writes the file `page.outputPath` names, so that
                // run decides where the page goes.
                // A permalink that is a function runs in Node, on the page's data there.
                let own = |v: Option<&Value>| matches!(v, Some(Value::Function(_)));
                let in_node = locator.hook.is_some()
                    || own(data.get("permalink"))
                    || matches!(data.get("eleventyComputed"), Some(Value::Object(c)) if own(c.get("permalink")))
                        && matches!(
                            data.get("permalink"),
                            None | Some(Value::Null | Value::Undefined)
                        );
                // The permalink is placed by reading `data.permalink`, which still works.
                let seen = match locator.data_engine.lang {
                    Some(Lang::Nunjucks) => {
                        let mut seen = without_hidden(&data, &hiding.keys);
                        if let Some(v) = data.get("permalink")
                            && !seen.contains_key("permalink")
                        {
                            seen.to_mut().insert("permalink".into(), v.clone());
                        }
                        seen
                    }
                    _ => Cow::Borrowed(&*data),
                };
                let found = locator.locate_placed(
                    &seen,
                    undefined,
                    match page.as_mut() {
                        Some(p) if in_node => Some(p.opened(&hiding)?),
                        Some(p) => p.open.as_mut(),
                        None => None,
                    },
                    self.permalink_computed_by_code
                        .then(|| base.get("permalink")),
                )?;
                match entry {
                    PageEntry::Url => found.url,
                    PageEntry::OutputPath => {
                        permalink = Some(found.permalink);
                        found.output_path
                    }
                }
            } else {
                // An array an earlier page of the pagination rendered is rendered again.
                let shared = matches!(step.value, Value::Array(_)) && self.arrays_in_place;
                let input = shared
                    .then(|| lodash_get(&data, &own_path(&step.path)))
                    .flatten();
                self.render(
                    input.as_ref().unwrap_or(&step.value),
                    &key,
                    langs,
                    shown,
                    &without_hidden(&data, if nunjucks { &hiding.keys } else { &[] }),
                    locator.collections,
                    undefined,
                    locator.traps,
                )?
            };
            if self.arrays_in_place
                && matches!(step.value, Value::Array(_))
                && matches!(data.get("eleventyComputed"), Some(Value::Object(_)))
            {
                // 11ty renders an array in place, so the data's own
                // `eleventyComputed` shows the rendered strings (probed).
                let _ = data.set(&own_path(&step.path), value.clone());
                if let Some(p) = page.as_mut() {
                    p.set(&format!("eleventyComputed.{key}"), &value);
                }
            }
            let gave = Gave::made(value.clone());
            self.set(&mut data, &mut hiding, &step.path, gave, shown)?;
            if let Some(p) = page.as_mut() {
                p.set(&key, &value);
            }
        }
        if let Some(p) = page.and_then(|p| p.open) {
            p.finish()?;
        }
        let mut data = data.into_data();
        // The data is a JavaScript object: index-like keys come first. The
        // base is in that order already, so only the objects a computed
        // value was set in can be out of it; the rest stay shared.
        for step in &self.leaves {
            reorder_along(&mut data, &step.path);
            if self.arrays_in_place
                && matches!(step.value, Value::Array(_))
                && let Some(Value::Object(own)) = data.get_mut("eleventyComputed")
            {
                reorder_along(Arc::make_mut(own), &step.path);
            }
        }
        let permalink = permalink.ok_or_else(|| {
            Problem::error(
                codes::COMPUTED_UNSUPPORTED,
                "this page's computed data never placed the page",
            )
            .with_path(shown)
        })?;
        Ok(Applied {
            data,
            permalink,
            front,
            deferred: deferred
                .into_iter()
                .map(|d| AfterCollections {
                    clashes: hiding.under(&d.path).is_some(),
                    empty: d.empty && !base.contains_key(d.root()),
                    ..d
                })
                .collect(),
            hidden: hiding.keys,
        })
    }

    /// `lodash.set` of a computed result, noting whether that hides the key, or the problem when
    /// Brrrty can't.
    fn set(
        &self,
        data: &mut super::plain::PageData,
        hiding: &mut Hiding<'_>,
        path: &[String],
        gave: Gave,
        shown: &Path,
    ) -> Result<(), Problem> {
        shapes_the_page(path, &gave.value).map_err(|p| p.with_path(shown))?;
        if hides(hiding.under(path), &gave) {
            hiding.keys.push(path.join("."));
        }
        data.set(path, gave.value).map_err(|why| {
            unsupported(
                format!("computed key `{}` can't be set: {why}", path.join(".")),
                format!(
                    "Compute the whole `{}` value instead, or set it in front matter.",
                    path[0]
                ),
            )
            .with_path(shown)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        value: &Value,
        key: &str,
        langs: &Langs<'_>,
        shown: &Path,
        data: &IndexMap<String, Value>,
        so_far: Option<&Value>,
        undefined: &mut BTreeSet<String>,
        traps: &[(String, String)],
    ) -> Result<Value, Problem> {
        match value {
            Value::String(s) if self.extension.is_some() => {
                let (ext, file) = self.extension.as_ref().expect("checked");
                let calls = super::js_calls().ok_or_else(|| {
                    Problem::error(
                        codes::JS_DATA_FUNCTION,
                        "this page's computed values are rendered by its extension's `compile`, and JavaScript data isn't running",
                    )
                    .with_path(shown)
                })?;
                let scope = Value::Object(Arc::new(data.clone()));
                calls.render_string(ext, file, s, &scope, traps, shown)
            }
            Value::String(s) => {
                // 11ty skips the engine when there is nothing to compile.
                let name = format!("eleventyComputed.{key}");
                let compiles = self.engine.compiles(s, true).map_err(|p| {
                    Problem {
                        message: format!("{} (`{name}`)", p.message),
                        ..p
                    }
                    .with_path(shown)
                })?;
                let Some(lang) = self.engine.lang.filter(|_| compiles) else {
                    return Ok(value.clone());
                };
                let fail = |e: TplError| {
                    let mut p = langs.problem(&e, shown.to_path_buf(), 0, None);
                    p.line = None;
                    p.column = None;
                    p.message = format!("{} in `{name}`", p.message);
                    p
                };
                let scope = scope_with(data, so_far);
                let out = langs
                    .render_string(
                        lang,
                        PageText {
                            name: &name,
                            page: shown,
                            source: s,
                        },
                        &scope,
                        traps,
                        undefined,
                    )
                    .map_err(fail)?;
                Ok(Value::String(out.into()))
            }
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items.iter() {
                    out.push(self.render(item, key, langs, shown, data, so_far, undefined, traps)?);
                }
                Ok(Value::Array(Arc::new(out)))
            }
            Value::Object(o) => {
                let mut out = IndexMap::with_capacity(o.len());
                for (k, v) in Value::js_entries(o) {
                    out.insert(
                        k.clone(),
                        self.render(v, key, langs, shown, data, so_far, undefined, traps)?,
                    );
                }
                Ok(Value::Object(Arc::new(out)))
            }
            other => Ok(other.clone()),
        }
    }
}

/// `lodash.get(data, path)`, or `None` where it gives `undefined`: for computed data here, and for
/// comparing what a pagination's pages made of an array they share.
pub(crate) fn lodash_get(data: &Data, path: &[String]) -> Option<Value> {
    let (first, rest) = path.split_first()?;
    let mut v = data.get(first.as_str())?.clone();
    for k in rest {
        v = match &v {
            Value::Object(o) => o.get(k.as_str())?.clone(),
            Value::Array(a) => match k.as_str() {
                "length" => Value::Number(a.len() as f64),
                k => a.get(brrrty_js::array_index(k)? as usize)?.clone(),
            },
            Value::String(s) => match k.as_str() {
                "length" => Value::Number(s.encode_utf16().count() as f64),
                _ => return None,
            },
            _ => return None,
        };
    }
    (!matches!(v, Value::Undefined)).then_some(v)
}

#[derive(Debug, Clone)]
struct Leaf {
    path: Vec<String>,
    value: Value,
    page: Option<PageEntry>,
}

/// The entries under `object`, in JavaScript key order. An object with no
/// keys has no entries.
fn collect(object: &Data, path: &mut Vec<String>, out: &mut Vec<Leaf>) -> Result<(), Problem> {
    for (key, value) in Value::js_entries(object) {
        path.push(key.clone());
        if key.is_empty() || key.contains(['.', '[', ']']) {
            return Err(unsupported(
                format!(
                    "`eleventyComputed` key `{}` isn't supported yet",
                    path.join(".")
                ),
                "Rename the key so it isn't empty and has no `.`, `[` or `]`.".to_string(),
            ));
        }
        match value {
            Value::Object(o) => collect(o, path, out)?,
            other => out.push(Leaf {
                path: path.clone(),
                value: other.clone(),
                page: None,
            }),
        }
        path.pop();
    }
    Ok(())
}

/// `lodash.set` on plain data. A parent that is missing, null or a
/// primitive becomes a new object; an array or date parent, or an index-like
/// key under a new parent (lodash would make an array), is refused.
pub(crate) fn set_path(root: &mut Data, path: &[String], value: Value) -> Result<(), String> {
    let (first, rest) = path.split_first().expect("path has a key");
    let Some(next) = rest.first() else {
        root.insert(first.clone(), value);
        return Ok(());
    };
    match root.get_mut(first.as_str()) {
        Some(Value::Object(o)) => set_path(Arc::make_mut(o), rest, value),
        Some(Value::Array(_) | Value::Date(_)) => Err(format!(
            "`{first}` is a list or a date, not an object, so `{next}` can't be set on it"
        )),
        Some(Value::Function(_)) => Err(format!(
            "`{first}` is a function, so `{next}` can't be set on it"
        )),
        _ => {
            if brrrty_js::array_index(next).is_some() {
                return Err(format!(
                    "`{next}` under a new `{first}` would make a list, as JavaScript's lodash does"
                ));
            }
            let mut fresh = Data::new();
            set_path(&mut fresh, rest, value)?;
            root.insert(first.clone(), Value::Object(Arc::new(fresh)));
            Ok(())
        }
    }
}

/// Put `root` and each object on `path` below it in JavaScript key order.
fn reorder_along(root: &mut Data, path: &[String]) {
    if root.keys().any(|k| brrrty_js::array_index(k).is_some()) {
        *root = Value::js_entries(root)
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
    }
    if let Some((first, rest)) = path.split_first()
        && !rest.is_empty()
        && let Some(Value::Object(o)) = root.get_mut(first.as_str())
    {
        reorder_along(Arc::make_mut(o), rest);
    }
}

const MARK_OPEN: &str = "(((11ty(((";
const MARK_CLOSE: &str = ")))11ty)))";

/// The data 11ty runs a computed string on to find what it reads: nothing of the page's own
/// data, only a marker naming each entry, `page.url` and `page.outputPath` included
/// (`ComputedDataTemplateString.getProxyData`).
fn marker_data(leaves: &[Leaf], names: &[String]) -> Data {
    let mut marked = Data::new();
    for (leaf, name) in leaves.iter().zip(names) {
        let marker = Value::String(format!("{MARK_OPEN}{name}{MARK_CLOSE}").into());
        let _ = set_path(&mut marked, &leaf.path, marker);
    }
    marked
}

/// The entries a custom extension's `compile` of `s` reads: it runs on `marked` data, and the
/// markers in its output name them. A run that fails or gives no string finds none (11ty's
/// `findVarsUsed` swallows the error).
fn marker_reads(
    ext: &str,
    file: &Path,
    s: &str,
    marked: &Data,
    names: &[String],
    shown: &Path,
) -> Vec<String> {
    let Some(calls) = super::js_calls() else {
        return Vec::new();
    };
    let scope = Value::Object(Arc::new(marked.clone()));
    let Ok(Value::String(out)) = calls.render_string(ext, file, s, &scope, &[], shown) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut rest: &str = &out;
    while let Some(i) = rest.find(MARK_OPEN) {
        rest = &rest[i + MARK_OPEN.len()..];
        let Some(j) = rest.find(MARK_CLOSE) else {
            break;
        };
        let name = &rest[..j];
        if names.iter().any(|n| n == name) && !found.iter().any(|f| f == name) {
            found.push(name.to_string());
        }
        rest = &rest[j + MARK_CLOSE.len()..];
    }
    found
}

/// The names a computed value `s` (the entry `name`) reads, as 11ty's
/// `parseForSymbols` of the page's preprocessor engine finds them, `nunjucks`'s with its
/// shortcodes as tags.
fn symbols_of(
    engine: DataEngine,
    nunjucks: &brrrty_nunjucks::Engine,
    s: &str,
    name: &str,
) -> Result<Vec<String>, Problem> {
    match engine.symbols {
        Some(Lang::Liquid) => Ok(symbols(s)),
        Some(Lang::Nunjucks) => {
            let found = crate::contain::catch(|| nunjucks.symbols(s)).map_err(|why| {
                Problem::error(
                    codes::NUNJUCKS_RENDER,
                    format!("Brrrty's Nunjucks engine crashed reading `eleventyComputed.{name}`: {why}"),
                )
                .with_help("this is a bug in Brrrty's Nunjucks engine, not in your template. Please report the template at https://github.com/brrrty/brrrty/issues")
            })?;
            found.map_err(|e| {
                let mut p = nunjucks_problem(&e, std::path::PathBuf::new(), 0, None);
                p.path = None;
                p.line = None;
                p.column = None;
                p.message = format!("{} in `eleventyComputed.{name}`", p.message);
                // 11ty can't read the plugin's paired tag here either.
                if p.message.starts_with("unknown block tag: renderTemplate ") {
                    p = p.with_help("11ty stops the build here too. Use the `renderContent` filter, or `renderFile`, in a computed text");
                }
                p
            })
        }
        // WebC strings are not parsed for symbols here: `webc.*` names run JavaScript.
        Some(Lang::Webc) => Err(unsupported(
            format!("computed value `{name}` can't be ordered: its page's template language is WebC, whose computed values Brrrty doesn't follow yet"),
            "Move the computed values to a `.liquid` or `.njk` page, or into a data file.".to_string(),
        )),
        // Without a preprocessor, 11ty finds what a value reads by
        // rendering it; a value nothing renders reads nothing.
        None if engine.lang.is_none() => Ok(Vec::new()),
        None => Err(unsupported(
            format!("computed value `{name}` can't be ordered: its page's extension runs no template language, so 11ty orders computed values by running them, which Brrrty doesn't follow yet"),
            "Set `markdownTemplateEngine` or `htmlTemplateEngine` in brrrty.config.rhai, or move the computed values to a `.liquid` or `.njk` page.".to_string(),
        )),
    }
}

/// The text before the first `|` of each top-level `{{ }}` in `s`, the
/// symbols LiquidJS's `parseForSymbols` returns. A tag or output that never
/// closes ends the scan: rendering reports the syntax error.
fn symbols(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut p = 0;
    let mut raw = false;
    while p < b.len() {
        if raw {
            // Everything up to `{% endraw %}` is text.
            match find_endraw(s, p) {
                Some(end) => {
                    raw = false;
                    p = end;
                    continue;
                }
                None => break,
            }
        }
        if s[p..].starts_with("{%") {
            let Some(end) = s[p..].find("%}").map(|i| p + i + 2) else {
                break;
            };
            let name = s[p + 2..end - 2]
                .trim_start_matches('-')
                .trim_start()
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .next()
                .unwrap_or("");
            raw = name == "raw";
            p = end;
        } else if s[p..].starts_with("{{") {
            let Some(end) = output_end(s, p) else { break };
            let mut content = &s[p + 2..end - 2];
            content = content.strip_prefix('-').unwrap_or(content);
            content = content.strip_suffix('-').unwrap_or(content);
            let symbol = content.trim().split('|').next().unwrap_or("").trim();
            out.push(symbol.to_string());
            p = end;
        } else {
            p += s[p..].find(['{']).map_or(s.len() - p, |i| i.max(1));
        }
    }
    out
}

/// Where the `{{` at `start` ends, past its `}}`; quoted strings may hold a `}}`.
fn output_end(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut p = start;
    while p < b.len() {
        if b[p] == b'"' || b[p] == b'\'' {
            let quote = b[p];
            p += 1;
            while p < b.len() && b[p] != quote {
                p += 1;
            }
            if p >= b.len() {
                return None;
            }
            p += 1;
            continue;
        }
        p += 1;
        if p >= 2 && &b[p - 2..p] == b"}}" {
            return Some(p);
        }
    }
    None
}

fn find_endraw(s: &str, from: usize) -> Option<usize> {
    let mut p = from;
    while let Some(i) = s[p..].find("{%") {
        let open = p + i;
        let close = s[open..].find("%}")? + open + 2;
        let inner = s[open + 2..close - 2].trim_matches('-').trim();
        if inner == "endraw" {
            return Some(close);
        }
        p = open + 2;
    }
    None
}

/// The dependency graph of `dependency-graph` 1.0.0: nodes in insertion
/// order, edges in insertion order.
#[derive(Default)]
struct Graph {
    names: Vec<String>,
    index: HashMap<String, usize>,
    out: Vec<Vec<usize>>,
    inc: Vec<Vec<usize>>,
}

impl Graph {
    fn node(&mut self, name: &str) -> usize {
        if let Some(&i) = self.index.get(name) {
            return i;
        }
        let i = self.names.len();
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), i);
        self.out.push(Vec::new());
        self.inc.push(Vec::new());
        i
    }

    fn depend(&mut self, from: usize, to: usize) {
        if !self.out[from].contains(&to) {
            self.out[from].push(to);
        }
        if !self.inc[to].contains(&from) {
            self.inc[to].push(from);
        }
    }

    /// `overallOrder()`: a cycle check from every node, then a depth-first
    /// walk from the nodes nothing depends on, dependencies first. A cycle
    /// comes back as the path 11ty names.
    fn order(&self) -> Result<Vec<usize>, Vec<usize>> {
        let n = self.names.len();
        let mut seen = vec![false; n];
        for start in 0..n {
            self.dfs(start, &mut seen, None)?;
        }
        let mut seen = vec![false; n];
        let mut result = Vec::with_capacity(n);
        for start in (0..n).filter(|&i| self.inc[i].is_empty()) {
            self.dfs(start, &mut seen, Some(&mut result))?;
        }
        Ok(result)
    }

    fn dfs(
        &self,
        start: usize,
        visited: &mut [bool],
        mut result: Option<&mut Vec<usize>>,
    ) -> Result<(), Vec<usize>> {
        if visited[start] {
            return Ok(());
        }
        let mut in_path = vec![false; self.names.len()];
        let mut path = Vec::new();
        // (node, edges pushed)
        let mut todo = vec![(start, false)];
        while let Some(&(node, processed)) = todo.last() {
            if !processed {
                if visited[node] {
                    todo.pop();
                    continue;
                }
                if in_path[node] {
                    path.push(node);
                    return Err(path);
                }
                in_path[node] = true;
                path.push(node);
                let top = todo.len() - 1;
                for &e in self.out[node].iter().rev() {
                    todo.push((e, false));
                }
                todo[top].1 = true;
            } else {
                todo.pop();
                path.pop();
                in_path[node] = false;
                visited[node] = true;
                if let Some(r) = result.as_deref_mut() {
                    r.push(node);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syms(s: &str) -> Vec<String> {
        symbols(s)
    }

    /// Probed with 11ty: only top-level outputs count, up to the first `|`.
    #[test]
    fn symbols_are_the_first_part_of_each_output() {
        assert_eq!(syms("[{{ c }}]"), ["c"]);
        assert_eq!(syms("{{ d | upcase }}"), ["d"]);
        assert_eq!(syms("{{-e-}}"), ["e"]);
        assert_eq!(syms("{{  c  }}{{ m.t }}"), ["c", "m.t"]);
        assert_eq!(syms("{{\n    d }}"), ["d"]);
        assert_eq!(syms("{{ 'a' | append: h }}"), ["'a'"]);
        assert_eq!(syms("{{ arr[0] }}"), ["arr[0]"]);
        assert_eq!(syms("{% if f %}{{ f | append: '' }}{% endif %}"), ["f"]);
        assert_eq!(syms("{% assign q = g %}"), Vec::<String>::new());
        assert_eq!(syms("{% raw %}{{ c }}{% endraw %}{{ x }}"), ["x"]);
        assert_eq!(syms("{{ '}}' }}"), ["'}}'"]);
        assert_eq!(syms("{{ unclosed"), Vec::<String>::new());
        assert_eq!(syms("plain { text"), Vec::<String>::new());
    }

    #[test]
    fn graph_orders_dependencies_first_and_names_the_cycle() {
        let mut g = Graph::default();
        let a = g.node("a");
        let b = g.node("b");
        let c = g.node("c");
        g.depend(a, c);
        // a needs c: c, then a, then the independent b.
        assert_eq!(g.order(), Ok(vec![c, a, b]));
        g.depend(c, a);
        assert!(g.order().is_err());
        let mut g = Graph::default();
        let a = g.node("a");
        let b = g.node("b");
        let c = g.node("c");
        g.depend(a, b);
        g.depend(b, c);
        g.depend(c, a);
        assert_eq!(g.order(), Err(vec![a, b, c, a]));
    }

    #[test]
    fn set_path_follows_lodash() {
        let mut d = Data::new();
        d.insert("s".into(), Value::String("str".into()));
        let path = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        set_path(&mut d, &path(&["s", "k"]), Value::Number(1.0)).unwrap();
        assert!(matches!(d.get("s"), Some(Value::Object(_))));
        assert!(set_path(&mut d, &path(&["fresh", "0"]), Value::Null).is_err());
        d.insert("arr".into(), Value::Array(Arc::new(vec![])));
        assert!(set_path(&mut d, &path(&["arr", "k"]), Value::Null).is_err());
        set_path(&mut d, &path(&["new", "a", "b"]), Value::Null).unwrap();
        assert!(matches!(d.get("new"), Some(Value::Object(_))));
    }
}
