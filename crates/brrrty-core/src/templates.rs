//! The template languages Brrrty runs, Liquid and Nunjucks, each with its
//! engine and the loader 11ty gives it, behind one interface.
//!
//! Every Nunjucks compile and render runs inside [`crate::contain::catch`]:
//! a panic in the engine refuses the page instead of ending the build.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brrrty_js::{Lacks, Loader, Value};
use brrrty_liquid::LiquidError;
use brrrty_nunjucks::{ChunkMode, NunjucksError};
use indexmap::IndexMap;

use crate::loader::FsLoader;
pub(crate) use crate::options::TemplateLanguage as Lang;
use crate::problem::{Problem, codes};

/// The help on a problem that is a bug in Brrrty's Nunjucks engine.
const NUNJUCKS_BUG_HELP: &str = "this is a bug in Brrrty's Nunjucks engine, not in your template. Please report the template at https://github.com/brrrty/brrrty/issues";

/// The help on a failure of the site's own Nunjucks environment that is Brrrty's, not the site's.
const JS_NJK_GAP_HELP: &str = "11ty builds this: it is a gap in how Brrrty runs the Nunjucks environment from `setLibrary(\"njk\", ...)`, not a problem in your site";

/// The help on a failure of a template rendered by the site's own LiquidJS that is Brrrty's gap, not the
/// site's.
const JS_LIQUID_GAP_HELP: &str = "11ty builds this: it is a gap in how Brrrty runs the tags from `addLiquidTag` and the shortcodes that read `this.ctx`, not a problem in your site";

/// The file names LiquidJS looks for when a template names the partial `name`: with `.liquid`
/// when it has no extension, then as written.
pub(crate) fn liquid_partial_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    if Path::new(name).extension().is_none() {
        names.insert(0, format!("{name}.liquid"));
    }
    names
}

/// A string of a page that is a template of its own, such as its permalink.
pub(crate) struct PageText<'a> {
    /// What messages about the text call it.
    pub name: &'a str,
    /// The page's file: a `./` or `../` partial is looked for next to it.
    pub page: &'a Path,
    pub source: &'a str,
}

/// Both engines and their loaders.
pub(crate) struct Langs<'a> {
    pub liquid: &'a brrrty_liquid::Engine,
    /// `_includes`, then the input folder.
    pub liquid_loader: &'a FsLoader,
    pub nunjucks: &'a brrrty_nunjucks::Engine,
    /// `_includes`, then the project folder.
    pub nunjucks_loader: &'a FsLoader,
    /// The site's own Nunjucks environment, in Node, which renders every Nunjucks template
    /// instead of `nunjucks`.
    pub js_njk: Option<&'a crate::options::JsNjk>,
    /// The custom Liquid tags of the JS config (`addLiquidTag`): a template that uses one renders
    /// in Node, with the site's own LiquidJS, instead of `liquid`.
    pub js_liquid: Option<LiquidInNode<'a>>,
    /// The WebC renderer, for `.webc` files and `htmlTemplateEngine: "webc"`.
    pub webc: &'a brrrty_webc::Webc,
    /// What to tell a page whose WebC expressions can't run: how to get a
    /// JavaScript runtime (data is off), or why there is none (no Node).
    pub webc_runtime_help: String,
    /// The bundles the config added: a WebC page's `<style>` and `<script>` go into them.
    pub bundles: Option<&'a crate::plugins::bundle::Bundles>,
    /// Where each text it compiles is noted.
    pub texts: crate::texts::Texts,
}

/// What renders the Liquid templates that use a custom tag.
pub(crate) struct LiquidInNode<'a> {
    pub js: &'a crate::options::JsLiquid,
    /// What Brrrty adds to LiquidJS besides the config's own functions (`liquidRunner`'s `host`).
    pub host: Value,
    /// Whether each partial, by its canonical path, uses a custom tag.
    partials: Mutex<HashMap<String, bool>>,
}

impl<'a> LiquidInNode<'a> {
    pub fn new(js: &'a crate::options::JsLiquid, host: Value) -> Self {
        LiquidInNode {
            js,
            host,
            partials: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `source` has a custom tag of its own: `{% name`, or a line of `{% liquid %}`. A
    /// tag inside a comment or a `raw` counts too, which only costs a trip to Node.
    fn has_tag(&self, source: &str) -> bool {
        let names = |word: &str| self.js.tags.iter().any(|t| t == word);
        tag_starts(source).any(|(name, rest)| {
            names(name)
                || (name == "liquid" && {
                    let body = rest.split("%}").next().unwrap_or(rest);
                    body.lines()
                        .any(|l| names(l.split_whitespace().next().unwrap_or("")))
                })
        })
    }
}

/// The tags of a Liquid source: each name as LiquidJS reads it, and the text after it.
fn tag_starts(source: &str) -> impl Iterator<Item = (&str, &str)> {
    source.split("{%").skip(1).map(|tag| {
        let tag = tag.strip_prefix('-').unwrap_or(tag).trim_start();
        let end = tag
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '?')) && c.is_ascii())
            .unwrap_or(tag.len());
        // `{% name-%}`: the dash is the tag's end.
        let name = tag[..end].trim_end_matches('-');
        (name, &tag[name.len()..])
    })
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
    fn eval(&self, code: &str, scope: &brrrty_webc::ExprScope<'_>) -> Result<Value, String> {
        self.calls.eval_expression(
            self.id,
            scope.mode,
            code,
            scope.local,
            scope.under,
            scope.setup,
        )
    }

    fn setup(&self, key: &str, file: &str, code: &str) -> Result<(), String> {
        self.calls.eval_setup(self.id, key, file, code)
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
    /// A Liquid template that uses a custom tag: the site's own LiquidJS renders it, in Node.
    JsLiquid(Arc<WebcSource>),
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
            Compiled::JsLiquid(w) => f.debug_tuple("JsLiquid").field(&w.name).finish(),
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
            TplError::Liquid(e) => e.undefined.as_deref().map_or(&[], |v| v.as_slice()),
            TplError::Nunjucks(e) => e.undefined.as_deref().map_or(&[], |v| v.as_slice()),
            TplError::Webc { .. } => &[],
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
    /// What it changed at the top level of the data it was given.
    pub writes: Writes,
}

/// What a render changed in its data. 11ty renders a page's content with the
/// page's own data object, so a change stays there for what renders or reads that data later. A
/// render here never changes its data: whoever asks for one has to say where its `Writes` go.
#[derive(Debug, Clone, Default)]
#[must_use]
pub(crate) struct Writes {
    /// Each key with its new value, or `None` for one it deleted.
    left: Vec<(String, Option<Value>)>,
    /// A key it changed and put back, when it read another page's content or asked Brrrty something
    /// in between.
    passing: Option<String>,
    /// Each key whose object it wrote inside, where that is the page's own (`objectWrites` in the
    /// worker), with the object as it left it.
    inside: Vec<(String, Value)>,
    /// It put an object there that the site's code may hold too.
    made: bool,
    /// The numbers Brrrty's own Liquid left with `increment` and `decrement`. A page in the
    /// collections isn't refused for them, unlike what a tag wrote (`left`).
    counters: Vec<(String, brrrty_liquid::Counter)>,
}

impl Writes {
    /// A key it changed, if it did, whether or not it put it back.
    pub fn changed(&self) -> Option<&str> {
        let counter = || self.counters.first().map(|(k, _)| k.as_str());
        self.changed_by_tag().or_else(counter)
    }

    /// As [`Writes::changed`], but not a counter: what a tag of the site changed.
    pub fn changed_by_tag(&self) -> Option<&str> {
        self.changed_top().or_else(|| self.inside().next())
    }

    /// As [`Writes::changed`], but not one it only wrote inside, or a counter.
    pub fn changed_top(&self) -> Option<&str> {
        let left = self.left.first().map(|(k, _)| k.as_str());
        left.or(self.passing.as_deref())
    }

    /// The keys whose object it wrote inside.
    pub fn inside(&self) -> impl Iterator<Item = &str> {
        self.inside.iter().map(|(k, _)| k.as_str())
    }

    /// Only what it wrote inside objects: what the next layout has of a layout's writes.
    pub fn only_inside(self) -> Writes {
        Writes {
            inside: self.inside,
            made: self.made,
            ..Writes::default()
        }
    }

    /// Adds what a `later` layout, which started from these, wrote inside objects.
    pub fn add_inside(&mut self, later: Writes) {
        for (key, value) in later.inside {
            self.inside.retain(|(k, _)| *k != key);
            self.inside.push((key, value));
        }
        self.made |= later.made;
    }

    /// Whether an object the site's code may hold is in the data after them.
    pub fn made(&self) -> bool {
        self.made
    }

    /// Whether both leave the data the same, by `same`.
    pub fn agree(&self, other: &Writes, same: impl Fn(&Value, &Value) -> bool) -> bool {
        self.changed() == other.changed()
            && self.made == other.made
            && self.left.len() == other.left.len()
            && self.left.iter().zip(&other.left).all(|((k, x), (l, y))| {
                k == l
                    && match (x, y) {
                        (None, None) => true,
                        (Some(x), Some(y)) => same(x, y),
                        _ => false,
                    }
            })
            && self.counters.len() == other.counters.len()
            && self
                .counters
                .iter()
                .zip(&other.counters)
                .all(|((k, x), (l, y))| k == l && same(&x.value, &y.value))
            && self.inside.len() == other.inside.len()
            && self
                .inside
                .iter()
                .zip(&other.inside)
                .all(|((k, x), (l, y))| k == l && same(x, y))
    }

    /// Each key a tag of the site left changed. Counters aren't among them.
    pub fn keys_left(&self) -> impl Iterator<Item = &str> {
        self.left.iter().map(|(k, _)| k.as_str())
    }

    /// Each counter it left, with the tag that wrote it.
    pub fn counters(&self) -> impl Iterator<Item = (&str, &'static str)> {
        self.counters.iter().map(|(k, c)| (k.as_str(), c.tag))
    }

    /// `data` as it is after them.
    pub fn over<'d>(&self, data: &'d IndexMap<String, Value>) -> Cow<'d, IndexMap<String, Value>> {
        let mut data = Cow::Borrowed(data);
        let counters = self.counters.iter().map(|(k, c)| (k, &c.value));
        for (key, value) in self.inside.iter().map(|(k, v)| (k, v)).chain(counters) {
            data.to_mut().insert(key.clone(), value.clone());
        }
        for (key, value) in &self.left {
            match value {
                Some(v) => {
                    data.to_mut().insert(key.clone(), v.clone());
                }
                None => {
                    data.to_mut().shift_remove(key);
                }
            }
        }
        data
    }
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
        if let Some(texts) = &self.texts {
            texts.note(name, source);
        }
        match lang {
            Lang::Liquid if self.liquid_in_node(name, source) => {
                Ok(Compiled::JsLiquid(Arc::new(WebcSource {
                    name: name.to_string(),
                    path: path.map(Path::to_path_buf),
                    source: source.to_string(),
                })))
            }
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

    /// Renders `t`, which isn't a page's content or layout, with `data`. A tag of the site that
    /// changes the top level of that data is refused: 11ty keeps the change (the page's content, layouts and
    /// collections see what a permalink or a computed value wrote). `lacks` are the keys `data`
    /// lacks though 11ty has them.
    pub fn render(&self, t: &Compiled, data: &Value, lacks: &Lacks) -> Result<Rendered, TplError> {
        let r = self.render_chunked(t, data, lacks, ChunkMode::Free, &[])?;
        if let (Some(key), Compiled::JsLiquid(w)) = (r.writes.changed(), t) {
            return Err(TplError::Liquid(LiquidError {
                kind: brrrty_liquid::ErrorKind::Render,
                message: format!(
                    "a tag here writes to `{key}` in the data it renders with, which 11ty then gives the page's content, layouts and collections; Brrrty follows that only from a page's content"
                ),
                template: w.name.clone(),
                line: 1,
                column: 1,
                help: Some(JS_LIQUID_GAP_HELP.to_string()),
                undefined: None,
            }));
        }
        Ok(r)
    }

    /// Renders `t` with `data`, treating the page's pagination chunk as
    /// `mode` says (Nunjucks only; Liquid has no such rule). `own_keys` are the keys of `data` that
    /// only the page's own front matter gives, and `lacks` those it lacks though 11ty has them.
    pub fn render_chunked(
        &self,
        t: &Compiled,
        data: &Value,
        lacks: &Lacks,
        mode: ChunkMode,
        own_keys: &[String],
    ) -> Result<Rendered, TplError> {
        match t {
            Compiled::Liquid(t) => self
                .liquid
                .render_tracked(t, data, lacks, self.liquid_loader)
                .map(|r| Rendered {
                    output: r.output,
                    undefined: r.undefined,
                    reversed: false,
                    writes: Writes {
                        counters: r.counters,
                        ..Writes::default()
                    },
                })
                .map_err(TplError::Liquid),
            Compiled::Nunjucks(c) => {
                let r = crate::contain::catch(|| {
                    self.nunjucks
                        .render_chunked(c, data, lacks, self.nunjucks_loader, mode)
                });
                match r {
                    Ok(Ok(r)) => Ok(Rendered {
                        output: r.output,
                        undefined: r.undefined,
                        reversed: r.reversed,
                        writes: Writes::default(),
                    }),
                    Ok(Err(e)) => Err(TplError::Nunjucks(e)),
                    Err(why) => Err(TplError::Nunjucks(crashed(c.name(), why))),
                }
            }
            Compiled::JsLiquid(w) => {
                let node = self.js_liquid.as_ref().expect("compiled for LiquidJS");
                self.run_js_liquid(node, w, data, own_keys)
                    .map_err(TplError::Liquid)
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
                        writes: Writes::default(),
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
                    Ok(Ok(r)) => {
                        let mut url = String::new();
                        if let Value::String(u) = data.get("page").get("url") {
                            url = u.to_string();
                        }
                        // One decision: with no bundle plugin, or no bundle of a hoisted type,
                        // 11ty gives the code nowhere to go either (its plugin throws);
                        // dropping it would write a page without its CSS/JS.
                        let placed = match self.bundles {
                            Some(b) => b.add_webc(&url, &r),
                            None => r
                                .hoisted_types()
                                .is_empty()
                                .then_some(())
                                .ok_or_else(|| r.hoisted_types()),
                        };
                        if let Err(missing) = placed {
                            let names = missing
                                .iter()
                                .map(|n| format!("`{n}`"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            return Err(TplError::Webc {
                                error: brrrty_webc::WebcError::Unsupported {
                                    construct: format!(
                                        "`<style>`/`<script>` bundling into page bundles with no {names} bundle (`addBundle`)"
                                    ),
                                    location: if r.asset_sources.is_empty() {
                                        format!(" in {}", w.name)
                                    } else {
                                        format!(
                                            " in {} (from {})",
                                            w.name,
                                            r.asset_sources.join(", ")
                                        )
                                    },
                                },
                                template: w.name.clone(),
                            });
                        }
                        Ok(Rendered {
                            output: r.html,
                            undefined: Vec::new(),
                            reversed: false,
                            writes: Writes::default(),
                        })
                    }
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

    /// The path and text of the partial that the Liquid template `from` calls `name`.
    pub fn liquid_partial(&self, name: &str, from: &str) -> Option<(String, String)> {
        liquid_partial_names(name)
            .iter()
            .find_map(|n| self.liquid_loader.load_from(n, from).ok())
    }

    /// Whether the site's own LiquidJS renders this Liquid source, a text of the file `from`: it
    /// uses a custom tag (`addLiquidTag`) or a shortcode that reads `this.ctx`, or includes a
    /// partial that does, or one only the render can name.
    pub fn liquid_in_node(&self, from: &str, source: &str) -> bool {
        let Some(node) = &self.js_liquid else {
            return false;
        };
        let mut seen = HashSet::new();
        let uses = self.reaches_tag(node, from, source, &mut seen);
        if !uses {
            // Nothing any of them includes has a tag. (When one does, the others aren't all seen.)
            let mut known = node.partials.lock().unwrap_or_else(|e| e.into_inner());
            known.extend(seen.into_iter().map(|p| (p, false)));
        }
        uses
    }

    fn reaches_tag(
        &self,
        node: &LiquidInNode<'_>,
        from: &str,
        source: &str,
        seen: &mut HashSet<String>,
    ) -> bool {
        if node.has_tag(source) {
            return true;
        }
        // Most templates have no partial, and need no parse to say so.
        if !tag_starts(source).any(|(n, _)| matches!(n, "include" | "render" | "layout" | "liquid"))
        {
            return false;
        }
        // One that doesn't parse has the same error either way; Brrrty's own is the better one.
        let Ok(t) = self.liquid.parse_unchecked("", source) else {
            return false;
        };
        let (names, unnamed) = crate::scan::liquid_partials(&t);
        unnamed
            || names.iter().any(|name| {
                let Some((real, source)) = self.liquid_partial(name, from) else {
                    return false;
                };
                let known = node.partials.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(known) = known.get(&real).copied() {
                    return known;
                }
                drop(known);
                if !seen.insert(real.clone()) {
                    return false;
                }
                let uses = self.reaches_tag(node, &real, &source, seen);
                if uses {
                    let mut known = node.partials.lock().unwrap_or_else(|e| e.into_inner());
                    known.insert(real, true);
                }
                uses
            })
    }

    /// The site's own LiquidJS renders `w`, once: a filter or tag Brrrty runs itself is answered
    /// during that render.
    fn run_js_liquid(
        &self,
        node: &LiquidInNode<'_>,
        w: &WebcSource,
        data: &Value,
        own_keys: &[String],
    ) -> Result<Rendered, LiquidError> {
        let error = |message: String, at: Option<(String, usize, usize)>, help: &str| {
            let (template, line, column) = at.unwrap_or_else(|| (w.name.clone(), 1, 1));
            LiquidError {
                kind: brrrty_liquid::ErrorKind::Render,
                message,
                template,
                line,
                column,
                help: Some(help.to_string()),
                undefined: None,
            }
        };
        let file = w.path.as_ref().map(|p| p.display().to_string());
        let out = (node.js.run)(&w.source, data, file.as_deref(), &node.host, own_keys).map_err(|why| {
            let why = why.strip_prefix(brrrty_js::REFUSAL_PREFIX).unwrap_or(&why);
            error(
                format!(
                    "rendering with the site's own LiquidJS, for its `addLiquidTag` tags or `this.ctx` shortcodes: {why}"
                ),
                None,
                JS_LIQUID_GAP_HELP,
            )
        })?;
        if let Value::String(html) = out.get("html") {
            let undefined = match out.get("undefined") {
                Value::Array(names) => names.iter().map(|n| n.to_js_string()).collect(),
                // value-wildcard-ok: the worker always sends a list
                _ => Vec::new(),
            };
            if let Value::Array(names) = out.get("reads") {
                brrrty_js::traps::note_reads(
                    names.iter().map(|n| n.to_js_string()),
                    matches!(out.get("readAll"), Value::Bool(true)),
                );
            }
            let pairs = |name: &str| -> Vec<(String, Value)> {
                let Value::Array(pairs) = out.get(name) else {
                    return Vec::new();
                };
                let pair = |pair: &Value| match pair {
                    Value::Array(pair) => match pair.as_slice() {
                        [key, value] => Some((key.to_js_string(), value.clone())),
                        _ => None,
                    },
                    // value-wildcard-ok: the worker always sends pairs
                    _ => None,
                };
                pairs.iter().filter_map(pair).collect()
            };
            let mut writes: Vec<_> = pairs("set")
                .into_iter()
                .map(|(k, v)| (k, Some(v)))
                .collect();
            if let Value::Array(removed) = out.get("removed") {
                writes.extend(removed.iter().map(|k| (k.to_js_string(), None)));
            }
            return Ok(Rendered {
                output: html.to_string(),
                undefined,
                reversed: false,
                writes: Writes {
                    left: writes,
                    passing: match out.get("changed") {
                        Value::String(key) => Some(key.to_string()),
                        // value-wildcard-ok: nothing was changed by then
                        _ => None,
                    },
                    inside: pairs("inside"),
                    made: matches!(out.get("made"), Value::Bool(true)),
                    counters: Vec::new(),
                },
            });
        }
        let number = |k: &str| match out.get(k) {
            Value::Number(n) if n >= 1.0 => Some(n as usize),
            // value-wildcard-ok: an error with no place in a template
            _ => None,
        };
        // A partial is named by its path, the template itself by what LiquidJS was given.
        let template = match out.get("file") {
            Value::String(f) if Path::new(&*f).is_absolute() => f.to_string(),
            // value-wildcard-ok: any other name is this template's
            _ => w.name.clone(),
        };
        let at = number("line")
            .zip(number("column"))
            .map(|(line, column)| (template, line, column));
        Err(error(
            out.get("brrrtyThrew").to_js_string(),
            at,
            "11ty stops the build when a Liquid template, or a tag, filter or shortcode it uses, throws",
        ))
    }

    /// The site's own Nunjucks environment renders `w`, once: a filter it lacks but Brrrty has
    /// (11ty's own, the config's) is answered by Brrrty during that render.
    fn run_js_njk(
        &self,
        js: &crate::options::JsNjk,
        w: &WebcSource,
        file: Option<&str>,
        data: &Value,
    ) -> Result<String, NunjucksError> {
        let error = |message: String, help: &str| NunjucksError {
            kind: brrrty_nunjucks::ErrorKind::Render,
            message,
            template: w.name.clone(),
            line: None,
            column: None,
            help: Some(help.to_string()),
            undefined: None,
        };
        let out = (js.run)(&w.source, data, &w.name, file).map_err(|why| {
            error(
                why.strip_prefix(brrrty_js::REFUSAL_PREFIX)
                    .unwrap_or(&why)
                    .to_string(),
                JS_NJK_GAP_HELP,
            )
        })?;
        match out {
            Value::String(html) => Ok(html.to_string()),
            Value::Object(o) if o.contains_key("brrrtyThrew") => Err(error(
                o["brrrtyThrew"].to_js_string(),
                "11ty stops the build when the site's Nunjucks environment, a filter or a global from the config throws",
            )),
            // value-wildcard-ok: any other reply is not text, whatever it is
            other => Err(error(
                format!(
                    "the site's Nunjucks environment gave {}, not text",
                    other.to_js_string()
                ),
                JS_NJK_GAP_HELP,
            )),
        }
    }

    /// Compiles and renders a string that has no file of its own, adding what it read
    /// undefined to `undefined`. `data` is the
    /// page's, so its `page` is the `this.page` of what the text calls.
    pub fn render_string(
        &self,
        lang: Lang,
        text: PageText<'_>,
        data: &Value,
        lacks: &Lacks,
        undefined: &mut BTreeSet<String>,
    ) -> Result<String, TplError> {
        let _own = match data {
            Value::Object(data) => Some(brrrty_js::functions::OwnPageGuard::enter(data)),
            // value-wildcard-ok: a page's data is an object
            _ => None,
        };
        // The first name a text is noted by is the one kept.
        if let Some(texts) = &self.texts {
            texts.note(text.name, text.source);
        }
        let page = text.page.display().to_string();
        let t = self.compile(lang, &page, None, text.source)?;
        let r = self.render(&t, data, lacks)?;
        // Only a permalink or computed value gets here. `render` also renders the text of
        // `renderTemplate`, where a count isn't the page's.
        if let Some((key, tag)) = r.writes.counters().next() {
            return Err(TplError::Liquid(LiquidError {
                kind: brrrty_liquid::ErrorKind::Render,
                message: format!(
                    "`{{% {tag} {key} %}}` counts here, and 11ty gives the count to the page's content, layouts and collections, which Brrrty can't follow from here"
                ),
                template: page,
                line: 1,
                column: 1,
                help: Some(format!(
                    "11ty builds this page; Brrrty can't follow that write yet. Count in the page's content instead, or use `plus` here (`{{% assign i = 0 | plus: 1 %}}`) in place of `{tag}`."
                )),
                undefined: None,
            }));
        }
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
        match e {
            TplError::Liquid(e) => crate::render::liquid_problem(e, path, offset, page),
            TplError::Nunjucks(e) => nunjucks_problem(e, path, offset, page),
            TplError::Webc { error, .. } => {
                webc_problem(error, path, page, &self.webc_runtime_help)
            }
        }
    }
}

/// A WebC error as a problem in `path`. WebC errors have no line.
fn webc_problem(
    e: &brrrty_webc::WebcError,
    path: PathBuf,
    page: Option<&Path>,
    runtime_help: &str,
) -> Problem {
    let code = match e {
        brrrty_webc::WebcError::Unsupported { .. } | brrrty_webc::WebcError::NoRuntime { .. } => {
            codes::WEBC_UNSUPPORTED
        }
        _ => codes::WEBC_RENDER,
    };
    let message = match page {
        Some(page) if page != path => format!("{e} while rendering {}", page.display()),
        _ => e.to_string(),
    };
    let p = Problem::error(code, message).with_path(path);
    match e {
        brrrty_webc::WebcError::NoRuntime { .. } => p.with_help(runtime_help.to_string()),
        _ => p,
    }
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
        ErrorKind::HighlightUnsupported => codes::SYNTAX_HIGHLIGHT_UNSUPPORTED,
        ErrorKind::HighlightFailed => codes::SYNTAX_HIGHLIGHT_FAILED,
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
    } else {
        match e.kind {
            ErrorKind::HighlightUnsupported => p = p.with_help(crate::render::HIGHLIGHT_HELP),
            ErrorKind::HighlightFailed => p = p.with_help(crate::render::HIGHLIGHT_THROWN_HELP),
            _ => {}
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(tags: &[&str]) -> crate::options::JsLiquid {
        crate::options::JsLiquid {
            tags: tags.iter().map(|t| t.to_string()).collect(),
            run: Arc::new(|_, _, _, _, _| Err("not run".to_string())),
        }
    }

    #[test]
    fn a_custom_tag_is_found_however_it_is_written() {
        let js = node(&["hi", "assign_local"]);
        let l = LiquidInNode::new(&js, Value::Undefined);
        for yes in [
            "{% hi %}",
            "{%hi%}",
            "a {%- hi -%} b",
            "{%-hi-%}",
            "{%\n  hi 'x'\n%}",
            "{% if a %}{% assign_local b = 1 %}{% endif %}",
            "{% liquid\n  assign a = 1\n  hi a\n%}",
        ] {
            assert!(l.has_tag(yes), "{yes}");
        }
        for no in [
            "",
            "hi",
            "{{ hi }}",
            "{% high %}",
            "{% hi_there %}",
            "{% hi-there %}",
            "{% assign hi = 1 %}",
            "{% liquid\n  assign hi = 1\n%} hi",
        ] {
            assert!(!l.has_tag(no), "{no}");
        }
    }
}
