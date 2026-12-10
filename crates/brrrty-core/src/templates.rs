//! The template languages Brrrty runs, Liquid and Nunjucks, each with its
//! engine and the loader 11ty gives it, behind one interface.
//!
//! Every Nunjucks compile and render runs inside [`crate::contain::catch`]:
//! a panic in the engine refuses the page instead of ending the build.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::{Loader, Value};
use brrrty_liquid::LiquidError;
use brrrty_nunjucks::{ChunkMode, NunjucksError};

use crate::loader::FsLoader;
pub(crate) use crate::options::TemplateLanguage as Lang;
use crate::problem::{Problem, codes};

/// The help on a problem that is a bug in Brrrty's Nunjucks engine.
const NUNJUCKS_BUG_HELP: &str = "this is a bug in Brrrty's Nunjucks engine, not in your template. Please report the template at https://github.com/brrrty/brrrty/issues";

/// The help on a failure of the site's own Nunjucks environment that is Brrrty's, not the site's.
const JS_NJK_GAP_HELP: &str = "11ty builds this: it is a gap in how Brrrty runs the Nunjucks environment from `setLibrary(\"njk\", ...)`, not a problem in your site";

/// Both engines and their loaders.
pub(crate) struct Langs<'a> {
    pub liquid: &'a brrrty_liquid::Engine,
    /// `_includes`, then the input folder.
    pub liquid_loader: &'a FsLoader,
    pub nunjucks: &'a brrrty_nunjucks::Engine,
    /// `_includes`, then the project folder.
    pub nunjucks_loader: &'a FsLoader,
    /// The config added 11ty's syntax highlighting plugin for Nunjucks,
    /// whose paired `{% highlight %}` shortcode is refused.
    pub nunjucks_highlight: bool,
    /// The site's own Nunjucks environment, in Node, which renders every Nunjucks template
    /// instead of `nunjucks`.
    pub js_njk: Option<&'a crate::options::JsNjk>,
    /// The WebC renderer, for `.webc` files and `htmlTemplateEngine: "webc"`.
    pub webc: &'a brrrty_webc::Webc,
}

/// Runs a WebC component's expressions in the build's JavaScript runtime.
struct CallsEval {
    calls: Arc<crate::data::JsCalls>,
}

impl brrrty_webc::Evaluator for CallsEval {
    fn session(&self, data: &Value) -> Result<Box<dyn brrrty_webc::Session + '_>, String> {
        let id = self.calls.open_page(data)?;
        Ok(Box::new(CallsSession {
            calls: &self.calls,
            id,
        }))
    }
}

/// One page render's expressions; dropping it forgets the page's data.
struct CallsSession<'a> {
    calls: &'a crate::data::JsCalls,
    id: u64,
}

impl brrrty_webc::Session for CallsSession<'_> {
    fn eval(&self, code: &str, page_data: bool, local: &Value) -> Result<Value, String> {
        self.calls.eval_expression(self.id, page_data, code, local)
    }
}

impl Drop for CallsSession<'_> {
    fn drop(&mut self) {
        self.calls.close_page(self.id);
    }
}

/// A template ready to render.
#[derive(Clone)]
pub(crate) enum Compiled {
    Liquid(brrrty_liquid::Template),
    Nunjucks(brrrty_nunjucks::Compiled),
    Webc(Arc<WebcSource>),
    /// A Nunjucks template the site's own environment renders, in Node.
    JsNunjucks(Arc<WebcSource>),
}

/// A WebC template: it is parsed with its components when it renders.
#[derive(Debug)]
pub(crate) struct WebcSource {
    pub name: String,
    pub path: Option<PathBuf>,
    pub source: String,
}

impl std::fmt::Debug for Compiled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Compiled::Liquid(t) => f.debug_tuple("Liquid").field(t).finish(),
            Compiled::Nunjucks(c) => f.debug_tuple("Nunjucks").field(&c.name()).finish(),
            Compiled::Webc(w) => f.debug_tuple("Webc").field(&w.name).finish(),
            Compiled::JsNunjucks(w) => f.debug_tuple("JsNunjucks").field(&w.name).finish(),
        }
    }
}

/// An error from either engine.
#[derive(Debug)]
pub(crate) enum TplError {
    Liquid(LiquidError),
    Nunjucks(NunjucksError),
    Webc {
        error: brrrty_webc::WebcError,
        template: String,
    },
}

impl TplError {
    /// The engine's message.
    pub fn message(&self) -> String {
        match self {
            TplError::Liquid(e) => e.message.clone(),
            TplError::Nunjucks(e) => e.message.clone(),
            TplError::Webc { error, .. } => error.to_string(),
        }
    }

    /// What the render read that nothing defined before it failed.
    pub fn undefined(&self) -> &[String] {
        match self {
            TplError::Liquid(_) | TplError::Webc { .. } => &[],
            TplError::Nunjucks(e) => e.undefined.as_deref().map_or(&[], |v| v.as_slice()),
        }
    }

    /// The name of the template the error is in, as the engine knows it.
    pub fn template(&self) -> &str {
        match self {
            TplError::Liquid(e) => &e.template,
            TplError::Nunjucks(e) => &e.template,
            TplError::Webc { template, .. } => template,
        }
    }
}

/// What a render gave.
pub(crate) struct Rendered {
    pub output: String,
    pub undefined: Vec<String>,
    /// It reversed the page's `pagination.items` in place (Nunjucks).
    pub reversed: bool,
}

/// Whether `source` has anything `lang` would run: 11ty leaves a string
/// without its delimiters as written (`needsCompilation`).
pub(crate) fn has_tags(lang: Lang, source: &str) -> bool {
    lang == Lang::Webc
        || source.contains("{{")
        || source.contains("{%")
        || (lang == Lang::Nunjucks && source.contains("{#"))
}

/// A panic in the Nunjucks engine, as one of its errors.
fn crashed(template: &str, why: String) -> NunjucksError {
    NunjucksError {
        kind: brrrty_nunjucks::ErrorKind::Render,
        message: format!("Brrrty's Nunjucks engine crashed: {why}"),
        template: template.to_string(),
        line: None,
        column: None,
        help: Some(NUNJUCKS_BUG_HELP.to_string()),
        undefined: None,
    }
}

impl Langs<'_> {
    /// Compiles `source`, named `name` in errors. `path` is the template's
    /// canonical file, which Nunjucks resolves `./` names against.
    pub fn compile(
        &self,
        lang: Lang,
        name: &str,
        path: Option<&Path>,
        source: &str,
    ) -> Result<Compiled, TplError> {
        match lang {
            Lang::Liquid => self
                .liquid
                .parse(name, source)
                .map(Compiled::Liquid)
                .map_err(TplError::Liquid),
            Lang::Nunjucks if self.js_njk.is_some() => {
                Ok(Compiled::JsNunjucks(Arc::new(WebcSource {
                    name: name.to_string(),
                    path: path.map(Path::to_path_buf),
                    source: source.to_string(),
                })))
            }
            Lang::Nunjucks => {
                let compiled = crate::contain::catch(|| match path {
                    Some(p) => self
                        .nunjucks
                        .compile_at(name, &p.display().to_string(), source),
                    None => self.nunjucks.compile(name, source),
                });
                match compiled {
                    Ok(r) => r.map(Compiled::Nunjucks).map_err(TplError::Nunjucks),
                    Err(why) => Err(TplError::Nunjucks(crashed(name, why))),
                }
            }
            Lang::Webc => Ok(Compiled::Webc(Arc::new(WebcSource {
                name: name.to_string(),
                path: path.map(Path::to_path_buf),
                source: source.to_string(),
            }))),
        }
    }

    /// Renders `t` with `data`.
    pub fn render(&self, t: &Compiled, data: &Value) -> Result<Rendered, TplError> {
        self.render_chunked(t, data, ChunkMode::Free)
    }

    /// Renders `t` with `data`, treating the page's pagination chunk as
    /// `mode` says (Nunjucks only; Liquid has no such rule).
    pub fn render_chunked(
        &self,
        t: &Compiled,
        data: &Value,
        mode: ChunkMode,
    ) -> Result<Rendered, TplError> {
        match t {
            Compiled::Liquid(t) => self
                .liquid
                .render_tracked(t, data, self.liquid_loader)
                .map(|r| Rendered {
                    output: r.output,
                    undefined: r.undefined,
                    reversed: false,
                })
                .map_err(TplError::Liquid),
            Compiled::Nunjucks(c) => {
                let r = crate::contain::catch(|| {
                    self.nunjucks
                        .render_chunked(c, data, self.nunjucks_loader, mode)
                });
                match r {
                    Ok(Ok(r)) => Ok(Rendered {
                        output: r.output,
                        undefined: r.undefined,
                        reversed: r.reversed,
                    }),
                    Ok(Err(e)) => Err(TplError::Nunjucks(e)),
                    Err(why) => Err(TplError::Nunjucks(crashed(c.name(), why))),
                }
            }
            Compiled::JsNunjucks(w) => {
                let js = self.js_njk.expect("compiled for the site's environment");
                let file = w.path.as_ref().map(|p| p.display().to_string());
                let r = crate::contain::catch(|| self.run_js_njk(js, w, file.as_deref(), data));
                match r {
                    Ok(Ok(output)) => Ok(Rendered {
                        output,
                        undefined: Vec::new(),
                        reversed: false,
                    }),
                    Ok(Err(e)) => Err(TplError::Nunjucks(e)),
                    Err(why) => Err(TplError::Nunjucks(crashed(&w.name, why))),
                }
            }
            Compiled::Webc(w) => {
                // 11ty's plugin compiles pages and layouts with no slots: a layout's
                // `<slot>` shows its fallback, and `content` is read with `@raw`/`@html`
                // (refused by the engine for now).
                // Expressions run in the JavaScript runtime the build started
                // for the config and data; with none, they are refused.
                let evaluator = crate::data::js_calls().map(|calls| CallsEval { calls });
                let r = crate::contain::catch(|| {
                    let page = evaluator
                        .as_ref()
                        .map(|evaluator| brrrty_webc::PageScope { data, evaluator });
                    self.webc.render(&w.source, w.path.as_deref(), page)
                });
                match r {
                    Ok(Ok(r)) if r.has_assets() => Err(TplError::Webc {
                        // 11ty puts these in the page's bundles; Brrrty doesn't yet,
                        // and dropping them would write a page without its CSS/JS.
                        error: brrrty_webc::WebcError::Unsupported {
                            construct: "`<style>`/`<script>` bundling into page bundles"
                                .to_string(),
                            location: if r.asset_sources.is_empty() {
                                format!(" in {}", w.name)
                            } else {
                                format!(" in {} (from {})", w.name, r.asset_sources.join(", "))
                            },
                        },
                        template: w.name.clone(),
                    }),
                    Ok(Ok(r)) => Ok(Rendered {
                        output: r.html,
                        undefined: Vec::new(),
                        reversed: false,
                    }),
                    Ok(Err(error)) => Err(TplError::Webc {
                        error,
                        template: w.name.clone(),
                    }),
                    Err(why) => Err(TplError::Webc {
                        error: brrrty_webc::WebcError::Invalid(format!(
                            "Brrrty's WebC engine crashed: {why}"
                        )),
                        template: w.name.clone(),
                    }),
                }
            }
        }
    }

    /// The site's own Nunjucks environment renders `w`. A filter the environment lacks but
    /// Brrrty has (11ty's own, the config's) is run here: the environment says which calls it
    /// needs, and is asked again with their results until it needs no more.
    fn run_js_njk(
        &self,
        js: &crate::options::JsNjk,
        w: &WebcSource,
        file: Option<&str>,
        data: &Value,
    ) -> Result<String, NunjucksError> {
        /// A round whose filters were run needs at most as many more rounds as calls nest.
        const ROUNDS: usize = 64;
        let error = |message: String, help: &str| NunjucksError {
            kind: brrrty_nunjucks::ErrorKind::Render,
            message,
            template: w.name.clone(),
            line: None,
            column: None,
            help: Some(help.to_string()),
            undefined: None,
        };
        let mut known: indexmap::IndexMap<String, Value> = indexmap::IndexMap::new();
        for _ in 0..ROUNDS {
            let known_value = Value::Object(Arc::new(known.clone()));
            let out = (js.run)(&w.source, data, &w.name, file, &known_value).map_err(|why| {
                error(
                    why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                        .unwrap_or(&why)
                        .to_string(),
                    JS_NJK_GAP_HELP,
                )
            })?;
            match out {
                Value::String(html) => return Ok(html.to_string()),
                Value::Object(o) if o.contains_key("brrrtyThrew") => {
                    return Err(error(
                        o["brrrtyThrew"].to_js_string(),
                        "11ty stops the build when the site's Nunjucks environment, a filter or a global from the config throws",
                    ));
                }
                Value::Object(o) if o.contains_key("brrrtyNeeds") => {
                    let Value::Array(needs) = &o["brrrtyNeeds"] else {
                        break;
                    };
                    for need in needs.iter() {
                        known.insert(
                            need.get("key").to_js_string(),
                            self.run_host_filter(need, data),
                        );
                    }
                }
                // value-wildcard-ok: any other reply is not text, whatever it is
                other => {
                    return Err(error(
                        format!(
                            "the site's Nunjucks environment gave {}, not text",
                            other.to_js_string()
                        ),
                        JS_NJK_GAP_HELP,
                    ));
                }
            }
        }
        Err(error(
            "a filter Brrrty runs for the site's Nunjucks environment keeps asking for more filters".to_string(),
            JS_NJK_GAP_HELP,
        ))
    }

    /// One call of a filter the site's environment lacks, as `{ v, safe }`, or
    /// `{ err, refused }` when it throws or Brrrty has no such filter.
    fn run_host_filter(&self, need: &Value, data: &Value) -> Value {
        use brrrty_js::FilterEnv;
        let object = |pairs: Vec<(&str, Value)>| {
            Value::Object(Arc::new(
                pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            ))
        };
        let failed = |why: String, refused: bool| {
            object(vec![
                ("err", Value::String(why.into())),
                ("refused", Value::Bool(refused)),
            ])
        };
        let name = need.get("name").to_js_string();
        let Some(f) = self.nunjucks.registered_filter(&name) else {
            return failed(
                format!(
                    "the filter `{name}` is not in the site's Nunjucks environment, and Brrrty has no filter of that name to add (11ty adds its own and its plugins' filters to that environment)"
                ),
                true,
            );
        };
        let args: Vec<Value> = match need.get("args") {
            Value::Array(a) => a.to_vec(),
            // value-wildcard-ok: no list of arguments is no arguments
            _ => Vec::new(),
        };
        let safe: Vec<bool> = match need.get("safe") {
            Value::Array(a) => a.iter().map(|b| matches!(b, Value::Bool(true))).collect(),
            // value-wildcard-ok: no list of flags is no safe arguments
            _ => Vec::new(),
        };
        let mut env = FilterEnv::new(self.nunjucks.timezone());
        env.page = Some(data.get("page")).filter(|p| !matches!(p, Value::Undefined));
        env.eleventy = Some(data.get("eleventy")).filter(|p| !matches!(p, Value::Undefined));
        env.input_safe = safe.first().copied().unwrap_or(false);
        env.args_safe = safe.get(1..).unwrap_or(&[]).to_vec();
        if let Some(Value::Object(o)) = args.last()
            && args.len() > 1
            && o.contains_key("__keywords")
        {
            env.kwargs = o
                .iter()
                .filter(|(k, _)| k.as_str() != "__keywords")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
        }
        let input = args.first().cloned().unwrap_or(Value::Undefined);
        let rest = args.get(1..).unwrap_or(&[]);
        match f(&input, rest, &env) {
            Ok(v) => object(vec![("v", v), ("safe", Value::Bool(env.did_return_safe()))]),
            Err(m) => match m.strip_prefix(brrrty_js::REFUSAL_PREFIX) {
                Some(rest) => failed(rest.to_string(), true),
                None => failed(format!("Error in Nunjucks Filter `{name}`: {m}"), false),
            },
        }
    }

    /// Compiles and renders a string that has no file, such as a
    /// permalink, adding what it read undefined to `undefined`.
    pub fn render_string(
        &self,
        lang: Lang,
        name: &str,
        source: &str,
        data: &Value,
        undefined: &mut BTreeSet<String>,
    ) -> Result<String, TplError> {
        let t = self.compile(lang, name, None, source)?;
        let r = self.render(&t, data)?;
        undefined.extend(r.undefined);
        Ok(r.output)
    }

    /// Where a template an engine named lives, relative to the project
    /// root, when the loader found it: Liquid names partials by their
    /// canonical path, Nunjucks by the name the template wrote.
    pub fn shown(&self, e: &TplError) -> Option<PathBuf> {
        let name = Path::new(e.template());
        let loader = match e {
            TplError::Liquid(_) => self.liquid_loader,
            TplError::Nunjucks(_) => self.nunjucks_loader,
            TplError::Webc { .. } => return None,
        };
        if name.is_absolute()
            && let Some(shown) = loader.shown(name)
        {
            return Some(shown);
        }
        match e {
            TplError::Nunjucks(_) => {
                let (real, _) = loader.load(e.template()).ok()?;
                loader.shown(Path::new(&real))
            }
            TplError::Liquid(_) | TplError::Webc { .. } => None,
        }
    }

    /// The error as a problem in `path`, whose text starts after `offset`
    /// lines. `page` names the page being rendered when it is another file.
    pub fn problem(
        &self,
        e: &TplError,
        path: PathBuf,
        offset: usize,
        page: Option<&Path>,
    ) -> Problem {
        let p = match e {
            TplError::Liquid(e) => crate::render::liquid_problem(e, path, offset, page),
            TplError::Nunjucks(e) => nunjucks_problem(e, path, offset, page),
            TplError::Webc { error, .. } => webc_problem(error, path, page),
        };
        highlight_tag_problem(p, self.nunjucks_highlight)
    }
}

/// A WebC error as a problem in `path`. WebC errors have no line.
fn webc_problem(e: &brrrty_webc::WebcError, path: PathBuf, page: Option<&Path>) -> Problem {
    let code = match e {
        brrrty_webc::WebcError::Unsupported { .. } => codes::WEBC_UNSUPPORTED,
        _ => codes::WEBC_RENDER,
    };
    let message = match page {
        Some(page) if page != path => format!("{e} while rendering {}", page.display()),
        _ => e.to_string(),
    };
    Problem::error(code, message).with_path(path)
}

/// A Nunjucks error as a problem in `path`, whose text starts after
/// `offset` lines.
pub(crate) fn nunjucks_problem(
    e: &NunjucksError,
    path: PathBuf,
    offset: usize,
    page: Option<&Path>,
) -> Problem {
    use brrrty_nunjucks::ErrorKind;
    let code = match e.kind {
        ErrorKind::Syntax | ErrorKind::TooDeep => codes::NUNJUCKS_SYNTAX,
        ErrorKind::Unsupported => codes::NUNJUCKS_UNSUPPORTED,
        ErrorKind::Limit => codes::NUNJUCKS_LIMIT,
        _ => codes::NUNJUCKS_RENDER,
    };
    let message = match page {
        Some(page) if page != path => {
            format!("{} while rendering {}", e.message, page.display())
        }
        _ => e.message.clone(),
    };
    let mut p = Problem::error(code, message).with_path(path);
    if let Some(line) = e.line {
        p = p.at(line + offset, e.column.unwrap_or(1));
    }
    if let Some(help) = &e.help {
        p = p.with_help(help.clone());
    }
    p
}

/// A `{% highlight %}` in a Nunjucks template, in a site whose syntax
/// highlighting plugin adds that paired shortcode to Nunjucks: said as
/// such, not as an unknown tag. Liquid's tag, and Markdown's fences, are
/// highlighted.
pub(crate) fn highlight_tag_problem(p: Problem, nunjucks_highlight: bool) -> Problem {
    if nunjucks_highlight
        && p.code == codes::NUNJUCKS_SYNTAX
        && p.message
            .strip_prefix("unknown block tag: highlight")
            .is_some_and(|rest| {
                !rest.starts_with(|c: char| c == '_' || c == '$' || c.is_alphanumeric())
            })
    {
        Problem {
            code: codes::SYNTAX_HIGHLIGHT_UNSUPPORTED,
            message: "this page uses `{% highlight %}` in Nunjucks, the syntax highlighting plugin's paired shortcode, which Brrrty doesn't run yet".to_string(),
            help: Some(format!(
                "Brrrty highlights Markdown code fences and Liquid's `{{% highlight %}}`. {}",
                crate::render::HIGHLIGHT_HELP
            )),
            ..p
        }
    } else {
        p
    }
}
