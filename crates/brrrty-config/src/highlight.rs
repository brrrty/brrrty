//! `config.add_plugin("syntaxhighlight", #{ ... })`: the options of
//! `@11ty/eleventy-plugin-syntaxhighlight`, in snake_case. The defaults are
//! those of the version the site installs.

use brrrty_core::plugins::syntaxhighlight::{Attributes, Options, SyntaxHighlight};
use brrrty_js::Value;
use rhai::{Dynamic, FnPtr, Map};

use crate::convert::to_value;
use crate::object::JsObject;
use crate::rss_version::{Highlighter, PluginPrism};

/// The package.
pub(crate) const PACKAGE: &str = "@11ty/eleventy-plugin-syntaxhighlight";

const CALL: &str = "add_plugin(\"syntaxhighlight\", ...)";

/// The releases of the plugin on npm.
const PUBLISHED: [&str; 29] = [
    "1.0.0", "1.0.1", "1.0.3", "1.0.4", "1.0.5", "2.0.0", "2.0.1", "2.0.2", "2.0.3", "3.0.0",
    "3.0.1", "3.0.2", "3.0.3", "3.0.4", "3.0.5", "3.0.6", "3.1.0", "3.1.1", "3.1.2", "3.1.3",
    "3.2.0", "3.2.1", "3.2.2", "4.0.0", "4.1.0", "4.2.0", "5.0.0", "5.0.1", "5.0.2",
];

/// The releases of `prismjs` on npm from 1.15, the oldest any of the plugin's takes.
const PRISM_PUBLISHED: [&str; 18] = [
    "1.15.0", "1.16.0", "1.17.0", "1.17.1", "1.18.0", "1.19.0", "1.20.0", "1.21.0", "1.22.0",
    "1.23.0", "1.24.0", "1.24.1", "1.25.0", "1.26.0", "1.27.0", "1.28.0", "1.29.0", "1.30.0",
];

/// The options a script may give, and the names 11ty gives them.
const OPTIONS: [(&str, &str); 8] = [
    ("line_separator", "lineSeparator"),
    ("error_on_invalid_language", "errorOnInvalidLanguage"),
    ("always_wrap_line_highlights", "alwaysWrapLineHighlights"),
    ("pre_attributes", "preAttributes"),
    ("code_attributes", "codeAttributes"),
    ("trim", "trim"),
    ("languages", "languages"),
    ("template_formats", "templateFormats"),
];

fn boolean(name: &str, v: &Dynamic) -> Result<bool, String> {
    v.as_bool()
        .map_err(|t| format!("{CALL}: `{name}` must be true or false, not a {t}"))
}

/// `preAttributes` or `codeAttributes`: an `object()` (or a map with one
/// key, whose order can't matter), or a falsy value for none.
fn attributes(name: &str, v: &Dynamic) -> Result<Attributes, String> {
    if v.is::<FnPtr>() {
        return Err(format!(
            "{CALL}: `{name}` is a function, which Brrrty can't call the way the plugin does; give the attributes themselves"
        ));
    }
    let entries = |value: Value| -> Result<Attributes, String> {
        let Value::Object(map) = value else {
            unreachable!("an object converts to an object")
        };
        Ok(Some(
            map.iter()
                .map(|(k, x)| (k.clone(), x.clone()))
                .collect::<Vec<_>>(),
        ))
    };
    let functions = |has_function: bool| {
        if has_function {
            Err(format!(
                "{CALL}: `{name}` has a function, which Brrrty can't call the way the plugin does; give each attribute a string or a number"
            ))
        } else {
            Ok(())
        }
    };
    if let Some(m) = v.read_lock::<Map>() {
        functions(m.values().any(|x| x.is::<FnPtr>()))?;
        if m.len() > 1 {
            return Err(format!(
                "{CALL}: `{name}` is a `#{{...}}` map, which sorts its keys, so the attributes wouldn't be in the order written; build it with `object()`"
            ));
        }
    } else if let Some(o) = v.read_lock::<JsObject>() {
        // Only an object a script built can hold a function.
        if let JsObject::Owned(m) = &*o {
            functions(m.values().any(|x| x.is::<FnPtr>()))?;
        }
    } else {
        let value = to_value(v).map_err(|why| format!("{CALL}: `{name}`: {why}"))?;
        if !value.js_truthy() {
            return Ok(None);
        }
        return Err(match value {
            Value::String(_) => format!(
                "{CALL}: `{name}` must be an object; 11ty's plugin throws \"Syntax highlighter plugin custom attributes on <pre> and <code> must be an object.\""
            ),
            _ => format!("{CALL}: `{name}` must be an `object()` of attributes"),
        });
    }
    entries(to_value(v).map_err(|why| format!("{CALL}: `{name}`: {why}"))?)
}

fn strings(name: &str, v: &Dynamic) -> Result<Vec<String>, String> {
    let bad = || format!("{CALL}: `{name}` must be a list of strings");
    let Some(list) = v.read_lock::<rhai::Array>() else {
        return Err(bad());
    };
    list.iter()
        .map(|x| x.clone().into_string().map_err(|_| bad()))
        .collect()
}

/// Read one `add_plugin("syntaxhighlight", options)` call. `Err` is the
/// message for the config problem. `installed` is what the site installs, as far as its files
/// say.
pub(crate) fn syntax_highlight(
    options: Option<&Map>,
    installed: &Highlighter,
) -> Result<SyntaxHighlight, String> {
    let mut defaults = match installed.version.as_deref() {
        Some(v) => defaults(v)?,
        None => Options::default(),
    };
    let prism = installed
        .prism
        .as_ref()
        .and_then(|prism| loaded_prism(prism, &defaults));
    if let Some(p) = prism
        && !defaults.takes_prism(p)
    {
        return Err(format!(
            "{CALL}: this site installs Prism {p} with an old version of {PACKAGE}, and Brrrty's grammars are those of Prism 1.30; update the plugin to 5.0.2, or build with 11ty"
        ));
    }
    defaults.installed(prism, installed.eleventy.as_deref());
    read(options, defaults)
}

/// The version of Prism the plugin loads. `None` when npm gives the plugin the newest one.
fn loaded_prism<'a>(prism: &'a PluginPrism, plugin: &Options) -> Option<&'a str> {
    let spec = match prism {
        PluginPrism::Loads(version) => return Some(version),
        PluginPrism::SiteAsks(spec) => spec,
    };
    let version = crate::npm_range::newest(spec, &PRISM_PUBLISHED).or_else(|| {
        crate::npm_range::is_exact(spec).then(|| spec.trim().trim_start_matches(['=', 'v']))
    })?;
    // npm installs one copy for both only when it suits the plugin too.
    let shared = plugin
        .prism
        .is_none_or(|need| crate::npm_range::newest(need.range, &[version]).is_some());
    shared.then_some(version)
}

/// The defaults of an installed or locked version, or of a range in package.json.
fn defaults(version: &str) -> Result<Options, String> {
    let v = version.trim();
    let found = if crate::npm_range::is_exact(v) {
        let exact = v.trim_start_matches(['=', 'v']);
        match crate::rss_version::major(exact) {
            // A 5.x newer than Brrrty knows is taken to be like the newest it has.
            Some(5) => Some(Options::for_version(exact).unwrap_or_default()),
            _ => Options::for_version(exact),
        }
    } else {
        match crate::npm_range::newest(v, &PUBLISHED) {
            Some(newest) => Options::for_version(newest),
            // The same for a range that takes only such a 5.x.
            None => crate::npm_range::overlaps(v, [5, 0, 0], [6, 0, 0]).then(Options::default),
        }
    };
    found.ok_or_else(|| {
        format!(
            "{CALL}: this site installs version {v} of {PACKAGE}, and Brrrty has no native version of it; update the plugin to 5.0.2, or build with 11ty"
        )
    })
}

fn read(options: Option<&Map>, mut o: Options) -> Result<SyntaxHighlight, String> {
    for (key, v) in options.into_iter().flatten() {
        // 11ty's plugin takes an option its version doesn't read and does nothing with it.
        if OPTIONS
            .iter()
            .any(|(rhai, js)| *rhai == key.as_str() && !o.reads.contains(js))
        {
            continue;
        }
        match key.as_str() {
            "line_separator" => {
                o.line_separator = v
                    .clone()
                    .into_string()
                    .map_err(|_| format!("{CALL}: `line_separator` must be a string"))?;
            }
            "error_on_invalid_language" => o.error_on_invalid_language = boolean(key, v)?,
            "always_wrap_line_highlights" => o.always_wrap_line_highlights = boolean(key, v)?,
            "pre_attributes" => o.pre_attributes = attributes(key, v)?,
            "code_attributes" => o.code_attributes = attributes(key, v)?,
            "trim" => o.trim = boolean(key, v)?,
            "languages" => o.languages = strings(key, v)?,
            "template_formats" => {
                o.template_formats = Some(match v.clone().into_string() {
                    Ok(s) => vec![s],
                    Err(_) => strings(key, v)?,
                });
            }
            "init" => {
                return Err(format!(
                    "{CALL}: `init` gets Prism itself to change, which Brrrty can't reproduce"
                ));
            }
            other => {
                let known: Vec<String> = OPTIONS.iter().map(|(r, _)| format!("`{r}`")).collect();
                let hint = OPTIONS
                    .iter()
                    .find(|(_, js)| *js == other)
                    .map(|(r, _)| format!(" (`{other}` is `{r}` here)"))
                    .unwrap_or_default();
                return Err(format!(
                    "{CALL}: Brrrty doesn't support the option `{other}`{hint}; it supports {}",
                    known.join(", ")
                ));
            }
        }
    }
    SyntaxHighlight::new(o)
}

/// Read the options of an `addPlugin(syntaxhighlight, options)` call in the 11ty config, under
/// 11ty's own names (`lineSeparator`, ...). `version` is the installed plugin's, `prism` and
/// `eleventy` what it is installed with.
pub fn syntax_highlight_js(
    options: &Value,
    version: &str,
    prism: Option<&str>,
    eleventy: Option<&str>,
) -> Result<SyntaxHighlight, String> {
    let Value::Object(given) = options else {
        return Err("addPlugin(syntaxhighlight, ...): the options must be an object".into());
    };
    let mut map = Map::new();
    for (k, v) in given.iter() {
        let key = OPTIONS
            .iter()
            .find(|(_, js)| js == k)
            .map_or(k.as_str(), |(rhai, _)| rhai);
        map.insert(key.into(), crate::convert::to_dynamic(v));
    }
    let defaults = Options::for_installed(version, prism, eleventy).ok_or_else(|| {
        format!("addPlugin(syntaxhighlight, ...): Brrrty has no native version of plugin {version}")
    })?;
    read(Some(&map), defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 11ty config's `addPlugin` is checked in Node, which has its own copy of which
    /// options a version reads and which Prism it needs.
    #[test]
    fn the_node_worker_agrees_on_what_each_version_reads_and_needs() {
        let worker = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../brrrty-node/src/worker/config.mjs"
        );
        let source = std::fs::read_to_string(worker).unwrap();
        let line = |start: &str| {
            let found = source.lines().find(|l| l.trim_start().starts_with(start));
            found.unwrap_or_else(|| panic!("no line starts with {start}"))
        };
        let quoted = |text: &str| -> Vec<String> {
            text.split('"')
                .skip(1)
                .step_by(2)
                .map(String::from)
                .collect()
        };
        let keys = quoted(line("const HIGHLIGHT_KEYS"));
        for (version, prism) in [
            ("2.0.3", Some(r"/^1\.(?:23\.0$|29\.|30\.)/")),
            ("3.2.2", Some(r"/^1\.(?:29|30)\./")),
            ("4.2.0", None),
            ("5.0.0", None),
            ("5.0.1", None),
            ("5.0.2", None),
        ] {
            let entry = line(&format!("\"{version}\": {{"));
            let reads = entry.split("reads: ").nth(1).unwrap();
            let reads = reads.split(", lazyDiffPlugin").next().unwrap();
            let mut node = quoted(reads);
            if reads.contains("HIGHLIGHT_KEYS") {
                node.extend(keys.clone());
            }
            node.sort();
            let options = Options::for_version(version).unwrap();
            let mut native: Vec<&str> = options.reads.to_vec();
            native.sort_unstable();
            assert_eq!(node, native, "{version}");
            let node_prism = entry.split("prism: ").nth(1);
            assert_eq!(
                node_prism.map(|p| p.trim_end_matches(" },")),
                prism,
                "{version}"
            );
            assert_eq!(!options.takes_prism("1.27.0"), prism.is_some(), "{version}");
            assert!(options.takes_prism("1.30.0"), "{version}");
        }
    }
}
