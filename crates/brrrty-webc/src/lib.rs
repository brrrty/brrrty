//! Static WebC components for Brrrty, an Eleventy-compatible static site
//! generator: the part of `@11ty/webc` 0.11.3 that needs no JavaScript.
//!
//! Supported: parse5-compatible parsing (page and component mode),
//! components found by tag name in a list of folders, default and named
//! slots with fallback content, and `webc:nokeep`, `webc:keep`, `webc:raw`,
//! `webc:root`, `webc:is`, `webc:import`, `webc:ignore` and `webc:nobundle`.
//!
//! `<style>`, `<script>` and `<link rel="stylesheet">` are bundled as in
//! `@11ty/eleventy-plugin-webc` (`webc:bucket`, `webc:keep`, `webc:nobundle`):
//! [`Webc::render`] returns the code next to the HTML.
//!
//! Expressions (`@text`, `@html`, `@raw`, `@attributes`, `:attr`, `webc:if`, `webc:elseif`,
//! `webc:else`, `webc:for`, `<script webc:type="js">` and a component's `<script webc:setup>`) run
//! through the [`Evaluator`] a render is given with the page's data; without
//! one they return [`WebcError::Unsupported`] naming the construct, as do
//! the CSS rewriter's `webc:type` and `webc:scoped`.

mod assets;
mod dom;
mod graph;
mod render;
mod scoped;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use render::{Rendered, Webc};

use brrrty_js::Value;
use brrrty_js::runtime::ExprMode;

/// Evaluates the JavaScript expressions in a component (`@text`, `:attr`,
/// `webc:if`, `webc:for`). A render opens one [`Session`] with the page's
/// data, so the data crosses to the evaluator once per page, not once per
/// expression.
pub trait Evaluator {
    /// Start evaluating for a page with `data`. `Err` is why it can't.
    fn session(&self, data: &Value) -> Result<Box<dyn Session + '_>, String>;
}

/// One page render's evaluator. Dropping it releases the page's data.
pub trait Session {
    /// `code`, over `scope` and the page's data. `Err` is why it can't (a
    /// refusal, or a throw).
    fn eval(&self, code: &str, scope: &ExprScope<'_>) -> Result<Value, String>;

    /// Run the `<script webc:setup>` `code` of the component `key` (read
    /// from `file`): what it declares at the top level is the component's
    /// data from then on (`ExprScope::setup`). It reads the page's data.
    fn setup(&self, key: &str, file: &str, code: &str) -> Result<(), String>;
}

/// What an expression reads, from the highest priority down: the keys of
/// `local` (the component's props, the host's attributes), what the
/// component's `webc:setup` declared, the keys of `under` (the `webc:for`
/// item), then the page's data (its keys too when [`ExprMode::page_data`] is set;
/// `$data` is always the page's data).
pub struct ExprScope<'a> {
    pub mode: ExprMode,
    pub local: &'a Value,
    pub under: &'a Value,
    /// The component key given to [`Session::setup`].
    pub setup: Option<&'a str>,
}

/// What a page gives its components to read: its data, and the evaluator
/// that runs their expressions against it.
#[derive(Clone, Copy)]
pub struct PageScope<'a> {
    pub data: &'a Value,
    pub evaluator: &'a dyn Evaluator,
}

/// Why a WebC render failed.
#[derive(Debug, thiserror::Error)]
pub enum WebcError {
    /// A WebC feature Brrrty doesn't render yet.
    #[error("WebC {construct} is not supported yet{location}")]
    Unsupported {
        /// The construct, e.g. "`webc:scoped`" or "`<style>` bundling".
        construct: String,
        /// ` in <file>`, or empty when the source has no file.
        location: String,
    },
    /// An expression, with no JavaScript runtime to run it in. The caller
    /// says how to get one (see `Webc::render`'s `page`).
    #[error("WebC {construct} needs a JavaScript runtime{location}")]
    NoRuntime {
        /// The construct, e.g. "`@text`".
        construct: String,
        /// ` in <file>`, or empty when the source has no file.
        location: String,
    },
    #[error("cannot read the WebC component {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// An error `@11ty/webc` reports too.
    #[error("{0}")]
    Invalid(String),
}

/// The components a render can use, by tag name.
#[derive(Debug, Default, Clone)]
pub struct Components {
    by_name: BTreeMap<String, PathBuf>,
}

impl Components {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register every `*.webc` under `dir` (recursively), named by file
    /// stem: `components/my-card.webc` is `<my-card>`. A later
    /// registration of the same name wins, as in `@11ty/webc`.
    pub fn add_dir(&mut self, dir: &Path) -> Result<(), WebcError> {
        let mut found = Vec::new();
        collect(dir, &mut found).map_err(|source| WebcError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        found.sort();
        for file in found {
            if let Some(stem) = file.file_stem().and_then(|s| s.to_str()) {
                self.add(stem, file.clone());
            }
        }
        Ok(())
    }

    pub fn add(&mut self, name: &str, file: PathBuf) {
        self.by_name.insert(name.to_string(), file);
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Path> {
        self.by_name.get(name).map(PathBuf::as_path)
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "webc") {
            out.push(path);
        }
    }
    Ok(())
}
