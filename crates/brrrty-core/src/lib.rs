//! Core build pipeline for Brrrty.

// `Problem` is the crate-wide diagnostic type; boxing it would burden every caller.
#![allow(clippy::result_large_err)]

mod any_order;
mod birth;
pub mod build;
mod collections;
pub mod contain;
mod content;
mod data;
pub mod discover;
pub mod doctor;
pub mod filters;
pub mod frontmatter;
pub mod glob;
pub mod helpers;
pub mod ignore_files;
#[doc(hidden)]
pub mod io_threads;
mod item_links;
pub mod js;
mod layout;
mod list_pairs;
mod load_orders;
mod loader;
mod minimatch;
pub mod options;
mod order;
pub mod page;
mod page_reads;
mod paginate;
pub mod passthrough;
pub mod permalink;
pub mod plugins;
pub mod problem;
pub mod random;
mod render;
mod reorders;
mod scan;
pub mod serve_lock;
mod shared_writes;
mod start_orders;
mod survey;
mod templates;
mod texts;
pub mod trace;
mod yaml;

pub use brrrty_nunjucks::LexOptions;
pub use build::{
    BuildReport, WrittenPage, build, build_last, content_hash, locale_message, locale_mismatch,
    survey, tz_problem,
};
pub use data::{JsFileState, config_global_value};
pub use discover::{Discovery, discover};
pub use filters::{register_nunjucks_filters, register_nunjucks_shortcodes};
pub use frontmatter::split_front_matter;
pub use js::js_truthy;
pub use options::{
    BuildOptions, BundleCode, BundleReads, BundleTransform, BundleTransformFn, Changed,
    CollectionError, CollectionFailure, CollectionFn, CollectionInput, CollectionOutput,
    CollectionPage, ConfigCollection, ConfigFilter, ConfigOptions, ContentMapFn, CustomExtension,
    CustomPermalink, DataFn, DataRequest, DataRunner, DateParsingFn, EventsFn, FileReads,
    FilterEngine, FormatEngine, FormatsFrom, FrontMatterDelimiters, FrontMatterExcerpt, ItemWrite,
    JsBundle, JsConfigFilter, JsConfigShortcode, JsConfigTransform, JsContent, JsContentMap,
    JsData, JsDataSource, JsDateParsing, JsEvents, JsFunctionStats, JsLateEvents, JsLiquid,
    JsLiquidShortcode, JsMarkdown, JsNjk, JsNode, JsNodeMissing, JsOptions, JsPosthtml,
    JsPosthtmlPlugin, JsPreprocessors, JsStarter, JsThis, JsUnsupported, JsUrlTransforms,
    LateEventsFn, LateProblems, LiquidFn, ListInOrders, LostOrder, MarkdownFn, MarkdownRules,
    NjkFn, NodeMajor, PassthroughEntry, PosthtmlFn, PreprocessFn, Preprocessed, ReplacedFilters,
    RunMode, SERVE_STAGING_DIR, StartedJs, StoppedCallbacks, TemplateEngines, TemplateLanguage,
    TransformPage, TransformStage, UndatedPage, Unlisted, UrlTransformFn, VirtualTemplate,
};
pub use page::{Page, file_path_stem, file_slug, resolve_date};
pub use permalink::{Permalink, resolve_permalink};
pub use problem::{Problem, Severity, codes};
pub use serve_lock::{SERVE_LOCK_FILE, ServeLock, serve_lock_holder};
pub use survey::{Survey, TemplateSurvey};
