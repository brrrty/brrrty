//! Layouts: the front matter `layout` key, resolved in `_includes` the way
//! 11ty 3.1.8's `TemplateLayoutPathResolver` and `TemplateLayout` do it.
//!
//! - A name is tried as written first, then with each template extension in
//!   11ty's default `templateFormats` order: `liquid`, `md`, `njk`, `html`,
//!   `11ty.js` (and `.cjs`, `.mjs`).
//! - A layout's front matter `layout` names the next layout. The chain's data
//!   is merged farthest first, so the nearest layout wins, and the page's own
//!   data wins over all of it.
//! - Layouts ignore `templateEngineOverride`: `.liquid` runs Liquid,
//!   `.njk` Nunjucks, `.html` the config's `htmlTemplateEngine`, and `.md`
//!   its `markdownTemplateEngine` and then Markdown.
//!
//! Where 11ty crashes or reports only the start of a cycle, Brrrty gives one
//! error naming the file: a cycle names every layout in it, and a folder, a
//! file with no template extension, or a `layout` key that is not a name in
//! a layout are errors at that layout.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brrrty_js::Value;
use brrrty_js::runtime::LoadTime;

use crate::data::{json_text, key_line};
use crate::frontmatter::{Data, split_front_matter_js};
use crate::options::{FormatEngine, TemplateEngines};
use crate::problem::{Problem, codes};
use crate::render::body_line;
use crate::templates::{Compiled, Lang, Langs};

/// What runs on a layout's body.
#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// One template language.
    Template(Compiled),
    /// `.md`: its template language, if any, then Markdown.
    Markdown(Option<Compiled>),
    /// `.html` when `htmlTemplateEngine` is `false`: the body as written.
    Raw,
    /// A JavaScript layout (`.11ty.js`), loaded in the site's Node.
    Js(brrrty_js::runtime::TemplateId),
    /// A layout Brrrty can't render: one that doesn't parse. Its front
    /// matter still joins the page's data and names the next layout, so
    /// the page takes its place in the collections and its content can be
    /// read; writing the page is refused with this problem.
    Unrenderable(Problem),
}

/// A parsed layout file.
#[derive(Debug)]
pub(crate) struct LayoutFile {
    /// Relative to the project root.
    pub shown: PathBuf,
    /// Canonical, to tell layouts apart however they are named.
    pub real: PathBuf,
    pub kind: Kind,
    /// The text after the front matter.
    pub body: String,
    pub data: Data,
    /// Lines in the file before the body.
    pub body_line: usize,
    /// The file line of the front matter `layout` key.
    pub layout_line: Option<usize>,
    /// What loading a JavaScript one waits for.
    pub load: LoadTime,
}

#[derive(Debug, Clone)]
enum Failure {
    /// No file has the name. `tried` lists the paths looked at.
    Missing { tried: Vec<String> },
    /// The name leads outside the input folder.
    Outside,
    /// The file itself is the problem; reported once, at the file.
    File(Problem),
}

/// Why a page's layout chain could not be built.
#[derive(Debug, Clone)]
pub(crate) enum ChainError {
    /// A problem for this page alone.
    Page(Problem),
    /// A problem in a layout file, the same for every page that uses it.
    Layout(Problem),
}

/// Resolves and parses layouts, each once per build.
pub(crate) struct Layouts<'a> {
    langs: &'a Langs<'a>,
    config: TemplateEngines,
    /// Canonical input folder.
    input: PathBuf,
    /// The input folder relative to the project root.
    input_shown: PathBuf,
    /// The layouts folder, relative to the input folder.
    dir: PathBuf,
    /// `addLayoutAlias` aliases.
    aliases: indexmap::IndexMap<String, String>,
    /// The extensions tried after a bare layout name, in `templateFormats` order.
    extensions: Vec<String>,
    cache: Mutex<HashMap<PathBuf, Result<Arc<LayoutFile>, Failure>>>,
    /// `setFrontMatterParsingOptions` with an excerpt: layouts get it too.
    excerpt: Option<crate::options::FrontMatterExcerpt>,
    /// JavaScript layouts loaded in Node, by canonical path: the instance
    /// and its data, or why it can't be used. `None` when JavaScript
    /// doesn't run.
    js: Option<JsLayouts>,
    /// `---js` front matter evaluated beforehand, by canonical path.
    front_js: crate::frontmatter::FrontJs,
    /// The names of the custom extensions (`addExtension`): a layout of one runs in Node, as a
    /// JavaScript layout does.
    custom: Vec<String>,
    /// The config's virtual templates (`addTemplate`), by normalized full path: a layout
    /// lookup finds one as it finds a file, and before a file at the same path.
    virtuals: HashMap<PathBuf, (String, Data)>,
}

/// JavaScript layouts loaded in Node, by canonical path, or why one can't be used.
pub(crate) type JsLayouts = HashMap<PathBuf, Result<JsLayout, Problem>>;

/// A JavaScript layout loaded in Node.
pub(crate) struct JsLayout {
    /// Its instance's id.
    pub id: brrrty_js::runtime::TemplateId,
    pub data: Data,
    pub load: LoadTime,
}

/// The help for a JavaScript template or layout while JavaScript is off.
pub(crate) const JS_OFF_HELP: &str = "JavaScript templates run in your site's own Node: add `config.set_js_data(\"node\");` to brrrty.config.rhai, or build with --js-data=node. Liquid, Nunjucks, Markdown and HTML work without it.";

/// The JavaScript spelling of a front matter value, for messages.
fn shown_value(v: &Value) -> String {
    json_text(v)
}

impl<'a> Layouts<'a> {
    pub fn new(
        langs: &'a Langs<'a>,
        config: TemplateEngines,
        input: PathBuf,
        input_shown: PathBuf,
        dir: PathBuf,
        aliases: indexmap::IndexMap<String, String>,
        extensions: Vec<String>,
    ) -> Layouts<'a> {
        Layouts {
            langs,
            config,
            input,
            input_shown,
            dir,
            aliases,
            extensions,
            cache: Mutex::new(HashMap::new()),
            excerpt: None,
            js: None,
            front_js: Default::default(),
            custom: Vec::new(),
            virtuals: HashMap::new(),
        }
    }

    /// Add a virtual template at `rel` (relative to the input folder) that layouts can be
    /// looked up in.
    pub fn add_virtual(&mut self, rel: &Path, content: String, data: Data) {
        self.virtuals.insert(self.full(rel), (content, data));
    }

    /// Whether `file`, as [`Layouts::find_file`] gave it, is a virtual template.
    pub fn is_virtual(&self, file: &Path) -> bool {
        self.virtuals.contains_key(file)
    }

    /// The text of `file`, as [`Layouts::files`] gave it, when it is a virtual template.
    pub fn virtual_text(&self, file: &Path) -> Option<&str> {
        self.virtuals.get(file).map(|(text, _)| text.as_str())
    }

    /// The `layout` the front matter and data of `file` name.
    pub fn parent_of(&self, file: &Path) -> Option<String> {
        let (text, data) = match self.virtuals.get(file) {
            Some((text, data)) => (text.clone(), Some(data)),
            None => (fs::read_to_string(file).ok()?, None),
        };
        let (mut front, _) =
            crate::frontmatter::split_front_matter_js(&text, &self.front_js, file).ok()?;
        if let Some(data) = data {
            front.extend(data.clone());
        }
        match front.get("layout") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.to_string()),
            // value-wildcard-ok: only a string names a layout; `chain` reports any other value
            _ => None,
        }
    }

    fn full(&self, rel: &Path) -> PathBuf {
        crate::options::normalize(&self.input.join(rel))
    }

    /// Keep the custom extensions (`addExtension`) the config added.
    pub fn set_custom_extensions(&mut self, custom: Vec<String>) {
        self.custom = custom;
    }

    /// Whether `name` is a file of a custom extension.
    pub fn is_custom(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        crate::options::first_extension(&name, self.custom.iter().map(String::as_str))
            .is_some_and(|ext| self.custom.iter().any(|c| c == ext))
    }

    /// The custom `htmlTemplateEngine`'s index, when `name` is an HTML file it runs on.
    pub fn custom_html(&self, name: &str) -> Option<usize> {
        match self.config.html {
            FormatEngine::Custom(i) if name.to_lowercase().ends_with(".html") => Some(i),
            FormatEngine::Custom(_) | FormatEngine::Lang(_) | FormatEngine::Off => None,
        }
    }

    /// Applies the front matter excerpt option to layouts.
    pub fn set_excerpt(&mut self, excerpt: Option<crate::options::FrontMatterExcerpt>) {
        self.excerpt = excerpt;
    }

    /// Every JavaScript layout file in the layouts folder (`.11ty.js`,
    /// `.cjs`, `.mjs`), in path order: they load with the data, before any
    /// page asks for one.
    pub fn js_files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![self.input.join(&self.dir)];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                match e.file_type() {
                    Ok(t) if t.is_dir() => stack.push(path),
                    Ok(_) => {
                        let name = e.file_name();
                        let name = name.to_string_lossy();
                        if crate::page::without_js_extension(&name).is_some()
                            || self.is_custom(&name)
                            || self.custom_html(&name).is_some()
                        {
                            out.push(path);
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        out.sort();
        out
    }

    /// The file `name` resolves to, as [`Layouts::chain`] would find it,
    /// without parsing or caching it: `None` when there is none.
    pub fn find_file(&self, name: &str) -> Option<PathBuf> {
        let name = self.aliases.get(name).map_or(name, String::as_str);
        let rel = self.in_dir(name)?;
        let mut candidates = vec![rel.clone()];
        for ext in &self.extensions {
            let mut with = rel.as_os_str().to_os_string();
            with.push(format!(".{ext}"));
            candidates.push(PathBuf::from(with));
        }
        candidates
            .into_iter()
            .map(|c| self.full(&c))
            .find(|c| self.is_virtual(c) || c.exists())
            .filter(|c| self.is_virtual(c) || c.is_file())
    }

    /// Every file and virtual template in the layouts folder, in path order, without the files
    /// a virtual template replaces.
    pub fn files(&self) -> Vec<PathBuf> {
        let dir = self.full(&self.dir);
        let mut out: Vec<PathBuf> = self
            .virtuals
            .keys()
            .filter(|p| p.starts_with(&dir))
            .cloned()
            .collect();
        let mut stack = vec![self.input.join(&self.dir)];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                match e.file_type() {
                    Ok(t) if t.is_dir() => stack.push(e.path()),
                    Ok(_) => {
                        let path = e.path();
                        if !self.is_virtual(&crate::options::normalize(&path)) {
                            out.push(path);
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        out.sort();
        out
    }

    /// The `---js` front matter of layouts and pages, evaluated.
    pub fn front_js(&self) -> &crate::frontmatter::FrontJs {
        &self.front_js
    }

    /// Keep the `---js` front matter of layouts and pages, evaluated.
    pub fn set_front_js(&mut self, table: crate::frontmatter::FrontJs) {
        self.front_js = table;
    }

    /// The JavaScript layouts as loaded, by canonical path.
    pub fn set_js(&mut self, js: JsLayouts) {
        self.js = Some(js);
    }

    /// How many folders the layouts folder climbs out of the input folder
    /// (`../src` is 1).
    fn climb(&self) -> usize {
        self.dir
            .components()
            .take_while(|c| matches!(c, std::path::Component::ParentDir))
            .count()
    }

    /// The folder layouts must stay inside: the input folder, or the
    /// folder the layouts folder climbs up to.
    fn boundary(&self) -> PathBuf {
        let mut up = self.input.clone();
        for _ in 0..self.climb() {
            up.pop();
        }
        up
    }

    /// `name` in the layouts folder, relative to the input folder, with `..`
    /// resolved; `None` when it leaves the boundary. Like 11ty, a leading `/`
    /// does not make the name absolute: it is joined onto the folder.
    fn in_dir(&self, name: &str) -> Option<PathBuf> {
        let climb = self.climb();
        // Parts below the boundary, after the folder's leading `..`.
        let mut parts: Vec<String> = self
            .dir
            .components()
            .skip(climb)
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        for part in name.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                p => parts.push(p.to_string()),
            }
        }
        let mut out: PathBuf = std::iter::repeat_n("..", climb).collect();
        out.extend(parts);
        Some(out)
    }

    /// The layouts folder, relative to the project root.
    pub fn dir_shown(&self) -> PathBuf {
        crate::options::normalize(&self.input_shown.join(&self.dir))
    }

    /// The layout chain for a page whose front matter has `layout: name`,
    /// nearest layout first. `page` is the page's root-relative path and
    /// `page_text` its whole source, for the line of its `layout` key.
    pub fn chain(
        &self,
        name: &str,
        page: &Path,
        page_text: &str,
    ) -> Result<Vec<Arc<LayoutFile>>, ChainError> {
        // Each layout with the name its referrer used for it.
        let mut chain: Vec<(Arc<LayoutFile>, String)> = Vec::new();
        let mut name = name.to_string();
        loop {
            let layout = match self.resolve(&name) {
                Ok(l) => l,
                Err(Failure::File(p)) => return Err(ChainError::Layout(p)),
                Err(failure) => {
                    let (code, message, help) = match failure {
                        Failure::Missing { tried } => (
                            codes::LAYOUT_MISSING,
                            format!("layout `{name}` not found"),
                            format!(
                                "layouts are looked up in {}; tried: {}; a name without an extension only matches the formats in `templateFormats`, so name the file's extension to use another format",
                                self.dir_shown().display(),
                                tried.join(", ")
                            ),
                        ),
                        _ => (
                            codes::LAYOUT_INVALID,
                            format!("layout `{name}` is outside the input folder"),
                            "keep layouts inside the input folder, usually in _includes"
                                .to_string(),
                        ),
                    };
                    let p = Problem::error(code, message).with_help(help);
                    return Err(match chain.last() {
                        None => ChainError::Page(at_line(
                            p.with_path(page),
                            key_line(page_text, "layout"),
                        )),
                        Some((from, _)) => {
                            ChainError::Layout(at_line(p.with_path(&from.shown), from.layout_line))
                        }
                    });
                }
            };
            if let Some(start) = chain.iter().position(|(l, _)| l.real == layout.real) {
                return Err(ChainError::Layout(cycle(&chain[start..], &name)));
            }
            let next = layout.data.get("layout").cloned();
            chain.push((layout.clone(), name));
            match next {
                None => break,
                Some(Value::String(s)) if !s.is_empty() => name = s.to_string(),
                Some(other) => {
                    return Err(ChainError::Layout(at_line(
                        Problem::error(
                            codes::LAYOUT_INVALID,
                            format!(
                                "`layout: {}` in a layout must name another layout",
                                shown_value(&other)
                            ),
                        )
                        .with_path(&layout.shown)
                        .with_help("remove the `layout` line to end the layout chain here"),
                        layout.layout_line,
                    )));
                }
            }
        }
        Ok(chain.into_iter().map(|(l, _)| l).collect())
    }

    fn resolve(&self, name: &str) -> Result<Arc<LayoutFile>, Failure> {
        // An alias stands for a file's name; names are relative to the
        // layouts folder, which is inside the input folder.
        let name = self.aliases.get(name).map_or(name, String::as_str);
        let rel = self.in_dir(name).ok_or(Failure::Outside)?;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = cache.get(&rel) {
            return found.clone();
        }
        // Parsing while holding the lock keeps every layout parsed once;
        // layouts are few and small.
        let result = self.load(&rel);
        cache.insert(rel, result.clone());
        result
    }

    fn load(&self, rel: &Path) -> Result<Arc<LayoutFile>, Failure> {
        let mut tried = Vec::new();
        let mut candidates = vec![rel.to_path_buf()];
        for ext in &self.extensions {
            let mut with = rel.as_os_str().to_os_string();
            with.push(format!(".{ext}"));
            candidates.push(PathBuf::from(with));
        }
        let Some(found) = candidates.into_iter().find(|c| {
            tried.push(self.input_shown.join(c).display().to_string());
            // 11ty's check counts folders too.
            let full = self.full(c);
            self.is_virtual(&full) || full.exists()
        }) else {
            return Err(Failure::Missing { tried });
        };
        let shown = self.input_shown.join(&found);
        let file = |code, message: String, help: &str| {
            Failure::File(
                Problem::error(code, message)
                    .with_path(&shown)
                    .with_help(help),
            )
        };
        let full = self.full(&found);
        let virt = self.virtuals.get(&full);
        if virt.is_none() && full.is_dir() {
            return Err(file(
                codes::LAYOUT_INVALID,
                format!("layout {} is a folder", shown.display()),
                "name a layout file, like `layout: name` for _includes/name.liquid",
            ));
        }
        // A virtual template is no file: its path stands for itself.
        let real = match virt {
            Some(_) => full.clone(),
            None => full.canonicalize().map_err(|e| {
                file(
                    codes::LAYOUT_INVALID,
                    format!("cannot read layout: {e}"),
                    "check the file's permissions",
                )
            })?,
        };
        if !real.starts_with(self.boundary()) {
            return Err(file(
                codes::LAYOUT_INVALID,
                format!(
                    "layout {} links to a file outside the input folder",
                    shown.display()
                ),
                "keep layouts inside the input folder, usually in _includes",
            ));
        }
        let lower = found.to_string_lossy().to_lowercase();
        let in_node = [".11ty.js", ".11ty.cjs", ".11ty.mjs", ".webc"]
            .iter()
            .any(|x| lower.ends_with(x))
            || self.is_custom(&lower)
            || self.custom_html(&lower).is_some();
        if virt.is_some() && in_node {
            return Err(file(
                codes::LAYOUT_UNSUPPORTED,
                format!(
                    "layout {} is a virtual template (`addTemplate`) in a language Brrrty only runs from a file",
                    shown.display()
                ),
                "Write it as .liquid, .njk, .md or .html, or make it a file.",
            ));
        }
        // An extension the config added wins over Brrrty's own engine of that name, as for a
        // page: eleventy-plugin-webc compiles `.webc` with one, which has the site's components.
        let language = if self.is_custom(&lower)
            || self.custom_html(&lower).is_some()
            || [".11ty.js", ".11ty.cjs", ".11ty.mjs"]
                .iter()
                .any(|x| lower.ends_with(x))
        {
            return match self.js.as_ref().and_then(|js| js.get(&real)) {
                Some(Ok(JsLayout { id, data, load })) => Ok(Arc::new(LayoutFile {
                    shown,
                    real,
                    kind: Kind::Js(*id),
                    body: String::new(),
                    data: data.clone(),
                    body_line: 0,
                    layout_line: None,
                    load: *load,
                })),
                Some(Err(p)) => Err(Failure::File(p.clone())),
                None if self.js.is_some() => Err(file(
                    codes::LAYOUT_UNSUPPORTED,
                    "this JavaScript layout is named in a way Brrrty didn't follow before the pages loaded, so it wasn't loaded".to_string(),
                    "Name it with `layout` in front matter, a data file or a layout's data. This is a gap in Brrrty; please report it.",
                )),
                None => Err(file(
                    codes::LAYOUT_UNSUPPORTED,
                    "this JavaScript layout doesn't run while JavaScript is off".to_string(),
                    JS_OFF_HELP,
                )),
            };
        } else if lower.ends_with(".liquid") {
            Language::Template(Some(Lang::Liquid))
        } else if lower.ends_with(".njk") {
            Language::Template(Some(Lang::Nunjucks))
        } else if lower.ends_with(".webc") {
            Language::Template(Some(Lang::Webc))
        } else if lower.ends_with(".html") {
            match self.config.html {
                FormatEngine::Lang(l) => Language::Template(Some(l)),
                FormatEngine::Off => Language::Template(None),
                // Loaded in Node, above.
                FormatEngine::Custom(_) => unreachable!("a custom HTML layout is loaded in Node"),
            }
        } else if lower.ends_with(".md") {
            match self.config.markdown {
                FormatEngine::Lang(l) => Language::Markdown(Some(l)),
                FormatEngine::Off => Language::Markdown(None),
                FormatEngine::Custom(_) => {
                    return Err(file(
                        codes::LAYOUT_UNSUPPORTED,
                        "a Markdown layout runs through the custom `markdownTemplateEngine`, which Brrrty only runs on Markdown pages' own text".to_string(),
                        "Write the layout as .liquid, .njk or .html.",
                    ));
                }
            }
        } else {
            return Err(file(
                codes::LAYOUT_INVALID,
                format!("layout {} has no template file extension", shown.display()),
                "rename it to end in .liquid, .njk, .md or .html",
            ));
        };
        let text = match virt {
            Some((content, _)) => content.clone(),
            None => fs::read(&real)
                .map_err(|e| {
                    file(
                        codes::TEMPLATE_UNREADABLE,
                        format!("cannot read layout: {e}"),
                        "check the file's permissions",
                    )
                })
                .and_then(|b| {
                    String::from_utf8(b).map_err(|_| {
                        file(
                            codes::TEMPLATE_NOT_UTF8,
                            "layout is not valid UTF-8".to_string(),
                            "save the file as UTF-8",
                        )
                    })
                })?,
        };
        let (mut data, body) = split_front_matter_js(&text, &self.front_js, &real)
            .map_err(|p| Failure::File(p.with_path(&shown)))?;
        let body_line = body_line(&text, body);
        let excerpted = self
            .excerpt
            .as_ref()
            .map(|opts| crate::frontmatter::apply_excerpt(&mut data, &text, body, opts))
            .transpose()
            .map_err(|p| Failure::File(p.with_path(&shown)))?
            .flatten();
        let body = excerpted.as_deref().unwrap_or(body);
        if let Some((_, over)) = virt {
            // `Object.assign(frontMatterData, virtualTemplateData)`.
            data.extend(over.clone());
        }
        // A layout that doesn't parse still has its data: it only refuses
        // writing its pages.
        let compile = |lang: Lang| {
            self.langs
                .compile(lang, &shown.display().to_string(), Some(&real), body)
                .map_err(|e| {
                    Kind::Unrenderable(self.langs.problem(&e, shown.clone(), body_line, None))
                })
        };
        let kind = match language {
            Language::Template(Some(lang)) => compile(lang).map_or_else(|k| k, Kind::Template),
            Language::Template(None) => Kind::Raw,
            Language::Markdown(Some(lang)) => {
                compile(lang).map_or_else(|k| k, |t| Kind::Markdown(Some(t)))
            }
            Language::Markdown(None) => Kind::Markdown(None),
        };
        Ok(Arc::new(LayoutFile {
            layout_line: key_line(&text, "layout"),
            load: LoadTime::Known,
            shown,
            real,
            kind,
            body: body.to_string(),
            data,
            body_line,
        }))
    }
}

/// What runs on a layout file: a template language (`None` for `.html`
/// with no `htmlTemplateEngine`), or Markdown after one.
enum Language {
    Template(Option<Lang>),
    Markdown(Option<Lang>),
}

impl LayoutFile {
    /// Why Brrrty can't render this layout, if it can't.
    pub fn unrenderable(&self) -> Option<&Problem> {
        match &self.kind {
            Kind::Unrenderable(p) => Some(p),
            _ => None,
        }
    }
}

fn at_line(p: Problem, line: Option<usize>) -> Problem {
    match line {
        Some(l) => p.at(l, 1),
        None => p,
    }
}

/// The error for a cycle: `members` are the layouts in it, each with the
/// name it was reached by, and `back` is the name the last one uses for the
/// first. The cycle is shown from its first file in path order, so every
/// page that runs into it gets the same error.
fn cycle(members: &[(Arc<LayoutFile>, String)], back: &str) -> Problem {
    let k = members.len();
    // How each member is named by the one before it in the cycle.
    let names: Vec<&str> = (0..k)
        .map(|j| if j == 0 { back } else { members[j].1.as_str() })
        .collect();
    let start = (0..k)
        .min_by(|a, b| members[*a].0.shown.cmp(&members[*b].0.shown))
        .unwrap_or(0);
    let order: Vec<usize> = (0..k).map(|j| (start + j) % k).collect();
    let mut chain: Vec<&str> = order.iter().map(|&j| names[j]).collect();
    chain.push(names[start]);
    let last = &members[order[k - 1]].0;
    at_line(
        Problem::error(
            codes::LAYOUT_CYCLE,
            format!("layout cycle: {}", chain.join(" -> ")),
        )
        .with_path(&last.shown)
        .with_help("remove or change one `layout` line in the cycle"),
        last.layout_line,
    )
}
