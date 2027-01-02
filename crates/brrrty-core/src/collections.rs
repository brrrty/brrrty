//! Collections: `collections.all` and one collection per tag, as 11ty 3.1.8
//! builds them (`TemplateMap`, `TemplateCollection`, `TemplateDepGraph`).
//!
//! 11ty visits the templates and the collections in the order its
//! dependency graph gives: a template that paginates `collections.x` comes
//! after every template that publishes to `x`. A collection is a snapshot
//! of the pages added so far, sorted by date, then input path. Both the
//! order and the snapshots show in the output (the keys of `collections`,
//! and what a paginated template sees), so this follows the graph.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use brrrty_js::Value;
use brrrty_js::functions::Inside;
use indexmap::IndexMap;
use rayon::prelude::*;

use crate::data::clean_tags;
use crate::frontmatter::Data;
use crate::item_links::{Carver, OldItem, Remade, holds_none};
use crate::load_orders::{self, SetOf};
use crate::options::{
    CollectionError, CollectionFailure, CollectionInput, CollectionPage, ConfigCollection,
    ListInOrders, LostOrder, UndatedPage,
};
use crate::problem::{Problem, codes};

const PREFIX: &str = "__collection:";
const STAGES: [&str; 4] = ["[basic]", "[userconfig]", "[keys]", "all"];

/// `eleventyExcludeFromCollections`.
#[derive(Debug, Clone, PartialEq)]
enum Exclude {
    /// `true`: the page is in no collection, not even `all`.
    All,
    /// A list, or a string split at commas: the page is left out of those tag
    /// collections (`all` still has it).
    Tags(Vec<String>),
}

/// What decides which collections a template publishes to, read from its
/// data before it is paginated.
#[derive(Debug, Clone)]
pub(crate) struct Membership {
    pub tags: Vec<String>,
    exclude: Option<Exclude>,
    /// The collection `pagination.data` reads, if it reads one.
    pub pagination: Option<String>,
    /// `pagination.data` is `collections` or `collections.all`, written just so
    /// (`isPaginationOverAllCollections`; `collections['all']` isn't).
    pub over_all: bool,
    /// `eleventyImport.collections`: more collections the template uses,
    /// as 11ty's graph names them, with whether the entry was a string
    /// (only a string can be `all` or a stage name to 11ty).
    pub imports: Vec<(String, bool)>,
    /// An `eleventyImport.collections` entry Brrrty can't name the way
    /// 11ty does (a date, which JavaScript prints in the local time zone).
    pub unknown_import: bool,
    /// `pagination.addAllPagesToCollections` is truthy.
    pub add_all: bool,
}

/// `tags` as 11ty's `getCleanedTagsImmutable` gives them: a string splits
/// at commas, a list stays, repeats go, entries become strings.
pub(crate) fn tags_of(data: &Data) -> Vec<String> {
    let mut only = Data::new();
    if let Some(t) = data.get("tags") {
        only.insert("tags".to_string(), t.clone());
    }
    if clean_tags(&mut only).is_err() {
        return Vec::new();
    }
    match only.get("tags") {
        Some(Value::Array(a)) => a.iter().map(|v| v.to_js_string()).collect(),
        _ => Vec::new(),
    }
}

/// How the site's 11ty reads `eleventyExcludeFromCollections`. It answers two
/// questions, from two sets of data that differ when a template is paginated
/// (computed data reaches its pages, not the template):
/// [`template`](Self::template), whether a template's pages are added to the
/// collections, and [`item_tags`](Self::item_tags), which tags a page that was
/// added is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExcludeRule {
    /// Before 3.0: any truthy value in the template's data keeps its pages out
    /// of every collection. An added page's own value is never read
    /// (`getFilteredByTag` looks at `tags` only).
    Truthy,
    /// `getNormalizedExcludedCollections`, for templates and pages alike:
    /// `true` for every collection, a list or a string for the tags it names.
    Listed,
}

impl ExcludeRule {
    pub fn of(version: &brrrty_js::EleventyVersion) -> ExcludeRule {
        if version.major() < 3 {
            ExcludeRule::Truthy
        } else {
            ExcludeRule::Listed
        }
    }

    /// What the template's `data` keeps its pages out of.
    fn template(self, data: &Data) -> Option<Exclude> {
        match self {
            ExcludeRule::Truthy => data
                .get("eleventyExcludeFromCollections")
                .is_some_and(Value::js_truthy)
                .then_some(Exclude::All),
            ExcludeRule::Listed => listed(data),
        }
    }

    /// Whether the template's `data` keeps its pages out of every collection.
    pub fn leaves_out(self, data: &Data) -> bool {
        self.template(data) == Some(Exclude::All)
    }

    /// The tags an added page with `data` is listed under.
    fn item_tags(self, data: &Data) -> Vec<String> {
        let tags = tags_of(data);
        match self {
            ExcludeRule::Truthy => tags,
            // `getIncludedTagNames`.
            ExcludeRule::Listed => without(tags, listed(data).as_ref()),
        }
    }
}

/// How 3.0 and later read the key (`getNormalizedExcludedCollections`).
fn listed(data: &Data) -> Option<Exclude> {
    match data.get("eleventyExcludeFromCollections") {
        Some(Value::Bool(true)) => Some(Exclude::All),
        Some(Value::Array(list)) => Some(Exclude::Tags(
            list.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.to_string()),
                    _ => None,
                })
                .collect(),
        )),
        Some(Value::String(s)) => Some(Exclude::Tags(s.split(',').map(str::to_string).collect())),
        _ => None,
    }
}

/// `tags` without the ones `exclude` names.
fn without(tags: Vec<String>, exclude: Option<&Exclude>) -> Vec<String> {
    match exclude {
        Some(Exclude::All) => Vec::new(),
        Some(Exclude::Tags(out)) => tags.into_iter().filter(|t| !out.contains(t)).collect(),
        None => tags,
    }
}

impl Membership {
    pub fn of(data: &Data, rule: ExcludeRule) -> Membership {
        let pagination = match data.get("pagination") {
            Some(Value::Object(p)) => Some(p),
            _ => None,
        };
        let source = pagination.and_then(|p| match p.get("data") {
            Some(Value::String(s)) => Some(&**s),
            _ => None,
        });
        let consumes = source.and_then(tag_target).filter(|t| !t.is_empty());
        // `TemplateMap.#addEntryToGlobalDependencyGraph`: only an array
        // counts, and `addNewNodeRelationships` drops falsy entries.
        let mut imports = Vec::new();
        let mut unknown_import = false;
        if let Some(Value::Object(import)) = data.get("eleventyImport")
            && let Some(Value::Array(list)) = import.get("collections")
        {
            for v in list.iter().filter(|v| v.js_truthy()) {
                match v {
                    Value::Date(_) => unknown_import = true,
                    Value::String(s) => imports.push((s.to_string(), true)),
                    v => imports.push((v.to_js_string(), false)),
                }
            }
        }
        Membership {
            tags: tags_of(data),
            exclude: rule.template(data),
            pagination: consumes,
            over_all: matches!(source, Some("collections" | "collections.all")),
            imports,
            unknown_import,
            add_all: pagination
                .and_then(|p| p.get("addAllPagesToCollections"))
                .is_some_and(Value::js_truthy),
        }
    }

    /// The template's pages are kept out of every collection.
    pub fn left_out(&self) -> bool {
        self.exclude == Some(Exclude::All)
    }

    /// The tag collections the template publishes to: `getIncludedTagNames`.
    pub fn publishes_tags(&self) -> Vec<String> {
        without(self.tags.clone(), self.exclude.as_ref())
    }

    /// `TemplateData.getIncludedCollectionNames`, without empty names: none
    /// for a template that is in no collection.
    pub fn publishes(&self) -> Vec<String> {
        let mut names = vec!["all".to_string()];
        names.extend(self.tags.iter().filter(|t| !t.is_empty()).cloned());
        without(names, self.exclude.as_ref())
    }
}

/// `TemplateMap.getTagTarget`: the collection a `pagination.data` reads.
fn tag_target(s: &str) -> Option<String> {
    if s == "collections" {
        return Some("[keys]".to_string());
    }
    if let Some(rest) = s.strip_prefix("collections.") {
        return Some(rest.to_string());
    }
    for quote in ["collections['", "collections[\""] {
        if s.starts_with(quote) {
            // `str.slice(13, -2)`, in UTF-16 units.
            let units: Vec<u16> = s.encode_utf16().collect();
            let end = units.len().saturating_sub(2);
            let start = quote.len().min(end);
            return Some(String::from_utf16_lossy(&units[start..end]));
        }
    }
    None
}

/// The graph 11ty orders templates and collections with (`TemplateDepGraph`
/// over `dependency-graph` with `circular: true`).
struct Graph {
    names: Vec<String>,
    index: HashMap<String, usize>,
    out: Vec<Vec<usize>>,
    incoming: Vec<usize>,
    /// The config's collections (`addCollection`), in the order 11ty lists
    /// them (`Object.keys`: integer-like names first).
    config: Vec<String>,
}

impl Graph {
    fn bare() -> Graph {
        Graph {
            names: Vec::new(),
            index: HashMap::new(),
            out: Vec::new(),
            incoming: Vec::new(),
            config: Vec::new(),
        }
    }

    fn new(config: &[String]) -> Graph {
        let mut g = Graph {
            names: Vec::new(),
            index: HashMap::new(),
            out: Vec::new(),
            incoming: Vec::new(),
            // 11ty's `addConfigCollectionName` skips `all`: it is the
            // built-in stage, even when the config replaces its value.
            config: js_key_order(config)
                .into_iter()
                .filter(|c| c != "all")
                .collect(),
        };
        // all uses [keys] uses [userconfig] uses [basic]
        let mut previous: Option<String> = None;
        for stage in STAGES.iter().rev() {
            let key = format!("{PREFIX}{stage}");
            if let Some(p) = &previous {
                g.uses(p, &key);
            }
            previous = Some(key);
        }
        g
    }

    fn node(&mut self, name: &str) -> usize {
        if let Some(i) = self.index.get(name) {
            return *i;
        }
        let i = self.names.len();
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), i);
        self.out.push(Vec::new());
        self.incoming.push(0);
        i
    }

    fn uses(&mut self, from: &str, to: &str) {
        let a = self.node(from);
        let b = self.node(to);
        if !self.out[a].contains(&b) {
            self.out[a].push(b);
            self.incoming[b] += 1;
        }
    }

    fn is_config(&self, name: &str) -> bool {
        self.config.iter().any(|c| c == name)
    }

    /// `cleanupCollectionNames`: the names once each, and `[userconfig]`
    /// when one is a config collection. A list that already has
    /// `[userconfig]` is kept as it is. Only a string is a config name
    /// (11ty looks names up in a `Set`).
    fn cleanup(&self, names: Vec<(String, bool)>) -> Vec<(String, bool)> {
        let userconfig = ("[userconfig]".to_string(), true);
        if names.contains(&userconfig) {
            return names;
        }
        let mut seen = HashSet::new();
        let mut out: Vec<(String, bool)> = names
            .into_iter()
            .filter(|n| seen.insert(n.clone()))
            .collect();
        if out.iter().any(|(n, s)| *s && self.is_config(n)) {
            out.push(userconfig);
        }
        out
    }

    /// `addTemplate`. `consumes` is the pagination target, then each
    /// `eleventyImport.collections` entry; a non-string entry never equals
    /// `all` or a stage name (11ty compares with `===`).
    fn template(&mut self, file: &str, m: &Membership) {
        let basic = format!("{PREFIX}[basic]");
        let consumes: Vec<(String, bool)> = m
            .pagination
            .iter()
            .map(|t| (t.clone(), true))
            .chain(m.imports.iter().cloned())
            .collect();
        if consumes.is_empty() {
            self.uses(&basic, file);
        }
        let consumes = self.cleanup(consumes);
        let named = |name: &str| consumes.iter().any(|(c, s)| *s && c == name);
        let consumes_all = named("all");
        // A template that consumes `[userconfig]` publishes its tags in the
        // `[keys]` stage.
        let stage = if named("[userconfig]") {
            format!("{PREFIX}[keys]")
        } else {
            basic.clone()
        };
        let publishes = m.publishes().into_iter().map(|p| (p, true)).collect();
        let mut publishes: Vec<String> = self
            .cleanup(publishes)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        if consumes_all {
            publishes.retain(|p| p != "all");
        }
        for tag in &publishes {
            let bracketed = tag.starts_with('[') && tag.ends_with(']');
            // `addTag` leaves out the config's own collections.
            if !consumes_all && tag != "all" && !bracketed && !self.is_config(tag) {
                self.uses(&stage, &format!("{PREFIX}{tag}"));
            }
            self.uses(&format!("{PREFIX}{tag}"), file);
        }
        for (tag, string) in &consumes {
            self.uses(file, &format!("{PREFIX}{tag}"));
            let stage = STAGES.iter().position(|s| *string && s == tag);
            if let Some(i) = stage
                && i > 0
                && let Some(next) = STAGES.get(i + 1)
            {
                self.uses(&format!("{PREFIX}{next}"), file);
            }
        }
    }

    /// `overallOrder`, then 11ty's filter of the stage names. The config's
    /// collections are made dependencies of `[keys]` first, last of all
    /// its edges (`unfilteredOrder`).
    fn order(&mut self) -> Vec<String> {
        let keys = format!("{PREFIX}[keys]");
        for name in self.config.clone() {
            self.uses(&keys, &format!("{PREFIX}{name}"));
        }
        let result = self.overall();
        let keys = format!("{PREFIX}[keys]");
        let all = format!("{PREFIX}all");
        let mut filtered: Vec<String> = result
            .into_iter()
            .map(|i| self.names[i].clone())
            .filter(|e| *e == keys || (!e.starts_with(&format!("{PREFIX}[")) && !e.ends_with(']')))
            .collect();
        if filtered.last() != Some(&all) {
            filtered.push(all);
        }
        filtered
    }

    /// `overallOrder` of `dependency-graph`: a DFS from each node nothing
    /// depends on, in node order, then from any node left (a cycle).
    fn overall(&self) -> Vec<usize> {
        let mut result: Vec<usize> = Vec::new();
        let mut visited = vec![false; self.names.len()];
        let mut on_path = vec![false; self.names.len()];
        let roots = (0..self.names.len()).filter(|i| self.incoming[*i] == 0);
        for r in roots.collect::<Vec<_>>() {
            self.dfs(r, &mut visited, &mut on_path, &mut result);
        }
        for i in 0..self.names.len() {
            self.dfs(i, &mut visited, &mut on_path, &mut result);
        }
        result
    }

    /// The iterative DFS of `dependency-graph`: edges in order, a node
    /// already on the path is skipped, results in post-order.
    fn dfs(&self, start: usize, visited: &mut [bool], on_path: &mut [bool], out: &mut Vec<usize>) {
        if visited[start] {
            return;
        }
        // (node, next edge)
        let mut stack: Vec<(usize, usize)> = Vec::new();
        on_path[start] = true;
        stack.push((start, 0));
        while let Some(&(node, next)) = stack.last() {
            if let Some(&child) = self.out[node].get(next) {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                if visited[child] || on_path[child] {
                    continue;
                }
                on_path[child] = true;
                stack.push((child, 0));
            } else {
                stack.pop();
                on_path[node] = false;
                visited[node] = true;
                out.push(node);
            }
        }
    }
}

/// Which graphs give 11ty's template order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Graphs {
    /// 11ty 3.0.1-alpha.3 on.
    Current,
    /// [`classic_order`], as 2.x runs it: an excluded template is in no collection.
    Classic,
    /// [`classic_order`], as 3.0.0 runs it: a template without tags is in `all`, even an
    /// excluded one.
    ClassicUntaggedInAll,
}

impl Graphs {
    pub fn of(version: &brrrty_js::EleventyVersion) -> Graphs {
        if version.orders_untagged_templates_in_all() {
            Graphs::ClassicUntaggedInAll
        } else if version.orders_with_classic_graphs() {
            Graphs::Classic
        } else {
            Graphs::Current
        }
    }
}

/// The passes of 11ty 3.0.0 and before, in order: each is a graph of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// `getMappedDependencies`: the templates no other pass has.
    First,
    /// `getDelayedMappedDependencies`: those that paginate a config collection.
    OverConfig,
    /// `getPaginatedOverCollectionsMappedDependencies`: those that paginate `collections`.
    OverNames,
    /// `getPaginatedOverAllCollectionMappedDependencies`: those that paginate `collections.all`.
    OverAll,
}

impl Pass {
    const ALL: [Pass; 4] = [
        Pass::First,
        Pass::OverConfig,
        Pass::OverNames,
        Pass::OverAll,
    ];

    fn of(m: &Membership, is_config: impl Fn(&str) -> bool) -> Pass {
        match m.pagination.as_deref() {
            Some("[keys]") if m.over_all => Pass::OverNames,
            Some(_) if m.over_all => Pass::OverAll,
            Some(t) if is_config(t) => Pass::OverConfig,
            _ => Pass::First,
        }
    }
}

/// The order of 11ty 3.0.0 and before (`TemplateMap.getFullTemplateMapOrder`):
/// four plain graphs one after the other (see [`Pass`]), where a tag lists the
/// templates in it, and every template is in `all`. Since `all` is a root that
/// lists every template in turn, the templates come in their own order, not tag
/// by tag as in 11ty 3.1; one that isn't in `all` comes after it. `entries` are
/// gone through once for each graph.
fn classic_order<'a>(
    entries: impl IntoIterator<Item = &'a Entry> + Clone,
    config: &[String],
    untagged_in_all: bool,
) -> Vec<String> {
    let config: Vec<String> = js_key_order(config);
    let is_config = |name: &str| config.iter().any(|c| c == name);
    let tag = |name: &str| format!("{PREFIX}{name}");
    let mut out: Vec<String> = Vec::new();
    for pass in Pass::ALL {
        let late = matches!(pass, Pass::OverNames | Pass::OverAll);
        let mut members = entries
            .clone()
            .into_iter()
            .map(|e| (e, &e.membership))
            .filter(|(_, m)| Pass::of(m, is_config) == pass)
            .peekable();
        // The late graphs get `all` with their first template.
        if late && members.peek().is_none() {
            continue;
        }
        let mut g = Graph::bare();
        g.node(&tag("all"));
        if pass == Pass::OverConfig {
            for name in &config {
                g.node(&tag(name));
            }
        }
        for (e, m) in members {
            g.node(&e.input_path);
            // The late graphs don't say what their templates paginate.
            if !late && let Some(t) = &m.pagination {
                g.uses(&e.input_path, &tag(t));
            }
            let mut names = if untagged_in_all && m.tags.is_empty() {
                vec!["all".to_string()]
            } else {
                m.publishes()
            };
            if late {
                // Nor their tags.
                names.retain(|n| n == "all");
            }
            for name in names {
                g.uses(&tag(&name), &e.input_path);
            }
            for (name, _) in &m.imports {
                g.uses(&e.input_path, &tag(name));
            }
        }
        out.extend(g.overall().into_iter().map(|i| g.names[i].clone()));
    }
    out
}

/// Names in the order JavaScript lists an object's keys: integer-like
/// keys first, in numeric order, then the rest as given.
fn js_key_order(names: &[String]) -> Vec<String> {
    let mut map = IndexMap::new();
    for n in names {
        map.insert(n.clone(), Value::Undefined);
    }
    Value::js_entries(&map)
        .into_iter()
        .map(|(k, _)| k.clone())
        .collect()
}

/// One page as a collection holds it.
#[derive(Clone)]
pub(crate) struct Page {
    /// The collection item: what a template reads.
    pub item: Value,
    /// The page's time, or `None` for an Invalid Date (`NaN`).
    date_ms: Option<i64>,
    input_path: String,
    /// The tag collections the page is in.
    tags: Vec<String>,
}

impl Page {
    /// The item for a page with `data` (which has its `page` filled in).
    /// `number` is the page's number when pagination made it; `front` is the
    /// page's own front matter, kept for the worker's `template.frontMatter`.
    pub fn new(
        data: &Data,
        number: Option<usize>,
        read_source: Option<&str>,
        front: &Arc<Data>,
        rule: ExcludeRule,
    ) -> Page {
        let page = match data.get("page") {
            Some(Value::Object(p)) => p.clone(),
            _ => Arc::new(IndexMap::new()),
        };
        let field = |k: &str| page.get(k).cloned().unwrap_or(Value::Undefined);
        let date = field("date");
        let date_ms = match &date {
            Value::Date(d) => d.time().map(|t| t.timestamp_millis()),
            _ => Some(0),
        };
        let input_path = match field("inputPath") {
            Value::String(s) => s.to_string(),
            _ => String::new(),
        };
        // The keys, in the order 11ty's `getTemplates` writes them. The
        // markers are what Brrrty doesn't build: the template object, the
        // rendered content, and `collections` inside the item's own data.
        let mut item = IndexMap::new();
        let mut item_data = data.clone();
        item_data.insert("collections".to_string(), Value::Undefined);
        item.insert("template".to_string(), Value::Undefined);
        // Before 11ty 3.0.0-alpha.5 neither `page` nor an item has it.
        if page.contains_key("rawInput") {
            item.insert("rawInput".to_string(), field("rawInput"));
        }
        match number {
            Some(n) => {
                item.insert("pageNumber".to_string(), Value::Number(n as f64));
                item.insert("groupNumber".to_string(), Value::Number(0.0));
                item.insert("data".to_string(), Value::Object(Arc::new(item_data)));
            }
            None => {
                item.insert("groupNumber".to_string(), Value::Number(0.0));
                item.insert("data".to_string(), Value::Object(Arc::new(item_data)));
                item.insert("page".to_string(), Value::Object(page.clone()));
            }
        }
        item.insert("inputPath".to_string(), field("inputPath"));
        item.insert("fileSlug".to_string(), field("fileSlug"));
        item.insert("filePathStem".to_string(), field("filePathStem"));
        if number.is_some() {
            item.insert("page".to_string(), Value::Object(page.clone()));
        }
        item.insert("date".to_string(), date);
        item.insert("outputPath".to_string(), field("outputPath"));
        item.insert("url".to_string(), field("url"));
        item.insert("templateContent".to_string(), Value::Undefined);
        item.insert("content".to_string(), Value::Undefined);
        if let Some(raw) = read_source {
            // Not a 11ty key: the worker reads it for `template.read()` and drops it.
            item.insert(
                brrrty_js::traps::UNPREPROCESSED.to_string(),
                Value::String(raw.into()),
            );
        }
        // Not a 11ty key: the worker's `template.frontMatter.data`, dropped from the item.
        item.insert(
            brrrty_js::traps::FRONT_MATTER.to_string(),
            Value::Object(front.clone()),
        );
        Page {
            item: Value::Object(Arc::new(item)),
            date_ms,
            input_path,
            tags: rule.item_tags(data),
        }
    }
}

/// `value` with every collection item in `swaps` (by [`brrrty_js::traps::object_id`])
/// replaced by its late version, wherever it is held: a collection, a
/// page's `pagination.items`, or data copied from them. The one place that
/// does it, so no holder keeps a first-pass item. `None` when nothing in
/// `value` changed. The `collections` key is left alone: it is rebuilt by
/// this same function, from the old collections.
pub(crate) fn swap_items(
    value: &Value,
    swaps: &HashMap<usize, Value>,
    seen: &mut SwapMemo,
) -> Option<Value> {
    seen.visits += 1;
    let (key, arc_keepalive) = match value {
        Value::Object(o) => (Arc::as_ptr(o) as usize, true),
        Value::Array(l) => (Arc::as_ptr(l) as usize, true),
        _ => (0, false),
    };
    if arc_keepalive && let Some(done) = seen.done.get(&key) {
        return done.1.clone();
    }
    let result = match value {
        _ if holds_none(value) => None,
        Value::Object(o) => {
            if let Some(new) = swaps.get(&brrrty_js::traps::object_id(o)) {
                Some(new.clone())
            } else {
                let mut out: Option<IndexMap<String, Value>> = None;
                for (k, v) in o.iter() {
                    if k == "collections" {
                        continue;
                    }
                    if let Some(new) = swap_items(v, swaps, seen) {
                        out.get_or_insert_with(|| o.as_ref().clone())
                            .insert(k.clone(), new);
                    }
                }
                out.map(|m| {
                    let new = Arc::new(m);
                    seen.unlisted.carry(o, &new);
                    Value::Object(new)
                })
            }
        }
        Value::Array(list) => {
            let mut out: Option<Vec<Value>> = None;
            for (i, v) in list.iter().enumerate() {
                if let Some(new) = swap_items(v, swaps, seen) {
                    out.get_or_insert_with(|| list.as_ref().clone())[i] = new;
                }
            }
            out.map(|l| Value::Array(Arc::new(l)))
        }
        Value::Refused(r) => r
            .replace_held(|v| swap_items(v, swaps, seen))
            .map(Value::Refused),
        _ => None,
    };
    if arc_keepalive {
        seen.done.insert(key, (value.clone(), result.clone()));
    }
    result
}

impl SwapMemo {
    /// For a new set of swaps. The objects made so far still can't be listed.
    pub fn forget(&mut self) {
        let unlisted = std::mem::take(&mut self.unlisted);
        *self = SwapMemo {
            unlisted,
            ..SwapMemo::default()
        };
    }
}

/// Objects registered as [`brrrty_js::traps::unordered`] (or `partial`) until dropped.
#[derive(Default)]
pub(crate) struct UnlistedObjects(Vec<Arc<IndexMap<String, Value>>>);

impl UnlistedObjects {
    pub fn add(&mut self, o: &Arc<IndexMap<String, Value>>, why: &str, partial: bool) {
        let id = brrrty_js::traps::object_id(o);
        if partial {
            brrrty_js::traps::partial(id, why);
        } else {
            brrrty_js::traps::unordered(id, why);
        }
        brrrty_js::traps::uncounted(id);
        self.0.push(o.clone());
    }

    /// `new`, made from `old`, can't be listed where `old` can't.
    pub fn carry(&mut self, old: &IndexMap<String, Value>, new: &Arc<IndexMap<String, Value>>) {
        if let Some(why) = brrrty_js::traps::unordered_reason(old) {
            let partial = brrrty_js::traps::partial_reason(old).is_some();
            self.add(new, &why, partial);
        }
    }
}

impl Drop for UnlistedObjects {
    fn drop(&mut self) {
        for o in &self.0 {
            brrrty_js::traps::ordered(brrrty_js::traps::object_id(o));
        }
    }
}

/// What one pass of [`swap_items`] has already done, by the address of each
/// object and array it met, so a subtree shared by many pages (global data)
/// is walked once. Each entry holds its input, so the address can't be
/// reused by another value while the memo lives.
#[derive(Default)]
pub(crate) struct SwapMemo {
    done: HashMap<usize, (Value, Option<Value>)>,
    /// The objects made anew here from ones that can't be listed.
    pub unlisted: UnlistedObjects,
    /// How many values it looked at.
    pub visits: usize,
}

/// The keys in JavaScript order, one level only: the values are shared, not
/// rebuilt (the items nest each other's data, so a deep copy explodes).
fn js_top(data: &IndexMap<String, Value>) -> IndexMap<String, Value> {
    Value::js_entries(data)
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// JavaScript's `<` on strings compares UTF-16 code units.
fn compare_js(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `Sortable.sortFunctionDateInputPath`.
fn by_date_input_path(a: &Page, b: &Page) -> Ordering {
    // `a.date - b.date` is `NaN` with an Invalid Date, which is falsy: the input paths decide.
    match (a.date_ms, b.date_ms) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => Ordering::Equal,
    }
    .then_with(|| compare_js(&a.input_path, &b.input_path))
}

/// `Sortable.sortFunctionDate`: `a.date - b.date`, which is `NaN` (not less) with an Invalid Date.
fn by_date_only(a: &Page, b: &Page) -> Ordering {
    match (a.date_ms, b.date_ms) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => Ordering::Equal,
    }
}

/// Sorts `order` (indexes into `added`) as V8's `Array.prototype.sort` does with `cmp`. Without an
/// Invalid Date the comparison is a consistent order and any stable sort gives V8's result; with one
/// it is not, and the result is whatever V8's TimSort makes of it.
fn js_sort(added: &[Page], order: &mut [usize], cmp: fn(&Page, &Page) -> Ordering) {
    if added.iter().any(|p| p.date_ms.is_none()) {
        let _ = brrrty_js::timsort::sort::<usize, std::convert::Infallible>(order, &mut |a, b| {
            Ok(cmp(&added[*a], &added[*b]))
        });
    } else {
        order.sort_by(|a, b| cmp(&added[*a], &added[*b]));
    }
}

/// A template, as the collections see it.
pub(crate) struct Entry {
    /// `./src/page.md`, as 11ty names it.
    pub input_path: String,
    pub membership: Membership,
    /// Left out of `collections.all` (see `Templ::all_excluded`).
    pub all_excluded: bool,
    /// The pages, or `None` when they come from [`Collections::build`]'s
    /// callback because the template paginates a collection.
    pub pages: Option<Vec<Page>>,
    /// Brrrty can't place the template's pages (it has no date Brrrty can
    /// sort by): every collection it publishes to is poisoned from where
    /// 11ty adds it.
    pub poison: bool,
}

/// See [`AddOrders::worst_for`].
type Worst = Option<(Visits, HashSet<usize>)>;

/// The orders 11ty may visit the templates in, when that follows how fast data files load.
pub(crate) struct AddOrders {
    site: load_orders::Site,
    /// The templates (without their pages), as [`build`] has them and as `site` does.
    entries: Vec<Entry>,
    config: Vec<String>,
    graphs: Graphs,
    /// Made when first asked for: most sites never do. The first is the one [`build`] goes by.
    found: OnceLock<Option<Found>>,
    /// [`AddOrders::worst_for`] each template it was asked for.
    worst: Mutex<HashMap<usize, Worst>>,
    /// The place of each template that waits for nothing, in each order those may be added in.
    placed: OnceLock<Option<Vec<Vec<usize>>>>,
}

struct Found {
    visits: Vec<Visits>,
    /// See [`load_orders::Orders::every`].
    every: bool,
}

/// What isn't known of the order 11ty adds the templates in, for [`build`].
#[derive(Clone, Copy)]
pub(crate) struct Unordered<'a> {
    /// Why, as the refusals word it.
    pub why: &'a str,
    pub orders: &'a Arc<AddOrders>,
    /// The order of the names in `collections` isn't known either.
    pub names: bool,
    /// Whether a collection is tried that 11ty may make before or after some of the paginators:
    /// not while pages render one at a time.
    pub tries_some: bool,
}

/// One order.
struct Visits {
    /// Each template's place before 11ty's graph.
    places: Vec<usize>,
    /// The templates.
    entries: Vec<usize>,
    /// Each template's place in `entries`.
    visited: Vec<Option<usize>>,
    /// The collections, each with how many templates come before it.
    collections: Vec<(String, usize)>,
}

impl AddOrders {
    pub fn new(
        site: load_orders::Site,
        entries: &[Entry],
        config: &[ConfigCollection],
        graphs: Graphs,
    ) -> AddOrders {
        let bare = |e: &Entry| Entry {
            input_path: e.input_path.clone(),
            membership: e.membership.clone(),
            all_excluded: e.all_excluded,
            pages: None,
            poison: e.poison,
        };
        AddOrders {
            site,
            entries: entries.iter().map(bare).collect(),
            config: config.iter().map(|c| c.name.clone()).collect(),
            graphs,
            found: OnceLock::new(),
            worst: Mutex::default(),
            placed: OnceLock::new(),
        }
    }

    /// Whether 11ty comes to the names in `collections` in one order, whatever order the data files
    /// load in. `false` when that can't be told.
    ///
    /// Its graph goes through the templates that consume no collection first, in the order they were
    /// added, each with the tags that are new with it. So only the tagged ones among them move a name,
    /// as long as the rest is one of these:
    /// - a template with no tags that consumes nothing: nothing in the graph follows from it;
    /// - one with no tags that consumes the names, or tags those have. The graph comes to it after
    ///   them all, and finds nothing new through it. That takes `all` to be the graph's first root,
    ///   which it isn't when a template consumes `all`.
    pub fn names_are_certain(&self) -> bool {
        if self.graphs != Graphs::Current {
            return false;
        }
        let consumes =
            |m: &Membership| m.pagination.is_some() || !m.imports.is_empty() || m.unknown_import;
        let has_tags = |m: &Membership| m.publishes().iter().any(|name| name != "all");
        let (consumers, others): (Vec<usize>, Vec<usize>) =
            (0..self.entries.len()).partition(|&i| consumes(&self.entries[i].membership));
        let tagged: Vec<usize> = others
            .into_iter()
            .filter(|&i| has_tags(&self.entries[i].membership))
            .collect();
        let tags: HashSet<String> = tagged
            .iter()
            .flat_map(|&i| self.entries[i].membership.publishes())
            .filter(|name| name != "all" && !self.config.contains(name))
            .collect();
        let finds_nothing_new = |&i: &usize| {
            let m = &self.entries[i].membership;
            let known = |name: &str| name == "[keys]" || tags.contains(name);
            !has_tags(m)
                && !m.unknown_import
                && m.pagination.as_deref().is_none_or(known)
                && m.imports
                    .iter()
                    .all(|(name, string)| *string && known(name))
        };
        if !consumers.iter().all(finds_nothing_new) {
            return false;
        }
        let Some(orders) = load_orders::orders_among(&self.site, &tagged) else {
            return false;
        };
        let names = |order: &Vec<usize>| -> Vec<String> {
            let entries = order.iter().map(|&i| &self.entries[i]);
            let mut nodes = visits(entries, &self.config, self.graphs);
            nodes.retain(|node| node.starts_with(PREFIX));
            nodes
        };
        let mut orders = orders.iter().map(names);
        let first = orders.next();
        orders.all(|names| Some(&names) == first.as_ref())
    }

    fn found(&self) -> Option<&Found> {
        let find = || {
            let known: Vec<usize> = (0..self.entries.len()).collect();
            let load_orders::Orders { orders, every } = load_orders::load_orders(&self.site)?;
            let visits = self.visited(std::iter::once(known).chain(orders).collect());
            Some(Found { visits, every })
        };
        self.found.get_or_init(find).as_ref()
    }

    /// Whether 11ty adds the template `a` before `b`, by index: in every order there is, or in none.
    /// `None`: that changes from build to build, or can't be told.
    pub fn always_before(&self, a: usize, b: usize) -> Option<bool> {
        let mut before = self
            .found()?
            .visits
            .iter()
            .map(|v| v.places[a] < v.places[b]);
        let first = before.next()?;
        before.all(|b| b == first).then_some(first)
    }

    /// Whether 11ty renders the template `a` before `b`, by index, in every order there is. `false`
    /// when that changes from build to build, or can't be told.
    ///
    /// One order tells: the one where `b` and all that may bring it forward come right after the
    /// templates that are surely added before every one of those. Any other there may be can only bring
    /// `a` forward. An `a` that may bring `b` itself is never sure. That takes no template that consumes `all` or a stage, which would bring every page.
    pub fn always_visited_before(&self, a: usize, b: usize) -> bool {
        let mut worst = self.worst.lock().unwrap_or_else(|e| e.into_inner());
        let worst = worst.entry(b).or_insert_with(|| self.worst_for(b));
        worst.as_ref().is_some_and(|(v, bring)| {
            !bring.contains(&a)
                && matches!((v.visited[a], v.visited[b]), (Some(a), Some(b)) if a < b)
        })
    }

    /// That order, with the templates that may bring `b` forward, `b` too.
    fn worst_for(&self, b: usize) -> Worst {
        let consumes = |m: &Membership| -> Vec<String> {
            let imports = m.imports.iter().map(|(name, _)| name);
            m.pagination.iter().chain(imports).cloned().collect()
        };
        let brings_every_page = |e: &Entry| {
            let m = &e.membership;
            let stage = |name: &String| name == "all" || name.starts_with('[');
            m.over_all || m.unknown_import || consumes(m).iter().any(stage)
        };
        if self.entries.iter().any(brings_every_page) {
            return None;
        }
        // A tag brings the templates in it, and comes with the first of them or of those that
        // consume it, which their own tags bring in turn.
        let mut bring = vec![b];
        let mut among = HashSet::from([b]);
        let mut tags: HashSet<String> = HashSet::new();
        let mut next = 0;
        while let Some(&t) = bring.get(next) {
            next += 1;
            for tag in self.entries[t].membership.publishes() {
                if tag == "all" || !tags.insert(tag.clone()) {
                    continue;
                }
                for (i, e) in self.entries.iter().enumerate() {
                    let m = &e.membership;
                    let with = m.publishes().contains(&tag) || consumes(m).contains(&tag);
                    if with && among.insert(i) {
                        bring.push(i);
                    }
                }
            }
        }
        let others = (0..self.entries.len()).filter(|i| !among.contains(i));
        let (mut order, rest): (Vec<usize>, Vec<usize>) =
            others.partition(|&i| bring.iter().all(|&t| self.surely_added_before(i, t)));
        order.extend(&bring);
        order.extend(rest);
        Some((self.visit(&order), among))
    }

    /// Whether 11ty adds the template `a` to its map before `b` however fast files load: neither waits
    /// for one to load, and either only `b` reads its date from the disk, or neither does and every
    /// order has them so.
    fn surely_added_before(&self, a: usize, b: usize) -> bool {
        let loads = |i: usize| self.site.sets[i] != SetOf::NoFiles;
        let waits = |i: usize| self.site.templates[i].waits(self.site.timing);
        if loads(a) || loads(b) || waits(a) {
            return false;
        }
        waits(b)
            || (self.placed.get_or_init(|| {
                let of: Vec<usize> = (0..self.entries.len())
                    .filter(|&i| !loads(i) && !waits(i))
                    .collect();
                let orders = load_orders::orders_among(&self.site, &of)?;
                let places = |order: &Vec<usize>| {
                    let mut places = vec![usize::MAX; self.entries.len()];
                    for (place, &i) in order.iter().enumerate() {
                        places[i] = place;
                    }
                    places
                };
                Some(orders.iter().map(places).collect())
            }))
            .as_ref()
            .is_some_and(|orders| orders.iter().all(|places| places[a] < places[b]))
    }

    /// `pages` in each order 11ty may add them in, once each. `of`: the template of every page.
    /// `None`: that can't be told, which isn't the same as one known order.
    pub fn page_orders(&self, pages: &[usize], of: &[usize]) -> Option<Vec<Vec<usize>>> {
        let visits = &self.found()?.visits;
        let mut seen = HashSet::new();
        let orders = visits.iter().map(|v| {
            let mut pages = pages.to_vec();
            pages.sort_by_key(|&p| (v.places[of[p]], p));
            pages
        });
        Some(orders.filter(|o| seen.insert(o.clone())).collect())
    }

    /// Those of [`AddOrders::page_orders`] to start the pages' computed functions in: all there are, or
    /// of orders made up to cover them, no more than that takes. Empty when they can't be told: the
    /// check fails.
    pub fn start_orders(&self, pages: &[usize], of: &[usize]) -> Vec<Vec<usize>> {
        let orders = self.page_orders(pages, of).unwrap_or_default();
        let every = self.found().is_none_or(|f| f.every);
        // With more than the check tries, it fails.
        if every || orders.len() > brrrty_js::runtime::MOST_STARTS {
            return orders;
        }
        crate::start_orders::telling(orders)
    }

    /// The one of [`AddOrders::page_orders`] most unlike `pages`, which are in the build's order: with
    /// that, as many as the order check's two replays take, however many there are. Where they can't
    /// be told it is the reverse, which 11ty may not have, but which differs from the build's as
    /// theirs may. None: 11ty has only the build's.
    ///
    /// With it, of the rest, one for each page that neither of those two ends with: the last page is
    /// the one whose variable the others find.
    pub fn other_page_order(
        &self,
        pages: &[usize],
        of: &[usize],
    ) -> Option<(Vec<usize>, Vec<Vec<usize>>)> {
        let Some(orders) = self.page_orders(pages, of) else {
            let reverse = pages.iter().rev().copied().collect();
            return (pages.len() > 1).then_some((reverse, Vec::new()));
        };
        let mut orders = orders.into_iter();
        let first = orders.next()?;
        let place: HashMap<usize, usize> = first.iter().enumerate().map(|(n, &p)| (p, n)).collect();
        // How far the pages are from where the first has them. An order that ends with another page
        // goes before the rest.
        let unlike = |o: &Vec<usize>| {
            let far: usize = o
                .iter()
                .enumerate()
                .map(|(n, p)| n.abs_diff(place[p]))
                .sum();
            (o.last() != first.last(), far)
        };
        let mut rest: Vec<Vec<usize>> = orders.collect();
        let other = (0..rest.len()).max_by_key(|&n| unlike(&rest[n]))?;
        let other = rest.remove(other);
        let ends = [pages.last(), first.last(), other.last()];
        let mut ends: HashSet<usize> = ends.into_iter().flatten().copied().collect();
        rest.retain(|o| o.last().is_some_and(|&last| ends.insert(last)));
        Some((other, rest))
    }

    /// Whether 11ty's graph moved one of `entries`, templates in the order `v` visits them, past one
    /// of another set.
    fn moved(&self, v: &Visits, entries: &[usize]) -> bool {
        // The last place so far, and the last among the templates of the other sets.
        let mut last: Option<(usize, SetOf)> = None;
        let mut other: Option<(usize, SetOf)> = None;
        for &e in entries {
            let here = (v.places[e], self.site.sets[e]);
            let past = |l: Option<(usize, SetOf)>| l.is_some_and(|l| l.1 != here.1 && l.0 > here.0);
            if past(last) || past(other) {
                return true;
            }
            if last.is_none_or(|l| l.0 < here.0) {
                if last.is_some_and(|l| l.1 != here.1) {
                    other = last;
                }
                last = Some(here);
            } else if last.is_some_and(|l| l.1 != here.1) && other.is_none_or(|o| o.0 < here.0) {
                other = Some(here);
            }
        }
        false
    }

    /// What 11ty's graph makes of each of the orders `all`.
    fn visited(&self, all: Vec<Vec<usize>>) -> Vec<Visits> {
        all.par_iter().map(|order| self.visit(order)).collect()
    }

    /// What it makes of one.
    fn visit(&self, order: &[usize]) -> Visits {
        let index: HashMap<&str, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.input_path.as_str(), i))
            .collect();
        let nodes = visits(
            order.iter().map(|&i| &self.entries[i]),
            &self.config,
            self.graphs,
        );
        let mut entries = Vec::new();
        let mut collections = Vec::new();
        for node in nodes {
            match index.get(node.as_str()) {
                Some(&i) => entries.push(i),
                None => collections.push((node, entries.len())),
            }
        }
        let mut places = vec![0; order.len()];
        for (place, &i) in order.iter().enumerate() {
            places[i] = place;
        }
        let mut visited = vec![None; order.len()];
        for (place, &i) in entries.iter().enumerate() {
            visited[i] = Some(place);
        }
        Visits {
            places,
            entries,
            visited,
            collections,
        }
    }
}

/// [`AddOrders`] for the pages one config collection is given.
#[derive(Clone)]
pub(crate) struct OtherOrders {
    orders: Arc<AddOrders>,
    /// The collection's place among [`Visits::collections`]: its name there, and how many times it was
    /// made before.
    node: (String, usize),
    /// The template of each page.
    of: Vec<usize>,
}

impl std::fmt::Debug for OtherOrders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OtherOrders").field(&self.node).finish()
    }
}

impl OtherOrders {
    /// The pages in each order. `None` when it can't be told, as when another order has other pages by
    /// the time the collection is made. A template in no collection has none there, so with `some` it
    /// may come before the collection or after it (see [`Unordered::tries_some`]).
    pub fn of_pages(&self, some: bool) -> Option<Vec<Vec<usize>>> {
        let mut pages: HashMap<usize, Vec<usize>> = HashMap::new();
        for (page, &of) in self.of.iter().enumerate() {
            pages.entry(of).or_default().push(page);
        }
        let templates = self.templates(|e| !some || self.listed(e))?;
        let (known, others) = templates.split_first()?;
        let known: HashSet<usize> = known.iter().copied().collect();
        let mut seen = HashSet::new();
        let mut orders = Vec::new();
        for entries in others {
            if entries.len() != known.len() || entries.iter().any(|e| !known.contains(e)) {
                return None;
            }
            let order: Vec<usize> = entries
                .iter()
                .filter_map(|e| pages.get(e))
                .flatten()
                .copied()
                .collect();
            if order.len() != self.of.len() {
                return None;
            }
            if seen.insert(order.clone()) {
                orders.push(order);
            }
        }
        Some(orders)
    }

    /// The pages that may be the first 11ty adds. `None` when that can't be told.
    pub fn first_pages(&self) -> Option<BTreeSet<usize>> {
        let orders = load_orders::first_orders(&self.orders.site)?;
        self.orders
            .visited(orders)
            .iter()
            .map(|v| {
                let mut before = self.before(v)?.iter();
                before.find_map(|e| self.of.iter().position(|of| of == e))
            })
            .collect()
    }

    /// Whether the template `e` is in the lists.
    fn listed(&self, e: usize) -> bool {
        let entry = self.orders.entries.get(e);
        entry.is_none_or(|e| !e.all_excluded)
    }

    /// The templates that `keep` takes and that come before the collection in each order, the known
    /// one first: not the same in all where one paginates another collection.
    fn templates(&self, keep: impl Fn(usize) -> bool) -> Option<Vec<Vec<usize>>> {
        let kept = |v| -> Option<Vec<usize>> {
            let before = self.before(v)?.iter().copied();
            Some(before.filter(|&e| keep(e)).collect())
        };
        let visits = &self.orders.found()?.visits;
        visits.iter().map(kept).collect()
    }

    /// For where [`OtherOrders::of_pages`] can't be told, `of` being the templates of some pages: these
    /// pages in each order, without those that aren't there by then. Also with one such template and
    /// none of the others, and with all of them but one.
    ///
    /// A page of a template that comes later than here isn't known yet. So a result that is the same in
    /// all of these is only settled when it is tried again with the pages of [`OtherOrders::later`].
    fn of_some(&self, of: &[usize]) -> Option<Vec<Vec<usize>>> {
        let mut pages: HashMap<usize, Vec<usize>> = HashMap::new();
        for (page, &of) in of.iter().enumerate() {
            pages.entry(of).or_default().push(page);
        }
        let mut orders = self.templates(|e| self.listed(e))?;
        let every: BTreeSet<usize> = orders.iter().flatten().copied().collect();
        let absent = |e: &usize| orders.iter().any(|o| !o.contains(e));
        let moving: Vec<usize> = every.into_iter().filter(absent).collect();
        for &one in &moving {
            let moves = |e: &usize| moving.contains(e);
            orders.push(of_each(of, |e| *e == one || !moves(e)));
            orders.push(of_each(of, |e| *e != one));
        }
        let mut seen = HashSet::new();
        orders.retain(|o| seen.insert(o.clone()));
        let pages = |o: Vec<usize>| -> Vec<usize> {
            let pages = o.iter().filter_map(|e| pages.get(e));
            pages.flatten().copied().collect()
        };
        Some(orders.into_iter().map(pages).collect())
    }

    /// [`OtherOrders::of_some`] for the pages there are.
    pub fn of_present(&self) -> Option<Vec<Vec<usize>>> {
        self.of_some(&self.of)
    }

    /// The templates that come before the collection in some order, but not here.
    fn later(&self) -> Option<BTreeSet<usize>> {
        let orders = self.templates(|e| self.listed(e))?;
        let (known, others) = orders.split_first()?;
        let others = others.iter().flatten().copied();
        Some(others.filter(|e| !known.contains(e)).collect())
    }

    /// The templates `v` visits before the collection is made.
    fn before<'a>(&self, v: &'a Visits) -> Option<&'a [usize]> {
        let (name, times) = &self.node;
        let mut made = v.collections.iter().filter(|(n, _)| n == name);
        let (_, count) = made.nth(*times)?;
        v.entries.get(..*count)
    }

    /// Whether [`OtherOrders::of_pages`] cover what a page can tell of a list of these `pages`. They
    /// do when they are all there are. When not, [`load_orders`] covers it before 11ty's graph, and so
    /// they do as long as the graph moves no template past one of another set, or none of the list's
    /// past each other: the list is then in the order its templates were added in.
    ///
    /// If neither happens in any of these orders, it does in none at all. The graph moves a template
    /// for two reasons only. One reads a collection the other is in, so it always comes second: some
    /// order has them the other way round before the graph. Or two are in one collection, and come
    /// together: some order has the first of them before any third one.
    pub fn cover(&self, pages: &BTreeSet<usize>) -> bool {
        let Some(found) = self.orders.found() else {
            return false;
        };
        let listed: HashSet<usize> = pages
            .iter()
            .filter_map(|p| self.of.get(*p).copied())
            .collect();
        let every = |holds: &dyn Fn(&Visits, &[usize]) -> bool| {
            let others = found.visits.iter().skip(1);
            let mut all = others.map(|v| self.before(v).is_some_and(|before| holds(v, before)));
            all.all(|held| held)
        };
        found.every
            || every(&|v, before| !self.orders.moved(v, before))
            || every(&|v, before| {
                let own = before.iter().filter(|e| listed.contains(e));
                own.map(|e| v.places[*e]).is_sorted()
            })
    }
}

/// The templates `of` (of each page, so repeated) that `keep` takes, once each.
fn of_each(of: &[usize], keep: impl Fn(&usize) -> bool) -> Vec<usize> {
    let mut templates: Vec<usize> = of.iter().copied().filter(|e| keep(e)).collect();
    templates.dedup();
    templates
}

/// Whether two results of a callback are the same. `page_of` tells which page an item is, by its
/// [`object_id`](brrrty_js::traps::object_id): the same one may have been written onto since.
fn same_result(a: &Value, b: &Value, page_of: &HashMap<usize, usize>) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            let mut both = a.iter().zip(b.iter());
            Arc::ptr_eq(a, b) || a.len() == b.len() && both.all(|(a, b)| same_result(a, b, page_of))
        }
        (Value::Object(a), Value::Object(b)) => {
            let page = |o| page_of.get(&brrrty_js::traps::object_id(o));
            if let (Some(a), Some(b)) = (page(a), page(b)) {
                return a == b;
            }
            let mut both = a.iter().zip(b.iter());
            Arc::ptr_eq(a, b)
                || a.len() == b.len()
                    && both.all(|((k, a), (l, b))| k == l && same_result(a, b, page_of))
        }
        (a, b) => a == b,
    }
}

/// A collection whose result was tried only with the pages there were when 11ty makes it in the known
/// order (see [`OtherOrders::of_some`]).
struct Unsettled<'a> {
    config: &'a ConfigCollection,
    orders: OtherOrders,
    value: Value,
}

/// What the config's collections wrote onto their items. 11ty's are the live pages, shared by all
/// that hold them. While the collections are made, each function gets the item as it was first made,
/// which names the worker's one copy of it (where the writes are); every other reader gets the item
/// with the writes on it, through `remade`.
#[derive(Default)]
pub(crate) struct ItemWrites {
    /// By index into the pages added.
    pages: BTreeMap<usize, Written>,
    /// Every version of an item that has more than one, by index into the pages added.
    versions: BTreeMap<usize, Vec<Value>>,
    /// The items as they are now, and what stands for each earlier version.
    pub remade: Remade,
    /// Something was written since `remade` was worked out.
    stale: bool,
    /// What a failed callback changed that Brrrty sorts and filters pages by.
    lost_order: LostOrder,
}

/// What was written onto one page.
#[derive(Default, Clone)]
pub(crate) struct Written {
    pub output_path: Option<String>,
    /// The function's own properties of the item: no page's data has them.
    pub own: IndexMap<String, Value>,
    /// As the function gave it: an item in it is one the worker was sent.
    pub data: IndexMap<String, Value>,
    /// The keys of the item, and of its `data`, that a failed callback wrote, each with why it
    /// failed: they are left out, so that what reads one is refused.
    pub lost_own: BTreeMap<String, String>,
    pub lost_data: BTreeMap<String, String>,
    /// Why the names the item has aren't known ([`brrrty_js::functions::LostWrite::unsure`]).
    pub unlisted: Option<String>,
}

/// Whether Brrrty reads inside the value of `key` itself, so that it can't lack a part of it.
fn reads_inside(key: &str) -> bool {
    key == "pagination" || key.starts_with("eleventy")
}

/// In why a key is lost, when its callback didn't fail.
pub(crate) const SETS_PAGES: &str = "sets other pages on the first page 11ty adds";

/// Whether a lost write to `key`, of an item or (`in_data`) of its data, leaves it as it was.
pub(crate) fn keeps_lost(in_data: bool, key: &str) -> bool {
    if in_data {
        brrrty_js::functions::KEPT_DATA_KEYS.contains(&key)
    } else {
        brrrty_js::functions::KEPT_ITEM_KEYS.contains(&key)
    }
}

impl ItemWrites {
    /// Take `writes`, made to the items of `added`. `Err`: the key and page of one Brrrty can't
    /// take, as it lacks that page's own value of the key (a computed function may still set it).
    fn apply(
        &mut self,
        added: &[Page],
        writes: Vec<crate::options::ItemWrite>,
    ) -> Result<(), (String, String)> {
        use brrrty_js::traps;
        for w in &writes {
            let page = added.get(w.page);
            let Some((page, item)) = page.zip(page.and_then(|p| object(&p.item))) else {
                return Err((w.key.clone(), "an unknown page".to_string()));
            };
            let lacks = w.in_data
                && item
                    .get("data")
                    .and_then(object)
                    .and_then(|d| traps::withheld_keys(d))
                    .is_some_and(|keys| keys.contains(&w.key));
            if lacks {
                return Err((w.key.clone(), page.input_path.clone()));
            }
        }
        for w in writes {
            self.stale = true;
            let written = self.pages.entry(w.page).or_default();
            if w.in_data {
                written.lost_data.remove(&w.key);
                written.data.insert(w.key, w.value);
                continue;
            }
            written.lost_own.remove(&w.key);
            if w.key != "outputPath" {
                written.own.insert(w.key, w.value);
            } else if let Value::String(s) = w.value {
                written.output_path = Some(s.to_string());
            }
        }
        Ok(())
    }

    /// Leave out what a callback that failed for `why` wrote.
    /// `note` is told of each key and `why`, before any page is made that could read it.
    fn lose(
        &mut self,
        added: &[Page],
        lost: Vec<brrrty_js::functions::LostWrite>,
        why: &str,
        note: &mut impl FnMut(&str, &str),
    ) {
        if lost.is_empty() {
            return;
        }
        let versions = self.versions.values().flatten();
        let mut carver = Carver::new(versions.chain(added.iter().map(|p| &p.item)));
        for w in lost {
            if w.page >= added.len() || keeps_lost(w.in_data, &w.key) {
                continue;
            }
            if self.holds_nothing(&added[w.page], &w) {
                continue;
            }
            self.stale = true;
            self.lost_order.note(&w, why);
            if let Some(rest) = self.without(&added[w.page], &w, &mut carver) {
                match &w.inside {
                    Inside::Whole => {}
                    Inside::Paths(paths) => {
                        for key in paths.iter().filter_map(|path| path.last()) {
                            note(key, why);
                        }
                    }
                    Inside::Anywhere(names) => {
                        for key in names {
                            note(key, why);
                        }
                    }
                }
                let written = self.pages.entry(w.page).or_default();
                written.data.insert(w.key, rest);
                continue;
            }
            note(&w.key, why);
            let written = self.pages.entry(w.page).or_default();
            if w.unsure && !w.in_data {
                written.unlisted.get_or_insert_with(|| {
                    format!("reads the names of a page's own properties, and {why}")
                });
            }
            if w.in_data {
                written.data.shift_remove(&w.key);
                written.lost_data.insert(w.key, why.to_string());
            } else {
                written.own.shift_remove(&w.key);
                if w.key == "outputPath" {
                    written.output_path = None;
                }
                written.lost_own.insert(w.key, why.to_string());
            }
        }
    }

    /// Whether `page` has nothing under the key of `w` that something could be set inside of. The
    /// worker says that the whole key is lost where the function may make a value there.
    fn holds_nothing(&self, page: &Page, w: &brrrty_js::functions::LostWrite) -> bool {
        if !w.in_data || !matches!(w.inside, Inside::Anywhere(_)) {
            return false;
        }
        let Some(data) = object(&page.item).and_then(|item| object(item.get("data")?)) else {
            return false;
        };
        // Set later.
        if brrrty_js::traps::withheld_keys(data).is_some_and(|keys| keys.contains(&w.key)) {
            return false;
        }
        let now = self.pages.get(&w.page).and_then(|p| p.data.get(&w.key));
        !now.or_else(|| data.get(&w.key))
            .is_some_and(Value::js_truthy)
    }

    /// What `page` has under the key of `w` but for what was written inside it, which is withheld.
    /// `None` where only all of it can be: the key is lost, or something else gives its value.
    fn without(
        &mut self,
        page: &Page,
        w: &brrrty_js::functions::LostWrite,
        carver: &mut Carver,
    ) -> Option<Value> {
        if !w.in_data || w.inside == Inside::Whole || reads_inside(&w.key) {
            return None;
        }
        let written = self.pages.get(&w.page);
        if written.is_some_and(|p| p.lost_data.contains_key(&w.key)) {
            return None;
        }
        let data = object(object(&page.item)?.get("data")?)?;
        // Not known yet: a computed function sets it, or a part of it, later.
        if brrrty_js::traps::withheld_keys(data).is_some_and(|keys| keys.contains(&w.key)) {
            return None;
        }
        let now = written.and_then(|p| p.data.get(&w.key));
        let now = now.or_else(|| data.get(&w.key))?;
        self.remade.without(now, &w.inside, carver)
    }

    /// Bring `remade` up to date with what was written onto the items of `added`.
    fn settle(&mut self, added: &[Page]) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let mut old: Vec<OldItem> = Vec::with_capacity(added.len());
        for (i, page) in added.iter().enumerate() {
            let versions = self
                .versions
                .entry(i)
                .or_insert_with(|| vec![page.item.clone()]);
            let written = self.pages.get(&i);
            // From the item as first made, so what a key held before the last write is gone.
            let data = written.and_then(|w| {
                let mut data = object(object(&versions[0])?.get("data")?)?.as_ref().clone();
                data.extend(w.data.iter().map(|(k, v)| (k.clone(), v.clone())));
                for k in w.lost_data.keys() {
                    data.shift_remove(k);
                }
                Some(data)
            });
            old.push(OldItem {
                versions: versions.clone(),
                data,
                output_path: written.and_then(|w| w.output_path.clone()),
                own: written.map(|w| w.own.clone()).unwrap_or_default(),
                lacks: None,
                unlisted: written.and_then(|w| w.unlisted.clone()),
                lost_data: written
                    .map(|w| w.lost_data.keys().cloned().collect())
                    .unwrap_or_default(),
                lost_own: written
                    .map(|w| w.lost_own.keys().cloned().collect())
                    .unwrap_or_default(),
            });
        }
        let made = self.remade.remake(&old);
        for (i, new) in made.into_iter().enumerate() {
            match new {
                Some(new) => self.versions.entry(i).or_default().push(new),
                None => {
                    if self.versions.get(&i).is_some_and(|v| v.len() < 2) {
                        self.versions.remove(&i);
                    }
                }
            }
        }
    }

    /// A function failed, and the worker may have dropped its copies of the items with what was
    /// written onto them: give the next ones the newest items, which have the earlier writes.
    fn resend(&mut self, added: &mut [Page]) {
        self.settle(added);
        for (i, versions) in &self.versions {
            if let Some(now) = versions.last() {
                added[*i].item = now.clone();
            }
        }
    }

    /// `data` with the items of `added` the config's collections wrote to as they are now.
    fn current(
        &mut self,
        data: &IndexMap<String, Value>,
        added: &[Page],
    ) -> IndexMap<String, Value> {
        self.settle(added);
        let mut out = js_top(data);
        for v in out.values_mut() {
            self.remade.update(v);
        }
        out
    }

    /// What was written onto each page, by the id its item had when it was added, with the values
    /// its item now has.
    fn by_item(&self) -> HashMap<usize, Written> {
        let mut out = HashMap::new();
        for (i, written) in &self.pages {
            let Some((first, now)) = self
                .versions
                .get(i)
                .and_then(|v| Some((object(v.first()?)?, object(v.last()?)?)))
            else {
                continue;
            };
            let mut written = written.clone();
            if let Some(data) = now.get("data").and_then(object) {
                let links = brrrty_js::traps::links(data).unwrap_or_default();
                for (k, v) in &mut written.data {
                    if let Some(now) = links.get(k).or_else(|| data.get(k)) {
                        *v = now.clone();
                    }
                }
            }
            out.insert(brrrty_js::traps::object_id(first), written);
        }
        out
    }
}

fn object(v: &Value) -> Option<&Arc<IndexMap<String, Value>>> {
    if let Value::Object(o) = v {
        Some(o)
    } else {
        None
    }
}

impl LostOrder {
    fn note(&mut self, w: &brrrty_js::functions::LostWrite, why: &str) {
        let (changed, what) = match (w.in_data, w.key.as_str()) {
            (false, "date") => (&mut self.dates, "date"),
            // All of its data is unknown, its tags too.
            (true, "tags") | (false, "data") => (&mut self.tags, "tags"),
            _ => return,
        };
        changed.pages.insert(w.page);
        if changed.why.is_empty() {
            changed.why = format!(
                "it lists pages by their {what}, which a callback changed before it failed: {why}"
            );
        }
    }

    /// Why the list of the pages tagged `tag`, made now, may not be 11ty's.
    fn in_list(&self, added: &[Page], tag: &str) -> Option<&str> {
        let all = tag == "all";
        // Any page may have the tag by now.
        if !all && !self.tags.pages.is_empty() {
            return Some(&self.tags.why);
        }
        let mut listed =
            (0..added.len()).filter(|&i| all || added[i].tags.iter().any(|t| t == tag));
        let moved = listed.clone().any(|i| self.dates.pages.contains(&i));
        (moved && listed.nth(1).is_some()).then_some(&self.dates.why)
    }
}

/// A tag's collection, made after a failed callback changed what orders or fills it.
fn stale_list(tag: &str, why: &str) -> Problem {
    Problem::error(
        codes::CONFIG_ERROR,
        format!("collection `{tag}` failed: {why}"),
    )
    .with_help("pages that read this collection were not written")
}

/// What building the collections gave.
pub(crate) struct Built {
    /// `collections`, in the order 11ty fills it in.
    pub collections: Arc<IndexMap<String, Value>>,
    /// The entries `generate` made no pages for because an earlier one
    /// failed, and the one that did.
    pub skipped: Vec<usize>,
    pub failed: Vec<(usize, Problem)>,
    /// A failed or skipped entry would have been in the collections, so
    /// they are missing its pages. A failed entry that is left out of the
    /// collections (`eleventyExcludeFromCollections`) adds nothing to them.
    pub incomplete: bool,
    /// The entries in the order 11ty visits them: the order it renders
    /// their content in.
    pub order: Vec<usize>,
    /// The collections Brrrty can't give because a poisoned entry is in
    /// them, each with that entry's input path. They are left out of
    /// `collections`; a read of one must be refused.
    pub poisoned: BTreeMap<String, String>,
    /// Entries that paginate a poisoned or broken collection, with its
    /// name: they make no pages, and are poisoned in turn.
    pub refused: Vec<(usize, String)>,
    /// The config's collections that failed, each with its problem. They
    /// are left out of `collections`; a read of one must be refused.
    pub broken: BTreeMap<String, Problem>,
    /// Those of `broken` whose callback did nothing but fail to give its list
    /// ([`CollectionFailure::OnlyTheList`]).
    pub only_the_list: BTreeSet<String>,
    /// The collections that can't be listed ([`crate::options::Unlisted`]), and so not paginated, each
    /// with why.
    pub unlisted: BTreeMap<String, String>,
    /// The lists of those of `only_the_list` whose lists are known.
    pub in_orders: BTreeMap<String, crate::any_order::Lists>,
    /// The collections whose result was taken, and follows the order after all: that shows only here,
    /// and pages are made of it by now.
    pub follow_order: Vec<String>,
    /// The add order of the templates isn't known and a page has an Invalid Date, whose date
    /// comparison is not a consistent order: the sorted collections depend on the add order, so
    /// none of them can be given.
    pub order_blind: bool,
    /// The items the config's collections wrote onto, as they are now, and what was written.
    pub remade: Remade,
    pub written: HashMap<usize, Written>,
}

/// The collection a pagination target `t` reads its data from, if it is
/// blocked: `t` itself, or the config collection whose value it is a path
/// into (`meta.posts.tags` reads `meta`).
pub(crate) fn blocked_by<'a>(
    t: &'a str,
    blocked: impl Fn(&str) -> bool,
    config: &HashSet<String>,
) -> Option<&'a str> {
    if blocked(t) {
        return Some(t);
    }
    let first = t.split('.').next().unwrap_or(t);
    (first != t && config.contains(first) && blocked(first)).then_some(first)
}

/// The problem of the config collection `name`, whose function asked for a list that holds the pages
/// the template `by` makes from the names in `collections`.
fn given_name_pages(name: &str, by: &str, why: &str) -> Problem {
    let by = by.strip_prefix("./").unwrap_or(by);
    Problem::error(
        codes::DATA_UNSUPPORTED,
        format!("collection `{name}` failed: it is given the pages of {by}, one for each name in `collections`, {why}"),
    )
    .with_help(format!("Set `eleventyExcludeFromCollections: true` on {by}, or take the pages by a tag or glob that leaves it out. Pages that read this collection were not written."))
}

/// The pages added so far, as a config collection's function sees them.
fn collection_input(
    added: &[Page],
    sorted: &mut Vec<usize>,
    dirty: &mut bool,
    undated: Vec<UndatedPage>,
) -> CollectionInput {
    sort_added(added, sorted, dirty);
    CollectionInput {
        pages: added
            .iter()
            .map(|p| CollectionPage {
                item: p.item.clone(),
                input_path: p.input_path.clone(),
                tags: p.tags.iter().filter(|t| *t != "all").cloned().collect(),
            })
            .collect(),
        sorted: sorted.clone(),
        by_date: {
            let mut order: Vec<usize> = (0..added.len()).collect();
            js_sort(added, &mut order, by_date_only);
            order
        },
        tied_dates: {
            // Pages of one template are added together, so a tie between
            // them doesn't depend on the order templates were added in.
            let mut dates: Vec<(i64, &str)> = added
                .iter()
                .filter_map(|p| Some((p.date_ms?, p.input_path.as_str())))
                .collect();
            dates.sort_unstable();
            dates.dedup();
            // An Invalid Date ties with every page.
            added.iter().filter(|p| p.date_ms.is_none()).count() > 0 && added.len() > 1
                || dates.windows(2).any(|w| w[0].0 == w[1].0)
        },
        undated,
        lost_order: LostOrder::default(),
        unordered: None,
        orders: None,
        follows_order: false,
        tries_some: false,
        again: None,
    }
}

/// `getAllSorted`'s order of `added`, kept in `sorted` until a page is added.
fn sort_added(added: &[Page], sorted: &mut Vec<usize>, dirty: &mut bool) {
    if *dirty {
        let mut order: Vec<usize> = (0..added.len()).collect();
        js_sort(added, &mut order, by_date_input_path);
        *sorted = order;
        *dirty = false;
    }
}

/// Sets collection `tag` to `v`, or leaves it out as poisoned when a
/// poisoned entry is in it.
fn set(
    data: &mut IndexMap<String, Value>,
    poisoned: &mut BTreeMap<String, String>,
    poison_in: &HashMap<String, String>,
    tag: &str,
    v: Value,
) {
    let key = if tag.is_empty() { "all" } else { tag };
    match poison_in.get(key) {
        Some(by) => {
            data.shift_remove(tag);
            poisoned.insert(tag.to_string(), by.clone());
        }
        None => {
            poisoned.remove(tag);
            data.insert(tag.to_string(), v);
        }
    }
}

/// The order 11ty visits the templates and the collections in.
fn visits<'a>(
    entries: impl IntoIterator<Item = &'a Entry> + Clone,
    config: &[String],
    graphs: Graphs,
) -> Vec<String> {
    if graphs != Graphs::Current {
        return classic_order(entries, config, graphs == Graphs::ClassicUntaggedInAll);
    }
    let mut graph = Graph::new(config);
    for e in entries {
        graph.template(&e.input_path, &e.membership);
    }
    graph.order()
}

/// For each template that paginates `collections`: whether the names it
/// finds there are the same whatever order 11ty adds the templates in, and
/// if so, the ones whose collection may not hold the same pages by then.
fn names_in_any_order(
    entries: &[Entry],
    config: &[String],
    graphs: Graphs,
) -> HashMap<usize, BTreeSet<String>> {
    /// What one order gives a template: each collection made before it, with
    /// the templates it is made from.
    type Found = BTreeMap<String, Vec<usize>>;
    let input: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.input_path.as_str(), i))
        .collect();
    let mut publishers: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        for tag in e.membership.publishes() {
            publishers.entry(tag).or_default().push(i);
        }
    }
    let refs: Vec<&Entry> = entries.iter().collect();
    let mut out: HashMap<usize, (Found, BTreeSet<String>)> = HashMap::new();
    for (n, order) in crate::any_order::orders(&refs).into_iter().enumerate() {
        let mut seen = vec![false; entries.len()];
        let mut found = Found::new();
        for node in visits(order.iter().copied(), config, graphs) {
            if let Some(name) = node.strip_prefix(PREFIX) {
                let name = if name == "[keys]" { "all" } else { name };
                // A function in the config sees every page so far.
                let from: Vec<usize> = match publishers.get(name) {
                    Some(p) if !config.iter().any(|c| c == name) => {
                        p.iter().copied().filter(|&i| seen[i]).collect()
                    }
                    _ => (0..entries.len()).filter(|&i| seen[i]).collect(),
                };
                found.insert(name.to_string(), from);
                continue;
            }
            let Some(&i) = input.get(node.as_str()) else {
                continue;
            };
            seen[i] = true;
            if entries[i].membership.pagination.as_deref() != Some("[keys]") {
                continue;
            }
            if n == 0 {
                out.insert(i, (found.clone(), BTreeSet::new()));
            } else if let Some((base, unsure)) = out.get_mut(&i) {
                if !base.keys().eq(found.keys()) {
                    out.remove(&i);
                    continue;
                }
                for (name, from) in &found {
                    if base.get(name) != Some(from) {
                        unsure.insert(name.clone());
                    }
                }
            }
        }
    }
    out.into_iter()
        .map(|(i, (_, unsure))| (i, unsure))
        .collect()
}

/// Build the collections. `entries` are in 11ty's template order. `generate`
/// makes the pages of an entry that paginates a collection, given the
/// collections so far (as an object); it runs in 11ty's order, so a
/// template sees what 11ty shows it. For one that paginates `collections`
/// itself with the names `unordered` too, it also gets what
/// [`names_in_any_order`] says of it. `note_lost` is told each key a failed callback wrote onto an
/// item, and why it failed, as soon as it has. `follows_order` tells of the collections an earlier
/// pass found to follow the order after all.
pub(crate) fn build(
    mut entries: Vec<Entry>,
    config: &[ConfigCollection],
    unordered: Option<Unordered<'_>>,
    graphs: Graphs,
    follows_order: impl Fn(&str) -> bool,
    mut note_lost: impl FnMut(&str, &str),
    mut generate: impl FnMut(
        usize,
        &Arc<IndexMap<String, Value>>,
        Option<&BTreeSet<String>>,
    ) -> Result<Vec<Page>, Problem>,
) -> Built {
    let config_names: Vec<String> = config.iter().map(|c| c.name.clone()).collect();
    let config_set: HashSet<String> = config_names.iter().cloned().collect();
    let lists_names = |e: &Entry| e.membership.pagination.as_deref() == Some("[keys]");
    let names_unknown = unordered.is_some_and(|u| u.names);
    let names = if names_unknown && entries.iter().any(lists_names) {
        names_in_any_order(&entries, &config_names, graphs)
    } else {
        HashMap::new()
    };
    let by_path: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.input_path.clone(), i))
        .collect();

    // How many times each config collection was made.
    let mut runs: HashMap<String, usize> = HashMap::new();
    let mut added: Vec<Page> = Vec::new();
    let mut sorted: Vec<usize> = Vec::new();
    let mut dirty = false;
    let mut data: IndexMap<String, Value> = IndexMap::new();
    let mut failed: Vec<(usize, Problem)> = Vec::new();
    let mut skipped: Vec<usize> = Vec::new();
    let mut incomplete = false;
    let mut order: Vec<usize> = Vec::new();
    // Tags (and `all`) that a poisoned entry added so far is in, with the
    // first such entry; and the collections set while poisoned.
    let mut poison_in: HashMap<String, String> = HashMap::new();
    let mut poisoned: BTreeMap<String, String> = BTreeMap::new();
    let mut refused: Vec<(usize, String)> = Vec::new();
    let mut broken: BTreeMap<String, Problem> = BTreeMap::new();
    let mut unlisted: BTreeMap<String, String> = BTreeMap::new();
    let mut only_the_list: BTreeSet<String> = BTreeSet::new();
    let mut in_orders: BTreeMap<String, ListInOrders> = BTreeMap::new();
    // The pages 11ty has added that Brrrty can't date.
    let mut undated: Vec<UndatedPage> = Vec::new();
    // Those a template made from the names in `collections`, in one of the orders the names may have.
    let mut by_name: Vec<UndatedPage> = Vec::new();
    let mut writes = ItemWrites::default();
    let mut unsettled: BTreeMap<String, Unsettled<'_>> = BTreeMap::new();
    // The templates whose pages, however many, are known.
    let mut made: HashSet<usize> = HashSet::new();

    let snapshot = |added: &Vec<Page>, sorted: &mut Vec<usize>, dirty: &mut bool, tag: &str| {
        sort_added(added, sorted, dirty);
        let all = tag.is_empty() || tag == "all";
        Value::Array(Arc::new(
            sorted
                .iter()
                .map(|i| &added[*i])
                .filter(|p| all || p.tags.iter().any(|t| t == tag))
                .map(|p| p.item.clone())
                .collect(),
        ))
    };

    let calls = brrrty_js::functions::Unit::new("0 collections");

    // `setCollectionByTagName` for a config collection: its function, given
    // the pages added so far.
    macro_rules! run_config {
        ($name:expr, $node:expr) => {{
            let name: &ConfigCollection = $name;
            // A call that would return one of the pages made from the names is refused as for a page
            // that has no place: a function that is given none of them can't tell their order,
            // whatever it does or keeps.
            let unplaced = [undated.as_slice(), by_name.as_slice()].concat();
            let mut input = collection_input(&added, &mut sorted, &mut dirty, unplaced);
            input.unordered = unordered.map(|u| u.why.to_string());
            input.lost_order = writes.lost_order.clone();
            let times = runs.entry($node.clone()).or_default();
            input.orders = unordered.map(|u| OtherOrders {
                orders: u.orders.clone(),
                node: ($node.clone(), *times),
                of: added.iter().filter_map(|p| by_path.get(&p.input_path).copied()).collect(),
            });
            *times += 1;
            let key = name.name.clone();
            input.follows_order = follows_order(&key);
            input.tries_some = unordered.is_some_and(|u| u.tries_some);
            unsettled.remove(&key);
            // The config's collections are computed in 11ty's order, so state their
            // functions share is what it is in 11ty: their calls stay in this order in
            // the replay check.
            let _calls = brrrty_js::functions::UnitGuard::resume(&calls);
            only_the_list.remove(&key);
            unlisted.remove(&key);
            in_orders.remove(&key);
            match (name.run)(&input) {
                Ok(out) => {
                    if let Some(orders) = input.orders.take()
                        && out.tried
                        && orders.of_pages(input.tries_some).is_none()
                    {
                        let value = out.value.clone();
                        let config = name;
                        unsettled.insert(key.clone(), Unsettled { config, orders, value });
                    }
                    poisoned.remove(&key);
                    // 11ty's lists are in this order whether or not Brrrty takes the writes.
                    for (earlier, v) in out.sorted {
                        if let Some(now) = data.get_mut(&earlier) {
                            *now = v;
                        }
                    }
                    let wrote: Vec<_> = out
                        .writes
                        .iter()
                        .map(|w| brrrty_js::functions::LostWrite {
                            page: w.page,
                            in_data: w.in_data,
                            key: w.key.clone(),
                            inside: Inside::Whole,
                            unsure: false,
                        })
                        .collect();
                    if let Err((k, page)) = writes.apply(&added, out.writes) {
                        let problem = Problem::error(
                            codes::CONFIG_ERROR,
                            format!("collection `{key}` failed: it writes `data.{k}` onto {page}, whose own `{k}` Brrrty doesn't have when the collections are made"),
                        )
                        .with_help("pages that read this collection were not written");
                        writes.lose(&added, wrote, &problem.message, &mut note_lost);
                        writes.resend(&mut added);
                        data.shift_remove(&key);
                        broken.insert(key, problem);
                        continue;
                    }
                    broken.remove(&key);
                    if let Some(u) = out.unlisted {
                        unlisted.insert(key.clone(), u.why.clone());
                        writes.remade.unlisted(&out.value, u);
                    }
                    if !out.lost.is_empty() {
                        let why = format!(
                            "collection `{key}` {SETS_PAGES}, and Brrrty doesn't follow a page set on a page"
                        );
                        writes.lose(&added, out.lost, &why, &mut note_lost);
                        writes.resend(&mut added);
                    }
                    data.insert(key, out.value);
                }
                Err(CollectionError {
                    why,
                    lost,
                    changed_lists,
                }) => {
                    data.shift_remove(&key);
                    for earlier in changed_lists {
                        // One with no value has its own reason already.
                        if data.shift_remove(&earlier).is_none() {
                            continue;
                        }
                        let problem = Problem::error(
                            codes::CONFIG_ERROR,
                            format!("collection `{earlier}` isn't known: collection `{key}` changed a list or object it returned, and then failed"),
                        )
                        .with_help("pages that read this collection were not written");
                        broken.insert(earlier, problem);
                    }
                    // Why it has no value, for what reads something it wrote.
                    let reason = match why {
                        // What else the function does with those pages isn't known either, so this
                        // is a failure of the function, not only of its list.
                        CollectionFailure::Undated(by)
                            if by_name.iter().any(|p| p.input_path == by) =>
                        {
                            let why = unordered.map_or("", |u| u.why);
                            let problem = given_name_pages(&key, &by, why);
                            let reason = problem.message.clone();
                            broken.insert(key, problem);
                            reason
                        }
                        CollectionFailure::Undated(by) => {
                            let reason = format!(
                                "collection `{key}` would hold {by}, a page Brrrty couldn't build"
                            );
                            poisoned.insert(key, by);
                            reason
                        }
                        CollectionFailure::OnlyTheList(problem, lists) => {
                            only_the_list.insert(key.clone());
                            if let Some(lists) = lists {
                                in_orders.insert(key.clone(), lists);
                            }
                            let reason = problem.message.clone();
                            broken.insert(key, problem);
                            reason
                        }
                        CollectionFailure::Failed(problem) => {
                            let reason = problem.message.clone();
                            broken.insert(key, problem);
                            reason
                        }
                    };
                    writes.lose(&added, lost, &reason, &mut note_lost);
                    writes.resend(&mut added);
                }
            }
        }};
    }

    let keys = format!("{PREFIX}[keys]");
    for node in visits(&entries, &config_names, graphs) {
        if node == keys {
            // `setCollectionByTagName("all")`: the config's `all` when it
            // has one, the same path as every named collection.
            if let Some(c) = config.iter().find(|c| c.name == "all") {
                run_config!(c, node);
            } else {
                let v = snapshot(&added, &mut sorted, &mut dirty, "all");
                match writes.lost_order.in_list(&added, "all") {
                    Some(why) => drop(broken.insert("all".to_string(), stale_list("all", why))),
                    None => set(&mut data, &mut poisoned, &poison_in, "all", v),
                }
            }
        } else if let Some(name) = node
            .strip_prefix(PREFIX)
            .and_then(|n| config.iter().find(|c| c.name == n))
        {
            run_config!(name, node);
        } else if let Some(tag) = node.strip_prefix(PREFIX) {
            let v = snapshot(&added, &mut sorted, &mut dirty, tag);
            match writes.lost_order.in_list(&added, tag) {
                Some(why) => drop(broken.insert(tag.to_string(), stale_list(tag, why))),
                None => set(&mut data, &mut poisoned, &poison_in, tag, v),
            }
        } else if let Some(&i) = by_path.get(&node) {
            order.push(i);
            let target = entries[i].membership.pagination.clone().and_then(|t| {
                // Paginating the whole object lists every key, so any collection
                // left out blocks it.
                let blocked = |n: &str| {
                    if n == "[keys]" {
                        !poisoned.is_empty() || !broken.is_empty()
                    } else {
                        poisoned.contains_key(n)
                            || broken.contains_key(n)
                            || unlisted.contains_key(n)
                    }
                };
                blocked_by(&t, blocked, &config_set)
                    .filter(|_| entries[i].pages.is_none())
                    .map(str::to_string)
            });
            if let Some(t) = target {
                refused.push((i, t));
                entries[i].poison = true;
            }
            if entries[i].poison {
                let publishes = entries[i].membership.publishes();
                if !publishes.is_empty() {
                    undated.push(UndatedPage {
                        input_path: entries[i].input_path.clone(),
                        tags: publishes.iter().filter(|t| *t != "all").cloned().collect(),
                    });
                }
                for tag in publishes {
                    poison_in
                        .entry(tag)
                        .or_insert_with(|| entries[i].input_path.clone());
                }
                continue;
            }
            let pages = match entries[i].pages.take() {
                Some(p) => p,
                None if incomplete => {
                    skipped.push(i);
                    continue;
                }
                None => {
                    let so_far = Arc::new(writes.current(&data, &added));
                    match generate(i, &so_far, names.get(&i)) {
                        Ok(p) => p,
                        Err(problem) => {
                            failed.push((i, problem));
                            incomplete |= !entries[i].all_excluded;
                            continue;
                        }
                    }
                }
            };
            made.insert(i);
            let add_all = entries[i].membership.add_all;
            let excluded = entries[i].all_excluded;
            let from_names = names_unknown && pages.len() > 1 && lists_names(&entries[i]);
            for (counter, page) in pages.iter().enumerate() {
                if (counter == 0 || add_all) && !excluded {
                    // The template's pages all have its tags.
                    if from_names && counter == 0 {
                        by_name.push(UndatedPage {
                            input_path: page.input_path.clone(),
                            tags: page.tags.iter().filter(|t| *t != "all").cloned().collect(),
                        });
                    }
                    added.push(page.clone());
                    dirty = true;
                }
            }
        }
    }
    let mut follow_order: Vec<String> = Vec::new();
    for (
        key,
        Unsettled {
            config,
            orders,
            value,
        },
    ) in unsettled
    {
        let settled = || -> Option<bool> {
            let later = orders.later()?;
            if later.is_empty() {
                return Some(true);
            }
            // The items have by now what later callbacks wrote onto them. 11ty may make those first
            // too, so the result has to be the same with it. What a failed one wrote is withheld,
            // but for the dates and tags that the lists go by.
            let lost = &writes.lost_order;
            let lists_known = lost.dates.pages.is_empty() && lost.tags.pages.is_empty();
            if !lists_known || later.iter().any(|e| !made.contains(e)) {
                return Some(false);
            }
            let known: HashSet<usize> = orders
                .templates(|e| orders.listed(e))?
                .first()?
                .iter()
                .copied()
                .collect();
            let holds = |path: &str| {
                let of = by_path.get(path);
                of.is_some_and(|of| known.contains(of) || later.contains(of))
            };
            let pages: Vec<Page> = added
                .iter()
                .filter(|p| holds(&p.input_path))
                .cloned()
                .collect();
            let of: Vec<usize> = pages
                .iter()
                .filter_map(|p| by_path.get(&p.input_path).copied())
                .collect();
            let unplaced = undated.iter().chain(&by_name);
            let unplaced = unplaced.filter(|p| holds(&p.input_path)).cloned().collect();
            let mut input = collection_input(&pages, &mut Vec::new(), &mut true, unplaced);
            input.unordered = unordered.map(|u| u.why.to_string());
            input.again = orders.of_some(&of);
            let _calls = brrrty_js::functions::UnitGuard::resume(&calls);
            let again = (config.run)(&input);
            if let Err(why) = &again {
                crate::trace::note(|| format!("collection {key} failed its second try: {why:?}"));
            }
            let again = again.ok()?;
            let versions = writes
                .versions
                .iter()
                .flat_map(|(&i, v)| v.iter().map(move |v| (i, v)));
            let items = added.iter().enumerate().map(|(i, p)| (i, &p.item));
            let page_of: HashMap<usize, usize> = versions
                .chain(items)
                .filter_map(|(i, v)| Some((brrrty_js::traps::object_id(object(v)?), i)))
                .collect();
            Some(same_result(&again.value, &value, &page_of))
        };
        if settled() != Some(true) {
            follow_order.push(key.clone());
        }
    }
    let order_blind = unordered.is_some() && added.iter().any(|p| p.date_ms.is_none());
    let collections = Arc::new(writes.current(&data, &added));
    let in_orders = in_orders
        .into_iter()
        .map(|(name, found)| {
            let mut lists: Vec<Value> = found
                .lists
                .iter()
                .map(|l| {
                    let items = l.iter().filter_map(|&i| added.get(i));
                    Value::Array(Arc::new(items.map(|p| p.item.clone()).collect()))
                })
                .collect();
            for list in &mut lists {
                writes.remade.update(list);
            }
            (name, crate::any_order::Lists { lists, found })
        })
        .collect();
    Built {
        order_blind,
        collections,
        written: writes.by_item(),
        remade: writes.remade,
        skipped,
        failed,
        incomplete,
        order,
        poisoned,
        refused,
        broken,
        only_the_list,
        unlisted,
        in_orders,
        follow_order,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_items_visits_a_shared_subtree_once_across_pages() {
        // Global data is one shared tree held by every page's data.
        let leaves: Vec<Value> = (0..1000)
            .map(|i| {
                let mut o = IndexMap::new();
                o.insert("id".to_string(), Value::Number(i as f64));
                Value::Object(Arc::new(o))
            })
            .collect();
        let shared = Value::Array(Arc::new(leaves));
        let swaps: HashMap<usize, Value> = HashMap::new();
        let mut seen = SwapMemo::default();
        for _ in 0..100 {
            assert!(swap_items(&shared, &swaps, &mut seen).is_none());
        }
        let visits = seen.visits;
        assert!(
            visits < 5_000,
            "walked the shared tree per page: {visits} visits"
        );
    }

    fn m(tags: &[&str], consumes: Option<&str>) -> Membership {
        Membership {
            tags: tags.iter().map(|t| t.to_string()).collect(),
            exclude: None,
            pagination: consumes.map(str::to_string),
            over_all: matches!(consumes, Some("[keys]" | "all")),
            imports: Vec::new(),
            unknown_import: false,
            add_all: false,
        }
    }

    /// The collections, in the order 11ty fills `collections` (probed).
    fn collection_order(templates: &[(&str, Membership)]) -> Vec<String> {
        collection_order_with(templates, &[])
    }

    fn collection_order_with(templates: &[(&str, Membership)], config: &[&str]) -> Vec<String> {
        let config: Vec<String> = config.iter().map(|c| c.to_string()).collect();
        let mut g = Graph::new(&config);
        for (path, membership) in templates {
            g.template(path, membership);
        }
        g.order()
            .into_iter()
            .filter_map(|e| e.strip_prefix(PREFIX).map(str::to_string))
            .map(|n| {
                if n == "[keys]" {
                    "(all set)".to_string()
                } else {
                    n
                }
            })
            .collect()
    }

    fn entry(path: &str, membership: Membership) -> Entry {
        Entry {
            input_path: path.to_string(),
            membership,
            all_excluded: false,
            pages: None,
            poison: false,
        }
    }

    fn files_of(order: Vec<String>) -> Vec<String> {
        order.into_iter().filter(|n| n.starts_with("./")).collect()
    }

    /// Every order of `getAll()` 11ty 3.1.8 gave when each data file took 0, 150 or 300 ms to import,
    /// in every combination, twice: https://github.com/brrrty/corpus/actions/runs/51796226727
    #[test]
    fn a_tag_brings_its_pages_together_in_every_order() {
        let pages: [(&str, &[&str]); 10] = [
            // It shows the list, and isn't in it.
            ("all.njk", &[]),
            ("n1.md", &["u"]),
            ("a/1.njk", &["t"]),
            ("a/2.njk", &[]),
            ("a/3.md", &["u"]),
            ("b/1.njk", &["t"]),
            ("b/2.md", &[]),
            ("b/3.njk", &["u", "t"]),
            ("c/1.njk", &[]),
            ("c/2.njk", &["t"]),
        ];
        let entries: Vec<Entry> = pages
            .iter()
            .map(|(p, tags)| entry(p, m(tags, None)))
            .collect();
        let site = load_orders::tests::site(&pages.map(|(p, _)| (p, "")), &[]);
        let orders = OtherOrders {
            orders: Arc::new(AddOrders {
                site,
                entries,
                config: vec!["listed".to_string()],
                graphs: Graphs::Current,
                found: OnceLock::new(),
                worst: Mutex::default(),
                placed: OnceLock::new(),
            }),
            node: (format!("{PREFIX}listed"), 0),
            of: (1..pages.len()).collect(),
        };
        let tried: BTreeSet<String> = orders
            .of_pages(true)
            .expect("orders")
            .iter()
            .map(|o| {
                let names = o.iter().filter_map(|&i| pages[i + 1].0.split_once('.'));
                names.map(|(name, _)| name).collect::<Vec<_>>().join(" ")
            })
            .collect();
        let real = [
            "a/1 b/1 b/3 c/2 a/2 n1 a/3 b/2 c/1",
            "a/1 b/1 b/3 c/2 a/2 n1 a/3 c/1 b/2",
            "a/1 c/2 b/1 b/3 a/2 c/1 n1 a/3 b/2",
            "a/1 c/2 b/1 b/3 a/2 n1 a/3 c/1 b/2",
            "b/1 b/3 a/1 c/2 n1 a/3 b/2 a/2 c/1",
            "b/1 b/3 c/2 a/1 n1 a/3 b/2 c/1 a/2",
            "b/1 b/3 c/2 a/1 n1 a/3 c/1 b/2 a/2",
            "c/1 c/2 a/1 b/1 b/3 n1 a/3 a/2 b/2",
            "c/1 c/2 b/1 b/3 a/1 n1 a/3 b/2 a/2",
            "n1 a/3 b/3 a/1 b/1 c/2 a/2 b/2 c/1",
            "n1 a/3 b/3 a/1 c/2 b/1 a/2 c/1 b/2",
            "n1 a/3 b/3 c/1 c/2 a/1 b/1 a/2 b/2",
            "n1 b/3 a/3 b/1 a/1 c/2 b/2 a/2 c/1",
            "n1 b/3 a/3 b/1 c/2 a/1 b/2 c/1 a/2",
        ];
        let missed: Vec<_> = real.iter().filter(|o| !tried.contains(**o)).collect();
        assert!(missed.is_empty(), "{missed:#?} of {tried:#?}");
    }

    /// What can be told of two lists read together: which pages are in the same place, from the start
    /// (0) or the end (1), and which is in a place before (2) or after (3) one of the other list.
    fn told_together<'a>(
        tries: impl Iterator<Item = (&'a Vec<usize>, &'a Vec<usize>)>,
    ) -> BTreeSet<(usize, usize, usize)> {
        let mut told = BTreeSet::new();
        for (x, y) in tries {
            for (i, &a) in x.iter().enumerate() {
                for (j, &b) in y.iter().enumerate() {
                    told.insert((
                        a,
                        b,
                        match i.cmp(&j) {
                            std::cmp::Ordering::Less => 2,
                            std::cmp::Ordering::Equal => 0,
                            std::cmp::Ordering::Greater => 3,
                        },
                    ));
                    if x.len() - i == y.len() - j {
                        told.insert((a, b, 1));
                    }
                }
            }
        }
        told
    }

    /// What always comes first, checked against every order there is, on random sites with tags and
    /// templates that paginate one.
    #[test]
    fn a_template_said_to_come_first_does_in_every_order() {
        use load_orders::tests::{numbers, real_and_tried, some_site};
        let mut any = numbers(1160);
        let (mut said, mut missed) = ([0; 2], [0; 2]);
        for _ in 0..400 {
            let site = some_site(&mut any);
            let entries: Vec<Entry> = (site.templates.iter())
                .map(|t| {
                    let tags: &[&str] = [&["t"][..], &["u"], &["t", "u"], &[], &[]][any(5)];
                    let from = ["t", "u", "all", "[keys]", "listed"][any(5)];
                    let consumes = (any(5) == 0).then_some(from);
                    entry(&t.rel.to_string_lossy(), m(tags, consumes))
                })
                .collect();
            let graphs = [
                Graphs::Current,
                Graphs::Current,
                Graphs::Classic,
                Graphs::ClassicUntaggedInAll,
            ][any(4)];
            let (real, _) = real_and_tried(&site);
            let orders = AddOrders {
                site,
                entries,
                config: vec!["listed".to_string()],
                graphs,
                found: OnceLock::new(),
                worst: Mutex::default(),
                placed: OnceLock::new(),
            };
            let real = orders.visited(real);
            for a in 0..orders.entries.len() {
                for b in (0..orders.entries.len()).filter(|&b| b != a) {
                    let tagged = usize::from(!orders.entries[b].membership.tags.is_empty());
                    let always = real.iter().all(|v| v.visited[a] < v.visited[b]);
                    if orders.always_visited_before(a, b) {
                        let of = |i: usize| &orders.entries[i];
                        assert!(
                            always,
                            "{:?} before {:?}",
                            of(a).input_path,
                            of(b).input_path
                        );
                        said[tagged] += 1;
                    } else if always {
                        missed[tagged] += 1;
                    }
                }
            }
        }
        // Often enough to mean something, for a second template without tags and with.
        assert!(said.iter().all(|&n| n > 50), "{said:?}, not {missed:?}");
    }

    /// The orders put together for many sets, after 11ty's graph, checked against every order there is,
    /// on random sites with tags and templates that paginate one. Where they can't tell all that 11ty
    /// may give, they must say so, and still have any two pages both ways round.
    #[test]
    fn what_tags_do_to_a_list_is_covered_or_refused() {
        use load_orders::tests::{numbers, real_and_tried, some_site, told};
        let mut any = numbers(4404);
        // Its own, so that the sites are the same with and without a second list.
        let mut more = numbers(1142);
        let mut several = numbers(1400);
        let (mut covered, mut pairs_only) = (0, 0);
        let mut together = [0; 2];
        for nth in 0..300 {
            let site = some_site(&mut any);
            let tagged = 1 + any(4);
            let entries: Vec<Entry> = site
                .templates
                .iter()
                .map(|t| {
                    let folder = t
                        .rel
                        .iter()
                        .next()
                        .map(|f| f.to_string_lossy().into_owned());
                    let own = folder.unwrap_or_default();
                    // `listed` is the name of the config's collection too.
                    let tag = ["t", "u", &own, &own, &own, "listed"][any(6)];
                    // Pages of one folder often share some tags and not others.
                    let second = ["t", "u", "v", "w", &own][several(5)];
                    let tags: &[&str] = match any(4) < tagged {
                        true if several(2) == 0 && second != tag => &[tag, second],
                        true => &[tag],
                        false => &[],
                    };
                    let from = ["t", "u", &own][any(3)];
                    entry(
                        &t.rel.to_string_lossy(),
                        m(tags, (any(12) == 0).then_some(from)),
                    )
                })
                .collect();
            let (real, tried) = real_and_tried(&site);
            let graphs = match any(8) {
                0 => Graphs::Classic,
                1 => Graphs::ClassicUntaggedInAll,
                _ => Graphs::Current,
            };
            let all = AddOrders {
                site,
                entries,
                config: vec!["listed".to_string()],
                graphs,
                found: OnceLock::new(),
                worst: Mutex::default(),
                placed: OnceLock::new(),
            };
            let found = |orders: Vec<Vec<usize>>, every: bool| {
                let known = (0..all.entries.len()).collect();
                let visits = all.visited(std::iter::once(known).chain(orders).collect());
                let mut site = load_orders::tests::site(&[], &[]);
                site.sets = all.site.sets.clone();
                Arc::new(AddOrders {
                    site,
                    entries: Vec::new(),
                    config: Vec::new(),
                    graphs,
                    found: OnceLock::from(Some(Found { visits, every })),
                    worst: Mutex::default(),
                    placed: OnceLock::new(),
                })
            };
            let (real, tried) = (found(real, true), found(tried, false));
            for _ in 0..6 {
                let most = any(4);
                // The templates that have pages by the time the collection is made.
                let made = all.visited(vec![(0..all.entries.len()).collect()]);
                let (_, count) = made[0]
                    .collections
                    .iter()
                    .find(|(n, _)| n.ends_with("listed"))
                    .unwrap();
                let of = made[0].entries[..*count].to_vec();
                let kept: Vec<bool> = of.iter().map(|_| any(4) >= most).collect();
                let pages = |orders: &Arc<AddOrders>| {
                    let node = (format!("{PREFIX}listed"), 0);
                    let (orders, of) = (orders.clone(), of.clone());
                    OtherOrders { orders, node, of }
                };
                let tried = pages(&tried);
                let list: BTreeSet<usize> = (0..of.len()).filter(|p| kept[*p]).collect();
                let cover = tried.cover(&list);
                let tried_pages = tried;
                let Some(tried) = tried_pages.of_pages(true) else {
                    continue;
                };
                let tried_orders = tried.clone();
                let real = pages(&real)
                    .of_pages(true)
                    .unwrap_or_else(|| panic!("{nth}: other pages in some order"));
                let what = |orders: &[Vec<usize>]| match cover {
                    true => told(orders, &kept),
                    // Which of any two comes first.
                    false => {
                        let pairs = |o: &Vec<usize>| -> Vec<Vec<usize>> {
                            let after = |i: usize| o[i + 1..].iter().map(move |b| vec![o[i], *b]);
                            (0..o.len()).flat_map(after).collect()
                        };
                        orders.iter().flat_map(pairs).collect()
                    }
                };
                *(if cover { &mut covered } else { &mut pairs_only }) += 1;
                let all_real = real;
                let (real, tried) = (what(&all_real), what(&tried));
                let missed: Vec<_> = real.difference(&tried).collect();
                let shown: Vec<_> = of
                    .iter()
                    .zip(&kept)
                    .filter_map(|(t, kept)| kept.then_some(t))
                    .map(|&t| (&all.entries[t].input_path, &all.entries[t].membership.tags))
                    .collect();
                assert!(missed.is_empty(), "{nth}: {missed:?} of {shown:?}");
                // Those made up for the list miss nothing that can be told of it, covered or not.
                let list: Vec<usize> = list.into_iter().collect();
                let any = ListInOrders::any(&list).expect("a short list").lists;
                let (all, any) = (told(&all_real, &kept), told(&any, &kept));
                let missed: Vec<_> = all.difference(&any).collect();
                assert!(missed.is_empty(), "{nth}: {missed:?} of {shown:?}");
                // A page may read another list too, with its own made-up orders or 11ty's.
                let most = more(4);
                let other: Vec<bool> = of.iter().map(|_| more(4) >= most).collect();
                let own = |orders: &[Vec<usize>], kept: &[bool]| -> Vec<Vec<usize>> {
                    let own = |o: &Vec<usize>| o.iter().copied().filter(|p| kept[*p]).collect();
                    orders.iter().map(own).collect()
                };
                let lists = [&kept, &other].map(|kept| own(&all_real, kept));
                let real = told_together(lists[0].iter().zip(&lists[1]));
                let second: Vec<usize> = (0..of.len()).filter(|p| other[*p]).collect();
                let other_cover = tried_pages.cover(&second.iter().copied().collect());
                let theirs = |kept: &[bool]| ListInOrders {
                    lists: own(&tried_orders, kept),
                    by_order: (0..tried_orders.len()).collect(),
                    made_up: false,
                };
                let any = |list: &[usize]| ListInOrders::any(list).expect("a short list");
                for (made_up, read) in [
                    (2, [any(&list), any(&second)]),
                    (1, [any(&list), theirs(&other)]),
                ] {
                    // 11ty's are given only where they cover the list.
                    if made_up == 1 && !other_cover {
                        continue;
                    }
                    let orders = read.each_ref().map(|l| crate::list_pairs::Orders {
                        lists: &l.lists,
                        by_order: &l.by_order,
                        made_up: l.made_up,
                    });
                    let tries = crate::list_pairs::together(&orders, 10_000).expect("tries");
                    let tried = tries
                        .iter()
                        .map(|t| (&read[0].lists[t[0]], &read[1].lists[t[1]]));
                    let tried = told_together(tried);
                    let missed: Vec<_> = real.difference(&tried).collect();
                    assert!(missed.is_empty(), "{nth}: {missed:?} of {made_up} made up");
                    together[made_up - 1] += 1;
                }
            }
        }
        assert!(covered > 300 && pairs_only > 100, "{covered}, {pairs_only}");
        assert!(together.iter().all(|n| *n > 1000), "{together:?}");
    }

    /// 11ty 3.0.0 (read from its source): `all` lists every template in its
    /// own order, so a tag does not pull its later templates forward as it
    /// does in 3.1.
    #[test]
    fn classic_order_keeps_templates_in_their_own_order() {
        let templates = [
            ("./a.md", m(&["pilot"], None)),
            ("./b.md", m(&["other"], None)),
            ("./c.md", m(&["pilot"], None)),
        ];
        // The 3.1 graph visits `pilot` right after a.md.
        assert_eq!(
            files_of(collection_order_with_files(&templates)),
            ["./a.md", "./c.md", "./b.md"]
        );
        let entries: Vec<Entry> = templates
            .iter()
            .map(|(p, mem)| entry(p, mem.clone()))
            .collect();
        assert_eq!(
            files_of(classic_order(&entries, &[], false)),
            ["./a.md", "./b.md", "./c.md"]
        );
    }

    fn collection_order_with_files(templates: &[(&str, Membership)]) -> Vec<String> {
        let mut g = Graph::new(&[]);
        for (path, membership) in templates {
            g.template(path, membership);
        }
        g.order()
    }

    #[test]
    fn the_names_a_paginator_finds_are_known_unless_the_order_decides_them() {
        let names = |templates: Vec<Entry>, config: &[&str]| {
            let config: Vec<String> = config.iter().map(|c| c.to_string()).collect();
            names_in_any_order(&templates, &config, Graphs::Current)
        };
        let paginator = || entry("./tags.md", m(&[], Some("[keys]")));
        // Every tag is complete before it, in any order.
        let found = names(
            vec![
                entry("./a.md", m(&["x"], None)),
                paginator(),
                entry("./b.md", m(&["x", "y"], None)),
            ],
            &[],
        );
        assert!(!found[&1].contains("x") && !found[&1].contains("y"));
        // Two paginators that tag their own pages: which one comes first
        // decides what the other finds.
        let found = names(
            vec![
                entry("./a.md", m(&["x"], None)),
                entry("./p.md", m(&["p"], Some("[keys]"))),
                entry("./q.md", m(&["q"], Some("[keys]"))),
            ],
            &[],
        );
        assert!(
            found.is_empty() || found.values().any(|unsure| !unsure.is_empty()),
            "{found:?}"
        );
    }

    #[test]
    fn classic_order_runs_config_paginators_after_the_config_collections() {
        let entries = vec![
            entry("./a.md", m(&["t"], Some("mine"))),
            entry("./b.md", m(&["t"], None)),
        ];
        let order = classic_order(&entries, &["mine".to_string()], false);
        let at = |n: &str| order.iter().position(|e| e == n).unwrap();
        assert!(at("./b.md") < at(&format!("{PREFIX}mine")));
        assert!(at(&format!("{PREFIX}mine")) < at("./a.md"));
    }

    /// Probed on 2.0.1 and 3.0.0: `one.njk` is excluded, has no tags and paginates `cats`. 3.0.0
    /// still makes it with `all`, so before `posts`; 2.0.1 makes it after every config
    /// collection.
    #[test]
    fn classic_order_of_3_0_0_puts_an_excluded_template_without_tags_in_all() {
        let mut one = entry("./one.njk", m(&[], Some("cats")));
        one.membership.exclude = Some(Exclude::All);
        let config = ["posts".to_string(), "cats".to_string()];
        let before_one = |untagged_in_all: bool| {
            let order = classic_order(std::slice::from_ref(&one), &config, untagged_in_all);
            let posts = order.iter().position(|e| *e == format!("{PREFIX}posts"));
            posts < order.iter().position(|e| e == "./one.njk")
        };
        assert!(before_one(false));
        assert!(!before_one(true));
    }

    /// Probed on 2.0.1 and 3.0.0: a late pass makes its templates that are in `all`, then `all`,
    /// then the others. Only 3.0.0 has an excluded template without tags in `all`.
    #[test]
    fn classic_order_makes_all_before_the_late_templates_that_are_not_in_it() {
        for target in ["[keys]", "all"] {
            for (tags, untagged_in_all, late) in [
                (&[][..], false, true),
                (&["t"][..], false, true),
                (&[][..], true, false),
                (&["t"][..], true, true),
            ] {
                let mut out = entry("./a.md", m(tags, Some(target)));
                out.membership.exclude = Some(Exclude::All);
                let entries = [out, entry("./m.md", m(&["t"], Some(target)))];
                let order = classic_order(&entries, &[], untagged_in_all);
                let all = format!("{PREFIX}all");
                let expected = if late {
                    [&all, &all, "./m.md", &all, "./a.md"]
                } else {
                    [&all, &all, "./a.md", "./m.md", &all]
                };
                assert_eq!(order, expected, "{target} {tags:?} {untagged_in_all}");
            }
        }
    }

    /// Probed: tags come in the order templates publish them, and `all` is
    /// set once the tags are, then again last.
    #[test]
    fn tags_come_in_template_order() {
        let order = collection_order(&[
            ("./a.md", m(&["t_a"], None)),
            ("./b.md", m(&["t_b"], None)),
            ("./c.md", m(&["t_c"], None)),
            ("./aa/d.md", m(&["t_aa_d"], None)),
            ("./sub/a.md", m(&["t_sub_a"], None)),
        ]);
        assert_eq!(
            order,
            ["t_a", "t_b", "t_c", "t_aa_d", "t_sub_a", "(all set)", "all"]
        );
    }

    /// Probed: a template that paginates a collection comes after the
    /// templates that publish to it, and the collection it names exists
    /// even if nothing publishes to it. `all` is first set where `[keys]`
    /// falls, and the last `all` is the one a template that reads it comes
    /// after (the key keeps its first place).
    #[test]
    fn consumers_come_after_publishers() {
        let order = collection_order(&[
            ("./a.md", m(&["post"], None)),
            ("./b.md", m(&["post"], None)),
            ("./br.md", m(&["other"], Some("post"))),
            ("./every.md", m(&[], Some("all"))),
            ("./list.md", m(&["listing"], Some("post"))),
            ("./meta.md", m(&[], Some("listing"))),
            ("./nothing.md", m(&[], Some("nothing"))),
        ]);
        assert_eq!(
            order,
            [
                "post",
                "other",
                "listing",
                "(all set)",
                "nothing",
                "all",
                "all"
            ]
        );
    }

    /// Probed: `eleventyImport.collections` entries are consumed like a
    /// pagination target, so the collections they name come before the
    /// template's own tags (fixture `collections-import`).
    #[test]
    fn imports_come_before_the_importer() {
        let mut b = m(&["tb", "post"], None);
        b.imports = vec![("post".to_string(), true), ("tz".to_string(), true)];
        let order = collection_order(&[
            ("./a.md", m(&["ta"], None)),
            ("./b.md", b),
            ("./c.md", m(&["tc", "post"], None)),
            ("./z.md", m(&["tz"], None)),
        ]);
        assert_eq!(order, ["ta", "post", "tz", "tb", "tc", "(all set)", "all"]);
    }

    /// Probed: only a string entry is `all` or a stage name to 11ty, and
    /// `[userconfig]` moves the importer's tags to the `[keys]` stage.
    #[test]
    fn imports_match_names_strictly() {
        let mut a = m(&["ta"], None);
        a.imports = vec![("[userconfig]".to_string(), true), ("tq".to_string(), true)];
        let mut q = m(&["tq", "tr"], None);
        q.imports = vec![("[keys]".to_string(), true)];
        let mut s = m(&["ts"], None);
        s.imports = vec![("[basic]".to_string(), true), ("tb".to_string(), true)];
        let order = collection_order(&[
            ("./a.md", a),
            ("./b.md", m(&["tb"], None)),
            ("./q.md", q),
            ("./s.md", s),
        ]);
        assert_eq!(order, ["tb", "tq", "tr", "ts", "ta", "(all set)", "all"]);
    }

    /// Probed: a config collection (`addCollection`) is computed under
    /// `[keys]`, after the tag collections, in config order; a template
    /// that paginates or imports one comes after it, with its own tags in
    /// the `[keys]` stage; a tag with a config collection's name is the
    /// config's; and a path into a config collection is a tag of its own,
    /// set where its reader comes.
    #[test]
    fn config_collections_come_under_keys() {
        let mut e = m(&["t5"], None);
        e.imports = vec![("other".to_string(), true)];
        let order = collection_order_with(
            &[
                ("./a.md", m(&["t1"], None)),
                ("./b.md", m(&["posts"], None)),
                ("./c.md", m(&["listing"], Some("posts"))),
                ("./d.md", m(&[], Some("meta.x"))),
                ("./e.md", e),
            ],
            &["meta", "posts", "other"],
        );
        assert_eq!(
            order,
            [
                "t1",
                "posts",
                "listing",
                "other",
                "t5",
                "meta",
                "(all set)",
                "meta.x",
                "all"
            ]
        );
    }

    /// Probed: 11ty lists config collections as `Object.keys` does.
    #[test]
    fn config_names_in_js_key_order() {
        let names = ["b", "5", "a"].map(String::from);
        assert_eq!(js_key_order(&names), ["5", "b", "a"]);
    }

    #[test]
    fn tag_targets_follow_11ty() {
        assert_eq!(tag_target("collections").as_deref(), Some("[keys]"));
        assert_eq!(tag_target("collections.posts").as_deref(), Some("posts"));
        assert_eq!(tag_target("collections.a.b").as_deref(), Some("a.b"));
        assert_eq!(tag_target("collections[\"post\"]").as_deref(), Some("post"));
        assert_eq!(tag_target("collections['a b']").as_deref(), Some("a b"));
        assert_eq!(tag_target("posts"), None);
        assert_eq!(tag_target("collectionsx"), None);
    }

    #[test]
    fn input_paths_sort_by_utf16_units() {
        // U+FF5E is one unit above the surrogates of U+1F600, which JavaScript
        // sorts first; UTF-8 bytes sort the other way.
        assert_eq!(compare_js("\u{ff5e}", "\u{1f600}"), Ordering::Greater);
        assert!("\u{ff5e}" < "\u{1f600}");
        assert_eq!(compare_js("./a", "./b"), Ordering::Less);
    }

    fn data(pairs: &[(&str, Value)]) -> Data {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn exclusion_follows_11ty() {
        let s = |t: &str| Value::String(t.into());
        let tags = || ("tags", Value::Array(Arc::new(vec![s("t1"), s("t2")])));
        let key = "eleventyExcludeFromCollections";
        let included = |v: Value| ExcludeRule::Listed.item_tags(&data(&[tags(), (key, v)]));
        assert_eq!(included(Value::Bool(true)), Vec::<String>::new());
        assert_eq!(included(s("t1")), ["t2"]);
        assert_eq!(included(s("t1,t2")), Vec::<String>::new());
        assert_eq!(included(Value::Array(Arc::new(vec![s("t2")]))), ["t1"]);
        // `all` and non-string entries exclude no tag.
        assert_eq!(
            included(Value::Array(Arc::new(vec![s("all")]))),
            ["t1", "t2"]
        );
        assert_eq!(included(Value::Number(1.0)), ["t1", "t2"]);
        assert_eq!(included(s("true")), ["t1", "t2"]);
        assert_eq!(included(Value::Bool(false)), ["t1", "t2"]);
    }
}
