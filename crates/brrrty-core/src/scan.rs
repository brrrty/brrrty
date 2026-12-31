//! The static scan `brrrty doctor` runs on refused templates.
//!
//! Rendering stops at a template's first error, so a page refused for one
//! missing filter never shows the next one, or the JavaScript data it
//! reads. The scan parses each refused template, its layouts and every
//! include it names by a literal name, with Brrrty's own parsers, and lists
//! every filter the engine doesn't have and every read of a global data key
//! that a JavaScript data file sets. It doesn't render anything: a filter in
//! a branch the page never takes is listed too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Loader;

use crate::data::js_help;
use crate::frontmatter::split_front_matter_body as split_front_matter;
use crate::options::TemplateEngines;
use crate::problem::{Problem, codes};
use crate::render::body_line;
use crate::survey::TemplateSurvey;
use crate::templates::{Lang, Langs, TplError};

/// A filter name, a variable read, or a partial named, with its 1-based
/// line and column in the parsed text.
#[derive(Default)]
struct Found<'a> {
    filters: Vec<(String, usize, usize)>,
    reads: Vec<(String, usize, usize)>,
    partials: Vec<String>,
    /// It names a partial with something other than plain text.
    unnamed: bool,
    /// Names the template sets itself, which hide data of the same name.
    bound: BTreeSet<String>,
    /// Each variable read, what `bound` hides too, but not what `arguments` hides. Those its macros
    /// read are here as well.
    seen: BTreeSet<Read>,
    /// The arguments of the macro whose body this is, which hide the data of the same name. A macro
    /// sees nothing that is around it, so they hide nothing from a macro in it.
    arguments: BTreeSet<String>,
    /// The loops over a whole collection that the scan is in: the name each gives its item, and
    /// the collection.
    loops: Vec<(String, Vec<String>)>,
    /// Of `partials`, those that see the variables of this template: not a macro file or what
    /// `{% render %}` names, which have only what they are given.
    seeing: Vec<String>,
    /// It reads a variable, or names a partial that sees its variables, that the text doesn't tell.
    blind: bool,
    /// See [`TextReads::handed`].
    handed: BTreeSet<Handed>,
    /// What may change the value of what is being scanned.
    to: Vec<To>,
    /// The macros it makes or imports, and the files of macros.
    macros: BTreeSet<String>,
    /// `None`: what it hands to calls isn't asked.
    site: Option<&'a Site<'a>>,
}

/// A read of a variable. What a template reads and what it may show are both made from these.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    /// The variable, with the properties read from it by a plain name (`site.nav[0].url`).
    path: Vec<String>,
    from: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    /// The data.
    Data,
    /// The data, by a loop over the whole collection that `path` is: it shows nothing by itself.
    Loop,
    /// An item of this collection, which a loop gives the variable's name.
    Item {
        collection: String,
        /// The name is an argument's too, so no data has it.
        argument: bool,
    },
}

impl Read {
    /// See [`TextReads::paths`].
    fn read(&self) -> Option<Vec<String>> {
        match self.from {
            Source::Item { argument: true, .. } => None,
            Source::Data | Source::Loop | Source::Item { .. } => Some(self.path.clone()),
        }
    }

    /// See [`TextReads::shown`].
    fn shown(&self) -> Option<Vec<String>> {
        match &self.from {
            Source::Data => Some(self.path.clone()),
            Source::Loop => None,
            Source::Item { collection, .. } => {
                let item = [ITEM.to_string(), collection.clone()];
                Some(
                    item.into_iter()
                        .chain(self.path[1..].iter().cloned())
                        .collect(),
                )
            }
        }
    }
}

/// What tells the site's own calls from Brrrty's.
pub(crate) struct Site<'a> {
    pub langs: &'a Langs<'a>,
    /// The filters and shortcodes of its JavaScript config.
    pub own: HashSet<String>,
}

/// A call that may change what it is handed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct To {
    /// It has a new list of the same values, so only the lists in it are the ones handed.
    copied: bool,
    when: When,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum When {
    Always,
    /// Unless this, which the function is or is read from, is a macro.
    Function(String),
    /// It has the name of a method that changes no argument: unless what it is called on is a
    /// list or text, and not an object of the site's (`None`: not told by a path).
    Method(Option<Vec<String>>),
}

/// A path handed to a call that may change it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Handed {
    pub path: Vec<String>,
    /// See [`To::copied`].
    pub copied: bool,
    /// Only where the data has no list or text here.
    pub unless: Option<Vec<String>>,
    /// See [`When::Function`].
    function: Option<String>,
}

/// What a call does with what it is handed, and so what may change that after it.
#[derive(Clone, Copy)]
enum Does {
    /// It may change it, and give it back.
    MayChange,
    /// It gives text or a number, or true or false.
    Text,
    /// It gives a new list of the same values.
    Copies,
    /// It may give it back, or a value in it.
    Gives,
}

impl Found<'_> {
    /// Note that `path` is read, and so handed to each call it is in.
    fn read(&mut self, path: Vec<String>) {
        self.hand(&path);
        self.see(path);
    }

    /// Note that `path` is handed to each call it is in.
    fn hand(&mut self, path: &[String]) {
        if !self.arguments.contains(&path[0]) {
            for to in &self.to {
                let (unless, function) = match &to.when {
                    When::Always | When::Method(None) => (None, None),
                    When::Function(name) => (None, Some(name.clone())),
                    When::Method(Some(on)) => (Some(on.clone()), None),
                };
                self.handed.insert(Handed {
                    path: path.to_vec(),
                    copied: to.copied,
                    unless,
                    function,
                });
            }
        }
    }

    /// Note that `path` is read: of a loop's item, or of the data unless an argument hides it.
    fn see(&mut self, path: Vec<String>) {
        let argument = self.arguments.contains(&path[0]);
        let of = self.loops.iter().rev().find(|(item, _)| *item == path[0]);
        let from = match of {
            Some((_, collection)) => Source::Item {
                collection: collection[1].clone(),
                argument,
            },
            None if argument => return,
            None => Source::Data,
        };
        self.seen.insert(Read { path, from });
    }

    /// The whole collection that a loop over `path` goes through (`collections.post`).
    fn collection(&self, path: Option<Vec<String>>) -> Option<Vec<String>> {
        path.filter(|p| {
            p.len() == 2 && p[0] == "collections" && !self.arguments.contains("collections")
        })
    }

    /// Scan the body of a loop that gives the items of `collection`, named at `place`, the name
    /// `item`.
    fn over(
        &mut self,
        item: String,
        (collection, place): (Vec<String>, (usize, usize)),
        scan: impl FnOnce(&mut Self),
    ) {
        self.reads.push((collection[0].clone(), place.0, place.1));
        self.hand(&collection);
        self.seen.insert(Read {
            path: collection.clone(),
            from: Source::Loop,
        });
        self.loops.push((item, collection));
        scan(self);
        self.loops.pop();
    }

    /// Something here may see the items of the loops it is in, and show anything of them.
    fn items_escape(&mut self) {
        let all = self.loops.iter().map(|(_, c)| Read {
            path: c.clone(),
            from: Source::Data,
        });
        self.seen.extend(all);
    }

    /// Scan with `to` as what may change the value.
    fn given(&mut self, to: Vec<To>, scan: impl FnOnce(&mut Self)) {
        let out = std::mem::replace(&mut self.to, to);
        scan(self);
        self.to = out;
    }

    /// Scan what gives nothing of its value on: a condition, or what is made into text.
    fn apart(&mut self, scan: impl FnOnce(&mut Self)) {
        self.given(Vec::new(), scan);
    }

    /// What may change a value handed to a call whose result `out` may change.
    fn through(&self, does: Does, when: When, out: &[To]) -> Vec<To> {
        let mut to = match does {
            _ if self.site.is_none() => return Vec::new(),
            Does::Text => return Vec::new(),
            Does::Copies => out
                .iter()
                .map(|t| To {
                    copied: true,
                    ..t.clone()
                })
                .collect(),
            Does::MayChange | Does::Gives => out.to_vec(),
        };
        if matches!(does, Does::MayChange) {
            add(&mut to, when);
        }
        to
    }

    /// `text` and `copies`: Brrrty's own filters that give text, and a new list.
    fn filter_does(&self, lang: Lang, name: &str, text: &[&str], copies: &[&str]) -> Does {
        let Some(site) = self.site else {
            return Does::Gives;
        };
        let known = match lang {
            Lang::Liquid => site.langs.liquid.has_filter(name),
            Lang::Nunjucks => site.langs.nunjucks.has_filter(name),
            Lang::Webc => false,
        };
        if !known || site.own.contains(name) {
            Does::MayChange
        } else if text.contains(&name) {
            Does::Text
        } else if copies.contains(&name) {
            Does::Copies
        } else {
            Does::Gives
        }
    }

    /// Brrrty's own shortcodes change nothing.
    fn shortcode_does(&self, name: &str) -> Does {
        match self.site {
            Some(site) if site.own.contains(name) => Does::MayChange,
            _ => Does::Text,
        }
    }

    /// Leave out what is handed to a method of a value the template made.
    fn settle_methods(&mut self) {
        let bound = &self.bound;
        self.handed
            .retain(|h| !h.unless.as_ref().is_some_and(|on| bound.contains(&on[0])));
    }

    /// The same of what is handed to a macro, whose own calls are scanned.
    fn settle_macros(&mut self) {
        let macros = &self.macros;
        self.handed
            .retain(|h| !h.function.as_ref().is_some_and(|f| macros.contains(f)));
    }
}

/// Starts a path of [`TextReads::shown`] that is read of a collection's item. The collection's name
/// comes next.
pub(crate) const ITEM: &str = "\0item";

fn add(to: &mut Vec<To>, when: When) {
    let new = To {
        copied: false,
        when,
    };
    if !to.contains(&new) {
        to.push(new);
    }
}

/// What a template's own text reads of the data it renders with.
#[derive(Debug, Default)]
pub(crate) struct TextReads {
    /// Each variable read with the properties read from it by a plain name, but not a macro's
    /// arguments.
    pub paths: BTreeSet<Vec<String>>,
    /// `paths` by what may be shown: a loop over a whole collection shows nothing by itself, and
    /// what is read of its item starts with [`ITEM`] and the collection's name.
    pub shown: BTreeSet<Vec<String>>,
    /// The partials it names that see its data.
    pub partials: Vec<String>,
    /// What it hands to calls that aren't known not to change it.
    pub handed: BTreeSet<Handed>,
}

/// What `source` reads and hands to calls, or `None` when the text doesn't tell.
pub(crate) fn text_reads(site: &Site<'_>, lang: Lang, source: &str) -> Option<TextReads> {
    let langs = site.langs;
    let mut found = Found {
        site: Some(site),
        ..Found::default()
    };
    match lang {
        Lang::Webc => return None,
        // The site's own engines render these, with tags of its own.
        Lang::Liquid if langs.liquid_in_node(source) => return None,
        Lang::Nunjucks if langs.js_njk.is_some() => return None,
        Lang::Liquid => liquid::nodes(
            &langs.liquid.parse_unchecked("", source).ok()?.nodes,
            &mut found,
        ),
        Lang::Nunjucks => {
            nunjucks::nodes(&langs.nunjucks.parse("", source).ok()?.nodes, &mut found)
        }
    }
    found.settle_methods();
    found.settle_macros();
    (!found.blind).then_some(TextReads {
        paths: found.seen.iter().filter_map(Read::read).collect(),
        shown: found.seen.iter().filter_map(Read::shown).collect(),
        partials: found.seeing,
        handed: found.handed,
    })
}

/// What scanning one file gave.
#[derive(Debug, Default)]
struct FileScan {
    problems: Vec<Problem>,
    /// The partials it names that were found, relative to the project root,
    /// with the file to read.
    partials: Vec<(PathBuf, PathBuf)>,
}

/// The language that reads a file with extension `ext` (lowercase) when
/// nothing overrides it.
pub(crate) fn lang_of_ext(ext: &str, engines: TemplateEngines) -> Option<Lang> {
    match ext {
        "liquid" => Some(Lang::Liquid),
        "njk" => Some(Lang::Nunjucks),
        // Only reads which language an include is written in, to find what it
        // includes; a custom engine's source has none.
        "md" => engines.markdown.lang(),
        "html" => engines.html.lang(),
        _ => None,
    }
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub(crate) struct Scanner<'a> {
    langs: &'a Langs<'a>,
    engines: TemplateEngines,
    root: &'a Path,
    /// Global data key to the JavaScript file that sets it.
    js_keys: &'a BTreeMap<String, PathBuf>,
    delimiters: &'a crate::options::FrontMatterDelimiters,
    cache: HashMap<(PathBuf, Lang, bool), Arc<FileScan>>,
}

impl<'a> Scanner<'a> {
    pub fn new(
        langs: &'a Langs<'a>,
        engines: TemplateEngines,
        root: &'a Path,
        js_keys: &'a BTreeMap<String, PathBuf>,
        delimiters: &'a crate::options::FrontMatterDelimiters,
    ) -> Self {
        Scanner {
            langs,
            engines,
            root,
            js_keys,
            delimiters,
            cache: HashMap::new(),
        }
    }

    /// Add what the scan finds to every refused template. A finding on a
    /// line where the template already has a problem of the same code is
    /// the same finding, and isn't added twice.
    pub fn add_findings(&mut self, templates: &mut BTreeMap<PathBuf, TemplateSurvey>) {
        let js_files: BTreeSet<PathBuf> = self.js_keys.values().cloned().collect();
        for (shown, t) in templates.iter_mut() {
            if t.refused == 0 {
                continue;
            }
            for p in self.template(shown, t) {
                // The build's report of the same thing: same cause, same place.
                let cause = crate::doctor::causes(&p, &js_files);
                let seen = t.problems.iter().any(|q| {
                    q.code == p.code
                        && q.path == p.path
                        && q.line == p.line
                        && crate::doctor::causes(q, &js_files) == cause
                });
                if !seen && !t.problems.contains(&p) {
                    t.problems.push(p);
                }
            }
        }
    }

    /// Everything found in a template, its layouts and their partials.
    fn template(&mut self, shown: &Path, t: &TemplateSurvey) -> Vec<Problem> {
        let lang = if t.lang_known {
            t.lang
        } else {
            lang_of_ext(&ext_of(shown), self.engines)
        };
        let mut queue: Vec<(PathBuf, PathBuf, Lang, bool)> = Vec::new();
        if let Some(l) = lang {
            queue.push((shown.to_path_buf(), self.root.join(shown), l, true));
        }
        for layout in &t.layouts {
            if let Some(l) = lang_of_ext(&ext_of(layout), self.engines) {
                queue.push((layout.clone(), self.root.join(layout), l, true));
            }
        }
        let mut done: BTreeSet<(PathBuf, Lang)> = BTreeSet::new();
        let mut out = self.data_strings(shown, t);
        while let Some((shown, real, lang, front)) = queue.pop() {
            if !done.insert((shown.clone(), lang)) {
                continue;
            }
            let scan = self.file(&shown, &real, lang, front);
            out.extend(scan.problems.iter().cloned());
            for (s, r) in &scan.partials {
                queue.push((s.clone(), r.clone(), lang, false));
            }
        }
        out
    }

    /// What `permalink` and `eleventyComputed` use: 11ty renders them as templates in
    /// the page's data language. One that doesn't parse is reported by the build.
    fn data_strings(&self, shown: &Path, t: &TemplateSurvey) -> Vec<Problem> {
        let Some(lang) = t.data_lang else {
            return Vec::new();
        };
        let name = shown.display().to_string();
        let mut out = Vec::new();
        for (key, text, line) in &t.data_strings {
            if !crate::templates::has_tags(lang, text) {
                continue;
            }
            let mut found = Found::default();
            match lang {
                // LiquidJS renders it: its tags aren't Brrrty's to know.
                Lang::Liquid if self.langs.liquid_in_node(text) => continue,
                Lang::Liquid => match self.langs.liquid.parse_unchecked(&name, text) {
                    Ok(t) => liquid::nodes(&t.nodes, &mut found),
                    Err(_) => continue,
                },
                Lang::Nunjucks => match self.langs.nunjucks.parse(&name, text) {
                    Ok(t) => nunjucks::nodes(&t.nodes, &mut found),
                    Err(_) => continue,
                },
                // WebC strings have no filters or partials to find.
                Lang::Webc => continue,
            }
            let place = |p: Problem| {
                let p = p.with_path(shown);
                match line {
                    Some(l) => p.at(*l, 1),
                    None => p,
                }
            };
            for (filter, _, _) in &found.filters {
                if let Some(p) = self.unknown_filter(lang, filter) {
                    out.push(place(Problem {
                        message: format!("{} in `{key}`", p.message),
                        ..p
                    }));
                }
            }
            for (var, _, _) in &found.reads {
                if let Some(file) = self.js_keys.get(var)
                    && !found.bound.contains(var)
                {
                    out.push(place(js_read(var, file, &format!(" in `{key}`"))));
                }
            }
        }
        out
    }

    /// The problem for a filter `lang` doesn't have, or `None` when it has it.
    fn unknown_filter(&self, lang: Lang, filter: &str) -> Option<Problem> {
        match lang {
            Lang::Liquid if !self.langs.liquid.has_filter(filter) => Some(Problem::error(
                codes::LIQUID_UNKNOWN_FILTER,
                format!("undefined filter: {filter}"),
            )),
            Lang::Nunjucks if !self.langs.nunjucks.has_filter(filter) => Some(Problem::error(
                codes::NUNJUCKS_RENDER,
                format!("Error: filter not found: {filter}"),
            )),
            _ => None,
        }
    }

    fn file(&mut self, shown: &Path, real: &Path, lang: Lang, front: bool) -> Arc<FileScan> {
        let key = (shown.to_path_buf(), lang, front);
        if let Some(s) = self.cache.get(&key) {
            return s.clone();
        }
        let scan = Arc::new(self.scan_file(shown, real, lang, front));
        self.cache.insert(key, scan.clone());
        scan
    }

    fn scan_file(&self, shown: &Path, real: &Path, lang: Lang, front: bool) -> FileScan {
        let mut out = FileScan::default();
        brrrty_js::order_check::reads(real);
        let Ok(text) = fs::read_to_string(real) else {
            return out;
        };
        let (body, offset) = if front {
            match split_front_matter(&text, false, self.delimiters) {
                Ok((_, body)) => (body, body_line(&text, body)),
                Err(_) => return out,
            }
        } else {
            (text.as_str(), 0)
        };
        let name = shown.display().to_string();
        let found = match lang {
            // WebC components don't read data through filters or partials Brrrty could follow.
            Lang::Webc => return out,
            // LiquidJS renders it: its tags aren't Brrrty's to know.
            Lang::Liquid if self.langs.liquid_in_node(body) => return out,
            Lang::Liquid => match self.langs.liquid.parse_unchecked(&name, body) {
                Ok(t) => {
                    let mut f = Found::default();
                    liquid::nodes(&t.nodes, &mut f);
                    f
                }
                Err(e) => {
                    out.problems.push(self.langs.problem(
                        &TplError::Liquid(e),
                        shown.to_path_buf(),
                        offset,
                        None,
                    ));
                    return out;
                }
            },
            Lang::Nunjucks => match self.langs.nunjucks.parse(&name, body) {
                Ok(t) => {
                    let mut f = Found::default();
                    nunjucks::nodes(&t.nodes, &mut f);
                    f
                }
                Err(e) => {
                    out.problems.push(self.langs.problem(
                        &TplError::Nunjucks(e),
                        shown.to_path_buf(),
                        offset,
                        None,
                    ));
                    return out;
                }
            },
        };
        for (filter, line, column) in &found.filters {
            if let Some(p) = self.unknown_filter(lang, filter) {
                out.problems
                    .push(p.with_path(shown).at(line + offset, *column));
            }
        }
        let mut reported = BTreeSet::new();
        for (var, line, column) in &found.reads {
            let Some(file) = self.js_keys.get(var) else {
                continue;
            };
            if found.bound.contains(var) || !reported.insert(var.clone()) {
                continue;
            }
            out.problems.push(
                js_read(var, file, "")
                    .with_path(shown)
                    .at(line + offset, *column),
            );
        }
        let loader = match lang {
            Lang::Liquid => self.langs.liquid_loader,
            Lang::Nunjucks => self.langs.nunjucks_loader,
            Lang::Webc => return out,
        };
        for partial in &found.partials {
            let names = if lang == Lang::Liquid {
                crate::templates::liquid_partial_names(partial)
            } else {
                vec![partial.clone()]
            };
            for n in names {
                if let Ok((real, _)) = loader.load(&n) {
                    let real = PathBuf::from(real);
                    if let Some(s) = loader.shown(&real) {
                        out.partials.push((s, real));
                    }
                    break;
                }
            }
        }
        out
    }
}

/// The problem for a read of `var`, which the JavaScript data file `file` sets.
fn js_read(var: &str, file: &Path, suffix: &str) -> Problem {
    Problem::error(
        codes::DATA_JS_UNSUPPORTED,
        format!(
            "this template reads `{var}`, which {}, a JavaScript data file, sets{suffix}",
            file.display()
        ),
    )
    .with_help(js_help(file))
}

/// The partials a Liquid template names, and whether it names one the text doesn't tell.
pub(crate) fn liquid_partials(t: &brrrty_liquid::Template) -> (Vec<String>, bool) {
    let mut found = Found::default();
    liquid::nodes(&t.nodes, &mut found);
    (found.partials, found.unnamed)
}

mod liquid {
    use super::{Does, Found, When};
    use crate::templates::Lang;
    use brrrty_liquid::ast::{
        Expr, FilePath, FilterArg, FilteredValue, HashArg, Literal, Node, Segment, TagKind,
    };

    pub fn nodes(all: &[Node], f: &mut Found) {
        for n in all {
            match n {
                Node::Text(_) => {}
                Node::Output(o) => value(&o.value, f),
                Node::Tag(t) => match &t.kind {
                    TagKind::Shortcode { args: a, body } => {
                        shortcode(&t.name, a, f);
                        // It reads what the loop has in scope.
                        f.items_escape();
                        if let Some(b) = body {
                            nodes(b, f);
                        }
                    }
                    TagKind::RawShortcode { args: a, .. } => {
                        shortcode(&t.name, a, f);
                        f.items_escape();
                    }
                    kind => tag(kind, f),
                },
            }
        }
    }

    fn shortcode(name: &str, args: &[Expr], f: &mut Found) {
        let to = f.through(f.shortcode_does(name), When::Always, &[]);
        f.given(to, |f| {
            for e in args {
                expr(e, f);
            }
        });
    }

    fn tag(kind: &TagKind, f: &mut Found) {
        match kind {
            TagKind::If {
                branches,
                else_body,
            } => {
                for b in branches {
                    value(&b.condition, f);
                    nodes(&b.body, f);
                }
                if let Some(e) = else_body {
                    nodes(e, f);
                }
            }
            TagKind::Unless {
                branches,
                else_body,
            } => {
                for b in branches {
                    value(&b.condition, f);
                    nodes(&b.body, f);
                }
                nodes(else_body, f);
            }
            TagKind::Case {
                value: v,
                whens,
                else_body,
            } => {
                value(v, f);
                for w in whens {
                    for e in &w.values {
                        expr(e, f);
                    }
                    nodes(&w.body, f);
                }
                nodes(else_body, f);
            }
            TagKind::For(l) => {
                f.bound.insert(l.variable.clone());
                match f.collection(path(&l.collection)).zip(place(&l.collection)) {
                    Some(collection) => {
                        args(&l.args, f);
                        f.over(l.variable.clone(), collection, |f| nodes(&l.body, f));
                    }
                    None => {
                        expr(&l.collection, f);
                        args(&l.args, f);
                        nodes(&l.body, f);
                    }
                }
                nodes(&l.else_body, f);
            }
            TagKind::Tablerow(l) => {
                f.bound.insert(l.variable.clone());
                expr(&l.collection, f);
                args(&l.args, f);
                nodes(&l.body, f);
            }
            TagKind::Assign { name, value: v } => {
                f.bound.insert(name.clone());
                value(v, f);
            }
            TagKind::Capture { name, body } => {
                f.bound.insert(name.clone());
                nodes(body, f);
            }
            TagKind::Increment { name } | TagKind::Decrement { name } => {
                f.see(vec![name.clone()]);
                f.bound.insert(name.clone());
            }
            TagKind::Cycle { group, candidates } => {
                if let Some(g) = group {
                    expr(g, f);
                }
                for c in candidates {
                    value(c, f);
                }
            }
            TagKind::Include(i) => {
                f.items_escape();
                file(&i.file, true, f);
                if let Some(w) = &i.with {
                    expr(w, f);
                }
                args(&i.args, f);
            }
            TagKind::Render(r) => {
                file(&r.file, false, f);
                for b in [&r.with, &r.for_binding].into_iter().flatten() {
                    expr(&b.value, f);
                }
                args(&r.args, f);
            }
            TagKind::Layout(l) => {
                f.items_escape();
                file(&l.file, true, f);
                args(&l.args, f);
                nodes(&l.body, f);
            }
            TagKind::Block { body, .. } => {
                f.items_escape();
                nodes(body, f);
            }
            TagKind::Liquid { body } => nodes(body, f),
            TagKind::Echo { value: v } => {
                if let Some(v) = v {
                    value(v, f);
                }
            }
            // See `nodes`.
            TagKind::RawShortcode { .. }
            | TagKind::Shortcode { .. }
            | TagKind::Break
            | TagKind::Continue
            | TagKind::Raw { .. }
            | TagKind::Comment
            | TagKind::InlineComment
            | TagKind::RawBlock { .. } => {}
        }
    }

    /// `sees`: the partial has the variables of the template that names it.
    fn file(path: &FilePath, sees: bool, f: &mut Found) {
        match path {
            FilePath::Name(n) => {
                f.partials.push(n.clone());
                if sees {
                    f.seeing.push(n.clone());
                }
            }
            FilePath::Template(n) => {
                f.unnamed = true;
                f.blind |= sees;
                nodes(n, f);
            }
            FilePath::Expr(e) => {
                f.unnamed = true;
                f.blind |= sees;
                expr(e, f);
            }
            FilePath::None => {}
        }
    }

    fn args(list: &[HashArg], f: &mut Found) {
        for a in list {
            if let Some(v) = &a.value {
                expr(v, f);
            }
        }
    }

    /// LiquidJS's filters that give text or a number, whatever they are given.
    const TEXT: &[&str] = &[
        "append",
        "array_to_sentence_string",
        "capitalize",
        "cgi_escape",
        "downcase",
        "escape",
        "escape_once",
        "inspect",
        "join",
        "json",
        "jsonify",
        "lstrip",
        "newline_to_br",
        "normalize_whitespace",
        "number_of_words",
        "prepend",
        "remove",
        "remove_first",
        "remove_last",
        "replace",
        "replace_first",
        "replace_last",
        "rstrip",
        "size",
        "slugify",
        "split",
        "strip",
        "strip_html",
        "strip_newlines",
        "sum",
        "truncate",
        "truncatewords",
        "upcase",
        "uri_escape",
        "url_decode",
        "url_encode",
        "xml_escape",
    ];
    /// Those that give a new list.
    const COPIES: &[&str] = &[
        "compact",
        "concat",
        "pop",
        "push",
        "reject",
        "reverse",
        "shift",
        "sort",
        "sort_natural",
        "uniq",
        "unshift",
        "where",
    ];

    /// `a.b['c']` as `a`, `b`, `c`, where all of it is told by the text.
    fn path(e: &Expr) -> Option<Vec<String>> {
        match e {
            Expr::Path {
                root: None,
                segments,
                ..
            } => segments.iter().map(plain_name).collect(),
            _ => None,
        }
    }

    /// The line and column of the variable that `e` starts with.
    fn place(e: &Expr) -> Option<(usize, usize)> {
        match e {
            Expr::Path {
                root: None,
                segments,
                ..
            } => match segments.first() {
                Some(Segment::Key { span, .. }) => Some((span.line, span.column)),
                Some(Segment::Index(_)) | None => None,
            },
            _ => None,
        }
    }

    fn value(v: &FilteredValue, f: &mut Found) {
        // Each filter is handed what the ones before it give.
        let mut to = f.to.clone();
        for filter in v.filters.iter().rev() {
            let does = f.filter_does(Lang::Liquid, &filter.name, TEXT, COPIES);
            // The site's own filter reads what the loop has in scope, and so does the expression that
            // `where_exp` and its like are given as text.
            if matches!(does, Does::MayChange) || filter.name.ends_with("_exp") {
                f.items_escape();
            }
            to = f.through(does, When::Always, &to);
            f.filters
                .push((filter.name.clone(), filter.span.line, filter.span.column));
            f.given(to.clone(), |f| {
                for a in &filter.args {
                    match a {
                        FilterArg::Positional(e) => expr(e, f),
                        FilterArg::Keyword { value, .. } => {
                            if let Some(e) = value {
                                expr(e, f);
                            }
                        }
                    }
                }
            });
        }
        f.given(to, |f| expr(&v.expr, f));
    }

    fn plain_name(s: &Segment) -> Option<String> {
        match s {
            Segment::Key { name, .. } => Some(name.clone()),
            Segment::Index(Expr::Literal {
                value: Literal::String(s),
                ..
            }) => Some(s.clone()),
            Segment::Index(Expr::Literal {
                value: Literal::Number(n),
                ..
            }) => Some(n.to_string()),
            Segment::Index(_) => None,
        }
    }

    fn expr(e: &Expr, f: &mut Found) {
        match e {
            Expr::Literal { .. } | Expr::Missing { .. } => {}
            Expr::Path { root, segments, .. } => {
                match root {
                    Some(r) => expr(r, f),
                    None => {
                        if let Some(Segment::Key { span, name }) = segments.first() {
                            f.reads.push((name.clone(), span.line, span.column));
                            f.read(segments.iter().map_while(plain_name).collect());
                        } else {
                            // `{{ [name] }}`
                            f.blind = true;
                        }
                    }
                }
                for s in segments {
                    if let Segment::Index(i) = s {
                        f.apart(|f| expr(i, f));
                    }
                }
            }
            Expr::Range { start, end, .. } => f.apart(|f| {
                expr(start, f);
                expr(end, f);
            }),
            // True or false, `and` and `or` too.
            Expr::Binary { lhs, rhs, .. } => f.apart(|f| {
                expr(lhs, f);
                expr(rhs, f);
            }),
            Expr::Not { operand, .. } => f.apart(|f| expr(operand, f)),
        }
    }
}

mod nunjucks {
    use super::{Does, Found, When, add};
    use crate::templates::Lang;
    use brrrty_nunjucks::ast::{Args, BinaryOp, Expr, Literal, Node, SetValue};

    /// Nunjucks's filters that give text or a number, whatever they are given. (`replace`, `center`
    /// and `truncate` may give a list back.)
    const TEXT: &[&str] = &[
        "capitalize",
        "dump",
        "e",
        "escape",
        "forceescape",
        "join",
        "length",
        "lower",
        "safe",
        "string",
        "title",
        "upper",
        "urlencode",
        "wordcount",
    ];
    /// Those that give a new list.
    const COPIES: &[&str] = &[
        "batch",
        "dictsort",
        "groupby",
        "reject",
        "rejectattr",
        "reverse",
        "select",
        "selectattr",
        "slice",
        "sort",
    ];

    /// What the array method `name` does with its list, where it changes no argument. One that takes
    /// a function isn't here, unless it is given none: the function may change what it is given.
    fn method_does(name: &str, has_args: bool) -> Option<Does> {
        Some(match name {
            "join" | "includes" | "indexOf" | "lastIndexOf" | "toString" | "toLocaleString"
            | "hasOwnProperty" => Does::Text,
            "slice" | "concat" | "flat" | "toReversed" | "toSpliced" | "with" => Does::Copies,
            "toSorted" if !has_args => Does::Copies,
            "at" | "entries" | "keys" | "values" | "valueOf" => Does::Gives,
            "push" | "pop" | "shift" | "unshift" | "splice" | "reverse" | "fill" | "copyWithin" => {
                Does::MayChange
            }
            "sort" if !has_args => Does::MayChange,
            _ => return None,
        })
    }

    /// The variable that `e` is, or is read from.
    fn root(e: &Expr) -> Option<&str> {
        match e {
            Expr::Symbol { name, .. } => Some(name),
            Expr::Lookup { target, .. } => root(target),
            _ => None,
        }
    }

    fn call(callee: &Expr, a: &Args, f: &mut Found) {
        let method = match callee {
            Expr::Lookup { target, key, .. } => {
                let name = match &**key {
                    Expr::Literal {
                        value: Literal::String(s),
                        ..
                    } => s.as_str(),
                    _ => "",
                };
                let has_args = !a.positional.is_empty() || !a.keyword.is_empty();
                Some((target, key, method_does(name, has_args)))
            }
            _ => None,
        };
        let function = root(callee).map_or(When::Always, |n| When::Function(n.to_string()));
        let out = f.to.clone();
        let to_args = match &method {
            Some((target, _, Some(does))) => {
                // Such a method may give an argument on, but only a function of the site's by the
                // same name changes one.
                let does = match does {
                    Does::MayChange => Does::Gives,
                    does => *does,
                };
                let mut to = f.through(does, When::Always, &out);
                add(&mut to, When::Method(path(target)));
                to
            }
            _ => f.through(Does::MayChange, function.clone(), &out),
        };
        // The variable is read here, and only the list itself is handed over.
        f.apart(|f| expr(callee, f));
        if let Some((target, _, does)) = method {
            let (does, when) = match does {
                Some(does) => (does, When::Always),
                None => (Does::MayChange, function),
            };
            let to = f.through(does, when, &out);
            f.given(to, |f| receiver(target, f));
        }
        f.given(to_args, |f| args(a, f));
    }

    /// Note what the value a method is called on is handed to; what it reads is noted already.
    fn receiver(e: &Expr, f: &mut Found) {
        let site = f.site;
        let mut again = Found {
            to: std::mem::take(&mut f.to),
            arguments: f.arguments.clone(),
            site,
            ..Found::default()
        };
        expr(e, &mut again);
        f.handed.append(&mut again.handed);
    }

    pub fn nodes(nodes: &[Node], f: &mut Found) {
        for n in nodes {
            node(n, f);
        }
    }

    fn bind(e: &Expr, f: &mut Found) {
        match e {
            Expr::Symbol { name, .. } => {
                f.bound.insert(name.clone());
            }
            Expr::Array { items, .. } | Expr::Group { items, .. } => {
                for i in items {
                    bind(i, f);
                }
            }
            _ => {}
        }
    }

    fn name_macro(e: &Expr, f: &mut Found) {
        if let Expr::Symbol { name, .. } = e {
            f.macros.insert(name.clone());
        }
    }

    /// `sees`: the template named has the variables of the one that names it.
    fn partial(e: &Expr, sees: bool, f: &mut Found) {
        match e {
            Expr::Literal {
                value: Literal::String(s),
                ..
            } => {
                f.partials.push(s.clone());
                if sees {
                    f.seeing.push(s.clone());
                }
            }
            other => {
                f.blind |= sees;
                expr(other, f);
            }
        }
    }

    /// `a.b['c'][0]` as `a`, `b`, `c`, `0`.
    fn path(e: &Expr) -> Option<Vec<String>> {
        match e {
            Expr::Symbol { name, .. } => Some(vec![name.clone()]),
            Expr::Lookup { target, key, .. } => {
                let mut to = path(target)?;
                to.push(match &**key {
                    Expr::Literal {
                        value: Literal::String(s),
                        ..
                    } => s.clone(),
                    Expr::Literal {
                        value: Literal::Number(n),
                        ..
                    } => n.to_string(),
                    _ => return None,
                });
                Some(to)
            }
            _ => None,
        }
    }

    /// The line and column of the variable that `e` is, or is read from.
    fn place(e: &Expr) -> Option<(usize, usize)> {
        match e {
            Expr::Symbol { span, .. } => Some((span.line, span.column)),
            Expr::Lookup { target, .. } => place(target),
            _ => None,
        }
    }

    fn node(n: &Node, f: &mut Found) {
        match n {
            Node::Text(_) => {}
            Node::Output(o) => expr(&o.expr, f),
            Node::If(i) => {
                for b in &i.branches {
                    expr(&b.cond, f);
                    nodes(&b.body, f);
                }
                if let Some(e) = &i.else_body {
                    nodes(e, f);
                }
            }
            Node::For(l) => {
                for t in &l.targets {
                    bind(t, f);
                }
                let over = f.collection(path(&l.iter)).zip(place(&l.iter));
                match (l.targets.as_slice(), over) {
                    ([Expr::Symbol { name, .. }], Some(collection)) => {
                        f.over(name.clone(), collection, |f| nodes(&l.body, f));
                    }
                    _ => {
                        expr(&l.iter, f);
                        nodes(&l.body, f);
                    }
                }
                if let Some(e) = &l.else_body {
                    nodes(e, f);
                }
            }
            Node::Set(s) => {
                for t in &s.targets {
                    bind(t, f);
                }
                match &s.value {
                    SetValue::Expr(e) => expr(e, f),
                    SetValue::Capture(c) => nodes(&c.body, f),
                }
            }
            Node::Block(b) => {
                f.items_escape();
                nodes(&b.body, f);
            }
            Node::Extends(e) => partial(&e.template, true, f),
            Node::Include(i) => {
                f.items_escape();
                partial(&i.template, true, f);
            }
            Node::Macro(m) => {
                bind(&m.name, f);
                name_macro(&m.name, f);
                // A macro's arguments are its own; its body sees nothing else.
                let mut inner = Found {
                    site: f.site,
                    ..Found::default()
                };
                for a in &m.args.positional {
                    bind(a, &mut inner);
                }
                // Given or not, a positional argument hides the data. A keyword argument that is
                // `undefined` doesn't.
                inner.arguments = inner.bound.clone();
                for p in &m.args.keyword {
                    bind(&p.key, &mut inner);
                    expr(&p.value, f);
                    // Its default is worked out inside the macro.
                    let mut default = Found {
                        arguments: inner.arguments.clone(),
                        ..Found::default()
                    };
                    expr(&p.value, &mut default);
                    inner.seen.append(&mut default.seen);
                }
                nodes(&m.body, &mut inner);
                inner.settle_methods();
                f.handed.append(&mut inner.handed);
                f.macros.append(&mut inner.macros);
                f.filters.extend(inner.filters);
                f.partials.extend(inner.partials);
                f.seen.append(&mut inner.seen);
                f.seeing.extend(inner.seeing);
                f.blind |= inner.blind;
                let bound = inner.bound;
                f.reads.extend(
                    inner
                        .reads
                        .into_iter()
                        .filter(|(n, _, _)| !bound.contains(n)),
                );
            }
            Node::Import(i) => {
                if i.with_context == Some(true) {
                    f.items_escape();
                }
                partial(&i.template, i.with_context == Some(true), f);
                bind(&i.target, f);
                name_macro(&i.target, f);
            }
            Node::FromImport(i) => {
                if i.with_context == Some(true) {
                    f.items_escape();
                }
                partial(&i.template, i.with_context == Some(true), f);
                for n in &i.names {
                    let name = n.alias.as_ref().unwrap_or(&n.name);
                    bind(name, f);
                    name_macro(name, f);
                }
            }
            Node::SetAsync(s) => {
                expr(&s.name, f);
                if let Expr::Literal {
                    value: Literal::String(name),
                    ..
                } = &s.name
                {
                    f.bound.insert(name.clone());
                }
                nodes(&s.body.body, f);
            }
            Node::Switch(s) => {
                expr(&s.expr, f);
                for c in &s.cases {
                    expr(&c.cond, f);
                    nodes(&c.body, f);
                }
                if let Some(d) = &s.default {
                    nodes(d, f);
                }
            }
        }
    }

    fn args(a: &Args, f: &mut Found) {
        for e in &a.positional {
            expr(e, f);
        }
        for p in &a.keyword {
            expr(&p.value, f);
        }
    }

    fn expr(e: &Expr, f: &mut Found) {
        match e {
            Expr::Literal { .. } | Expr::Missing { .. } => {}
            Expr::Symbol { span, name } => {
                f.reads.push((name.clone(), span.line, span.column));
                f.read(vec![name.clone()]);
            }
            Expr::Group { items, .. } | Expr::Array { items, .. } => {
                for i in items {
                    expr(i, f);
                }
            }
            Expr::Dict { pairs, .. } => {
                for p in pairs {
                    expr(&p.value, f);
                }
            }
            Expr::Lookup { target, key, .. } => {
                let Some(to) = path(e) else {
                    expr(target, f);
                    return f.apart(|f| expr(key, f));
                };
                let mut root = e;
                while let Expr::Lookup { target, .. } = root {
                    root = target;
                }
                if let Expr::Symbol { span, name } = root {
                    f.reads.push((name.clone(), span.line, span.column));
                }
                f.read(to);
            }
            Expr::Call {
                callee, args: a, ..
            } => {
                call(callee, a, f);
            }
            Expr::Filter {
                span,
                name,
                args: a,
            } => {
                f.filters.push((name.clone(), span.line, span.column));
                let short = name.strip_prefix('\0').and_then(|n| n.split_once(':'));
                let does = match short {
                    Some((_, name)) => f.shortcode_does(name),
                    None => f.filter_does(Lang::Nunjucks, name, TEXT, COPIES),
                };
                let to = f.through(does, When::Always, &f.to);
                f.given(to, |f| args(a, f));
            }
            Expr::InlineIf {
                cond, body, else_, ..
            } => {
                f.apart(|f| expr(cond, f));
                expr(body, f);
                if let Some(e) = else_ {
                    expr(e, f);
                }
            }
            Expr::Binary {
                op: BinaryOp::Or | BinaryOp::And,
                lhs,
                rhs,
                ..
            } => {
                expr(lhs, f);
                expr(rhs, f);
            }
            Expr::Binary { lhs, rhs, .. } => f.apart(|f| {
                expr(lhs, f);
                expr(rhs, f);
            }),
            Expr::Unary { operand, .. } => f.apart(|f| expr(operand, f)),
            Expr::Compare {
                expr: first, ops, ..
            } => f.apart(|f| {
                expr(first, f);
                for o in ops {
                    expr(&o.expr, f);
                }
            }),
            Expr::Caller { args: a, body, .. } => f.apart(|f| {
                args(a, f);
                nodes(body, f);
            }),
            // Text.
            Expr::Capture(c) => f.apart(|f| nodes(&c.body, f)),
        }
    }
}
