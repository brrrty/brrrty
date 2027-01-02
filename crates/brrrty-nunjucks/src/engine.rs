//! The public engine: options, filters, globals, and compile and render
//! entry points.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use brrrty_js::{Loader, Tz, Value};

use crate::compile::Program;
use crate::error::NunjucksError;
use crate::render::{ChunkMode, Rendered, Renderer};

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// The zone a date is printed in, as `Date.prototype.toString` prints
    /// it in the process's zone.
    pub timezone: Tz,
    /// Nunjucks's `autoescape`, which 11ty leaves on.
    pub autoescape: bool,
    /// Nunjucks's `trimBlocks` and `lstripBlocks`, which 11ty leaves off.
    pub lex: crate::LexOptions,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            timezone: Tz::Local,
            autoescape: true,
            lex: crate::LexOptions::default(),
        }
    }
}

/// A filter: `(input, arguments, what the filter can see)`. It is the
/// shared [`brrrty_js::FilterFn`], so one filter can serve Liquid and
/// Nunjucks.
///
/// The arguments are the ones written, in order. Keyword arguments arrive
/// as a last object argument that also has `__keywords: true`, as
/// Nunjucks passes them to a JavaScript filter, and again, taken apart,
/// in [`FilterEnv::kwargs`]. A `SafeString` input or argument arrives as
/// its text, with [`FilterEnv::input_safe`] or [`FilterEnv::args_safe`]
/// set. An `Err` becomes a render error where the filter was used.
pub type FilterFn = brrrty_js::FilterFn;

/// A compiled template, ready to render.
#[derive(Clone)]
pub struct Compiled {
    pub(crate) program: Arc<Program>,
}

impl Compiled {
    /// The name errors show.
    pub fn name(&self) -> &str {
        &self.program.name
    }
}

pub struct Engine {
    pub(crate) options: EngineOptions,
    pub(crate) filters: HashMap<String, FilterFn>,
    /// The filters that are JavaScript functions: they can be handed an object another one returned.
    pub(crate) js_filters: std::collections::HashSet<String>,
    /// See [`Engine::mark_steady_filter`].
    pub(crate) steady: std::collections::HashSet<String>,
    /// The filters and shortcodes marked as asynchronous.
    pub(crate) async_calls: std::collections::HashSet<String>,
    /// Those of `async_calls` that take a callback.
    pub(crate) callback_calls: std::collections::HashSet<String>,
    /// See [`Engine::set_waits_everywhere`].
    pub(crate) waits_everywhere: bool,
    pub(crate) globals: HashMap<String, Value>,
    /// The tags the config's shortcodes add.
    pub(crate) shortcodes: crate::parser::Shortcodes,
    /// Bytes a render may write in all, captures and macros included.
    pub(crate) output_limit: usize,
    /// The most items a loop or `range()` may have.
    pub(crate) item_limit: usize,
    /// The most loop iterations a render may run in all, nested loops,
    /// includes and macros together.
    pub(crate) step_limit: usize,
    /// See [`Engine::set_escape_backslash`].
    pub(crate) escape_backslash: bool,
    /// The templates others include, import or extend, by the name they were loaded under.
    loaded: RwLock<HashMap<String, Loaded>>,
}

/// A compiled template and the text it was compiled from.
struct Loaded {
    source: String,
    program: Arc<Program>,
}

/// The most a render may write: 512 MiB.
const OUTPUT_LIMIT: usize = 512 * 1024 * 1024;

impl Engine {
    pub fn new(options: EngineOptions) -> Engine {
        Engine {
            options,
            filters: HashMap::new(),
            js_filters: Default::default(),
            steady: Default::default(),
            async_calls: Default::default(),
            callback_calls: Default::default(),
            waits_everywhere: false,
            globals: HashMap::new(),
            shortcodes: HashMap::new(),
            output_limit: OUTPUT_LIMIT,
            item_limit: crate::render::MAX_ITEMS,
            step_limit: crate::render::MAX_STEPS,
            escape_backslash: true,
            loaded: RwLock::default(),
        }
    }

    pub fn options(&self) -> &EngineOptions {
        &self.options
    }

    /// Adds or replaces the filter `name`. It takes the place of a
    /// Nunjucks filter of the same name, as `addFilter` does.
    pub fn register_filter(&mut self, name: &str, f: FilterFn) {
        self.js_filters.remove(name);
        self.steady.remove(name);
        self.async_calls.remove(name);
        self.callback_calls.remove(name);
        self.filters.insert(name.to_string(), f);
    }

    /// The registered filter `name` does nothing but give a result, which follows its arguments and
    /// the page: a loop that calls it needn't run again to give the same.
    pub fn mark_steady_filter(&mut self, name: &str) {
        self.steady.insert(name.to_string());
    }

    /// [`Engine::register_filter`] for a filter that is a JavaScript function. Another JavaScript
    /// filter's object result (an instance of a class of the site's own) reaches it as that
    /// object, as every filter shares one JavaScript runtime in 11ty.
    pub fn register_js_filter(&mut self, name: &str, f: FilterFn) {
        self.register_filter(name, f);
        self.js_filters.insert(name.to_string());
    }

    /// Adds a tag `{% name args %}`, or with `paired` `{% name args %}body{% endname %}`, as
    /// 11ty's `addShortcode` and `addPairedShortcode` do. `f` gets the body (when paired), then
    /// the arguments written, with keyword arguments as a last object, and returns what the tag
    /// writes, which is not escaped. A shortcode takes the place of one of the same name.
    pub fn register_shortcode(&mut self, name: &str, paired: bool, f: FilterFn) {
        self.add_shortcode(name, paired, false, f);
    }

    /// Adds the paired tag `{% name args %}body{% endname %}` whose body `f` gets as written,
    /// not parsed or rendered, as the first argument: the way 11ty's `renderTemplate` tag
    /// reads it (a nested `name` tag and its end are part of the body). What `f` returns is
    /// written without escaping.
    pub fn register_raw_shortcode(&mut self, name: &str, f: FilterFn) {
        self.add_shortcode(name, true, true, f);
    }

    /// Says the filter `name` is asynchronous in 11ty, after registering it. A call to one is
    /// refused inside an `asyncAll`.
    pub fn mark_async_filter(&mut self, name: &str) {
        self.async_calls.insert(name.to_string());
    }

    /// Says the filter `name` is one Nunjucks hands a callback, after registering it. It may
    /// call that before it returns, or later.
    pub fn mark_callback_filter(&mut self, name: &str) {
        self.mark_async_filter(name);
        self.callback_calls.insert(name.to_string());
    }

    /// [`Engine::mark_async_filter`] for a shortcode.
    pub fn mark_async_shortcode(&mut self, name: &str) {
        self.async_calls
            .insert(format!("{}{name}", crate::parser::SHORTCODE_PREFIX));
    }

    /// Whether `escape` and autoescape write a backslash as `&#92;`, as they do unless the
    /// site's `nunjucks` is older than 3.2.4.
    pub fn set_escape_backslash(&mut self, escape: bool) {
        self.escape_backslash = escape;
    }

    /// Whether an asynchronous call is waited for wherever it is, as 11ty does from
    /// 4.0.0-alpha.9. Otherwise one in a macro, a `{% set %}` block or a file an `if` loads
    /// cuts the output or is refused, as Nunjucks 3 doesn't wait there.
    pub fn set_waits_everywhere(&mut self, waits: bool) {
        self.waits_everywhere = waits;
    }

    /// Turns on 11ty's `setAsync` tag.
    pub fn enable_set_async(&mut self) {
        self.forget_loaded();
        let end: &'static [&'static str] = &["endsetAsync"];
        self.shortcodes.insert(
            "setAsync".to_string(),
            crate::parser::ShortcodeTag {
                end: Some(end),
                raw: false,
                set_ctx: true,
            },
        );
    }

    fn add_shortcode(&mut self, name: &str, paired: bool, raw: bool, f: FilterFn) {
        self.forget_loaded();
        let end = paired.then(|| {
            let end: &'static str = Box::leak(format!("end{name}").into_boxed_str());
            &*Box::leak(vec![end].into_boxed_slice())
        });
        self.shortcodes.insert(
            name.to_string(),
            crate::parser::ShortcodeTag {
                end,
                raw,
                set_ctx: false,
            },
        );
        let key = format!("{}{name}", crate::parser::SHORTCODE_PREFIX);
        self.async_calls.remove(&key);
        self.callback_calls.remove(&key);
        self.filters.insert(key, f);
    }

    /// Adds an engine-neutral filter, such as one of Eleventy's.
    pub fn register_filter_impl(&mut self, name: &str, f: brrrty_js::FilterImpl) {
        self.register_filter(name, Arc::new(f));
    }

    /// Adds Eleventy's own filters that Nunjucks can run: `slug`,
    /// `slugify`, `url` and `log`.
    ///
    /// `slug` and `slugify` take an options object as a second argument,
    /// which a Nunjucks call can write (`{{ t | slugify({lower: false}) }}`,
    /// or `lower=false`). Brrrty's versions have no options, so a call that
    /// passes an object is refused.
    ///
    /// Eleventy's other filters are not added to either engine:
    /// `getCollectionItemIndex`, `getCollectionItem`,
    /// `getPreviousCollectionItem`, `getNextCollectionItem`,
    /// `renderTransforms` (async).
    pub fn register_eleventy_filters(&mut self) {
        self.register_eleventy_filters_with(None);
    }

    /// [`Engine::register_eleventy_filters`] for a config whose `pathPrefix`
    /// is `path_prefix` (`None` is `/`).
    pub fn register_eleventy_filters_with(&mut self, path_prefix: Option<&str>) {
        for (name, f) in brrrty_js::eleventy_filters_with(path_prefix) {
            if name == "slug" || name == "slugify" {
                self.register_filter(
                    name,
                    Arc::new(move |input, args, env| {
                        if args.iter().any(|a| matches!(a, Value::Object(_))) {
                            return Err(format!(
                                "Brrrty doesn't support options for the `{name}` filter yet"
                            ));
                        }
                        f(input, args, env)
                    }),
                );
            } else {
                self.register_filter(name, f);
            }
            if name != "log" {
                self.mark_steady_filter(name);
            }
        }
    }

    /// Adds a global variable, as `addGlobal` does. The context's own
    /// variables hide it.
    pub fn add_global(&mut self, name: &str, value: Value) {
        self.globals.insert(name.to_string(), value);
    }

    /// Whether a template can use the filter `name`: one added with
    /// [`Engine::register_filter`] or one of Nunjucks's own.
    pub fn has_filter(&self, name: &str) -> bool {
        self.filters.contains_key(name) || crate::filters::is_builtin(name)
    }

    /// [`crate::symbols`], with this engine's shortcodes as tags, as 11ty's
    /// `parseForSymbols` has the config's.
    pub fn symbols(&self, source: &str) -> Result<Vec<String>, NunjucksError> {
        // A tag that takes its body as written is a custom tag in 11ty (`addNunjucksTag`),
        // not a shortcode, and `parseForSymbols` doesn't know those.
        let mut known = self.shortcodes.clone();
        known.retain(|_, t| !t.raw);
        crate::symbols::symbols_with(source, &known)
    }

    /// Parses `source` as [`crate::parse`] does, with this engine's shortcodes as tags.
    pub fn parse(&self, name: &str, source: &str) -> Result<crate::Template, NunjucksError> {
        crate::parse_with(name, source, &self.shortcodes, self.options.lex)
    }

    /// Parses and compiles `source`. `name` names the template in errors.
    pub fn compile(&self, name: &str, source: &str) -> Result<Compiled, NunjucksError> {
        Ok(Compiled {
            program: self.compile_program(name, None, source)?,
        })
    }

    /// Like [`Engine::compile`], for a template at `path`: names starting
    /// `./` or `../` in it resolve against `path`, as Nunjucks resolves
    /// them against a template's path. Give an absolute path, so the
    /// resolved names are absolute too.
    pub fn compile_at(
        &self,
        name: &str,
        path: &str,
        source: &str,
    ) -> Result<Compiled, NunjucksError> {
        Ok(Compiled {
            program: self.compile_program(name, Some(path), source)?,
        })
    }

    pub(crate) fn compile_program(
        &self,
        name: &str,
        path: Option<&str>,
        source: &str,
    ) -> Result<Arc<Program>, NunjucksError> {
        let t = crate::parse_with(name, source, &self.shortcodes, self.options.lex)?;
        let program =
            crate::compile::compile(name, path, &t.nodes, self).map_err(|e| e.named(name))?;
        Ok(Arc::new(program))
    }

    /// [`Engine::compile_program`] for a template that others load by `name`: kept for the
    /// renders after this one, for as long as the loader finds the same text at the same path.
    pub(crate) fn compile_loaded(
        &self,
        name: &str,
        path: &str,
        source: String,
    ) -> Result<Arc<Program>, NunjucksError> {
        {
            let loaded = self.loaded.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(l) = loaded.get(name)
                && l.program.path.as_deref() == Some(path)
                && l.source == source
            {
                return Ok(l.program.clone());
            }
        }
        let program = self.compile_program(name, Some(path), &source)?;
        self.loaded
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                name.to_string(),
                Loaded {
                    source,
                    program: program.clone(),
                },
            );
        Ok(program)
    }

    /// The tags changed, and with them what a text compiles to.
    fn forget_loaded(&mut self) {
        self.loaded
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Renders `t` with `data` as its context. Templates it includes,
    /// imports or extends come from `loader`.
    pub fn render(
        &self,
        t: &Compiled,
        data: &Value,
        loader: &dyn Loader,
    ) -> Result<String, NunjucksError> {
        self.render_tracked(t, data, loader).map(|r| r.output)
    }

    /// Renders `t` like [`Engine::render`], and also reports the variables
    /// it looked up that neither the template nor `data` defines.
    pub fn render_tracked(
        &self,
        t: &Compiled,
        data: &Value,
        loader: &dyn Loader,
    ) -> Result<Rendered, NunjucksError> {
        Renderer::new(self, loader).render(&t.program, data, &[])
    }

    /// Renders `t` like [`Engine::render_tracked`], treating the page's
    /// pagination chunk as `mode` says. A function that reads one of the keys `data` lacks
    /// refuses the page.
    pub fn render_chunked(
        &self,
        t: &Compiled,
        data: &Value,
        lacks: &brrrty_js::Lacks,
        loader: &dyn Loader,
        mode: ChunkMode,
    ) -> Result<Rendered, NunjucksError> {
        Renderer::new(self, loader)
            .chunked(mode)
            .render(&t.program, data, lacks)
    }
}
