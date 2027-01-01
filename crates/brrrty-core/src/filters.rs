//! Which filters each template engine gets.
//!
//! 11ty registers a filter added with `addFilter` in every engine, and the
//! RSS plugin's date and URL filters in Nunjucks only. [`register_nunjucks_filters`]
//! gives a Nunjucks engine the same set the Liquid engine gets in
//! `build`, plus the Nunjucks-only ones.

use std::collections::HashSet;
use std::sync::Arc;

use brrrty_js::FilterFn;
use brrrty_nunjucks::Engine;

use crate::options::{ConfigFilter, FilterEngine, JsConfigFilter, JsConfigShortcode};
use crate::plugins::rss;

/// A filter written for the Liquid engine, as a shared one. It takes its
/// arguments as 11ty passes them to a JavaScript filter, which is how
/// Nunjucks passes them too: in order, with the keyword arguments as a last
/// object.
///
/// A `SafeString` (from `safe`, `escape` or a macro) is an object in
/// JavaScript, which a filter written in Rhai or Rust can't tell from a
/// string, so a call that passes one is refused, unless the filter is a JavaScript one
/// (`takes_safe`), which is handed a `SafeString` object as 11ty does.
pub(crate) fn shared(name: &str, f: brrrty_liquid::ArgsFilterFn, takes_safe: bool) -> FilterFn {
    let name = name.to_string();
    Arc::new(move |input, args, env| {
        if !takes_safe && env.any_safe() {
            return Err(format!(
                "{}can't give a SafeString (from `safe`, `escape` or a macro) to the filter `{name}`: JavaScript would pass an object, not a string",
                brrrty_js::REFUSAL_PREFIX
            ));
        }
        let mut ctx = brrrty_liquid::FilterCtx::new(env.timezone);
        ctx.vars = env.vars.clone();
        ctx.this = env.this.clone();
        ctx.page = env.page.clone();
        ctx.eleventy = env.eleventy.clone();
        ctx.safe = std::iter::once(env.input_safe)
            .chain(env.args_safe.iter().copied())
            .enumerate()
            .filter_map(|(i, s)| s.then_some(i))
            .collect();
        let out = f(input, args, &ctx);
        if ctx.did_return_safe() {
            env.returns_safe();
        }
        out
    })
}

/// Registers in `engine` what 11ty registers in Nunjucks: its own filters,
/// the config's filters, and, when the RSS plugin is on (`rss`), its
/// filters for every engine and those for Nunjucks alone. A later filter
/// replaces an earlier one of the same name, so a plugin's win over the
/// config's, as in 11ty, except those in `replaced`, which the config added
/// after the plugin.
pub fn register_nunjucks_filters(
    engine: &mut Engine,
    js: &[JsConfigFilter],
    config: &[ConfigFilter],
    rss: Option<rss::RssVersion>,
    html_base: Option<rss::HtmlBase>,
    path_prefix: Option<&str>,
    replaced: &HashSet<String>,
) {
    engine.register_eleventy_filters_with(path_prefix);
    for f in js {
        if f.engine != FilterEngine::Liquid {
            engine.register_js_filter(&f.name, shared(&f.name, f.run.clone(), true));
            if f.takes_callback {
                engine.mark_callback_filter(&f.name);
            } else if f.is_async {
                engine.mark_async_filter(&f.name);
            }
        }
    }
    for f in config {
        engine.register_filter(&f.name, shared(&f.name, f.run.clone(), false));
    }
    if let Some(version) = rss {
        for (name, f) in rss::universal_filters() {
            if replaced.contains(name) {
                continue;
            }
            engine.register_filter(name, shared(name, f, false));
        }
        for (name, f) in rss::nunjucks_filters(version) {
            if replaced.contains(name) {
                continue;
            }
            engine.register_filter(name, f);
            if name == "htmlToAbsoluteUrls" {
                engine.mark_async_filter(name);
            }
        }
    } else if let Some(plugin) = html_base {
        for (name, f) in rss::html_base_filters(plugin, path_prefix.unwrap_or("/")) {
            if replaced.contains(name) {
                continue;
            }
            engine.register_filter(name, shared(name, f, false));
        }
    }
    if (rss.is_some() || html_base.is_some()) && !replaced.contains("transformWithHtmlBase") {
        // `addAsyncFilter` in 11ty's HTML `<base>` plugin.
        engine.mark_async_filter("transformWithHtmlBase");
    }
}

/// Whether a filter the feed's template calls is the site's own in Nunjucks, by what
/// [`register_nunjucks_filters`] registers when the site has feeds.
pub(crate) fn site_has_filter_of(
    feed: &rss::FeedTemplate,
    config: &crate::options::ConfigOptions,
) -> bool {
    let of_plugin: HashSet<&str> = rss::universal_filters()
        .into_iter()
        .map(|(name, _)| name)
        .chain(
            rss::nunjucks_filters(feed.version)
                .into_iter()
                .map(|(name, _)| name),
        )
        .filter(|name| !config.replaced_filters.nunjucks.contains(*name))
        .collect();
    let js = config
        .js_filters
        .iter()
        .filter(|f| f.engine != FilterEngine::Liquid)
        .map(|f| f.name.as_str());
    let own: HashSet<&str> = js
        .chain(config.filters.iter().map(|f| f.name.as_str()))
        .filter(|name| !of_plugin.contains(name))
        .collect();
    !own.is_empty()
        && rss::feed::filters_called(&rss::feed::source(feed))
            .iter()
            .any(|name| own.contains(name))
}

/// Registers the JS config's shortcodes as tags in Nunjucks. A later one replaces an earlier
/// one of the same name.
pub fn register_nunjucks_shortcodes(engine: &mut Engine, shortcodes: &[JsConfigShortcode]) {
    for s in shortcodes {
        if s.engine != FilterEngine::Liquid {
            engine.register_shortcode(&s.name, s.paired, shared(&s.name, s.run.clone(), true));
            if s.is_async {
                engine.mark_async_shortcode(&s.name);
            }
        }
    }
}
