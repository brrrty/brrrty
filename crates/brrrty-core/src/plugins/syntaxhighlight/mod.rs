//! `@11ty/eleventy-plugin-syntaxhighlight` 5.0.2 (and 5.0.1, 5.0.0, 4.2.0, 3.2.2 and
//! 2.0.3, [`Options::for_version`]): Markdown fences and the
//! Liquid `{% highlight %}` tag, highlighted with Prism 1.30.0
//! ([`brrrty_prism`]).
//!
//! The plugin's files, and where each lives here:
//!
//! - `markdownSyntaxHighlightOptions.js` is [`Page::markdown`], markdown-it's
//!   `highlight` option on 11ty's own instance (not on one a config makes);
//! - `HighlightPairedShortcode.js` is [`Page::paired`], and
//!   `LiquidHighlightTag.js` is [`SyntaxHighlight::liquid_tag`];
//! - `PrismLoader.js` and `PrismNormalizeAlias.js` are [`Page::loader`] and
//!   [`normalize`];
//! - `HighlightLines.js` and `HighlightLinesGroup.js` are in [`lines`];
//! - `getAttributes.js` is [`attributes`].
//!
//! Prism's `Prism.languages` is one object for the whole build in 11ty: a
//! language is there once any page loaded it, and a hook that looks one up
//! sees whatever pages rendered first. Brrrty knows what is surely there
//! (what Prism starts with, the `languages` option, and what this page
//! loaded so far, with everything each load brings), and refuses output
//! that would depend on the rest. A language Brrrty doesn't have can also
//! change the grammars of ones it has, for every page rendered after; see
//! [`scan`].
//!
//! The site's own markdown-it highlights in Node, with the installed plugin and
//! its Prism, which does have the changed grammars: what it gives is right when
//! it is given the pages in 11ty's order (`content.rs` sees to that).

mod lines;
pub mod scan;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brrrty_js::Value;
use brrrty_js::functions::{Highlighted, HighlightedGuard, MarkdownReloads, PrismLoad, PrismStep};
use brrrty_prism::grammar::{GrammarId, Grammars, grammars, grammars_1_23};
use brrrty_prism::{AllLoaded, Languages, Refusal};

use lines::HighlightLinesGroup;

/// Why code can't be highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Brrrty can't reproduce what 11ty writes here.
    Unsupported(String),
    /// The plugin throws here, which stops 11ty's build.
    Thrown(String),
}

impl Error {
    /// The problem code, the message about `subject` (what couldn't be highlighted, such as
    /// "this `{% highlight %}`") and the help. Every place that reports one of these uses it.
    pub(crate) fn parts(&self, subject: &str) -> (&'static str, String, &'static str) {
        use crate::problem::codes;
        match self {
            Error::Unsupported(why) => (
                codes::SYNTAX_HIGHLIGHT_UNSUPPORTED,
                format!("{subject} can't be highlighted the way 11ty highlights it: {why}"),
                crate::render::HIGHLIGHT_HELP,
            ),
            Error::Thrown(why) => (
                codes::SYNTAX_HIGHLIGHT_FAILED,
                format!("the syntax highlighting plugin fails on {subject}: {why}"),
                crate::render::HIGHLIGHT_THROWN_HELP,
            ),
        }
    }
}

/// HTML attributes for `<pre>` or `<code>` (`preAttributes`,
/// `codeAttributes`), in JavaScript's key order. `None` is a falsy option:
/// only the language class.
pub type Attributes = Option<Vec<(String, Value)>>;

/// When the plugin loads Prism's diff-highlight plugin, which rewrites `diff` and `diff-<x>`
/// blocks line by line. It is there for every page rendered after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffPlugin {
    /// 2.0: never, and it has no `diff-` languages.
    Never,
    /// 5.0.1 and later: up front.
    Always,
    /// 5.0.0: at the first `diff-` language.
    OnDiffLanguage,
    /// 4.2 and 3.2: at the first `diff-` language, unless `diff` itself was loaded before.
    UnlessDiffLoaded,
}

impl DiffPlugin {
    /// What highlighting in `language` (without line numbers) does to the diff blocks of pages
    /// rendered after it, as a [`scan::Mutated`] key.
    fn leaves(self, language: &str) -> Option<&'static str> {
        let prefixed = language.starts_with("diff-");
        match self {
            DiffPlugin::Never | DiffPlugin::Always => None,
            DiffPlugin::OnDiffLanguage => prefixed.then_some(scan::DIFF_PLUGIN),
            DiffPlugin::UnlessDiffLoaded if loads_diff(language) => Some(scan::DIFF_LOADED),
            DiffPlugin::UnlessDiffLoaded => prefixed.then_some(scan::DIFF_PLUGIN),
        }
    }

    /// The [`scan::Mutated`] key that decides, when another page leaves it, whether `language`
    /// is highlighted with the diff plugin.
    fn depends_on(self, language: &str) -> Option<&'static str> {
        let prefixed = language.starts_with("diff-");
        match self {
            DiffPlugin::Never | DiffPlugin::Always => None,
            DiffPlugin::OnDiffLanguage => (language == "diff").then_some(scan::DIFF_PLUGIN),
            DiffPlugin::UnlessDiffLoaded if loads_diff(language) => Some(scan::DIFF_PLUGIN),
            DiffPlugin::UnlessDiffLoaded => prefixed.then_some(scan::DIFF_LOADED),
        }
    }

    /// Whether Prism has the diff plugin when it highlights `language`, once no other page
    /// leaves what it [depends on](Self::depends_on).
    fn loaded_for(self, language: &str) -> bool {
        match self {
            DiffPlugin::Never => false,
            DiffPlugin::Always => true,
            DiffPlugin::OnDiffLanguage => language.starts_with("diff-"),
            DiffPlugin::UnlessDiffLoaded => language.starts_with("diff-") && !loads_diff(language),
        }
    }
}

/// Whether the plugin loads Prism's `diff` grammar as `language`'s own (`diff`, `diff-diff`).
fn loads_diff(language: &str) -> bool {
    normalize(language.strip_prefix("diff-").unwrap_or(language)) == "diff"
}

/// When the plugin gives JavaScript templates its `highlight` function
/// (`addJavaScriptFunction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsFunction {
    /// 5.0 and later.
    Always,
    /// 4.2: only when `templateFormats` has `11ty.js`.
    WithFormat,
    /// 3.2.
    Never,
}

/// What the plugin's Liquid `{% highlight %}` tag writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidTag {
    Highlights,
    /// 2.0's joins its tokens' `raw`, which liquidjs 9 and later don't set: it
    /// highlights nothing.
    Empty,
    /// 2.0's with the older liquidjs of 11ty 0.x, which Brrrty doesn't have.
    Unsupported,
}

/// The options 5.0.1 and later read, by 11ty's names.
const READ_BY_5: &[&str] = &[
    "lineSeparator",
    "alwaysWrapLineHighlights",
    "preAttributes",
    "codeAttributes",
    "trim",
    "templateFormats",
    "errorOnInvalidLanguage",
    "languages",
];

/// The Prism a version of the plugin can be installed with, for one that takes more than those
/// Brrrty has the grammars of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrismNeed {
    /// The range of `prismjs` in the plugin's package.json.
    pub range: &'static str,
    /// How the versions Brrrty has the grammars of start.
    pub known: &'static [&'static str],
}

/// The plugin's options, as `Object.assign` leaves them over its defaults.
#[derive(Debug, Clone)]
pub struct Options {
    /// The options the version reads, by 11ty's names: any other a config gives does nothing.
    /// Set by the version, like [`Options::takes_prism`].
    pub reads: &'static [&'static str],
    /// `None` when any Prism the plugin takes is one Brrrty has the grammars of.
    pub prism: Option<PrismNeed>,
    /// When JavaScript templates get `this.highlight`. Set by the version.
    pub js_function: JsFunction,
    /// When Prism's diff plugin loads. Set by the version, like the next two.
    pub diff_plugin: DiffPlugin,
    /// 5.0.1 gives a `diff-` language an empty grammar: the code is only escaped.
    pub empty_diff_grammar: bool,
    /// 4.2 and earlier drop a Markdown fence's last line even when it isn't empty.
    pub drops_last_line: bool,
    /// 4.0 and later: a `class` in the attributes replaces the language's. 3.2 always writes
    /// the language's class first, then every attribute.
    pub merges_class: bool,
    /// 4.0 and later: `njk` and `nunjucks` are `jinja2`.
    pub nunjucks_aliases: bool,
    /// 3.2 and 2.0 split a tag's code on `\n` alone, so a `\r` stays on its line.
    pub keeps_carriage_returns: bool,
    /// 2.0 looks up `Prism.languages` under the name as written, and has no `diff-`
    /// languages.
    pub looks_up_written_name: bool,
    /// 2.0 gives Prism no language name in a tag, so the hooks that check it (templating
    /// languages, JSX) don't run there.
    pub tag_without_language: bool,
    /// What Liquid's `{% highlight %}` does.
    pub liquid_tag: LiquidTag,
    /// The grammars of the installed Prism ([`Options::with_installed`]).
    pub grammars: &'static Grammars,
    /// `lineSeparator`: what joins the lines; empty means `<br>`.
    pub line_separator: String,
    pub error_on_invalid_language: bool,
    pub always_wrap_line_highlights: bool,
    pub pre_attributes: Attributes,
    pub code_attributes: Attributes,
    /// `trim`: whether `{% highlight %}` trims its code a second time.
    pub trim: bool,
    /// `languages`: loaded when the plugin is added.
    pub languages: Vec<String>,
    /// `templateFormats`, as a list (a string is a list of one; anything
    /// that isn't a string never matches). `None` is the default, every
    /// format.
    pub template_formats: Option<Vec<String>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            reads: READ_BY_5,
            prism: None,
            js_function: JsFunction::Always,
            diff_plugin: DiffPlugin::Always,
            empty_diff_grammar: false,
            drops_last_line: false,
            merges_class: true,
            nunjucks_aliases: true,
            keeps_carriage_returns: false,
            looks_up_written_name: false,
            tag_without_language: false,
            liquid_tag: LiquidTag::Highlights,
            grammars: grammars(),
            line_separator: "\n".into(),
            error_on_invalid_language: false,
            always_wrap_line_highlights: false,
            pre_attributes: Some(Vec::new()),
            code_attributes: Some(Vec::new()),
            trim: true,
            languages: Vec::new(),
            template_formats: None,
        }
    }
}

impl Options {
    /// The defaults and behavior of the installed plugin's exact `version`; `None` for one
    /// Brrrty doesn't have. 4.2, 3.2 and 2.0 join lines with `<br>` and always throw on a
    /// language Prism doesn't have.
    pub fn for_version(version: &str) -> Option<Self> {
        let latest = Self::default();
        Some(match version {
            "2.0.3" => Self {
                reads: &["templateFormats"],
                prism: Some(PrismNeed {
                    range: "^1.15.0",
                    known: &["1.23.0", "1.29.", "1.30."],
                }),
                diff_plugin: DiffPlugin::Never,
                looks_up_written_name: true,
                tag_without_language: true,
                liquid_tag: LiquidTag::Empty,
                always_wrap_line_highlights: true,
                ..Self::for_version("3.2.2")?
            },
            "3.2.2" => Self {
                // Brrrty's grammars are 1.30's, which 1.29 shares.
                prism: Some(PrismNeed {
                    range: "^1.26.0",
                    known: &["1.29.", "1.30."],
                }),
                js_function: JsFunction::Never,
                merges_class: false,
                nunjucks_aliases: false,
                keeps_carriage_returns: true,
                ..Self::for_version("4.2.0")?
            },
            "4.2.0" => Self {
                reads: &[
                    "lineSeparator",
                    "alwaysWrapLineHighlights",
                    "preAttributes",
                    "codeAttributes",
                    "trim",
                    "templateFormats",
                ],
                js_function: JsFunction::WithFormat,
                diff_plugin: DiffPlugin::UnlessDiffLoaded,
                drops_last_line: true,
                line_separator: "<br>".into(),
                error_on_invalid_language: true,
                ..latest
            },
            "5.0.0" => Self {
                reads: &[
                    "lineSeparator",
                    "alwaysWrapLineHighlights",
                    "preAttributes",
                    "codeAttributes",
                    "trim",
                    "templateFormats",
                    "errorOnInvalidLanguage",
                ],
                diff_plugin: DiffPlugin::OnDiffLanguage,
                ..latest
            },
            "5.0.1" => Self {
                empty_diff_grammar: true,
                ..latest
            },
            "5.0.2" => latest,
            _ => return None,
        })
    }

    /// Whether the version gives 11ty's output with Prism `version` installed.
    pub fn takes_prism(&self, version: &str) -> bool {
        self.prism
            .is_none_or(|need| need.known.iter().any(|p| version.starts_with(p)))
    }

    /// [`Options::for_version`] for a plugin installed with `prism` and `eleventy`, as far
    /// as they are known. Only 2.0 depends on them: Prism 1.23.0 has grammars of its own,
    /// and 11ty 0.x has a liquidjs that its Liquid tag reads differently.
    pub fn for_installed(
        version: &str,
        prism: Option<&str>,
        eleventy: Option<&str>,
    ) -> Option<Self> {
        let mut options = Self::for_version(version)?;
        options.installed(prism, eleventy);
        Some(options)
    }

    /// [`Options::for_installed`] on options already made.
    pub fn installed(&mut self, prism: Option<&str>, eleventy: Option<&str>) {
        if self.liquid_tag == LiquidTag::Highlights {
            return;
        }
        if prism == Some("1.23.0") {
            self.grammars = grammars_1_23();
        }
        if eleventy.is_some_and(|v| v.starts_with("0.")) {
            self.liquid_tag = LiquidTag::Unsupported;
        }
    }

    /// `hasTemplateFormat(options.templateFormats, format)`.
    pub fn has_format(&self, format: &str) -> bool {
        match &self.template_formats {
            None => true,
            Some(list) => list.iter().any(|f| f == "*" || f == format),
        }
    }
}

/// The plugin as a config added it.
#[derive(Debug, Clone)]
pub struct SyntaxHighlight {
    pub options: Options,
    /// What `Prism.languages` surely has once the plugin is added.
    loaded: HashSet<String>,
    /// The grammars another page could change ([`scan`]).
    mutated: Arc<scan::Mutated>,
    /// Every language highlighted with that changes grammars, as the
    /// build asked for it: a check on the scan.
    asked: Arc<Mutex<Vec<scan::Found>>>,
    /// The YAML loaded outside a page's own content.
    yaml: Arc<YamlLoads>,
    /// How often the site's own markdown-it was given Markdown with fences.
    library: Arc<AtomicUsize>,
    /// Brrrty highlighted a tag's code itself: the Prism in Node, which the site's markdown-it
    /// uses, hasn't loaded what 11ty's has.
    native: Arc<AtomicBool>,
}

impl SyntaxHighlight {
    /// The plugin with `options`: `Err` when a language it loads is one
    /// Brrrty doesn't have.
    pub fn new(options: Options) -> Result<Self, String> {
        let mut plugin = Self {
            options,
            loaded: HashSet::new(),
            mutated: Arc::default(),
            asked: Arc::default(),
            yaml: Arc::default(),
            library: Arc::default(),
            native: Arc::default(),
        };
        plugin.loaded = plugin.options.grammars.base_keys.iter().cloned().collect();
        let mut page = plugin.page();
        // `PrismLoader(language)`, without the options.
        page.error_on_invalid = false;
        for language in &plugin.options.languages {
            page.loader(language).map_err(|e| match e {
                Error::Unsupported(why) | Error::Thrown(why) => {
                    format!(
                        "add_plugin(\"syntaxhighlight\", ...): `languages` has `{language}`: {why}"
                    )
                }
            })?;
        }
        let loaded = page.state.keys;
        plugin.loaded = loaded;
        Ok(plugin)
    }

    /// The plugin for a build where the files `found` name languages that
    /// change grammars: highlighting with one of those is refused.
    pub fn with_mutations(&self, found: &[scan::Found]) -> Self {
        Self {
            mutated: Arc::new(scan::by_key(found)),
            asked: Arc::default(),
            yaml: Arc::default(),
            library: Arc::default(),
            native: Arc::default(),
            ..self.clone()
        }
    }

    /// The languages pages asked to highlight in that change a grammar the
    /// scan didn't know would change: a language from data or a template,
    /// which no file names. Output written with this plugin would be
    /// wrong; the build is redone with them.
    pub fn unforeseen(&self) -> Vec<scan::Found> {
        let asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        asked
            .iter()
            .filter(|f| f.keys.iter().any(|k| !self.mutated.contains_key(k)))
            .cloned()
            .collect()
    }

    /// The YAML loaded outside a page's own content.
    pub(crate) fn yaml_loads(&self) -> &YamlLoads {
        &self.yaml
    }

    /// Highlighting for one page: what it loads is known to be loaded for
    /// the rest of it.
    pub fn page(&self) -> Page<'_> {
        Page {
            options: &self.options,
            asked: &self.asked,
            yaml: &self.yaml,
            native: &self.native,
            at: None,
            unplaced: scan::Place::Tag,
            error_on_invalid: self.options.error_on_invalid_language,
            fence: None,
            tag: false,
            state: State {
                g: self.options.grammars,
                keys: self.loaded.clone(),
                added: HashMap::new(),
                mutated: self.mutated.clone(),
                no_yaml: false,
                diff_plugin: true,
            },
        }
    }

    /// Checks Markdown that the site's own markdown-it is about to highlight, with the installed
    /// plugin, for fences that depend on the pages rendered before. One that does because another
    /// page loads Prism's diff plugin is refused. So is one whose grammar another page changes,
    /// but in a page's content that is only recorded ([`Record::library`]): it is right if the
    /// pages turn out to have rendered in 11ty's order. It also notes what each fence changes for
    /// other pages.
    ///
    /// Gives whether YAML is loaded for front matter in `source`, until `source` loads it itself
    /// (see [`Self::library_rendered`]).
    pub fn library_markdown(&self, source: &str, file: &Path) -> Result<bool, (String, Error)> {
        let mut page = self.page();
        page.at(file, 0);
        // Its templates have run, so no tag takes a line break any more.
        let fences = scan::fences(source, false);
        let yaml = !page.no_yaml();
        if fences.is_empty() {
            return Ok(yaml);
        }
        let mut refused = None;
        for (_, info) in fences {
            let language = info.split('/').next().unwrap_or("");
            let named = |e| (language.to_string(), e);
            page.diff_order(language).map_err(named)?;
            if refused.is_none() {
                refused = page.unchanged_grammar(language).map_err(named).err();
            }
        }
        let place = self.library.fetch_add(1, Ordering::Relaxed);
        RECORD.with(|r| match r.borrow_mut().as_mut() {
            Some(rec) => {
                rec.library.push(LibraryRender { place, refused });
                Ok(yaml)
            }
            None => refused.map_or(Ok(yaml), Err),
        })
    }

    /// Records what the site's own markdown-it `highlighted` in the Markdown that
    /// [`Self::library_markdown`] let through, as highlighting it here does.
    ///
    /// Gives how often a code block in a page's content has its class before any page. A layout is
    /// rendered after all content, in Node as in 11ty, so there it is right as Node wrote it.
    pub fn library_rendered(
        &self,
        highlighted: &[Highlighted],
        file: &Path,
    ) -> Result<Option<usize>, (String, Error)> {
        let mut times = None;
        for h in highlighted {
            RECORD.with(|r| match r.borrow_mut().as_mut() {
                Some(rec) => {
                    if let Some(reloads) = &h.reloads {
                        times = Some(reloads.times);
                    }
                    rec.follow_steps(h);
                }
                None => self.yaml.note_steps(h.steps.clone()),
            });
            if let Some((language, _)) = &h.front_matter {
                let mut page = self.page();
                page.at(file, 0);
                page.fence = Some(language.clone());
                page.front_matter(page.no_yaml())
                    .map_err(|e| (language.clone(), e))?;
            }
            if h.asked_yaml {
                RECORD.with(|r| match r.borrow_mut().as_mut() {
                    Some(rec) => rec.maybe_yaml |= !rec.loaded_yaml,
                    None => self.yaml.note(),
                });
            }
            if h.loaded_yaml {
                RECORD.with(|r| match r.borrow_mut().as_mut() {
                    Some(rec) => {
                        rec.loaded_yaml = true;
                        rec.node_yaml = true;
                    }
                    None => self.yaml.note(),
                });
            }
        }
        Ok(times)
    }

    /// Whether some page changes a grammar, as far as is known.
    pub(crate) fn changes_grammars(&self) -> bool {
        !self.mutated.is_empty()
    }

    /// How many times the site's markdown-it was given fences so far, when all that Prism
    /// highlighted in 11ty by then was given to it; `None` when Brrrty highlighted code itself.
    pub(crate) fn library_renders(&self) -> Option<usize> {
        (!self.native.load(Ordering::Relaxed)).then(|| self.library.load(Ordering::Relaxed))
    }

    /// The plugin's tag arguments, as one string (`js 1,3`) and the body: the language is
    /// the part before the first single space, the rest the line numbers. Both tags use it.
    fn tag(&self, args: &str, body: &str) -> Result<String, Error> {
        let mut split = args.split(' ');
        let language = split.next().unwrap_or("");
        let numbers: Vec<&str> = split.collect();
        self.page().paired(body, language, &numbers.join(" "))
    }

    /// Whether JavaScript templates get `this.highlight`.
    pub fn has_js_function(&self) -> bool {
        match self.options.js_function {
            JsFunction::Always => true,
            JsFunction::WithFormat => self.options.has_format("11ty.js"),
            JsFunction::Never => false,
        }
    }

    /// The JavaScript function `highlight(language, content, lines1, lines2)`: the lines
    /// that are truthy, joined by a space.
    pub fn js_function(&self, args: &[Value]) -> Result<String, Error> {
        let arg = |i: usize| args.get(i).unwrap_or(&Value::Undefined);
        let thrown = |what: &str| Err(Error::Thrown(format!("TypeError: {what}")));
        let Value::String(content) = arg(1) else {
            return thrown("the code to highlight is not a string");
        };
        let Value::String(language) = arg(0) else {
            return thrown("the language is not a string");
        };
        let numbers: Vec<String> = [arg(2), arg(3)]
            .into_iter()
            .filter(|v| v.js_truthy())
            .map(|v| v.to_js_string().to_string())
            .collect();
        let mut page = self.page();
        page.unplaced = scan::Place::JsFunction;
        page.paired(content, language, &numbers.join(" "))
    }

    /// Whether [`SyntaxHighlight::liquid_tag`] leaves out code that `body` holds.
    pub fn liquid_tag_drops(&self, body: &str) -> bool {
        self.options.liquid_tag == LiquidTag::Empty && !js_trim(body).is_empty()
    }

    /// `LiquidHighlightTag`'s `render`: `{% highlight js 1,3 %}`. The body is trimmed.
    pub fn liquid_tag(&self, args: &str, body: &str) -> Result<String, Error> {
        let body = match self.options.liquid_tag {
            LiquidTag::Highlights => js_trim(body),
            LiquidTag::Empty => "",
            LiquidTag::Unsupported => {
                return Err(Error::Unsupported(
                    "plugin 2.0's Liquid tag with 11ty 0.x writes what Brrrty doesn't reproduce"
                        .into(),
                ));
            }
        };
        self.tag(args, body)
    }

    /// The plugin's Nunjucks paired shortcode: `(content, args) => args.split(" ")`. Only the
    /// first argument counts, and `split` throws unless it is a string.
    pub fn nunjucks_tag(&self, args: &[brrrty_js::Value], body: &str) -> Result<String, Error> {
        match args.first() {
            Some(brrrty_js::Value::String(args)) => self.tag(args, body),
            Some(brrrty_js::Value::Null) => Err(Error::Thrown(
                "TypeError: Cannot read properties of null (reading 'split')".to_string(),
            )),
            Some(brrrty_js::Value::Undefined) | None => Err(Error::Thrown(
                "TypeError: Cannot read properties of undefined (reading 'split')".to_string(),
            )),
            Some(_) => Err(Error::Thrown(
                "TypeError: args.split is not a function".to_string(),
            )),
        }
    }
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(brrrty_js::is_js_whitespace)
}

/// Names `Prism.languages` or Prism's components list have that aren't
/// grammars (`Object.prototype`'s, and Prism's own functions): 11ty uses
/// whatever they hold, or throws.
const OBJECT_KEYS: &[&str] = &[
    "extend",
    "insertBefore",
    "DFS",
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
    // components.json's own entry, not a language: loading it throws.
    "meta",
];

/// `PrismNormalizeAlias`: a Prism component's id for `language`, an alias
/// of one, or `language` as it is.
pub fn normalize(language: &str) -> String {
    normalize_in(grammars(), language)
}

/// [`normalize`] with the components of the release `g`.
fn normalize_in(g: &Grammars, language: &str) -> String {
    let language = match language {
        "njk" | "nunjucks" => "jinja2",
        l => l,
    };
    let components = &g.components;
    if components.iter().any(|(id, _)| id == language) {
        return language.to_string();
    }
    components
        .iter()
        .find(|(_, aliases)| aliases.iter().any(|a| a == language))
        .map_or_else(|| language.to_string(), |(id, _)| id.clone())
}

/// Whether some page could have put `name` in `Prism.languages`: a
/// component or one of its aliases, a grammar Brrrty has, or a `diff-`
/// name (the plugin and the diff-highlight hook add those). The hook's
/// pattern ignores case, but it only sees a name the plugin highlights
/// with, which starts with a lower case `diff-`: 11ty writes `DIFF-js`
/// plain on every page. `g` is the installed release.
fn could_be_loaded(g: &Grammars, name: &str) -> bool {
    g.language(name).is_some()
        || g.components
            .iter()
            .any(|(id, aliases)| id == name || aliases.iter().any(|a| a == name))
        || name.starts_with("diff-")
}

/// `Prism.languages`, as far as one page can know it.
#[derive(Debug, Clone)]
struct State {
    /// The installed Prism's grammars.
    g: &'static Grammars,
    /// Names surely loaded.
    keys: HashSet<String>,
    /// Names set to a grammar (`diff-<x>`).
    added: HashMap<String, GrammarId>,
    /// The grammars another page could change.
    mutated: Arc<scan::Mutated>,
    /// Markdown was loaded before YAML: its front matter is not tokenized.
    no_yaml: bool,
    /// Prism has its diff-highlight plugin for the code being highlighted.
    diff_plugin: bool,
}

impl State {
    /// Refuses `key`'s grammar when a page could change it.
    fn unchanged(&self, key: &str) -> Result<(), Refusal> {
        match self.mutated.get(key) {
            None => Ok(()),
            Some((at, language)) => {
                let named = language
                    .strip_prefix("{{ ")
                    .and_then(|l| l.strip_suffix(" }}"));
                let at = match (at, named) {
                    // A tag Nunjucks could read, where what follows its name
                    // is an expression, not a language.
                    (scan::Place::Line(_, 1..), Some(written)) => {
                        return Err(Refusal(format!(
                            "{at} has `{{% highlight {written} %}}`, and Nunjucks reads `{written}` as a variable that could name any language (a data file, layout or include could make Nunjucks read this file). Loading one could change Prism's `{key}` grammar for every page 11ty renders after that one, and Brrrty doesn't have the changed grammar"
                        )));
                    }
                    (scan::Place::Line(_, 1..), None) => format!("{at} names the language"),
                    _ => format!("{at} highlights code in the language"),
                };
                Err(Refusal(format!(
                    "{at} `{language}`. Loading it changes Prism's `{key}` grammar for every page 11ty renders after that one, and Brrrty doesn't have the changed grammar"
                )))
            }
        }
    }
}

impl Languages for State {
    fn grammars(&self) -> &'static Grammars {
        self.g
    }

    fn diff_highlight(&self) -> bool {
        self.diff_plugin
    }

    fn get(&self, name: &str) -> Result<Option<GrammarId>, Refusal> {
        if let Some(&g) = self.added.get(name) {
            self.unchanged("diff")?;
            return Ok(Some(g));
        }
        if self.keys.contains(name) {
            self.unchanged(name)?;
            return Ok(self.g.language(name));
        }
        if could_be_loaded(self.g, name) {
            return Err(Refusal(format!(
                "Prism looks up `{name}` here, and whether 11ty has loaded it by then depends on the order it renders pages in"
            )));
        }
        AllLoaded::of(self.g).get(name)
    }

    fn set(&mut self, name: &str, grammar: GrammarId) {
        self.added.insert(name.to_string(), grammar);
    }

    fn without_inside(&self) -> Option<GrammarId> {
        if self.no_yaml {
            self.g.language("yaml")
        } else {
            None
        }
    }
}

/// Highlighting on one page.
pub struct Page<'a> {
    options: &'a Options,
    asked: &'a Mutex<Vec<scan::Found>>,
    yaml: &'a YamlLoads,
    native: &'a AtomicBool,
    /// The file and line being highlighted, when known.
    at: Option<(PathBuf, usize)>,
    /// What highlights it, when they aren't.
    unplaced: scan::Place,
    error_on_invalid: bool,
    state: State,
    /// The language of the Markdown fence being highlighted.
    fence: Option<String>,
    /// A `{% highlight %}` tag is being highlighted.
    tag: bool,
}

impl Page<'_> {
    /// Says which file and line the next code is in, for problems.
    pub fn at(&mut self, file: &Path, line: usize) {
        self.at = Some((file.to_path_buf(), line));
    }

    /// Notes what highlighting in `language` changes for other pages ([`scan::changes`]).
    fn ask(&self, language: &str) {
        if let Some(keys) = scan::changes(language, self.options.diff_plugin, self.options.grammars)
        {
            let at = match &self.at {
                Some((path, line)) => scan::Place::Line(path.clone(), *line),
                None => self.unplaced.clone(),
            };
            self.asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(scan::Found {
                    at,
                    language: language.to_string(),
                    keys,
                });
        }
    }

    /// Notes `language` ([`Self::ask`]) and refuses it when whether the diff plugin is loaded
    /// for it depends on another page.
    fn diff_order(&self, language: &str) -> Result<(), Error> {
        self.ask(language);
        let rule = self.options.diff_plugin;
        let Some((at, other)) = rule
            .depends_on(language)
            .and_then(|key| self.state.mutated.get(key))
        else {
            return Ok(());
        };
        Err(Error::Unsupported(format!(
            "the installed plugin loads Prism's diff highlighting only once a page needs it, and {at} names the language `{other}`, so what 11ty writes for `{language}` depends on the order it renders pages in (version 5.0.2 of the plugin always loads it)"
        )))
    }

    /// Refuses `language` when another page could change the grammar it names (and `diff`'s,
    /// for a `diff-` one), for code Brrrty doesn't highlight itself.
    fn unchanged_grammar(&self, language: &str) -> Result<(), Error> {
        let diff = language.strip_prefix("diff-");
        let name = normalize_in(self.state.g, diff.unwrap_or(language));
        diff.map_or(Ok(()), |_| self.state.unchanged("diff"))
            .and_then(|()| self.state.unchanged(&name))
            .map_err(|r| Error::Unsupported(r.0))
    }

    /// `PrismLoader(language, options)`: the grammar to highlight with,
    /// loading the language first; `None` when Prism has none.
    fn loader(&mut self, language: &str) -> Result<Option<GrammarId>, Error> {
        self.diff_order(language)?;
        self.state.diff_plugin = self.options.diff_plugin.loaded_for(language);
        let written_only = self.options.looks_up_written_name;
        let diff = language.strip_prefix("diff-").filter(|_| !written_only);
        // Aliasing ignores `diff-`.
        let written = diff.unwrap_or(language);
        let aliased = if !self.options.nunjucks_aliases && matches!(written, "njk" | "nunjucks") {
            written.to_string()
        } else {
            normalize_in(self.state.g, written)
        };
        if OBJECT_KEYS.contains(&aliased.as_str()) {
            return Err(Error::Unsupported(format!(
                "`{aliased}` names a property of Prism's objects, not a language"
            )));
        }
        let g = self.state.g;
        if g.components.iter().any(|(id, _)| *id == aliased) {
            // `loadLanguages(aliased)` when Prism doesn't have it yet; once
            // it has, everything loading it brings is there too.
            if g.language(&aliased).is_none() {
                return Err(Error::Unsupported(format!(
                    "Brrrty doesn't have Prism's `{aliased}` grammar yet"
                )));
            }
            follow_node();
            // Prism's loader loads what the language requires too.
            let steps = (g.keys_after_loading(&aliased).into_iter().flatten())
                .filter(|key| *key != &aliased && !self.state.keys.contains(*key))
                .chain([&aliased])
                .map(|id| PrismStep::Load(id.clone(), PrismLoad::Once));
            RECORD.with(|r| match r.borrow_mut().as_mut() {
                Some(rec) => {
                    for step in steps {
                        if !rec.steps.contains(&step) {
                            rec.steps.push(step);
                        }
                    }
                }
                None => self.yaml.note_steps(steps.collect()),
            });
            self.state.keys.insert(aliased.clone());
            if let Some(keys) = g.keys_after_loading(&aliased) {
                self.state.keys.extend(keys.iter().cloned());
            }
            if self.state.keys.contains("yaml") {
                RECORD.with(|r| match r.borrow_mut().as_mut() {
                    Some(rec) => rec.loaded_yaml = true,
                    None => self.yaml.note(),
                });
            }
        }
        // 2.0 looks the name up as it is, and nothing ever adds a `diff-` one.
        let found = if written_only && language.starts_with("diff-") {
            None
        } else {
            let name = if written_only { language } else { &aliased };
            self.state.get(name).map_err(|r| Error::Unsupported(r.0))?
        };
        if self.error_on_invalid && found.is_none() {
            return Err(Error::Thrown(format!(
                "\"{language}\" is not a valid Prism.js language for eleventy-plugin-syntaxhighlight"
            )));
        }
        if diff.is_none() {
            return Ok(found);
        }
        self.state
            .unchanged("diff")
            .map_err(|r| Error::Unsupported(r.0))?;
        let Some(d) = g.language("diff") else {
            return Err(Error::Unsupported(
                "Brrrty's Prism grammars have no `diff` grammar, which `diff-` languages need"
                    .into(),
            ));
        };
        self.state.set(&format!("diff-{aliased}"), d);
        // The diff-highlight hook names `language` (when it matches
        // /^diff-([\w-]+)/i) the diff grammar too before it tokenizes; it is
        // nothing else when Prism has it already.
        if diff
            .unwrap_or("")
            .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            self.state.set(language, d);
        }
        Ok(Some(d))
    }

    /// `Prism.highlight(code, grammar, language)`.
    fn prism(&mut self, code: &str, grammar: GrammarId, language: &str) -> Result<String, Error> {
        let no_yaml = self.no_yaml();
        self.state.no_yaml = no_yaml;
        let named = if self.tag && self.options.tag_without_language {
            ""
        } else {
            language
        };
        let html = brrrty_prism::highlight(code, grammar, named, &mut self.state)
            .map_err(|r| Error::Unsupported(r.0));
        self.state.no_yaml = false;
        let html = html?;
        // prism-markdown is loaded again when YAML is loaded after it, which
        // adds its hooks a second time: a code block in a language then has
        // that class twice. Whether that happened, and whether its front
        // matter is YAML, depends on what other pages loaded first.
        if html.contains("token code-block language-") {
            return Err(Error::Unsupported(
                "it has Markdown with a fenced code block in a language, which 11ty highlights one way or another depending on the order it renders pages in".into(),
            ));
        }
        if html.contains("token front-matter") && !self.state.keys.contains("yaml") {
            self.front_matter(no_yaml)?;
        }
        Ok(html)
    }

    /// Whether this page's front matter in Markdown is text: 11ty renders it with no YAML loaded
    /// before it (see [`Record`]).
    fn no_yaml(&self) -> bool {
        follow_node();
        !self.state.keys.contains("yaml")
            && RECORD.with(|r| {
                r.borrow()
                    .as_ref()
                    .is_some_and(|rec| matches!(rec.before, YamlBefore::No) && !rec.loaded_yaml)
            })
    }

    /// Markdown's front matter was highlighted while this page had not loaded YAML itself:
    /// records that it needs an earlier page to, or refuses where that can't be settled.
    fn front_matter(&mut self, no_yaml: bool) -> Result<(), Error> {
        self.state
            .unchanged("yaml")
            .map_err(|r| Error::Unsupported(r.0))?;
        if no_yaml {
            return Ok(());
        }
        let unknown = RECORD.with(|r| match r.borrow().as_ref() {
            Some(Record {
                before: YamlBefore::Unknown(why),
                loaded_yaml: false,
                ..
            }) => Some(why.clone()),
            _ => None,
        });
        if let Some(why) = unknown {
            return Err(Error::Unsupported(format!("{YAML_ORDER}. {why}")));
        }
        // A fence or a tag: the problem, if no earlier page loaded YAML, names which.
        let what = match (&self.fence, self.tag) {
            (Some(fence), _) => Some(Some(fence.clone())),
            (None, true) => Some(None),
            (None, false) => None,
        };
        let recorded = match what {
            Some(what) => RECORD.with(|r| match r.borrow_mut().as_mut() {
                Some(rec) => {
                    // YAML this page loaded earlier (in 11ty's order) is loaded for this
                    // block too.
                    if !rec.loaded_yaml {
                        rec.needs_yaml
                            .get_or_insert_with(|| (self.at.clone(), what));
                    }
                    true
                }
                None => false,
            }),
            None => false,
        };
        if !recorded {
            return Err(Error::Unsupported(YAML_ORDER.into()));
        }
        Ok(())
    }

    /// The code highlighted in `language`, or as it is (not escaped) for
    /// `text` and for a language Prism doesn't have.
    fn code(&mut self, code: &str, language: &str) -> Result<String, Error> {
        if language == "text" {
            return Ok(code.to_string());
        }
        match self.loader(language)? {
            Some(_) if self.options.empty_diff_grammar && language.starts_with("diff-") => {
                Ok(brrrty_prism::encode(code))
            }
            Some(grammar) => self.prism(code, grammar, language),
            None => Ok(code.to_string()),
        }
    }

    /// `<pre ...><code ...>` around `lines`.
    fn wrap(&self, lines: &[String], language: &str) -> Result<String, Error> {
        let merge = self.options.merges_class;
        let pre = attributes(&self.options.pre_attributes, language, merge)?;
        let code = attributes(&self.options.code_attributes, language, merge)?;
        let separator = match self.options.line_separator.as_str() {
            "" => "<br>",
            s => s,
        };
        Ok(format!(
            "<pre{pre}><code{code}>{}</code></pre>",
            lines.join(separator)
        ))
    }

    /// markdown-it's `highlight(str, language)`: `language` is the info
    /// string's first word, `js/1-2` with lines to mark.
    pub fn markdown(&mut self, code: &str, language: &str) -> Result<String, Error> {
        let mut split = language.split('/');
        let language = split.next().unwrap_or("");
        let numbers: Vec<&str> = split.collect();
        self.fence = Some(language.to_string());
        let html = self.code(code, language);
        self.fence = None;
        let html = html?;
        let wrap = self.options.always_wrap_line_highlights || !numbers.is_empty();
        let group = HighlightLinesGroup::new(&numbers.join("/"), "/")?;
        let mut lines: Vec<&str> = html.split('\n').collect();
        if self.options.drops_last_line || lines.last() == Some(&"") {
            lines.pop();
        }
        let lines: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(j, line)| {
                if wrap {
                    group.line_markup(j, line)
                } else {
                    line.to_string()
                }
            })
            .collect();
        self.wrap(&lines, language)
    }

    /// `HighlightPairedShortcode(content, language, highlightNumbers)`.
    pub fn paired(
        &mut self,
        content: &str,
        language: &str,
        numbers: &str,
    ) -> Result<String, Error> {
        let content = if self.options.trim {
            js_trim(content)
        } else {
            content
        };
        self.native.store(true, Ordering::Relaxed);
        self.tag = true;
        let html = self.code(content, language);
        self.tag = false;
        let html = html?;
        let group = HighlightLinesGroup::new(numbers, " ")?;
        let wrap = self.options.always_wrap_line_highlights || !numbers.is_empty();
        // `split(/\r?\n/)`, or 3.2's `split("\n")`.
        let pieces: Vec<&str> = html.split('\n').collect();
        let last = pieces.len() - 1;
        let lines: Vec<String> = pieces
            .iter()
            .enumerate()
            .map(|(j, piece)| {
                let line = if j < last && !self.options.keeps_carriage_returns {
                    piece.strip_suffix('\r').unwrap_or(piece)
                } else {
                    piece
                };
                if wrap {
                    group.line_markup(j, line)
                } else {
                    line.to_string()
                }
            })
            .collect();
        self.wrap(&lines, language)
    }
}

thread_local! {
    static RECORD: RefCell<Option<Record>> = const { RefCell::new(None) };
}

/// What one page's content needs from the pages 11ty renders before it,
/// and gives the pages after it, while [`Recording`] runs.
///
/// 11ty renders every page's content one at a time, in an order Brrrty
/// knows (see `content.rs`), and `Prism.languages` keeps what each loaded.
/// Markdown's front matter in a Markdown fence is highlighted as YAML only
/// once YAML is loaded. Recorded, such a fence is written as YAML is
/// highlighted; if no page 11ty renders before it loaded YAML, the page is
/// rendered again with [`YamlBefore::No`], which writes the front matter as text.
#[derive(Debug, Default, Clone)]
pub(crate) struct Record {
    /// The first fence that needs YAML loaded by an earlier page: its file
    /// and line, when known, and its language.
    /// The language is `None` for a `{% highlight %}` tag.
    pub needs_yaml: Option<NeedsYaml>,
    /// The page loaded YAML.
    pub loaded_yaml: bool,
    /// The config found YAML in the installed Prism, without the plugin, before the page loaded
    /// any: it may be what loads it in 11ty's order.
    pub maybe_yaml: bool,
    /// The page loaded YAML in the installed Prism, in Node.
    pub node_yaml: bool,
    /// The language of the first code with Markdown's front matter that the config highlighted
    /// outside the page's own Markdown (in a filter) before the page loaded YAML there, and whether
    /// Prism had YAML for it. That follows the order Node is asked in.
    pub apart: Option<(String, bool)>,
    /// What the page is rendered with.
    pub before: YamlBefore,
    /// Each time the site's own markdown-it was given Markdown with fences.
    pub library: Vec<LibraryRender>,
    /// What the page loaded in Prism and its code blocks in Markdown, in order: what settles how
    /// often 11ty writes the class of those ([`class_twice`]).
    pub steps: Vec<PrismStep>,
    /// When the installed Prism loads Markdown again, if Node highlighted such a block.
    pub reloads: Option<Arc<MarkdownReloads>>,
    /// The config highlighted such a block outside the page's own Markdown (in a filter), and its
    /// class was there more often than before any page. That follows the order Node is asked in.
    pub more_apart: bool,
}

/// Adds to the record what the page's calls into Node highlighted since.
fn follow_node() {
    for h in brrrty_js::functions::take_highlighted() {
        RECORD.with(|r| {
            let mut r = r.borrow_mut();
            let Some(rec) = r.as_mut() else { return };
            rec.follow_steps(&h);
            rec.more_apart |= h.more;
            if !rec.node_yaml && rec.apart.is_none() {
                rec.apart = h.front_matter;
            }
            rec.maybe_yaml |= h.asked_yaml && !rec.loaded_yaml;
            rec.loaded_yaml |= h.loaded_yaml;
            rec.node_yaml |= h.loaded_yaml;
        });
    }
}

impl Record {
    /// Takes what a call into Node did in Prism.
    fn follow_steps(&mut self, h: &Highlighted) {
        self.steps.extend(h.steps.iter().cloned());
        if h.reloads.is_some() {
            self.reloads.clone_from(&h.reloads);
        }
    }
}

/// The site's own markdown-it was given Markdown with fences.
#[derive(Debug, Clone)]
pub(crate) struct LibraryRender {
    /// How many times it was before, in the whole build.
    pub place: usize,
    /// The first fence that another page changes the grammar of, and its refusal if the pages
    /// didn't render in 11ty's order.
    pub refused: Option<(String, Error)>,
}

/// Whether a page 11ty renders before this one loads YAML.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) enum YamlBefore {
    /// One does, or none was found missing yet ([`Record::needs_yaml`]).
    #[default]
    Yes,
    /// None does: Markdown's front matter is text, until this page loads
    /// YAML itself.
    No,
    /// One may or may not, for this reason (a sentence): front matter is
    /// refused, until this page loads YAML itself.
    Unknown(String),
}

/// How far the build is, in 11ty's order: every page's data is computed
/// before any content is rendered, and every content before any layout.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Stage {
    #[default]
    Data,
    Content,
    Layouts,
}

/// YAML loaded outside a page's own content, by the stage that loaded it. What
/// a page's content loads is in its [`Record`]: every load is in one or the
/// other, so none can be missed when front matter depends on it.
#[derive(Debug, Default)]
pub(crate) struct YamlLoads(Mutex<(Stage, HashSet<Stage>)>, Mutex<Apart>);

/// What was loaded in Prism outside a page's own content.
#[derive(Debug, Default, Clone)]
pub(crate) struct Apart {
    /// Before any page's content.
    pub before: Vec<PrismStep>,
    /// While it is rendered, and it isn't known when.
    pub during: Vec<PrismStep>,
}

impl YamlLoads {
    fn lock(&self) -> std::sync::MutexGuard<'_, (Stage, HashSet<Stage>)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The build moves on to `stage`.
    pub fn enter(&self, stage: Stage) {
        self.follow_node();
        self.lock().0 = stage;
    }

    /// What the config highlighted in Node with no page's content being rendered.
    fn follow_node(&self) {
        if brrrty_js::functions::take_yaml_apart() {
            self.note();
        }
        let steps = brrrty_js::functions::take_steps_apart();
        if !steps.is_empty() {
            self.note_steps(steps);
        }
    }

    fn note_steps(&self, steps: Vec<PrismStep>) {
        let stage = self.lock().0;
        let mut apart = self.1.lock().unwrap_or_else(|e| e.into_inner());
        match stage {
            Stage::Data => apart.before.extend(steps),
            Stage::Content => apart.during.extend(steps),
            // After every page's content.
            Stage::Layouts => {}
        }
    }

    /// What was loaded in Prism outside the pages' content so far.
    pub fn steps_apart(&self) -> Apart {
        self.follow_node();
        self.1.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn note(&self) {
        let mut l = self.lock();
        let stage = l.0;
        l.1.insert(stage);
    }

    /// What the loads here mean for every page's content; `None` when nothing here
    /// says, so only the pages' own loads count.
    pub fn before_content(&self) -> Option<YamlBefore> {
        self.follow_node();
        let l = self.lock();
        if l.1.contains(&Stage::Data) {
            return Some(YamlBefore::Yes);
        }
        // Loaded while content is rendered, but not by a page Brrrty can name.
        // What a layout loads comes after every page's content.
        l.1.contains(&Stage::Content).then(|| {
            YamlBefore::Unknown(
                "Something other than a page's content loads YAML while 11ty renders the pages, and Brrrty can't tell when".into(),
            )
        })
    }
}

/// Where a fence or tag needs YAML, and its language (`None`: a tag).
pub(crate) type NeedsYaml = (Option<(PathBuf, usize)>, Option<String>);

/// Records what highlighting needs and loads, here and in the calls this thread makes into Node,
/// until it is finished ([`Recording::finish`]).
pub(crate) struct Recording {
    previous: Option<Record>,
    _following: HighlightedGuard,
}

impl Recording {
    pub fn start(before: YamlBefore) -> Recording {
        let previous = RECORD.with(|r| {
            r.borrow_mut().replace(Record {
                before,
                ..Record::default()
            })
        });
        Recording {
            previous,
            _following: HighlightedGuard::start(),
        }
    }

    pub fn finish(mut self) -> Record {
        follow_node();
        let previous = self.previous.take();
        RECORD
            .with(|r| std::mem::replace(&mut *r.borrow_mut(), previous))
            .unwrap_or_default()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let previous = self.previous.take();
        RECORD.with(|r| *r.borrow_mut() = previous);
    }
}

/// The problem for a page whose code blocks in Markdown 11ty may write with the class twice.
pub(crate) const CLASS_TWICE: &str = "it has Markdown with a fenced code block in a language, and 11ty writes its language class twice when a page it rendered earlier loaded a language that makes Prism load Markdown again (YAML or regex, say)";

/// The pages (by their place in `pages`) with a code block in Markdown whose class 11ty may write
/// more often than `reloads.times`, as Prism may have loaded Markdown again before it. `pages` are
/// the steps of each page in 11ty's order, and whether its place among the others isn't known.
pub(crate) fn class_twice(
    pages: &[(&[PrismStep], bool)],
    apart: &Apart,
    reloads: &MarkdownReloads,
) -> Vec<usize> {
    let loads = |steps: &'_ [PrismStep]| -> Vec<(String, PrismLoad)> {
        let known = steps.iter().filter_map(|step| match step {
            PrismStep::Load(id, how) if reloads.after.contains_key(id) => Some((id.clone(), *how)),
            _ => None,
        });
        known.collect()
    };
    // Loaded at a time that isn't known: by then, all of it may be there.
    let mut any_time = loads(&apart.during);
    for (steps, unplaced) in pages {
        if *unplaced {
            any_time.extend(loads(steps));
        }
    }
    any_time.sort_by(|a, b| (&a.0, a.1 as u8).cmp(&(&b.0, b.1 as u8)));
    any_time.dedup();
    let before = loads(&apart.before);

    // What is surely there, and what may be.
    let mut sure: HashSet<&str> = reloads.first.iter().map(String::as_str).collect();
    let mut maybe = sure.clone();
    maybe.extend(before.iter().map(|(id, _)| id.as_str()));
    let again = |id: &str, how: PrismLoad, sure: &HashSet<&str>, maybe: &HashSet<&str>| {
        // The plugin loads Markdown only when it isn't there.
        (how == PrismLoad::Always || (!sure.contains(id) && id != "markdown"))
            && reloads.again(id, maybe)
    };
    let mut twice = (before.iter()).any(|(id, how)| again(id, *how, &sure, &maybe));
    let once = |how: PrismLoad| how != PrismLoad::Maybe;
    sure.extend(
        (before.iter())
            .filter(|(_, how)| once(*how))
            .map(|(id, _)| id.as_str()),
    );
    maybe.extend(any_time.iter().map(|(id, _)| id.as_str()));
    let any_twice = |sure: &HashSet<&str>, maybe: &HashSet<&str>| {
        (any_time.iter()).any(|(id, how)| again(id, *how, sure, maybe))
    };
    twice |= any_twice(&sure, &maybe);

    let mut found = Vec::new();
    for (at, (steps, unplaced)) in pages.iter().enumerate() {
        if *unplaced {
            continue;
        }
        let mut here = false;
        for step in *steps {
            match step {
                PrismStep::Block => here |= twice,
                PrismStep::Load(id, how) if !twice && reloads.after.contains_key(id) => {
                    twice = again(id, *how, &sure, &maybe);
                    let new = maybe.insert(id);
                    if once(*how) {
                        sure.insert(id);
                    }
                    twice |= new && any_twice(&sure, &maybe);
                }
                PrismStep::Load(..) => {}
            }
        }
        if here {
            found.push(at);
        }
    }
    // Any page may come before one whose place isn't known.
    if twice {
        let blocks = |steps: &[PrismStep]| steps.contains(&PrismStep::Block);
        let late = (pages.iter().enumerate()).filter(|(_, (steps, late))| *late && blocks(steps));
        found.extend(late.map(|(at, _)| at));
    }
    found
}

/// `html` with each Markdown code block's language class `times` times at most, as before Prism
/// added its hooks again.
pub fn class_times(html: &str, times: usize) -> String {
    const OPEN: &str = "<span class=\"token code-block ";
    let mut parts = html.split(OPEN);
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        out.push_str(OPEN);
        let (classes, rest) = part.split_at(part.find('"').unwrap_or(0));
        let mut kept: Vec<&str> = Vec::new();
        for class in classes.split(' ') {
            if kept.iter().filter(|c| **c == class).count() < times {
                kept.push(class);
            }
        }
        out.push_str(&kept.join(" "));
        out.push_str(rest);
    }
    out
}

/// The problem for a fence whose front matter 11ty highlights as YAML only
/// when a page it rendered earlier loaded YAML.
pub(crate) const YAML_ORDER: &str = "it has Markdown with front matter, which 11ty highlights as YAML only when a page it rendered earlier loaded YAML";

/// The problem for such code that the config highlights outside a page's Markdown: see
/// [`Record::apart`].
pub(crate) const YAML_ORDER_APART: &str = "your 11ty config highlights it outside the page's own Markdown (in a filter that uses the same markdown-it library, say), and it has front matter, which 11ty highlights as YAML only when a page it rendered earlier loaded YAML";

/// Whether `key` is an array index, which JavaScript lists before other
/// keys, in numeric order.
fn is_array_index(key: &str) -> bool {
    key == "0"
        || (!key.starts_with('0')
            && !key.is_empty()
            && key.len() <= 10
            && key.bytes().all(|b| b.is_ascii_digit())
            && key.parse::<u64>().is_ok_and(|n| n < 4_294_967_295))
}

/// `Object.entries` order: array indexes first, by number, then the rest
/// as added.
fn js_order(mut entries: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let (mut indexes, rest): (Vec<_>, Vec<_>) =
        entries.drain(..).partition(|(k, _)| is_array_index(k));
    indexes.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(0));
    indexes.extend(rest);
    indexes
}

/// A JavaScript `typeof`, for the plugin's message.
fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Undefined => "undefined",
        Value::Null
        | Value::Array(_)
        | Value::Object(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Function(_) => "function",
    }
}

/// `getAttributes(attributes, { language })`: ` key="value"` for each,
/// the language's class first unless there is a `class`. Without `merge_class` (3.2), the
/// language's class is written first and the attributes follow as given.
pub fn attributes(attrs: &Attributes, language: &str, merge_class: bool) -> Result<String, Error> {
    let lang_class = (!language.is_empty()).then(|| format!("language-{language}"));
    let Some(list) = attrs else {
        return Ok(lang_class.map_or_else(String::new, |c| format!(" class=\"{c}\"")));
    };
    let mut list = list.clone();
    let mut out = String::new();
    if let Some(c) = lang_class {
        if !merge_class {
            out = format!(" class=\"{c}\"");
        } else if !list.iter().any(|(k, _)| k == "class") {
            // "class attribute should be first in order".
            list.insert(0, ("class".to_string(), Value::String(c.into())));
        }
    }
    let list = js_order(list);
    for (key, value) in &list {
        let text = match value {
            Value::String(s) => s.to_string(),
            Value::Number(_) => value.to_js_string(),
            other => {
                return Err(Error::Thrown(format!(
                    "Attribute \"{key}\" must have, or evaluate to, a value of type string or number, not \"{}\".",
                    type_of(other)
                )));
            }
        };
        out.push_str(&format!(" {key}=\"{text}\""));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
