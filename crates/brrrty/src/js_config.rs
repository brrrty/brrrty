//! `config.set_js_config("node")`: run the site's 11ty config in its own Node, against a
//! recording `eleventyConfig`, and apply what it recorded where the Rhai config's own
//! settings land. Rhai lines win over the JS config for the same setting.
//!
//! Plugins run against the recorder after the config function returns (11ty's order).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use brrrty_config::DirOptions;
use brrrty_core::{
    ConfigOptions, CustomPermalink, PassthroughEntry, Problem, TransformPage, TransformStage, codes,
};
use brrrty_js::Value;
use brrrty_js::runtime::{Decoded, JsResult, JsRuntime, PathPart};

/// 11ty 3.1.8's config file lookup order (`src/TemplateConfig.js`): `.eleventy.js` first.
pub(crate) const CONFIG_FILES: &[&str] = &[
    ".eleventy.js",
    "eleventy.config.js",
    "eleventy.config.mjs",
    "eleventy.config.cjs",
];

fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(key),
        _ => None,
    }
}

/// The refused parts of what the config recorded under `at`, by their paths inside it.
fn refused_in(d: &Decoded, at: &[&str]) -> Vec<(Vec<PathPart>, String)> {
    d.refused
        .iter()
        .filter_map(|(path, what)| {
            let rest = path.get(at.len()..)?;
            let under = at
                .iter()
                .zip(path)
                .all(|(a, p)| matches!(p, PathPart::Key(k) if k == a));
            under.then(|| (rest.to_vec(), what.clone()))
        })
        .collect()
}

/// What the last `setTemplateFormats` call in the JS config got.
enum SetFormats {
    /// No call, or one with `undefined`: no version can tell them apart.
    Undefined,
    Null,
    /// `false`, `0` or `NaN`.
    Falsy,
    EmptyString,
    /// A list, or a string split into one. Anything else truthy is an empty one.
    List(Vec<String>),
}

/// The template formats before `addTemplateFormats` adds to them, from the last
/// `setTemplateFormats` call and the returned list; `None` is 11ty's defaults. This is the only
/// place that says what an empty or falsy value means (`TemplateConfig.mergeConfig` and
/// `UserConfig.setTemplateFormats` of 1.0.2, 2.0.1 and 3.1.8).
///
/// `returned` only runs when its list counts: one that a call replaces may hold a bad name.
fn base_formats<E>(
    major: u64,
    call: SetFormats,
    returned: impl FnOnce() -> Result<Option<Vec<String>>, E>,
) -> Result<Option<Vec<String>>, E> {
    Ok(match (call, major) {
        (SetFormats::List(list), _) => Some(list),
        (SetFormats::Undefined, _) => returned()?,
        // 1.x merges the value over the returned list, then falls back to the defaults.
        (SetFormats::Null | SetFormats::Falsy, 0 | 1) => None,
        // 2.x takes `null` for no call, and anything else that is no list for an empty one.
        (SetFormats::Null, 2) => returned()?,
        (SetFormats::Falsy, 2) => Some(Vec::new()),
        // Before 3, a string is split first: `""` is a list with one empty name.
        (SetFormats::EmptyString, 0..=2) => Some(Vec::new()),
        // 3 takes every falsy value for no call.
        (SetFormats::Null | SetFormats::Falsy | SetFormats::EmptyString, _) => returned()?,
    })
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

fn problem(message: String, file: Option<&Path>, line: Option<u32>) -> Problem {
    let mut p = Problem::error(codes::CONFIG_ERROR, message);
    if let Some(f) = file {
        p = p.with_path(f);
    }
    if let Some(l) = line {
        p = p.at(l as usize, 1);
    }
    p
}

/// Puts back, however the config's load ends, what a load that was sent back wrote: a build may
/// not follow.
struct ConfigFiles<'a>(&'a Path);

impl Drop for ConfigFiles<'_> {
    fn drop(&mut self) {
        brrrty_js::rerun::put_back(self.0);
    }
}

/// The config 11ty reads: the build script's `--config`, else the first default name.
fn config_file(root: &Path) -> Option<PathBuf> {
    let named = brrrty_config::eleventy_cli::current_config(root)?;
    Some(root.join(named)).filter(|f| f.is_file())
}

type Started = Result<brrrty_node::Waiting, brrrty_node::WorkerError>;

/// The Node that is to load the 11ty config, asked what it is and perhaps started already (see
/// [`Starting::now`]).
pub struct Starting {
    node: Option<brrrty_node::AskedNode>,
    worker: Option<JoinHandle<Option<(PathBuf, Started)>>>,
}

impl Starting {
    /// [`apply`] starts the worker.
    pub fn later() -> Starting {
        let node = brrrty_node::ask_node(std::env::var_os("BRRRTY_NODE").as_deref());
        Starting {
            node: Some(node),
            worker: None,
        }
    }

    /// The worker starts now, beside what is still to be found out for the build. That may end in
    /// no use for it: it runs none of the site's code before [`apply`].
    pub fn now(root: &Path, run_mode: brrrty_node::RunMode) -> Starting {
        brrrty_core::trace::phase("Node being started");
        let mut starting = Starting::later();
        let program = starting.program();
        let root = root.to_path_buf();
        starting.worker = std::thread::Builder::new()
            .name("brrrty-node-start".into())
            .spawn(move || {
                let file = config_file(&root)?;
                let worker =
                    brrrty_node::Worker::start_for_config(&program, &root, run_mode, &file);
                Some((file, worker))
            })
            .ok();
        starting
    }

    fn program(&self) -> PathBuf {
        self.node
            .as_ref()
            .map(|n| n.path().to_path_buf())
            .unwrap_or_default()
    }

    /// The worker that was started early, if it is to load `file`.
    fn worker(&mut self, file: &Path) -> Option<Started> {
        let (of, worker) = self.worker.take()?.join().ok()??;
        if of == file {
            return Some(worker);
        }
        discard(worker);
        None
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        if let Some((_, worker)) = self.worker.take().and_then(|w| w.join().ok()?) {
            discard(worker);
        }
    }
}

/// None of the site's code has run in it.
fn discard(started: Started) {
    if let Ok(worker) = started {
        worker.discard();
    }
}

/// Load the 11ty config in `root` in Node and apply it to `config` and `dir`. `order_check`:
/// whether the build runs the check, unless `watch` had it left out.
pub fn apply(
    root: &Path,
    mut starting: Starting,
    config: &mut ConfigOptions,
    dir: &mut DirOptions,
    run_mode: brrrty_node::RunMode,
    (order_check, watch): (bool, Option<&crate::order_record::Watch>),
    cli_dirs: (Option<String>, Option<String>),
) -> Result<(), Vec<Problem>> {
    let program = starting.program();
    let mut asked = starting.node.take();
    // Whether that is a Node the config can run in: known before any of the site's code runs.
    let mut is_node = || match asked.take().map(brrrty_node::AskedNode::answer) {
        Some(Err(missing)) => Err(vec![Problem::error(
            codes::CONFIG_ERROR,
            format!("the 11ty config can't run: {missing}"),
        )]),
        Some(Ok(info)) => Ok(Some(info)),
        None => Ok(None),
    };
    let Some(file) = config_file(root) else {
        is_node()?;
        config.unported = Some(
            Problem::error(
                codes::CONFIG_TODO,
                "config.set_js_config(\"node\") is on, but there is no 11ty config file to run",
            )
            .with_help(format!(
                "looked for the file package.json's build script names with `--config`, else {}; the parts of the config that `brrrty init` left to Node run nowhere, so every page is refused",
                CONFIG_FILES.join(", ")
            )),
        );
        return Ok(());
    };
    let shown = file.strip_prefix(root).unwrap_or(&file).to_path_buf();
    let mut attempt = 0;
    brrrty_js::rerun::begin(root);
    let _files = ConfigFiles(root);
    let (mut worker, loaded) = loop {
        let started = starting.worker(&file).unwrap_or_else(|| {
            brrrty_core::trace::phase("Node being started");
            brrrty_node::Worker::start_for_config(&program, root, run_mode, &file)
        });
        brrrty_core::trace::phase("Node started");
        match is_node() {
            Err(problems) => {
                discard(started);
                return Err(problems);
            }
            Ok(Some(node)) if watch.is_some_and(|w| w.runs_in(&node)) => {
                discard(started);
                continue;
            }
            Ok(_) => {}
        }
        brrrty_core::trace::phase("Node's version known");
        let check = order_check && !brrrty_js::order_check::skipped(root);
        let worker = started.map_err(|e| {
            vec![problem(
                format!(
                    "Brrrty could not start Node to load {}: {e}",
                    shown.display()
                ),
                None,
                None,
            )]
        })?;
        let mut worker = worker.build(check);
        worker.set_cli_dirs(cli_dirs.0.clone(), cli_dirs.1.clone());
        let loaded = match worker.load_config(&file) {
            JsResult::Ok(d) => d,
            // The config ran as strict code and then did something that can tell
            // that from sloppy, or registered work that must run once (see the worker's
            // `hasBeforeWork`): the folder is now marked, and a new Node walks.
            JsResult::Failed(f) if f.again && attempt == 0 => {
                attempt += 1;
                drop(worker);
                brrrty_js::rerun::again(root);
                continue;
            }
            JsResult::Thrown(e) => {
                return Err(vec![problem(
                    format!("{} threw: {}", shown.display(), e.message),
                    e.file.as_deref().map(|f| f.strip_prefix(root).unwrap_or(f)),
                    e.line,
                )]);
            }
            JsResult::Refused(r) => {
                return Err(vec![problem(
                    format!("{} could not be loaded: {}", shown.display(), r.why),
                    Some(&shown),
                    None,
                )]);
            }
            JsResult::Failed(f) => {
                return Err(vec![problem(
                    format!(
                        "Node stopped while loading {}: {}",
                        shown.display(),
                        f.message
                    ),
                    Some(&shown),
                    None,
                )]);
            }
        };
        break (worker, loaded);
    };
    let v = &loaded.value;
    config.js_config_file = Some(shown.display().to_string());
    config.js_config_functions = function_signature(&loaded);
    let values = get(v, "values");
    let val = |k: &str| values.and_then(|x| get(x, k));

    // Passthrough copy, then ignores: the Rhai config's come after, as its lines run after.
    let mut passthrough: Vec<PassthroughEntry> = Vec::new();
    if let Some(Value::Array(a)) = val("passthroughCopy") {
        for c in a.iter() {
            let Some(from) = text(get(c, "input")) else {
                continue;
            };
            let mut filter = None;
            if let Some(Value::Object(o)) = get(c, "options") {
                if o.keys().any(|k| k != "filter") {
                    config.problems.push(
                        Problem::warning(
                            codes::CONFIG_UNSUPPORTED,
                            format!(
                                "addPassthroughCopy(\"{from}\") options other than `filter` (like `expand`) are not supported by Brrrty yet, so they were ignored"
                            ),
                        )
                        .with_path(shown.clone()),
                    );
                }
                match passthrough_filter(o.get("filter")) {
                    Ok(f) => filter = f,
                    Err(()) => {
                        config.problems.push(
                            Problem::error(
                                codes::PASSTHROUGH_UNSUPPORTED,
                                format!(
                                    "addPassthroughCopy(\"{from}\") has a `filter` that isn't a glob or a list of globs, so Brrrty can't tell which files 11ty copies"
                                ),
                            )
                            .with_path(shown.clone())
                            .with_help("write the filter as globs, like `[\"**/*.jpg\"]`"),
                        );
                        continue;
                    }
                }
            }
            let to = match get(c, "output") {
                Some(Value::String(to)) => Some(to.to_string()),
                Some(Value::Bool(false)) => continue,
                _ => None,
            };
            // 11ty keeps one entry per source path: a later call replaces it.
            let entry = PassthroughEntry { from, to, filter };
            match passthrough.iter_mut().find(|e| e.from == entry.from) {
                Some(same) => *same = entry,
                None => passthrough.push(entry),
            }
        }
    }
    passthrough.append(&mut config.passthrough);
    config.passthrough = passthrough;
    let mut ignores = strings(val("ignores"));
    ignores.retain(|i| !config.ignores.contains(i));
    ignores.append(&mut config.ignores);
    config.ignores = ignores;
    config.walk_node_modules = matches!(val("walkNodeModules"), Some(Value::Bool(true)));

    if let Some(replaced) = val("replacedFilters") {
        for (engine, names) in [
            ("nunjucks", &mut config.replaced_filters.nunjucks),
            ("liquid", &mut config.replaced_filters.liquid),
            ("javascript", &mut config.replaced_filters.javascript),
        ] {
            names.extend(strings(get(replaced, engine)));
        }
    }

    if let Some(Value::Bool(on)) = val("useGitIgnore") {
        // The Rhai config's call comes after, so it wins.
        config.use_gitignore.get_or_insert(*on);
    }

    let bundle_options = val("bundleOptions");
    for name in strings(val("bundles")) {
        if config.js_bundles.iter().any(|b| b.name == name) {
            continue;
        }
        let mut bundle = brrrty_core::JsBundle::new(&name);
        if let Some(o) = bundle_options.and_then(|o| get(o, &name)) {
            let bad = |option: &str, why: &str| {
                vec![problem(
                    format!("addBundle(\"{name}\") option `{option}`: {why}"),
                    Some(&shown),
                    None,
                )]
            };
            // 11ty's `path.join(output, dir)`: `.` parts go, `..` would leave the output folder.
            match get(o, "d") {
                Some(Value::String(d)) => {
                    if d.starts_with('/') {
                        return Err(bad(
                            "toFileDirectory",
                            "a leading slash isn't supported: 11ty prints `//dir/file` URLs for it, so write `dir`",
                        ));
                    }
                    let parts: Vec<&str> = d
                        .split('/')
                        .filter(|p| !p.is_empty() && *p != ".")
                        .collect();
                    if parts.contains(&"..") {
                        return Err(bad(
                            "toFileDirectory",
                            "a folder outside the output folder isn't supported",
                        ));
                    }
                    bundle.directory = parts.join("/");
                }
                None | Some(Value::Undefined) | Some(Value::Null) => {}
                Some(_) => return Err(bad("toFileDirectory", "Brrrty reads a string")),
            }
            match get(o, "e") {
                Some(Value::String(e)) if !e.is_empty() => bundle.extension = Some(e.to_string()),
                None | Some(Value::Undefined) | Some(Value::Null) | Some(Value::Bool(false)) => {}
                Some(Value::String(_)) => {}
                Some(_) => return Err(bad("outputFileExtension", "Brrrty reads a string")),
            }
            match get(o, "h") {
                None | Some(Value::Undefined) => {}
                Some(Value::Bool(b)) => bundle.hoist = *b,
                Some(_) => return Err(bad("hoist", "Brrrty reads true or false")),
            }
            // 11ty: `Boolean(delayed)`, whatever it is.
            bundle.delayed = match get(o, "dl") {
                None | Some(Value::Undefined) | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(Value::String(s)) => !s.is_empty(),
                Some(Value::Number(n)) => *n != 0.0 && !n.is_nan(),
                Some(_) => true,
            };
            match get(o, "s") {
                Some(Value::String(selector)) if !selector.is_empty() => {
                    brrrty_core::plugins::bundle::parse_selector(selector)
                        .map_err(|why| bad("bundleHtmlContentFromSelector", &why))?;
                    bundle.selector = Some(selector.to_string());
                    // 11ty: a selector calls `setDelayed(true)`, over `delayed`.
                    bundle.delayed = true;
                }
                None | Some(Value::Undefined) | Some(Value::Null) | Some(Value::Bool(false)) => {}
                Some(Value::String(_)) => {}
                Some(_) => {
                    return Err(bad(
                        "bundleHtmlContentFromSelector",
                        "Brrrty reads a string",
                    ));
                }
            }
        }
        let flag = |key: &str| {
            bundle_options
                .and_then(|o| get(o, &name))
                .is_some_and(|o| matches!(get(o, key), Some(Value::Bool(true))))
        };
        bundle.v1 = flag("v1");
        bundle.reads = match (flag("unread"), flag("tagUnread")) {
            (false, _) => brrrty_core::BundleReads::All,
            (true, false) => brrrty_core::BundleReads::Tag,
            (true, true) => brrrty_core::BundleReads::Nothing,
        };
        // Read from bundle 1.x's lists, the manager's `transforms` never run.
        if bundle.reads == brrrty_core::BundleReads::All {
            bundle.transform = bundle_transform(v, &name, &shown, config);
        }
        config.js_bundles.push(bundle);
    }
    // After the bundles: where a transform runs depends on whether one is `delayed`.
    add_filters(v, &shown, root, run_mode, config);

    for name in strings(val("nativePlugins")) {
        match name.as_str() {
            "idattribute" => config.id_attribute = true,
            "inputpathtourl" => config.input_path_to_url = true,
            "htmlbase" => {
                config.html_base = Some(if val("htmlBaseEmptyHref").is_some() {
                    brrrty_core::plugins::rss::HtmlBase::Empty
                } else {
                    brrrty_core::plugins::rss::HtmlBase::PathPrefix
                });
            }
            "render" => config.render_plugin = true,
            _ => {}
        }
    }

    if let Some(i) = val("i18n") {
        // `i18n.rs` emulates 11ty 3.1.8, and 2.0.1's different `getLocaleUrlsMap` when the
        // plugin is 11ty 2's.
        let eleventy_2 = matches!(get(i, "eleventy"), Some(Value::Number(n)) if *n == 2.0);
        let get_text = |k: &str| text(get(i, k)).unwrap_or_default();
        config.i18n = Some(brrrty_core::plugins::i18n::Options {
            default_language: get_text("defaultLanguage"),
            url_filter: get_text("url"),
            links_filter: get_text("links"),
            error_mode: get_text("errorMode"),
            eleventy_2,
        });
    }

    // `addPlugin` of a package Brrrty has a native version of, at a version it is byte-identical
    // for (the worker decides): the options are read the way the Rhai call's are.
    // What `brrrty init` ported from this config is already in `config` from the Rhai file; the
    // JS config's own call is the one 11ty reads, so it replaces the Rhai one. Two JS calls of
    // the same package can't both reach here for the highlighter (the second runs as JS) or a
    // feed (11ty refuses it).
    let rhai_feeds = config.feeds.len();
    let mut replaced = vec![false; rhai_feeds];
    let mut js_highlight = false;
    if let Some(Value::Array(a)) = val("nativePackages") {
        for p in a.iter() {
            let name = text(get(p, "name")).unwrap_or_default();
            let opts = get(p, "options").cloned().unwrap_or(Value::Undefined);
            let opts = if matches!(opts, Value::Undefined | Value::Null) {
                Value::Object(Default::default())
            } else {
                opts
            };
            let bad = |why: String| vec![problem(why, Some(&shown), None)];
            match (name.as_str(), text(get(p, "kind")).as_deref()) {
                ("rss", kind) => {
                    use brrrty_core::plugins::rss::RssVersion;
                    let version = text(get(p, "version"))
                        .and_then(|v| RssVersion::from_version(&v))
                        .unwrap_or_default();
                    config.rss_version = version;
                    if kind != Some("feed") {
                        config.rss_filters = true;
                        continue;
                    }
                    let feed = brrrty_config::feed_js(&opts, version).map_err(bad)?;
                    match config
                        .feeds
                        .iter()
                        .position(|f| f.input_path == feed.input_path)
                    {
                        Some(i) if i < rhai_feeds && !replaced[i] => {
                            replaced[i] = true;
                            config.feeds[i] = feed;
                            continue;
                        }
                        Some(_) => {
                            return Err(bad(format!(
                                "Virtual template conflict: you can\u{2019}t add multiple virtual templates that have the same inputPath: {} (11ty's error; give one feed another `inputPath`, or another `metadata.title` or `type`)",
                                feed.input_path
                            )));
                        }
                        None => {}
                    }
                    config.feeds.push(feed);
                }
                ("syntaxhighlight", _) => {
                    if js_highlight {
                        return Err(bad("addPlugin(syntaxhighlight, ...) is called twice; Brrrty takes it once, with all its options".to_string()));
                    }
                    js_highlight = true;
                    let version = text(get(p, "version")).unwrap_or_default();
                    let prism = text(get(p, "prism"));
                    let eleventy = text(get(p, "eleventy"));
                    config.syntax_highlight = Some(
                        brrrty_config::syntax_highlight_js(
                            &opts,
                            &version,
                            prism.as_deref(),
                            eleventy.as_deref(),
                        )
                        .map_err(bad)?,
                    );
                }
                _ => {}
            }
        }
    }
    // The site's own markdown-it is highlighted only by the JS config's `addPlugin`: a
    // highlighter that only the Rhai file set can't reach it.
    if let Some(md) = config.js_markdown.as_mut() {
        md.rhai_highlight_unused = config.syntax_highlight.is_some() && !js_highlight;
    }
    // A package Brrrty's own version doesn't cover (an untested version, an option it doesn't
    // read, a second call) runs as JS: say so.
    if let Some(Value::Array(a)) = val("untestedPlugins") {
        for p in a.iter() {
            let name = text(get(p, "name")).unwrap_or_default();
            let version = text(get(p, "version")).unwrap_or_default();
            let tested = text(get(p, "tested")).unwrap_or_default();
            let option = text(get(p, "option"));
            let filters = text(get(p, "kind")).as_deref() == Some("filters");
            let message = if let Some(prism) = text(get(p, "prism")) {
                format!(
                    "{name} {version} is installed with Prism {prism}, and Brrrty's own version of it highlights as Prism 1.29 and 1.30 do (and 1.23.0 for plugin 2.0.3), so the plugin runs as JavaScript instead"
                )
            } else if let Some(o) = &option {
                format!(
                    "{name}: the option `{o}` is not one Brrrty's own version of the plugin reads, so the plugin runs as JavaScript instead"
                )
            } else if matches!(get(p, "twice"), Some(Value::Bool(true))) {
                format!(
                    "{name} is added more than once, so the later call runs the plugin as JavaScript instead"
                )
            } else {
                format!(
                    "{name} is at version {version}, and Brrrty's own version of it is for {tested}, so the plugin runs as JavaScript instead"
                )
            };
            let mut problem =
                Problem::warning(codes::CONFIG_UNSUPPORTED, message).with_path(shown.clone());
            if !filters {
                problem = problem.with_help("its virtual templates and Markdown highlighter are not supported when it runs as JS, so pages that need them are refused");
            }
            config.problems.push(problem);
        }
    }

    // A Rhai `add_layout_alias` of the same name wins; a later JS call replaces an earlier one.
    if let Some(Value::Object(o)) = val("layoutAliases") {
        for (k, x) in o.iter() {
            if let Some(to) = text(Some(x)) {
                config.layout_aliases.entry(k.clone()).or_insert(to);
            }
        }
    }

    if let Some(Value::Object(o)) = val("globalData") {
        for (k, x) in o.iter() {
            if config.global_data.contains_key(k) {
                continue;
            }
            match brrrty_core::config_global_value(
                k,
                x,
                refused_in(&loaded, &["values", "globalData", k]),
                &shown,
            ) {
                Ok(x) => {
                    config.global_data.insert(k.clone(), x);
                }
                Err((at, what)) => {
                    config.unported.get_or_insert_with(|| {
                        Problem::error(
                            codes::CONFIG_UNSUPPORTED,
                            format!(
                                "addGlobalData gives `{k}`, which changes how every page is built, and its `{at}` is {what}, which can't cross from JavaScript to Brrrty exactly"
                            ),
                        )
                        .with_path(shown.clone())
                        .with_help("give plain values there: objects, arrays, strings, numbers, booleans, null or Dates")
                    });
                }
            }
        }
    }

    if let Some(Value::Array(a)) = val("nunjucksGlobals") {
        for g in a.iter() {
            if let (Some(name), Some(x)) = (text(get(g, "name")), get(g, "value")) {
                config.nunjucks_globals.push((name, x.clone()));
            }
        }
    }

    // Template formats, as in 11ty a `setTemplateFormats` call before a returned list: the Rhai
    // call, the JS call, the Rhai returned list, the JS returned list, else the defaults; plus
    // both sides' additions.
    let fmt_err = |m: String| vec![problem(m, Some(&shown), None)];
    let js_returned = get(v, "returned");
    let compiles = brrrty_js::eleventy_version(root).compiles_custom_permalinks();
    let custom: Vec<brrrty_core::CustomExtension> = match val("extensions") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|e| {
                Some(brrrty_core::CustomExtension {
                    name: text(get(e, "name"))?,
                    output: text(get(e, "output"))?,
                    permalink: match text(get(e, "permalink")).as_deref() {
                        Some("function") => CustomPermalink::Function,
                        Some("unset") if compiles => CustomPermalink::Compile,
                        _ => CustomPermalink::AsWritten,
                    },
                    use_layouts: !matches!(get(e, "useLayouts"), Some(Value::Bool(false))),
                    plain_data: matches!(get(e, "plainData"), Some(Value::Bool(true))),
                    reads_text: matches!(get(e, "readsText"), Some(Value::Bool(true))),
                    writes_virtual: matches!(get(e, "writesVirtual"), Some(Value::Bool(true))),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    config.custom_extensions = custom;
    config.data_extensions = match val("dataExtensions") {
        Some(Value::Array(a)) => a.iter().filter_map(|e| text(Some(e))).collect(),
        _ => Vec::new(),
    };
    config.front_matter_yaml_js = matches!(val("frontMatterYaml"), Some(Value::Bool(true)));
    if let Some(Value::Array(pair)) = val("frontMatterDelimiters")
        && let [Some(open), Some(close)] = [text(pair.first()), text(pair.get(1))]
    {
        config.front_matter_delimiters = brrrty_core::FrontMatterDelimiters {
            open,
            close,
            ..Default::default()
        };
    }
    if let Some(e @ Value::Object(_)) = val("frontMatterExcerpt") {
        config.front_matter_excerpt = Some(brrrty_core::FrontMatterExcerpt {
            separator: text(get(e, "separator")),
            alias: text(get(e, "alias")),
            delimiter: text(get(e, "delimiter")),
            open: text(get(e, "open")),
        });
    }
    config.nunjucks_lex = brrrty_core::LexOptions {
        trim_blocks: matches!(val("nunjucksTrimBlocks"), Some(Value::Bool(true))),
        lstrip_blocks: matches!(val("nunjucksLstripBlocks"), Some(Value::Bool(true))),
    };
    config.nunjucks_autoescape = match val("nunjucksAutoescape") {
        Some(Value::Bool(b)) => Some(*b),
        Some(_) | None => None,
    };
    config.liquid_timezone_offset = match val("liquidTimezoneOffset") {
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    };
    config.date_time_zone = match val("dateTimeZone").map(|v| text(Some(v)).unwrap_or_default()) {
        Some(z) if brrrty_js::tz::Zone::named(&z).is_some() => Some(z),
        Some(z) => {
            return Err(fmt_err(format!(
                "Invalid time zone passed to setDateTimeZone: {z}"
            )));
        }
        None => None,
    };
    let normalize = |what: &str, v: &Value| -> Result<Vec<String>, Vec<Problem>> {
        brrrty_config::normalize_template_formats(what, strings(Some(v))).map_err(fmt_err)
    };
    // What `addTemplate` and `addTemplateFormats` add in Node joins whichever list is the base.
    if let Some(Value::Array(a)) = val("virtualTemplates") {
        for t in a.iter() {
            let mut data = brrrty_core::frontmatter::Data::default();
            if let Some(Value::Object(o)) = get(t, "data") {
                data = (**o).clone();
            }
            config.virtual_templates.push(brrrty_core::VirtualTemplate {
                input_path: text(get(t, "inputPath")).unwrap_or_default(),
                content: text(get(t, "content")).unwrap_or_default(),
                data,
            });
        }
    }
    let mut added = Vec::new();
    if let Some(Value::Array(a)) = val("templateFormatsAdded") {
        for x in a.iter() {
            added.extend(normalize("`addTemplateFormats`", x)?);
        }
    }
    use brrrty_core::FormatsFrom;
    let from = config.template_formats_from;
    let base = if from == FormatsFrom::Call {
        config.template_formats.take()
    } else {
        added.extend(config.added_template_formats.iter().cloned());
        let ported = config.template_formats.take();
        let returned = || match js_returned.and_then(|r| get(r, "templateFormats")) {
            _ if from == FormatsFrom::Returned => Ok(ported),
            Some(f @ Value::Array(_)) => normalize("`templateFormats`", f).map(Some),
            // 11ty takes a falsy returned value for none.
            Some(f @ Value::String(s)) if !s.is_empty() => {
                normalize("`templateFormats`", f).map(Some)
            }
            Some(_) | None => Ok(None),
        };
        let call = match val("templateFormats") {
            None => SetFormats::Undefined,
            Some(c) => match text(get(c, "got")).as_deref() {
                Some("undefined") => SetFormats::Undefined,
                Some("null") => SetFormats::Null,
                Some("falsy") => SetFormats::Falsy,
                Some("list") => match get(c, "list") {
                    Some(Value::String(s)) if s.is_empty() => SetFormats::EmptyString,
                    Some(f) => SetFormats::List(normalize("`setTemplateFormats`", f)?),
                    None => SetFormats::List(Vec::new()),
                },
                _ => SetFormats::List(Vec::new()),
            },
        };
        base_formats(brrrty_js::eleventy_version(root).major(), call, returned)?
    };
    let formats = match base {
        Some(f) => Some(f),
        None if !added.is_empty() => Some(
            ["liquid", "md", "njk", "html", "11ty.js"]
                .map(String::from)
                .to_vec(),
        ),
        None => None,
    }
    .map(|mut f| {
        for a in added {
            if !f.contains(&a) {
                f.push(a);
            }
        }
        f
    });
    // An empty list stays one: 11ty then builds no templates.
    config.template_formats = formats;

    // Template engines from the returned object, unless the Rhai config changed them.
    if config.template_engines == brrrty_core::TemplateEngines::default() {
        for (key, slot) in [("markdownTemplateEngine", 0), ("htmlTemplateEngine", 1)] {
            let Some(e) = js_returned.and_then(|r| get(r, key)) else {
                continue;
            };
            let mut custom: Option<usize> = None;
            let lang = match e {
                Value::Bool(false) => None,
                Value::String(n) => {
                    let language = brrrty_core::TemplateLanguage::from_name(n);
                    if language.is_none() {
                        // An engine the config added with `addExtension` runs the page's source.
                        // 11ty 3 lowercases the name it is given, not the keys. 2.x looks it up
                        // as written, then runs the first entry with that key in any case.
                        let n_lower = n.to_lowercase();
                        let extensions = &config.custom_extensions;
                        let find =
                            |f: &dyn Fn(&str) -> bool| extensions.iter().position(|c| f(&c.name));
                        custom = find(&|name| name == n_lower);
                        let written = find(&|name| name.eq_ignore_ascii_case(n));
                        if brrrty_js::eleventy_version(root).major() < 3
                            && (custom.is_some() || find(&|name| *name == **n).is_some())
                        {
                            custom = written;
                        }
                        if let (None, Some(i)) = (custom, written) {
                            return Err(vec![problem(
                                format!(
                                    "`{key}` is `{n}`, and its `addExtension` key is `{}`: 11ty doesn't find an engine through a key with uppercase letters here (write both in lowercase)",
                                    extensions[i].name
                                ),
                                Some(&shown),
                                None,
                            )]);
                        }
                        if custom.is_none() {
                            return Err(vec![problem(
                                format!(
                                    "`{key}` is `{n}`, which Brrrty doesn't run there (use \"liquid\", \"njk\", \"webc\" or false)"
                                ),
                                Some(&shown),
                                None,
                            )]);
                        }
                    }
                    language
                }
                _ => {
                    return Err(vec![problem(
                        format!("`{key}` should be a template language, like \"njk\", or false"),
                        Some(&shown),
                        None,
                    )]);
                }
            };
            let chosen = match (lang, custom) {
                (Some(l), _) => brrrty_core::FormatEngine::Lang(l),
                (None, Some(i)) => brrrty_core::FormatEngine::Custom(i),
                (None, None) => brrrty_core::FormatEngine::Off,
            };
            if slot == 0 {
                config.template_engines.markdown = chosen;
            } else {
                config.template_engines.html = chosen;
            }
        }
    }
    // An extension the config added wins over Brrrty's own engine of that name, as for a
    // page: eleventy-plugin-webc adds `webc`, which has the site's components.
    if let Some(i) = config
        .custom_extensions
        .iter()
        .position(|c| c.name == "webc")
    {
        let webc = brrrty_core::FormatEngine::Lang(brrrty_core::TemplateLanguage::Webc);
        let engines = &mut config.template_engines;
        for engine in [&mut engines.markdown, &mut engines.html] {
            if *engine == webc {
                *engine = brrrty_core::FormatEngine::Custom(i);
            }
        }
    }
    let mut blocking: Vec<String> = Vec::new();
    // Every other returned key is skipped loudly.
    if let Some(Value::Object(o)) = js_returned {
        for (k, v) in o.iter() {
            // `pathPrefix` changes every URL 11ty writes, so a prefix refuses the pages.
            if k == "pathPrefix" {
                match v {
                    Value::String(s) if s.is_empty() || &**s == "/" => {}
                    // The `url` filter and the HTML `<base>` plugin apply it. What else reads it (
                    // feeds, i18n) is refused with it. 11ty's `inputPathToUrl`
                    // filter and transform return `page.url`, which has no prefix.
                    Value::String(s) => {
                        let users = [
                            (
                                config.rss_filters || !config.feeds.is_empty(),
                                "the RSS plugin",
                            ),
                            (config.i18n.is_some(), "the i18n plugin"),
                        ];
                        for (on, what) in users {
                            if on {
                                blocking.push(format!(
                                    "{}: the returned pathPrefix with {what}, which Brrrty doesn't apply it to yet",
                                    shown.display()
                                ));
                            }
                        }
                        config.path_prefix = Some(s.to_string());
                    }
                    _ => blocking.push(format!(
                        "{}: the returned pathPrefix, which isn't a string",
                        shown.display()
                    )),
                }
            }
            if !matches!(
                k.as_str(),
                "dir"
                    | "templateFormats"
                    | "markdownTemplateEngine"
                    | "htmlTemplateEngine"
                    | "pathPrefix"
            ) {
                let why = if k == "dataTemplateEngine" {
                    "11ty 3 doesn't read it"
                } else {
                    "Brrrty doesn't support it yet"
                };
                config.problems.push(
                    Problem::warning(
                        codes::CONFIG_UNSUPPORTED,
                        format!("the config returns `{k}`, which was skipped: {why}"),
                    )
                    .with_path(shown.clone()),
                );
            }
        }
    }

    // `dir`: the setters, then what the config function returned.
    let rhai = dir.clone();
    for source in [val("dir"), get(v, "returned").and_then(|r| get(r, "dir"))] {
        let Some(source) = source else { continue };
        let theirs = DirOptions {
            input: text(get(source, "input")),
            output: text(get(source, "output")),
            includes: text(get(source, "includes")),
            data: text(get(source, "data")),
            layouts: text(get(source, "layouts")),
        };
        // Rhai wins: only fill what it left unset (the later JS source wins among JS).
        if rhai.input.is_none() && theirs.input.is_some() {
            dir.input = theirs.input;
        }
        if rhai.output.is_none() && theirs.output.is_some() {
            dir.output = theirs.output;
        }
        if rhai.includes.is_none() && theirs.includes.is_some() {
            dir.includes = theirs.includes;
        }
        if rhai.data.is_none() && theirs.data.is_some() {
            dir.data = theirs.data;
        }
        if rhai.layouts.is_none() && theirs.layouts.is_some() {
            dir.layouts = theirs.layouts;
        }
    }
    brrrty_config::normalize_folders(dir)?;
    config.includes = dir.includes.clone();
    config.layouts = dir.layouts.clone();
    config.data_folder = dir.data.clone();

    if let Some(Value::Array(un)) = get(v, "unsupported") {
        for u in un.iter() {
            let method = text(get(u, "method")).unwrap_or_default();
            let at = text(get(u, "at")).unwrap_or_default();
            // What changes the output refuses every page, as `init`'s TODOs do.
            if crate::init::js_blocks(&method) {
                blocking.push(format!("{at}: {}", config_member(&method)));
            }
            let mut p = Problem::warning(
                codes::CONFIG_UNSUPPORTED,
                format!(
                    "{at}: {} is not supported by Brrrty yet, so it was skipped",
                    config_member(&method)
                ),
            )
            .with_help("pages that need it may differ from 11ty's, or refuse");
            let (file, line) = match at.rsplit_once(':') {
                Some((f, l)) => (Some(f.to_string()), l.parse::<usize>().ok()),
                None => (None, None),
            };
            config.js_unsupported.push(brrrty_core::JsUnsupported {
                method: method.trim_end_matches(" = ").to_string(),
                file,
                line,
            });
            if let Some((f, l)) = at.rsplit_once(':') {
                p = p.with_path(PathBuf::from(f));
                if let Ok(l) = l.parse::<usize>() {
                    p = p.at(l, 1);
                }
            }
            config.problems.push(p);
        }
    }
    // Its default base under these is the prefix, not `""`; which of the two plugins 11ty
    // keeps depends on the order they are added.
    if config.html_base == Some(brrrty_core::plugins::rss::HtmlBase::Empty)
        && (config.rss_filters || !config.feeds.is_empty())
    {
        blocking.push(format!(
            "{}: the HTML `<base>` plugin with `baseHref: \"\"` and the RSS plugin, which Brrrty doesn't run together yet",
            shown.display()
        ));
    }
    if !blocking.is_empty() && config.unported.is_none() {
        config.unported = Some(
            Problem::error(
                codes::CONFIG_TODO,
                format!(
                    "the 11ty config uses what Brrrty can't run, and it changes what 11ty writes: {}",
                    blocking.join(", ")
                ),
            )
            .with_help("remove it, or port it by hand; until then every page is refused"),
        );
    }
    // The 11ty config ran: nothing is left unchecked against it.
    config
        .problems
        .retain(|p| p.code != brrrty_core::codes::CONFIG_UNVERIFIED);
    exempt_from_replay(&mut worker, v);
    config.js_started = Some(brrrty_core::StartedJs(std::sync::Arc::new(
        std::sync::Mutex::new(Some(Box::new(worker))),
    )));
    Ok(())
}

/// Tell a worker that loaded the config, for the build's first run or a later one, which of its
/// functions the order check leaves out.
pub(crate) fn exempt_from_replay(worker: &mut brrrty_node::Worker, v: &Value) {
    if let Some(Value::Array(fns)) = get(v, "functions") {
        for f in fns.iter() {
            // `{ brrrtyPure: true }` on a filter: the site's promise (see config.mjs).
            let exempt = match text(get(f, "kind")).as_deref() {
                Some("filter") => matches!(get(f, "brrrtyPure"), Some(Value::Bool(true))),
                // Asked of the build's own library: a replay renders no Markdown.
                Some("highlightedElsewhere") => true,
                _ => false,
            };
            if let (true, Some(Value::Function(h))) = (exempt, get(f, "fn")) {
                worker.skip_replay_of(h.0);
            }
        }
    }
}

/// What `this` is inside a config filter: 11ty's `page` (the template's own) and `eleventy`
/// (src/Engines/Nunjucks.js `wrapFilter` and Liquid.js `wrapFilter` both `augmentObject` them
/// onto `this`).
fn filter_this(eleventy: &Value) -> Value {
    let mut o = indexmap::IndexMap::new();
    if let Some((page, _)) = brrrty_js::functions::own_page() {
        o.insert("page".to_string(), page);
    }
    o.insert("eleventy".to_string(), eleventy.clone());
    Value::Object(std::sync::Arc::new(o))
}

/// The parts of a filter's `this` Brrrty can't give, per engine. Nunjucks's filter `this` is
/// its render `Context`: `ctx` (the template's variables) and `env` (the `Environment`).
/// LiquidJS's is its filter context: `context`, of which Brrrty has `environments`, and `liquid`.
/// `this.ctx` and `this.getVariables()` it does give (see [`brrrty_js::functions::NunjucksThis`]);
/// the worker has stand-ins for `env`, `blocks` and `exported` (`NJK_PARTS` in main.mjs).
const NUNJUCKS_FILTER_THIS: &[(&str, &str)] = &[
    ("lookup", "Nunjucks's variable lookup"),
    ("setVariable", "Nunjucks's variable setter"),
    ("addBlock", "Nunjucks's template blocks"),
    ("getBlock", "Nunjucks's template blocks"),
    ("getSuper", "Nunjucks's template blocks"),
    ("addExport", "Nunjucks's exported names"),
    ("getExported", "Nunjucks's exported names"),
];
/// A shortcode's `this` has no methods.
const NUNJUCKS_SHORTCODE_THIS: &[(&str, &str)] = &[];
const LIQUID_FILTER_THIS: &[(&str, &str)] = &[("liquid", "the LiquidJS engine")];

/// A Liquid shortcode's `this` is `{ ctx, page, eleventy }`. A template whose shortcode names `ctx`
/// renders in Node, which has it; a read from Brrrty's own Liquid is by another way.
const LIQUID_SHORTCODE_THIS: &[(&str, &str)] = &[
    ("context", "LiquidJS's variable scope"),
    ("liquid", "the LiquidJS engine"),
    (
        "ctx",
        "LiquidJS's render context (Brrrty gives it to a shortcode that reads `this.ctx` in its own source)",
    ),
];

/// Turn the recorded filter and shortcode functions into ones that call Node.
fn add_filters(
    v: &Value,
    shown: &Path,
    root: &Path,
    run_mode: brrrty_node::RunMode,
    config: &mut ConfigOptions,
) {
    use brrrty_core::{FilterEngine, JsConfigFilter, JsConfigShortcode, JsLiquidShortcode, JsThis};
    use brrrty_js::functions::{Settle, This, Vars, VarsThis};
    let Some(Value::Array(fns)) = get(v, "functions") else {
        return;
    };
    let version = brrrty_js::eleventy_version(root);
    // LiquidJS awaits what a filter returns; an older one takes a rejection's reason as the value.
    let liquid_filter = if brrrty_js::liquidjs_keeps_rejections(root) {
        Settle::AwaitOrReason
    } else {
        Settle::Await
    };
    let mut eleventy = Value::from_json(&serde_json::json!({
        "version": version.coerced(),
        "generator": version.generator(),
        "env": { "source": "cli", "runMode": run_mode.as_str(), "root": root.display().to_string() },
    }));
    // 11ty 3's `eleventy.directories`, last as 11ty lays it out.
    if version.major() >= 3
        && let (Value::Object(o), Some(dirs)) = (&mut eleventy, get(v, "directories"))
    {
        std::sync::Arc::make_mut(o).insert("directories".to_string(), dirs.clone());
    }
    let mut transforms: Vec<(String, Transform)> = Vec::new();
    let mut posthtml: Vec<(brrrty_core::JsPosthtmlPlugin, Value, Value)> = Vec::new();
    let mut posthtml_runner = None;
    let mut preprocessors: Vec<(String, Vec<String>, Value)> = Vec::new();
    let mut preprocess_runner = None;
    let mut events_runner = None;
    let mut markdown_runner = None;
    let mut highlighted_elsewhere = None;
    let mut njk_runner = None;
    let mut liquid_runner = None;
    let mut date_runner = None;
    let mut content_map_runner = None;
    let mut url_runner = None;
    for f in fns.iter() {
        match text(get(f, "kind")).as_deref() {
            Some("markdownRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    markdown_runner = Some(*h);
                }
                continue;
            }
            Some("highlightedElsewhere") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    highlighted_elsewhere = Some(*h);
                }
                continue;
            }
            Some("njkRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    njk_runner = Some(*h);
                }
                continue;
            }
            Some("liquidRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    liquid_runner = Some(*h);
                }
                continue;
            }
            Some("urlTransformRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    url_runner = Some(*h);
                }
                continue;
            }
            Some("dateParsingRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    date_runner = Some(*h);
                }
                continue;
            }
            Some("contentMapRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    content_map_runner = Some(*h);
                }
                continue;
            }
            // The highlighter Brrrty runs itself adds its function where the plugin ran.
            Some("nativeHighlight") => {
                if let Some(name) = text(get(f, "name")) {
                    config.js_this.push((name, JsThis::Highlight));
                }
                continue;
            }
            Some("bundleThis") => {
                if let Some(name) = text(get(f, "name")) {
                    config.js_this.push((name, JsThis::Bundle));
                }
                continue;
            }
            Some("eventRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    events_runner = Some(*h);
                }
                continue;
            }
            Some("preprocessor") => {
                if let (Some(name), Some(Value::Function(h))) = (text(get(f, "name")), get(f, "fn"))
                {
                    let extensions = match get(f, "extensions") {
                        Some(Value::Array(a)) => a.iter().filter_map(|e| text(Some(e))).collect(),
                        _ => Vec::new(),
                    };
                    let entry = (name.clone(), extensions, Value::Function(*h));
                    // 11ty keeps preprocessors in an object: a name added again replaces
                    // the function and keeps its place.
                    match preprocessors.iter_mut().find(|(n, _, _)| *n == name) {
                        Some(slot) => *slot = entry,
                        None => preprocessors.push(entry),
                    }
                }
                continue;
            }
            Some("preprocessorRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    preprocess_runner = Some(*h);
                }
                continue;
            }
            Some("posthtml") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    let number = |k: &str| match get(f, k) {
                        Some(Value::Number(n)) => *n,
                        _ => 0.0,
                    };
                    let extensions = text(get(f, "extensions"))
                        .unwrap_or_default()
                        .split(',')
                        .map(str::to_string)
                        .collect();
                    posthtml.push((
                        brrrty_core::JsPosthtmlPlugin {
                            extensions,
                            priority: number("priority"),
                            seq: number("seq") as u64,
                        },
                        Value::Function(*h),
                        get(f, "options").cloned().unwrap_or(Value::Undefined),
                    ));
                }
                continue;
            }
            Some("collection") => {
                if let (Some(name), Some(Value::Function(h))) = (text(get(f, "name")), get(f, "fn"))
                {
                    if name.is_empty() || (name.starts_with('[') && name.ends_with(']')) {
                        config.problems.push(
                            Problem::error(
                                codes::CONFIG_INVALID,
                                format!(
                                    "addCollection(\"{name}\", ...): 11ty never reads this name as a collection; pick another name"
                                ),
                            )
                            .with_path(shown.to_path_buf()),
                        );
                    } else {
                        config.collections.push(brrrty_core::ConfigCollection {
                            name: name.clone(),
                            run: js_collection(
                                *h,
                                &name,
                                shown,
                                (get(f, "mayWrite") != Some(&Value::Bool(false)))
                                    .then(|| config.js_stopped.clone()),
                            ),
                            holds_list: get(f, "givesList") != Some(&Value::Bool(true)),
                        });
                    }
                }
                continue;
            }
            Some("posthtmlRunner") => {
                if let Some(Value::Function(h)) = get(f, "fn") {
                    posthtml_runner = Some(*h);
                }
                continue;
            }
            _ => {}
        }
        if text(get(f, "kind")).as_deref() == Some("transform") {
            if let (Some(name), Some(Value::Function(h))) = (text(get(f, "name")), get(f, "fn")) {
                let stats =
                    std::sync::Arc::new(brrrty_core::JsFunctionStats::new("transform", &name));
                config.js_functions.push(stats.clone());
                let mut t = Transform {
                    h: *h,
                    name: name.clone(),
                    stats,
                    queued: matches!(get(f, "afterDelayedBundles"), Some(Value::Bool(true))),
                };
                // 11ty keeps transforms in an object: a name added again replaces the
                // function and keeps its place.
                match transforms.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => {
                        t.queued = slot.1.queued;
                        slot.1 = t;
                    }
                    None => transforms.push((name, t)),
                }
            }
            continue;
        }
        // `Some(paired)` for a shortcode, `None` for a filter.
        let (what, shortcode, kind) = match text(get(f, "kind")).as_deref() {
            Some("filter") => ("filter", None, "filter"),
            Some("shortcode") => ("shortcode", Some(false), "shortcode"),
            Some("pairedShortcode") => ("shortcode", Some(true), "pairedShortcode"),
            _ => continue,
        };
        let (Some(name), Some(Value::Function(h))) = (text(get(f, "name")), get(f, "fn")) else {
            continue;
        };
        // Whether another function of its name is that engine's (`filterWinners` in `config.mjs`).
        let lost_in = strings(get(f, "lost"));
        let lost = |engine: &str| lost_in.iter().any(|e| e == engine);
        let engine = match text(get(f, "engine")).as_deref() {
            Some("all") => FilterEngine::All,
            Some("nunjucks") => FilterEngine::Nunjucks,
            Some("liquid") => FilterEngine::Liquid,
            // `addJavaScriptFilter` and the like: for JavaScript templates only.
            Some("javascript") => {
                if !lost("javascript") {
                    config.js_this.push((name, JsThis::Node(h.0)));
                }
                continue;
            }
            _ => continue,
        };
        if engine == FilterEngine::All && !lost("javascript") {
            config.js_this.push((name.clone(), JsThis::Node(h.0)));
        }
        let is_async = matches!(get(f, "async"), Some(Value::Bool(true)));
        let takes_callback = matches!(get(f, "callback"), Some(Value::Bool(true)));
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new(kind, &name));
        config.js_functions.push(stats.clone());
        // `Some(kind)` where `this` may carry the template's variables.
        let make = |settle: Settle,
                    guard: &'static [(&'static str, &'static str)],
                    vars_this: Option<VarsThis>|
         -> brrrty_liquid::ShortcodeFn {
            let (h, n, eleventy, shown, what, stats) = (
                *h,
                name.clone(),
                eleventy.clone(),
                shown.display().to_string(),
                what,
                stats.clone(),
            );
            // Whether this function has been seen to read `this.ctx`.
            let reads_ctx = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            std::sync::Arc::new(move |all: &[Value], fctx| {
                let Some(caller) = brrrty_js::functions::installed() else {
                    return Err(format!(
                        "{}the {what} `{n}` (from {shown}) can't run: Node isn't running",
                        brrrty_js::REFUSAL_PREFIX
                    ));
                };
                let this = filter_this(&eleventy);
                let started = std::time::Instant::now();
                let safe_args = fctx.safe.clone();
                let seals = brrrty_js::functions::seals_maps(&n, all);
                let _calling =
                    brrrty_js::functions::CallingGuard::enter(format!("the {what} `{n}`"));
                let result = match vars_this {
                    Some(kind) => {
                        let call = |vars: Vars<'_>| {
                            brrrty_js::functions::with_safe_args(safe_args.clone(), || {
                                brrrty_js::functions::with_sealed_maps(seals, || {
                                    caller.call(
                                        h,
                                        This::Nunjucks(&brrrty_js::functions::NunjucksThis {
                                            base: &this,
                                            guard,
                                            vars,
                                            kind,
                                        }),
                                        all,
                                        settle,
                                    )
                                })
                            })
                        };
                        // Most functions never read `this.ctx`: send the variables only to
                        // one that did. The first read answers `NEEDS_CTX`; call again with
                        // them, and from then on send them up front.
                        match &fctx.vars {
                            None => call(Vars::Unavailable),
                            Some(vars) if reads_ctx.load(std::sync::atomic::Ordering::Relaxed) => {
                                call(Vars::Sent(&vars.build()))
                            }
                            Some(vars) => match call(Vars::NotSent) {
                                Err(why) if why.contains(brrrty_js::functions::NEEDS_CTX) => {
                                    reads_ctx.store(true, std::sync::atomic::Ordering::Relaxed);
                                    call(Vars::Sent(&vars.build()))
                                }
                                other => other,
                            },
                        }
                    }
                    None => brrrty_js::functions::with_sealed_maps(seals, || {
                        caller.call(h, This::Guarded(&this, guard), all, settle)
                    }),
                };
                stats.record(started.elapsed());
                let safe = brrrty_js::functions::take_safe_result();
                // Only Nunjucks keeps a `SafeString` safe; Liquid writes its text.
                if safe && vars_this.is_some_and(|k| k != VarsThis::LiquidFilter) {
                    fctx.returns_safe();
                }
                result.map_err(|why| {
                    format!(
                        "{}the {what} `{n}` (from {shown}) failed: {why}",
                        brrrty_js::REFUSAL_PREFIX
                    )
                })
            })
        };
        // Liquid awaits a returned promise; Nunjucks takes what the function returns, unless
        // it was added as async.
        let njk = if is_async {
            Settle::Await
        } else {
            Settle::AsIs
        };
        // A filter's input is the first of the arguments the function gets.
        let as_filter = |run: brrrty_liquid::ShortcodeFn| -> brrrty_liquid::ArgsFilterFn {
            std::sync::Arc::new(move |input, args, ctx| {
                let mut all = Vec::with_capacity(args.len() + 1);
                all.push(input.clone());
                all.extend_from_slice(args);
                run(&all, ctx)
            })
        };
        if engine != FilterEngine::Liquid && !lost("nunjucks") {
            let run = make(
                njk,
                if shortcode.is_some() {
                    NUNJUCKS_SHORTCODE_THIS
                } else {
                    NUNJUCKS_FILTER_THIS
                },
                Some(if shortcode.is_some() {
                    VarsThis::NunjucksShortcode
                } else {
                    VarsThis::NunjucksFilter
                }),
            );
            match shortcode {
                // Nunjucks calls a shortcode as a filter of its input and arguments.
                Some(paired) => config.js_shortcodes.push(JsConfigShortcode {
                    name: name.clone(),
                    paired,
                    engine: FilterEngine::Nunjucks,
                    run: as_filter(run),
                    is_async,
                }),
                None => config.js_filters.push(JsConfigFilter {
                    name: name.clone(),
                    engine: FilterEngine::Nunjucks,
                    run: as_filter(run),
                    is_async,
                    takes_callback,
                }),
            }
        }
        if engine != FilterEngine::Nunjucks && !lost("liquid") {
            let run = make(
                if shortcode.is_some() {
                    Settle::Await
                } else {
                    liquid_filter
                },
                if shortcode.is_some() {
                    LIQUID_SHORTCODE_THIS
                } else {
                    LIQUID_FILTER_THIS
                },
                shortcode.is_none().then_some(VarsThis::LiquidFilter),
            );
            match shortcode {
                Some(paired) => {
                    config
                        .js_liquid_shortcodes
                        .push(JsLiquidShortcode { name, paired, run })
                }
                None => config.js_filters.push(JsConfigFilter {
                    name,
                    engine: FilterEngine::Liquid,
                    run: as_filter(run),
                    is_async: false,
                    takes_callback: false,
                }),
            }
        }
    }
    // An object's integer-like keys come first, ascending, then the rest as added.
    let index = |n: &str| {
        n.parse::<u32>()
            .ok()
            .filter(|i| i.to_string() == n && *i != u32::MAX)
    };
    if let Some(runner) = posthtml_runner.filter(|_| !posthtml.is_empty()) {
        let id_attribute_seq = match get(v, "values").and_then(|x| get(x, "nativeOrder")) {
            Some(Value::Array(order)) => order
                .iter()
                .find(|o| text(get(o, "name")).as_deref() == Some("idattribute"))
                .and_then(|o| match get(o, "seq") {
                    Some(Value::Number(n)) => Some(*n as u64),
                    _ => None,
                }),
            _ => None,
        };
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new("posthtml", "posthtml"));
        config.js_functions.push(stats.clone());
        let run = posthtml_run(runner, shown, posthtml.clone(), stats);
        config.js_posthtml = Some(brrrty_core::JsPosthtml {
            plugins: posthtml.into_iter().map(|(p, _, _)| p).collect(),
            id_attribute_seq,
            run,
        });
    }
    if let (Some(runner), Some(elsewhere)) = (markdown_runner, highlighted_elsewhere) {
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new("markdown", "markdown"));
        config.js_functions.push(stats.clone());
        config.js_markdown = Some(brrrty_core::JsMarkdown {
            run: markdown_run(runner, shown, stats),
            highlighted_elsewhere: std::sync::Arc::new(move || {
                use brrrty_js::functions::{Settle, This};
                let caller = brrrty_js::functions::installed().ok_or("Node isn't running")?;
                let this = This::Value(&Value::Undefined);
                Ok(caller.call(elsewhere, this, &[], Settle::Await)? != Value::Bool(false))
            }),
            library: runner,
            rhai_highlight_unused: false,
        });
    }
    if let Some(runner) = njk_runner {
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new("nunjucks", "nunjucks"));
        config.js_functions.push(stats.clone());
        config.js_njk = Some(brrrty_core::JsNjk {
            run: njk_run(runner, shown, stats),
        });
    }
    if let Some(runner) = liquid_runner {
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new(
            "Liquid tags",
            "Liquid tags",
        ));
        config.js_functions.push(stats.clone());
        config.js_liquid = Some(brrrty_core::JsLiquid {
            tags: strings(get(v, "values").and_then(|x| get(x, "liquidTags"))),
            run: liquid_run(runner, stats),
        });
    }
    if let Some(runner) = preprocess_runner.filter(|_| !preprocessors.is_empty()) {
        preprocessors.sort_by_key(|(n, _, _)| index(n).map_or((1, 0), |i| (0, i)));
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new(
            "preprocessor",
            "preprocessors",
        ));
        config.js_functions.push(stats.clone());
        let entries = preprocessors
            .iter()
            .map(|(n, e, _)| (n.clone(), e.clone()))
            .collect();
        let fns = preprocessors.into_iter().map(|(n, _, f)| (n, f)).collect();
        let run = preprocess_run(runner, shown, fns, stats);
        config.js_preprocessors = Some(brrrty_core::JsPreprocessors { entries, run });
    }
    if let Some(runner) = url_runner {
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new(
            "URL transform",
            "URL transforms",
        ));
        config.js_functions.push(stats.clone());
        config.js_url_transforms = Some(brrrty_core::JsUrlTransforms {
            run: url_transform_run(runner, shown, stats),
        });
    }
    if let Some(runner) = date_runner {
        let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new(
            "date parsing",
            "date parsing",
        ));
        config.js_functions.push(stats.clone());
        config.js_date_parsing = Some(brrrty_core::JsDateParsing {
            run: date_parsing_run(runner, shown, stats),
        });
    }
    if let Some(runner) = events_runner {
        config.js_events = Some(brrrty_core::JsEvents {
            run: events_run(runner, shown, run_mode),
        });
    }
    if let Some(runner) = content_map_runner {
        config.js_content_map = Some(brrrty_core::JsContentMap {
            run: content_map_run(runner, shown),
        });
    }
    if let Some(&Value::Function(runner)) = get(v, "lateEvents") {
        config.js_late_events = Some(brrrty_core::JsLateEvents {
            added: late_events_added(runner),
            events: brrrty_core::JsEvents {
                run: events_run(runner, shown, run_mode),
            },
        });
    }
    transforms.sort_by_key(|(n, _)| index(n).map_or((1, 0), |i| (0, i)));
    // The integer-named ones run before Brrrty's own passes, each with a check of its own; the
    // rest follow one another, so a page's run goes to Node together. A `delayed` bundle's swap
    // is the one thing between them: without one, they are all one run.
    let (early, rest): (Vec<_>, Vec<_>) = transforms
        .into_iter()
        .partition(|(n, _)| index(n).is_some());
    let delayed = config.js_bundles.iter().any(|b| b.delayed);
    let (plugins, own): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .map(|(_, t)| t)
        .partition(|t| delayed && t.queued);
    let early = early
        .into_iter()
        .map(|(_, t)| (TransformStage::First, vec![t]));
    let rest = [
        (TransformStage::Config, own),
        (TransformStage::Plugin, plugins),
    ];
    config.js_transforms.extend(
        early
            .chain(rest.into_iter().filter(|(_, run)| !run.is_empty()))
            .map(|(stage, run)| chain(run, stage, shown)),
    );
}

/// The `transforms` of the bundle `name`, if the config gave any, called as 11ty's
/// `CodeManager.runTransforms` does.
fn bundle_transform(
    v: &Value,
    name: &str,
    shown: &Path,
    config: &mut ConfigOptions,
) -> Option<brrrty_core::BundleTransform> {
    use brrrty_js::functions::{Settle, This};
    let Some(Value::Array(fns)) = get(v, "functions") else {
        return None;
    };
    let h = fns.iter().find_map(|f| {
        if text(get(f, "kind")).as_deref() != Some("bundleTransform")
            || text(get(f, "name")).as_deref() != Some(name)
        {
            return None;
        }
        if let Some(Value::Function(h)) = get(f, "fn") {
            Some(*h)
        } else {
            None
        }
    })?;
    let stats = std::sync::Arc::new(brrrty_core::JsFunctionStats::new("bundle transform", name));
    config.js_functions.push(stats.clone());
    let (name, shown) = (name.to_string(), shown.display().to_string());
    Some(brrrty_core::BundleTransform(std::sync::Arc::new(
        move |code: &str, page: &Value, buckets: Value| {
            let failed = |why: &str| {
                format!(
                    "the `{name}` bundle's `transforms` (from {shown}) failed: {}",
                    why.trim_start_matches(brrrty_js::REFUSAL_PREFIX)
                )
            };
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err(failed("Node isn't running"));
            };
            let mut this = indexmap::IndexMap::new();
            this.insert("page".to_string(), page.clone());
            this.insert("type".to_string(), Value::String(name.as_str().into()));
            this.insert("buckets".to_string(), buckets);
            let this = Value::Object(std::sync::Arc::new(this));
            let started = std::time::Instant::now();
            let called = caller.call(
                h,
                This::Value(&this),
                &[Value::String(code.into())],
                Settle::Await,
            );
            stats.record(started.elapsed());
            called.and_then(bundle_code).map_err(|why| failed(&why))
        },
    )))
}

/// The reply of the worker's `bundleTransforms`: `[string, bytes, whether it is a Buffer]` for
/// bytes, with a character for each byte, `[list]` for a list, and any other value as it is.
fn bundle_code(reply: Value) -> Result<brrrty_core::BundleCode, String> {
    use brrrty_core::BundleCode;
    let Value::Array(list) = &reply else {
        return Ok(BundleCode::Value(reply));
    };
    match list.as_slice() {
        [value] => Ok(BundleCode::Value(value.clone())),
        [
            Value::String(string),
            Value::String(bytes),
            Value::Bool(buffer),
        ] => Ok(BundleCode::Bytes {
            string: string.to_string(),
            bytes: bytes
                .chars()
                .map(|c| u8::try_from(u32::from(c)))
                .collect::<Result<_, _>>()
                .map_err(|_| "its bytes didn't arrive whole".to_string())?,
            buffer: *buffer,
        }),
        // value-wildcard-ok: the worker makes no other list, whatever is in it.
        _ => Err("its result didn't arrive whole".to_string()),
    }
}

/// A collection a JS config added: the function runs in Node over the items
/// of the pages added so far (see `addCollection` in the worker's config). `stopped` when it may
/// write onto them.
fn js_collection(
    h: brrrty_js::FnHandle,
    name: &str,
    shown: &Path,
    stopped: Option<std::sync::Arc<brrrty_core::StoppedCallbacks>>,
) -> brrrty_core::CollectionFn {
    use brrrty_core::{CollectionError, CollectionFailure, codes};
    use brrrty_js::functions::{
        Settle, This, note_lost_writes, take_changed_lists, take_lost_writes,
    };
    let (name, shown) = (name.to_string(), shown.to_path_buf());
    let of = name.clone();
    /// Which call of the callback this is.
    enum Call {
        /// The one 11ty makes.
        First,
        /// In each of these orders the pages may have been added in.
        Trial(Vec<Vec<usize>>),
        /// The same, where 11ty may make the collection when it has other pages.
        TrialOfSome(Vec<Vec<usize>>),
        /// Only for what it writes: its result is always a failure.
        Writes,
    }
    type CallOf<'a> = dyn Fn(
            &brrrty_core::CollectionInput,
            Call,
        ) -> Result<brrrty_core::CollectionOutput, CollectionFailure>
        + 'a;
    #[allow(clippy::result_large_err)]
    let call = move |input: &brrrty_core::CollectionInput, kind: Call| {
        let failed = |why: String| {
            CollectionFailure::Failed(
                Problem::error(
                    codes::CONFIG_ERROR,
                    format!("collection `{name}` failed: {why}"),
                )
                .with_path(shown.clone())
                .with_help("pages that read this collection were not written"),
            )
        };
        let Some(caller) = brrrty_js::functions::installed() else {
            return Err(failed("Node isn't running".to_string()));
        };
        let list = |it: Vec<Value>| Value::Array(std::sync::Arc::new(it));
        let items = list(input.pages.iter().map(|p| p.item.clone()).collect());
        let sorted = list(
            input
                .sorted
                .iter()
                .map(|&i| Value::Number(i as f64))
                .collect(),
        );
        let by_date = list(
            input
                .by_date
                .iter()
                .map(|&i| Value::Number(i as f64))
                .collect(),
        );
        let tags = list(
            input
                .pages
                .iter()
                .map(|p| {
                    list(
                        p.tags
                            .iter()
                            .map(|t| Value::String(t.as_str().into()))
                            .collect(),
                    )
                })
                .collect(),
        );
        let unordered = input
            .unordered
            .as_ref()
            .map_or(Value::Undefined, |w| Value::String(w.as_str().into()));
        // A page Brrrty can't date might belong in the result, and where it goes is unknowable:
        // the callback's own reads decide (the worker throws when one would return such a page).
        let undated_paths = list(
            input
                .undated
                .iter()
                .map(|u| Value::String(u.input_path.as_str().into()))
                .collect(),
        );
        let undated_tags = list(
            input
                .undated
                .iter()
                .map(|u| {
                    list(
                        u.tags
                            .iter()
                            .map(|t| Value::String(t.as_str().into()))
                            .collect(),
                    )
                })
                .collect(),
        );
        let changed = |c: &brrrty_core::Changed| {
            let pages = c.pages.iter().map(|&i| Value::Number(i as f64)).collect();
            list(vec![list(pages), Value::String(c.why.as_str().into())])
        };
        // The orders to try the callback in, when this is a trial.
        let (orders, trial) = match kind {
            Call::First => (Value::Undefined, Value::Bool(false)),
            Call::Trial(ref orders) | Call::TrialOfSome(ref orders) => {
                let numbers =
                    |o: &Vec<usize>| list(o.iter().map(|&i| Value::Number(i as f64)).collect());
                let orders = list(orders.iter().map(numbers).collect());
                let of_some = matches!(kind, Call::TrialOfSome(_));
                let trial = if of_some {
                    Value::String("some".into())
                } else {
                    Value::Bool(true)
                };
                (orders, trial)
            }
            Call::Writes => (Value::Undefined, Value::String("writes".into())),
        };
        let this = Value::Undefined;
        caller
            .call(
                h,
                This::Value(&this),
                &[
                    orders,
                    items,
                    sorted,
                    tags,
                    unordered,
                    by_date,
                    Value::Bool(input.tied_dates),
                    trial,
                    undated_paths,
                    undated_tags,
                    changed(&input.lost_order.dates),
                    changed(&input.lost_order.tags),
                ],
                Settle::Await,
            )
            .map(collection_output)
            .map_err(|why| {
                // Where the callback stands in the config may follow the number.
                if let Some((_, rest)) = why.split_once("brrrty-undated:")
                    && let digits = rest.split(|c: char| !c.is_ascii_digit()).next()
                    && let Some(at) = digits.and_then(|d| d.parse::<usize>().ok())
                    && let Some(page) = input.undated.get(at)
                {
                    return CollectionFailure::Undated(page.input_path.clone());
                }
                let why = why
                    .trim_start_matches(brrrty_js::REFUSAL_PREFIX)
                    .replace(
                        "a function from JavaScript data threw",
                        "the callback threw",
                    )
                    .replace("; 11ty stops the whole build here", "");
                failed(why)
            })
    };
    // 11ty calls the callback once, and one that keeps state (a memo, a counter) may answer
    // another call differently, so the first call is the real one: it is refused only when the
    // callback asks for the order 11ty added the pages in and that is unknown. A result that is
    // the same whichever pages come first and last (a total sort) doesn't depend on it, so then the
    // callback is tried in those orders, and the refusal kept for a result that differs (ties, no
    // sort). The trial is a render of its own in the replay check: what it finds the first call
    // left isn't 11ty's.
    #[allow(clippy::result_large_err)]
    let attempt = |call: &CallOf<'_>,
                   input: &brrrty_core::CollectionInput,
                   was_stopped: &mut bool,
                   follows: &mut bool,
                   ran_whole: &mut bool| {
        let only_the_list = |refused: Result<_, CollectionFailure>, lists| match refused {
            Err(CollectionFailure::Failed(p)) => Err(CollectionFailure::OnlyTheList(p, lists)),
            other => other,
        };
        let first = call(input, Call::First);
        let asked_order = match (&first, &input.unordered) {
            (Err(CollectionFailure::Failed(p)), Some(why)) => p.message.contains(why.as_str()),
            _ => false,
        };
        // By what Brrrty couldn't give it: the order, or a page it has no place for.
        let asked_changed = match &first {
            Err(CollectionFailure::Failed(p)) => [&input.lost_order.dates, &input.lost_order.tags]
                .iter()
                .any(|c| !c.why.is_empty() && p.message.contains(&c.why)),
            _ => false,
        };
        *was_stopped =
            asked_order || asked_changed || matches!(first, Err(CollectionFailure::Undated(_)));
        if !asked_order {
            return first;
        }
        let first_wrote = take_lost_writes();
        let wrote_first = !first_wrote.is_empty();
        note_lost_writes(first_wrote);
        // A trial lets `getAll()` through but keeps `getSortedByDate`'s refusal on tied dates
        // (the worker does that), so only the callback's own result decides.
        let _own = brrrty_js::functions::UnitGuard::enter("");
        let Some(orders) = input.other_orders() else {
            // 11ty may make it when it has other pages. Then only a result that is the same without
            // them will do: of a list that isn't, no page could be tried in every order.
            let Some(orders) = input.orders_of_some().filter(|_| !wrote_first) else {
                return first;
            };
            return match call(input, Call::TrialOfSome(orders)) {
                Ok(tried) if is_plain(&tried) => {
                    *ran_whole = true;
                    Ok(brrrty_core::CollectionOutput {
                        tried: true,
                        ..tried
                    })
                }
                // It ran to its end each time, with nothing written.
                Err(CollectionFailure::Failed(p)) if p.message.contains(FOLLOWS_ORDER) => {
                    *follows = true;
                    *ran_whole = true;
                    first
                }
                _ => first,
            };
        };
        match call(input, Call::Trial(orders)) {
            // It also writes onto its items, which no order it can be tried in makes safe: that
            // is what to change, and the text says how.
            Err(CollectionFailure::Failed(p))
                if p.message.contains("onto the pages it is given") =>
            {
                Err(CollectionFailure::Failed(p))
            }
            // The callback works in every order and does nothing but return a list that follows
            // it (the worker's `inEveryOrder` proves that): the build tells whether that can show.
            Err(CollectionFailure::Failed(p)) if p.message.contains("brrrty-only-the-result") => {
                only_the_list(first, None)
            }
            Ok(tried) => match lists_in_orders(&tried.value) {
                // Where the orders may miss one a page could show, those are made up that miss none.
                // That takes a list that has the same pages in every order; else no page is tried.
                Some((lists, same_pages)) => {
                    let pages = lists.lists.iter().flatten().copied().collect();
                    let lists = if !lists.by_order.is_empty() && input.orders_cover(&pages) {
                        Some(lists)
                    } else if same_pages {
                        lists
                            .lists
                            .first()
                            .and_then(|l| brrrty_core::ListInOrders::any(l))
                    } else {
                        None
                    };
                    only_the_list(first, lists)
                }
                // The first call is 11ty's, and what it wrote is lost.
                None if wrote_first => first,
                None => {
                    *ran_whole = is_plain(&tried);
                    Ok(brrrty_core::CollectionOutput {
                        tried: true,
                        ..tried
                    })
                }
            },
            Err(_) => first,
        }
    };
    #[allow(clippy::result_large_err)]
    let run = move |input: &brrrty_core::CollectionInput| {
        let _collection =
            brrrty_js::functions::MomentGuard::enter(brrrty_js::functions::Moment::Collection);
        // What an earlier collection wrote is in its own result.
        take_lost_writes();
        take_changed_lists();
        if let Some(orders) = input.again() {
            let _own = brrrty_js::functions::UnitGuard::enter("");
            let result = call(input, Call::TrialOfSome(orders));
            let lost = take_lost_writes();
            let changed_lists = take_changed_lists();
            let why = match result {
                Ok(tried) if is_plain(&tried) && lost.is_empty() && changed_lists.is_empty() => {
                    return Ok(tried);
                }
                Ok(_) => CollectionFailure::Failed(Problem::error(
                    codes::CONFIG_ERROR,
                    format!("collection `{of}` failed: its result follows the order"),
                )),
                Err(why) => why,
            };
            return Err(CollectionError {
                why,
                lost,
                changed_lists,
            });
        }
        if let Some(s) = stopped.as_ref().filter(|s| s.learns(&of)) {
            // In the place of the call 11ty makes, so it finds what 11ty's does. No page is made of
            // this pass.
            let result = call(input, Call::Writes);
            let lost = take_lost_writes();
            let changed_lists = take_changed_lists();
            s.learned(&of, &lost, &changed_lists);
            return result.map_err(|why| CollectionError {
                why,
                lost,
                changed_lists,
            });
        }
        let (mut was_stopped, mut follows, mut ran_whole) = (false, false, false);
        let mut result = attempt(&call, input, &mut was_stopped, &mut follows, &mut ran_whole);
        if let Ok(out) = &result
            && get(&out.value, "brrrty:by-url").is_some()
        {
            result = map_by_url(&of, input).ok_or_else(|| {
                let every: Vec<usize> = (0..input.pages.len()).collect();
                note_lost_writes(set_by_url(input, &every));
                CollectionFailure::Failed(Problem::error(
                    codes::CONFIG_ERROR,
                    format!(
                        "collection `{of}` failed: it makes the first page 11ty adds a map of the others, and which pages there are by then isn't known"
                    ),
                ))
            });
        }
        // The one place a failure gets what the calls behind it wrote, the trial's too.
        let mut lost = take_lost_writes();
        // A result that is taken carries the new order of each list itself.
        let mut changed_lists = take_changed_lists();
        if let Some(s) = &stopped {
            if follows {
                s.refused_its_order(&of);
            }
            if ran_whole && lost.is_empty() && changed_lists.is_empty() {
                s.wrote_nothing(&of);
            }
        }
        // The callback didn't get to all it writes, and 11ty runs all of it. After one that was
        // stopped, any failure may be for a key that one didn't set.
        if let Some(s) = stopped
            .as_ref()
            .filter(|s| result.is_err() && (was_stopped || s.any()))
        {
            lost.extend(s.stopped(&of, input.pages.len(), !was_stopped));
            changed_lists.extend(s.changed_lists(&of));
        }
        result.map_err(|why| CollectionError {
            why: match why {
                // A call that lost writes did more than list pages.
                CollectionFailure::OnlyTheList(p, _)
                    if !lost.is_empty() || !changed_lists.is_empty() =>
                {
                    CollectionFailure::Failed(p)
                }
                why => why,
            },
            lost,
            changed_lists,
        })
    };
    std::sync::Arc::new(run)
}

/// What the worker's `inEveryOrder` says of a result that isn't the same in all of them.
const FOLLOWS_ORDER: &str = "the result follows the order the pages were added in";

/// Whether a trial gave one result for all its orders, and its callback did nothing else.
fn is_plain(tried: &brrrty_core::CollectionOutput) -> bool {
    tried.sorted.is_empty() && tried.writes.is_empty() && lists_in_orders(&tried.value).is_none()
}

/// The lists a trial gives when they follow the order (see `inEveryOrder` in the worker's config), and
/// whether they have the same pages whatever the order is.
fn lists_in_orders(v: &Value) -> Option<(brrrty_core::ListInOrders, bool)> {
    let numbers = |v: &Value| -> Option<Vec<usize>> {
        let Value::Array(list) = v else { return None };
        list.iter()
            .map(|n| {
                let Value::Number(n) = n else { return None };
                Some(*n as usize)
            })
            .collect()
    };
    let Value::Array(lists) = get(v, "brrrty:lists")? else {
        return None;
    };
    let found = brrrty_core::ListInOrders {
        lists: lists.iter().map(numbers).collect::<Option<_>>()?,
        by_order: numbers(get(v, "brrrty:by-order")?)?,
        made_up: false,
    };
    let same_pages = matches!(get(v, "brrrty:keeps"), Some(Value::String(s)) if &**s == "all");
    Some((found, same_pages))
}

/// A collection callback's result, with the earlier collections it sorted and what it wrote onto
/// its items when the worker sent them with it (see `addCollection` in the worker's config).
fn collection_output(v: Value) -> brrrty_core::CollectionOutput {
    let Value::Object(o) = &v else {
        return v.into();
    };
    let (Some(value), Some(Value::Array(sorted)), Some(Value::Array(writes))) = (
        o.get("brrrty:result"),
        o.get("brrrty:sorted"),
        o.get("brrrty:writes"),
    ) else {
        return v.into();
    };
    brrrty_core::CollectionOutput {
        value: value.clone(),
        sorted: sorted
            .iter()
            .filter_map(|e| {
                let Value::Array(e) = e else { return None };
                let [Value::String(name), v] = e.as_slice() else {
                    return None;
                };
                Some((name.to_string(), v.clone()))
            })
            .collect(),
        tried: false,
        lost: Vec::new(),
        writes: writes
            .iter()
            .filter_map(|w| {
                let Value::Array(w) = w else { return None };
                let [
                    Value::Number(page),
                    Value::Bool(in_data),
                    Value::String(key),
                    value,
                ] = w.as_slice()
                else {
                    return None;
                };
                Some(brrrty_core::ItemWrite {
                    page: *page as usize,
                    in_data: *in_data,
                    key: key.to_string(),
                    value: value.clone(),
                })
            })
            .collect(),
        unlisted: None,
    }
}

/// The name `map[page.url]` sets.
fn url_key(page: &brrrty_core::CollectionPage) -> String {
    match get(&page.item, "url") {
        Some(url) => url.to_js_string(),
        None => "undefined".to_string(),
    }
}

/// What [`map_by_url`]'s callback writes: every other page's url, on each of `firsts`, as any of them
/// may be the first page. Kept with what every other callback writes, so that no reader of those
/// pages misses it.
fn set_by_url(
    input: &brrrty_core::CollectionInput,
    firsts: &[usize],
) -> Vec<brrrty_js::functions::LostWrite> {
    let mut pages: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, page) in input.pages.iter().enumerate() {
        pages.entry(url_key(page)).or_default().push(i);
    }
    let on = |&page: &usize| {
        let others = pages.iter().filter(move |(_, of)| **of != [page]);
        others.map(move |(url, _)| brrrty_js::functions::LostWrite {
            page,
            in_data: false,
            key: url.clone(),
            inside: brrrty_js::functions::Inside::Whole,
            unsure: firsts.len() > 1,
        })
    };
    firsts.iter().flat_map(on).collect()
}

/// The map `api.getAll().reduce((map, page) => { map[page.url] = page; return map; })` makes:
/// the first page 11ty added, with every other one set on it by its url. Only what the others set
/// is given; what is the first page's own follows which page that is, and is refused where read.
/// `None` where Brrrty can't say which pages may be first.
fn map_by_url(
    name: &str,
    input: &brrrty_core::CollectionInput,
) -> Option<brrrty_core::CollectionOutput> {
    let every: Vec<usize> = (0..input.pages.len()).collect();
    // Whether these are all the pages there are when 11ty makes it.
    let (orders, all) = match &input.unordered {
        None => (Vec::new(), true),
        Some(_) => match input.other_orders() {
            Some(orders) => (orders, true),
            None => (input.orders_of_some()?, false),
        },
    };
    let mut firsts = match &input.unordered {
        None => BTreeSet::new(),
        Some(_) => input
            .first_pages()
            .unwrap_or_else(|| orders.iter().filter_map(|o| o.first().copied()).collect()),
    };
    firsts.insert(0);
    let follows = |what: &str| {
        format!(
            "reads {what} of `collections.{name}`, which is the first page 11ty adds with the others set on it by url: that follows which page is first"
        )
    };
    let mut map = indexmap::IndexMap::new();
    let mut urls: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &i in &every {
        urls.entry(url_key(&input.pages[i])).or_default().push(i);
    }
    for (url, pages) in urls {
        // The first page isn't set on itself, and of pages with one url the last is kept.
        let first = firsts.contains(&pages[0]) && pages.len() == 1;
        let absent = orders.iter().any(|o| pages.iter().any(|p| !o.contains(p)));
        // 11ty adds the first page in every order, so it has nothing there.
        if first && firsts.len() == 1 && !absent {
            continue;
        }
        let value = match pages.as_slice() {
            [page] if !first && !absent => input.pages[*page].item.clone(),
            [.., last] if input.unordered.is_none() => input.pages[*last].item.clone(),
            _ => Value::Refused(follows(&format!("`{url}`")).into()),
        };
        map.insert(url, value);
    }
    // What it has as the first page itself.
    for &i in &firsts {
        let Value::Object(item) = &input.pages[i].item else {
            continue;
        };
        for key in item.keys().map(String::as_str).chain(["outputPath"]) {
            map.entry(key.to_string())
                .or_insert_with(|| Value::Refused(follows(&format!("`{key}`")).into()));
        }
    }
    Some(brrrty_core::CollectionOutput {
        value: Value::Object(Arc::new(map)),
        sorted: Vec::new(),
        writes: Vec::new(),
        lost: set_by_url(input, &firsts.iter().copied().collect::<Vec<_>>()),
        tried: false,
        unlisted: Some(brrrty_core::Unlisted {
            why: follows("the names"),
            partial: !all,
        }),
    })
}

/// A transform from the JS config.
struct Transform {
    h: brrrty_js::FnHandle,
    name: String,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
    /// First added once the queued plugins had started.
    queued: bool,
}

/// Transforms from the JS config that follow one another, called as 11ty's
/// `TransformsUtil.runAll` does: each with `this = { inputPath, outputPath, url, page }` and
/// `(content, outputPath)`, awaited, and handed what the one before gave. They run at `stage`.
fn chain(
    run: Vec<Transform>,
    stage: TransformStage,
    shown: &Path,
) -> brrrty_core::JsConfigTransform {
    use brrrty_js::functions::{ChainStop, Settle, This, times_each_function};
    let shown = shown.display().to_string();
    let name = run
        .iter()
        .map(|t| t.name.as_str())
        .collect::<Vec<_>>()
        .join("`, `");
    let handles: std::sync::Arc<[_]> = run.iter().map(|t| t.h).collect();
    let (planned, asked) = (handles.clone(), handles.clone());
    let plans = std::sync::Arc::new(move || {
        brrrty_js::functions::installed().is_some_and(|c| c.plans_chain(&asked))
    });
    let plan = std::sync::Arc::new(move |content: &str, on: &TransformPage, buffer: bool| {
        if let Some(caller) = brrrty_js::functions::installed() {
            let (this, args) = transform_call(content, on, buffer);
            caller.plan_chain(&planned, This::Value(&this), &args);
        }
    });
    let run = std::sync::Arc::new(move |content: &str, on: &TransformPage, buffer, turn| {
        let fail = |at: usize, why: String| {
            format!(
                "{}the transform `{}` (from {shown}) failed: {why}",
                brrrty_js::REFUSAL_PREFIX,
                run[at].name
            )
        };
        let Some(caller) = brrrty_js::functions::installed() else {
            return Err(fail(0, "Node isn't running".to_string()));
        };
        let (this, mut args) = transform_call(content, on, buffer);
        let not_text = |at: usize, other: Value| {
            fail(
                at,
                format!(
                    "it gave {}, not text, and 11ty can't write that",
                    other.to_js_string()
                ),
            )
        };
        if times_each_function() {
            for (at, t) in run.iter().enumerate() {
                let started = std::time::Instant::now();
                let called = caller.call(t.h, This::Value(&this), &args, Settle::Await);
                t.stats.record(started.elapsed());
                match called {
                    Ok(v @ Value::String(_)) => args[0] = v,
                    Ok(other) => return Err(not_text(at, other)),
                    Err(why) => return Err(fail(at, why)),
                }
                args.truncate(2);
            }
            return Ok(args[0].to_js_string());
        }
        match caller.call_chain(&handles, This::Value(&this), &args, turn) {
            Ok(v) => Ok(v.to_js_string()),
            Err((at, ChainStop::NotText(other))) => Err(not_text(at, other)),
            Err((at, ChainStop::Failed(why))) => Err(fail(at, why)),
        }
    });
    brrrty_core::JsConfigTransform {
        name,
        stage,
        run,
        plan,
        plans,
    }
}

/// The `this` and the arguments of a page's transforms.
fn transform_call(content: &str, on: &TransformPage, buffer: bool) -> (Value, Vec<Value>) {
    let page = on.page;
    let field = |k: &str| get(page, k).cloned().unwrap_or(Value::Undefined);
    let (input, output, url) = (field("inputPath"), on.output_path.clone(), field("url"));
    let mut o = indexmap::IndexMap::new();
    o.insert("inputPath".to_string(), input);
    o.insert("outputPath".to_string(), output.clone());
    o.insert("url".to_string(), url);
    o.insert("page".to_string(), page.clone());
    o.insert("baseHref".to_string(), on.base_href.clone());
    let mut args = vec![Value::String(content.into()), output];
    // The worker's wrapper takes a third `true` as 11ty's Buffer (11ty passes two arguments).
    if buffer {
        args.push(Value::Bool(true));
    }
    (Value::Object(std::sync::Arc::new(o)), args)
}

/// The posthtml pass of the config's plugins, called in Node as 11ty's `HtmlTransformer` does:
/// the context is what a transform's `this` is (`inputPath`, `outputPath`, `url`, `page`).
fn posthtml_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    plugins: Vec<(brrrty_core::JsPosthtmlPlugin, Value, Value)>,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::PosthtmlFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(move |html: &str, on: &TransformPage, picked: &[usize]| {
        let page = on.page;
        let fail = |why: String| {
            format!(
                "{}a posthtml plugin (from {shown}) failed: {why}",
                brrrty_js::REFUSAL_PREFIX
            )
        };
        let Some(caller) = brrrty_js::functions::installed() else {
            return Err(fail("Node isn't running".to_string()));
        };
        let field = |k: &str| get(page, k).cloned().unwrap_or(Value::Undefined);
        let mut o = indexmap::IndexMap::new();
        o.insert("inputPath".to_string(), field("inputPath"));
        o.insert("outputPath".to_string(), on.output_path.clone());
        o.insert("url".to_string(), field("url"));
        o.insert("page".to_string(), page.clone());
        o.insert("baseHref".to_string(), on.base_href.clone());
        let context = Value::Object(std::sync::Arc::new(o));
        let entries: Vec<Value> = picked
            .iter()
            .map(|i| {
                let (_, f, options) = &plugins[*i];
                let mut e = indexmap::IndexMap::new();
                e.insert("fn".to_string(), f.clone());
                e.insert("options".to_string(), options.clone());
                Value::Object(std::sync::Arc::new(e))
            })
            .collect();
        let args = [
            Value::String(html.into()),
            context.clone(),
            Value::Array(std::sync::Arc::new(entries)),
        ];
        let started = std::time::Instant::now();
        let called = caller.call(runner, This::Value(&context), &args, Settle::Await);
        stats.record(started.elapsed());
        match called {
            Ok(Value::String(s)) => Ok(s.to_string()),
            Ok(other) => Err(fail(format!(
                "it gave {}, not text, and 11ty can't write that",
                other.to_js_string()
            ))),
            Err(why) => Err(fail(why)),
        }
    })
}

/// The site's markdown-it, called in Node for each page's Markdown (see `markdownRunner` in the
/// worker).
fn markdown_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::MarkdownFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    let plain = PlainCache::default();
    std::sync::Arc::new(
        move |source: &str, data: Option<&indexmap::IndexMap<String, Value>>, yaml: bool| {
            let fail = |why: String| {
                format!(
                    "{}{why} (markdown-it from {shown})",
                    brrrty_js::REFUSAL_PREFIX
                )
            };
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err(fail("Node isn't running".to_string()));
            };
            // One render with every plain top-level key of the page's data except `collections`
            // (costly); the keys left out are named so a read of one refuses the page.
            let keys = Value::Array(std::sync::Arc::new(
                data.into_iter()
                    .flat_map(|d| d.keys())
                    .map(|k| Value::String(k.as_str().into()))
                    .collect(),
            ));
            let values: indexmap::IndexMap<String, Value> = data
                .into_iter()
                .flatten()
                .filter(|(k, v)| k.as_str() != "collections" && plain.is_plain(v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let args = [
                Value::String(source.into()),
                keys,
                Value::Object(std::sync::Arc::new(values)),
                Value::Bool(yaml),
            ];
            let started = std::time::Instant::now();
            let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await);
            stats.record(started.elapsed());
            match called {
                Ok(Value::String(s)) => Ok(s.to_string()),
                Ok(other) => Err(fail(format!(
                    "render() gave {}, not text",
                    other.to_js_string()
                ))),
                Err(why) => Err(why),
            }
        },
    )
}

type SeenPlain = std::collections::HashMap<usize, (Value, bool)>;

#[cfg(test)]
thread_local! {
    /// How many values a [`PlainCache`] looked at.
    static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether data is plain: the answers for the lists and objects the pages share (a global data file), by
/// identity, so a big shared value is walked once per build, not once per page. The value is held
/// so its address can't be reused for another.
#[derive(Default)]
struct PlainCache {
    seen: std::sync::Mutex<SeenPlain>,
    walks: std::sync::atomic::AtomicUsize,
}

impl PlainCache {
    /// Data that crosses into Node as itself: no function, URL, class instance or refused part
    /// anywhere inside it.
    fn is_plain(&self, v: &Value) -> bool {
        self.walk(v, &mut self.seen.lock().unwrap())
    }

    fn walk(&self, v: &Value, seen: &mut SeenPlain) -> bool {
        #[cfg(test)]
        VISITS.with(|n| n.set(n.get() + 1));
        let (ptr, shared) = match v {
            Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Date(_) => return true,
            Value::Map(m) => {
                return m
                    .iter()
                    .all(|(k, v)| self.walk(k, seen) && self.walk(v, seen));
            }
            Value::Function(_) | Value::Url(_) | Value::Printable(_) | Value::Refused(_) => {
                return false;
            }
            Value::Array(a) => (
                std::sync::Arc::as_ptr(a) as usize,
                std::sync::Arc::strong_count(a) > 1,
            ),
            Value::Object(o) => (
                std::sync::Arc::as_ptr(o) as usize,
                std::sync::Arc::strong_count(o) > 1,
            ),
        };
        // Also where it is deep inside: each item of the list a paginated page holds has the
        // global data.
        if shared && let Some((_, plain)) = seen.get(&ptr) {
            return *plain;
        }
        let plain = match v {
            Value::Array(a) => a.iter().all(|x| self.walk(x, seen)),
            Value::Object(o) => {
                brrrty_js::traps::withheld_keys(o).is_none()
                    && o.values().all(|x| self.walk(x, seen))
            }
            // value-wildcard-ok: every other kind was answered above
            _ => true,
        };
        if shared {
            self.walks
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            seen.insert(ptr, (v.clone(), plain));
        }
        plain
    }
}

/// The site's Nunjucks environment, called in Node for each template (see `njkRunner` in the
/// worker).
fn njk_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::NjkFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(
        move |source: &str, data: &Value, name: &str, file: Option<&str>| {
            let fail = |why: String| {
                format!(
                    "{}{why} (Nunjucks environment from {shown})",
                    brrrty_js::REFUSAL_PREFIX
                )
            };
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err(fail("Node isn't running".to_string()));
            };
            let args = [
                Value::String(source.into()),
                data.clone(),
                Value::String(name.into()),
                file.map_or(Value::Undefined, |f| Value::String(f.into())),
            ];
            let started = std::time::Instant::now();
            let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await);
            stats.record(started.elapsed());
            called
        },
    )
}

/// [`brrrty_core::JsLiquid::run`]: LiquidJS renders one template in Node, awaited, as 11ty does.
fn liquid_run(
    runner: brrrty_js::FnHandle,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::LiquidFn {
    use brrrty_js::functions::{Settle, This};
    std::sync::Arc::new(
        move |source: &str, data: &Value, file: Option<&str>, host: &Value, own: &[String]| {
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err("Node isn't running".to_string());
            };
            let args = [
                Value::String(source.into()),
                data.clone(),
                file.map_or(Value::Undefined, |f| Value::String(f.into())),
                host.clone(),
                Value::Array(std::sync::Arc::new(
                    own.iter()
                        .map(|k| Value::String(k.as_str().into()))
                        .collect(),
                )),
            ];
            let started = std::time::Instant::now();
            let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await);
            stats.record(started.elapsed());
            called
        },
    )
}

/// How a message names what the config uses: a member of `eleventyConfig`, or what a plugin does
/// (`a plugin that ...`).
pub(crate) fn config_member(method: &str) -> String {
    if method.starts_with("a plugin that ") {
        method.to_string()
    } else {
        format!("eleventyConfig.{method}")
    }
}

/// Emit the build events to the handlers the config registered (see `runEvents` in the worker).
fn events_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    run_mode: brrrty_node::RunMode,
) -> brrrty_core::EventsFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(
        move |events: &[&str],
              results: Option<Vec<Value>>,
              started: Option<&brrrty_core::StartedJs>| {
            let fail = |why: String| {
                format!(
                    "{} handler (from {shown}) failed: {why}",
                    events[events.len() - 1]
                )
            };
            let mut extra = indexmap::IndexMap::new();
            extra.insert(
                "runMode".to_string(),
                Value::String(run_mode.as_str().into()),
            );
            extra.insert("outputMode".to_string(), Value::String("fs".into()));
            extra.insert("incremental".to_string(), Value::Bool(false));
            if let Some(r) = results {
                extra.insert("results".to_string(), Value::Array(std::sync::Arc::new(r)));
            }
            let names = Value::Array(std::sync::Arc::new(
                events.iter().map(|e| Value::String((*e).into())).collect(),
            ));
            let args = [names, Value::Object(std::sync::Arc::new(extra))];
            let reply = match started {
                Some(started) => {
                    let mut slot = started.0.lock().unwrap_or_else(|e| e.into_inner());
                    // The build starts a rerun's worker into the slot before the handlers
                    // run, so an empty slot here is a lost runtime, never a rerun.
                    let Some(rt) = slot.as_mut() else {
                        return Err(fail("Node isn't running".to_string()));
                    };
                    match rt.call(runner, This::Value(&Value::Undefined), &args, Settle::Await) {
                        brrrty_js::runtime::JsResult::Ok(d) => Ok(d.value),
                        brrrty_js::runtime::JsResult::Thrown(e) => Err(e.message),
                        brrrty_js::runtime::JsResult::Refused(r) => Err(r.why),
                        brrrty_js::runtime::JsResult::Failed(f) => Err(f.message),
                    }
                }
                None => match brrrty_js::functions::installed() {
                    Some(caller) => {
                        caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await)
                    }
                    None => Err("Node isn't running".to_string()),
                },
            }
            .map_err(fail)?;
            handler_threw(&reply)?;
            if let Some(Value::Array(unrun)) = get(&reply, "unrun") {
                let names: Vec<String> = unrun
                    .iter()
                    .filter_map(|name| text(Some(name)))
                    .map(|name| format!("`{name}`"))
                    .collect();
                return Ok((!names.is_empty()).then(|| names.join(" and ")));
            }
            // They ran, and one reads what may be otherwise in 11ty.
            Ok(text(get(&reply, "unsure")).map(|what| {
                format!(
                    "{what}, which the pages' renders change: pages render in another order than in 11ty, so it may not hold what it does there"
                )
            }))
        },
    )
}

/// A handler that threw is reported in the runner's reply, with the event and place.
fn handler_threw(reply: &Value) -> Result<(), String> {
    let Some(Value::Object(f)) = get(reply, "failed") else {
        return Ok(());
    };
    let field = |k: &str| text(f.get(k)).unwrap_or_default();
    let at = field("at");
    let at = if at.is_empty() {
        at
    } else {
        format!(" ({at})")
    };
    Err(format!(
        "{} handler threw {}{at}",
        field("event"),
        field("error")
    ))
}

/// Call the config's `eleventy.contentMap` handlers (see `runContentMap` in the worker).
fn content_map_run(runner: brrrty_js::FnHandle, shown: &Path) -> brrrty_core::ContentMapFn {
    use brrrty_js::functions::{Moment, MomentGuard, Settle, This, UnitGuard};
    let shown = shown.display().to_string();
    std::sync::Arc::new(move |templates: Vec<Value>, other: Option<Vec<usize>>| {
        let fail =
            |why: String| format!("eleventy.contentMap handler (from {shown}) failed: {why}");
        let caller = brrrty_js::functions::installed()
            .ok_or_else(|| fail("Node isn't running".to_string()))?;
        let list = |l: Vec<Value>| Value::Array(std::sync::Arc::new(l));
        let other = other.map_or(Value::Undefined, |o| {
            list(o.into_iter().map(|i| Value::Number(i as f64)).collect())
        });
        let _unit = UnitGuard::enter("5 eleventy.contentMap");
        let _moment = MomentGuard::enter(Moment::ContentMap);
        let reply = caller
            .call(
                runner,
                This::Value(&Value::Undefined),
                &[list(templates), other],
                Settle::Await,
            )
            .map_err(fail)?;
        if let Some(why) = text(get(&reply, "refused")) {
            return Err(why);
        }
        handler_threw(&reply)
    })
}

/// Ask the event runner whether an `after` handler has been added since the config loaded.
fn late_events_added(runner: brrrty_js::FnHandle) -> brrrty_core::LateEventsFn {
    use brrrty_js::functions::{Settle, This};
    std::sync::Arc::new(move || {
        let caller = brrrty_js::functions::installed().ok_or("Node isn't running")?;
        let none = Value::Array(Default::default());
        let reply = caller.call(
            runner,
            This::Value(&Value::Undefined),
            &[none],
            Settle::Await,
        )?;
        Ok(get(&reply, "late") == Some(&Value::Bool(true)))
    })
}

/// The `addDateParsing` callbacks of the config, called in Node as 11ty's `Template.getMappedDate`
/// does, with `this = { page }` and the page's `date`.
fn date_parsing_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::DateParsingFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(
        move |input_path: &str, date: Option<&Value>, page: &Value| {
            let fail = |why: String| {
                format!(
                    "{}an addDateParsing callback (from {shown}) failed: {why}",
                    brrrty_js::REFUSAL_PREFIX
                )
            };
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err(fail("Node isn't running".to_string()));
            };
            let args = [
                date.cloned().unwrap_or(Value::Undefined),
                page.clone(),
                Value::String(input_path.into()),
            ];
            let started = std::time::Instant::now();
            let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await);
            stats.record(started.elapsed());
            let out = called.map_err(fail)?;
            match get(&out, "changed") {
                Some(Value::Bool(true)) => Ok(get(&out, "value").cloned()),
                _ => Ok(None),
            }
        },
    )
}

/// The `addUrlTransform` functions of the config, called in Node with a page's output path.
fn url_transform_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::UrlTransformFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(move |path: &str| {
        let fail =
            |why: String| format!("an addUrlTransform function (from {shown}) failed: {why}");
        let Some(caller) = brrrty_js::functions::installed() else {
            return Err(fail("Node isn't running".to_string()));
        };
        let args = [Value::String(path.into())];
        let started = std::time::Instant::now();
        let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::AsIs);
        stats.record(started.elapsed());
        match called.map_err(fail)? {
            Value::String(s) => Ok(s.to_string()),
            // value-wildcard-ok: the runner gives a string or throws.
            other => Err(fail(format!("it gave {}", other.to_js_string()))),
        }
    })
}

/// The preprocessors of the config, called in Node as 11ty's `Template.runPreprocessors` does,
/// with `this = { inputPath }` and `(data, content)`.
fn preprocess_run(
    runner: brrrty_js::FnHandle,
    shown: &Path,
    fns: Vec<(String, Value)>,
    stats: std::sync::Arc<brrrty_core::JsFunctionStats>,
) -> brrrty_core::PreprocessFn {
    use brrrty_js::functions::{Settle, This};
    let shown = shown.display().to_string();
    std::sync::Arc::new(
        move |input_path: &str,
              data: &indexmap::IndexMap<String, Value>,
              content: &str,
              template: Option<brrrty_js::runtime::TemplateId>,
              picked: &[usize]| {
            let fail = |why: String| {
                format!(
                    "{}a preprocessor (from {shown}) failed: {why}",
                    brrrty_js::REFUSAL_PREFIX
                )
            };
            let Some(caller) = brrrty_js::functions::installed() else {
                return Err(fail("Node isn't running".to_string()));
            };
            let entries: Vec<Value> = picked
                .iter()
                .map(|i| {
                    let (name, f) = &fns[*i];
                    let mut e = indexmap::IndexMap::new();
                    e.insert("name".to_string(), Value::String(name.as_str().into()));
                    e.insert("fn".to_string(), f.clone());
                    Value::Object(std::sync::Arc::new(e))
                })
                .collect();
            let args = [
                Value::Array(std::sync::Arc::new(entries)),
                Value::Object(std::sync::Arc::new(data.clone())),
                Value::String(content.into()),
                Value::String(input_path.into()),
                template.map_or(Value::Undefined, |t| Value::Number(t.0 as f64)),
            ];
            let started = std::time::Instant::now();
            let called = caller.call(runner, This::Value(&Value::Undefined), &args, Settle::Await);
            stats.record(started.elapsed());
            let out = called.map_err(fail)?;
            let (Some(Value::Bool(skipped)), Some(Value::String(content)), Some(Value::Object(d))) = (
                get(&out, "skipped"),
                get(&out, "content"),
                get(&out, "data"),
            ) else {
                return Err(fail(
                    "a preprocessor returned content that isn't text, which 11ty can't render"
                        .to_string(),
                ));
            };
            let js_content = match (get(&out, "replaced"), get(&out, "other")) {
                (_, Some(Value::String(what))) => brrrty_core::JsContent::Other(what.to_string()),
                (Some(Value::Bool(true)), _) => brrrty_core::JsContent::Text(content.to_string()),
                _ => brrrty_core::JsContent::Same,
            };
            Ok(brrrty_core::Preprocessed {
                skipped: *skipped,
                content: content.to_string(),
                js_content,
                data: (**d).clone(),
            })
        },
    )
}

/// The `filter` of `addPassthroughCopy` as globs; `None` when it filters nothing, as
/// recursive-copy reads a missing or empty one. `Err` for a function or anything else.
fn passthrough_filter(filter: Option<&Value>) -> Result<Option<Vec<String>>, ()> {
    match filter {
        None | Some(Value::Undefined | Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(vec![s.to_string()])),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.to_string()),
                // value-wildcard-ok: whatever isn't a glob is refused, a new kind of value too
                _ => Err(()),
            })
            .collect::<Result<_, _>>()
            .map(Some),
        // value-wildcard-ok: whatever isn't a glob is refused, a new kind of value too
        Some(_) => Err(()),
    }
}

/// For each function a config load made: its handle, its path, and the text properties of the
/// object holding it (a filter's name, a shortcode's name). A second load of the same config
/// has to give the same lines, or the handles pages call would name other functions.
pub fn function_signature(d: &brrrty_js::runtime::Decoded) -> Vec<String> {
    use brrrty_js::runtime::{PathPart, path_text};
    fn at<'a>(v: &'a Value, path: &[PathPart]) -> Option<&'a Value> {
        let mut cur = v;
        for step in path {
            cur = match (cur, step) {
                (Value::Object(o), PathPart::Key(k)) => o.get(k)?,
                (Value::Array(a), PathPart::Index(i)) => a.get(*i)?,
                _ => return None,
            };
        }
        Some(cur)
    }
    d.functions
        .iter()
        .map(|(path, h)| {
            let mut line = format!("{} {}", h.0, path_text(path));
            if let Some(Value::Object(o)) = path.split_last().and_then(|(_, up)| at(&d.value, up)) {
                for (k, v) in o.iter() {
                    if let Value::String(s) = v {
                        line.push_str(&format!(" {k}={s}"));
                    }
                }
            }
            line
        })
        .collect()
}

#[cfg(test)]
mod plain_cache_tests {
    use super::*;
    use std::sync::{Arc, atomic::Ordering};

    #[test]
    fn a_shared_value_is_walked_once_however_many_pages_hold_it() {
        let cache = PlainCache::default();
        let big = Value::Array(Arc::new(
            (0..1000).map(|i| Value::Number(f64::from(i))).collect(),
        ));
        let held = big.clone();
        for _ in 0..50 {
            assert!(cache.is_plain(&held));
        }
        assert_eq!(cache.walks.load(Ordering::Relaxed), 1);
        let bad = Value::Array(Arc::new(vec![Value::Refused("x".into())]));
        let held = bad.clone();
        assert!(!cache.is_plain(&held));
        assert!(!cache.is_plain(&held));
        assert_eq!(cache.walks.load(Ordering::Relaxed), 2);
    }

    /// A page of a paginated collection holds a list of its own of the collection's items, and each
    /// item holds the global data.
    #[test]
    fn data_shared_deep_inside_what_each_page_holds_is_walked_once() {
        let cache = PlainCache::default();
        let global = Value::Array(Arc::new(
            (0..1000).map(|i| Value::Number(f64::from(i))).collect(),
        ));
        let items: Vec<Value> = (0..100)
            .map(|_| Value::Array(Arc::new(vec![global.clone()])))
            .collect();
        VISITS.with(|n| n.set(0));
        for _ in 0..20 {
            assert!(cache.is_plain(&Value::Array(Arc::new(items.clone()))));
        }
        let visits = VISITS.with(|n| n.get());
        assert!(visits < 10_000, "{visits} visits");
    }
}
