//! The public engine: options, the filter registry, and parse and render
//! entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use brrrty_js::Value;

use crate::ast::FilteredValue;
use crate::context::Val;
use crate::error::{ErrorKind, ParseErr};
use crate::parser::distance;
use crate::render::{R, Renderer};
use crate::{LiquidError, Template};

pub use brrrty_js::{ExpTruthiness, Sizing, Truncation, Tz};

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Reject unknown filters, as 11ty configures LiquidJS. Templates from
    /// [`Engine::parse`] are checked when they are parsed. Others are
    /// checked when a filter is used.
    pub strict_filters: bool,
    pub timezone: Tz,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            strict_filters: true,
            timezone: Tz::Local,
        }
    }
}

/// What a filter can see of the engine.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FilterCtx {
    pub timezone: Tz,
    /// The data's `page`, which a JavaScript filter reads as `this.page`.
    pub page: Option<Value>,
    /// The data's `eleventy`.
    pub eleventy: Option<Value>,
    /// A Nunjucks template's variables (`this.ctx`), or a Liquid render's data
    /// (`this.context.environments`).
    pub vars: Option<brrrty_js::VarsSource>,
    /// The positions, input first, of the call's values that are Nunjucks `SafeString`s.
    pub safe: Vec<usize>,
    returned_safe: std::cell::Cell<bool>,
}

impl FilterCtx {
    /// A filter calls this when what it returns is the text of a Nunjucks `SafeString`.
    pub fn returns_safe(&self) {
        self.returned_safe.set(true);
    }

    /// Whether the filter called [`FilterCtx::returns_safe`].
    pub fn did_return_safe(&self) -> bool {
        self.returned_safe.get()
    }

    /// The context a filter sees when Liquid's time zone is `timezone`,
    /// for calling a filter outside a render.
    pub fn new(timezone: Tz) -> Self {
        Self {
            timezone,
            page: None,
            eleventy: None,
            vars: None,
            safe: Vec::new(),
            returned_safe: std::cell::Cell::new(false),
        }
    }
}

/// A filter: `(input, positional arguments, keyword arguments, context)`.
///
/// Keyword names are as written, so `'k': v` arrives as `'k'`. A keyword
/// with nothing after its colon has the value `Undefined`. An `Err` becomes
/// a render error at the tag or output that used the filter.
pub type FilterFn = Arc<
    dyn Fn(&Value, &[Value], &[(String, Value)], &FilterCtx) -> Result<Value, String> + Send + Sync,
>;

/// A filter written the way 11ty passes arguments to a JavaScript filter:
/// `(input, arguments in the order written, context)`. A keyword argument
/// keeps its place and arrives as a two-item array `[name, value]`, where
/// `name` is as written (`'k'` keeps its quotes) and a keyword with
/// nothing after its colon has the value `undefined`. An `Err` becomes a
/// render error at the tag or output that used the filter.
pub type ArgsFilterFn =
    Arc<dyn Fn(&Value, &[Value], &FilterCtx) -> Result<Value, String> + Send + Sync>;

/// A shortcode: every argument as written, in order (a body first, when paired). 11ty's
/// Liquid passes no keyword arguments, so there are none. An `Err` becomes a render error at
/// the tag.
pub type ShortcodeFn = Arc<dyn Fn(&[Value], &FilterCtx) -> Result<Value, String> + Send + Sync>;

/// A paired shortcode that takes its body as written: `(body, arguments, context)`. Its tag is
/// `{% name args %}body{% endname %}`; the body is every token up to the first `endname`, not
/// rendered, as 11ty's `renderTemplate` tag reads it. The arguments are values separated by
/// commas or blanks. An `Err` becomes a render error at the tag.
pub type RawShortcodeFn =
    Arc<dyn Fn(&str, &[Value], &FilterCtx) -> Result<String, String> + Send + Sync>;

/// A raw block tag's renderer: `(where the tag is, arguments, body) -> output`, the last two
/// each as written in the template. An `Err` becomes a render error at the tag.
pub type RawBlockFn = Arc<dyn Fn(TagAt<'_>, &str, &str) -> Result<String, TagError> + Send + Sync>;

/// Where a raw block tag that is rendering was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagAt<'a> {
    /// The template's name, as errors give it.
    pub template: &'a str,
    /// 1-based, in the text that was parsed.
    pub line: usize,
}

/// Why a raw block tag can't render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagError {
    pub kind: ErrorKind,
    pub message: String,
    pub help: Option<String>,
}

pub use brrrty_js::{LoadError, Loader};

/// What `increment` or `decrement` left in the data.
#[derive(Debug, Clone, PartialEq)]
pub struct Counter {
    pub value: Value,
    /// The last tag that counted: `increment` or `decrement`.
    pub tag: &'static str,
}

/// A render's output, and the variables it read that were not defined, in
/// sorted order.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub output: String,
    pub undefined: Vec<String>,
    /// What `increment` and `decrement` wrote into the data, by the counter's name.
    /// LiquidJS writes into the data object itself, so these are there for whatever reads it next.
    pub counters: Vec<(String, Counter)>,
}

/// A registered filter: one the embedder added, or one of the standard set.
#[derive(Clone)]
pub(crate) enum Filter {
    User(FilterFn),
    /// A filter that takes keyword arguments in place, as 11ty's JS
    /// filters do.
    Args(ArgsFilterFn),
    /// A standard filter. It gets the renderer, for the time zone, the
    /// size limit and the filters that evaluate expressions, and every
    /// argument as written: a keyword argument arrives as a `[name, value]`
    /// array, as LiquidJS passes it.
    Builtin(Builtin),
}

pub(crate) type Builtin = fn(&mut Renderer<'_>, &Val, &[Val]) -> R<Value>;

pub struct Engine {
    pub(crate) options: EngineOptions,
    /// LiquidJS's `timezoneOffset` option: the minutes west of UTC the date filters use when
    /// the call names none. `None` is the local zone.
    pub(crate) timezone_offset: Option<f64>,
    /// `setDateTimeZone`'s zone: the `date` filter's default when `timezone_offset` is unset.
    pub(crate) default_zone: Option<(String, &'static brrrty_js::tz::Zone)>,
    /// LiquidJS's `jsTruthy` option: conditions take what JavaScript takes as true.
    pub(crate) js_truthy: bool,
    /// LiquidJS's `globals` holds the data's `page`, `eleventy`, `buildawesome` and
    /// `collections`, as 11ty 4 sets it.
    pub(crate) eleventy_globals: bool,
    /// What the `*_exp` filters take as true, by LiquidJS version.
    pub(crate) exp_truthiness: ExpTruthiness,
    /// `first` and `last` give nothing for anything but an array.
    pub(crate) first_last_need_an_array: bool,
    /// How `truncate` and `truncatewords` cut text, by LiquidJS version.
    pub(crate) truncation: Truncation,
    /// How `size`, `capitalize` and `replace` count a string, by LiquidJS version.
    pub(crate) sizing: Sizing,
    pub(crate) filters: HashMap<String, Filter>,
    /// Bytes a render may write in all, captures included.
    pub(crate) output_limit: usize,
    /// Raw block tags, by name, and their names in the order added.
    pub(crate) raw_blocks: HashMap<String, RawBlockFn>,
    raw_block_names: Vec<String>,
    /// Shortcode tags, by name, with whether each is paired.
    pub(crate) shortcodes: HashMap<String, (bool, ShortcodeFn)>,
    shortcode_names: Vec<(String, bool)>,
    /// Paired shortcode tags whose body is passed as written, and their names.
    pub(crate) raw_shortcodes: HashMap<String, RawShortcodeFn>,
    raw_shortcode_names: Vec<String>,
    /// Partials and layouts as parsed, by the path the loader found, each with the text it
    /// was parsed from. The render threads share them. What a text parses to depends on the
    /// filters and tags registered, so registering one empties this.
    partials: RwLock<HashMap<String, (String, Arc<Template>)>>,
    /// How many times `partials` has been filled.
    partial_parses: AtomicUsize,
}

/// The most a render may write: 512 MiB.
const OUTPUT_LIMIT: usize = 512 * 1024 * 1024;

impl Engine {
    pub fn new(opts: EngineOptions) -> Engine {
        let mut filters = HashMap::new();
        crate::filters::register(&mut filters);
        Engine {
            options: opts,
            timezone_offset: None,
            default_zone: None,
            js_truthy: false,
            eleventy_globals: false,
            exp_truthiness: ExpTruthiness::default(),
            first_last_need_an_array: false,
            truncation: Truncation::default(),
            sizing: Sizing::default(),
            filters,
            output_limit: OUTPUT_LIMIT,
            raw_blocks: HashMap::new(),
            raw_block_names: Vec::new(),
            shortcodes: HashMap::new(),
            shortcode_names: Vec::new(),
            raw_shortcodes: HashMap::new(),
            raw_shortcode_names: Vec::new(),
            partials: RwLock::default(),
            partial_parses: AtomicUsize::new(0),
        }
    }

    /// Sets LiquidJS's `timezoneOffset` option (minutes west of UTC).
    pub fn set_timezone_offset(&mut self, minutes: Option<f64>) {
        self.timezone_offset = minutes;
    }

    /// The zone the `date` filter reads in when no offset is set (`setDateTimeZone`).
    /// `name` is the zone as the config spells it.
    pub fn set_default_zone(&mut self, zone: Option<(String, &'static brrrty_js::tz::Zone)>) {
        self.default_zone = zone;
    }

    /// Sets LiquidJS's `jsTruthy` option: `""`, `0` and `NaN` are false, not only `false`,
    /// `null` and `undefined`.
    pub fn set_js_truthy(&mut self, on: bool) {
        self.js_truthy = on;
    }

    /// Gives each render LiquidJS `globals` of the data's `page`, `eleventy`, `buildawesome`
    /// and `collections`, which a `{% render %}` partial reads.
    pub fn set_eleventy_globals(&mut self, on: bool) {
        self.eleventy_globals = on;
    }

    /// Sets which LiquidJS version's rule the `*_exp` filters follow. Unset, it is that of
    /// 10.30.1.
    pub fn set_exp_truthiness(&mut self, rule: ExpTruthiness) {
        self.exp_truthiness = rule;
    }

    /// Has `first` and `last` give nothing for anything but an array, as LiquidJS 8.5.0 to
    /// 10.19.0 do.
    pub fn set_first_last_need_an_array(&mut self, on: bool) {
        self.first_last_need_an_array = on;
    }

    /// Sets which LiquidJS version's rule `truncate` and `truncatewords` follow. Unset, it is
    /// that of 10.30.1.
    pub fn set_truncation(&mut self, rule: Truncation) {
        self.truncation = rule;
    }

    /// Sets which LiquidJS version's rule `size`, `.size`, `capitalize` and `replace`
    /// follow. Unset, it is
    /// that of 10.30.1.
    pub fn set_sizing(&mut self, rule: Sizing) {
        self.sizing = rule;
    }

    /// How many times renders have parsed a partial or layout file, for tests.
    #[doc(hidden)]
    pub fn partial_parses(&self) -> usize {
        self.partial_parses.load(Ordering::Relaxed)
    }

    pub fn options(&self) -> &EngineOptions {
        &self.options
    }

    /// [`Engine::parse`] for a partial or layout: kept for the renders after this one, for as
    /// long as the loader finds the same text at the same path.
    pub(crate) fn parse_partial(
        &self,
        path: &str,
        source: String,
    ) -> Result<Arc<Template>, LiquidError> {
        {
            let partials = self.partials.read().unwrap_or_else(PoisonError::into_inner);
            if let Some((text, t)) = partials.get(path)
                && *text == source
            {
                return Ok(t.clone());
            }
        }
        self.partial_parses.fetch_add(1, Ordering::Relaxed);
        let t = Arc::new(self.parse(path, &source)?);
        self.partials
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_string(), (source, t.clone()));
        Ok(t)
    }

    /// The filters or tags changed, and with them what a text parses to.
    fn forget_partials(&mut self) {
        self.partials
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Adds or replaces the filter `name`. A new filter replaces a standard
    /// one of the same name.
    pub fn register_filter(&mut self, name: &str, f: FilterFn) {
        self.forget_partials();
        self.filters.insert(name.to_string(), Filter::User(f));
    }

    /// Adds or replaces the filter `name` with one that gets its arguments
    /// as 11ty gives them to a JavaScript filter (see [`ArgsFilterFn`]).
    pub fn register_args_filter(&mut self, name: &str, f: ArgsFilterFn) {
        self.forget_partials();
        self.filters.insert(name.to_string(), Filter::Args(f));
    }

    /// Adds an engine-neutral filter, such as one of Eleventy's. Keyword
    /// arguments are not passed to it. It sees the engine's time zone.
    pub fn register_filter_impl(&mut self, name: &str, f: brrrty_js::FilterImpl) {
        self.register_filter(
            name,
            Arc::new(move |input, args, _kwargs, ctx| {
                f(input, args, &brrrty_js::FilterEnv::new(ctx.timezone))
            }),
        );
    }

    /// Adds the block tag `name`: `{% name args %}body{% endname %}`. Its
    /// body is not parsed as Liquid; `f` gets where the tag is, its arguments and its body as
    /// written (every token up to the first `endname`, so a `{% raw %}`
    /// inside keeps its tags). Templates parsed before this don't have it.
    pub fn register_raw_block(&mut self, name: &str, f: RawBlockFn) {
        self.forget_partials();
        if self.raw_blocks.insert(name.to_string(), f).is_none() {
            self.raw_block_names.push(name.to_string());
        }
    }

    /// Adds the tag `{% name args %}`, or with `paired` `{% name args %}body{% endname %}`, as
    /// 11ty's `addShortcode` and `addPairedShortcode` do in LiquidJS. The arguments are values
    /// separated by commas or blanks; a paired tag's body is rendered first and is the first
    /// argument. What `f` returns is written as it is. A later one of the same name replaces it.
    pub fn register_shortcode(&mut self, name: &str, paired: bool, f: ShortcodeFn) {
        self.forget_partials();
        self.shortcodes.insert(name.to_string(), (paired, f));
        self.shortcode_names.retain(|(n, _)| n != name);
        self.shortcode_names.push((name.to_string(), paired));
    }

    /// Adds the paired tag `{% name args %}body{% endname %}`, whose body `f` gets as written
    /// (see [`RawShortcodeFn`]). What `f` returns is written as it is. Templates parsed before
    /// this don't have it.
    pub fn register_raw_shortcode(&mut self, name: &str, f: RawShortcodeFn) {
        self.forget_partials();
        if self.raw_shortcodes.insert(name.to_string(), f).is_none() {
            self.raw_shortcode_names.push(name.to_string());
        }
    }

    /// Adds Eleventy's own filters: `slug`, `slugify`, `url` and `log`.
    /// `slugify` replaces the standard Liquid filter of that name, as it
    /// does in Eleventy.
    pub fn register_eleventy_filters(&mut self) {
        self.register_eleventy_filters_with(None);
    }

    /// [`Engine::register_eleventy_filters`] for a config whose `pathPrefix`
    /// is `path_prefix` (`None` is `/`).
    pub fn register_eleventy_filters_with(&mut self, path_prefix: Option<&str>) {
        for (name, f) in brrrty_js::eleventy_filters_with(path_prefix) {
            self.register_filter(
                name,
                Arc::new(move |input, args, _kwargs, ctx| {
                    f(input, args, &brrrty_js::FilterEnv::new(ctx.timezone))
                }),
            );
        }
    }

    /// Parses `source` and, with `strict_filters`, rejects any filter that
    /// is not registered. The check runs where LiquidJS runs it, so errors
    /// come in source order with LiquidJS's message and position.
    pub fn parse(&self, template_name: &str, source: &str) -> Result<Template, LiquidError> {
        if !self.options.strict_filters {
            return crate::parse_checked(
                template_name,
                source,
                None,
                &self.raw_block_names,
                &self.shortcode_names,
                &self.raw_shortcode_names,
            );
        }
        let check = |value: &FilteredValue| -> Result<(), ParseErr> {
            for f in &value.filters {
                if !self.filters.contains_key(&f.name) {
                    let (message, help) = self.unknown_filter(&f.name);
                    return Err(ParseErr::Plain {
                        kind: ErrorKind::UnknownFilter,
                        message,
                        help,
                    });
                }
            }
            Ok(())
        };
        crate::parse_checked(
            template_name,
            source,
            Some(&check),
            &self.raw_block_names,
            &self.shortcode_names,
            &self.raw_shortcode_names,
        )
    }

    /// Parses `source` without checking its filters, so every filter in
    /// it can be listed: [`Engine::parse`] stops at the first unknown one.
    /// Tags the embedder added still parse.
    pub fn parse_unchecked(
        &self,
        template_name: &str,
        source: &str,
    ) -> Result<Template, LiquidError> {
        crate::parse_checked(
            template_name,
            source,
            None,
            &self.raw_block_names,
            &self.shortcode_names,
            &self.raw_shortcode_names,
        )
    }

    /// Whether a filter named `name` is registered.
    pub fn has_filter(&self, name: &str) -> bool {
        self.filters.contains_key(name)
    }

    /// Renders `t` with `data` as its variables.
    pub fn render(
        &self,
        t: &Template,
        data: &Value,
        loader: &dyn Loader,
    ) -> Result<String, LiquidError> {
        Renderer::new(self, &t.name, data, &[], loader).render(&t.nodes)
    }

    /// Renders `t` like [`Engine::render`], and also reports the variables
    /// it looked up that neither the template nor `data` defines. Lookups
    /// inside `{% render %}` partials are not counted: those partials never
    /// see the data. A function that reads one of the keys `data` lacks refuses the page.
    pub fn render_tracked(
        &self,
        t: &Template,
        data: &Value,
        lacks: &brrrty_js::Lacks,
        loader: &dyn Loader,
    ) -> Result<Rendered, LiquidError> {
        Renderer::new(self, &t.name, data, lacks, loader).render_tracked(&t.nodes)
    }

    /// LiquidJS's message for an unknown filter, and a hint naming the
    /// closest registered filter.
    pub(crate) fn unknown_filter(&self, name: &str) -> (String, Option<String>) {
        let closest = self
            .filters
            .keys()
            .map(|k| (distance(name, k), k.as_str()))
            .filter(|(d, _)| *d <= 2)
            .min();
        (
            format!("undefined filter: {name}"),
            closest.map(|(_, k)| format!("did you mean `{k}`?")),
        )
    }
}
