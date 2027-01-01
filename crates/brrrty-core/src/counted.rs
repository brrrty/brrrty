//! Which counters a page's Liquid can leave in its data.
//!
//! In 11ty, what `increment` and `decrement` wrote in a page is in that page's `data` in
//! `collections` too. Brrrty makes the items before any page renders, so it finds the counters in
//! the templates, and the item's `data` lacks those keys: reading one refuses the reader.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use brrrty_liquid::ast::{FilePath, Node, TagKind};
use brrrty_liquid::{Engine, Loader};

/// Each counter's name, with the tag that writes it.
pub(crate) type Counters = BTreeMap<String, &'static str>;

/// What one template has.
#[derive(Default)]
struct Found {
    counters: Counters,
    /// The names its `include` and `layout` tags give as written.
    includes: Vec<String>,
}

/// What the included files of one build have, by the name they are included by.
#[derive(Default)]
pub(crate) struct Included(Mutex<HashMap<String, Arc<Found>>>);

impl Included {
    /// The counters of the page `name` with `body`, and of what it includes. A name that is only
    /// known in the render isn't followed: the build refuses a counter it didn't find here.
    pub fn counters(
        &self,
        engine: &Engine,
        loader: &dyn Loader,
        name: &str,
        body: &str,
    ) -> Counters {
        let page = parse(engine, name, body);
        let mut counters = page.counters;
        let mut todo = page.includes;
        let mut seen = HashSet::new();
        while let Some(file) = todo.pop() {
            if !seen.insert(file.clone()) {
                continue;
            }
            let found = self.file(engine, loader, &file);
            counters.extend(found.counters.iter().map(|(k, t)| (k.clone(), *t)));
            todo.extend(found.includes.iter().cloned());
        }
        counters
    }

    fn file(&self, engine: &Engine, loader: &dyn Loader, file: &str) -> Arc<Found> {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let found = cache.entry(file.to_string()).or_insert_with(|| {
            // One that can't be loaded fails the render that includes it.
            let loaded = loader
                .load(file)
                .or_else(|_| loader.load(&format!("{file}.liquid")));
            Arc::new(match loaded {
                Ok((path, source)) => parse(engine, &path, &source),
                Err(_) => Found::default(),
            })
        });
        found.clone()
    }
}

fn parse(engine: &Engine, name: &str, source: &str) -> Found {
    let mut found = Found::default();
    // Most templates have none of these tags, and aren't parsed twice.
    let may = ["crement", "include", "layout"];
    if may.iter().any(|word| source.contains(word)) {
        // One that doesn't parse fails its render.
        if let Ok(template) = engine.parse(name, source) {
            walk(&template.nodes, &mut found);
        }
    }
    found
}

fn walk(nodes: &[Node], found: &mut Found) {
    for node in nodes {
        let Node::Tag(tag) = node else { continue };
        match &tag.kind {
            TagKind::Increment { name } => {
                found.counters.insert(name.clone(), "increment");
            }
            TagKind::Decrement { name } => {
                found.counters.insert(name.clone(), "decrement");
            }
            TagKind::Include(include) => include_name(&include.file, found),
            TagKind::Layout(layout) => {
                include_name(&layout.file, found);
                walk(&layout.body, found);
            }
            TagKind::If {
                branches,
                else_body,
            } => {
                branches.iter().for_each(|b| walk(&b.body, found));
                walk(else_body.as_deref().unwrap_or_default(), found);
            }
            TagKind::Unless {
                branches,
                else_body,
            } => {
                branches.iter().for_each(|b| walk(&b.body, found));
                walk(else_body, found);
            }
            TagKind::Case {
                whens, else_body, ..
            } => {
                whens.iter().for_each(|w| walk(&w.body, found));
                walk(else_body, found);
            }
            TagKind::For(f) => {
                walk(&f.body, found);
                walk(&f.else_body, found);
            }
            TagKind::Tablerow(t) => walk(&t.body, found),
            TagKind::Capture { body, .. } | TagKind::Liquid { body } => walk(body, found),
            TagKind::Block { body, .. } => walk(body, found),
            TagKind::Shortcode { body, .. } => walk(body.as_deref().unwrap_or_default(), found),
            // `render` counts in data of its own, and the text of the raw ones isn't Liquid here.
            TagKind::Render(_)
            | TagKind::Raw { .. }
            | TagKind::RawBlock { .. }
            | TagKind::RawShortcode { .. }
            | TagKind::Break
            | TagKind::Continue
            | TagKind::Assign { .. }
            | TagKind::Cycle { .. }
            | TagKind::Comment
            | TagKind::InlineComment
            | TagKind::Echo { .. } => {}
        }
    }
}

fn include_name(file: &FilePath, found: &mut Found) {
    if let FilePath::Name(name) = file {
        found.includes.push(name.clone());
    }
}
