//! JavaScript-like runtime values shared by Brrrty's template engines.

pub mod clock;
mod collate;
mod eleventy;
mod eleventy_tables;
pub mod functions;
mod loader;
pub mod locale;
mod number;
pub mod runtime;
pub mod traps;
pub mod tz;
mod value;
mod zones;

pub use collate::{CollationRefusal, js_locale_compare};
pub use eleventy::{
    FilterEnv, FilterFn, FilterImpl, REFUSAL_PREFIX, TemplateVars, VarsSource, console_format,
    eleventy_filters, eleventy_filters_with, slugify, url_filter_for,
};
pub use loader::{LoadError, Loader};
pub use number::{
    is_js_whitespace, js_number_to_string, js_string_to_number, js_to_fixed, js_to_locale_string,
};
pub use tz::Tz;
pub use value::{FnHandle, Value, array_index};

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

/// The version of 11ty a build of `root` reports as `eleventy.version`: the
/// one installed in the site's `node_modules`, else [`ELEVENTY_VERSION`].
pub fn eleventy_version(root: &std::path::Path) -> String {
    std::fs::read(root.join("node_modules/@11ty/eleventy/package.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("version")?.as_str().map(str::to_owned))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| ELEVENTY_VERSION.to_owned())
}

#[cfg(test)]
mod eleventy_version_tests {
    use super::*;

    #[test]
    fn reads_the_installed_version_or_falls_back() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(eleventy_version(t.path()), ELEVENTY_VERSION);
        let d = t.path().join("node_modules/@11ty/eleventy");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("package.json"), "not json").unwrap();
        assert_eq!(eleventy_version(t.path()), ELEVENTY_VERSION);
        std::fs::write(d.join("package.json"), r#"{"version":"3.1.6"}"#).unwrap();
        assert_eq!(eleventy_version(t.path()), "3.1.6");
    }
}
