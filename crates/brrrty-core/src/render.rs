//! The template pipeline: the page's template language (Liquid or
//! Nunjucks), then Markdown for `.md`, then the layout chain, as 11ty 3.1.8
//! runs them. `.md` and `.html` run the config's `markdownTemplateEngine`
//! and `htmlTemplateEngine` (Liquid by default).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::Value as Json;
use brrrty_liquid::{ErrorKind, LiquidError};
use brrrty_markdown::MarkdownRenderer;
use indexmap::IndexMap;

use crate::data::{marked, without_hidden};
use crate::layout::{Kind, LayoutFile};
use crate::options::{CustomExtension, FormatEngine, TemplateEngines};
use crate::plugins::rss::feed::FeedError;
use crate::problem::{Problem, codes};
use crate::templates::{Compiled, Lang, Langs, Rendered, TplError, Writes, has_tags};
use brrrty_nunjucks::ChunkMode;

/// What runs on a page's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engines {
    /// Written as is: `templateEngineOverride` of `html`, `""` or `false`,
    /// or `.html` when `htmlTemplateEngine` is `false`.
    Raw,
    /// One template language.
    Template(Lang),
    /// Markdown, after `pre` when it is set.
    Markdown { pre: Option<Lang> },
    /// A JavaScript template (`.11ty.js`), loaded in the site's Node: its
    /// `render` makes the content.
    Js(brrrty_js::runtime::TemplateId),
    /// Markdown after a custom engine (`markdownTemplateEngine` naming an `addExtension`
    /// format): the page's source is loaded in Node, whose `compile` result is rendered with
    /// the page's data and its text goes to Markdown.
    MarkdownJs(brrrty_js::runtime::TemplateId),
    /// The same for `.html` (`htmlTemplateEngine`): the `compile` result is the page's text,
    /// with no Markdown after it.
    HtmlJs(brrrty_js::runtime::TemplateId),
    /// Markdown after a JavaScript template: its `templateEngineOverride` is `11ty.js,md`.
    JsMarkdown(brrrty_js::runtime::TemplateId),
}

/// 11ty's name for its JavaScript engine in a `templateEngineOverride`.
const JS_ENGINE: &str = "11ty.js";

/// What a `templateEngineOverride` names besides `md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Lang(Lang),
    /// `11ty.js`. A text template's body goes to 11ty's JavaScript engine as a string, which it
    /// gives back as it is; a JavaScript template's is its instance, which it renders.
    Js,
}

impl Named {
    fn name(self) -> &'static str {
        match self {
            Named::Lang(l) => l.name(),
            Named::Js => JS_ENGINE,
        }
    }
}

fn override_error(message: String) -> Problem {
    Problem::error(codes::TEMPLATE_ENGINE_OVERRIDE_INVALID, message).with_help(
        "use `liquid`, `njk`, `11ty.js`, `md` or `html`, or `md` with one of the others, like `njk,md`",
    )
}

/// The engines a page runs without an override, and their
/// `page.templateSyntax`, from its extension (lowercase): 11ty's
/// `getEnginesList`.
fn default_engines(ext: &str, config: TemplateEngines) -> Result<(Engines, String), Problem> {
    Ok(match ext {
        "md" => match config.markdown {
            FormatEngine::Lang(l) => (
                Engines::Markdown { pre: Some(l) },
                format!("{},md", l.name()),
            ),
            FormatEngine::Off => (Engines::Markdown { pre: None }, "md".to_string()),
            // The pages loaded in Node get `Engines::MarkdownJs`; one that reaches here
            // wasn't loaded there.
            FormatEngine::Custom(_) => {
                return Err(custom_refusal(
                    "markdownTemplateEngine",
                    "this Markdown page",
                ));
            }
        },
        "html" => match config.html {
            FormatEngine::Lang(l) => (Engines::Template(l), l.name().to_string()),
            FormatEngine::Off => (Engines::Raw, "html".to_string()),
            FormatEngine::Custom(_) => {
                return Err(custom_refusal("htmlTemplateEngine", "this HTML page"));
            }
        },
        "njk" => (Engines::Template(Lang::Nunjucks), "njk".to_string()),
        "webc" => (Engines::Template(Lang::Webc), "webc".to_string()),
        _ => (Engines::Template(Lang::Liquid), "liquid".to_string()),
    })
}

/// The refusal for a place that would need `markdownTemplateEngine`'s custom engine
/// (`addExtension`) but can't run it: `what` names the place.
pub(crate) fn custom_refusal(key: &str, what: &str) -> Problem {
    Problem::error(
        codes::COMPUTED_UNSUPPORTED,
        format!(
            "{what} would run through the custom `{key}`, which Brrrty only runs on pages' own text"
        ),
    )
    .with_help(
        "Use a `.liquid`, `.njk` or `.html` file here, or write the value without template syntax.",
    )
}

/// A `templateEngineOverride` taken apart as 11ty's `parseEngineOverrides`
/// does: whether it has `md`, and its one other language, if any.
fn parse_override(over: &Json) -> Result<(bool, Option<String>), Problem> {
    // `typeof (value || "") !== "string"` is an error in 11ty.
    let text = match over {
        Json::String(s) => s.as_ref(),
        v if !v.js_truthy() => "",
        v => {
            return Err(override_error(format!(
                "templateEngineOverride must be a string, found {}",
                crate::data::json_text(v)
            )));
        }
    };
    let mut markdown = false;
    let mut engines: Vec<String> = Vec::new();
    for name in text.split(',').map(|n| n.trim().to_lowercase()) {
        match name.as_str() {
            "" | "html" => {}
            "md" => markdown = true,
            _ if engines.contains(&name) => {}
            _ => engines.push(name),
        }
    }
    if engines.len() > 1 {
        return Err(override_error(format!(
            "templateEngineOverride `{text}` mixes template languages; 11ty allows one, plus `md`"
        )));
    }
    Ok((markdown, engines.pop()))
}

/// What an override names, refused when 11ty doesn't know it.
fn override_named(name: &str, over: &Json) -> Result<Named, Problem> {
    if name == JS_ENGINE {
        return Ok(Named::Js);
    }
    if let Some(lang) = Lang::from_name(name) {
        return Ok(Named::Lang(lang));
    }
    let text = match over {
        Json::String(s) => s.to_string(),
        other => crate::data::json_text(other),
    };
    Err(override_error(format!(
        "templateEngineOverride `{text}` names an unknown template language `{name}`"
    )))
}

/// The `addExtension` format an override names besides `md`: its index in `custom`, and
/// whether `md` is there too. A built-in language's name means that language.
pub(crate) fn override_extension(over: &Json, custom: &[CustomExtension]) -> Option<(usize, bool)> {
    let (markdown, name) = parse_override(over).ok()?;
    let name = name.filter(|n| n != JS_ENGINE && Lang::from_name(n).is_none())?;
    let i = custom.iter().position(|c| c.name.to_lowercase() == name)?;
    Some((i, markdown))
}

/// Whether an override names `11ty.js`: 11ty then imports a text template with no text as
/// JavaScript.
pub(crate) fn names_js(over: &Json) -> bool {
    matches!(parse_override(over), Ok((_, Some(name))) if name == JS_ENGINE)
}

/// The refusal for a text template 11ty would import as JavaScript.
pub(crate) fn empty_js_text(what: &str) -> Problem {
    Problem::error(
        codes::TEMPLATE_ENGINE_UNSUPPORTED,
        format!(
            "{what}, so 11ty imports the file as JavaScript because of its `templateEngineOverride` (`11ty.js`)"
        ),
    )
    .with_help("11ty stops the whole build here. Give it some text, or remove `11ty.js` from the override.")
}

/// The override's `page.templateSyntax`: 11ty lists its engines last first. `None` for a falsy
/// override, which keeps the page's default list though the page is written as is.
fn override_syntax(over: &Json, named: Option<Named>, markdown: bool) -> Option<String> {
    crate::js::js_truthy(over).then(|| {
        let mut list: Vec<&str> = named.iter().map(|n| n.name()).collect();
        if markdown {
            list.push("md");
        }
        list.join(",")
    })
}

/// The engines for a page and its `page.templateSyntax`, from its file
/// extension (`ext`, lowercase), the merged `templateEngineOverride` and
/// the config, as 11ty's `TemplateRender` picks them.
pub(crate) fn engines_for(
    ext: &str,
    over: Option<&Json>,
    config: TemplateEngines,
) -> Result<(Engines, String), Problem> {
    let Some(over) = over else {
        return default_engines(ext, config);
    };
    let (engine, syntax) = override_engines(over)?;
    let syntax = match syntax {
        Some(s) => s,
        None => default_engines(ext, config)?.1,
    };
    Ok((engine, syntax))
}

/// The engines an override runs on a template's text, and its `page.templateSyntax` (see
/// [`override_syntax`]).
pub(crate) fn override_engines(over: &Json) -> Result<(Engines, Option<String>), Problem> {
    let (markdown, other) = parse_override(over)?;
    let named = other
        .as_deref()
        .map(|name| override_named(name, over))
        .transpose()?;
    let engine = match (named, markdown) {
        (Some(Named::Lang(l)), true) => Engines::Markdown { pre: Some(l) },
        (Some(Named::Js) | None, true) => Engines::Markdown { pre: None },
        (Some(Named::Lang(l)), false) => Engines::Template(l),
        (Some(Named::Js) | None, false) => Engines::Raw,
    };
    Ok((engine, override_syntax(over, named, markdown)))
}

/// What a JavaScript template with a `templateEngineOverride` renders with.
pub(crate) struct JsOverride {
    pub engines: Engines,
    pub syntax: String,
    pub data_engine: DataEngine,
    /// The text Liquid makes of the template's instance, which the engines then render.
    pub text: Option<&'static str>,
}

/// The engines of the JavaScript template `id` with the override `over`. 11ty gives the
/// override's engine the template's instance object, not its text: only `11ty.js` renders it.
/// Liquid prints it; `own_text` says it doesn't print as `[object Object]`.
pub(crate) fn js_override(
    id: brrrty_js::runtime::TemplateId,
    own_text: bool,
    over: &Json,
    config: TemplateEngines,
) -> Result<JsOverride, Problem> {
    let refuse = |why: &str| {
        Problem::error(
            codes::TEMPLATE_ENGINE_UNSUPPORTED,
            format!("`templateEngineOverride` on a JavaScript template: {why}"),
        )
        .with_help("Remove `templateEngineOverride` from this template's data, or use `11ty.js` or `11ty.js,md`.")
    };
    let (markdown, other) = parse_override(over)?;
    let named = other
        .as_deref()
        .map(|name| override_named(name, over))
        .transpose()?;
    let (engines, text) = match (named, markdown) {
        (Some(Named::Js), false) => (Engines::Js(id), None),
        (Some(Named::Js), true) => (Engines::JsMarkdown(id), None),
        (Some(Named::Lang(Lang::Liquid)), _) if own_text => {
            return Err(refuse(
                "Liquid prints the template's instance object with its own `toString`, which Brrrty doesn't follow",
            ));
        }
        (Some(Named::Lang(Lang::Liquid)), _) => (
            if markdown {
                Engines::Markdown { pre: None }
            } else {
                Engines::Raw
            },
            Some("[object Object]"),
        ),
        (Some(Named::Lang(Lang::Nunjucks)), _) => {
            return Err(refuse(
                "11ty gives Nunjucks the template's instance object, not text, and stops the whole build",
            ));
        }
        (Some(Named::Lang(Lang::Webc)), _) => {
            return Err(refuse(
                "11ty gives WebC the template's instance object, not text, which Brrrty doesn't follow",
            ));
        }
        (None, true) => {
            return Err(refuse(
                "11ty gives Markdown the template's instance object, not text, and stops the whole build",
            ));
        }
        (None, false) => {
            return Err(refuse(
                "11ty writes the template's instance object without rendering it: `[object Object]` in a layout, and an error without one",
            ));
        }
    };
    Ok(JsOverride {
        engines,
        syntax: override_syntax(over, named, markdown).unwrap_or_else(|| JS_ENGINE.to_string()),
        data_engine: DataEngine::js_overridden(over, config)?,
        text,
    })
}

/// How a JavaScript read of `collections` that can't be built is refused.
pub(crate) const GAP_TRAP: &str = "reads `collections`, but ";

/// The keys JavaScript can't read on this page, in a template, layout or function: the
/// withheld ones, and `collections` when it can't be built (a marker in the
/// data, so it is still listed as 11ty lists it). An engine takes them as what the data lacks.
fn js_traps<'a>(job: &Job<'a>) -> Cow<'a, brrrty_js::Lacks> {
    let mut traps = Cow::Borrowed(job.traps);
    if let Some(why) = job.gap {
        let gap = ("collections".to_string(), format!("{GAP_TRAP}{why}"));
        traps.to_mut().push(gap);
    }
    traps
}

/// [`js_traps`] for a JavaScript template or layout, which also gets the keys its data hides.
fn js_data_traps<'a>(job: &Job<'a>) -> Cow<'a, brrrty_js::Lacks> {
    marked(js_traps(job), job.hidden, &[])
}

/// Render the JavaScript template or layout `id` with `data` in the site's
/// Node (shown as `shown` in problems).
fn js_render(
    id: brrrty_js::runtime::TemplateId,
    data: &Value,
    first: Option<&Value>,
    traps: &[(String, String)],
    shown: &Path,
) -> Result<(Value, bool), Problem> {
    let Some(calls) = crate::data::js_calls() else {
        return Err(Problem::error(
            codes::JS_WORKER_FAILED,
            "this JavaScript template can't render: JavaScript stopped earlier in this build",
        )
        .with_path(shown)
        .following("Fix the problem reported above."));
    };
    calls.render(id, data, first, traps, shown)
}

/// What renders a page's permalink and computed values, which 11ty
/// compiles without Markdown (`bypassMarkdown`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DataEngine {
    /// The language, or `None` when strings are used as written.
    pub lang: Option<Lang>,
    /// The page's strings would go through the custom `markdownTemplateEngine`, which Brrrty
    /// doesn't run on them: one with template syntax is refused.
    custom: Option<&'static str>,
    /// The language whose delimiters 11ty looks for first, by the page's
    /// extension: `.liquid` and `.njk` check their own, `.md` and `.html`
    /// always compile.
    check: Option<Lang>,
    /// The language 11ty parses computed values with to order them
    /// (`parseForSymbols` of the page's preprocessor engine), or `None`
    /// when that engine has none.
    pub symbols: Option<Lang>,
    /// The strings go to 11ty's JavaScript engine (an override of `11ty.js`): it gives them back
    /// as written, but imports the template's file for an empty one.
    imports_empty: bool,
}

impl DataEngine {
    /// The engine of a JavaScript template: 11ty's JavaScript engine makes
    /// a template of a string that gives it back as written, so permalink
    /// and computed strings aren't compiled.
    pub fn raw() -> DataEngine {
        DataEngine {
            lang: None,
            custom: None,
            check: None,
            symbols: None,
            imports_empty: false,
        }
    }

    /// The engine of a template 11ty's JavaScript engine has by its extension (an alias's too),
    /// with the override `over`. That engine compiles every string, and orders computed values
    /// by running them.
    pub fn js_overridden(over: &Json, config: TemplateEngines) -> Result<DataEngine, Problem> {
        let engine = DataEngine::new("", Some(over), config)?;
        if engine.imports_empty {
            return Ok(DataEngine::raw());
        }
        Ok(DataEngine {
            check: None,
            symbols: None,
            ..engine
        })
    }

    /// Whether a string would run through a custom `markdownTemplateEngine` or
    /// `htmlTemplateEngine`.
    pub fn is_custom(&self) -> bool {
        self.custom.is_some()
    }

    /// The engine for a page with extension `ext` (lowercase).
    ///
    /// With an override, 11ty's `setEngineOverride` picks it: nothing for
    /// `html` or a falsy value, and for one with `md` the config's
    /// `markdownTemplateEngine` (probed: the override's own language only
    /// runs on the body). Without, the extension does.
    pub fn new(
        ext: &str,
        over: Option<&Json>,
        config: TemplateEngines,
    ) -> Result<DataEngine, Problem> {
        let md = config.markdown.lang();
        let by_ext = |ext: &str| match ext {
            "md" => md,
            "html" => config.html.lang(),
            "njk" => Some(Lang::Nunjucks),
            "webc" => Some(Lang::Webc),
            _ => Some(Lang::Liquid),
        };
        let (lang, imports_empty) = match over {
            None => (by_ext(ext), false),
            Some(over) => match parse_override(over)? {
                (true, _) => (md, false),
                (false, Some(name)) => match override_named(&name, over)? {
                    Named::Lang(l) => (Some(l), false),
                    Named::Js => (None, true),
                },
                (false, None) => (None, false),
            },
        };
        let check = match ext {
            "md" | "html" => None,
            "njk" => Some(Lang::Nunjucks),
            "webc" => Some(Lang::Webc),
            _ => Some(Lang::Liquid),
        };
        // The custom engine whose key names the refusal, when the page's strings would use it.
        let custom = match over {
            None => match ext {
                "md" => Some(config.markdown),
                "html" => Some(config.html),
                _ => None,
            },
            Some(over) => parse_override(over)?.0.then_some(config.markdown),
        }
        .filter(|e| matches!(e, FormatEngine::Custom(_)))
        .map(|_| {
            if ext == "html" && over.is_none() {
                "htmlTemplateEngine"
            } else {
                "markdownTemplateEngine"
            }
        });
        Ok(DataEngine {
            lang,
            custom,
            check,
            symbols: by_ext(ext),
            imports_empty,
        })
    }

    /// Whether 11ty compiles `s` (`needsCompilation`). A string with none
    /// of the language's delimiters renders as written either way.
    ///
    /// 11ty checks with the page's own engine until a string compiles, and
    /// with the override's after. They only disagree on a `.liquid` page
    /// whose strings run as Nunjucks, for a string whose only tag is a
    /// Nunjucks comment: with more than one string to render (`repeated`),
    /// which way it goes depends on the order 11ty renders them, so it is
    /// refused.
    pub fn compiles(&self, s: &str, repeated: bool) -> Result<bool, Problem> {
        if let Some(key) = self.custom {
            // 11ty runs the engine's `compile` on every string, plain or not.
            return Err(custom_refusal(
                key,
                "a permalink or computed value on this page",
            ));
        }
        if self.imports_empty && s.is_empty() {
            return Err(empty_js_text(
                "this page has an empty computed value or permalink",
            ));
        }
        let Some(lang) = self.lang else {
            return Ok(false);
        };
        if lang == Lang::Webc {
            // WebC has no `{{ }}`: a string that uses it needs the dynamic engine.
            if s.contains("{{") || s.contains("{%") {
                return Err(Problem::error(
                    codes::COMPUTED_UNSUPPORTED,
                    "a permalink or computed value with `{{ }}` or `{% %}` on a page whose template language is WebC: Brrrty doesn't follow how 11ty renders it yet",
                )
                .with_help("Write the value without template syntax, or set `templateEngineOverride` on the page."));
            }
            return Ok(false);
        }
        let ours = has_tags(lang, s);
        let first = self.check.is_none_or(|c| has_tags(c, s));
        if ours && !first && repeated {
            return Err(Problem::error(
                codes::COMPUTED_UNSUPPORTED,
                "a value whose only Nunjucks tag is a comment (`{#`), on a `.liquid` page whose `templateEngineOverride` runs Nunjucks: 11ty compiles it or not depending on the order it renders the page's values",
            )
            .with_help("Remove the comment, or add `{{ \"\" }}` to the value so it is always compiled."));
        }
        Ok(ours && first)
    }
}

/// How many lines of `text` come before `body`, its tail.
pub(crate) fn body_line(text: &str, body: &str) -> usize {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text[..text.len() - body.len()].matches('\n').count()
}

/// A Liquid error as a problem in `path`, whose body starts after
/// `offset` lines. `page` names the page being rendered when it is another
/// file.
pub(crate) fn liquid_problem(
    e: &LiquidError,
    path: PathBuf,
    offset: usize,
    page: Option<&Path>,
) -> Problem {
    let code = match e.kind {
        ErrorKind::UnknownFilter => codes::LIQUID_UNKNOWN_FILTER,
        ErrorKind::Render => codes::LIQUID_RENDER,
        ErrorKind::Limit => codes::LIQUID_LIMIT,
        // Only the syntax highlighting plugin's `{% highlight %}` refuses
        // or fails.
        ErrorKind::Unsupported => codes::SYNTAX_HIGHLIGHT_UNSUPPORTED,
        ErrorKind::TagFailed => codes::SYNTAX_HIGHLIGHT_FAILED,
        ErrorKind::Syntax | ErrorKind::UnknownTag | ErrorKind::Unclosed | ErrorKind::TooDeep => {
            codes::LIQUID_SYNTAX
        }
    };
    let message = match page {
        Some(page) if page != path => {
            format!("{} while rendering {}", e.message, page.display())
        }
        _ => e.message.clone(),
    };
    let mut p = Problem::error(code, message)
        .with_path(path)
        .at(e.line + offset, e.column);
    if let Some(help) = &e.help {
        p = p.with_help(help.clone());
    }
    p
}

/// A page ready to render.
pub(crate) struct Job<'a> {
    /// Relative to the project root.
    pub shown: &'a Path,
    /// The canonical file, which Nunjucks resolves `./` includes against;
    /// `None` for a virtual template.
    pub real: Option<&'a Path>,
    pub body: &'a str,
    pub body_line: usize,
    pub engines: Engines,
    pub data: &'a IndexMap<String, Value>,
    /// Keys of `data` its Nunjucks templates don't see (see [`without_hidden`]).
    pub hidden: &'a [String],
    pub layouts: &'a [Arc<LayoutFile>],
    /// A feed's template, which Brrrty renders itself.
    pub feed: Option<&'a crate::plugins::rss::FeedTemplate>,
    /// For a JavaScript template: the `page` of its first page, which 11ty
    /// keeps as `this.page`.
    pub first: Option<&'a Value>,
    /// Keys the page's data lacks because Brrrty can't supply them, and
    /// why: a JavaScript template or layout reading one is refused.
    pub traps: &'a [(String, String)],
    /// Why the page has no `collections`, when the collections can't be
    /// built: a JavaScript template or layout reading it is refused.
    pub gap: Option<&'a str>,
    /// The page is in the collections, which hold its data.
    pub in_collections: bool,
    /// The keys of `data` that only the page's own front matter gives.
    pub own_keys: &'a [String],
}

impl Job<'_> {
    /// Whether its content may read the collections where Brrrty doesn't
    /// see it: a feed, or a JavaScript template, in Node.
    pub fn may_read_collections_unseen(&self) -> bool {
        self.feed.is_some()
            || matches!(
                self.engines,
                Engines::Js(_)
                    | Engines::MarkdownJs(_)
                    | Engines::HtmlJs(_)
                    | Engines::JsMarkdown(_)
            )
    }
}

/// What one layout read of the `collections`.
pub(crate) struct LayoutReads {
    pub reads: brrrty_js::traps::Reads,
    /// A custom extension's render: the replay check can give it its lists in another order.
    pub own_lists: bool,
}

/// Tells one layout's reads from those before it on this thread, which has all of them again once
/// this drops.
struct Reading {
    before: Option<brrrty_js::traps::Reads>,
    handed: bool,
    unnamed: bool,
}

impl Reading {
    fn start() -> Reading {
        Reading {
            before: Some(brrrty_js::traps::swap_reads(Default::default())),
            handed: brrrty_js::traps::swap_handed(false),
            unnamed: brrrty_js::traps::swap_unnamed(false),
        }
    }

    fn finish(mut self, js: bool) -> LayoutReads {
        let (mut reads, handed, unnamed) = self.end();
        // A custom extension's render is handed all of them too, and says which it read.
        reads.all |= unnamed || handed && !js;
        LayoutReads {
            reads,
            own_lists: js && !unnamed,
        }
    }

    fn end(&mut self) -> (brrrty_js::traps::Reads, bool, bool) {
        let Some(mut all) = self.before.take() else {
            return Default::default();
        };
        let mine = brrrty_js::traps::swap_reads(Default::default());
        all.add(mine.clone());
        brrrty_js::traps::swap_reads(all);
        let handed = brrrty_js::traps::swap_handed(false);
        brrrty_js::traps::swap_handed(handed || self.handed);
        let unnamed = brrrty_js::traps::swap_unnamed(false);
        brrrty_js::traps::swap_unnamed(unnamed || self.unnamed);
        (mine, handed, unnamed)
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.end();
    }
}

/// A rendered page and the variables it read that nothing defined.
pub(crate) struct Output {
    pub html: String,
    pub undefined: BTreeSet<String>,
    /// What a JavaScript template or layout gave, as it gave it, when that
    /// isn't text: `undefined` (11ty writes no file), a number, an array.
    pub js: Option<Value>,
    /// The page's own render reversed `pagination.items` in place (in the
    /// page, an include, a parent template or a macro), so its layouts see
    /// the new order. Only a content render sets it.
    pub reversed: bool,
    /// The page's own render resolved to a Buffer. Only a content render sets it.
    pub buffer: bool,
    /// What the page's own render changed in the page's data, for its layouts. Of the layouts'
    /// render, what they wrote inside its objects.
    pub writes: Writes,
}

/// The keys 11ty itself goes by after a page's content rendered: `layout` picks the layout, the
/// transforms get `page`, and `content` and `collections` are what 11ty puts there.
const KEYS_11TY_READS: &[&str] = &["layout", "page", "content", "collections"];

/// The help on a page whose tag writes inside an object in its data that others may show.
pub(crate) const WRITES_INSIDE_HELP: &str = "11ty builds this page; Brrrty can't show the change everywhere 11ty does yet. Have the tag write to an object of its own instead (`ctx.push({ ...object })`).";

/// Refuses writes to the page's data that Brrrty doesn't follow: those 11ty itself acts on, and any
/// on a page in the collections. They hold that same data, and other pages have more ways to it than
/// Brrrty sees (a computed value, a list the config kept), so it is the page that writes that is
/// refused, whoever reads it.
fn check_writes(writes: &Writes, job: &Job<'_>, file: &Path) -> Result<(), Problem> {
    if let Some((key, tag)) = writes.counters().find(|(k, _)| KEYS_11TY_READS.contains(k)) {
        let eleventy = match key {
            "layout" => {
                "11ty stops the whole build here: it takes the number as the page's layout."
            }
            _ => "11ty builds this page; Brrrty can't follow that write yet.",
        };
        return Err(Problem::error(
            codes::DATA_UNSUPPORTED,
            format!(
                "`{{% {tag} {key} %}}` writes its count to `{key}` in the page's data, which 11ty goes by after the render"
            ),
        )
        .with_path(file)
        .with_help(format!(
            "{eleventy} Give the counter another name, or count with `assign` and `plus` (`{{% assign i = i | plus: 1 %}}`)."
        )));
    }
    let Some(key) = writes.keys_left().find(|k| KEYS_11TY_READS.contains(k)) else {
        // What it wrote inside an object is looked at once every page has rendered
        // ([`brrrty_js::traps::item_key_read`]).
        return match writes.changed_top() {
            Some(key) if job.in_collections => Err(Problem::error(
                codes::DATA_UNSUPPORTED,
                format!(
                    "a tag here writes to `{key}` in the page's data, which other pages can read through `collections`"
                ),
            )
            .with_path(file)
            .with_help(
                "11ty builds this page; Brrrty can't show other pages what a tag wrote yet. Set `eleventyExcludeFromCollections: true` on the page (its layouts still get what the tag writes), or have the tag write to the template's scope (`ctx.scopes[0]`) instead of `ctx.environments`.",
            )),
            _ => Ok(()),
        };
    };
    Err(Problem::error(
        codes::DATA_UNSUPPORTED,
        format!(
            "a tag here writes to `{key}` in the page's data, which 11ty goes by after the render"
        ),
    )
    .with_path(file)
    .with_help(
        "11ty builds this page; Brrrty can't follow that write yet. A tag can write any other key.",
    ))
}

pub(crate) struct Pipeline<'a> {
    pub langs: &'a Langs<'a>,
    pub markdown: &'a dyn MarkdownRenderer,
    /// 11ty's syntax highlighting plugin, when the config added it and it
    /// highlights Markdown.
    pub highlight: Option<&'a crate::plugins::syntaxhighlight::SyntaxHighlight>,
    /// Renderer rules on 11ty's library (`amendLibrary("md", ...)`).
    pub rules: Option<&'a (dyn brrrty_markdown::RenderRules + Send + Sync)>,
    /// The site's own markdown-it, in Node, which renders every page's Markdown instead of
    /// `markdown`.
    pub js_markdown: Option<&'a crate::options::JsMarkdown>,
    /// A feed entry's `renderTransforms`, when the site has transforms of its own.
    pub entry_transforms: Option<&'a crate::plugins::rss::feed::EntryTransforms<'a>>,
    /// The keys besides `content` that the installed 11ty gives layouts the child's content as.
    pub layout_content_keys: &'static [&'static str],
    /// Whether the site's `nunjucks` escapes a backslash, which a feed's template goes by.
    pub escape_backslash: bool,
}

/// The help on a page whose code Brrrty can't highlight exactly.
pub(crate) const HIGHLIGHT_HELP: &str = "Brrrty refuses this page rather than write it differently from 11ty; the rest of the site still builds";

/// The help on a page where the syntax highlighting plugin throws.
pub(crate) const HIGHLIGHT_THROWN_HELP: &str =
    "11ty stops the whole build here. Fix the code's language, or the plugin's options";

/// The problem for a fenced code block that the syntax highlighting plugin can't highlight as 11ty
/// does, here or once every page's content has rendered (`content.rs`).
pub(crate) fn highlight_problem(
    e: crate::plugins::syntaxhighlight::Error,
    language: &str,
    file: &Path,
    line: Option<usize>,
) -> Problem {
    let (code, message, help) = e.parts(&format!("the fenced code block in `{language}`"));
    let p = Problem::error(code, message)
        .with_help(help)
        .with_path(file);
    match line {
        Some(l) => p.at(l, 1),
        None => p,
    }
}

impl Pipeline<'_> {
    /// Whether a custom Liquid tag (`addLiquidTag`) may run in the page's own content.
    pub fn runs_liquid_tag(&self, job: &Job<'_>) -> bool {
        let lang = match job.engines {
            Engines::Template(lang) => Some(lang),
            Engines::Markdown { pre } => pre,
            Engines::Raw
            | Engines::Js(_)
            | Engines::MarkdownJs(_)
            | Engines::HtmlJs(_)
            | Engines::JsMarkdown(_) => None,
        };
        lang == Some(Lang::Liquid)
            && self
                .langs
                .liquid_in_node(&job.shown.display().to_string(), job.body)
    }

    /// The page's content without its layouts: what 11ty calls
    /// `templateContent`, and what a collection item's `content` holds.
    /// `content`, and when it fails, what the page read that nothing
    /// defined before it did: a read of a collection Brrrty can't give is
    /// the reason the page failed, not the error it caused.
    pub fn content(&self, job: &Job<'_>) -> Result<Output, (Problem, BTreeSet<String>)> {
        let mut undefined = BTreeSet::new();
        let r = self.content_into(job, &mut undefined);
        over(r, undefined)
    }

    fn content_into(
        &self,
        job: &Job<'_>,
        undefined: &mut BTreeSet<String>,
    ) -> Result<Output, Problem> {
        let reversed = std::cell::Cell::new(false);
        let writes = std::cell::RefCell::new(Writes::default());
        let page = |lang: Lang, undefined: &mut BTreeSet<String>| -> Result<String, Problem> {
            // Without its delimiters, a body renders as written.
            if !has_tags(lang, job.body) {
                return Ok(job.body.to_string());
            }
            let name = job.shown.display().to_string();
            let t = self
                .langs
                .compile(lang, &name, job.real, job.body)
                .map_err(|e| self.problem(&e, job))?;
            let hidden = match lang {
                Lang::Nunjucks => job.hidden,
                _ => &[],
            };
            let data = Value::Object(Arc::new(without_hidden(job.data, hidden).into_owned()));
            let r = self.render(&t, &data, undefined, job, ChunkMode::Reverse)?;
            check_writes(&r.writes, job, job.shown)?;
            reversed.set(r.reversed);
            *writes.borrow_mut() = r.writes;
            Ok(r.output)
        };
        if let Some(feed) = job.feed {
            let r = crate::plugins::rss::feed::render(
                feed,
                job.data,
                self.entry_transforms,
                self.escape_backslash,
            )
            .map_err(|e| match e {
                FeedError::Failed(why) => Problem::error(codes::FEED_FAILED, format!("this feed can't be built: {why}"))
                    .with_path(job.shown)
                    .with_help("11ty stops the whole build here. Fix the feed's options in brrrty.config.rhai, or the data it reads."),
                FeedError::Unsupported { input_path, why } => Problem::error(
                    codes::FEED_UNSUPPORTED,
                    format!("this feed can't be built the way 11ty builds it: the entry for {input_path} {why}"),
                )
                .with_path(job.shown)
                .with_help("11ty builds this feed; Brrrty can't match it yet. Nothing in the feed's options changes that."),
            })?;
            return Ok(Output {
                html: r.text,
                undefined: r.undefined,
                js: None,
                reversed: false,
                buffer: false,
                writes: Writes::default(),
            });
        }
        let html = match job.engines {
            Engines::Js(id) => {
                let data = Value::Object(Arc::new(job.data.clone()));
                let (made, buffer) =
                    js_render(id, &data, job.first, &js_data_traps(job), job.shown)?;
                return match made {
                    Value::String(s) => Ok(Output {
                        html: s.to_string(),
                        undefined: std::mem::take(undefined),
                        js: None,
                        reversed: false,
                        buffer,
                        writes: Writes::default(),
                    }),
                    other => Ok(Output {
                        html: String::new(),
                        undefined: std::mem::take(undefined),
                        js: Some(other),
                        reversed: false,
                        buffer: false,
                        writes: Writes::default(),
                    }),
                };
            }
            Engines::JsMarkdown(id) => {
                let data = Value::Object(Arc::new(job.data.clone()));
                let (made, buffer) =
                    js_render(id, &data, job.first, &js_data_traps(job), job.shown)?;
                let what = match &made {
                    Value::String(_) if buffer => "a Buffer".to_string(),
                    Value::String(s) => {
                        let html = self.render_markdown(s, job.shown, None, Some(job.data))?;
                        return Ok(Output {
                            html,
                            undefined: std::mem::take(undefined),
                            js: None,
                            reversed: false,
                            buffer: false,
                            writes: Writes::default(),
                        });
                    }
                    // value-wildcard-ok: Markdown throws on every value that isn't a string
                    other => crate::data::json_text(other),
                };
                return Err(Problem::error(
                    codes::JS_TEMPLATE_INVALID,
                    format!("this template's `render` returned {what}, and Markdown can only render text (its `templateEngineOverride` has `md`)"),
                )
                .with_path(job.shown)
                .with_help("11ty stops the whole build here. Return a string."));
            }
            Engines::MarkdownJs(id) | Engines::HtmlJs(id) => {
                let data = Value::Object(Arc::new(job.data.clone()));
                let (made, _) = js_render(id, &data, job.first, &js_data_traps(job), job.shown)?;
                let Value::String(s) = &made else {
                    return Err(Problem::error(
                        codes::JS_TEMPLATE_INVALID,
                        format!(
                            "the render function of the page's custom engine (`addExtension`) returned {}, not text",
                            crate::data::json_text(&made)
                        ),
                    )
                    .with_path(job.shown));
                };
                if matches!(job.engines, Engines::HtmlJs(_)) {
                    s.to_string()
                } else {
                    self.render_markdown(s, job.shown, None, Some(job.data))?
                }
            }
            Engines::Raw => job.body.to_string(),
            Engines::Template(lang) => page(lang, undefined)?,
            Engines::Markdown { pre: Some(lang) } => {
                let source = page(lang, undefined)?;
                // A line in the page is only known when the template
                // language changed nothing.
                let line = (source == job.body).then_some(job.body_line);
                let data = writes.borrow().over(job.data).into_owned();
                self.render_markdown(&source, job.shown, line, Some(&data))?
            }
            Engines::Markdown { pre: None } => {
                self.render_markdown(job.body, job.shown, Some(job.body_line), Some(job.data))?
            }
        };
        Ok(Output {
            html,
            undefined: std::mem::take(undefined),
            js: None,
            reversed: reversed.get(),
            buffer: false,
            writes: writes.into_inner(),
        })
    }

    /// The page's layout chain around `content`, its rendered content (text,
    /// or what a JavaScript template gave). `js` in the result is what the
    /// last layout gave when that isn't text. A failure comes with what the
    /// layouts read that nothing defined, as [`Pipeline::content`]'s does. `reversed` and `writes`
    /// are what the content's render did ([`Output`]). Each layout's reads go to `reads`.
    pub fn layouts(
        &self,
        job: &Job<'_>,
        content: &Value,
        reversed: bool,
        writes: &Writes,
        reads: &mut Vec<LayoutReads>,
    ) -> Result<Output, (Problem, BTreeSet<String>)> {
        let mut undefined = BTreeSet::new();
        let r = self.layouts_into(job, content, reversed, writes, &mut undefined, reads);
        over(r, undefined)
    }

    fn layouts_into(
        &self,
        job: &Job<'_>,
        content: &Value,
        reversed: bool,
        writes: &Writes,
        undefined: &mut BTreeSet<String>,
        reads: &mut Vec<LayoutReads>,
    ) -> Result<Output, Problem> {
        let mut content = content.clone();
        let mut page_data = writes.over(job.data);
        let mut made = writes.made();
        let mut inside = Writes::default();
        // 11ty 3 gives each layout a copy of the page's data, which its writes end with. Before,
        // the page's layouts share the page's own.
        let shares_data = !self.layout_content_keys.is_empty();
        let mode = if reversed {
            ChunkMode::Frozen
        } else {
            ChunkMode::Free
        };
        for layout in job.layouts {
            if mode == ChunkMode::Frozen
                && !matches!(
                    &layout.kind,
                    Kind::Template(Compiled::Nunjucks(_))
                        | Kind::Markdown(Some(Compiled::Nunjucks(_)))
                )
                && !matches!(&layout.kind, Kind::Raw | Kind::Unrenderable(_))
            {
                return Err(Problem::error(
                    codes::NUNJUCKS_UNSUPPORTED,
                    "this page reverses `pagination.items` in place (11ty), and this layout could read the chunk in its old order",
                )
                .with_path(&layout.shown)
                .with_help("Brrrty matches only when the page's layouts are Nunjucks templates that don't read `pagination` or its alias; copy the items first with `.slice()` in the page"));
            }
            // 11ty renders a layout with `{ content, ...data }`; before 3.0
            // also `layoutContent` (and before 2.0 `_layoutContent`), set
            // after the data so they win over it.
            let mut with_content = IndexMap::with_capacity(page_data.len() + 3);
            with_content.insert("content".to_string(), content.clone());
            for (k, v) in page_data.iter() {
                with_content.insert(k.clone(), v.clone());
            }
            for key in self.layout_content_keys {
                with_content.insert((*key).to_string(), content.clone());
            }
            let layout_data = Value::Object(Arc::new(with_content));
            let text = |s: String| Value::String(s.into());
            let mut wrote = Writes::default();
            let reading = Reading::start();
            let mut template = |t: &Compiled, undefined: &mut BTreeSet<String>| {
                let seen = match (t, &layout_data) {
                    (Compiled::Nunjucks(_) | Compiled::JsNunjucks(_), Value::Object(o))
                        if !job.hidden.is_empty() =>
                    {
                        Cow::Owned(Value::Object(Arc::new(
                            without_hidden(o, job.hidden).into_owned(),
                        )))
                    }
                    // value-wildcard-ok: `layout_data` is the object made above
                    _ => Cow::Borrowed(&layout_data),
                };
                let r = self.render(t, &seen, undefined, job, mode)?;
                if shares_data {
                    check_writes(&r.writes, job, &layout.shown)?;
                    wrote = r.writes;
                } else {
                    // An object's copy is made for the page, so all its layouts have the same one.
                    wrote = r.writes.only_inside();
                }
                Ok::<String, Problem>(r.output)
            };
            content = match &layout.kind {
                Kind::Template(t) => text(template(t, undefined)?),
                Kind::Markdown(pre) => {
                    let out = match pre {
                        Some(t) => template(t, undefined)?,
                        None => layout.body.clone(),
                    };
                    text(self.render_markdown(&out, &layout.shown, None, Some(&page_data))?)
                }
                Kind::Raw => text(layout.body.clone()),
                Kind::Js(id) => {
                    js_render(*id, &layout_data, None, &js_data_traps(job), &layout.shown)?.0
                }
                // Pages with such a layout are refused before they get here.
                Kind::Unrenderable(p) => return Err(p.clone()),
            };
            reads.push(reading.finish(matches!(layout.kind, Kind::Js(_))));
            if let (true, Some(key)) = (made, wrote.inside().next()) {
                return Err(Problem::error(
                    codes::DATA_UNSUPPORTED,
                    format!(
                        "a tag here writes inside `{key}` in the page's data, after a tag put an object of its own there, which 11ty may show on other pages"
                    ),
                )
                .with_path(&layout.shown)
                .with_help(WRITES_INSIDE_HELP));
            }
            made |= wrote.made();
            if wrote.changed().is_some() {
                page_data = std::borrow::Cow::Owned(wrote.over(&page_data).into_owned());
            }
            inside.add_inside(wrote.only_inside());
        }
        Ok(match content {
            Value::String(s) => Output {
                html: s.to_string(),
                undefined: std::mem::take(undefined),
                js: None,
                reversed: false,
                buffer: false,
                writes: inside,
            },
            other => Output {
                html: String::new(),
                undefined: std::mem::take(undefined),
                js: Some(other),
                reversed: false,
                buffer: false,
                writes: inside,
            },
        })
    }

    /// Renders Markdown, turning a panic in the Markdown library into a Problem for this page.
    /// `line` is the line `source` starts after in `file`, when it is the file's own text.
    pub(crate) fn render_markdown(
        &self,
        source: &str,
        file: &Path,
        line: Option<usize>,
        data: Option<&IndexMap<String, Value>>,
    ) -> Result<String, Problem> {
        if let Some(js) = self.js_markdown {
            // The syntax highlighting plugin's highlighter runs inside the site's library, in
            // Node (see `markdownRunner`). Renderer rules would change the same library: Brrrty
            // can't say which wins as 11ty does.
            if self.rules.is_some() {
                return Err(Problem::error(
                    codes::MARKDOWN_RENDER_FAILED,
                    "Brrrty can't use renderer rules from `amend_library(\"md\", ...)` in brrrty.config.rhai together with the markdown-it library from your 11ty config yet",
                )
                .with_path(file)
                .with_help("do the change in the 11ty config's own `amendLibrary(\"md\", ...)` instead, so it runs on the same library"));
            }
            if js.rhai_highlight_unused {
                return Err(Problem::error(
                    codes::MARKDOWN_RENDER_FAILED,
                    "Brrrty can't apply the `syntaxhighlight` plugin from brrrty.config.rhai to the markdown-it library from your 11ty config: that library is only highlighted by your 11ty config's own `addPlugin(syntaxHighlight)`",
                )
                .with_path(file)
                .with_help("call `eleventyConfig.addPlugin(syntaxHighlight)` in the 11ty config (and drop `add_plugin(\"syntaxhighlight\")` from brrrty.config.rhai), or remove the plugin"));
            }
            let problem = |(language, e): (String, _)| highlight_problem(e, &language, file, None);
            let yaml = match self.highlight {
                Some(plugin) => plugin.library_markdown(source, file).map_err(problem)?,
                None => false,
            };
            let following = brrrty_js::functions::HighlightedGuard::start();
            let html = (js.run)(source, data, yaml);
            let highlighted = brrrty_js::functions::take_highlighted();
            drop(following);
            let html = html.map_err(|why| {
                let why = why
                    .strip_prefix(brrrty_js::REFUSAL_PREFIX)
                    .unwrap_or(&why)
                    .to_string();
                Problem::error(
                    codes::MARKDOWN_RENDER_FAILED,
                    format!("the markdown-it library from your 11ty config failed on this file: {why}"),
                )
                .with_path(file)
                .with_help("11ty stops the build when its Markdown library throws; fix the library or the Markdown it chokes on")
            })?;
            if let Some(plugin) = self.highlight {
                // Node wrote the class as often as its own order of the pages had it.
                if let Some(times) = plugin
                    .library_rendered(&highlighted, file)
                    .map_err(problem)?
                {
                    return Ok(crate::plugins::syntaxhighlight::class_times(&html, times));
                }
            }
            return Ok(html);
        }
        // `Err(Ok(why))` is a construct the Markdown library refuses; `Err(Err(p))` a highlight
        // problem or a renderer rule that failed.
        let rule_failed = |why: String| {
            Problem::error(codes::MARKDOWN_RULE_FAILED, why)
                .with_path(file)
                .with_help("fix the markdown-it renderer rule named above in your config (`config.amend_library(\"md\", ...)`)")
        };
        let with_rules = |highlight: Option<&mut brrrty_markdown::Highlight<'_>>| {
            let rules = self.rules.expect("called with rules");
            self.markdown
                .try_render_with_rules(source, highlight, rules)
                .map_err(|e| match e {
                    brrrty_markdown::RenderError::Refused(why) => Ok(why),
                    brrrty_markdown::RenderError::Rule(why) => Err(rule_failed(why)),
                })
        };
        let render = || -> Result<String, Result<String, Problem>> {
            let Some(plugin) = self.highlight else {
                if self.rules.is_some() {
                    return with_rules(None);
                }
                return self.markdown.try_render(source).map_err(Ok);
            };
            let mut page = plugin.page();
            let mut failed = None;
            let mut highlight = |fence: &brrrty_markdown::Fence<'_>| {
                if failed.is_some() {
                    return None;
                }
                page.at(file, line.map_or(0, |l| l + fence.line));
                match page.markdown(fence.content, fence.language) {
                    Ok(html) => Some(html),
                    Err(e) => {
                        let language = fence.language.split('/').next().unwrap_or("");
                        failed = Some(highlight_problem(
                            e,
                            language,
                            file,
                            line.map(|l| l + fence.line),
                        ));
                        None
                    }
                }
            };
            let html = if self.rules.is_some() {
                with_rules(Some(&mut highlight))
            } else {
                self.markdown
                    .try_render_highlighted(source, &mut highlight)
                    .map_err(Ok)
            };
            match failed {
                Some(p) => Err(Err(p)),
                None => html,
            }
        };
        let refused = |why: String| {
            Problem::error(
                codes::MARKDOWN_RENDER_FAILED,
                format!("Brrrty can't render this Markdown exactly yet: {why}"),
            )
            .with_path(file)
            .with_help("rewrite the construct named above (or put it in a code block) until Brrrty supports it; markdown-it would render it differently from what Brrrty would write")
        };
        crate::contain::catch(render)
            .map_err(|why| {
                Problem::error(
                    codes::MARKDOWN_RENDER_FAILED,
                    format!("the Markdown renderer failed on this file: {why}"),
                )
                .with_path(file)
                .with_help(
                    "this is a bug in Brrrty's Markdown library. Changing the Markdown near the construct it chokes on (for example, putting `~~strikethrough~~` or emphasis on one line, or a blank line before a list) usually works around it. Please report the file at https://github.com/brrrty/brrrty/issues",
                )
            })?
            .map_err(|e| match e {
                Ok(why) => refused(why),
                Err(p) => p,
            })
    }

    fn render(
        &self,
        t: &Compiled,
        data: &Value,
        undefined: &mut BTreeSet<String>,
        job: &Job<'_>,
        mode: ChunkMode,
    ) -> Result<Rendered, Problem> {
        let r = self
            .langs
            .render_chunked(t, data, &js_traps(job), mode, job.own_keys);
        // The next layout is given the text, and nothing the functions gave this template.
        undefined.extend(brrrty_js::functions::render_over());
        let mut r = r.map_err(|e| {
            undefined.extend(e.undefined().iter().cloned());
            self.problem(&e, job)
        })?;
        undefined.extend(std::mem::take(&mut r.undefined));
        Ok(r)
    }

    /// Where an error came from: the page, one of its layouts, or a
    /// template the loader found.
    fn problem(&self, e: &TplError, job: &Job<'_>) -> Problem {
        let template = Path::new(e.template());
        let (path, offset) = if template == job.shown {
            (job.shown.to_path_buf(), job.body_line)
        } else if let Some(l) = job.layouts.iter().find(|l| l.shown == template) {
            (l.shown.clone(), l.body_line)
        } else {
            (
                self.langs
                    .shown(e)
                    .unwrap_or_else(|| template.to_path_buf()),
                0,
            )
        };
        self.langs.problem(e, path, offset, Some(job.shown))
    }
}

/// What a page's content or layouts gave, with what is found now that they are over (see
/// [`brrrty_js::functions::render_over`]): not every engine goes through `Pipeline::render`.
fn over(
    r: Result<Output, Problem>,
    mut undefined: BTreeSet<String>,
) -> Result<Output, (Problem, BTreeSet<String>)> {
    let why = brrrty_js::functions::render_over();
    match r {
        Ok(mut o) => {
            o.undefined.extend(why);
            Ok(o)
        }
        Err(p) => {
            undefined.extend(why);
            Err((p, undefined))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LIQUID: Lang = Lang::Liquid;
    const NJK: Lang = Lang::Nunjucks;

    fn engines_with(
        ext: &str,
        over: Option<serde_json::Value>,
        config: TemplateEngines,
    ) -> Result<(Engines, String), &'static str> {
        engines_for(ext, over.map(|j| Json::from_json(&j)).as_ref(), config).map_err(|p| p.code)
    }

    fn engines(
        ext: &str,
        over: Option<serde_json::Value>,
    ) -> Result<(Engines, String), &'static str> {
        engines_with(ext, over, TemplateEngines::default())
    }

    /// Probed: `page.templateSyntax` and output for each override.
    #[test]
    fn overrides_like_11ty() {
        use Engines::*;
        let ok = |e, s: &str| Ok((e, s.to_string()));
        assert_eq!(
            engines("md", None),
            ok(Markdown { pre: Some(LIQUID) }, "liquid,md")
        );
        assert_eq!(engines("html", None), ok(Template(LIQUID), "liquid"));
        assert_eq!(engines("liquid", None), ok(Template(LIQUID), "liquid"));
        assert_eq!(engines("njk", None), ok(Template(NJK), "njk"));
        assert_eq!(
            engines("md", Some(json!("md"))),
            ok(Markdown { pre: None }, "md")
        );
        assert_eq!(
            engines("md", Some(json!("liquid"))),
            ok(Template(LIQUID), "liquid")
        );
        assert_eq!(
            engines("html", Some(json!("liquid,md"))),
            ok(Markdown { pre: Some(LIQUID) }, "liquid,md")
        );
        assert_eq!(
            engines("liquid", Some(json!("md,liquid"))),
            ok(Markdown { pre: Some(LIQUID) }, "liquid,md")
        );
        assert_eq!(engines("md", Some(json!("njk"))), ok(Template(NJK), "njk"));
        assert_eq!(
            engines("liquid", Some(json!("njk,md"))),
            ok(Markdown { pre: Some(NJK) }, "njk,md")
        );
        assert_eq!(
            engines("njk", Some(json!("md"))),
            ok(Markdown { pre: None }, "md")
        );
        assert_eq!(engines("md", Some(json!("html"))), ok(Raw, ""));
        assert_eq!(engines("md", Some(json!(" HTML , "))), ok(Raw, ""));
        assert_eq!(engines("liquid", Some(json!(false))), ok(Raw, "liquid"));
        assert_eq!(engines("njk", Some(json!(false))), ok(Raw, "njk"));
        assert_eq!(engines("liquid", Some(json!(null))), ok(Raw, "liquid"));
        assert_eq!(engines("liquid", Some(json!(""))), ok(Raw, "liquid"));
        assert_eq!(engines("md", Some(json!("11ty.js"))), ok(Raw, "11ty.js"));
        assert_eq!(
            engines("njk", Some(json!("md, 11TY.js"))),
            ok(Markdown { pre: None }, "11ty.js,md")
        );
        assert_eq!(
            engines("md", Some(json!("liquid,njk"))),
            Err(codes::TEMPLATE_ENGINE_OVERRIDE_INVALID)
        );
        assert_eq!(
            engines("md", Some(json!(5))),
            Err(codes::TEMPLATE_ENGINE_OVERRIDE_INVALID)
        );
        assert_eq!(
            engines("md", Some(json!("pug"))),
            Err(codes::TEMPLATE_ENGINE_OVERRIDE_INVALID)
        );
    }

    /// Probed: `markdownTemplateEngine` and `htmlTemplateEngine` of `njk`
    /// and `false`.
    #[test]
    fn config_engines_like_11ty() {
        use Engines::*;
        let ok = |e, s: &str| Ok((e, s.to_string()));
        let njk = TemplateEngines {
            markdown: FormatEngine::Lang(NJK),
            html: FormatEngine::Lang(NJK),
        };
        let off = TemplateEngines {
            markdown: FormatEngine::Off,
            html: FormatEngine::Off,
        };
        assert_eq!(
            engines_with("md", None, njk),
            ok(Markdown { pre: Some(NJK) }, "njk,md")
        );
        assert_eq!(engines_with("html", None, njk), ok(Template(NJK), "njk"));
        assert_eq!(
            engines_with("liquid", None, njk),
            ok(Template(LIQUID), "liquid")
        );
        assert_eq!(
            engines_with("md", None, off),
            ok(Markdown { pre: None }, "md")
        );
        assert_eq!(engines_with("html", None, off), ok(Raw, "html"));
        assert_eq!(engines_with("md", Some(json!(false)), off), ok(Raw, "md"));
    }

    fn data(ext: &str, over: Option<serde_json::Value>, config: TemplateEngines) -> DataEngine {
        DataEngine::new(ext, over.map(|j| Json::from_json(&j)).as_ref(), config).unwrap()
    }

    /// Probed: which language runs a page's permalink, and whether it is
    /// compiled at all.
    #[test]
    fn permalinks_compile_like_11ty() {
        let njk = TemplateEngines {
            markdown: FormatEngine::Lang(NJK),
            html: FormatEngine::Lang(NJK),
        };
        // An override with `md` runs the config's Markdown language.
        let d = data("md", Some(json!("liquid,md")), njk);
        assert_eq!(d.lang, Some(NJK));
        assert_eq!(d.compiles("/{# x #}/", true), Ok(true));
        assert_eq!(data("md", Some(json!("md")), njk).lang, Some(NJK));
        assert_eq!(data("njk", Some(json!("liquid")), njk).lang, Some(LIQUID));
        assert_eq!(data("njk", Some(json!("html")), njk).lang, None);
        assert_eq!(data("html", None, njk).lang, Some(NJK));
        assert_eq!(
            data("html", None, TemplateEngines::default()).lang,
            Some(LIQUID)
        );
        // `.liquid` checks for Liquid's delimiters first.
        let d = data("liquid", Some(json!("njk,md")), njk);
        assert_eq!(d.lang, Some(NJK));
        assert_eq!(d.compiles("/d{# x #}/", false), Ok(false));
        assert!(d.compiles("/d{# x #}/", true).is_err());
        assert_eq!(d.compiles("/{{ x }}{# x #}/", true), Ok(true));
        let d = data("njk", None, njk);
        assert_eq!(d.compiles("/{# x #}/", true), Ok(true));
        assert_eq!(d.compiles("/x/", true), Ok(false));
        // Symbols come from the extension's language, not the override's.
        assert_eq!(data("md", Some(json!("liquid,md")), njk).symbols, Some(NJK));
        assert_eq!(
            data("liquid", Some(json!("njk")), njk).symbols,
            Some(LIQUID)
        );
    }

    #[test]
    fn body_lines() {
        assert_eq!(body_line("---\na: 1\n---\nbody", "body"), 3);
        assert_eq!(body_line("\u{feff}---\n---\nb", "b"), 2);
        assert_eq!(body_line("plain", "plain"), 0);
    }
}
