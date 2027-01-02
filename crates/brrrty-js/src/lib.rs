//! JavaScript-like runtime values shared by Brrrty's template engines.

pub mod by_address;
pub mod clock;
mod collate;
pub mod copies;
mod eleventy;
mod eleventy_tables;
pub mod follow;
pub mod functions;
mod json;
mod loader;
pub mod locale;
mod number;
pub mod order_check;
pub mod rerun;
pub mod runtime;
pub mod serial;
pub mod timsort;
pub mod traps;
pub mod tz;
mod value;
mod zone_abbrs;
mod zones;

pub use collate::{CollationRefusal, js_locale_compare};
pub use eleventy::{
    FilterEnv, FilterFn, FilterImpl, Lacks, REFUSAL_PREFIX, TemplateVars, VarsSource,
    console_format, eleventy_filters, eleventy_filters_with, slugify, url_filter_for,
    url_with_prefix,
};
pub use json::{json_of_bare, json_quote};
pub use loader::{LoadError, Loader};
pub use number::{
    is_js_whitespace, js_number_to_string, js_string_to_number, js_to_fixed, js_to_locale_string,
};
pub use tz::Tz;
pub use value::{Fields, FnHandle, JsDate, Printable, Refused, StandsFor, Value, array_index};

/// The 11ty version whose output Brrrty reproduces, reported when the site
/// has no 11ty installed.
///
/// When bumping it: rerun `crates/brrrty-core/tools/order-calibration`
/// (`calibrate.py`, see its README) until it reports 0 mismatches, updating
/// `src/order.rs` if 11ty's loading steps changed; then rerun
/// `cargo xtask fixtures-refresh order`,
/// `cargo xtask fixtures-refresh order-data` and
/// `cargo xtask fixtures-refresh order-dates`.
pub const ELEVENTY_VERSION: &str = "3.1.8";

/// The version of 11ty a build reports, in the two forms 11ty uses: `raw` is
/// the installed `package.json` version (`process.env.ELEVENTY_VERSION`),
/// `coerced` has any prerelease or build tag dropped (`eleventy.version` and
/// `eleventy.generator`). Built from one read, so each consumer can only take
/// its own form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EleventyVersion {
    raw: String,
    coerced: String,
}

impl EleventyVersion {
    fn new(raw: &str) -> Self {
        let core = raw.split(['-', '+']).next().unwrap_or(raw);
        let mut parts = core
            .split('.')
            .map(|p| p.parse::<u64>().ok())
            .collect::<Vec<_>>();
        let coerced = if parts.first().is_some_and(Option::is_some) {
            parts.resize(3, Some(0));
            parts
                .iter()
                .map(|p| p.unwrap_or(0).to_string())
                .collect::<Vec<_>>()
                .join(".")
        } else {
            ELEVENTY_VERSION.to_owned()
        };
        Self {
            raw: raw.to_owned(),
            coerced,
        }
    }

    /// The major version (`2` for 2.0.1), or 3 when the version has none.
    pub fn major(&self) -> u64 {
        self.coerced
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(3)
    }

    /// Whether 11ty orders its templates with the two graphs of 3.0.0 and
    /// before: 2.x, 3.0.0 and the first 3.0.1 alphas. 3.0.1-alpha.3 on
    /// uses another order.
    pub fn orders_with_classic_graphs(&self) -> bool {
        let mut parts = self
            .coerced
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0));
        let (major, minor, patch) = (
            parts.next().unwrap_or(3),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        );
        if major < 3 {
            return true;
        }
        if (major, minor) != (3, 0) {
            return false;
        }
        let pre = self.raw.split_once('-').map(|(_, p)| p);
        match (patch, pre) {
            (0, _) => true,
            (1, Some(p)) => matches!(p, "alpha.1" | "alpha.2"),
            _ => false,
        }
    }

    /// Whether 11ty starts every page's computed functions that read the collections at once: all
    /// but 3.0.0 and its prereleases, which wait for one page's before the next one's start (`await`
    /// in `TemplateMap.resolveRemainingComputedData`; read at the 11ty tags, and probed on 2.0.1,
    /// 3.0.0, 3.1.2 and 3.1.8). `false` before 2.0.0, which wasn't looked at.
    pub fn starts_computed_at_once(&self) -> bool {
        self.major() >= 2 && self.coerced != "3.0.0"
    }

    /// Whether those graphs count every template without tags as one of `collections.all`, even
    /// with `eleventyExcludeFromCollections`: 3.x's (`TemplateData.getIncludedCollectionNames`,
    /// read at the 11ty tags from 3.0.0-alpha.1 to 3.0.1-alpha.2, and probed on 3.0.0). 2.x leaves
    /// an excluded one out.
    pub fn orders_untagged_templates_in_all(&self) -> bool {
        self.orders_with_classic_graphs() && self.major() >= 3
    }

    /// The filters and shortcodes 11ty itself puts in `javascriptFunctions` before the config's,
    /// in its order: what JavaScript gets by name. Real 11ty's `Object.keys(this)` on 0.12.1,
    /// 1.0.2, 2.0.0-canary.17, 2.0.1 and 3.1.8 (corpus `probes/1017-this` and
    /// `probes/paginate-before-this-keys`); `getCollectionItemIndex` is in `defaultConfig.js`
    /// from 2.0.0-canary.19. The bundle plugin's two come from 3.x's core; on 2.x a site adds
    /// the plugin, and its bundles say so.
    pub fn filter_names(&self) -> &'static [&'static str] {
        const V0: &[&str] = &[
            "slug",
            "url",
            "log",
            "getCollectionItem",
            "getPreviousCollectionItem",
            "getNextCollectionItem",
        ];
        const V1: &[&str] = &[
            "slug",
            "slugify",
            "url",
            "log",
            "serverlessUrl",
            "getCollectionItem",
            "getPreviousCollectionItem",
            "getNextCollectionItem",
        ];
        const V2: &[&str] = &[
            "slug",
            "slugify",
            "url",
            "log",
            "serverlessUrl",
            "getCollectionItemIndex",
            "getCollectionItem",
            "getPreviousCollectionItem",
            "getNextCollectionItem",
        ];
        const V3: &[&str] = &[
            "getBundle",
            "getBundleFileUrl",
            "inputPathToUrl",
            "slug",
            "slugify",
            "url",
            "log",
            "getCollectionItemIndex",
            "getCollectionItem",
            "getPreviousCollectionItem",
            "getNextCollectionItem",
            "renderTransforms",
        ];
        let early_canary = self
            .raw
            .strip_prefix("2.0.0-canary.")
            .and_then(|n| n.parse::<u64>().ok())
            .is_some_and(|n| n < 19);
        match self.major() {
            0 => V0,
            1 => V1,
            2 if early_canary => V1,
            2 => V2,
            _ => V3,
        }
    }

    /// The number of an `<version>-<channel>.<n>` prerelease, `None` for any other version.
    fn prerelease(&self, version_and_channel: &str) -> Option<u64> {
        let n = self.raw.strip_prefix(version_and_channel)?;
        n.split('.').next()?.parse().ok()
    }

    /// The own keys of `this` in a Nunjucks filter, then in a shortcode, in 11ty's order.
    /// Read in `src/Engines/Nunjucks.js` at the 11ty tags (`wrapFilter`, `normalizeContext`), and
    /// probed on 0.12.1, 1.0.2, 2.0.1 and 3.1.8 (corpus `probes/1084-copy`). A shortcode has no
    /// `this` at all before 0.11.0-beta.3, which gets 0.11's here.
    pub fn nunjucks_this_keys(&self) -> [&'static [&'static str]; 2] {
        const CONTEXT: &[&str] = &["env", "ctx", "blocks", "exported"];
        const AUGMENTED: &[&str] = &["env", "ctx", "blocks", "exported", "page", "eleventy"];
        let before = |channel: &str, n: u64| self.prerelease(channel).is_some_and(|p| p < n);
        let filter = match self.major() {
            0 | 1 => CONTEXT,
            2 if before("2.0.0-canary.", 19) => CONTEXT,
            _ => AUGMENTED,
        };
        let shortcode: &[&str] = match self.major() {
            0 => &["page"],
            // Canaries 45 to 50 have `ctx`; the betas have it only from the 9th.
            1 if before("1.0.0-canary.", 45) || before("1.0.0-beta.", 9) => &["page"],
            1 => &["ctx", "page"],
            2 if before("2.0.0-canary.", 5) => &["ctx", "page"],
            2 => &["ctx", "page", "eleventy"],
            3 if before("3.0.0-alpha.", 15) => &["ctx", "page", "eleventy"],
            _ => &["ctx", "env", "page", "eleventy"],
        };
        [filter, shortcode]
    }

    /// Whether `this` in `pagination.before` is 11ty's `javascriptFunctions`: from
    /// 2.0.0-canary.17 (read at the 11ty tags). Before that 11ty calls it as a method
    /// of the page's `pagination` object (probed on 0.12.1 and 1.0.2).
    pub fn pagination_before_gets_functions(&self) -> bool {
        let canary = self
            .raw
            .strip_prefix("2.0.0-canary.")
            .and_then(|n| n.parse::<u64>().ok());
        self.major() >= 2 && canary.is_none_or(|n| n >= 17)
    }

    /// Whether the `page.fileSlug` of an `index` page drops the date prefix of its folder's
    /// name: from 2.0.0-canary.10 (`getSlug` in `src/TemplateFileSlug.js` at the 11ty tags).
    pub fn strips_folder_date_from_slug(&self) -> bool {
        let canary = self
            .raw
            .strip_prefix("2.0.0-canary.")
            .and_then(|n| n.parse::<u64>().ok());
        self.major() >= 2 && canary.is_none_or(|n| n >= 10)
    }

    /// Whether 11ty turns markdown-it's indented `code` rule off, on its own library and on a
    /// config's: from 2.0.0-canary.12 (read at the 11ty tags; output probed on 0.11.0, 1.0.2 and
    /// 2.0.1). Before that a line indented 4 or more starts a code block.
    pub fn disables_indented_code(&self) -> bool {
        let canary = self
            .raw
            .strip_prefix("2.0.0-canary.")
            .and_then(|n| n.parse::<u64>().ok());
        self.major() >= 2 && canary.is_none_or(|n| n >= 12)
    }

    /// Whether `page.date` is set before `page.inputPath`, not after `page.templateSyntax`:
    /// before 3.0.0-alpha.15 (read in `src/Template.js`; output probed on 2.0.1, alpha.14,
    /// alpha.15 and 3.1.8).
    pub fn sets_page_date_first(&self) -> bool {
        self.major() < 3 || self.prerelease("3.0.0-alpha.").is_some_and(|n| n < 15)
    }

    /// The number of a `2.0.0-canary.<n>`, which came between 1.x and 2.0.0.
    fn canary_2(&self) -> Option<u64> {
        self.prerelease("2.0.0-canary.")
    }

    /// Whether `page` has `templateSyntax`: from 2.0.0-canary.5 (read in `src/Template.js` at the
    /// 11ty tags; output probed on 1.0.2 and 2.0.1).
    pub fn page_has_template_syntax(&self) -> bool {
        self.major() >= 2 && self.canary_2().is_none_or(|n| n >= 5)
    }

    /// Whether a paginated page has its `page.url` and `page.outputPath` before its computed data
    /// runs: from 2.0.0-canary.9 (`src/Plugins/Pagination.js` at the 11ty tags; the order of the
    /// keys probed on 1.0.2 and 2.0.1). Before, computed data sets them, as on any other page.
    pub fn locates_paginated_pages_before_computed_data(&self) -> bool {
        self.major() >= 2 && self.canary_2().is_none_or(|n| n >= 9)
    }

    /// Whether a paginated page's `page` lists the keys set for that page (`url`, `outputPath`
    /// and computed ones) before the template's: from 2.0.0-canary.9, the first with `ProxyWrap`
    /// in `src/Plugins/Pagination.js`, until 3.1.1 turned it round (11ty/eleventy#3849). Read at
    /// the 11ty tags; output probed on 1.0.2, 2.0.1, 3.0.0-alpha.5, alpha.14, 3.1.0 and 3.1.8.
    pub fn lists_a_paginated_pages_own_keys_first(&self) -> bool {
        let mut numbers = (self.raw.split(['.', '-'])).map(|n| n.parse::<u64>().unwrap_or(0));
        let mut next = || numbers.next().unwrap_or(0);
        let version = (next(), next(), next());
        let before_3_1_1 = version < (3, 1, 1) || self.raw.starts_with("3.1.1-");
        self.locates_paginated_pages_before_computed_data() && before_3_1_1
    }

    /// Whether `page` has `rawInput`: from 3.0.0-alpha.5 (read in `src/Template.js`; output
    /// probed on 2.0.1, alpha.1 and alpha.5).
    pub fn page_has_raw_input(&self) -> bool {
        self.major() >= 3 && self.prerelease("3.0.0-alpha.").is_none_or(|n| n >= 5)
    }

    /// Whether `outputPath` always starts with `./` for an output folder in the project: from
    /// 3.0.0-alpha.6 (probed on 2.0.1 and 3.0.0-alpha.1, .5, .6 and .7). Before, it starts with
    /// the folder as the config or `--output` wrote it.
    pub fn output_paths_start_with_dot(&self) -> bool {
        self.major() >= 3 && self.prerelease("3.0.0-alpha.").is_none_or(|n| n >= 6)
    }

    /// Whether transforms and the HTML pass go by an item's own `outputPath`, which a collection
    /// callback may have set, rather than by `page.outputPath`: up to 3.0.0-alpha.10 (probed on
    /// 1.0.2, 2.0.1 and 3.0.0-alpha.1, .10, .11, .12 and .13).
    pub fn transforms_get_the_items_output_path(&self) -> bool {
        let alpha = self
            .raw
            .strip_prefix("3.0.0-alpha.")
            .and_then(|n| n.split('.').next())
            .and_then(|n| n.parse::<u64>().ok());
        self.major() < 3 || alpha.is_some_and(|n| n <= 10)
    }

    /// Whether a custom extension's `compile` renders its pages' `permalink` strings when it has
    /// no `compileOptions.permalink`: before 3.0.0-alpha.13 (read in `src/Engines/Custom.js`;
    /// probed on 1.0.2, 2.0.0, 2.0.1 and 3.0.0).
    pub fn compiles_custom_permalinks(&self) -> bool {
        let alpha = self
            .raw
            .strip_prefix("3.0.0-alpha.")
            .and_then(|n| n.split('.').next())
            .and_then(|n| n.parse::<u64>().ok());
        self.major() < 3 || alpha.is_some_and(|n| n <= 12)
    }

    /// Whether 11ty refuses a page written to a path without an extension: from 3.0.0-beta.2
    /// (read in the published `src/TemplateMap.js` of each version).
    pub fn refuses_missing_extensions(&self) -> bool {
        self.major() >= 3 && !self.raw.starts_with("3.0.0-alpha.") && self.raw != "3.0.0-beta.1"
    }

    /// The extra keys 11ty gives a layout holding the child's content, besides
    /// `content`. They are set after the page data, so they win over it.
    /// `layoutContent` before 3.0.0, and `_layoutContent` before 2.0.0
    /// (probed on 0.11.1, 1.0.2, 2.0.1 and 3.1.8).
    pub fn layout_content_keys(&self) -> &'static [&'static str] {
        match self.major() {
            0 | 1 => &["layoutContent", "_layoutContent"],
            2 => &["layoutContent"],
            _ => &[],
        }
    }

    /// `eleventy.generator`: `Eleventy v<version>`, or from 4.0.0-alpha.8
    /// (read at the 11ty tags) `Eleventy (Build Awesome) v<version>`.
    pub fn generator(&self) -> String {
        let long = match self.major() {
            0..=3 => false,
            4 => match self.raw.split_once('-').map(|(_, p)| p) {
                Some(pre) => match pre.strip_prefix("alpha.") {
                    Some(n) => n.parse::<u64>().map_or(true, |n| n >= 8),
                    None => true,
                },
                None => true,
            },
            _ => true,
        };
        let name = if long {
            "Eleventy (Build Awesome)"
        } else {
            "Eleventy"
        };
        format!("{name} v{}", self.coerced)
    }

    /// Whether 11ty runs LiquidJS with `jsTruthy`, so that `""`, `0` and `NaN` are false in
    /// `if`, `unless`, `and`, `or`, `default` and `where`: from 4.0.0-alpha.5 (read in the
    /// published `src/Engines/Liquid.js` of each version; output probed on 3.1.8 and
    /// 4.0.0-alpha.10).
    pub fn liquid_uses_js_truthiness(&self) -> bool {
        let alpha = self
            .raw
            .strip_prefix("4.0.0-alpha.")
            .and_then(|n| n.split('.').next())
            .and_then(|n| n.parse::<u64>().ok());
        self.major() >= 4 && alpha.is_none_or(|n| n >= 5)
    }

    /// Whether 11ty gives LiquidJS `globals` of `page`, `eleventy` and `collections` (and, from
    /// 4.0.0-alpha.10, `buildawesome`): from 4.0.0-alpha.5, as `jsTruthy` (read in the
    /// published `src/Engines/Liquid.js`).
    pub fn liquid_gives_globals(&self) -> bool {
        self.liquid_uses_js_truthiness()
    }

    /// Whether 11ty waits for an asynchronous filter or shortcode wherever a Nunjucks template
    /// calls it, macros, `{% set %}` blocks and files an `if` loads included: from
    /// 4.0.0-alpha.9 (output probed on 3.1.8 and 4.0.0-alpha.5 to .13).
    pub fn nunjucks_waits_everywhere(&self) -> bool {
        let alpha = self
            .raw
            .strip_prefix("4.0.0-alpha.")
            .and_then(|n| n.split('.').next())
            .and_then(|n| n.parse::<u64>().ok());
        self.major() >= 4 && alpha.is_none_or(|n| n >= 9)
    }

    /// Whether 11ty renders a computed array in place, in the one `eleventyComputed` that every
    /// page of a pagination has: from 3.1.2 and its betas (`#renderComputedUnit` in `Template.js`
    /// of each published version; probed on 2.0.1, 3.0.0, 3.1.1, 3.1.2, 3.1.8 and
    /// 4.0.0-alpha.10).
    pub fn renders_computed_arrays_in_place(&self) -> bool {
        let mut parts = self
            .coerced
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        (next(), next(), next()) >= (3, 1, 2)
    }

    /// Whether 11ty ends with the copy of a static page in a copied folder, rather than with what
    /// the template renders: 3.1.6 up to 4. On a site of ordinary size 3.0.0 to 3.1.5 end with the
    /// template (probed on 3.0.0, 3.1.0, 3.1.2 and 3.1.5 to 3.1.8), as do 2.0.1 and 4.0.0-alpha.6.
    pub fn copies_win_over_static_pages(&self) -> bool {
        let mut parts = self
            .coerced
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        let version = (next(), next(), next());
        ((3, 1, 6)..(4, 0, 0)).contains(&version)
    }

    /// `process.env.ELEVENTY_VERSION`: the installed version as written.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// `eleventy.version`, and the version in `eleventy.generator`.
    pub fn coerced(&self) -> &str {
        &self.coerced
    }
}

/// The version of 11ty a build of `root` reports: the one Node would resolve,
/// the nearest `node_modules/@11ty/eleventy` in `root` or an ancestor (hoisted
/// workspace installs), else [`ELEVENTY_VERSION`].
pub fn eleventy_version(root: &std::path::Path) -> EleventyVersion {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    root.ancestors()
        .find_map(|dir| {
            let b = std::fs::read(dir.join("node_modules/@11ty/eleventy/package.json")).ok()?;
            let v = serde_json::from_slice::<serde_json::Value>(&b).ok()?;
            let v = v.get("version")?.as_str()?;
            (!v.is_empty()).then(|| EleventyVersion::new(v))
        })
        .unwrap_or_else(|| EleventyVersion::new(ELEVENTY_VERSION))
}

/// Whether the `nunjucks` a build of `root` renders with escapes a backslash (`&#92;`), which
/// it does from 3.2.4 (`lib.js` at the v3.2.3 and v3.2.4 tags). The version is the one 11ty's
/// own `require` finds: the nearest `node_modules/nunjucks` from where 11ty is installed. With
/// no 11ty or no `nunjucks` installed, or a version that can't be read, it is taken as current.
pub fn nunjucks_escapes_backslash(root: &std::path::Path) -> bool {
    installed_for_eleventy(root, "nunjucks").is_none_or(|v| v >= [3, 2, 4])
}

/// Whether the `liquidjs` a build of `root` renders with takes the reason a filter's promise
/// rejected with as what the filter gave. Only 9.42.0 to 10.9.0 do: `Filter.render` became a
/// generator in 9.42.0, and stopped ending in the filter's bare promise in 10.9.1. Probed on
/// 9.32.0, 9.41.0, 9.42.0, 9.43.0, 10.8.3, 10.9.0 and 10.9.1. Found as
/// [`nunjucks_escapes_backslash`] finds `nunjucks`.
pub fn liquidjs_keeps_rejections(root: &std::path::Path) -> bool {
    installed_for_eleventy(root, "liquidjs").is_some_and(|v| ([9, 42, 0]..[10, 9, 1]).contains(&v))
}

/// What LiquidJS's `*_exp` filters take as true, which changed twice (`dist/liquid.node.*` of
/// each published version; output probed on 10.12.0, 10.20.3, 10.21.0, 10.31.0, 10.31.1 and
/// 10.31.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExpTruthiness {
    /// Before 10.21.0: what JavaScript takes as true.
    JavaScript,
    /// From 10.21.0 to 10.31.0: `where_exp` and `reject_exp` want exactly `true` or `false`,
    /// the `find`-like ones take what JavaScript does.
    #[default]
    Boolean,
    /// From 10.31.1: what `if` takes as true, `jsTruthy` included.
    Liquid,
}

/// The [`ExpTruthiness`] of the `liquidjs` a build of `root` renders with, found as
/// [`nunjucks_escapes_backslash`] finds `nunjucks`, and taken as current likewise.
pub fn liquidjs_exp_truthiness(root: &std::path::Path) -> ExpTruthiness {
    match installed_for_eleventy(root, "liquidjs") {
        Some(v) if v < [10, 21, 0] => ExpTruthiness::JavaScript,
        Some(v) if v < [10, 31, 1] => ExpTruthiness::Boolean,
        _ => ExpTruthiness::Liquid,
    }
}

/// Whether the `liquidjs` a build of `root` renders with gives nothing for `first` and `last`
/// of anything but an array. 8.5.0 to 10.19.0 do; older ones, and 10.20.0 on, also read a
/// string, or an object with a `length`, like an array. Probed on 6.4.3, 8.4.0, 8.5.0, 9.43.0,
/// 10.19.0 and 10.20.0. Found as [`nunjucks_escapes_backslash`] finds `nunjucks`.
pub fn liquidjs_first_last_need_an_array(root: &std::path::Path) -> bool {
    installed_for_eleventy(root, "liquidjs").is_some_and(|v| ([8, 5, 0]..[10, 20, 0]).contains(&v))
}

/// How LiquidJS's `truncate` and `truncatewords` cut text, which changed three times
/// (`src/filters/string.ts` at each tag).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Truncation {
    /// Before 10.30.0: `truncate` counts and cuts UTF-16 units, and `truncatewords` splits on
    /// whitespace, so leading whitespace gives an empty first word.
    Units,
    /// 10.30.0: `truncatewords` trims the start first.
    TrimmedUnits,
    /// From 10.30.1: `truncate` counts code points.
    #[default]
    CodePoints,
    /// From 10.31.0: `truncatewords` also keeps an input with no more words than the limit.
    KeepsShort,
}

/// The [`Truncation`] of the `liquidjs` a build of `root` renders with, found as
/// [`nunjucks_escapes_backslash`] finds `nunjucks`, and taken as current likewise.
pub fn liquidjs_truncation(root: &std::path::Path) -> Truncation {
    match installed_for_eleventy(root, "liquidjs") {
        Some(v) if v < [10, 30, 0] => Truncation::Units,
        Some(v) if v < [10, 30, 1] => Truncation::TrimmedUnits,
        Some(v) if v < [10, 31, 0] => Truncation::CodePoints,
        _ => Truncation::KeepsShort,
    }
}

/// How LiquidJS measures a value and cuts a string, which changed twice
/// (`src/filters` and `src/util/underscore.ts` at each tag).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sizing {
    /// Before 10.31.0: the `size` filter is `(v && v.length) || 0`, and strings are UTF-16
    /// units.
    #[default]
    Length,
    /// 10.31.0: the `size` filter reads a value as `.size` does, and `split` with a single
    /// space or an empty separator follows Ruby's and keeps code points whole.
    Units,
    /// From 10.31.1: a string's size, `capitalize` and `replace` with an empty pattern work
    /// on code points.
    CodePoints,
}

/// The [`Sizing`] of the `liquidjs` a build of `root` renders with, found as
/// [`nunjucks_escapes_backslash`] finds `nunjucks`, and taken as current likewise.
pub fn liquidjs_sizing(root: &std::path::Path) -> Sizing {
    match installed_for_eleventy(root, "liquidjs") {
        Some(v) if v < [10, 31, 0] => Sizing::Length,
        Some(v) if v < [10, 31, 1] => Sizing::Units,
        _ => Sizing::CodePoints,
    }
}

/// The version of `package` that 11ty's own `require` finds, without any prerelease part.
fn installed_for_eleventy(root: &std::path::Path, package: &str) -> Option<[u64; 3]> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let eleventy = root
        .ancestors()
        .map(|dir| dir.join("node_modules/@11ty/eleventy"))
        .find(|dir| dir.join("package.json").is_file())?;
    // pnpm links the package in from its store, and Node resolves from the store.
    let eleventy = eleventy.canonicalize().unwrap_or(eleventy);
    let manifest = eleventy
        .ancestors()
        .filter(|dir| !dir.ends_with("node_modules"))
        .find_map(|dir| {
            std::fs::read(dir.join("node_modules").join(package).join("package.json")).ok()
        })?;
    let manifest = serde_json::from_slice::<serde_json::Value>(&manifest).ok()?;
    let mut parts = manifest
        .get("version")?
        .as_str()?
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(|p| p.parse::<u64>().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

#[cfg(test)]
mod eleventy_version_tests {
    use super::*;

    #[test]
    fn reads_the_installed_version_or_falls_back() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(eleventy_version(t.path()).raw(), ELEVENTY_VERSION);
        let d = t.path().join("node_modules/@11ty/eleventy");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("package.json"), "not json").unwrap();
        assert_eq!(eleventy_version(t.path()).raw(), ELEVENTY_VERSION);
        std::fs::write(d.join("package.json"), r#"{"version":"3.1.6"}"#).unwrap();
        assert_eq!(eleventy_version(t.path()).raw(), "3.1.6");
    }

    #[cfg(unix)]
    #[test]
    fn finds_the_nunjucks_of_an_11ty_linked_in_from_a_store() {
        let t = tempfile::tempdir().unwrap();
        let store = t.path().join("node_modules/.pnpm/e/node_modules");
        for (package, version) in [("@11ty/eleventy", "3.0.0"), ("nunjucks", "3.2.3")] {
            std::fs::create_dir_all(store.join(package)).unwrap();
            let json = format!("{{\"version\":\"{version}\"}}");
            std::fs::write(store.join(package).join("package.json"), json).unwrap();
        }
        std::fs::create_dir_all(t.path().join("node_modules/@11ty")).unwrap();
        std::os::unix::fs::symlink(
            store.join("@11ty/eleventy"),
            t.path().join("node_modules/@11ty/eleventy"),
        )
        .unwrap();
        assert!(!nunjucks_escapes_backslash(t.path()));
    }

    #[test]
    fn knows_which_versions_order_with_the_classic_graphs() {
        for (raw, classic) in [
            ("2.0.1", true),
            ("3.0.0", true),
            ("3.0.0-beta.2", true),
            ("3.0.1-alpha.2", true),
            ("3.0.1-alpha.3", false),
            ("3.1.0", false),
            ("3.1.8", false),
        ] {
            assert_eq!(
                EleventyVersion::new(raw).orders_with_classic_graphs(),
                classic,
                "{raw}"
            );
        }
    }

    #[test]
    fn knows_how_each_version_builds_page() {
        for (raw, date_first, raw_input, dot) in [
            ("1.0.2", true, false, false),
            ("2.0.1", true, false, false),
            ("3.0.0-alpha.4", true, false, false),
            ("3.0.0-alpha.5", true, true, false),
            ("3.0.0-alpha.6", true, true, true),
            ("3.0.0-alpha.14", true, true, true),
            ("3.0.0-alpha.15", false, true, true),
            ("3.0.0-beta.1", false, true, true),
            ("3.1.8", false, true, true),
        ] {
            let v = EleventyVersion::new(raw);
            assert_eq!(v.sets_page_date_first(), date_first, "{raw}");
            assert_eq!(v.page_has_raw_input(), raw_input, "{raw}");
            assert_eq!(v.output_paths_start_with_dot(), dot, "{raw}");
        }
    }

    #[test]
    fn knows_which_keys_page_has_and_lists_first() {
        for (raw, syntax, own_first) in [
            ("1.0.2", false, false),
            ("2.0.0-canary.4", false, false),
            ("2.0.0-canary.5", true, false),
            ("2.0.0-canary.8", true, false),
            ("2.0.0-canary.9", true, true),
            ("2.0.1", true, true),
            ("3.0.0-alpha.5", true, true),
            ("3.0.1-alpha.5", true, true),
            ("3.1.0", true, true),
            ("3.1.1-beta.3", true, true),
            ("3.1.1", true, false),
            ("3.1.8", true, false),
            ("4.0.0-alpha.1", true, false),
        ] {
            let v = EleventyVersion::new(raw);
            assert_eq!(v.page_has_template_syntax(), syntax, "{raw}");
            assert_eq!(
                v.lists_a_paginated_pages_own_keys_first(),
                own_first,
                "{raw}"
            );
        }
    }

    #[test]
    fn knows_which_versions_give_transforms_the_items_output_path() {
        for (raw, items) in [
            ("1.0.2", true),
            ("2.0.1", true),
            ("3.0.0-alpha.1", true),
            ("3.0.0-alpha.10", true),
            ("3.0.0-alpha.11", false),
            ("3.0.0-beta.1", false),
            ("3.0.0", false),
            ("3.0.1-alpha.2", false),
            ("3.1.8", false),
        ] {
            assert_eq!(
                EleventyVersion::new(raw).transforms_get_the_items_output_path(),
                items,
                "{raw}"
            );
        }
    }

    #[test]
    fn knows_which_versions_give_pagination_before_the_functions() {
        for (raw, functions) in [
            ("0.12.1", false),
            ("1.0.2", false),
            ("2.0.0-canary.15", false),
            ("2.0.0-canary.17", true),
            ("2.0.0-beta.1", true),
            ("2.0.1", true),
            ("3.1.8", true),
        ] {
            assert_eq!(
                EleventyVersion::new(raw).pagination_before_gets_functions(),
                functions,
                "{raw}"
            );
        }
    }

    #[test]
    fn knows_which_versions_wait_everywhere_in_nunjucks() {
        for (raw, waits) in [
            ("2.0.1", false),
            ("3.1.8", false),
            ("4.0.0-alpha.1", false),
            ("4.0.0-alpha.8", false),
            ("4.0.0-alpha.9", true),
            ("4.0.0-alpha.13", true),
            ("4.0.0-beta.1", true),
            ("4.0.0", true),
        ] {
            assert_eq!(
                EleventyVersion::new(raw).nunjucks_waits_everywhere(),
                waits,
                "{raw}"
            );
        }
    }

    #[test]
    fn coerces_like_semver() {
        for (raw, want) in [
            ("3.0.0-alpha.6", "3.0.0"),
            ("3.1.6+build.1", "3.1.6"),
            ("3.1", "3.1.0"),
            ("3", "3.0.0"),
            ("3.1.6", "3.1.6"),
        ] {
            let v = EleventyVersion::new(raw);
            assert_eq!((v.raw(), v.coerced()), (raw, want));
        }
    }
}
