use crate::frontmatter::Data;
use crate::problem::{Problem, codes};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// Options for one build.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub root: PathBuf,
    /// Relative to `root`.
    pub input: PathBuf,
    /// Relative to `root`, or absolute.
    pub output: PathBuf,
    /// Relative to `root`; copied after the config's passthrough entries.
    pub passthrough: Vec<PathBuf>,
    pub strict: bool,
    /// What the project's config file set.
    pub config: ConfigOptions,
    /// Write the site here instead of the output folder. The output folder
    /// still names the site everywhere 11ty shows it (`page.outputPath`,
    /// `eleventy.directories.output`) and is still left out of the input.
    /// `brrrty serve` builds into a fresh folder each time this way.
    pub write_to: Option<PathBuf>,
    /// The output folder the project's own config names (`dir.output`), whatever a flag
    /// overrode. `brrrty doctor` sweeps this folder, while the config sees its scratch one.
    pub configured_output: Option<PathBuf>,
    /// How 11ty was started, as `eleventy.env.runMode` shows it.
    pub run_mode: RunMode,
    /// Whether JavaScript data files run, and in which Node.
    pub js: JsOptions,
    /// Which Node major 11ty would run on here, for what differs between them; `None`
    /// when not known, as on Node 24.
    pub node_major: Option<NodeMajor>,
}

/// Looks up the Node major when the build needs it.
#[derive(Clone)]
pub struct NodeMajor(pub std::sync::Arc<dyn Fn() -> Option<u32> + Send + Sync>);

impl std::fmt::Debug for NodeMajor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NodeMajor")
    }
}

/// gray-matter's excerpt option as `setFrontMatterParsingOptions` sets it: the text before
/// the separator is page data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatterExcerpt {
    /// `excerpt_separator`; `None` is gray-matter's `---`.
    pub separator: Option<String>,
    /// `excerpt_alias`, a lodash path (`a.b` sets `b` inside `a`); `None` is `page.excerpt`.
    pub alias: Option<String>,
    /// `excerpt` as a string: the text to split at, over every separator.
    pub delimiter: Option<String>,
    /// The opening front matter delimiter, when the config changed it.
    pub open: Option<String>,
}

/// gray-matter's `delimiters` option as `setFrontMatterParsingOptions` sets it: the lines that
/// fence front matter. The default is `---` for both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatterDelimiters {
    pub open: String,
    pub close: String,
    /// Keep the blanks before a line break in a quoted YAML scalar, as 11ty
    /// before 3.0.0 does. Set from the site's 11ty version when a build starts.
    pub keep_fold_blanks: bool,
}

impl Default for FrontMatterDelimiters {
    fn default() -> Self {
        FrontMatterDelimiters {
            open: "---".into(),
            close: "---".into(),
            keep_fold_blanks: false,
        }
    }
}

impl FrontMatterDelimiters {
    /// Whether the config changed them.
    pub fn is_custom(&self) -> bool {
        self.open != "---" || self.close != "---"
    }

    /// A line that is the closing fence: the delimiter, then only whitespace.
    pub fn is_close(&self, line: &str) -> bool {
        line.strip_prefix(self.close.as_str())
            .is_some_and(|tail| tail.chars().all(char::is_whitespace))
    }

    /// A line that is the plain opening fence.
    pub fn is_open(&self, line: &str) -> bool {
        line.strip_prefix(self.open.as_str())
            .is_some_and(|tail| tail.chars().all(char::is_whitespace))
    }

    /// The language named on an opening line such as `---js`.
    pub fn language_opener<'a>(&self, line: &'a str) -> Option<&'a str> {
        let lang = line.strip_prefix(self.open.as_str())?.trim();
        let mut chars = lang.chars();
        (chars.next()?.is_ascii_alphabetic()
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then_some(lang)
    }
}

/// Whether a site's JavaScript data files run (`config.set_js_data`,
/// `--js-data`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JsData {
    /// Pages that need JavaScript data are refused, as before 0.0.22.
    #[default]
    Off,
    /// They run in the site's own Node.
    Node,
}

impl JsData {
    pub fn as_str(self) -> &'static str {
        match self {
            JsData::Off => "off",
            JsData::Node => "node",
        }
    }

    /// `"node"` or `"off"`.
    pub fn parse(s: &str) -> Option<JsData> {
        match s {
            "node" => Some(JsData::Node),
            "off" => Some(JsData::Off),
            _ => None,
        }
    }
}

/// Where the JavaScript data mode came from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum JsDataSource {
    /// Neither the config nor the command line said.
    #[default]
    Default,
    /// `config.set_js_data(...)` in the config file, at this line.
    Config { file: PathBuf, line: Option<usize> },
    /// `--js-data` on the command line.
    Flag,
    /// On because the JS config ran in Node: its Node runs the data files too.
    JsConfig,
}

/// The Node found to run JavaScript data, as doctor shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsNode {
    pub path: PathBuf,
    /// `v24.22.3`.
    pub version: String,
    /// `process.versions.tz`.
    pub tz: String,
    /// It can record every module the data loads (Node 22.15 and later).
    pub load_hooks: bool,
}

/// Why no Node runs the JavaScript data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsNodeMissing {
    /// Node was found, but it is older than 18.
    pub too_old: bool,
    /// What happened, in one line (`Node not found (tried node on PATH)`).
    pub message: String,
}

/// Starts a JavaScript runtime for one build.
pub type JsStarter = std::sync::Arc<
    dyn Fn(RunMode) -> Result<Box<dyn brrrty_js::runtime::JsRuntime>, String> + Send + Sync,
>;

/// How JavaScript data files are run in this build.
#[derive(Clone, Default)]
pub struct JsOptions {
    pub mode: JsData,
    pub source: JsDataSource,
    /// Whether the site's JavaScript is run again in other orders before
    /// anything is written (`--no-order-check` and
    /// `config.set_order_check(false)` turn it off).
    pub order_check: bool,
    /// The Node that runs them, or why there is none. Looked for only when
    /// the mode is `Node`; `None` otherwise.
    pub node: Option<Result<JsNode, JsNodeMissing>>,
    /// Starts the runtime; set when the mode is `Node` and Node was found.
    pub start: Option<JsStarter>,
}

impl std::fmt::Debug for JsOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsOptions")
            .field("mode", &self.mode)
            .field("source", &self.source)
            .field("node", &self.node)
            .field("start", &self.start.is_some())
            .finish()
    }
}

/// The folder `brrrty serve` builds into, inside the output folder. Brrrty owns the name:
/// `brrrty build` removes one a stopped session left behind, so it is never deployed.
pub const SERVE_STAGING_DIR: &str = ".brrrty-serve";

/// How 11ty was started (`eleventy.env.runMode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RunMode {
    /// `eleventy`, `brrrty build`.
    #[default]
    Build,
    /// `eleventy --serve`, `brrrty serve`.
    Serve,
}

impl RunMode {
    /// The name 11ty gives it.
    pub fn as_str(self) -> &'static str {
        match self {
            RunMode::Build => "build",
            RunMode::Serve => "serve",
        }
    }
}

/// One `addTemplate(inputPath, content, data)` call: a template that has no file.
#[derive(Debug, Clone)]
pub struct VirtualTemplate {
    /// The path in the input folder; its extension picks the template language.
    pub input_path: String,
    /// The template text (its own front matter, if any, comes first).
    pub content: String,
    /// The data object: it is merged over the front matter.
    pub data: crate::frontmatter::Data,
}

/// A function on a JavaScript template's `this` (see [`ConfigOptions::js_this`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsThis {
    /// The config's own, by its handle in Node.
    Node(u32),
    /// The `highlight` function of [`ConfigOptions::syntax_highlight`], if the installed
    /// version adds one.
    Highlight,
    /// The bundle plugin's: a bundle's paired shortcode, `getBundle` or `getBundleFileUrl`.
    Bundle,
}

/// What set the list of template formats. The JS config's `setTemplateFormats` call, which Rust
/// only learns of once Node has run, goes between the two: a call beats any returned list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FormatsFrom {
    /// Nothing: the defaults, plus what was added.
    #[default]
    Unset,
    /// A returned `templateFormats`.
    Returned,
    /// `set_template_formats`.
    Call,
}

/// What a config file (`brrrty.config.rhai`) set, besides the folders,
/// which go in [`BuildOptions`] itself.
#[derive(Debug, Clone, Default)]
pub struct ConfigOptions {
    /// The config file, relative to the root; `None` when there is none.
    pub file: Option<PathBuf>,
    /// `addPassthroughCopy` entries, in 11ty's order.
    pub passthrough: Vec<PassthroughEntry>,
    /// `ignores.add` globs, relative to the root as 11ty reads them.
    pub ignores: Vec<String>,
    /// The JS config deleted 11ty's `node_modules` entry from `ignores`, so templates in those
    /// folders are read unless something else ignores them.
    pub walk_node_modules: bool,
    /// `setUseGitIgnore`, when the config calls it: whether `.gitignore` ignores files.
    pub use_gitignore: Option<bool>,
    /// `addGlobalData` values by name as given: `a.b` sets `b` inside `a`.
    pub global_data: Data,
    /// Warnings from reading the config, reported with the build's.
    pub problems: Vec<Problem>,
    /// `add_filter` filters, in the order they were added. A later one
    /// replaces an earlier one of the same name, and any standard filter.
    pub filters: Vec<ConfigFilter>,
    /// `add_collection` collections, in the order they were added.
    pub collections: Vec<ConfigCollection>,
    /// Runs `.rhai` data files. A site needs no config file to have them,
    /// so the command line sets this whether or not there is a config.
    pub data: Option<DataRunner>,
    /// 11ty's syntax highlighting plugin
    /// (`@11ty/eleventy-plugin-syntaxhighlight`), when the config added it.
    pub syntax_highlight: Option<crate::plugins::syntaxhighlight::SyntaxHighlight>,
    /// Renderer rules on 11ty's own markdown-it (`amendLibrary("md", ...)`), when the config
    /// set any.
    pub markdown_rules: Option<MarkdownRules>,
    /// The feeds `feedPlugin` (`@11ty/eleventy-plugin-rss`) adds, in the
    /// order they were added: each is a virtual template.
    pub feeds: Vec<crate::plugins::rss::FeedOptions>,
    /// `eleventyConfig.addTemplate(path, content, data)` calls, in order: each is a virtual
    /// template, added after every file (and before the feeds' plugin templates).
    pub virtual_templates: Vec<VirtualTemplate>,
    /// The RSS plugin's filters without a feed (its default export,
    /// `rssPlugin`). A feed adds them too.
    pub rss_filters: bool,
    /// The major version of the RSS plugin the site installs (for its filters and feeds).
    pub rss_version: crate::plugins::rss::RssVersion,
    /// The `pathPrefix` the JS config returned, when it isn't `/`: the `url` filter adds it.
    pub path_prefix: Option<String>,
    /// `addPlugin(EleventyHtmlBasePlugin)`: its filters (a feed or the RSS filters add them too).
    pub html_base: Option<crate::plugins::rss::HtmlBase>,
    /// `addPlugin(IdAttributePlugin)`: headings get `id`s on pages written to `.html`.
    pub id_attribute: bool,
    /// `addPlugin(InputPathToUrlTransformPlugin)`: links to source files become page URLs on
    /// pages written to `.html`.
    pub input_path_to_url: bool,
    /// `addPlugin(EleventyI18nPlugin, options)`: its filters; `page.lang` is the plugin's own
    /// computed data, which the JS config runs.
    pub i18n: Option<crate::plugins::i18n::Options>,
    /// `addPlugin(RenderPlugin)`: the `renderTemplate`, `renderFile` and `renderContent` tags and filter.
    pub render_plugin: bool,
    /// `setFrontMatterParsingOptions` with `excerpt` on, when the config set it.
    pub front_matter_excerpt: Option<FrontMatterExcerpt>,
    /// `setFrontMatterParsingOptions({ delimiters })`; the default is `---`.
    pub front_matter_delimiters: FrontMatterDelimiters,
    /// `dir.includes`, relative to the input folder; `None` is `_includes`.
    pub includes: Option<String>,
    /// `dir.layouts`, relative to the input folder; `None` is the includes folder.
    pub layouts: Option<String>,
    /// `dir.data`, relative to the input folder; `None` is `_data`.
    pub data_folder: Option<String>,
    /// The template formats to build; `None` is 11ty's defaults (`liquid`,
    /// `md`, `njk`, `html`, `11ty.js`).
    pub template_formats: Option<Vec<String>>,
    /// Template formats the JS config added with `addExtension`.
    pub custom_extensions: Vec<CustomExtension>,
    /// Data file extensions the JS config added with `addDataExtension` (no dot, case kept):
    /// the config's parser reads a global data file with one, in Node.
    pub data_extensions: Vec<String>,
    /// The JS config set `setFrontMatterParsingOptions({ engines: { yaml } })`: page and layout
    /// YAML front matter is parsed by it, in Node.
    pub front_matter_yaml_js: bool,
    /// `setNunjucksEnvironmentOptions({ trimBlocks, lstripBlocks })`: how Nunjucks reads templates.
    pub nunjucks_lex: brrrty_nunjucks::LexOptions,
    /// `setNunjucksEnvironmentOptions({ autoescape })`; `None` is 11ty's default, on.
    pub nunjucks_autoescape: Option<bool>,
    /// `setLiquidOptions({ timezoneOffset })` as a number: minutes west of UTC the Liquid date
    /// filters use when a call names no zone.
    pub liquid_timezone_offset: Option<f64>,
    /// `setDateTimeZone(zone)`: the IANA zone front matter date strings with no offset are read in
    /// (UTC when `None`).
    pub date_time_zone: Option<String>,
    /// What set `template_formats`.
    pub template_formats_from: FormatsFrom,
    /// `add_template_formats` names, in order.
    pub added_template_formats: Vec<String>,
    /// `addLayoutAlias` aliases: a layout name and the file it stands for,
    /// relative to the layouts folder.
    pub layout_aliases: indexmap::IndexMap<String, String>,
    /// `markdownTemplateEngine` and `htmlTemplateEngine`.
    pub template_engines: TemplateEngines,
    /// What the config's and the data files' scripts read from the project folder.
    pub reads: FileReads,
    /// Warnings found while pages render (a `config` call made too late), reported with the
    /// build's.
    pub late_problems: LateProblems,
    /// `config.set_js_data(...)`: the mode and the line of the call.
    pub js_data: Option<(JsData, Option<usize>)>,
    /// `config.set_js_config(...)`: the mode and the line of the call.
    pub js_config: Option<(JsData, Option<usize>)>,
    /// `addNunjucksGlobal` data values from the JS config, in the order added.
    pub nunjucks_globals: Vec<(String, brrrty_js::Value)>,
    /// Filters from the JS config, in the order added, without those another one of the name
    /// replaced in their engine.
    pub js_filters: Vec<JsConfigFilter>,
    /// Plugin filters the config's own replaced.
    pub replaced_filters: ReplacedFilters,
    /// Every function the JS config put on a JavaScript template's `this` (`addFilter`,
    /// `addShortcode`, `addPairedShortcode` and their async forms, and `addJavaScriptFunction`,
    /// `addJavaScriptFilter`, `addJavaScriptShortcode`, `addPairedJavaScriptShortcode`), as
    /// `(name, function)` in registration order. 11ty keeps these in one map: the last
    /// registration of a name wins, whatever kind it was. A plugin Brrrty runs itself has its
    /// function here too, where the plugin ran.
    pub js_this: Vec<(String, JsThis)>,
    /// Shortcodes from the JS config, in the order added.
    pub js_shortcodes: Vec<JsConfigShortcode>,
    /// Shortcodes from the JS config for Liquid, in the order added.
    pub js_liquid_shortcodes: Vec<JsLiquidShortcode>,
    /// Bundles the JS config added with `addBundle`, in the order added.
    pub js_bundles: Vec<JsBundle>,
    /// Transforms from the JS config, in the order 11ty runs them.
    pub js_transforms: Vec<JsConfigTransform>,
    /// Posthtml plugins from the JS config (`htmlTransformer.addPosthtmlPlugin`), run in Node.
    pub js_posthtml: Option<JsPosthtml>,
    /// The site's markdown-it from the JS config (`setLibrary("md", ...)`, `amendLibrary("md", ...)`):
    /// it renders every page's Markdown, in Node.
    pub js_markdown: Option<JsMarkdown>,
    /// The site's own Nunjucks environment from the JS config (`setLibrary("njk", env)`): it
    /// renders every Nunjucks template, in Node.
    pub js_njk: Option<JsNjk>,
    /// The tags the JS config added with `addLiquidTag`, and what renders the templates that use
    /// them.
    pub js_liquid: Option<JsLiquid>,
    /// Preprocessors from the JS config (`addPreprocessor`), run in Node before a page renders.
    pub js_preprocessors: Option<JsPreprocessors>,
    /// `addDateParsing` callbacks from the JS config, run in Node when a page's date is read.
    pub js_date_parsing: Option<JsDateParsing>,
    /// `addUrlTransform` callbacks from the JS config, run in Node for each page's URL.
    pub js_url_transforms: Option<JsUrlTransforms>,
    /// `eleventyConfig.on("eleventy.before" | "eleventy.after", ...)` handlers from the JS config,
    /// run in Node around the build.
    pub js_events: Option<JsEvents>,
    /// `eleventyConfig.on("eleventy.contentMap", ...)` handlers from the JS config, run in Node once
    /// every page's data is final.
    pub js_content_map: Option<JsContentMap>,
    /// Set where the config registered no handler as it loaded (`js_events` is `None`).
    pub js_late_events: Option<JsLateEvents>,
    /// The JS config's collection callbacks that Brrrty stops.
    pub js_stopped: std::sync::Arc<StoppedCallbacks>,
    /// The Node that loaded the JS config, when it did.
    pub js_started: Option<StartedJs>,
    /// The 11ty config file the JS config loaded, from the project folder.
    pub js_config_file: Option<String>,
    /// What names each function the JS config's first load made (see `function_signature`); a
    /// rerun's load has to give the same.
    pub js_config_functions: Vec<String>,
    /// Every function the JS config added, with its call count and time.
    pub js_functions: Vec<std::sync::Arc<JsFunctionStats>>,
    /// Methods the JS config called that Brrrty doesn't support yet.
    pub js_unsupported: Vec<JsUnsupported>,
    /// `config.set_order_check(...)`, when the config calls it.
    pub order_check: Option<bool>,
    /// The config still has `brrrty init`'s TODO markers: this error refuses every page, and
    /// nothing is written or copied.
    pub unported: Option<Problem>,
}

/// A template format the JS config added with `addExtension`: files named `*.<name>` are
/// templates its `compile` makes render functions for, written with the output extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomExtension {
    /// The extension as the config wrote it, without its dot. File names are lowercased to
    /// find an engine, so an entry with an uppercase letter is no file's: it only comes off a
    /// name written the same way ([`crate::page::stem`]), as in 11ty.
    pub name: String,
    /// `outputFileExtension` (`html` when the entry has none), without its dot.
    pub output: String,
    /// What 11ty does with the `permalink` strings of the extension's pages.
    pub permalink: CustomPermalink,
    /// `useLayouts` is not `false`: the page is wrapped in its layouts. 11ty skips them for
    /// an extension that sets `useLayouts: false`.
    pub use_layouts: bool,
    /// 11ty reads the page's data as it was measured (`tools/order-calibration ext`), so its
    /// place in the template order is known: a plain `compile` entry, with no `getData`,
    /// no `read: false` and no alias of `11ty.js`.
    pub plain_data: bool,
    /// A file's content is its text, as for 11ty's own text formats: not an alias of `11ty.js`
    /// or an entry that imports its files, whose content is the imported instance.
    pub reads_text: bool,
    /// An alias of `11ty.js` with nothing of its own to compile, read or render: 11ty writes a
    /// virtual template's content as it is, front matter block and all, and uses its permalink
    /// and computed strings as written.
    pub writes_virtual: bool,
}

impl CustomExtension {}

/// What 11ty does with a `permalink` string of a custom extension's page, by the extension's
/// `compileOptions.permalink` and the site's 11ty version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomPermalink {
    /// `compileOptions.permalink` is a function: 11ty calls it with each permalink, and Node
    /// renders the permalink the way it says.
    Function,
    /// There is none, before 11ty 3.0.0-alpha.13: the extension's `compile` renders it.
    Compile,
    /// Nothing of the extension's touches it.
    AsWritten,
}

/// The extensions 11ty's own engines have, the first entries of its extension table.
const BUILT_IN_EXTENSIONS: [&str; 7] = [
    "md", "html", "njk", "liquid", "11ty.js", "11ty.cjs", "11ty.mjs",
];

/// The extensions that end `name`, in the order of 11ty's `EleventyExtensionMap` table: the
/// built-in ones, then `custom` (the config's `addExtension` names, in the order added). One
/// ends a name when there is a dot and something else before it. Compared as given: lowercase
/// `name` to find an engine, as 11ty does, but not to take the extension off.
///
/// Every question about which extension a file has goes through here, so a name that ends in
/// two of them (`a.amp.html`, `a.mod.css`) gets one answer.
fn extensions_of<'a>(
    name: &str,
    custom: impl IntoIterator<Item = &'a str>,
) -> impl Iterator<Item = &'a str> {
    BUILT_IN_EXTENSIONS
        .into_iter()
        .chain(custom)
        .filter(move |ext| {
            name.strip_suffix(ext)
                .and_then(|s| s.strip_suffix('.'))
                .is_some_and(|s| !s.is_empty())
        })
}

/// The first of [`extensions_of`]: what 11ty's `getExtensionEntry` and
/// `removeTemplateExtension` take.
pub(crate) fn first_extension<'a>(
    name: &str,
    custom: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    extensions_of(name, custom).next()
}

/// The `addExtension` entry 11ty uses for the file `file_name` (any case): `None` when a
/// built-in extension comes before every one of the config's.
pub(crate) fn custom_entry<'a>(
    file_name: &str,
    custom: &'a [CustomExtension],
) -> Option<&'a CustomExtension> {
    let ext = first_extension(
        &file_name.to_lowercase(),
        custom.iter().map(|c| c.name.as_str()),
    )?;
    custom.iter().find(|c| c.name == ext)
}

impl ConfigOptions {
    /// Whether 11ty's HTML `<base>` plugin is on. The RSS plugin adds it.
    pub fn has_html_base(&self) -> bool {
        self.html_base.is_some() || self.rss_filters || !self.feeds.is_empty()
    }

    /// Whether `.gitignore` ignores files (11ty's default is yes).
    pub fn uses_gitignore(&self) -> bool {
        self.use_gitignore.unwrap_or(true)
    }

    /// The custom extension whose engine the template at `rel` has, when it is a template.
    pub fn custom_extension(&self, rel: &Path) -> Option<&CustomExtension> {
        let name = rel.file_name()?.to_string_lossy();
        custom_entry(&name, &self.custom_extensions).filter(|_| self.has_format_for(&name))
    }

    /// Whether some extension that ends `file_name` (any case) is a template format, as 11ty's
    /// `getKey` skips those that aren't. The engine is still the first one's: with only
    /// `amp.html` listed, `a.amp.html` is a template, of the `html` engine.
    pub(crate) fn has_format_for(&self, file_name: &str) -> bool {
        let custom = self.custom_extensions.iter().map(|c| c.name.as_str());
        extensions_of(&file_name.to_lowercase(), custom).any(|ext| {
            // `11ty.js` is the format for `.11ty.cjs` and `.11ty.mjs` too.
            self.has_format(ext) || (ext.starts_with("11ty.") && self.has_format("11ty.js"))
        })
    }

    /// The includes folder, relative to the input folder.
    pub fn includes_dir(&self) -> &str {
        self.includes.as_deref().unwrap_or("_includes")
    }

    /// Whether `.webc` files are templates: `templateFormats` lists `webc`, or an
    /// engine setting names `webc`.
    pub fn webc_enabled(&self) -> bool {
        self.template_formats
            .as_ref()
            .is_some_and(|f| f.iter().any(|x| x == "webc"))
            || self.template_engines.html == FormatEngine::Lang(TemplateLanguage::Webc)
            || self.template_engines.markdown == FormatEngine::Lang(TemplateLanguage::Webc)
    }

    /// The WebC plugin's components folder, which discovery and the build both
    /// read from here: `None` unless WebC is on. Its `.webc` files are registered
    /// as components, never written as pages.
    pub fn webc_components_dir(&self, root: &Path) -> Option<PathBuf> {
        self.webc_enabled()
            .then(|| normalize(&root.join("_components")))
    }

    /// Whether `format` (`md`, `njk`, `11ty.js`...) is one of the template formats.
    pub fn has_format(&self, format: &str) -> bool {
        match &self.template_formats {
            None => matches!(format, "liquid" | "md" | "njk" | "html" | "11ty.js"),
            Some(f) => f.iter().any(|x| x == format),
        }
    }

    /// Whether a file name ends in a `templateFormats` entry that is no template language: 11ty
    /// copies such files to the output as they are.
    pub fn is_copy_extension(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.template_formats.as_ref().is_some_and(|f| {
            f.iter().any(|x| {
                !crate::discover::is_template_language(x)
                    && self.custom_extensions.iter().all(|c| c.name != *x)
                    && name.len() > x.len() + 1
                    && name.ends_with(&format!(".{x}"))
            })
        })
    }

    /// The extensions an extensionless layout name is tried with, in order:
    /// the template formats as listed, with `11ty.js` standing for the three
    /// JavaScript spellings.
    pub fn layout_extensions(&self) -> Vec<String> {
        let default = ["liquid", "md", "njk", "html", "11ty.js"];
        let list: Vec<&str> = match &self.template_formats {
            None => default.to_vec(),
            Some(f) => f.iter().map(String::as_str).collect(),
        };
        let mut out = Vec::new();
        for f in list {
            if f == "11ty.js" {
                out.extend(["11ty.js", "11ty.cjs", "11ty.mjs"].map(String::from));
            } else {
                out.push(f.to_string());
            }
        }
        out
    }

    /// The global data folder, relative to the input folder.
    pub fn data_dir(&self) -> &str {
        self.data_folder.as_deref().unwrap_or("_data")
    }

    /// The layouts folder, relative to the input folder: `dir.layouts`, or
    /// the includes folder.
    pub fn layouts_dir(&self) -> &str {
        self.layouts.as_deref().unwrap_or(self.includes_dir())
    }
}

/// Warnings a script raises while pages render, each kept once. Shared by the config's engine
/// and the build, which adds them to its report.
#[derive(Debug, Clone, Default)]
pub struct LateProblems(std::sync::Arc<std::sync::Mutex<Vec<Problem>>>);

impl LateProblems {
    /// Note `p`, unless the same problem (message and place) is noted already.
    pub fn add(&self, p: Problem) {
        let mut v = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !v
            .iter()
            .any(|q| q.message == p.message && q.line == p.line && q.column == p.column)
        {
            v.push(p);
        }
    }

    /// Everything noted so far.
    pub fn all(&self) -> Vec<Problem> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The files and folders a build's scripts read, listed or checked (found or not), as
/// paths relative to the project folder. Shared by the config's engine and every data
/// file's, so one build's log holds them all; `brrrty serve` rebuilds when one changes.
#[derive(Debug, Clone, Default)]
pub struct FileReads(std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<PathBuf>>>);

impl FileReads {
    /// Note that `path`, relative to the project folder, was read.
    pub fn add(&self, path: PathBuf) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path);
    }

    /// Everything noted so far, sorted.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}

/// A template language that runs on a page's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TemplateLanguage {
    Liquid,
    Nunjucks,
    /// `@11ty/webc`'s static constructs (the `brrrty-webc` crate).
    Webc,
}

impl TemplateLanguage {
    /// 11ty's name for it, as `page.templateSyntax` lists it.
    pub fn name(self) -> &'static str {
        match self {
            TemplateLanguage::Liquid => "liquid",
            TemplateLanguage::Nunjucks => "njk",
            TemplateLanguage::Webc => "webc",
        }
    }

    /// The language 11ty names `name` (`liquid`, `njk` or `webc`), if Brrrty runs
    /// it.
    pub fn from_name(name: &str) -> Option<TemplateLanguage> {
        match name {
            "liquid" => Some(TemplateLanguage::Liquid),
            "njk" => Some(TemplateLanguage::Nunjucks),
            "webc" => Some(TemplateLanguage::Webc),
            _ => None,
        }
    }
}

/// What `markdownTemplateEngine` runs on a `.md` file before Markdown, or `htmlTemplateEngine`
/// on a `.html` file. Every reader matches
/// all three arms: `Custom` (an engine the config added with `addExtension`, the index into
/// `ConfigOptions::custom_extensions`) runs in Node on the pages Brrrty loads, so a reader
/// that can't run it there must refuse, not treat it as `Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatEngine {
    /// `false`: nothing runs.
    Off,
    Lang(TemplateLanguage),
    Custom(usize),
}

impl FormatEngine {
    /// A built-in language, or `Off` for `false`.
    pub fn from_lang(l: Option<TemplateLanguage>) -> FormatEngine {
        l.map_or(FormatEngine::Off, FormatEngine::Lang)
    }

    /// The built-in language, when it is one (`Off` and `Custom` have none).
    pub fn lang(self) -> Option<TemplateLanguage> {
        match self {
            FormatEngine::Lang(l) => Some(l),
            FormatEngine::Off | FormatEngine::Custom(_) => None,
        }
    }
}

/// What runs on `.md` and `.html` files before Markdown (11ty's
/// `markdownTemplateEngine` and `htmlTemplateEngine`). `None` is `false`:
/// nothing does. Both are Liquid by default, as in 11ty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateEngines {
    pub markdown: FormatEngine,
    pub html: FormatEngine,
}

impl Default for TemplateEngines {
    fn default() -> Self {
        TemplateEngines {
            markdown: FormatEngine::Lang(TemplateLanguage::Liquid),
            html: FormatEngine::Lang(TemplateLanguage::Liquid),
        }
    }
}

/// One `.rhai` data file to run.
#[derive(Debug, Clone, Copy)]
pub struct DataRequest<'a> {
    /// The file, as a path that can be read.
    pub file: &'a Path,
    /// The file as reported, relative to the root.
    pub shown: &'a Path,
    /// The data 11ty hands an exported function: the config's
    /// `add_global_data` values and 11ty's own `eleventy` data.
    pub global: &'a Data,
}

/// Runs a `.rhai` data file and gives its value. Every file gets a fresh
/// engine, so nothing carries over from one to the next. A problem has the
/// file's line and column and no path; the build adds the path.
pub type DataFn =
    std::sync::Arc<dyn Fn(&DataRequest) -> Result<brrrty_js::Value, Problem> + Send + Sync>;

/// A [`DataFn`] that can be shown in a `Debug` print.
#[derive(Clone)]
pub struct DataRunner(pub DataFn);

impl std::fmt::Debug for DataRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataRunner")
    }
}

/// markdown-it renderer rules for 11ty's own library: every `.md` template and Markdown layout
/// is rendered through them.
#[derive(Clone)]
pub struct MarkdownRules(pub std::sync::Arc<dyn brrrty_markdown::RenderRules + Send + Sync>);

impl std::fmt::Debug for MarkdownRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MarkdownRules")
    }
}

/// A filter the config added.
#[derive(Clone)]
pub struct ConfigFilter {
    pub name: String,
    pub run: brrrty_liquid::ArgsFilterFn,
}

impl std::fmt::Debug for ConfigFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigFilter")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Which template engines a filter from the JS config is registered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterEngine {
    /// `addFilter`, `addAsyncFilter`: Nunjucks and Liquid.
    All,
    /// `addNunjucksFilter`, `addNunjucksAsyncFilter`.
    Nunjucks,
    /// `addLiquidFilter`.
    Liquid,
}

/// A function the JS config added (a filter, shortcode or transform), and what it has cost.
#[derive(Debug)]
pub struct JsFunctionStats {
    /// `filter`, `shortcode`, `pairedShortcode` or `transform`.
    pub kind: &'static str,
    pub name: String,
    calls: std::sync::atomic::AtomicU64,
    nanos: std::sync::atomic::AtomicU64,
}

impl JsFunctionStats {
    pub fn new(kind: &'static str, name: &str) -> Self {
        JsFunctionStats {
            kind,
            name: name.to_string(),
            calls: Default::default(),
            nanos: Default::default(),
        }
    }

    /// Count one call that took `took`.
    pub fn record(&self, took: std::time::Duration) {
        use std::sync::atomic::Ordering::Relaxed;
        self.calls.fetch_add(1, Relaxed);
        self.nanos
            .fetch_add(u64::try_from(took.as_nanos()).unwrap_or(u64::MAX), Relaxed);
    }

    pub fn calls(&self) -> u64 {
        self.calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Total time spent in calls, in nanoseconds.
    pub fn nanos(&self) -> u64 {
        self.nanos.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// A config method the JS config calls that Brrrty doesn't support yet.
#[derive(Debug, Clone)]
pub struct JsUnsupported {
    pub method: String,
    pub file: Option<String>,
    pub line: Option<usize>,
}

/// A filter the JS config added: it runs in Node. Rhai filters of the same
/// name replace it.
#[derive(Clone)]
pub struct JsConfigFilter {
    pub name: String,
    pub engine: FilterEngine,
    pub run: brrrty_liquid::ArgsFilterFn,
    /// Added as asynchronous: Nunjucks waits for it with a callback.
    pub is_async: bool,
    /// The function calls that callback itself.
    pub takes_callback: bool,
}

impl std::fmt::Debug for JsConfigFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsConfigFilter")
            .field("name", &self.name)
            .field("engine", &self.engine)
            .finish_non_exhaustive()
    }
}

/// The names of the filters Brrrty runs for a plugin whose place a function of the JS config has,
/// by engine, as the worker settled it (`filterWinners` in `config.mjs`). Where the plugin's
/// stands instead, the config's isn't in [`ConfigOptions::js_filters`] or
/// [`ConfigOptions::js_this`].
#[derive(Debug, Clone, Default)]
pub struct ReplacedFilters {
    pub nunjucks: HashSet<String>,
    pub liquid: HashSet<String>,
    /// On a JavaScript template's `this`.
    pub javascript: HashSet<String>,
}

/// A shortcode the JS config added (`addShortcode`, `addPairedShortcode` and their async and
/// engine-only forms): it runs in Node. `run` gets the body first when `paired`.
#[derive(Clone)]
pub struct JsConfigShortcode {
    pub name: String,
    pub paired: bool,
    pub engine: FilterEngine,
    pub run: brrrty_liquid::ArgsFilterFn,
    /// Added as asynchronous: Nunjucks waits for it with a callback.
    pub is_async: bool,
}

impl std::fmt::Debug for JsConfigShortcode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsConfigShortcode")
            .field("name", &self.name)
            .field("paired", &self.paired)
            .field("engine", &self.engine)
            .finish_non_exhaustive()
    }
}

/// The page a transform or the HTML pass runs on.
pub struct TransformPage<'a> {
    /// `this.page`.
    pub page: &'a brrrty_js::Value,
    /// `this.outputPath`, and a transform's second argument. It isn't always `page.outputPath`:
    /// see `EleventyVersion::transforms_get_the_items_output_path`.
    pub output_path: brrrty_js::Value,
    /// `this.baseHref`: the base URL a call of `renderTransforms` gave, as it was given.
    /// `undefined` for a written page.
    pub base_href: brrrty_js::Value,
}

/// Where a config transform runs among Brrrty's native passes, in 11ty's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformStage {
    /// An integer-like name: 11ty's object puts it ahead of the built-in bundle and HTML
    /// transforms.
    First,
    /// After the built-ins, and before a `delayed` bundle's swap.
    Config,
    /// After a `delayed` bundle's swap: first added by a queued plugin, or later.
    Plugin,
}

/// A transform the JS config added (`addTransform`): `run(content, page)` calls it in Node with
/// 11ty's `this` built from the page's `page` data, and gives the text it returns.
#[derive(Clone)]
pub struct JsConfigTransform {
    pub name: String,
    pub stage: TransformStage,
    pub run: TransformFn,
    /// Tells the runtime of a `run` that will come with the same content, page and `buffer`. It
    /// calls nothing.
    pub plan: PlanTransformFn,
    /// Whether `plan` does so: not where the order check leaves out one of the functions.
    pub plans: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
}

/// `(content, page, buffer) -> transformed content`: `buffer` says 11ty hands the transform the
/// content as a Buffer (a page's render that resolved to one, for the page's first transform). The
/// call waits for its turn, when it has one.
pub type TransformFn = std::sync::Arc<
    dyn Fn(
            &str,
            &TransformPage<'_>,
            bool,
            Option<brrrty_js::functions::Turn>,
        ) -> Result<String, String>
        + Send
        + Sync,
>;

/// See [`JsConfigTransform::plan`].
pub type PlanTransformFn = std::sync::Arc<dyn Fn(&str, &TransformPage<'_>, bool) + Send + Sync>;

impl std::fmt::Debug for JsConfigTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsConfigTransform")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The `addDateParsing` callbacks of the JS config.
#[derive(Clone)]
pub struct JsDateParsing {
    /// `run(input_path, date, page)`: the date value 11ty reads after the callbacks, or `None` when
    /// none of them returned anything (the page's own `date` stands).
    pub run: DateParsingFn,
}

/// `(input path, date or undefined, page) -> Some(the date to read instead)`.
pub type DateParsingFn = std::sync::Arc<
    dyn Fn(
            &str,
            Option<&brrrty_js::Value>,
            &brrrty_js::Value,
        ) -> Result<Option<brrrty_js::Value>, String>
        + Send
        + Sync,
>;

impl std::fmt::Debug for JsDateParsing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsDateParsing").finish_non_exhaustive()
    }
}

/// The `addUrlTransform` callbacks of the JS config.
#[derive(Clone)]
pub struct JsUrlTransforms {
    pub run: UrlTransformFn,
}

/// `(the output path from the output folder, with a leading slash) -> page.url`.
pub type UrlTransformFn = std::sync::Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

impl std::fmt::Debug for JsUrlTransforms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsUrlTransforms").finish_non_exhaustive()
    }
}

/// The preprocessors the JS config added with `addPreprocessor`, in the order 11ty runs them.
#[derive(Clone)]
pub struct JsPreprocessors {
    /// Each one's name and the extensions it names (`.md`, or `*` for every page).
    pub entries: Vec<(String, Vec<String>)>,
    /// `run(input_path, data, content, template, picked)`: the preprocessors at those indexes,
    /// in order. For a JavaScript template `content` is its instance, which `template` names.
    pub run: PreprocessFn,
}

/// What the preprocessors made of a page.
pub struct Preprocessed {
    /// One returned an explicit `false`: the page is not built.
    pub skipped: bool,
    pub content: String,
    /// For a JavaScript template: what the preprocessors made of its instance.
    pub js_content: JsContent,
    /// The page's data, with what the preprocessors changed.
    pub data: indexmap::IndexMap<String, brrrty_js::Value>,
}

/// What the preprocessors did to a JavaScript template's content (its instance object).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsContent {
    /// Left alone, or the page isn't a JavaScript template.
    Same,
    /// A string was returned: 11ty renders it as the page's whole output.
    Text(String),
    /// Anything else truthy (an object, a function, a Buffer): named for the message.
    Other(String),
}

/// `(input path, data, content, template, preprocessor indexes) -> the page after them`.
pub type PreprocessFn = std::sync::Arc<
    dyn Fn(
            &str,
            &indexmap::IndexMap<String, brrrty_js::Value>,
            &str,
            Option<brrrty_js::runtime::TemplateId>,
            &[usize],
        ) -> Result<Preprocessed, String>
        + Send
        + Sync,
>;

impl std::fmt::Debug for JsPreprocessors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsPreprocessors")
            .field("entries", &self.entries)
            .finish_non_exhaustive()
    }
}

/// The handlers the JS config registered for the events a build emits.
#[derive(Clone)]
pub struct JsEvents {
    /// `run(events, results, started)`: emit those events in order (`beforeBuild` then `eleventy.before`,
    /// or `afterBuild` then `eleventy.after`) with 11ty's arguments; `results` is what the
    /// after events get, with each page's `file` for its `content`. `Err` is why a handler
    /// failed: 11ty stops the build there.
    pub run: EventsFn,
}

/// `(events, results, started) -> warning`, if there is one; for `beforeSurvey`, the names of the
/// events whose handlers it didn't run, if any. With `started` (before the data runtime takes the
/// config's Node over) the handlers run in that runtime; without it, through the installed one.
pub type EventsFn = std::sync::Arc<
    dyn Fn(
            &[&str],
            Option<Vec<brrrty_js::Value>>,
            Option<&StartedJs>,
        ) -> Result<Option<String>, String>
        + Send
        + Sync,
>;

/// The handlers the JS config registered for `eleventy.contentMap`.
#[derive(Clone)]
pub struct JsContentMap {
    pub run: ContentMapFn,
}

/// `(templates, other)`: call the handlers with the maps of `templates`, in 11ty's order, each
/// `[input path, [[url, group number], ...]]`. `other`: a second order 11ty may have them in, by
/// index, where it isn't known, which the order check gives the handlers instead. `Err` is why one
/// failed: 11ty stops the build there.
pub type ContentMapFn = std::sync::Arc<
    dyn Fn(Vec<brrrty_js::Value>, Option<Vec<usize>>) -> Result<(), String> + Send + Sync,
>;

impl std::fmt::Debug for JsContentMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsContentMap").finish_non_exhaustive()
    }
}

/// The `after` handlers a page's call may add while pages render. 11ty emits those events once
/// the pages are written, with the handlers it has by then. A `before` event has passed.
#[derive(Clone)]
pub struct JsLateEvents {
    /// Whether one has been added. Asked once the last page's calls are done.
    pub added: LateEventsFn,
    pub events: JsEvents,
}

pub type LateEventsFn = std::sync::Arc<dyn Fn() -> Result<bool, String> + Send + Sync>;

impl std::fmt::Debug for JsLateEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsLateEvents").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for JsEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsEvents").finish_non_exhaustive()
    }
}

/// The markdown-it library the JS config set or amended.
#[derive(Clone)]
pub struct JsMarkdown {
    /// `run(source, page, yaml)`: the library's `render(source, { page })`.
    pub run: MarkdownFn,
    /// Whether something else than `run` had the plugin's highlighter highlight code so far (a
    /// filter that shares the library), or why that can't be told.
    pub highlighted_elsewhere: std::sync::Arc<dyn Fn() -> Result<bool, String> + Send + Sync>,
    /// The function `run` calls, by which the runtime sets the library up.
    pub library: brrrty_js::FnHandle,
    /// `brrrty.config.rhai` set a syntax highlighter that the 11ty config's own
    /// `addPlugin(syntaxHighlight)` doesn't repeat: the library can't use it.
    pub rhai_highlight_unused: bool,
}

/// `(markdown source, the page's data, yaml) -> html`: the library's `render(source, env)`, `env`
/// being the page's data (the values the library reads are passed, plain ones only). `yaml` says
/// whether a page 11ty renders before this one loaded YAML in Prism.
pub type MarkdownFn = std::sync::Arc<
    dyn Fn(
            &str,
            Option<&indexmap::IndexMap<String, brrrty_js::Value>>,
            bool,
        ) -> Result<String, String>
        + Send
        + Sync,
>;

/// The Nunjucks environment the JS config gave with `setLibrary("njk", ...)`.
#[derive(Clone)]
pub struct JsNjk {
    /// `run(source, data, name, file)`: the environment's render of one template.
    pub run: NjkFn,
}

/// `(template source, its data, the name for errors, its file) -> what the environment gave`: the
/// html as a string, or `{ brrrtyThrew }` (the site's own code threw).
pub type NjkFn = std::sync::Arc<
    dyn Fn(&str, &brrrty_js::Value, &str, Option<&str>) -> Result<brrrty_js::Value, String>
        + Send
        + Sync,
>;

/// The custom Liquid tags of the JS config (`addLiquidTag`). They are written against LiquidJS, so
/// a template that uses one renders with the site's own, in Node.
#[derive(Clone)]
pub struct JsLiquid {
    /// The tags' names.
    pub tags: Vec<String>,
    /// `run(source, data, file, host, own_keys)`: LiquidJS's render of one template.
    pub run: LiquidFn,
}

/// `(template source, its data, its file, what Brrrty adds to the engine, the keys of the data only
/// the page's own front matter gives) -> what it gave`:
/// `{ html, undefined }`, or `{ brrrtyThrew, line, column, file }` (the site's own code threw).
pub type LiquidFn = std::sync::Arc<
    dyn Fn(
            &str,
            &brrrty_js::Value,
            Option<&str>,
            &brrrty_js::Value,
            &[String],
        ) -> Result<brrrty_js::Value, String>
        + Send
        + Sync,
>;

impl std::fmt::Debug for JsLiquid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsLiquid")
            .field("tags", &self.tags)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for JsNjk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsNjk").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for JsMarkdown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsMarkdown").finish_non_exhaustive()
    }
}

/// The posthtml plugins the JS config added with `htmlTransformer.addPosthtmlPlugin`.
#[derive(Clone)]
pub struct JsPosthtml {
    /// In the order added.
    pub plugins: Vec<JsPosthtmlPlugin>,
    /// Where 11ty's IdAttributePlugin was added among them (`JsPosthtmlPlugin::seq`), when it was.
    pub id_attribute_seq: Option<u64>,
    /// `run(html, page, plugins)`: the posthtml pass of the plugins at those indexes (already
    /// in 11ty's order) over `html`, with the context 11ty gives a transform.
    pub run: PosthtmlFn,
}

/// One `addPosthtmlPlugin` call.
#[derive(Clone, Debug)]
pub struct JsPosthtmlPlugin {
    /// The output extensions it names (`"html,css"` is two).
    pub extensions: Vec<String>,
    /// 11ty runs the highest first; the default is 0.
    pub priority: f64,
    /// The order of the call among the plugins and the native ones.
    pub seq: u64,
}

/// `(html, page, plugin indexes) -> html`.
pub type PosthtmlFn = std::sync::Arc<
    dyn Fn(&str, &TransformPage<'_>, &[usize]) -> Result<String, String> + Send + Sync,
>;

impl std::fmt::Debug for JsPosthtml {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsPosthtml")
            .field("plugins", &self.plugins)
            .finish_non_exhaustive()
    }
}

/// Which code added to a bundle `getBundle` prints. Not all of it where 11ty has two sets of lists
/// of one name: a manager's (`addBundle`), and those of bundle 1.x, which `getBundle` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleReads {
    All,
    /// The `{% name %}` tag's, which is 1.x's. What the manager collects (its `selector`,
    /// `addToPage`, a template's `bundle` export) is never printed.
    Tag,
    /// Nothing: the tag was added after 1.x's, so it collects into the manager too.
    Nothing,
}

/// A bundle the JS config added with `addBundle(name, options)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsBundle {
    pub name: String,
    /// `toFileDirectory`, normalized (`a/b`, no slashes at the ends); empty for the output folder.
    pub directory: String,
    /// `outputFileExtension`; the bundle's name when absent.
    pub extension: Option<String>,
    /// `bundleHtmlContentFromSelector`: moves the matching elements' content into the bundle.
    pub selector: Option<String>,
    /// `hoist` (default on).
    pub hoist: bool,
    /// `delayed`, or a `selector` (which sets it): the swap moves after the config's own
    /// transforms (they see the placeholder).
    pub delayed: bool,
    /// The bundle comes from eleventy-plugin-bundle 1.x, which never registers a bundle manager
    /// with 11ty: nothing is pruned or plucked for it, and a page with only these bundles gets
    /// no posthtml pass of the bundles'.
    pub v1: bool,
    /// Whose code `getBundle` prints.
    pub reads: BundleReads,
    /// `transforms`: run over the bundle's code each time it is printed or written to a file.
    pub transform: Option<BundleTransform>,
}

/// `(code, page, buckets) -> transformed code`, `this` being 11ty's `{ page, type, buckets }`:
/// `buckets` is the text of a `getBundle` call's bucket argument, or the list for a file.
#[derive(Clone)]
pub struct BundleTransform(pub std::sync::Arc<BundleTransformFn>);

pub type BundleTransformFn =
    dyn Fn(&str, &brrrty_js::Value, brrrty_js::Value) -> Result<BundleCode, String> + Send + Sync;

/// What a bundle's `transforms` gave. 11ty joins it into the page as a string, but writes it to a
/// bundle's file as it is, so the two are only told apart where the code is used.
#[derive(Debug, Clone)]
pub enum BundleCode {
    Value(brrrty_js::Value),
    /// A Buffer or a Uint8Array: `String(it)`, and its bytes.
    Bytes {
        string: String,
        bytes: Vec<u8>,
        /// 11ty names a Buffer's file by the hash of its bytes, a Uint8Array's by its string's.
        buffer: bool,
    },
}

impl std::fmt::Debug for BundleTransform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BundleTransform")
    }
}

impl PartialEq for BundleTransform {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for BundleTransform {}

impl JsBundle {
    pub fn new(name: &str) -> JsBundle {
        JsBundle {
            name: name.to_string(),
            directory: String::new(),
            extension: None,
            selector: None,
            hoist: true,
            delayed: false,
            v1: false,
            reads: BundleReads::All,
            transform: None,
        }
    }
}

/// A shortcode the JS config added for Liquid: `run` gets every argument, the body first when
/// `paired`.
#[derive(Clone)]
pub struct JsLiquidShortcode {
    pub name: String,
    pub paired: bool,
    pub run: brrrty_liquid::ShortcodeFn,
}

impl std::fmt::Debug for JsLiquidShortcode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsLiquidShortcode")
            .field("name", &self.name)
            .field("paired", &self.paired)
            .finish_non_exhaustive()
    }
}

/// The Node runtime that loaded the JS config, kept for the build: the
/// config's functions live in it. The first user takes it.
#[derive(Clone, Default)]
pub struct StartedJs(
    pub std::sync::Arc<std::sync::Mutex<Option<Box<dyn brrrty_js::runtime::JsRuntime>>>>,
);

impl std::fmt::Debug for StartedJs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StartedJs")
    }
}

/// A collection the config added (`addCollection`).
#[derive(Clone)]
pub struct ConfigCollection {
    pub name: String,
    pub run: CollectionFn,
    /// The config may hold the list it gives, and read or change it later: its code doesn't show
    /// that it only makes one and returns it.
    pub holds_list: bool,
}

impl std::fmt::Debug for ConfigCollection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigCollection")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What the collection callbacks that Brrrty stops would have written onto the pages.
///
/// A callback that asks for a list Brrrty can't give is stopped there, and 11ty runs all of it. What
/// it would have written is learned from a call 11ty doesn't make, and what that call leaves in the
/// config's own variables must reach no other. So it is made in a pass of its own, which gives no
/// pages: the build then starts over with the config loaded again, and only the keys are kept.
///
/// A build with such a callback has three passes, however many there are: one finds them, the next
/// runs each of them to its end in the place 11ty calls it, and the last is the build. One that is
/// only seen to fail once the keys of another are withheld adds a pass to learn its own.
///
/// It also starts over when a result that was taken turns out to follow the order 11ty adds the pages
/// in: that shows only when all of them are made, and others have been made from the result by then.
#[derive(Debug, Default)]
pub struct StoppedCallbacks(std::sync::Mutex<Stopped>);

#[derive(Debug, Default)]
struct Stopped {
    /// Those this pass runs to their end: none unless it is for that.
    learning: std::collections::BTreeSet<String>,
    /// Those stopped whose writes aren't known yet.
    found: std::collections::BTreeSet<String>,
    /// What each wrote when it was run to its end.
    wrote: std::collections::BTreeMap<String, Vec<brrrty_js::functions::LostWrite>>,
    /// The earlier collections whose lists each changes.
    lists: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Those whose result follows the order the pages are added in, found once all pages were made.
    follow_order: std::collections::BTreeSet<String>,
    /// Those that were run to their end when they were tried, and write nothing.
    write_nothing: std::collections::BTreeSet<String>,
}

impl StoppedCallbacks {
    fn lock(&self) -> std::sync::MutexGuard<'_, Stopped> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A build begins: what an earlier one learned may not hold any more.
    pub(crate) fn begin(&self) {
        *self.lock() = Stopped::default();
    }

    /// Whether collection `name` is to be called only for what it writes.
    pub fn learns(&self, name: &str) -> bool {
        let s = self.lock();
        s.learning.contains(name)
    }

    /// Whether a callback was stopped: one that fails after it may have failed for what that one
    /// didn't set, and would set more in 11ty.
    pub fn any(&self) -> bool {
        let s = self.lock();
        !s.found.is_empty() || !s.wrote.is_empty()
    }

    /// A try ran collection `name` to its end, and it wrote nothing: no pass is needed to learn that.
    /// Not after a callback that was stopped, as it may write where that one's keys are.
    pub fn wrote_nothing(&self, name: &str) {
        if !self.any() {
            self.lock().write_nothing.insert(name.to_string());
        }
    }

    /// Collection `name` follows the order: it isn't tried in a later pass.
    pub fn refused_its_order(&self, name: &str) {
        self.lock().follow_order.insert(name.to_string());
    }

    /// Collection `name`, called for what it writes, wrote these, and changed the lists of the
    /// collections `changed`.
    pub fn learned(
        &self,
        name: &str,
        wrote: &[brrrty_js::functions::LostWrite],
        changed: &std::collections::BTreeSet<String>,
    ) {
        let mut s = self.lock();
        let lists = s.lists.entry(name.to_string()).or_default();
        lists.extend(changed.iter().cloned());
        let known = s.wrote.entry(name.to_string()).or_default();
        known.extend_from_slice(wrote);
    }

    /// Collection `name` was stopped, over so many `pages`: what it would have written, on each of
    /// them, as Brrrty can't tell which pages a list it doesn't have holds, or where.
    ///
    /// One that wasn't stopped itself (`failed_after`) but failed after another was got all it asked
    /// for. Where it only set new keys inside a value, the rest of that is as it was. But the page
    /// it picks, and the object there, may follow what the stopped one found, and 11ty's may have
    /// found something else: so the keys are withheld on every page, wherever in the value.
    pub fn stopped(
        &self,
        name: &str,
        pages: usize,
        failed_after: bool,
    ) -> Vec<brrrty_js::functions::LostWrite> {
        use brrrty_js::functions::{Inside, LostWrite};
        let any = self.any();
        let mut s = self.lock();
        if !any && s.write_nothing.contains(name) {
            return Vec::new();
        }
        let Some(learned) = s.wrote.get(name) else {
            s.found.insert(name.to_string());
            return Vec::new();
        };
        // `None`: all of the key's value is unknown.
        let mut keys: std::collections::BTreeMap<
            (bool, &String),
            Option<std::collections::BTreeSet<String>>,
        > = std::collections::BTreeMap::new();
        for w in learned {
            let names = keys
                .entry((w.in_data, &w.key))
                .or_insert_with(|| Some(std::collections::BTreeSet::new()));
            match (&w.inside, names.as_mut()) {
                (Inside::Paths(paths), Some(names)) if failed_after => {
                    names.extend(paths.iter().filter_map(|path| path.last().cloned()));
                }
                _ => *names = None,
            }
        }
        let on = |page| {
            keys.iter().map(move |((in_data, key), names)| LostWrite {
                page,
                in_data: *in_data,
                key: (*key).clone(),
                inside: names.clone().map_or(Inside::Whole, Inside::Anywhere),
                unsure: false,
            })
        };
        (0..pages).flat_map(on).collect()
    }

    /// The collections whose lists collection `name` would have changed, had it not been stopped.
    pub fn changed_lists(&self, name: &str) -> std::collections::BTreeSet<String> {
        self.lock().lists.get(name).cloned().unwrap_or_default()
    }

    /// Whether an earlier pass found that the result of collection `name` follows the order.
    pub(crate) fn follows_order(&self, name: &str) -> bool {
        self.lock().follow_order.contains(name)
    }

    /// The same of these. Whether it wasn't known of any: the build has to start over.
    pub(crate) fn found_to_follow_order(&self, names: &[String]) -> bool {
        let mut s = self.lock();
        let known = s.follow_order.len();
        s.follow_order.extend(names.iter().cloned());
        s.follow_order.len() > known
    }

    /// The collections are made. Whether the build has to start over: to learn what a callback
    /// writes, or because this pass was for that. Each such pass knows of more callbacks than the one
    /// before, so this ends.
    pub(crate) fn start_over(&self) -> bool {
        let mut s = self.lock();
        let learned = std::mem::take(&mut s.learning);
        if !learned.is_empty() {
            // One that wasn't called this time writes nothing.
            for name in learned {
                s.wrote.entry(name).or_default();
            }
            return true;
        }
        s.learning = std::mem::take(&mut s.found);
        !s.learning.is_empty()
    }
}

/// Runs a config collection over the pages added so far, as 11ty calls
/// the function with its `TemplateCollection`.
pub type CollectionFn = std::sync::Arc<
    dyn Fn(&CollectionInput) -> Result<CollectionOutput, CollectionError> + Send + Sync,
>;

/// What a config collection's function gave.
#[derive(Debug, Clone)]
pub struct CollectionOutput {
    pub value: brrrty_js::Value,
    /// Collections computed before it whose lists it (or one between them)
    /// sorted in place, with their value now: 11ty hands every reader the
    /// same lists, so what is computed or rendered from here on sees these.
    pub sorted: Vec<(String, brrrty_js::Value)>,
    /// What it wrote onto the pages it was given. 11ty hands it the live
    /// pages, so the page is written with these.
    pub writes: Vec<ItemWrite>,
    /// What it also wrote there, or may have: Brrrty refuses what reads it.
    pub lost: Vec<brrrty_js::functions::LostWrite>,
    /// The callback asked for an order that isn't known, and this is its result in all of
    /// [`CollectionInput::other_orders`] or [`CollectionInput::orders_of_some`].
    pub tried: bool,
    /// The value is an object that stands for one whose names can't all be given: listing it is
    /// refused with this.
    pub unlisted: Option<Unlisted>,
}

/// See [`CollectionOutput::unlisted`].
#[derive(Debug, Clone)]
pub struct Unlisted {
    /// `reads ...`, as [`brrrty_js::traps::unordered`] takes it.
    pub why: String,
    /// A name it doesn't have is refused too ([`brrrty_js::traps::partial`]).
    pub partial: bool,
}

/// A key a config collection's function set on one of its items.
#[derive(Debug, Clone)]
pub struct ItemWrite {
    /// Index into [`CollectionInput::pages`].
    pub page: usize,
    /// Set on the item's `data` rather than on the item itself: there it is
    /// `outputPath` (text) or a property of the function's own.
    pub in_data: bool,
    pub key: String,
    pub value: brrrty_js::Value,
}

impl From<brrrty_js::Value> for CollectionOutput {
    fn from(value: brrrty_js::Value) -> CollectionOutput {
        CollectionOutput {
            value,
            sorted: Vec::new(),
            writes: Vec::new(),
            lost: Vec::new(),
            tried: false,
            unlisted: None,
        }
    }
}

/// What failed collection callbacks changed that pages are sorted and filtered by.
#[derive(Clone, Default, Debug)]
pub struct LostOrder {
    /// The pages whose `date` is unknown.
    pub dates: Changed,
    /// The pages whose `data.tags` are unknown.
    pub tags: Changed,
}

/// The pages, by index, and why a list that depends on them is refused.
#[derive(Clone, Default, Debug)]
pub struct Changed {
    pub pages: std::collections::BTreeSet<usize>,
    pub why: String,
}

/// The pages 11ty's `TemplateCollection` holds when it computes a config
/// collection.
#[derive(Debug, Clone, Default)]
pub struct CollectionInput {
    /// In the order they were added (`getAll`).
    pub pages: Vec<CollectionPage>,
    /// Indexes into `pages` sorted by date, then input path (`getAllSorted`).
    pub sorted: Vec<usize>,
    /// Indexes into `pages` sorted by date alone, ties in the order the pages
    /// were added (`getSortedByDate`).
    pub by_date: Vec<usize>,
    /// Two pages have the same date: `by_date` then depends on the order
    /// they were added in.
    pub tied_dates: bool,
    /// What an earlier callback changed and failed: a list that depends on it isn't 11ty's.
    pub lost_order: LostOrder,
    /// Pages 11ty has added that Brrrty can't place (no date it can read):
    /// a result that holds one can't be given.
    pub undated: Vec<UndatedPage>,
    /// Why the order pages were added in (`getAll`) isn't known, when it
    /// isn't: then `get_all()` can't be given.
    pub unordered: Option<String>,
    /// The other orders, when `unordered` is set.
    pub(crate) orders: Option<crate::collections::OtherOrders>,
    /// An earlier pass of the build found that the result follows the order: it isn't tried.
    pub(crate) follows_order: bool,
    /// See [`Unordered::tries_some`](crate::collections::Unordered::tries_some).
    pub(crate) tries_some: bool,
    /// See [`CollectionInput::again`].
    pub(crate) again: Option<Vec<Vec<usize>>>,
}

impl CollectionInput {
    /// The orders 11ty may have added `pages` in, as indexes into them, to tell whether a result
    /// follows the order (see `load_orders`). `None` when they can't be told.
    ///
    /// They have any two pages both ways round where 11ty can: enough for a result that is the same
    /// in all of them (a total sort, a set of names). For a list that differs, see `orders_cover`.
    pub fn other_orders(&self) -> Option<Vec<Vec<usize>>> {
        self.orders
            .as_ref()
            .filter(|_| !self.follows_order)?
            .of_pages(false)
    }

    /// Where `other_orders` can't be told because 11ty may make the collection when it has other pages:
    /// the orders, each with those of `pages` it has by then. A result that is the same in all of them
    /// is given with `tried`, and tried once more when the pages that come later are made. 11ty's one
    /// call may not have these pages, so only a callback that provably keeps nothing of them is tried
    /// (`keepsNothing` in the worker).
    pub fn orders_of_some(&self) -> Option<Vec<Vec<usize>>> {
        let tried = self.tries_some && !self.follows_order;
        let orders = self.orders.as_ref().filter(|_| tried)?;
        orders.of_pages(true).or_else(|| orders.of_present())
    }

    /// The pages that may be the first 11ty adds, of those there are, where the order isn't known.
    /// `None` when that can't be told.
    pub fn first_pages(&self) -> Option<std::collections::BTreeSet<usize>> {
        self.orders.as_ref()?.first_pages()
    }

    /// The orders for that second time: the callback is only to be tried in these.
    pub fn again(&self) -> Option<Vec<Vec<usize>>> {
        self.again.clone()
    }

    /// Whether `other_orders` cover what a page can tell of a list of these `pages`, such as which two
    /// are side by side.
    pub fn orders_cover(&self, pages: &std::collections::BTreeSet<usize>) -> bool {
        self.orders.as_ref().is_some_and(|o| o.cover(pages))
    }
}

/// One page of a [`CollectionInput`].
#[derive(Debug, Clone)]
pub struct CollectionPage {
    /// The collection item itself: a result must hold this same value.
    pub item: brrrty_js::Value,
    /// `./src/page.md`, as 11ty names it.
    pub input_path: String,
    /// The tags the page is in (`getIncludedTagNames`).
    pub tags: Vec<String>,
}

/// A page Brrrty left out of a [`CollectionInput`], so it has no place in it: it can't date it, or
/// it paginates a collection that failed.
#[derive(Debug, Clone)]
pub struct UndatedPage {
    pub input_path: String,
    pub tags: Vec<String>,
}

/// The list a config collection holds in each order 11ty may have added the pages in.
#[derive(Debug, Clone)]
pub struct ListInOrders {
    /// The different lists, as indexes into [`CollectionInput::pages`].
    pub lists: Vec<Vec<usize>>,
    /// Which of `lists` each order gives.
    pub by_order: Vec<usize>,
    /// The orders are those of [`ListInOrders::any`], not 11ty's.
    pub made_up: bool,
}

impl ListInOrders {
    /// `list` in orders that show all that can be told of it in any order at all: whatever moves the
    /// pages in 11ty, a page that comes out the same with each of these does so there. For a list that
    /// has these pages in every order. `None` when it is too long to try a page in so many.
    pub fn any(list: &[usize]) -> Option<ListInOrders> {
        if list.len() > crate::any_order::MOST_TRIES {
            return None;
        }
        let orders = crate::load_orders::any_orders(list.len());
        let lists = orders.iter().map(|o| o.iter().map(|&i| list[i]).collect());
        Some(ListInOrders {
            lists: lists.collect(),
            by_order: (0..orders.len()).collect(),
            made_up: true,
        })
    }
}

/// Why a config collection has no value.
#[derive(Debug, Clone)]
pub struct CollectionError {
    pub why: CollectionFailure,
    /// What its function wrote onto its items, however it failed: Brrrty takes none of it, and
    /// refuses what reads it.
    pub lost: Vec<brrrty_js::functions::LostWrite>,
    /// The earlier collections with a list or object its function changed in place: 11ty shows the change in
    /// them, and Brrrty has them as they were, so it refuses what reads one.
    pub changed_lists: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub enum CollectionFailure {
    /// It failed: the problem says where in the config.
    Failed(Problem),
    /// Brrrty can't give its list, and that is all: its function did nothing else, so a site where
    /// nothing looks at the collection is as 11ty builds it. The problem is as for `Failed`. With
    /// the list each order gives, a page that reads it can be tried in all of them.
    OnlyTheList(Problem, Option<ListInOrders>),
    /// Its result would hold this page, which Brrrty can't date.
    Undated(String),
}

/// One `addPassthroughCopy` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassthroughEntry {
    /// The file or folder to copy, relative to the root.
    pub from: String,
    /// Where to copy it, relative to the output folder. `None` keeps its
    /// path, relative to the input folder when it is inside it.
    pub to: Option<String>,
    /// The `filter` option: globs for the files to copy, each read against
    /// a file's path inside `from`. `None` copies everything.
    pub filter: Option<Vec<String>>,
}

/// Resolve `.` and `..` lexically, without touching the filesystem.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Make `path` absolute and resolve symlinks. The path may not exist yet: the longest
/// existing ancestor is canonicalized and the remainder is appended.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, Problem> {
    resolve_from(path, std::env::current_dir())
}

fn resolve_from(path: &Path, cwd: std::io::Result<PathBuf>) -> Result<PathBuf, Problem> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.map_err(|e| {
            Problem::error(
                codes::CWD_UNAVAILABLE,
                format!("cannot find the current folder: {e}"),
            )
            .with_help("run Brrrty from a folder that exists, or pass an absolute root")
        })?
        .join(path)
    };
    let abs = normalize(&abs);
    let mut existing = abs.clone();
    let mut rest = Vec::new();
    loop {
        if let Ok(c) = existing.canonicalize() {
            let mut out = c;
            out.extend(rest.iter().rev());
            return Ok(out);
        }
        match existing.file_name().map(|n| n.to_os_string()) {
            Some(name) if existing.pop() => rest.push(name),
            _ => return Ok(abs),
        }
    }
}

/// `path` relative to `base`, both absolute and normalized, using `..` where `path` is not
/// under `base`.
fn lexical_relative(base: &Path, path: &Path) -> PathBuf {
    let b: Vec<_> = base.components().collect();
    let p: Vec<_> = path.components().collect();
    let common = b.iter().zip(&p).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c.as_os_str());
    }
    out
}

/// `path` relative to the project `root`, for reporting. A path outside the root is kept as given.
pub(crate) fn root_relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

impl BuildOptions {
    pub fn root_dir(&self) -> Result<PathBuf, Problem> {
        resolve(&self.root)
    }

    pub fn input_dir(&self) -> Result<PathBuf, Problem> {
        resolve(&self.root_dir()?.join(&self.input))
    }

    /// The input folder relative to the root, spelled the way the user wrote it: symlinks are
    /// not resolved, so `src -> ../real` stays `src`, and `--input ../x` stays `../x`. 11ty
    /// matches ignore lines and finds path dates against this spelling, not the real path.
    pub fn input_rel(&self) -> Result<PathBuf, Problem> {
        let given_root = normalize(&std::env::current_dir().unwrap_or_default().join(&self.root));
        let input = normalize(&given_root.join(&self.input));
        if let Ok(r) = input.strip_prefix(&given_root) {
            return Ok(r.to_path_buf());
        }
        // An absolute input may name the root by its real path.
        if self.input.is_absolute()
            && let Ok(r) = self.input_dir()?.strip_prefix(self.root_dir()?)
        {
            return Ok(r.to_path_buf());
        }
        Ok(lexical_relative(&given_root, &input))
    }

    pub fn output_dir(&self) -> Result<PathBuf, Problem> {
        resolve(&self.root_dir()?.join(&self.output))
    }

    /// Where files are written: [`BuildOptions::write_to`] when set, otherwise the output
    /// folder.
    pub fn write_dir(&self) -> Result<PathBuf, Problem> {
        match &self.write_to {
            Some(w) => resolve(&self.root_dir()?.join(w)),
            None => self.output_dir(),
        }
    }

    /// Refuse a missing input folder, and an output folder that is the root, the input dir,
    /// or an ancestor of the input dir.
    pub fn validate(&self) -> Result<(), Problem> {
        let out = self.output_dir()?;
        let input = self.input_dir()?;
        if !input.exists() {
            return Err(
                Problem::error(codes::INPUT_MISSING, "the input folder doesn't exist")
                    .with_path(&self.input)
                    .with_help("check the --input folder name, relative to where you ran Brrrty"),
            );
        }
        if !input.is_dir() {
            return Err(Problem::error(
                codes::INPUT_NOT_A_DIRECTORY,
                "the input path is a file, not a folder",
            )
            .with_path(&self.input)
            .with_help("pass the folder that holds your source files, like --input src"));
        }
        if out == self.root_dir()? || input.starts_with(&out) {
            return Err(Problem::error(
                codes::OUTPUT_OVERLAPS_SOURCE,
                format!(
                    "the output folder {} would overlap the source folder {}",
                    out.display(),
                    input.display()
                ),
            )
            .with_help(
                "choose an output folder that is separate from your source files, such as _site",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_makes_dot_absolute_and_nonempty() {
        let r = resolve(Path::new(".")).unwrap();
        assert!(r.is_absolute());
        assert_eq!(r, std::env::current_dir().unwrap().canonicalize().unwrap());
    }

    #[test]
    fn resolve_handles_missing_tail() {
        let r = resolve(Path::new("./nope/../_site")).unwrap();
        assert_eq!(r, resolve(Path::new(".")).unwrap().join("_site"));
    }

    #[test]
    fn input_rel_keeps_the_spelling() {
        let o = |input: &str| BuildOptions {
            root: PathBuf::from("."),
            input: PathBuf::from(input),
            output: PathBuf::from("_site"),
            passthrough: vec![],
            strict: false,
            config: ConfigOptions::default(),
            ..BuildOptions::default()
        };
        assert_eq!(o("./src/").input_rel().unwrap(), PathBuf::from("src"));
        assert_eq!(o(".").input_rel().unwrap(), PathBuf::new());
        assert_eq!(o("../x/./y").input_rel().unwrap(), PathBuf::from("../x/y"));
        assert_eq!(o("a/../../x").input_rel().unwrap(), PathBuf::from("../x"));
        assert_eq!(
            lexical_relative(Path::new("/a/b"), Path::new("/a/c/d")),
            PathBuf::from("../c/d")
        );
    }

    #[test]
    fn unavailable_cwd_is_an_error_for_relative_paths_only() {
        let broken = || Err(std::io::Error::other("gone"));
        let p = resolve_from(Path::new("src"), broken()).unwrap_err();
        assert_eq!(p.code, codes::CWD_UNAVAILABLE);
        assert!(resolve_from(&std::env::temp_dir(), broken()).is_ok());
    }
}
