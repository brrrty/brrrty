//! A Nunjucks template engine that behaves like Nunjucks 3.2.4 as 11ty
//! 3.1.8 configures it: `new Environment(loader, { dev: true })`, so
//! `trimBlocks`, `lstripBlocks` and custom delimiters are off, unless the
//! config's `setNunjucksEnvironmentOptions` turns the first two on
//! ([`EngineOptions`]).
//!
//! [`parse`] turns a template into a [`Template`]. Parse errors carry the
//! Nunjucks message and the line and column Nunjucks reports. An
//! [`Engine`] compiles templates ([`Engine::compile`]) and renders them
//! ([`Engine::render`]), with JavaScript's semantics for what a template
//! computes and Nunjucks's autoescaping.

pub mod ast;
mod compile;
mod context;
mod engine;
mod error;
mod filters;
mod handed;
mod jsops;
mod lexer;
mod parser;
mod render;
mod steady;
mod symbols;
mod sync_calls;
mod tags;
mod tests;
mod value;

pub use ast::Template;
pub use brrrty_js::FilterEnv;
pub use brrrty_js::{LoadError, Loader, Tz};
pub use engine::{Compiled, Engine, EngineOptions, FilterFn};
pub use error::{ErrorKind, HIGHLIGHT_FAILED_PREFIX, HIGHLIGHT_UNSUPPORTED_PREFIX, NunjucksError};
pub use jsops::escape;
pub use lexer::LexOptions;
pub use render::{ChunkMode, Rendered};
pub use symbols::symbols;

/// Parses `source`. `template_name` names the template in errors.
///
/// This is Nunjucks's parser. The checks Nunjucks makes when it compiles
/// the parsed template, such as for unknown filters, come later.
pub fn parse(template_name: &str, source: &str) -> Result<Template, NunjucksError> {
    parse_with(
        template_name,
        source,
        &parser::Shortcodes::new(),
        LexOptions::default(),
    )
}

pub(crate) fn parse_with(
    template_name: &str,
    source: &str,
    shortcodes: &parser::Shortcodes,
    lex: LexOptions,
) -> Result<Template, NunjucksError> {
    match parser::parse(source, shortcodes, lex) {
        Ok(nodes) => Ok(Template {
            name: template_name.to_string(),
            nodes,
        }),
        Err(e) => Err(e.named(template_name)),
    }
}
