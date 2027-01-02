//! Turns the command line flags and the config file into build options.

use std::path::{Path, PathBuf};

use brrrty_core::{
    BuildOptions, ConfigOptions, JsData, JsDataSource, JsNode, JsNodeMissing, JsOptions, NodeMajor,
    Problem, RunMode,
};

use crate::order_record::Watch;

/// The build flags the command line takes.
#[derive(Debug, Clone, Default)]
pub struct Flags {
    /// `--input`; the config's `dir.input`, or `.`, when not given.
    pub input: Option<PathBuf>,
    /// `--output`; the config's `dir.output`, or `_site`, when not given.
    pub output: Option<PathBuf>,
    /// `--passthrough`, relative to the root.
    pub passthrough: Vec<PathBuf>,
    /// `--strict`.
    pub strict: bool,
    /// `--js-data`; the config's `set_js_data`, or off, when not given.
    pub js_data: Option<JsData>,
    /// `--js-config`; the config's `set_js_config`, or off, when not given.
    pub js_config: Option<JsData>,
    /// `--no-order-check` is `Some(false)`; `Some(true)` runs the check
    /// whatever the config says (`brrrty doctor`); `None` leaves it to the
    /// config's `set_order_check`, or on.
    pub order_check: Option<bool>,
    /// The build is `brrrty serve`'s: `eleventy.env.runMode` is `serve`.
    pub serve: bool,
    /// A `brrrty build`, which writes pages and runs the config's event handlers. The config
    /// may have to run its `before` handlers as it loads (see the worker's `done`).
    pub writes: bool,
}

/// Read the config in `root` and combine it with `flags`. Flags on the command line win, as
/// 11ty's do. The config's problems come back as the error.
///
/// The order check runs unless `flags` or the config turn it off: see [`recorded_options`].
pub fn build_options(root: &Path, flags: &Flags) -> Result<BuildOptions, Vec<Problem>> {
    options_for(root, flags, false).map(|(opts, _)| opts)
}

/// [`build_options`] for a build that leaves the order check out where only content changed since
/// it last passed. Give the [`Watch`] the build's report.
pub fn recorded_options(
    root: &Path,
    flags: &Flags,
) -> Result<(BuildOptions, Option<Watch>), Vec<Problem>> {
    options_for(root, flags, true)
}

/// Whether the build looks like one that runs the 11ty config, and like one that runs any of the
/// site's JavaScript: a flag says so, or the config names one of the calls that do.
fn may_run_js(root: &Path, flags: &Flags) -> (bool, bool) {
    let text = std::fs::read(root.join(brrrty_config::CONFIG_FILE)).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let may = |flag: Option<JsData>, call: &str| match flag {
        Some(mode) => mode == JsData::Node,
        None => text.contains(call),
    };
    let config = may(flags.js_config, "set_js_config");
    (config, config || may(flags.js_data, "set_js_data"))
}

fn options_for(
    root: &Path,
    flags: &Flags,
    recorded: bool,
) -> Result<(BuildOptions, Option<Watch>), Vec<Problem>> {
    let started = std::time::SystemTime::now();
    brrrty_js::order_check::begin(root);
    let run_mode = if flags.serve {
        brrrty_node::RunMode::Serve
    } else {
        brrrty_node::RunMode::Build
    };
    // A site that runs JavaScript looks over its files, and starts Node, while its config is read:
    // the site's code runs only once all are done. Which it does is known after the config has run,
    // and only guessed here.
    let (runs_config, runs_any) = may_run_js(root, flags);
    let starting = runs_config.then(|| crate::js_config::Starting::now(root, run_mode));
    let looks = recorded && flags.order_check != Some(false) && runs_any;
    let (site, looked) = std::thread::scope(|s| {
        let look = || Watch::new(root, flags, started);
        let looking = looks.then(|| std::thread::Builder::new().spawn_scoped(s, look).ok());
        let site = brrrty_config::load(root);
        (site, looking.flatten().and_then(|l| l.join().ok()))
    });
    let site = site?;
    brrrty_core::trace::phase("Brrrty's config read");
    let mut dir = site.as_ref().map(|s| s.dir.clone()).unwrap_or_default();
    let mut config = site.map(|s| s.build_options()).unwrap_or_default();
    // `--js-config` over `config.set_js_config`: run the 11ty config in Node first.
    let js_config = flags.js_config.or(config.js_config.map(|(m, _)| m));
    let asked = flags.order_check.or(config.order_check);
    let order_check = asked.unwrap_or(true);
    let runs_js = js_config == Some(JsData::Node)
        || flags.js_data.or(config.js_data.map(|(m, _)| m)) == Some(JsData::Node);
    let watch = (recorded && runs_js && order_check)
        .then(|| looked.unwrap_or_else(|| Watch::new(root, flags, started)))
        .flatten();
    if let Some(w) = watch.as_ref().filter(|_| asked.is_none()) {
        w.skip_check();
    }
    if let Some(w) = &watch {
        w.keep_calls();
    }
    let cli_dirs = (
        flags
            .input
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        flags
            .output
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
    );
    if js_config == Some(JsData::Node) {
        brrrty_core::trace::phase("project looked at");
        crate::js_config::apply(
            root,
            starting.unwrap_or_else(crate::js_config::Starting::later),
            &mut config,
            &mut dir,
            run_mode,
            (order_check, watch.as_ref()),
            (cli_dirs.clone(), flags.writes),
        )?;
    }
    // `.rhai` data files work with or without a config file.
    config.data = Some(brrrty_config::data_runner(
        brrrty_config::Clock::from_env().unwrap_or(brrrty_config::Clock::System),
        root.to_path_buf(),
        config.reads.clone(),
    ));
    let opts = BuildOptions {
        input: flags
            .input
            .clone()
            .or_else(|| dir.input.map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(".")),
        configured_output: dir.output.clone().map(PathBuf::from),
        output: flags
            .output
            .clone()
            .or_else(|| dir.output.map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("_site")),
        root: root.to_path_buf(),
        passthrough: flags.passthrough.clone(),
        strict: flags.strict,
        js: js_options(root, &config, flags, cli_dirs, watch.as_ref()),
        config,
        node_major: Some(NodeMajor(std::sync::Arc::new(|| {
            brrrty_node::find_node(std::env::var_os("BRRRTY_NODE").as_deref())
                .ok()
                .map(|n| n.version.0)
        }))),
        ..BuildOptions::default()
    };
    if js_config == Some(JsData::Node) {
        use brrrty_core::options::normalize;
        let input = normalize(&opts.input);
        let data = normalize(&input.join(opts.config.data_dir()));
        brrrty_node::note_output(root, &normalize(&opts.output), &[input, data]);
    }
    Ok((opts, watch))
}

/// Whether JavaScript data runs: `--js-data` over `config.set_js_data`, else off. When on,
/// the Node to run it in: `BRRRTY_NODE`, else `node` on `PATH`.
fn js_options(
    root: &Path,
    config: &ConfigOptions,
    flags: &Flags,
    cli_dirs: (Option<String>, Option<String>),
    watch: Option<&Watch>,
) -> JsOptions {
    let order_check = flags.order_check.or(config.order_check).unwrap_or(true);
    let (mode, source) = match (flags.js_data, config.js_data) {
        (Some(m), _) => (m, JsDataSource::Flag),
        (None, Some((m, line))) => (
            m,
            JsDataSource::Config {
                file: config.file.clone().unwrap_or_default(),
                line,
            },
        ),
        (None, None) if config.js_started.is_some() => (JsData::Node, JsDataSource::JsConfig),
        (None, None) => (JsData::Off, JsDataSource::Default),
    };
    // With no say from the flag or the config, the Node that loaded the 11ty config runs the
    // build's JavaScript, data files included (11ty runs them too); an explicit `off` stays off.
    let started = config.js_started.clone();
    let config_file = config.js_config_file.clone();
    let config_functions = config.js_config_functions.clone();
    let mut js = JsOptions {
        order_check,
        mode,
        source,
        node: None,
        start: None,
    };
    if mode == JsData::Off {
        return js;
    }
    match brrrty_node::find_node(std::env::var_os("BRRRTY_NODE").as_deref()) {
        Ok(info) => {
            if let Some(w) = watch {
                w.runs_in(&info);
            }
            js.node = Some(Ok(JsNode {
                path: info.path.clone(),
                version: info.version_text(),
                tz: info.tz.clone(),
                load_hooks: info.load_hooks,
            }));
            let root = root.to_path_buf();
            js.start = Some(std::sync::Arc::new(move |run_mode| {
                if let Some(rt) = started
                    .as_ref()
                    .and_then(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).take())
                {
                    return Ok(rt);
                }
                let mode = match run_mode {
                    RunMode::Build => brrrty_node::RunMode::Build,
                    RunMode::Serve => brrrty_node::RunMode::Serve,
                };
                // A build may be sent back twice (the data files' walk, then the serial
                // order). A worker that loads the config without the walk and is sent back
                // for it says so as it fails, which makes the next worker start walking:
                // start again, once for each time the build may be sent back.
                let mut tries_left = 2;
                brrrty_js::rerun::begin_once(&root);
                let w = loop {
                    let order_check = order_check && !brrrty_js::order_check::skipped(&root);
                    let mut w = match config_file.as_ref().filter(|_| started.is_some()) {
                        Some(file) => brrrty_node::Worker::start_for_config(
                            &info.path,
                            &root,
                            mode,
                            &root.join(file),
                        )
                        .map(|w| w.build(order_check)),
                        None => brrrty_node::Worker::start_with(&info, &root, mode, order_check),
                    }
                    .map_err(|e| e.to_string())?;
                    // The build runs again (the worker asked for it): the config's functions
                    // are named by the numbers the first worker gave them, and loading the
                    // same config in a new worker gives the same ones.
                    if started.is_some()
                        && let Some(file) = &config_file
                    {
                        use brrrty_js::runtime::{JsResult, JsRuntime};
                        w.set_cli_dirs(cli_dirs.0.clone(), cli_dirs.1.clone());
                        match JsRuntime::load_config(&mut w, &root.join(file)) {
                            JsResult::Ok(d) => {
                                if crate::js_config::function_signature(&d) != config_functions {
                                    return Err(format!(
                                        "{file} gave its functions different numbers when it loaded again for the second run of the build, so pages would call the wrong ones: the config registers functions differently from one load to the next (something it reads or generates changes)"
                                    ));
                                }
                                crate::js_config::exempt_from_replay(&mut w, &d.value);
                            }
                            JsResult::Failed(f) if f.again && tries_left > 0 => {
                                tries_left -= 1;
                                drop(w);
                                brrrty_js::rerun::again(&root);
                                continue;
                            }
                            other => return Err(reload_failure(file, &other)),
                        }
                    }
                    break w;
                };
                Ok(Box::new(w) as Box<dyn brrrty_js::runtime::JsRuntime>)
            }));
        }
        Err(missing) => {
            js.node = Some(Err(JsNodeMissing {
                too_old: matches!(missing, brrrty_node::NodeMissing::TooOld { .. }),
                message: missing.to_string(),
            }));
        }
    }
    js
}

/// Why the config did not load again for the second run of the build: the load's own error,
/// so the site can see what to change.
fn reload_failure(
    file: &str,
    result: &brrrty_js::runtime::JsResult<brrrty_js::runtime::Decoded>,
) -> String {
    use brrrty_js::runtime::JsResult;
    let why = match result {
        JsResult::Ok(_) => String::new(),
        JsResult::Thrown(e) => {
            if e.name.is_empty() {
                e.message.clone()
            } else {
                format!("{}: {}", e.name, e.message)
            }
        }
        JsResult::Refused(r) => r.why.clone(),
        JsResult::Failed(f) => {
            let mut w = f.message.clone();
            for line in &f.stderr_tail {
                w.push_str("\n  ");
                w.push_str(line);
            }
            w
        }
    };
    if why.is_empty() {
        format!("{file} did not load again for the second run of the build")
    } else {
        format!("{file} did not load again for the second run of the build: {why}")
    }
}

#[cfg(test)]
mod reload_tests {
    use super::reload_failure;
    use brrrty_js::runtime::{JsError, JsResult, Refusal, RuntimeFailure};

    #[test]
    fn reload_failure_names_the_thrown_error() {
        let e = JsError {
            name: "Error".into(),
            message: "ENOENT: cannot open favicon.png".into(),
            ..JsError::default()
        };
        let m = reload_failure(".eleventy.js", &JsResult::Thrown(e));
        assert!(m.contains(".eleventy.js did not load again"), "{m}");
        assert!(m.contains("ENOENT: cannot open favicon.png"), "{m}");
    }

    #[test]
    fn reload_failure_names_a_refusal_and_a_stopped_runtime() {
        let m = reload_failure(
            "c.js",
            &JsResult::Refused(Refusal::new("it reads the clock")),
        );
        assert!(m.contains("it reads the clock"), "{m}");
        let f = RuntimeFailure {
            message: "Node exited with status 3".into(),
            stderr_tail: vec!["boom line".into()],
            stopped: false,
            again: false,
        };
        let m = reload_failure("c.js", &JsResult::Failed(f));
        assert!(m.contains("Node exited with status 3"), "{m}");
        assert!(m.contains("boom line"), "{m}");
    }
}
