//! A port of the static part of `@11ty/webc`'s `AstSerializer` (src/ast.js),
//! `AstQuery` and `ComponentManager`. Names follow the JavaScript so the two
//! can be read side by side.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component as PathPart, Path, PathBuf};
use std::rc::Rc;

use crate::assets::Collected;
use crate::dom::{self, Attr, Element, Node};
use crate::graph::DepGraph;
use crate::scoped;
use brrrty_js::Value;
use indexmap::IndexMap;

use crate::{Components, PageScope, WebcError};

/// The variables an expression reads: a JavaScript object's own keys.
type Props = IndexMap<String, Value>;

const FAKE_FS_PATH: &str = "_webc_raw_input_string";

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Where `webc:bucket` code goes when a component names none.
const DEFAULT_BUCKET: &str = "default";

/// What `@11ty/webc` returns from a render in bundler mode.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub html: String,
    pub css: Vec<String>,
    pub js: Vec<String>,
    pub buckets: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// The components the render used, the page last: the order the bundles
    /// list their code in.
    pub components: Vec<String>,
    /// The components (or the page, as `<page>`'s own path) whose `<style>`,
    /// `<script>` or stylesheet `<link>` gave the code in the bundles.
    pub asset_sources: Vec<String>,
}

impl Rendered {
    /// Whether the render hoisted any CSS or JS out of the HTML.
    pub fn has_assets(&self) -> bool {
        !self.hoisted_types().is_empty()
    }

    /// The bundle types (`css`, `js`) the render hoisted code for, in the plugin's order.
    pub fn hoisted_types(&self) -> Vec<&'static str> {
        [("css", &self.css), ("js", &self.js)]
            .into_iter()
            .filter(|(name, default)| {
                !default.is_empty() || self.buckets.get(*name).is_some_and(|b| !b.is_empty())
            })
            .map(|(name, _)| name)
            .collect()
    }
}

/// A WebC renderer: the components it knows and the project it stays in.
#[derive(Debug, Clone)]
pub struct Webc {
    components: Components,
    root: PathBuf,
}

impl Webc {
    /// `root` is the project folder: `webc:import` may not leave it.
    pub fn new(root: impl Into<PathBuf>, components: Components) -> Self {
        Webc {
            components,
            root: normalize(&root.into()),
        }
    }

    /// Render `source` as a page (it starts with a doctype or `<html>`) or
    /// as a bare component. `page_path` is where the source lives: it
    /// anchors `webc:import` and names the source in errors.
    ///
    /// The HTML leaves out the CSS and JS hoisted from `<style>`, `<script>`
    /// and `<link rel="stylesheet">` (the bundler mode
    /// `@11ty/eleventy-plugin-webc` turns on): they come back in the
    /// [`Rendered`], and the caller must place them or refuse.
    ///
    /// `page` is the page's data with the evaluator for expressions in the
    /// components; without it, an expression is refused.
    pub fn render(
        &self,
        source: &str,
        page_path: Option<&Path>,
        page: Option<PageScope<'_>>,
    ) -> Result<Rendered, WebcError> {
        self.render_page(source, page_path, page)
    }

    fn render_page(
        &self,
        source: &str,
        page_path: Option<&Path>,
        page: Option<PageScope<'_>>,
    ) -> Result<Rendered, WebcError> {
        let key = page_path.map_or_else(|| FAKE_FS_PATH.to_string(), key_of);
        let renderer = Renderer::new(self, key.clone(), page);
        let page = renderer.parse_component(&key, source);
        renderer
            .cache
            .borrow_mut()
            .insert(key.clone(), page.clone());
        renderer.check_top_level(&page)?;
        let opts = Options {
            closest_parent: key.clone(),
            authored_in: key.clone(),
            ..Options::default()
        };
        let mut out = String::new();
        renderer.compile_children(
            &page.nodes,
            &Rc::new(Slots::default()),
            &opts,
            false,
            &mut out,
        )?;
        let mut graph = DepGraph::default();
        graph.add_node(&key);
        for (user, used) in renderer.edges.borrow().iter() {
            graph.add_node(used);
            graph.add_dependency(user, used);
        }
        let order = graph.overall_order();
        let (css, js, buckets) = renderer.assets.borrow().bundle(&order);
        let asset_sources = renderer
            .assets
            .borrow()
            .sources()
            .iter()
            .filter(|c| *c != FAKE_FS_PATH)
            .cloned()
            .collect();
        Ok(Rendered {
            html: out,
            css,
            js,
            buckets,
            components: order.into_iter().filter(|c| c != FAKE_FS_PATH).collect(),
            asset_sources,
        })
    }
}

fn key_of(path: &Path) -> String {
    normalize(path).to_string_lossy().into_owned()
}

/// Resolve `.` and `..` without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            PathPart::CurDir => {}
            PathPart::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

struct Component {
    key: String,
    nodes: Vec<Rc<Node>>,
    page_mode: bool,
    ignore_root_tag: bool,
    root_mode: Option<String>,
    root_attrs: Vec<Attr>,
    /// `scopedStyleHash`: the class `<style webc:scoped>` is prefixed with.
    scoped_hash: Option<String>,
    slot_targets: HashSet<String>,
    /// The text of the first top-level `webc:setup` element.
    setup: Option<String>,
}

/// What an expression reads besides the page's data (see
/// [`crate::ExprScope`]): the `bool` is whether the page's data is visible.
struct Scope {
    local: Value,
    under: Value,
    page_data: bool,
}

impl Scope {
    /// `type` is the transform's own name to its script, under all the data.
    fn add_type_js(&mut self, page: Option<&Value>) {
        let has = |v: &Value| matches!(v, Value::Object(o) if o.contains_key("type"));
        if has(&self.under) || (self.page_data && page.is_some_and(has)) {
            return;
        }
        if let Value::Object(under) = &self.under {
            let mut under = (**under).clone();
            under.insert("type".to_string(), Value::String("js".into()));
            self.under = Value::Object(std::sync::Arc::new(under));
        }
    }
}

#[derive(Default)]
struct Slots {
    named: HashMap<String, Rc<Node>>,
    default: Vec<Rc<Node>>,
    /// Whether the host element's text is raw (`<noscript>`, `<template>`...).
    default_unescaped: bool,
}

#[derive(Clone, Default)]
struct Options {
    raw_mode: bool,
    skip_bundle: bool,
    is_slottable_content: bool,
    is_matching_slot_source: bool,
    closest_parent: String,
    host_attrs: Vec<Attr>,
    /// `inheritedBuckets`: shared between an element and everything below it
    /// (and, as in `@11ty/webc`, between its later siblings once it exists).
    inherited_buckets: Option<Rc<RefCell<Vec<String>>>>,
    /// `componentProps`: the attributes of the nearest host component.
    component_props: Rc<ComponentProps>,
    /// `hostComponentData`: the same, for attributes (`:attr`) to read.
    host_data: Option<Rc<Props>>,
    /// `injectedData`: the `webc:for` item.
    injected: Option<Rc<Props>>,
    /// `authoredInComponent` and `authoredInParentComponent`: where slotted
    /// content was written, which decides if it reads the page's data.
    authored_in: String,
    authored_in_parent: Option<String>,
    /// `renderingModeOverride = "component"`: set by `@html`.
    component_mode: bool,
}

/// `previousSiblingFlowControl` and a node's own `currentNodeMetadata`:
/// the last `webc:if`/`webc:elseif`/`webc:else` among the siblings.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Flow {
    #[default]
    None,
    If,
    ElseIf,
    Else,
}

#[derive(Clone, Copy, Default)]
struct Siblings {
    flow: Flow,
    success: bool,
}

/// What a node tells the next sibling.
#[derive(Clone, Copy, Default)]
struct Meta {
    flow: Flow,
    result: bool,
}

struct Renderer<'a> {
    webc: &'a Webc,
    cache: RefCell<HashMap<String, Rc<Component>>>,
    page_key: String,
    /// `(user, used)`: `options.components` in `@11ty/webc`, one graph for
    /// the whole render.
    edges: RefCell<Vec<(String, String)>>,
    assets: RefCell<Collected>,
    page: Option<PageScope<'a>>,
    /// The components whose `webc:setup` ran for this page.
    setups: RefCell<HashSet<String>>,
    /// The page's evaluator session, opened by its first expression.
    session: std::cell::OnceCell<Result<Box<dyn crate::Session + 'a>, String>>,
}

impl<'a> Renderer<'a> {
    fn new(webc: &'a Webc, page_key: String, page: Option<PageScope<'a>>) -> Self {
        Renderer {
            webc,
            cache: RefCell::new(HashMap::new()),
            page_key,
            edges: RefCell::new(Vec::new()),
            assets: RefCell::new(Collected::default()),
            page,
            session: std::cell::OnceCell::new(),
            setups: RefCell::new(HashSet::new()),
        }
    }

    /// `AstSerializer.getAuthoredInComponent`: the component whose markup
    /// the node was written in. Slotted content was written in the host's.
    fn authored_in_component(&self, opts: &Options) -> Option<Rc<Component>> {
        let key = if opts.is_slottable_content && !opts.authored_in.is_empty() {
            &opts.authored_in
        } else {
            &opts.closest_parent
        };
        self.cache.borrow().get(key).cloned()
    }

    /// `DataCascade.getData`: what an expression reads on top of the page's
    /// data. From the lowest priority up: the `webc:for` item, the host's
    /// attributes (`with_host`, for attributes only) and the component's
    /// props. The `bool` is whether the page's data is visible too (in the
    /// page itself, not in the components it uses); `$data` is the page's
    /// data wherever you are. The page's data is not copied here: the
    /// session already has it.
    fn local_scope(&self, opts: &Options, with_host: bool) -> Scope {
        let use_global = self
            .authored_in_component(opts)
            .is_none_or(|c| c.key == self.page_key);
        let mut under = Props::new();
        if let Some(injected) = &opts.injected {
            under.extend(injected.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let mut scope = Props::new();
        if with_host && let Some(host) = &opts.host_data {
            scope.extend(host.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        scope.extend(
            opts.component_props
                .all
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        let mut webc = Props::new();
        webc.insert(
            "helpers".to_string(),
            Value::Object(std::sync::Arc::new(Props::new())),
        );
        webc.insert(
            "attributes".to_string(),
            Value::Object(std::sync::Arc::new(opts.component_props.public())),
        );
        scope.insert("webc".to_string(), Value::Object(std::sync::Arc::new(webc)));
        Scope {
            local: Value::Object(std::sync::Arc::new(scope)),
            under: Value::Object(std::sync::Arc::new(under)),
            page_data: use_global,
        }
    }

    /// Evaluate the expression `code` of `what` (`` `@text` ``, ``the dynamic
    /// attribute `:class` ``) in `scope`. With no evaluator the construct is
    /// refused; an expression that throws is an error naming it and the file.
    fn evaluate(
        &self,
        what: &str,
        code: &str,
        opts: &Options,
        scope: &Scope,
    ) -> Result<Value, WebcError> {
        let Some(page) = self.page else {
            return Err(WebcError::NoRuntime {
                construct: what.to_string(),
                location: self.location(&opts.closest_parent),
            });
        };
        let at = || self.location(&opts.closest_parent);
        // The page's data goes over once, on the first expression.
        let session = self
            .session
            .get_or_init(|| page.evaluator.session(page.data))
            .as_ref()
            .map_err(|why| {
                WebcError::Invalid(format!(
                    "could not evaluate {what}=\"{}\"{}: {why}",
                    shown_script(code),
                    at()
                ))
            })?;
        // The component's `webc:setup` runs before its first expression on a page.
        let setup = match self.authored_in_component(opts) {
            Some(c) => match &c.setup {
                Some(script) => {
                    if self.setups.borrow_mut().insert(c.key.clone()) {
                        session
                            .setup(&c.key, &c.key, script)
                            .map_err(WebcError::Invalid)?;
                    }
                    Some(c.key.clone())
                }
                None => None,
            },
            None => None,
        };
        let expr = crate::ExprScope {
            page_data: scope.page_data,
            local: &scope.local,
            under: &scope.under,
            setup: setup.as_deref(),
        };
        session.eval(code, &expr).map_err(|why| {
            WebcError::Invalid(format!(
                "could not evaluate {what}=\"{}\"{}: {why}",
                shown_script(code),
                at()
            ))
        })
    }

    /// `evaluateAttribute`: for `@text`, `@html`, `@raw`, `webc:if`,
    /// `webc:elseif` and `webc:for`.
    fn evaluate_attribute(
        &self,
        name: &str,
        code: &str,
        opts: &Options,
    ) -> Result<Value, WebcError> {
        let scope = self.local_scope(opts, false);
        self.evaluate(&format!("`{name}`"), code, opts, &scope)
    }
}

// ---- AstQuery -------------------------------------------------------------

fn tag_name(el: &Element) -> &str {
    match el.attr("webc:is") {
        Some(is) if !is.is_empty() => is,
        // `addImpliedWebCAttributes`: such an element is a `webc:is="template"`.
        None if is_type_js(el) => "template",
        _ => &el.tag,
    }
}

/// An element whose text is a script that makes its content.
fn is_type_js(el: &Element) -> bool {
    el.attr("webc:type") == Some("js")
}

/// Whether the script `code` names `name` as a variable or as `this.<name>`. A look at the text:
/// a name in a string counts too.
fn script_names(code: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    code.match_indices(name).any(|(at, _)| {
        let before = &code[..at];
        !code[at + name.len()..].starts_with(word)
            && !before.ends_with(word)
            && (!before.ends_with('.') || before.ends_with("this.") || before.ends_with("..."))
    })
}

/// A script as a message shows it: its first line.
fn shown_script(code: &str) -> String {
    let code = code.trim();
    match code.split_once('\n') {
        Some((line, _)) => format!("{} ...", line.trim_end()),
        None => code.to_string(),
    }
}

fn is_void(tag: &str) -> bool {
    VOID_ELEMENTS.contains(&tag)
}

/// `webc:root` mode: `None`, `Some("merge")` for a bare attribute, or the
/// attribute's own value (`override`).
fn root_mode_of(el: &Element) -> Option<String> {
    match el.attr("webc:root") {
        Some("") => Some("merge".to_string()),
        Some(v) => Some(v.to_string()),
        None => None,
    }
}

fn is_link_stylesheet(tag: &str, el: &Element) -> bool {
    tag == "link" && el.attr("rel") == Some("stylesheet")
}

fn is_script(tag: &str, el: &Element) -> bool {
    tag == "script" && !el.has_attr("webc:setup")
}

/// `AstQuery.getExternalSource`.
fn asset_source<'e>(tag: &str, el: &'e Element) -> Option<&'e str> {
    let name = if is_link_stylesheet(tag, el) {
        "href"
    } else if is_script(tag, el) {
        "src"
    } else {
        return None;
    };
    el.attr(name).filter(|v| !v.is_empty())
}

/// `new URL(source)` succeeds: it starts with a scheme.
fn is_full_url(source: &str) -> bool {
    let Some((scheme, _)) = source.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_declarative_shadow_dom(el: &Element) -> bool {
    tag_name(el) == "template" && (el.has_attr("shadowroot") || el.has_attr("shadowrootmode"))
}

fn find_element<'n>(nodes: &'n [Rc<Node>], tag: &str) -> Option<&'n Element> {
    for node in nodes {
        if let Node::Element(el) = &**node {
            if tag_name(el) == tag {
                return Some(el);
            }
            if let Some(found) = find_element(&el.children, tag) {
                return Some(found);
            }
        }
    }
    None
}

fn find_all_elements<'n>(nodes: &'n [Rc<Node>], tag: &str, out: &mut Vec<&'n Element>) {
    for node in nodes {
        if let Node::Element(el) = &**node {
            if tag_name(el) == tag {
                out.push(el);
            }
            find_all_elements(&el.children, tag, out);
        }
    }
}

fn has_declarative_shadow_child(nodes: &[Rc<Node>]) -> bool {
    for node in nodes {
        if let Node::Element(el) = &**node
            && (is_declarative_shadow_dom(el) || has_declarative_shadow_child(&el.children))
        {
            return true;
        }
    }
    false
}

/// The children of `<body>` then `<head>` (in that order, as `AstQuery`).
fn top_level_nodes(nodes: &[Rc<Node>]) -> Vec<Rc<Node>> {
    let mut out = Vec::new();
    for tag in ["body", "head"] {
        if let Some(root) = find_element(nodes, tag) {
            out.extend(root.children.iter().cloned());
        }
    }
    out
}

/// `getScopedStyleHash`: the `webc:scoped` override, else a hash of the text
/// of every top level `<style webc:scoped>`.
fn scoped_style_hash(top: &[&Element]) -> Option<String> {
    let styles: Vec<&&Element> = top
        .iter()
        .filter(|e| e.has_attr("webc:scoped") && tag_name(e) == "style")
        .collect();
    if let Some(over) = styles
        .iter()
        .find_map(|e| e.attr("webc:scoped").filter(|v| !v.is_empty()))
    {
        return Some(over.to_string());
    }
    if styles.is_empty() {
        return None;
    }
    let texts: Vec<String> = styles
        .iter()
        .map(|e| {
            e.children
                .iter()
                .filter_map(|c| match &**c {
                    Node::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    Some(scoped::hash_of_all(&refs))
}

fn has_text_content(el: &Element) -> bool {
    el.children
        .iter()
        .any(|c| matches!(&**c, Node::Text(t) if !js_trim(t).is_empty()))
}

// ---- entities -------------------------------------------------------------

fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            c => out.push(c),
        }
    }
    out
}

fn escape_attribute(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            c => out.push(c),
        }
    }
    out
}

// ---- attributes (AttributeSerializer) --------------------------------------

struct FinalAttr {
    name: String,
    value: Value,
    private: bool,
}

impl FinalAttr {
    /// The one way to write an attribute into a set, as assigning to webc's
    /// attribute object: an existing key keeps its place and its privacy
    /// marker (webc defines the marker once, `Object.assign` leaves it), a
    /// new key is appended with the given privacy.
    fn assign(attrs: &mut Vec<FinalAttr>, name: String, value: Value, private: bool) {
        match attrs.iter_mut().find(|a| a.name == name) {
            Some(existing) => existing.value = value,
            None => attrs.push(FinalAttr {
                name,
                value,
                private,
            }),
        }
    }

    /// The value as the template string `${value}` makes it.
    fn text(&self) -> String {
        self.value.to_js_string()
    }
}

/// `AttributeSerializer.peekAttribute`: the attribute's name, whether it is
/// private to the component (`@prop`, `webc:*`) and whether its value is an
/// expression (`:attr`, `:@prop`).
fn peek_attribute(raw: &str) -> (&str, bool, bool) {
    if let Some(rest) = raw.strip_prefix(":@") {
        (rest, true, true)
    } else if let Some(rest) = raw.strip_prefix('@') {
        (rest, true, false)
    } else if let Some(rest) = raw.strip_prefix(':') {
        (rest, false, true)
    } else {
        (raw, raw.starts_with("webc:"), false)
    }
}

/// `mergeAttributes`: `class` and `style` merge (and move to the end).
fn merge_attributes(attrs: Vec<FinalAttr>) -> Result<Vec<FinalAttr>, WebcError> {
    let mut style: Vec<String> = Vec::new();
    let mut class: Vec<String> = Vec::new();
    let mut out: Vec<FinalAttr> = Vec::new();
    for attr in attrs {
        let target = match attr.name.as_str() {
            "style" => Some((&mut style, ';')),
            "class" => Some((&mut class, ' ')),
            _ => None,
        };
        match target {
            Some((parts, delimiter)) => {
                if matches!(attr.value, Value::Undefined | Value::Null) {
                    return Err(WebcError::Invalid(format!(
                        "could not merge the `{}` attribute: its value is {}",
                        attr.name,
                        attr.text()
                    )));
                }
                split_into(&attr.text(), delimiter, parts);
            }
            None => {
                FinalAttr::assign(&mut out, attr.name, attr.value, attr.private);
            }
        }
    }
    let mut seen = HashSet::new();
    class.retain(|c| seen.insert(c.clone()));
    for (name, parts, join) in [("style", style, "; "), ("class", class, " ")] {
        let value = parts.join(join);
        if !value.is_empty() {
            out.push(FinalAttr {
                name: name.to_string(),
                value: Value::String(value.into()),
                private: false,
            });
        }
    }
    Ok(out)
}

/// What `String.prototype.trim` removes.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

fn split_into(value: &str, delimiter: char, out: &mut Vec<String>) {
    for part in value.split(delimiter) {
        let part = js_trim(part);
        if !part.is_empty() {
            out.push(part.to_string());
        }
    }
}

/// `AttributeSerializer.getString`: private attributes stay out, so do
/// values that are falsy (other than the empty string), and an empty value
/// is a bare attribute.
fn attributes_string(attrs: &[FinalAttr]) -> String {
    let mut s = String::new();
    for a in attrs.iter().filter(|a| !a.private) {
        let empty = matches!(&a.value, Value::String(v) if v.is_empty());
        if !a.value.js_truthy() && !empty {
            continue;
        }
        s.push(' ');
        s.push_str(&a.name);
        let text = a.text();
        if !text.is_empty() {
            s.push_str("=\"");
            s.push_str(&escape_attribute(&text));
            s.push('"');
        }
    }
    s
}

/// `normalizeAttributesForData`: the attributes as the variables a component
/// reads (`my-prop` is `myProp`), each prop keeping its privacy.
#[derive(Default)]
struct ComponentProps {
    all: Props,
    /// Names (as written in `all`) of the private props. webc marks the
    /// attribute's own name, so `@my-prop`, which is read as `myProp`, is
    /// not marked.
    private: HashSet<String>,
}

impl ComponentProps {
    fn of(attrs: &[FinalAttr]) -> Self {
        let mut props = Self::default();
        for a in attrs {
            let key = camel_case(&a.name);
            if a.private && key == a.name {
                props.private.insert(key.clone());
            } else {
                props.private.remove(&key);
            }
            props.all.insert(key, a.value.clone());
        }
        props
    }

    /// `getPublicAttributesAsObject`: what `webc.attributes` holds.
    fn public(&self) -> Props {
        self.all
            .iter()
            .filter(|(k, _)| !self.private.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

fn camel_case(name: &str) -> String {
    if !name.contains('-') {
        return name.to_string();
    }
    let mut parts = name.split('-');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

// ---- the renderer -----------------------------------------------------------

/// The text of `@html`/`@text`/`@raw` on a bundled tag: a trailing child
/// with no parent, so it is escaped once more unless in raw mode.
fn push_prop_child(text: Option<String>, opts: &Options, out: &mut String) {
    if let Some(text) = text {
        if opts.raw_mode {
            out.push_str(&text);
        } else {
            out.push_str(&escape_text(&text));
        }
    }
}

impl Renderer<'_> {
    fn location(&self, key: &str) -> String {
        if key == FAKE_FS_PATH {
            String::new()
        } else {
            format!(" in {key}")
        }
    }

    fn unsupported(&self, construct: &str, key: &str) -> WebcError {
        WebcError::Unsupported {
            construct: construct.to_string(),
            location: self.location(key),
        }
    }

    /// `<template webc:type="css:scoped">` and `<script webc:type="js">` are the only `webc:type`s
    /// written: `render` runs a module, and a type on any other element transforms its text nodes.
    fn check_type(&self, el: &Element, types: &str, opts: &Options) -> Result<(), WebcError> {
        if is_type_js(el) {
            // Its other attributes would be variables of the script.
            let known = |name: &str| {
                let flow = ["webc:if", "webc:elseif", "webc:else", "webc:for"];
                flow.contains(&name) || matches!(name, "webc:type" | "webc:nokeep")
            };
            return match el.attrs.iter().find(|(name, _)| !known(name)) {
                _ if el.tag != "script" => Err(self.unsupported(
                    &format!("`webc:type=\"js\"` on a <{}>", el.tag),
                    &opts.closest_parent,
                )),
                Some((name, _)) => Err(self.unsupported(
                    &format!("`{name}` on a `<script webc:type=\"js\">`"),
                    &opts.closest_parent,
                )),
                None => Ok(()),
            };
        }
        if types != "css:scoped" || el.template.is_none() || el.has_attr("webc:raw") {
            return Err(self.unsupported(
                &format!("`webc:type=\"{types}\"` (only `<template webc:type=\"css:scoped\">` and `<script webc:type=\"js\">`)"),
                &opts.closest_parent,
            ));
        }
        Ok(())
    }

    /// The `js` transform: the script's value, as text, is the element's content, and WebC too.
    fn type_js(
        &self,
        el: &Element,
        slots: &Rc<Slots>,
        opts: &mut Options,
    ) -> Result<String, WebcError> {
        let mut code = String::new();
        for node in &el.children {
            if let Node::Text(t) = &**node {
                code.push_str(t);
            }
        }
        // An element with no text has nothing to transform.
        if code.is_empty() {
            return Ok(code);
        }
        // What `transformContent` adds to the data, over the page's.
        if let Some(name) = ["slots", "helpers", "filePath"]
            .into_iter()
            .find(|name| script_names(&code, name))
        {
            return Err(self.unsupported(
                &format!("`{name}` in a `<script webc:type=\"js\">`"),
                &opts.closest_parent,
            ));
        }
        let mut scope = self.local_scope(opts, false);
        scope.add_type_js(self.page.map(|p| p.data));
        let value = self.evaluate("`webc:type=\"js\"`", &code, opts, &scope)?;
        self.compile_string(&value.to_js_string(), el, slots, opts)
    }

    /// The `css:scoped` transform of a template's raw text. The text is
    /// `webc`'s source slice, which is what the parser read only when it has
    /// no tags, entities, CR or NUL in it: anything else is refused.
    fn type_css_scoped(&self, content: &[Rc<Node>], opts: &Options) -> Result<String, WebcError> {
        let mut text = String::new();
        for node in content {
            match &**node {
                Node::Text(t) if !t.contains(['&', '\r', '\0']) => text.push_str(t),
                _ => {
                    return Err(self.unsupported(
                        "`<template webc:type=\"css:scoped\">` with tags, entities or comments",
                        &opts.closest_parent,
                    ));
                }
            }
        }
        // The hash of the file the template was written in, as
        // `authoredInComponent`: slotted content keeps its author's.
        let authored = self.authored_in_component(opts);
        let hash = authored
            .as_ref()
            .and_then(|c| c.scoped_hash.clone())
            .ok_or_else(|| {
                WebcError::Invalid(format!(
                    "Could not find any top level <style webc:scoped> in component: {}",
                    authored.as_ref().map_or(&opts.closest_parent, |c| &c.key)
                ))
            })?;
        scoped::prefix_css(&text, &hash).map_err(|what| {
            self.unsupported(
                &format!("{what} in `<template webc:type=\"css:scoped\">`"),
                &opts.closest_parent,
            )
        })
    }

    /// `WebC.getContent` and `ComponentManager.parse`.
    fn parse_component(&self, key: &str, source: &str) -> Rc<Component> {
        let trimmed = source.trim_start();
        let page_mode = trimmed.starts_with("<!doctype")
            || trimmed.starts_with("<!DOCTYPE")
            || trimmed.starts_with("<html");
        let content = if !page_mode
            || !(source.starts_with("<!doctype ") || source.starts_with("<!DOCTYPE"))
        {
            format!("<!doctype html>{source}")
        } else {
            source.to_string()
        };
        let nodes = dom::parse(&content);

        let top = top_level_nodes(&nodes);
        let top_elements: Vec<&Element> = top
            .iter()
            .filter_map(|n| match &**n {
                Node::Element(e) => Some(e),
                _ => None,
            })
            .collect();
        let root_mode = top_elements.iter().find_map(|e| root_mode_of(e));
        let ignore_root_tag = ignore_component_parent_tag(
            &top_elements,
            root_mode.as_deref(),
            has_declarative_shadow_child(&nodes),
        );
        let scoped_hash = scoped_style_hash(&top_elements);
        let mut root_attrs: Vec<Attr> = top_elements
            .iter()
            .filter(|e| e.has_attr("webc:root"))
            .flat_map(|e| e.attrs.iter().filter(|(n, _)| n != "webc:root").cloned())
            .collect();
        if let Some(hash) = &scoped_hash {
            root_attrs.push(("class".to_string(), hash.clone()));
        }
        let setup = top
            .iter()
            .find_map(|n| match &**n {
                Node::Element(e) if e.has_attr("webc:setup") => Some(e),
                _ => None,
            })
            .map(|e| {
                e.children
                    .iter()
                    .filter_map(|c| match &**c {
                        Node::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect::<String>()
            });
        let mut slots = Vec::new();
        find_all_elements(&nodes, "slot", &mut slots);
        let slot_targets = slots
            .iter()
            .map(|s| match s.attr("name") {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => "default".to_string(),
            })
            .collect();
        Rc::new(Component {
            key: key.to_string(),
            nodes,
            page_mode,
            ignore_root_tag,
            root_mode,
            root_attrs,
            scoped_hash,
            slot_targets,
            setup,
        })
    }

    /// What `ComponentManager.parse` evaluates before any rendering.
    fn check_top_level(&self, component: &Component) -> Result<(), WebcError> {
        for node in top_level_nodes(&component.nodes) {
            if let Node::Element(el) = &*node
                && el.has_attr("webc:scoped")
                && tag_name(el) != "style"
            {
                return Err(self.unsupported("`webc:scoped` on a <link>", &component.key));
            }
        }
        Ok(())
    }

    fn component_at(&self, key: &str) -> Result<Rc<Component>, WebcError> {
        if let Some(found) = self.cache.borrow().get(key) {
            return Ok(found.clone());
        }
        let path = Path::new(key);
        let source = std::fs::read_to_string(path).map_err(|source| WebcError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let component = self.parse_component(key, &source);
        self.check_top_level(&component)?;
        self.cache
            .borrow_mut()
            .insert(key.to_string(), component.clone());
        Ok(component)
    }

    fn mode_page(&self, key: &str) -> bool {
        self.cache.borrow().get(key).is_some_and(|c| c.page_mode)
    }

    /// A component can't use itself, or one that (as far as the render has
    /// got) uses the component it is in. Slotted content is an argument, not a
    /// dependency, so it's exempt.
    fn is_circular(&self, key: &str, opts: &Options) -> bool {
        if opts.is_slottable_content {
            return false;
        }
        if opts.closest_parent == key {
            return true;
        }
        let edges = self.edges.borrow();
        let mut seen = HashSet::new();
        let mut todo = vec![opts.closest_parent.as_str()];
        while let Some(node) = todo.pop() {
            for (user, used) in edges.iter() {
                if used == node && seen.insert(user.as_str()) {
                    if user == key {
                        return true;
                    }
                    todo.push(user);
                }
            }
        }
        false
    }

    /// `getComponent`: a tag with no component, or one that would use its own
    /// definition, is a plain tag.
    fn get_component(&self, tag: &str, opts: &Options) -> Result<Option<Rc<Component>>, WebcError> {
        let Some(path) = self.webc.components.get(tag) else {
            return Ok(None);
        };
        let key = key_of(path);
        if self.is_circular(&key, opts) {
            return Ok(None);
        }
        self.component_at(&key).map(Some)
    }

    fn import_component(
        &self,
        source: &str,
        tag: &str,
        opts: &Options,
    ) -> Result<Rc<Component>, WebcError> {
        if opts.closest_parent == FAKE_FS_PATH {
            return Err(WebcError::Invalid(
                "Dynamic component import requires a filePath to be set.".to_string(),
            ));
        }
        if let Some((alias, _)) = source.split_once(':')
            && !alias.is_empty()
        {
            return Err(self.unsupported(
                &format!("aliased `webc:import=\"{source}\"` (only relative paths work)"),
                &opts.closest_parent,
            ));
        }
        let from = Path::new(&opts.closest_parent)
            .parent()
            .unwrap_or(Path::new(""));
        let mut resolved = normalize(&from.join(source));
        if !resolved.starts_with(&self.webc.root) {
            return Err(WebcError::Invalid(format!(
                "Invalid import reference (must be in the project root), received: {source}"
            )));
        }
        if resolved.extension().is_none_or(|e| e != "webc") && !tag.is_empty() {
            resolved = resolved.join(format!("{tag}.webc"));
        }
        self.component_at(&key_of(&resolved))
    }

    fn compile_children(
        &self,
        nodes: &[Rc<Node>],
        slots: &Rc<Slots>,
        opts: &Options,
        unescaped: bool,
        out: &mut String,
    ) -> Result<(), WebcError> {
        // `getChildContent`: flow control carries from one sibling to the next.
        let mut previous = Siblings::default();
        for node in nodes {
            let meta = self.compile_node(node, slots, opts, unescaped, previous, out)?;
            previous.flow = meta.flow;
            previous.success = previous.success || meta.result;
        }
        Ok(())
    }

    fn compile_node(
        &self,
        node: &Rc<Node>,
        slots: &Rc<Slots>,
        opts: &Options,
        parent_unescaped: bool,
        previous: Siblings,
        out: &mut String,
    ) -> Result<Meta, WebcError> {
        // Text and comments don't end an `webc:if` chain.
        let passthrough = Meta {
            flow: previous.flow,
            result: previous.success,
        };
        let mut meta = Meta::default();
        match &**node {
            Node::Text(text) => {
                if previous.flow != Flow::None && js_trim(text).is_empty() {
                    meta = passthrough;
                }
                if opts.raw_mode || parent_unescaped {
                    out.push_str(text);
                } else {
                    out.push_str(&escape_text(text));
                }
            }
            Node::Comment(data) => {
                if previous.flow != Flow::None {
                    meta = passthrough;
                }
                // Three dashes (or more) make a server-only comment.
                if !(data.starts_with('-') && data.ends_with('-')) {
                    out.push_str("<!--");
                    out.push_str(data);
                    out.push_str("-->");
                }
            }
            Node::Doctype(name) => {
                if self.page_mode(opts) {
                    out.push_str(&format!("<!doctype {name}>\n"));
                }
            }
            Node::Element(el) => {
                meta = self.compile_element(el, slots, opts.clone(), previous, false, out)?;
            }
        }
        Ok(meta)
    }

    /// The rendering mode of the component the node is in: a page keeps its
    /// doctype and `<html>`.
    fn page_mode(&self, opts: &Options) -> bool {
        !opts.component_mode && self.mode_page(&opts.closest_parent)
    }

    fn is_bundled_tag(&self, el: &Element, tag: &str, opts: &Options) -> bool {
        !opts.skip_bundle && (tag == "style" || is_script(tag, el) || is_link_stylesheet(tag, el))
    }

    fn is_tag_ignored(
        &self,
        el: &Element,
        component: Option<&Rc<Component>>,
        page_mode: bool,
        opts: &Options,
    ) -> Result<bool, WebcError> {
        let tag = tag_name(el);
        if el.has_attr("webc:keep") {
            return Ok(false);
        }
        if el.has_attr("webc:nokeep") {
            return Ok(true);
        }
        if root_mode_of(el).as_deref() == Some("merge") {
            return Ok(true);
        }
        let bundled = self.is_bundled_tag(el, tag, opts);
        if !bundled && (el.has_attr("@html") || el.has_attr("@text")) {
            return Ok(false);
        }
        if bundled || el.has_attr("webc:type") {
            return Ok(true);
        }
        let found;
        let component = match component {
            Some(c) => Some(c),
            None => {
                found = self.get_component(tag, opts)?;
                found.as_ref()
            }
        };
        if let Some(component) = component {
            if is_void(tag) && component.root_mode.as_deref() != Some("merge") {
                return Ok(true);
            }
            if component.ignore_root_tag {
                return Ok(true);
            }
        }
        if !page_mode && matches!(tag, "head" | "body" | "html") {
            return Ok(true);
        }
        Ok(tag == "slot")
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_element(
        &self,
        el: &Element,
        slots: &Rc<Slots>,
        mut opts: Options,
        previous: Siblings,
        looping: bool,
        out: &mut String,
    ) -> Result<Meta, WebcError> {
        if el.has_attr("webc:ignore") || el.has_attr("webc:setup") {
            return Ok(Meta::default());
        }
        if el.has_attr("webc:for") && !looping {
            self.loop_content(el, slots, &opts, out)?;
            return Ok(Meta::default());
        }
        if let Some(types) = el.attr("webc:type") {
            self.check_type(el, types, &opts)?;
        }
        if el.has_attr("webc:scoped")
            && (tag_name(el) != "style" || el.has_attr("webc:keep") || el.has_attr("webc:nobundle"))
        {
            return Err(self.unsupported(
                "`webc:scoped` outside a bundled <style>",
                &opts.closest_parent,
            ));
        }
        if el.has_attr("webc:raw") {
            opts.raw_mode = true;
            if el.template.is_some() {
                return Err(self.unsupported("`<template webc:raw>`", &opts.closest_parent));
            }
        }
        if is_declarative_shadow_dom(el) || el.has_attr("webc:nobundle") {
            opts.skip_bundle = true;
        }

        let tag = tag_name(el);
        let page_mode = self.page_mode(&opts);
        let mut component = None;
        if root_mode_of(el).is_none() {
            component = match el.attr("webc:import") {
                Some(src) if !src.is_empty() => Some(self.import_component(src, tag, &opts)?),
                _ => self.get_component(tag, &opts)?,
            };
        }

        let (meta, skip) = self.run_flow_control(el, &opts, previous)?;
        if skip {
            return Ok(meta);
        }
        if is_type_js(el) {
            // Its own tag is never written (the implied `webc:nokeep`).
            out.push_str(&self.type_js(el, slots, &mut opts)?);
            return Ok(meta);
        }

        if !opts.raw_mode
            && let Some(source) = el.attr("slot").filter(|s| !s.is_empty())
            && opts.is_slottable_content
            && let Some(parent) = self.cache.borrow().get(&opts.closest_parent)
            && parent.slot_targets.contains(source)
        {
            opts.is_matching_slot_source = true;
        }

        let attrs = self.render_start_tag(el, tag, component.as_ref(), page_mode, &opts, out)?;
        let bucket = attrs
            .iter()
            .find(|a| a.name == "webc:bucket")
            .map(FinalAttr::text)
            .filter(|b| !b.is_empty());
        self.add_to_inherited_buckets(bucket.as_deref(), el, tag, &mut opts);
        if component.is_some() {
            opts.component_props = Rc::new(ComponentProps::of(&attrs));
        }

        // `@html` and `@text` are the default slot of a host component, and
        // the content of any other element.
        let mut definition_has_content: Option<bool> = None;
        let mut default_from_prop = None;
        let mut asset_prop = None;
        if let Some(text) = self.prop_content(el, slots, &mut opts)? {
            if !opts.raw_mode && component.is_some() {
                default_from_prop = Some(text);
            } else if self.asset_type(tag, el, &opts).is_some() {
                // webc makes the prop one more child of the tag, after the
                // real ones, whatever `webc:keep` or `webc:raw` say.
                asset_prop = Some(text);
            } else {
                definition_has_content = Some(!js_trim(&text).is_empty());
                out.push_str(&text);
            }
        }

        if !opts.raw_mode
            && let Some(component) = &component
        {
            let edge = (opts.closest_parent.clone(), component.key.clone());
            if !self.edges.borrow().contains(&edge) {
                self.edges.borrow_mut().push(edge);
            }
            opts.closest_parent = component.key.clone();
            opts.host_attrs = el.attrs.clone();
            opts.host_data = Some(Rc::new(
                attrs
                    .iter()
                    .map(|a| (a.name.clone(), a.value.clone()))
                    .collect(),
            ));
            let component_slots = Rc::new(slotted_content(el, default_from_prop));
            opts.is_slottable_content = false;
            opts.authored_in_parent = Some(opts.authored_in.clone());
            let mut shadow = String::new();
            self.compile_children(
                &component.nodes,
                &component_slots,
                &opts,
                false,
                &mut shadow,
            )?;
            definition_has_content = Some(!js_trim(&shadow).is_empty());
            out.push_str(&shadow);
        }

        if definition_has_content != Some(true) {
            if !opts.raw_mode && tag == "slot" {
                opts.is_slottable_content = true;
                self.slot_content(el, slots, &mut opts, out)?;
            } else if let Some(content) = &el.template {
                if el.has_attr("webc:type") {
                    out.push_str(&self.type_css_scoped(content, &opts)?);
                } else {
                    self.compile_children(content, slots, &opts, true, out)?;
                }
            } else if !el.children.is_empty()
                || asset_source(tag, el).is_some()
                || asset_prop.is_some()
            {
                if definition_has_content == Some(false) {
                    opts.is_slottable_content = true;
                }
                let unescaped = unescaped_parent(tag);
                match self.asset_type(tag, el, &opts) {
                    Some(kind) if !opts.raw_mode && !el.has_attr("webc:keep") => {
                        self.bundle_asset(kind, tag, el, slots, &opts, &attrs, asset_prop)?;
                    }
                    _ => {
                        self.compile_children(&el.children, slots, &opts, unescaped, out)?;
                        push_prop_child(asset_prop, &opts, out);
                    }
                }
            }
        }

        // End tag.
        if !is_void(tag)
            && ((opts.raw_mode && !el.has_attr("webc:nokeep"))
                || !self.is_tag_ignored(el, component.as_ref(), page_mode, &opts)?)
        {
            out.push_str(&format!("</{tag}>"));
        }
        if page_mode && tag == "body" {
            out.push('\n');
        }
        Ok(meta)
    }

    /// `runFlowControl`: `webc:if`, `webc:elseif` and `webc:else`. Returns
    /// what the node tells its next sibling, and whether it renders nothing.
    fn run_flow_control(
        &self,
        el: &Element,
        opts: &Options,
        previous: Siblings,
    ) -> Result<(Meta, bool), WebcError> {
        let (flow, code) = if let Some(code) = el.attr("webc:if") {
            (Flow::If, code)
        } else if let Some(code) = el.attr("webc:elseif") {
            (Flow::ElseIf, code)
        } else if el.has_attr("webc:else") {
            (Flow::Else, "")
        } else {
            return Ok((Meta::default(), false));
        };
        if flow != Flow::If && !matches!(previous.flow, Flow::If | Flow::ElseIf) {
            let name = if flow == Flow::Else {
                "webc:else"
            } else {
                "webc:elseif"
            };
            return Err(WebcError::Invalid(format!(
                "{name} expected an webc:if or webc:elseif on the previous sibling!{}",
                self.location(&opts.closest_parent)
            )));
        }
        let mut meta = Meta {
            flow,
            result: false,
        };
        if flow == Flow::If || (flow == Flow::ElseIf && !previous.success) {
            let name = if flow == Flow::If {
                "webc:if"
            } else {
                "webc:elseif"
            };
            // An attribute with no value is false.
            let value = !code.is_empty() && self.evaluate_attribute(name, code, opts)?.js_truthy();
            meta.result = value;
            return Ok((meta, !value));
        }
        Ok((meta, previous.success))
    }

    /// `getLoopContent`: `webc:for="item of items"`, `"(item, i) of items"`
    /// and `"(key, value, i) in object"`. The element renders once per item
    /// and the results join with a newline.
    fn loop_content(
        &self,
        el: &Element,
        slots: &Rc<Slots>,
        opts: &Options,
        out: &mut String,
    ) -> Result<(), WebcError> {
        let attr = el.attr("webc:for").unwrap_or_default();
        if attr.is_empty() {
            return Ok(());
        }
        let (object, keys, content) = parse_loop(attr).ok_or_else(|| {
            WebcError::Invalid(format!(
                "Invalid webc:for attribute value: {attr}{}",
                self.location(&opts.closest_parent)
            ))
        })?;
        let looped = self.evaluate_attribute("webc:for", &content, opts)?;
        if !looped.js_truthy() {
            return Ok(());
        }
        let mut items: Vec<Props> = Vec::new();
        let set = |p: &mut Props, name: Option<&String>, v: Value| {
            if let Some(name) = name {
                p.insert(name.clone(), v);
            }
        };
        if object {
            let entries: Vec<(String, Value)> = match &looped {
                Value::Object(o) => Value::js_entries(o)
                    .into_iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i.to_string(), v.clone()))
                    .collect(),
                // `for (k in "ab")` walks the string's indexes.
                // JS strings are UTF-16: one item per code unit, a lone
                // surrogate half written as U+FFFD the way Node does.
                Value::String(text) => text
                    .encode_utf16()
                    .enumerate()
                    .map(|(i, u)| {
                        let unit = String::from_utf16_lossy(&[u]);
                        (i.to_string(), Value::String(unit.into()))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for (i, (key, value)) in entries.into_iter().enumerate() {
                let mut p = Props::new();
                set(&mut p, keys.0.as_ref(), Value::String(key.into()));
                set(&mut p, keys.1.as_ref(), value);
                set(&mut p, keys.2.as_ref(), Value::Number(i as f64));
                items.push(p);
            }
        } else {
            let Value::Array(array) = &looped else {
                return Err(WebcError::Invalid(format!(
                    "could not loop over `webc:for=\"{attr}\"`{}: `{content}` is not an array",
                    self.location(&opts.closest_parent)
                )));
            };
            for (i, value) in array.iter().enumerate() {
                let mut p = Props::new();
                set(&mut p, keys.0.as_ref(), value.clone());
                set(&mut p, keys.1.as_ref(), Value::Number(i as f64));
                items.push(p);
            }
        }
        let mut pieces = Vec::new();
        for item in items {
            let mut inner = opts.clone();
            inner.injected = Some(Rc::new(item));
            let mut html = String::new();
            self.compile_element(el, slots, inner, Siblings::default(), true, &mut html)?;
            if !html.is_empty() {
                pieces.push(html);
            }
        }
        out.push_str(&pieces.join("\n"));
        Ok(())
    }

    /// `getPropContentAst`: the text `@text`, `@html` or `@raw` gives, or
    /// `None` when the element has none of them (or they are empty).
    fn prop_content(
        &self,
        el: &Element,
        slots: &Rc<Slots>,
        opts: &mut Options,
    ) -> Result<Option<String>, WebcError> {
        let get = |name: &str| el.attr(name).filter(|v| !v.is_empty());
        let (html, text, raw) = (get("@html"), get("@text"), get("@raw"));
        if [html, text, raw].iter().flatten().count() > 1 {
            let show = |name: &str, v: Option<&str>| {
                v.map(|v| format!("{name}=\"{v}\""))
                    .unwrap_or_else(|| name.to_string())
            };
            return Err(WebcError::Invalid(format!(
                "Node {} cannot have more than one of: {}, {}, or {}. Pick one!{}",
                tag_name(el),
                show("@html", html),
                show("@text", text),
                show("@raw", raw),
                self.location(&opts.closest_parent)
            )));
        }
        let Some((name, code)) = html
            .map(|c| ("@html", c))
            .or(text.map(|c| ("@text", c)))
            .or(raw.map(|c| ("@raw", c)))
        else {
            return Ok(None);
        };
        let value = self.evaluate_attribute(name, code, opts)?;
        let content = if value.js_truthy() {
            value.to_js_string()
        } else {
            String::new()
        };
        Ok(Some(match name {
            "@html" => self.compile_string(&content, el, slots, opts)?,
            "@text" => escape_text(&content),
            _ => content,
        }))
    }

    /// `compileString`: `@html`'s result is WebC too.
    fn compile_string(
        &self,
        content: &str,
        el: &Element,
        slots: &Rc<Slots>,
        opts: &mut Options,
    ) -> Result<String, WebcError> {
        if el.has_attr("webc:raw") || !content.contains('<') {
            return Ok(content.to_string());
        }
        let parsed = self.parse_component(&opts.closest_parent, content);
        opts.component_mode = true;
        opts.raw_mode = false;
        let mut out = String::new();
        self.compile_children(&parsed.nodes, slots, opts, false, &mut out)?;
        Ok(out)
    }

    fn render_start_tag(
        &self,
        el: &Element,
        tag: &str,
        component: Option<&Rc<Component>>,
        page_mode: bool,
        opts: &Options,
        out: &mut String,
    ) -> Result<Vec<FinalAttr>, WebcError> {
        // parse5 doesn't keep the whitespace around <html>, <head> and after </body>.
        if page_mode && tag == "head" {
            out.push('\n');
        }
        let mut attrs = el.attrs.clone();
        // A page's own `webc:root` attributes land on every element it authors.
        let page;
        let source = match component {
            Some(c) => Some(c),
            None if opts.closest_parent == self.page_key => {
                page = self.cache.borrow().get(&self.page_key).cloned();
                page.as_ref()
            }
            None => None,
        };
        if let Some(c) = source {
            attrs.extend(c.root_attrs.iter().cloned());
        }
        let parent = self.cache.borrow().get(&opts.closest_parent).cloned();
        if parent.as_ref().is_some_and(|p| p.ignore_root_tag)
            && root_mode_of(el).as_deref() == Some("override")
        {
            // `renderStartTag` gives the override root the scoped class
            // before the host's attributes are merged in.
            if let Some(hash) = parent.as_ref().and_then(|p| p.scoped_hash.clone()) {
                attrs.push(("class".to_string(), hash));
            }
            attrs.extend(opts.host_attrs.iter().cloned());
        }
        let shown = (opts.raw_mode && !el.has_attr("webc:nokeep"))
            || !self.is_tag_ignored(el, component, page_mode, opts)?;
        // `evaluateAttributesArray`: `:attr` and `:@prop` are expressions.
        let mut scope = None;
        let mut evaluated = Vec::new();
        for (raw, value) in &attrs {
            let (name, private, script) = peek_attribute(raw);
            let value = if script {
                let scope = scope.get_or_insert_with(|| self.local_scope(opts, true));
                self.evaluate(
                    &format!("the dynamic attribute `{raw}`"),
                    value,
                    opts,
                    scope,
                )?
            } else {
                Value::String(value.as_str().into())
            };
            evaluated.push(FinalAttr {
                name: name.to_string(),
                value,
                private,
            });
        }
        let mut merged = merge_attributes(evaluated)?;
        // `@attributes` (bare, it is `@attributes="webc.attributes"`): an
        // object whose keys are assigned over the attributes (a key like
        // `@x` is written as is: webc filters nothing by name here).
        if let Some(code) = el.attr("@attributes") {
            let code = if code.is_empty() {
                "webc.attributes"
            } else {
                code
            };
            let extra = self.evaluate_attribute("@attributes", code, opts)?;
            match extra {
                Value::Object(map) => {
                    for (name, value) in map.iter() {
                        FinalAttr::assign(&mut merged, name.clone(), value.clone(), false);
                    }
                }
                Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) => {}
                Value::String(_)
                | Value::Array(_)
                | Value::Date(_)
                | Value::Map(_)
                | Value::Function(_)
                | Value::Url(_)
                | Value::Printable(_)
                | Value::Refused(_) => {
                    return Err(WebcError::Invalid(format!(
                        "`@attributes=\"{code}\"` must be an object of attributes{}",
                        self.location(&opts.closest_parent)
                    )));
                }
            }
        }
        if opts.is_matching_slot_source {
            merged.retain(|a| a.name != "slot");
        }
        if shown {
            out.push_str(&format!("<{tag}{}>", attributes_string(&merged)));
        }
        Ok(merged)
    }

    /// `addToInheritedBuckets`.
    fn add_to_inherited_buckets(
        &self,
        bucket: Option<&str>,
        el: &Element,
        tag: &str,
        opts: &mut Options,
    ) {
        let Some(bucket) = bucket else { return };
        let inherited = opts
            .inherited_buckets
            .get_or_insert_with(|| Rc::new(RefCell::new(vec![DEFAULT_BUCKET.to_string()])))
            .clone();
        let mut buckets = inherited.borrow_mut();
        if buckets.last().map(String::as_str) != Some(bucket) && !self.is_bundled_tag(el, tag, opts)
        {
            buckets.push(bucket.to_string());
        }
    }

    /// `getAggregateAssetKey`: "css" or "js" when the bundler takes the tag.
    fn asset_type(&self, tag: &str, el: &Element, opts: &Options) -> Option<&'static str> {
        if opts.skip_bundle {
            return None;
        }
        if tag == "style" || is_link_stylesheet(tag, el) {
            Some("css")
        } else if is_script(tag, el) {
            Some("js")
        } else {
            None
        }
    }

    /// The `getExternalSource` code, or the tag's own text, saved in the
    /// buckets of the component it is written in.
    #[allow(clippy::too_many_arguments)]
    fn bundle_asset(
        &self,
        kind: &str,
        tag: &str,
        el: &Element,
        slots: &Rc<Slots>,
        opts: &Options,
        attrs: &[FinalAttr],
        prop_content: Option<String>,
    ) -> Result<(), WebcError> {
        // An external `src` makes webc ignore every child, the prop included.
        let content = match asset_source(tag, el) {
            Some(source) => self.read_asset(source, &opts.closest_parent)?,
            None => {
                let mut text = String::new();
                self.compile_children(&el.children, slots, opts, true, &mut text)?;
                push_prop_child(prop_content, opts, &mut text);
                text
            }
        };
        let content = if el.has_attr("webc:scoped") && kind == "css" {
            let hash = self
                .cache
                .borrow()
                .get(&opts.closest_parent)
                .and_then(|c| c.scoped_hash.clone())
                .ok_or_else(|| {
                    WebcError::Invalid(format!(
                        "Could not find any top level <style webc:scoped> in component: {}",
                        opts.closest_parent
                    ))
                })?;
            scoped::prefix_css(&content, &hash).map_err(|what| {
                self.unsupported(
                    &format!("{what} in `<style webc:scoped>`"),
                    &opts.closest_parent,
                )
            })?
        } else {
            content
        };
        let mut buckets = match &opts.inherited_buckets {
            Some(inherited) => inherited.borrow().clone(),
            None => vec![DEFAULT_BUCKET.to_string()],
        };
        if let Some(own) = attrs
            .iter()
            .find(|a| a.name == "webc:bucket" && !a.text().is_empty())
        {
            if opts.inherited_buckets.is_none() {
                buckets = vec![DEFAULT_BUCKET.to_string()];
            }
            buckets.push(own.text());
        }
        self.assets
            .borrow_mut()
            .add(kind, &opts.closest_parent, &buckets, content);
        Ok(())
    }

    /// `FileSystemCache.read`: a file next to the component that names it.
    fn read_asset(&self, source: &str, from: &str) -> Result<String, WebcError> {
        if is_full_url(source) {
            return Err(WebcError::Invalid(
                "Full URLs in <script> and <link rel=\"stylesheet\"> are not yet supported without webc:keep."
                    .to_string(),
            ));
        }
        let dir = if from == FAKE_FS_PATH {
            self.webc.root.clone()
        } else {
            Path::new(from)
                .parent()
                .unwrap_or(Path::new(""))
                .to_path_buf()
        };
        let path = normalize(&dir.join(source));
        if !path.starts_with(&self.webc.root) {
            return Err(WebcError::Invalid(format!(
                "Invalid path {} is not in the working directory.",
                path.display()
            )));
        }
        std::fs::read_to_string(&path).map_err(|source| WebcError::Io { path, source })
    }

    /// `getContentForSlotNode`.
    fn slot_content(
        &self,
        slot: &Element,
        slots: &Rc<Slots>,
        opts: &mut Options,
        out: &mut String,
    ) -> Result<(), WebcError> {
        let name = match slot.attr("name") {
            Some(n) if !n.is_empty() => n,
            _ => "default",
        };
        if name == "default" {
            if !slots.default.is_empty() {
                opts.is_slottable_content = true;
                if let Some(parent) = opts.authored_in_parent.take() {
                    opts.authored_in = parent;
                }
                return self.compile_children(
                    &slots.default,
                    slots,
                    opts,
                    slots.default_unescaped,
                    out,
                );
            }
            // No content for the default slot: its fallback, with no slots to use.
            opts.is_slottable_content = false;
            opts.authored_in = opts.closest_parent.clone();
            return self.compile_children(
                &slot.children,
                &Rc::new(Slots::default()),
                opts,
                false,
                out,
            );
        }
        if let Some(node) = slots.named.get(name) {
            opts.is_slottable_content = true;
            if let Some(parent) = opts.authored_in_parent.take() {
                opts.authored_in = parent;
            }
            return self
                .compile_node(node, slots, opts, false, Siblings::default(), out)
                .map(|_| ());
        }
        // A named slot nothing fills renders its fallback with the same slots.
        opts.is_slottable_content = false;
        opts.authored_in = opts.closest_parent.clone();
        self.compile_children(&slot.children, slots, opts, false, out)
    }
}

/// `getSlottedContentNodes`: top-level children with a `slot` attribute are
/// named slots (the last one wins), everything else is the default slot.
fn slotted_content(host: &Element, from_prop: Option<String>) -> Slots {
    let mut slots = Slots {
        default_unescaped: unescaped_parent(tag_name(host)),
        ..Slots::default()
    };
    // `@html` and `@text` come first, as a text node (escaped again, as in
    // `@11ty/webc`).
    if let Some(text) = from_prop {
        slots.default.push(Rc::new(Node::Text(text)));
    }
    for child in &host.children {
        let name = match &**child {
            Node::Element(c) => c.attr("slot").filter(|s| !s.is_empty()),
            _ => None,
        };
        match name {
            Some(name) => {
                slots.named.insert(name.to_string(), child.clone());
            }
            None => slots.default.push(child.clone()),
        }
    }
    slots
}

fn unescaped_parent(tag: &str) -> bool {
    matches!(tag, "style" | "noscript" | "template" | "script")
}

fn ignore_component_parent_tag(
    top: &[&Element],
    root_mode: Option<&str>,
    has_declarative_shadow_dom: bool,
) -> bool {
    if let Some(mode) = root_mode {
        return mode == "override";
    }
    for el in top {
        let tag = tag_name(el);
        if (tag != "script" && tag != "style" && !is_link_stylesheet(tag, el))
            || el.has_attr("webc:setup")
        {
            continue;
        }
        if has_text_content(el) {
            return false;
        }
        let source = match (tag, is_link_stylesheet(tag, el)) {
            ("script", _) => Some("src"),
            (_, true) => Some("href"),
            _ => None,
        };
        if let Some(name) = source
            && (el.attr(name).is_some_and(|v| !v.is_empty()) || el.has_attr(&format!(":{name}")))
        {
            return false;
        }
    }
    !has_declarative_shadow_dom
}

/// `Looping.parse`: whether the loop is over an object (`in`), the names it
/// gives (key, value, index for an object; value, index for an array) and
/// the expression to loop over.
type LoopNames = (Option<String>, Option<String>, Option<String>);

fn parse_loop(attr: &str) -> Option<(bool, LoopNames, String)> {
    for (delimiter, object) in [(" in ", true), (" of ", false)] {
        if !attr.contains(delimiter) {
            continue;
        }
        let mut parts = attr.split(delimiter);
        let names = js_trim(parts.next()?);
        let content = parts.next()?;
        let names = names
            .strip_prefix('(')
            .and_then(|n| n.strip_suffix(')'))
            .unwrap_or(names);
        let mut names = names.split(',').map(|n| Some(js_trim(n).to_string()));
        let (a, b, c) = (
            names.next()?,
            names.next().flatten(),
            names.next().flatten(),
        );
        if !object {
            return Some((false, (a, b, None), content.to_string()));
        }
        let t = js_trim(content);
        let content = if t.starts_with('{') && t.ends_with('}') {
            format!("({t})")
        } else {
            t.to_string()
        };
        return Some((true, (a, b, c), content));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Evaluator, PageScope, Session};
    use brrrty_js::Value;

    /// Answers an expression that is a key of the scope it is handed.
    struct Lookup;
    struct LookupSession(Value);

    impl Evaluator for Lookup {
        fn session(&self, data: &Value) -> Result<Box<dyn Session + '_>, String> {
            Ok(Box::new(LookupSession(data.clone())))
        }
    }

    impl Session for LookupSession {
        fn setup(&self, _key: &str, _file: &str, _code: &str) -> Result<(), String> {
            Err("no setup".to_string())
        }

        fn eval(&self, code: &str, scope: &crate::ExprScope<'_>) -> Result<Value, String> {
            let (page_data, local) = (scope.page_data, scope.local);
            if code == "$data" {
                return Ok(self.0.clone());
            }
            let find = |v: &Value| match v {
                Value::Object(o) => o.get(code).cloned(),
                _ => None,
            };
            find(local)
                .or_else(|| page_data.then(|| find(&self.0)).flatten())
                .ok_or_else(|| format!("`{code}` is not defined"))
        }
    }

    #[test]
    fn a_component_reads_the_page_data_only_at_the_top_and_its_props_everywhere() {
        let data = Value::from_json(&serde_json::json!({ "title": "hi", "n": 1 }));
        let page = PageScope {
            data: &data,
            evaluator: &Lookup,
        };
        let webc = Webc::new(".", Components::new());
        let renderer = Renderer::new(&webc, "page".to_string(), Some(page));
        renderer.cache.borrow_mut().insert(
            "page".to_string(),
            renderer.parse_component("page", "<p></p>"),
        );
        let mut opts = Options {
            closest_parent: "page".to_string(),
            authored_in: "page".to_string(),
            ..Options::default()
        };
        let read = |opts: &Options, name: &str| {
            let scope = renderer.local_scope(opts, false);
            renderer.evaluate("`@text`", name, opts, &scope).ok()
        };
        assert_eq!(read(&opts, "title"), Some(Value::String("hi".into())));
        // A prop of the component shadows the page's data.
        let mut props = Props::new();
        props.insert("n".to_string(), Value::Number(2.0));
        opts.component_props = Rc::new(ComponentProps {
            all: props,
            ..ComponentProps::default()
        });
        assert_eq!(read(&opts, "n"), Some(Value::Number(2.0)));
        // `$data` is the page's data.
        assert!(matches!(read(&opts, "$data"), Some(Value::Object(_))));
        // A component's own markup doesn't see the page's data directly.
        let inner = renderer.parse_component("inner", "<p></p>");
        renderer
            .cache
            .borrow_mut()
            .insert("inner".to_string(), inner);
        opts.closest_parent = "inner".to_string();
        assert_eq!(read(&opts, "title"), None);
        // With no page data and no evaluator, an expression is refused.
        let bare = Renderer::new(&webc, "page".to_string(), None);
        assert!(matches!(
            bare.evaluate(
                "`@text`",
                "title",
                &opts,
                &Scope {
                    local: Value::Undefined,
                    under: Value::Undefined,
                    page_data: true
                }
            ),
            Err(WebcError::NoRuntime { .. })
        ));
    }
}
