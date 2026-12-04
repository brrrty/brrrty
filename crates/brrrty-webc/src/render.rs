//! A port of the static part of `@11ty/webc`'s `AstSerializer` (src/ast.js),
//! `AstQuery` and `ComponentManager`. Names follow the JavaScript so the two
//! can be read side by side.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Component as PathPart, Path, PathBuf};
use std::rc::Rc;

use crate::dom::{self, Attr, Element, Node};
use crate::{Components, WebcError};

const FAKE_FS_PATH: &str = "_webc_raw_input_string";

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Attributes that need JavaScript, and what to call them in the error.
const UNSUPPORTED_ATTRS: &[&str] = &[
    "@text",
    "@html",
    "@raw",
    "@attributes",
    "webc:if",
    "webc:elseif",
    "webc:else",
    "webc:for",
    "webc:setup",
    "webc:type",
    "webc:scoped",
];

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
    pub fn render(&self, source: &str, page_path: Option<&Path>) -> Result<String, WebcError> {
        self.render_page(source, page_path, None)
    }

    /// Like [`Webc::render`], with `content` (markup, written as is) as the
    /// default slot of `source`: how a layout gets the page it wraps.
    pub fn render_with_content(
        &self,
        source: &str,
        page_path: Option<&Path>,
        content: &str,
    ) -> Result<String, WebcError> {
        self.render_page(source, page_path, Some(content))
    }

    fn render_page(
        &self,
        source: &str,
        page_path: Option<&Path>,
        content: Option<&str>,
    ) -> Result<String, WebcError> {
        let key = page_path.map_or_else(|| FAKE_FS_PATH.to_string(), key_of);
        let renderer = Renderer {
            webc: self,
            cache: RefCell::new(HashMap::new()),
            page_key: key.clone(),
            edges: RefCell::new(Vec::new()),
        };
        let page = renderer.parse_component(&key, source);
        renderer
            .cache
            .borrow_mut()
            .insert(key.clone(), page.clone());
        renderer.check_top_level(&page)?;
        let opts = Options {
            closest_parent: key,
            ..Options::default()
        };
        let mut out = String::new();
        let mut slots = Slots::default();
        if let Some(content) = content.filter(|c| !c.is_empty()) {
            slots.default.push(Rc::new(Node::Raw(content.to_string())));
        }
        renderer.compile_children(&page.nodes, &Rc::new(slots), &opts, false, &mut out)?;
        Ok(out)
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
    slot_targets: HashSet<String>,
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
}

struct Renderer<'a> {
    webc: &'a Webc,
    cache: RefCell<HashMap<String, Rc<Component>>>,
    page_key: String,
    /// `(user, used)`: `options.components` in `@11ty/webc`, one graph for
    /// the whole render.
    edges: RefCell<Vec<(String, String)>>,
}

// ---- AstQuery -------------------------------------------------------------

fn tag_name(el: &Element) -> &str {
    match el.attr("webc:is") {
        Some(is) if !is.is_empty() => is,
        _ => &el.tag,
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

fn has_text_content(el: &Element) -> bool {
    el.children
        .iter()
        .any(|c| matches!(&**c, Node::Text(t) if !t.trim().is_empty()))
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
    value: String,
    private: bool,
}

/// `peekAttribute` + `mergeAttributes` for attributes that need no
/// evaluation: `@x` is a private prop, `webc:*` is private, `class` and
/// `style` merge (and move to the end).
fn merge_attributes(attrs: &[Attr]) -> Vec<FinalAttr> {
    let mut style: Vec<String> = Vec::new();
    let mut class: Vec<String> = Vec::new();
    let mut out: Vec<FinalAttr> = Vec::new();
    for (raw, value) in attrs {
        let (name, private) = match raw.strip_prefix('@') {
            Some(rest) => (rest, true),
            None => (raw.as_str(), raw.starts_with("webc:")),
        };
        match name {
            "style" => split_into(value, ';', &mut style),
            "class" => split_into(value, ' ', &mut class),
            _ => {
                if let Some(existing) = out.iter_mut().find(|a| a.name == name) {
                    existing.value = value.clone();
                    existing.private = private;
                } else {
                    out.push(FinalAttr {
                        name: name.to_string(),
                        value: value.clone(),
                        private,
                    });
                }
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
                value,
                private: false,
            });
        }
    }
    out
}

fn split_into(value: &str, delimiter: char, out: &mut Vec<String>) {
    for part in value.split(delimiter) {
        let part = part.trim();
        if !part.is_empty() {
            out.push(part.to_string());
        }
    }
}

fn attributes_string(attrs: &[FinalAttr]) -> String {
    let mut s = String::new();
    for a in attrs.iter().filter(|a| !a.private) {
        s.push(' ');
        s.push_str(&a.name);
        if !a.value.is_empty() {
            s.push_str("=\"");
            s.push_str(&escape_attribute(&a.value));
            s.push('"');
        }
    }
    s
}

// ---- the renderer -----------------------------------------------------------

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
        let root_attrs = top_elements
            .iter()
            .filter(|e| e.has_attr("webc:root"))
            .flat_map(|e| e.attrs.iter().filter(|(n, _)| n != "webc:root").cloned())
            .collect();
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
            slot_targets,
        })
    }

    /// What `ComponentManager.parse` evaluates before any rendering.
    fn check_top_level(&self, component: &Component) -> Result<(), WebcError> {
        for node in top_level_nodes(&component.nodes) {
            if let Node::Element(el) = &*node {
                for attr in ["webc:setup", "webc:scoped"] {
                    if el.has_attr(attr) {
                        return Err(self.unsupported(&format!("`{attr}`"), &component.key));
                    }
                }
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
        for node in nodes {
            self.compile_node(node, slots, opts, unescaped, out)?;
        }
        Ok(())
    }

    fn compile_node(
        &self,
        node: &Rc<Node>,
        slots: &Rc<Slots>,
        opts: &Options,
        parent_unescaped: bool,
        out: &mut String,
    ) -> Result<(), WebcError> {
        match &**node {
            Node::Text(text) => {
                if opts.raw_mode || parent_unescaped {
                    out.push_str(text);
                } else {
                    out.push_str(&escape_text(text));
                }
            }
            Node::Raw(markup) => out.push_str(markup),
            Node::Comment(data) => {
                // Three dashes (or more) make a server-only comment.
                if !(data.starts_with('-') && data.ends_with('-')) {
                    out.push_str("<!--");
                    out.push_str(data);
                    out.push_str("-->");
                }
            }
            Node::Doctype(name) => {
                if self.mode_page(&opts.closest_parent) {
                    out.push_str(&format!("<!doctype {name}>\n"));
                }
            }
            Node::Element(el) => self.compile_element(el, slots, opts.clone(), out)?,
        }
        Ok(())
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
        if self.is_bundled_tag(el, tag, opts) {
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

    fn compile_element(
        &self,
        el: &Element,
        slots: &Rc<Slots>,
        mut opts: Options,
        out: &mut String,
    ) -> Result<(), WebcError> {
        if el.has_attr("webc:ignore") {
            return Ok(());
        }
        for attr in UNSUPPORTED_ATTRS {
            if el.has_attr(attr) {
                return Err(self.unsupported(&format!("`{attr}`"), &opts.closest_parent));
            }
        }
        if el.has_attr("webc:raw") {
            opts.raw_mode = true;
            if el.template.is_some() {
                return Err(self.unsupported("`<template webc:raw>`", &opts.closest_parent));
            }
        }
        if let Some((name, _)) = el.attrs.iter().find(|(n, _)| n.starts_with(':')) {
            return Err(self.unsupported(
                &format!("the dynamic attribute `{name}`"),
                &opts.closest_parent,
            ));
        }
        if is_declarative_shadow_dom(el) || el.has_attr("webc:nobundle") {
            opts.skip_bundle = true;
        }

        let tag = tag_name(el);
        if !opts.raw_mode && !el.has_attr("webc:keep") && self.is_bundled_tag(el, tag, &opts) {
            let what = if tag == "style" {
                "`<style>` bundling"
            } else if tag == "script" {
                "`<script>` bundling"
            } else {
                "`<link rel=\"stylesheet\">` bundling"
            };
            return Err(self.unsupported(what, &opts.closest_parent));
        }

        let page_mode = self.mode_page(&opts.closest_parent);
        let mut component = None;
        if root_mode_of(el).is_none() {
            component = match el.attr("webc:import") {
                Some(src) if !src.is_empty() => Some(self.import_component(src, tag, &opts)?),
                _ => self.get_component(tag, &opts)?,
            };
        }

        if !opts.raw_mode
            && let Some(source) = el.attr("slot").filter(|s| !s.is_empty())
            && opts.is_slottable_content
            && let Some(parent) = self.cache.borrow().get(&opts.closest_parent)
            && parent.slot_targets.contains(source)
        {
            opts.is_matching_slot_source = true;
        }

        self.render_start_tag(el, tag, component.as_ref(), page_mode, &opts, out)?;

        let mut definition_has_content: Option<bool> = None;
        if !opts.raw_mode
            && let Some(component) = &component
        {
            let edge = (opts.closest_parent.clone(), component.key.clone());
            if !self.edges.borrow().contains(&edge) {
                self.edges.borrow_mut().push(edge);
            }
            opts.closest_parent = component.key.clone();
            opts.host_attrs = el.attrs.clone();
            let component_slots = Rc::new(slotted_content(el));
            opts.is_slottable_content = false;
            let mut shadow = String::new();
            self.compile_children(
                &component.nodes,
                &component_slots,
                &opts,
                false,
                &mut shadow,
            )?;
            definition_has_content = Some(!shadow.trim().is_empty());
            out.push_str(&shadow);
        }

        if definition_has_content != Some(true) {
            if !opts.raw_mode && tag == "slot" {
                opts.is_slottable_content = true;
                self.slot_content(el, slots, &mut opts, out)?;
            } else if let Some(content) = &el.template {
                self.compile_children(content, slots, &opts, true, out)?;
            } else if !el.children.is_empty() {
                if definition_has_content == Some(false) {
                    opts.is_slottable_content = true;
                }
                let unescaped = unescaped_parent(tag);
                self.compile_children(&el.children, slots, &opts, unescaped, out)?;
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
        Ok(())
    }

    fn render_start_tag(
        &self,
        el: &Element,
        tag: &str,
        component: Option<&Rc<Component>>,
        page_mode: bool,
        opts: &Options,
        out: &mut String,
    ) -> Result<(), WebcError> {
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
        if parent.is_some_and(|p| p.ignore_root_tag)
            && root_mode_of(el).as_deref() == Some("override")
        {
            attrs.extend(opts.host_attrs.iter().cloned());
        }
        let shown = (opts.raw_mode && !el.has_attr("webc:nokeep"))
            || !self.is_tag_ignored(el, component, page_mode, opts)?;
        if shown {
            let mut merged = merge_attributes(&attrs);
            if opts.is_matching_slot_source {
                merged.retain(|a| a.name != "slot");
            }
            out.push_str(&format!("<{tag}{}>", attributes_string(&merged)));
        }
        Ok(())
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
            return self.compile_node(node, slots, opts, false, out);
        }
        // A named slot nothing fills renders its fallback with the same slots.
        opts.is_slottable_content = false;
        self.compile_children(&slot.children, slots, opts, false, out)
    }
}

/// `getSlottedContentNodes`: top-level children with a `slot` attribute are
/// named slots (the last one wins), everything else is the default slot.
fn slotted_content(host: &Element) -> Slots {
    let mut slots = Slots {
        default_unescaped: unescaped_parent(tag_name(host)),
        ..Slots::default()
    };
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
