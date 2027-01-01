//! 11ty's bundle plugin (`eleventyConfig.addBundle`), the inline part: `{% css %}...{% endcss %}`
//! (any bundle's name) collects code for the page being rendered, and `{% getBundle "css" %}`
//! prints what the page collected.
//!
//! 11ty prints a placeholder where `getBundle` is called and swaps in the code once the page
//! is rendered, so code collected after the call (a footer include, say) is in. [`Bundles::resolve`]
//! does the same swap. Entries are kept once each, in the order added, and joined with a
//! newline. Works in Nunjucks and Liquid.
//!
//! Options read: `toFileDirectory` and `getBundleFileUrl` (the code goes to a file named by a
//! hash of it), `outputFileExtension`, `hoist`, `bundleHtmlContentFromSelector`, which moves
//! the content of matching elements into the bundle (a posthtml step), and `delayed`. A
//! `delayed` bundle, which any bundle with a selector is too, has its placeholders swapped in
//! after the config's own transforms ([`Swap::AfterTransforms`]) and ahead of its plugins':
//! the former see the placeholder, the latter the code. A bundle's own `transforms` run over its code at each `getBundle` and
//! `getBundleFileUrl`. Not supported (named refusal): `shortcodeName`.
//!
//! Bundle 1.x (eleventy-plugin-webc 0.11 adds it) keeps lists of its own, and its `getBundle` and
//! tags replace those of the config's `addBundle`, which then only turns the pruning on: see
//! [`BundleReads`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use brrrty_js::{FilterFn, Value};
use brrrty_nunjucks::Engine;
use sha2::{Digest, Sha256};

use crate::options::{BundleCode, BundleReads, BundleTransform, JsBundle};

use super::rss::posthtml::{self, Element, Node, js_space};

/// 11ty's placeholder (`OutOfOrderRender.getAssetKey`), found in a page as its split regex does:
/// `/*__EleventyBundle:[^:]*:[^:]*:[^:]*:EleventyBundle__*/`. Transforms and Markdown see this
/// text, so it must be 11ty's.
const OPEN: &str = "/*__EleventyBundle:";
const CLOSE: &str = "EleventyBundle__*/";

/// What a page collected, by bundle and bucket.
type Entries = HashMap<(String, String), Bucket>;

/// A render that adds code to the bundles: a page's content or its layouts, by the page's place in
/// the build's list. A render may be done again (it was a draft, or the lists it reads were in
/// another order), and what the earlier one added goes with it: see [`Bundles::start`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Render {
    Content(usize),
    Layouts(usize),
}

/// The code in one bucket, once each, in the order added.
#[derive(Debug, Default)]
struct Bucket {
    codes: Vec<(String, Adders)>,
    /// Who made the bucket, with code or without.
    made: Adders,
}

/// The renders that added something; `None` for what runs once, after them (a page's transforms).
type Adders = Vec<Option<Render>>;

fn note(adders: &mut Adders, by: Option<Render>) {
    if !adders.contains(&by) {
        adders.push(by);
    }
}

impl Bucket {
    fn add(&mut self, code: &str, by: Option<Render>) {
        note(&mut self.made, by);
        if code.is_empty() {
            return;
        }
        match self.codes.iter_mut().find(|(c, _)| c == code) {
            Some((_, adders)) => note(adders, by),
            None => self.codes.push((code.to_string(), vec![by])),
        }
    }

    /// Takes in what `other` holds, after its own.
    fn merge(&mut self, other: Bucket) {
        for by in other.made {
            note(&mut self.made, by);
        }
        for (code, adders) in other.codes {
            for by in adders {
                self.add(&code, by);
            }
        }
    }

    /// Without what only `by` added; `None` when no one else made it.
    fn without(mut self, by: Render) -> Option<Bucket> {
        self.made.retain(|a| *a != Some(by));
        self.codes.retain_mut(|(_, adders)| {
            adders.retain(|a| *a != Some(by));
            !adders.is_empty()
        });
        (!self.made.is_empty()).then_some(self)
    }
}

/// What one render added, to compare it with what it adds when done again: page url, bundle,
/// bucket and codes.
pub type Added = Vec<(String, String, String, Vec<String>)>;

/// One simple selector of `bundleHtmlContentFromSelector`: a tag with attribute tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    tag: String,
    /// `[name]` (any value) or `[name=value]` (exactly that).
    attrs: Vec<(String, Option<String>)>,
}

/// Reads the part of posthtml-match-helper's selectors Brrrty runs: a comma list of `tag`,
/// `tag[attr]` and `tag[attr=value]`. Anything else is an `Err` naming what isn't read.
pub fn parse_selector(selector: &str) -> Result<Vec<Selector>, String> {
    let unsupported = |what: &str| {
        format!(
            "the selector \"{selector}\" has {what}, which Brrrty doesn't read yet (a tag name with `[attr]` or `[attr=value]` tests, comma separated, works)"
        )
    };
    let mut out = Vec::new();
    for part in selector.split(',') {
        let part = part.trim();
        let (tag, mut rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':');
        if tag.is_empty() || !tag.chars().all(word) {
            return Err(unsupported("a tag name Brrrty can't read, or none"));
        }
        let mut attrs = Vec::new();
        while !rest.is_empty() {
            let Some(end) = rest.find(']').filter(|_| rest.starts_with('[')) else {
                return Err(unsupported("an attribute test it can't read"));
            };
            let inner = &rest[1..end];
            rest = &rest[end + 1..];
            match inner.split_once('=') {
                None if !inner.is_empty() && inner.chars().all(word) => {
                    attrs.push((inner.to_string(), None))
                }
                Some((k, v)) if !k.is_empty() && k.chars().all(word) => {
                    let v = v
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                        .unwrap_or(v);
                    // posthtml-match-helper turns the value into a regular expression.
                    if v.chars().any(|c| "\\^$.|?*+()[]{}'\"".contains(c)) {
                        return Err(unsupported("an attribute value with punctuation"));
                    }
                    attrs.push((k.to_string(), Some(v.to_string())));
                }
                _ => return Err(unsupported("an attribute test it can't read")),
            }
        }
        out.push(Selector {
            tag: tag.to_string(),
            attrs,
        });
    }
    Ok(out)
}

fn matches_selector(e: &Element, selectors: &[Selector]) -> bool {
    selectors.iter().any(|s| {
        e.tag == s.tag
            && s.attrs.iter().all(|(k, v)| match (attr(e, k), v) {
                (None, _) => false,
                (Some(_), None) => true,
                (Some(a), Some(v)) => a == v,
            })
    })
}

/// The point in 11ty's pipeline where a bundle's placeholders are swapped for its code. Later
/// variants are later in the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Swap {
    /// Before the posthtml pass (the default).
    Now,
    /// After the config's own transforms, before its plugins': a `delayed` bundle.
    AfterTransforms,
}

impl Swap {
    fn of(b: &JsBundle) -> Swap {
        if b.reads != BundleReads::All {
            // What is printed is bundle 1.x's, swapped before the posthtml pass.
            Swap::Now
        } else if b.delayed {
            Swap::AfterTransforms
        } else {
            Swap::Now
        }
    }
}

#[derive(Debug)]
struct Spec {
    name: String,
    directory: String,
    extension: Option<String>,
    hoist: bool,
    selectors: Vec<Selector>,
    swap: Swap,
    /// From eleventy-plugin-bundle 1.x (see `JsBundle::v1`).
    v1: bool,
    reads: BundleReads,
    transform: Option<BundleTransform>,
}

/// A piece of a page being swapped: text kept as it is, or the code for one placeholder.
enum Part<'h, 's> {
    Text(&'h str),
    /// A placeholder that waits for a later stage, written again as 11ty does.
    Key(String),
    Code {
        spec: &'s Spec,
        file: bool,
        buckets: &'h str,
        code: String,
    },
}

/// Who adds code to a bundle: 11ty may keep the two apart (see [`BundleReads`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The bundle's paired tag, called by a template or from JavaScript.
    Tag,
    /// 11ty's bundle manager: `addToPage`, a selector's elements, a template's `bundle` export.
    Manager,
}

/// A bundle's lists, open to one [`Source`] that `getBundle` prints. Only
/// [`Bundles::open`] makes one, and it is the only way to add code.
struct Lists<'b> {
    bundles: &'b Bundles,
    name: &'b str,
}

impl Lists<'_> {
    /// 11ty trims on add, drops what's left empty, and de-duplicates on the trim. Blank code
    /// still makes the page's bucket, so a bundle's file then runs its transforms; no code at
    /// all (an empty string) doesn't.
    fn add(&self, url: &str, bucket: &str, code: &str) {
        if !code.is_empty() {
            self.add_all(url, buckets(bucket), &[code.trim().to_string()]);
        }
    }

    /// Adds each of `codes`, trimmed already, to each of `buckets`.
    fn add_all(&self, url: &str, buckets: Vec<String>, codes: &[String]) {
        let by = self.bundles.adder(url);
        let mut pages = self.bundles.pages.lock().unwrap();
        let page = pages.entry(url.to_string()).or_default();
        for bucket in buckets {
            let list = page.entry((self.name.to_string(), bucket)).or_default();
            list.add("", by);
            for code in codes {
                list.add(code, by);
            }
        }
    }
}

/// The code the pages being rendered have collected, by page url, then bundle and bucket.
#[derive(Debug, Default)]
pub struct Bundles {
    specs: Vec<Spec>,
    pages: Mutex<HashMap<String, Entries>>,
    /// The urls each render added to, to find what it added.
    urls: Mutex<HashMap<Render, Vec<String>>>,
    /// Where a bundle's file goes, and whether to write it (no, in a dry run).
    output: Mutex<Option<(PathBuf, bool)>>,
    written: Mutex<HashSet<PathBuf>>,
    /// The files written, relative to the output folder, with a hash of their bytes.
    files: Mutex<Vec<(PathBuf, u64)>>,
}

fn page_url(page: &Option<Value>) -> Result<String, String> {
    match page.as_ref().map(|p| p.get("url")) {
        Some(Value::String(s)) => Ok(s.to_string()),
        _ => Ok(String::new()),
    }
}

fn bucket(args: &[Value], kwargs_empty: bool, what: &str) -> Result<String, String> {
    if !kwargs_empty || args.len() > 1 {
        return Err(format!(
            "{}`{what}` takes only a bucket name here; Brrrty doesn't support more yet",
            brrrty_js::REFUSAL_PREFIX
        ));
    }
    match args.first() {
        None | Some(Value::Undefined) | Some(Value::Null) => Ok("default".to_string()),
        Some(Value::String(s)) => Ok(s.to_string()),
        Some(_) => Err(format!("`{what}`'s bucket must be a string")),
    }
}

/// A bucket argument as 11ty reads it (`normalizeBuckets`): `split(",")`, nothing trimmed or dropped.
fn buckets(arg: &str) -> Vec<String> {
    arg.split(',').map(str::to_string).collect()
}

/// What 11ty's `pruneEmptyBundles` does to a page once any bundle is added: a posthtml pass
/// (the html transformer) on `.html` output only. It re-serializes the whole page (`<br/>` is
/// `<br>`, `disabled` is `disabled=""`), drops an empty `<style>`, a `<script>` with no text
/// and a blank `src`, and a `<link rel="stylesheet">` with a blank or missing `href`. An
/// element with `eleventy:keep` stays, minus that attribute. Matching is exact and case
/// sensitive, as posthtml-match-helper's is.
pub fn prune_empty(html: String, output_path: &str) -> Result<String, String> {
    if output_path.rsplit('.').next() != Some("html") {
        return Ok(html);
    }
    let mut tree = posthtml::parse(&html)?;
    prune_nodes(&mut tree);
    Ok(posthtml::render(&tree, posthtml::Closing::Default))
}

fn text_of(nodes: &[Node]) -> String {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(t) => t.as_str().to_string(),
            Node::Element(e) => text_of(&e.content),
        })
        .collect()
}

fn attr<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.attrs
        .as_ref()?
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// What the html-bundle-plucker does to an element a bundle's selector matches.
enum PluckOf {
    /// `eleventy:ignore`: stays, minus the attribute, its content not looked at.
    Ignored,
    /// Text only, with no start of a `getBundle` placeholder: its text moves into the bundle and it goes.
    Moves,
    /// Anything else (no content, an element inside, a placeholder): stays.
    Stays,
}

/// The one rule for whether a matched element is plucked, shared by pages and feed entries.
fn pluck_of(e: &Element) -> PluckOf {
    if attr(e, "eleventy:ignore").is_some() {
        PluckOf::Ignored
    } else if !e.content.is_empty()
        && e.content.iter().all(|c| matches!(c, Node::Text(_)))
        && !e
            .content
            .iter()
            .any(|c| matches!(c, Node::Text(t) if t.contains(OPEN)))
    {
        PluckOf::Moves
    } else {
        PluckOf::Stays
    }
}

fn prune_nodes(nodes: &mut Vec<Node>) {
    nodes.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        let matched = match e.tag.as_str() {
            "style" | "script" => true,
            "link" => attr(e, "rel") == Some("stylesheet"),
            _ => false,
        };
        if matched {
            if attr(e, "eleventy:keep").is_some() {
                if let Some(a) = &mut e.attrs {
                    a.retain(|(k, _)| k != "eleventy:keep");
                }
            } else if e.tag == "link" {
                if attr(e, "href")
                    .unwrap_or("")
                    .trim_matches(js_space)
                    .is_empty()
                {
                    return false;
                }
            } else if text_of(&e.content).is_empty()
                && (e.tag == "style"
                    || attr(e, "src")
                        .unwrap_or("")
                        .trim_matches(js_space)
                        .is_empty())
            {
                return false;
            }
        }
        prune_nodes(&mut e.content);
        true
    });
}

/// The text `getBundle` (`file`: `getBundleFileUrl`) prints until the code goes in.
fn asset_key(kind: &str, name: &str, buckets: &str) -> String {
    // 11ty's `getAssetKey` writes `bucket || "default"`: an empty name reads `default`.
    let buckets = if buckets.is_empty() {
        "default"
    } else {
        buckets
    };
    format!("{OPEN}{kind}:{name}:{buckets}:{CLOSE}")
}

/// One placeholder found in a page.
#[derive(Debug, Clone, Copy)]
struct Placeholder<'h> {
    /// `get` or `file`; 11ty prints nothing for any other.
    kind: &'h str,
    name: &'h str,
    buckets: &'h str,
}

/// The first placeholder in `html`, with where it starts and ends.
fn next_placeholder(html: &str) -> Option<(usize, usize, Placeholder<'_>)> {
    let mut from = 0;
    while let Some(start) = html[from..].find(OPEN).map(|i| from + i) {
        let mut parts = html[start + OPEN.len()..].splitn(4, ':');
        if let (Some(kind), Some(name), Some(buckets), Some(tail)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && tail.starts_with(CLOSE)
        {
            let end = html.len() - tail.len() + CLOSE.len();
            let found = Placeholder {
                kind,
                name,
                buckets,
            };
            return Some((start, end, found));
        }
        from = start + 1;
    }
    None
}

/// Each placeholder in `html`, in order.
fn placeholders(mut html: &str) -> impl Iterator<Item = Placeholder<'_>> {
    std::iter::from_fn(move || {
        let (_, end, found) = next_placeholder(html)?;
        html = &html[end..];
        Some(found)
    })
}

/// 11ty's `hoistBucket`: a non-default bucket printed 2+ times on a page (or once, and also
/// written to a file) moves its code into `default` (after what `default` holds,
/// de-duplicated) and is deleted. A multi-bucket argument (`"a,b"`) names no bucket, so it
/// hoists nothing. A bundle added with `hoist: false` hoists nothing.
fn hoist(specs: &[Spec], entries: &mut Entries, html: &str) {
    type Count<'a> = ((&'a str, &'a str), (usize, usize));
    let mut counts: Vec<Count> = Vec::new();
    for p in placeholders(html) {
        let (kind, b, file) = (p.name, p.buckets, p.kind == "file");
        if !file && p.kind != "get" {
            continue;
        }
        let slot = match counts.iter_mut().find(|(k, _)| *k == (kind, b)) {
            Some((_, n)) => n,
            None => {
                counts.push(((kind, b), (0, 0)));
                &mut counts.last_mut().unwrap().1
            }
        };
        if file {
            slot.1 += 1;
        } else {
            slot.0 += 1;
        }
    }
    for ((kind, b), (gets, files)) in counts {
        if !(gets > 1 || (gets == 1 && files > 0)) || b == "default" {
            continue;
        }
        if specs.iter().any(|s| s.name == kind && !s.hoist) {
            continue;
        }
        let Some(moved) = entries.remove(&(kind.to_string(), b.to_string())) else {
            continue;
        };
        entries
            .entry((kind.to_string(), "default".to_string()))
            .or_default()
            .merge(moved);
    }
}

/// `code` after the bundle's `transforms`, for the page or for a file.
fn transformed(
    spec: &Spec,
    page: &Value,
    file: bool,
    buckets_arg: &str,
    code: String,
) -> Result<BundleCode, String> {
    let Some(transform) = &spec.transform else {
        return Ok(BundleCode::Value(Value::String(code.into())));
    };
    let buckets = if file {
        Value::Array(Arc::new(
            buckets(buckets_arg)
                .into_iter()
                .map(|b| Value::String(b.into()))
                .collect(),
        ))
    } else {
        Value::String(buckets_arg.into())
    };
    (transform.0)(&code, page, buckets)
}

/// 11ty joins the code into the page, so `null` and `undefined` print nothing.
fn page_text(code: BundleCode) -> String {
    match code {
        BundleCode::Bytes { string, .. } => string,
        BundleCode::Value(Value::Undefined | Value::Null) => String::new(),
        BundleCode::Value(v) => v.to_js_string(),
    }
}

/// What a bundle's file holds, and what its name is the hash of.
struct FileCode {
    bytes: Vec<u8>,
    /// The string that is hashed, where it isn't the bytes.
    hashed: Option<String>,
}

impl FileCode {
    /// `None`: 11ty writes no file for a falsy value. Empty bytes are truthy.
    fn new(spec: &Spec, code: BundleCode) -> Result<Option<FileCode>, String> {
        match code {
            BundleCode::Bytes {
                string,
                bytes,
                buffer,
            } => Ok(Some(FileCode {
                bytes,
                hashed: (!buffer).then_some(string),
            })),
            BundleCode::Value(v) if !v.js_truthy() => Ok(None),
            BundleCode::Value(Value::String(s)) => Ok(Some(FileCode {
                bytes: s.as_bytes().to_vec(),
                hashed: None,
            })),
            BundleCode::Value(v) => Err(format!(
                "the `{}` bundle's `transforms` gave {} for a file, not text, and 11ty can't write that",
                spec.name,
                v.to_js_string()
            )),
        }
    }

    /// The first 10 characters of the base64url SHA-256.
    fn hash(&self) -> String {
        let hashed = self
            .hashed
            .as_ref()
            .map_or(&self.bytes[..], |s| s.as_bytes());
        base64url_prefix(&Sha256::digest(hashed), 10)
    }
}

/// The first `len` characters of the base64url of `bytes`, as `eleventy-utils`'s `createHash`
/// writes it.
fn base64url_prefix(bytes: &[u8], len: usize) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out.truncate(len);
    out
}

thread_local! {
    static ADDING: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
    static RENDER: std::cell::Cell<Option<Render>> = const { std::cell::Cell::new(None) };
}

/// While it lives, what this thread adds to the bundles is the render's: see [`Bundles::start`].
pub struct Rendering(Option<Render>);

impl Drop for Rendering {
    fn drop(&mut self) {
        RENDER.set(self.0);
    }
}

/// While a page's transforms run on this thread, `addToPage` adds to that page (a feed's entry
/// runs them inside the feed's own render): see [`adding_to`].
pub struct AddingTo(Option<Value>);

/// `url`: the `page.url` of the page whose transforms are about to run.
pub fn adding_to(url: Value) -> AddingTo {
    AddingTo(ADDING.with(|a| a.borrow_mut().replace(url)))
}

impl Drop for AddingTo {
    fn drop(&mut self) {
        let before = self.0.take();
        ADDING.with(|a| *a.borrow_mut() = before);
    }
}

/// `Ok` when `url` is the page being rendered: pages render in parallel, so code for another one
/// could arrive after it is written. `what` is the call, for the refusal.
fn on_current_page(what: &str, url: &str) -> Result<(), String> {
    let current = ADDING
        .with(|a| a.borrow().clone())
        .or_else(|| brrrty_js::functions::own_page().map(|(page, _)| page.get("url")));
    if matches!(&current, Some(Value::String(c)) if **c == *url) {
        return Ok(());
    }
    let during = if let Some(Value::String(c)) = &current {
        format!("while it renders `{c}`")
    } else {
        "outside any page's render".to_string()
    };
    Err(format!(
        "calls `{what}` for `{url}` {during}: Brrrty renders pages in parallel, so it can only add to the bundle of the page being rendered"
    ))
}

impl Bundles {
    pub fn new(bundles: &[JsBundle]) -> Arc<Bundles> {
        Arc::new(Bundles {
            specs: bundles
                .iter()
                .map(|b| Spec {
                    name: b.name.clone(),
                    directory: b.directory.clone(),
                    extension: b.extension.clone(),
                    hoist: b.hoist,
                    selectors: b
                        .selector
                        .as_deref()
                        .and_then(|s| parse_selector(s).ok())
                        .unwrap_or_default(),
                    swap: Swap::of(b),
                    v1: b.v1,
                    reads: b.reads,
                    transform: b.transform.clone(),
                })
                .collect(),
            ..Default::default()
        })
    }

    /// `render` starts, on this thread: what it added when it ran before is dropped.
    pub fn start(&self, render: Render) -> Rendering {
        self.drop_added(&[render]);
        Rendering(RENDER.replace(Some(render)))
    }

    /// Drop what `renders` added: they are about to run again.
    pub fn drop_added(&self, renders: &[Render]) {
        for by in renders {
            let urls = self.urls.lock().unwrap().remove(by).unwrap_or_default();
            let mut pages = self.pages.lock().unwrap();
            for url in urls {
                let entries: Entries = pages
                    .remove(&url)
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, b)| Some((k, b.without(*by)?)))
                    .collect();
                if !entries.is_empty() {
                    pages.insert(url, entries);
                }
            }
        }
    }

    /// Who adds to the page at `url` now: the render on this thread, if one is.
    fn adder(&self, url: &str) -> Option<Render> {
        let by = RENDER.get()?;
        let mut urls = self.urls.lock().unwrap();
        let urls = urls.entry(by).or_default();
        if !urls.iter().any(|u| u == url) {
            urls.push(url.to_string());
        }
        Some(by)
    }

    /// What `render` added.
    pub fn added(&self, render: Render) -> Added {
        let by = Some(render);
        let urls = self.urls.lock().unwrap().get(&render).cloned();
        let pages = self.pages.lock().unwrap();
        let mut out: Added = Vec::new();
        for url in urls.unwrap_or_default() {
            for ((name, bucket), b) in pages.get(&url).into_iter().flatten() {
                if b.made.contains(&by) {
                    let codes = b.codes.iter().filter(|(_, a)| a.contains(&by));
                    let codes = codes.map(|(c, _)| c.clone()).collect();
                    out.push((url.clone(), name.clone(), bucket.clone(), codes));
                }
            }
        }
        out.sort();
        out
    }

    /// Whether 11ty's pruning of empty tags runs: it needs a bundle manager, and bundle 1.x never
    /// registers one (`getBundleManagers()` stays empty).
    pub fn prunes(&self) -> bool {
        self.specs.iter().any(|s| !s.v1)
    }

    /// [`prune_empty`] on a page already parsed, so a later plugin of 11ty's one posthtml pass
    /// can share the tree. Does nothing where 11ty's pruning doesn't run
    /// ([`prunes`](Self::prunes)): the pass may be there for another plugin.
    pub fn prune_tree(&self, tree: &mut Vec<Node>) {
        if self.prunes() {
            prune_nodes(tree);
        }
    }

    /// Where `getBundleFileUrl` files go (the output folder), and whether to write them.
    pub fn set_output(&self, dir: PathBuf, write: bool) {
        *self.output.lock().unwrap() = Some((dir, write));
    }

    /// The bundle files written so far (relative to the output folder), with a hash of each.
    pub fn files(&self) -> Vec<(PathBuf, u64)> {
        self.files.lock().unwrap().clone()
    }

    /// The names of the bundles the config added.
    pub fn names(&self) -> Vec<String> {
        self.specs.iter().map(|s| s.name.clone()).collect()
    }

    fn spec(&self, name: &str) -> Option<&Spec> {
        self.specs.iter().find(|s| s.name == name)
    }

    /// The lists of the bundle `name`, for `source` to add to. `None` when `getBundle` never
    /// prints what `source` adds (or there is no such bundle): the code is to be dropped.
    fn open(&self, name: &str, source: Source) -> Option<Lists<'_>> {
        let spec = self.spec(name)?;
        let read = match spec.reads {
            BundleReads::All => true,
            BundleReads::Tag => source == Source::Tag,
            BundleReads::Nothing => false,
        };
        read.then_some(Lists {
            bundles: self,
            name: &spec.name,
        })
    }

    /// The bundle's paired tag ran, with `code` in it.
    fn add_tag(&self, url: &str, name: &str, bucket: &str, code: &str) {
        if let Some(lists) = self.open(name, Source::Tag) {
            lists.add(url, bucket, code);
        }
    }

    /// Whether any bundle swaps later than `stage`.
    fn waits_after(&self, stage: Swap) -> bool {
        self.specs.iter().any(|s| s.swap > stage)
    }

    /// Adds the `{% name %}` paired tag of each bundle, and `getBundle`, to Nunjucks.
    pub fn register(self: &Arc<Self>, engine: &mut Engine) {
        for spec in &self.specs {
            let (me, n) = (self.clone(), spec.name.clone());
            let f: FilterFn = Arc::new(move |input, args, env| {
                let bucket = bucket(args, env.kwargs.is_empty(), &format!("{{% {n} %}}"))?;
                let url = page_url(&env.page)?;
                let code = match input {
                    Value::String(s) => s.to_string(),
                    other => other.to_js_string(),
                };
                me.add_tag(&url, &n, &bucket, &code);
                Ok(Value::String("".into()))
            });
            engine.register_shortcode(&spec.name, true, f);
        }
        for (tag, file) in [("getBundle", false), ("getBundleFileUrl", true)] {
            let me = self.clone();
            let f: FilterFn = Arc::new(move |input, args, env| {
                let Value::String(kind) = input else {
                    return Err(format!("`{tag}` needs the name of a bundle"));
                };
                let bucket = bucket(args, env.kwargs.is_empty(), tag)?;
                me.placeholder(file, kind, &bucket)
            });
            engine.register_shortcode(tag, false, f);
        }
    }

    /// Adds the same tags to Liquid, sharing the per-page store with Nunjucks.
    pub fn register_liquid(self: &Arc<Self>, engine: &mut brrrty_liquid::Engine) {
        for spec in &self.specs {
            let (me, n) = (self.clone(), spec.name.clone());
            let f: brrrty_liquid::ShortcodeFn = Arc::new(move |args, ctx| {
                let url = page_url(&ctx.page)?;
                let code = match args.first() {
                    Some(Value::String(s)) => s.to_string(),
                    Some(other) => other.to_js_string(),
                    None => String::new(),
                };
                let bucket = bucket(args.get(1..).unwrap_or(&[]), true, &format!("{{% {n} %}}"))?;
                me.add_tag(&url, &n, &bucket, &code);
                Ok(Value::String("".into()))
            });
            engine.register_shortcode(&spec.name, true, f);
        }
        for (tag, file) in [("getBundle", false), ("getBundleFileUrl", true)] {
            let me = self.clone();
            let f: brrrty_liquid::ShortcodeFn = Arc::new(move |args, _| {
                let Some(Value::String(kind)) = args.first() else {
                    return Err(format!("`{tag}` needs the name of a bundle"));
                };
                let bucket = bucket(&args[1..], true, tag)?;
                me.placeholder(file, kind, &bucket)
            });
            engine.register_shortcode(tag, false, f);
        }
    }

    /// What `eleventy-plugin-webc` does with a render's CSS and JS: `css(code, bucket, url)` and
    /// `js(code, bucket, url)`, the default bucket first, then each named one. The plugin calls
    /// `javascriptFunctions.css/js` unconditionally, so a bundle the config didn't add
    /// (`addBundle`) is an error in 11ty; here it is `Err` with the missing types, and nothing
    /// is added. This is the one place that decides the code has nowhere to go.
    pub fn add_webc(&self, url: &str, r: &brrrty_webc::Rendered) -> Result<(), Vec<&'static str>> {
        let missing: Vec<&'static str> = r
            .hoisted_types()
            .into_iter()
            .filter(|n| self.spec(n).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(missing);
        }
        for (name, default, named) in [("css", &r.css, "css"), ("js", &r.js, "js")] {
            for code in default {
                self.add_tag(url, name, "default", code);
            }
            if let Some(buckets) = r.buckets.get(named) {
                for (bucket, codes) in buckets {
                    for code in codes {
                        self.add_tag(url, name, bucket, code);
                    }
                }
            }
        }
        Ok(())
    }

    /// A bundle's paired shortcode called from JavaScript (`javascriptFunctions.css(code, bucket,
    /// url)`, how eleventy-plugin-webc hands over a render's CSS and JS): `args` are the code, the
    /// bucket (the default one when missing) and the page's URL.
    pub fn add_from_js(&self, name: &str, args: &[Value]) -> Result<(), String> {
        if self.spec(name).is_none() {
            return Err(format!(
                "`{name}` is not a bundle the config adds (`addBundle`)"
            ));
        }
        // 11ty's `CodeManager.addToPage`: an array (a webc render's CSS and JS) is a list of
        // entries, each trimmed and de-duplicated by itself.
        let codes = match args.first() {
            Some(Value::Array(entries)) => entries
                .iter()
                .map(|entry| match entry {
                    Value::String(s) => Ok(s.trim().to_string()),
                    // value-wildcard-ok: only a string has `trim`, in 11ty too.
                    _ => Err(format!(
                        "`{name}` gets an array with an entry that isn't a string; 11ty stops with `TypeError: entry.trim is not a function`"
                    )),
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(Value::String(s)) if !s.is_empty() => vec![s.trim().to_string()],
            Some(Value::String(_) | Value::Undefined | Value::Null) | None => Vec::new(),
            Some(other) => vec![other.to_js_string().trim().to_string()],
        };
        let bucket = bucket(args.get(1..2).unwrap_or(&[]), true, name)?;
        let Some(Value::String(url)) = args.get(2) else {
            return Err(format!(
                "`{name}` needs the page's URL as its third argument"
            ));
        };
        // No entries at all doesn't make the page's bucket.
        if let (false, Some(lists)) = (codes.is_empty(), self.open(name, Source::Tag)) {
            lists.add_all(url, buckets(&bucket), &codes);
        }
        Ok(())
    }

    /// [`add_from_js`](Self::add_from_js) for a `.11ty.js` template's `this.css` and the like.
    /// Only for the page being rendered, as [`add_to_page`](Self::add_to_page): 11ty's `this.page`
    /// on a paginated template stays the first page's, which may be written by now. An `Err` is the
    /// whole refusal, as the site's author reads it.
    pub fn add_from_this(&self, name: &str, args: &[Value]) -> Result<(), String> {
        if let Some(Value::String(url)) = args.get(2) {
            on_current_page(&format!("this.{name}"), url)?;
        }
        if let Some(Value::Array(_)) = args.get(1) {
            return Err(format!(
                "calls `this.{name}` with a list of buckets, which Brrrty doesn't support yet: call it once for each bucket, or join their names with commas"
            ));
        }
        self.add_from_js(name, args)
            .map_err(|why| format!("calls `this.{name}`, which Brrrty can't follow here: {why}"))
    }

    /// `getBundleManagers()[name].addToPage(url, code, bucket)` called from the site's
    /// JavaScript, or for a template's `bundle` export; the worker has already made `codes` and `buckets` lists, as 11ty's
    /// `CodeManager` does. Only for the page being rendered: pages render in parallel, so code
    /// for another one could arrive after it is written.
    pub fn add_to_page(&self, name: &str, args: &[Value]) -> Result<(), String> {
        let [url, Value::Array(codes), Value::Array(buckets)] = args else {
            return Err(format!(
                "calls `getBundleManagers().{name}.addToPage()` with arguments Brrrty can't read"
            ));
        };
        // 11ty keeps code for a URL that isn't text (`permalink: false`), and no page reads it.
        let Value::String(url) = url else {
            return Ok(());
        };
        let Some(lists) = self.open(name, Source::Manager) else {
            return Ok(());
        };
        on_current_page(&format!("getBundleManagers().{name}.addToPage()"), url)?;
        let texts = |list: &[Value]| list.iter().map(Value::to_js_string).collect::<Vec<_>>();
        lists.add_all(url, texts(buckets), &texts(codes));
        Ok(())
    }

    fn placeholder(&self, file: bool, kind: &str, bucket: &str) -> Result<Value, String> {
        let tag = if file {
            "getBundleFileUrl"
        } else {
            "getBundle"
        };
        if self.spec(kind).is_none() {
            return Err(format!(
                "{}`{tag}` asks for the bundle `{kind}`, which the config doesn't add (`addBundle`)",
                brrrty_js::REFUSAL_PREFIX
            ));
        }
        let t = if file { "file" } else { "get" };
        Ok(Value::String(asset_key(t, kind, bucket).into()))
    }

    /// Whether `html` holds a placeholder for one of the config's bundles.
    pub fn has_placeholder(&self, html: &str) -> bool {
        placeholders(html).any(|p| self.spec(p.name).is_some())
    }

    /// 11ty's first bundle stage: `html` with each placeholder swapped for what the page at
    /// `url` collected. A `delayed` bundle waits for [`finish_delayed`](Self::finish_delayed). `page` is
    /// the page's `page` data, which names that `url`.
    pub fn resolve(&self, page: &Value, html: String) -> Result<String, String> {
        self.replace(page, html, Swap::Now, false, false)
    }

    /// [`resolve`](Self::resolve) for a feed's entry: the code the post at `url` has collected
    /// goes in, hoisting included, and the post keeps it (nothing is forgotten). A placeholder
    /// for a bundle's file (`getBundleFileUrl`) writes the file for the code collected so far.
    /// `page` is the post's `page` data.
    pub fn resolve_entry(&self, page: &Value, html: String) -> Result<String, String> {
        self.replace(page, html, Swap::Now, true, false)
    }

    /// For a feed's entry or a page, the swap of only the file placeholders (`getBundleFileUrl`) in `html`,
    /// delayed bundles included. 11ty has the file's URL in place before its `<base>` callback
    /// runs, so the callback sees (and makes absolute) a real URL, not a placeholder. The file's
    /// transforms see `page` as `this.page`.
    pub fn finish_files(&self, page: &Value, html: String) -> Result<String, String> {
        self.replace(page, html, Swap::AfterTransforms, true, true)
    }

    /// The last bundle stage, after the config's own transforms: the swap for the `delayed` bundles, and the
    /// page (`page`, its data) forgets what it collected.
    pub fn finish_delayed(
        &self,
        page: &Value,
        html: String,
        entry: bool,
    ) -> Result<String, String> {
        self.replace(page, html, Swap::AfterTransforms, entry, false)
    }

    /// Moves the content of the elements a bundle's selector matches into the bundle, the way
    /// 11ty's html-bundle-plucker posthtml plugin does: an element with `eleventy:ignore` stays
    /// (minus the attribute), so does one holding a `getBundle` placeholder or no content.
    /// A feed's entry plucks too (11ty's `renderTransforms` runs the same posthtml pass): its
    /// code goes into the bundle of the post at `url`, which the post's own page then adds to.
    pub fn pluck_tree(&self, url: &str, tree: &mut Vec<Node>) {
        for spec in self.specs.iter().filter(|s| !s.selectors.is_empty()) {
            self.pluck_nodes(url, spec, tree);
        }
    }

    /// Whether any bundle moves HTML content out of the page by a selector.
    pub fn plucks_by_selector(&self) -> bool {
        self.specs.iter().any(|s| !s.selectors.is_empty())
    }

    fn pluck_nodes(&self, url: &str, spec: &Spec, nodes: &mut Vec<Node>) {
        nodes.retain_mut(|n| {
            let Node::Element(e) = n else { return true };
            if matches_selector(e, &spec.selectors) {
                match pluck_of(e) {
                    PluckOf::Ignored => {
                        if let Some(a) = &mut e.attrs {
                            a.retain(|(k, _)| k != "eleventy:ignore");
                        }
                    }
                    PluckOf::Moves => {
                        let bucket = attr(e, "eleventy:bucket").unwrap_or("default").to_string();
                        if let Some(lists) = self.open(&spec.name, Source::Manager) {
                            for c in &e.content {
                                if let Node::Text(t) = c {
                                    lists.add(url, &bucket, t);
                                }
                            }
                        }
                        return false;
                    }
                    PluckOf::Stays => {}
                }
            }
            self.pluck_nodes(url, spec, &mut e.content);
            true
        });
    }

    /// `entry`: a feed's entry works on the code the post has collected, as 11ty's does (its
    /// hoist sticks), but the post still needs that code, so nothing is forgotten.
    /// `files_only`: leave `getBundle` placeholders alone.
    fn replace(
        &self,
        page: &Value,
        html: String,
        stage: Swap,
        entry: bool,
        files_only: bool,
    ) -> Result<String, String> {
        let url = page_url(&Some(page.clone()))?;
        let parts = {
            let mut pages = self.pages.lock().unwrap();
            // What the page collected stays until the last stage while a bundle swaps later.
            let keep = entry || self.waits_after(stage);
            if !html.contains(OPEN) {
                if !keep {
                    pages.remove(&url);
                }
                return Ok(html);
            }
            let entries = pages.entry(url.clone()).or_default();
            hoist(&self.specs, entries, &html);
            let parts = self.parts(entries, &html, stage, files_only);
            if !keep {
                pages.remove(&url);
            }
            parts?
        };
        // The lock is gone: a transform runs in Node, which may add code to a page meanwhile.
        let mut out = String::with_capacity(html.len());
        for part in parts {
            match part {
                Part::Text(t) => out.push_str(t),
                Part::Key(key) => out.push_str(&key),
                Part::Code {
                    spec,
                    file,
                    buckets,
                    code,
                } => {
                    let code = transformed(spec, page, file, buckets, code)?;
                    if file {
                        if let Some(code) = FileCode::new(spec, code)? {
                            out.push_str(&self.write_file(spec, &code)?);
                        }
                    } else {
                        out.push_str(&page_text(code));
                    }
                }
            }
        }
        Ok(out)
    }

    /// `html` cut at the placeholders to swap at `stage`, each with the code `entries` holds.
    fn parts<'h, 's>(
        &'s self,
        entries: &Entries,
        html: &'h str,
        stage: Swap,
        files_only: bool,
    ) -> Result<Vec<Part<'h, 's>>, String> {
        let mut parts = Vec::new();
        let mut rest = html;
        while let Some((start, end, p)) = next_placeholder(rest) {
            parts.push(Part::Text(&rest[..start]));
            let whole = &rest[start..end];
            rest = &rest[end..];
            let (file, bs) = (p.kind == "file", p.buckets);
            // 11ty's `getManager` throws, whatever the type.
            let Some(spec) = self.spec(p.name) else {
                return Err(format!(
                    "the page has the `getBundle` placeholder `{whole}` for the bundle `{}`, which the config doesn't add (`addBundle`): 11ty fails on it too",
                    p.name
                ));
            };
            if spec.swap > stage {
                parts.push(Part::Key(asset_key(p.kind, p.name, bs)));
            } else if files_only && !file {
                parts.push(Part::Text(whole));
            } else if file && !entries.keys().any(|(name, _)| name == p.name) {
                // 11ty's `writeBundle`: nothing added to the bundle on this page, no file
                // and no transforms.
            } else if file || p.kind == "get" {
                let mut seen: Vec<&String> = Vec::new();
                for b in bs.split(',') {
                    if let Some(list) = entries.get(&(p.name.to_string(), b.to_string())) {
                        for (c, _) in &list.codes {
                            if !seen.contains(&c) {
                                seen.push(c);
                            }
                        }
                    }
                }
                let code = seen
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                parts.push(Part::Code {
                    spec,
                    file,
                    buckets: bs,
                    code,
                });
            }
        }
        parts.push(Part::Text(rest));
        Ok(parts)
    }

    /// 11ty's `BundleFileOutput.writeBundle`: the code goes to `<directory>/<hash>.<extension>`
    /// ([`FileCode::hash`]), and the URL is returned.
    fn write_file(&self, spec: &Spec, code: &FileCode) -> Result<String, String> {
        let hash = code.hash();
        // 11ty adds `.ext` unless the extension already starts with a dot.
        let ext = spec.extension.as_deref().unwrap_or(&spec.name);
        let filename = if !ext.is_empty() && !ext.starts_with('.') {
            format!("{hash}.{ext}")
        } else {
            hash
        };
        let relative = if spec.directory.is_empty() {
            filename.clone()
        } else {
            format!("{}/{filename}", spec.directory)
        };
        if let Some((dir, true)) = self.output.lock().unwrap().clone() {
            let path = dir.join(&relative);
            if self.written.lock().unwrap().insert(path.clone()) {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("cannot create the folder for a bundle file: {e}"))?;
                }
                std::fs::write(&path, &code.bytes)
                    .map_err(|e| format!("cannot write the bundle file {relative}: {e}"))?;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&code.bytes, &mut h);
                self.files
                    .lock()
                    .unwrap()
                    .push((PathBuf::from(&relative), std::hash::Hasher::finish(&h)));
            }
        }
        Ok(format!("/{relative}"))
    }
}
