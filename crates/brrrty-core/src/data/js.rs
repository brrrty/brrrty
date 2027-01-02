//! JavaScript data files run in the site's own Node (`config.set_js_data("node")`):
//! one runtime per build, started when the first file needs it, sent 11ty's
//! data argument once, then asked for each file in build order.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use brrrty_js::by_address::{ByAddress, LARGE, address};
use brrrty_js::functions::{Caller, ChainStop, Settle, This, Turn, VarsThis, in_turn};
use brrrty_js::runtime::{
    Begun, Contents, DataWait, Decoded, Finished, Hook, JsError, JsResult, JsRuntime,
    LoadedTemplate, Op, PageId, PageStep, PathPart, Purity, Refusal, RuntimeFailure, TemplateId,
    ThisReads, path_text,
};
use brrrty_js::traps::{Asked, Noted, Trying};
use brrrty_js::{FnHandle, Value, traps};

use super::kept::{self, KeptCalls};
use crate::options::{JsData, JsNodeMissing, JsOptions, RunMode};
use crate::problem::{Problem, codes};
use crate::texts::TemplateTexts;

/// What happened to one JavaScript data file in a build, for doctor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsFileState {
    /// It ran in Node.
    Ran,
    /// It ran and threw.
    Threw,
    /// It didn't run: JavaScript data is off, or there is no Node.
    NotRun,
    /// A `.rhai` port stands in for it; not compared.
    Ported,
    /// A `.rhai` port stands in for it, and gives the same value.
    PortedIdentical,
    /// A `.rhai` port stands in for it, and differs first at this path.
    PortedDiffers(String),
}

/// One build's JavaScript runtime.
pub(crate) struct JsSession<'a> {
    options: &'a JsOptions,
    run_mode: RunMode,
    root: PathBuf,
    /// What 11ty hands an exported function.
    argument: Value,
    runtime: Option<Box<dyn JsRuntime>>,
    /// The runtime stopped (or never started): the build stops with this.
    pub failed: Option<Problem>,
    /// How many files were loaded, for the report.
    pub loads: usize,
    /// Each JavaScript data file seen, and what happened to it.
    pub files: Vec<(PathBuf, JsFileState)>,
    /// Run a ported file too and compare it with its port (doctor).
    pub check_ports: bool,
    /// The names on a JavaScript `this` (11ty's filters and shortcodes),
    /// and Brrrty's filters that run them: given to the runtime when it
    /// starts.
    pub filters: Option<(Vec<String>, JsFilters)>,
    /// The JS config's filters among those names, with their handles in
    /// Node: Node runs them itself.
    pub node_filters: Vec<(String, u32)>,
    /// The names the bundle plugin has there: Node makes its own functions for them.
    pub bundle_this: Vec<String>,
    /// 11ty's own filters Node runs itself, so they never ask Brrrty.
    pub twins: brrrty_js::runtime::Twins,
    /// Set when the runtime asks for the build to be run again (see
    /// [`RuntimeFailure::again`]).
    pub again: Arc<std::sync::atomic::AtomicBool>,
}

/// What loading one JavaScript template or layout gave.
pub(crate) enum JsTemplateLoad {
    Loaded(LoadedTemplate),
    /// 11ty refuses it, or its code threw: the problem names the file.
    Failed(Problem),
    /// No runtime: JavaScript is off, Node is missing, or the runtime
    /// stopped.
    Unavailable,
}

/// What loading one file gave.
pub(crate) enum JsLoad {
    /// Its value, maybe with parts that can't cross.
    Value(Decoded),
    /// It threw: the problem names the file and where.
    Thrown(Problem),
    /// No runtime: JavaScript data is off, Node is missing, or the runtime
    /// stopped. The file is treated as before 0.0.22.
    Unavailable,
}

impl<'a> JsSession<'a> {
    pub fn new(options: &'a JsOptions, run_mode: RunMode, root: &Path, argument: Value) -> Self {
        JsSession {
            options,
            run_mode,
            root: root.to_path_buf(),
            argument,
            runtime: None,
            failed: None,
            loads: 0,
            files: Vec::new(),
            check_ports: false,
            filters: None,
            node_filters: Vec::new(),
            bundle_this: Vec::new(),
            twins: Default::default(),
            again: Arc::default(),
        }
    }

    /// Whether files can run: on, with a Node, and not stopped.
    pub fn on(&self) -> bool {
        self.options.mode == JsData::Node && self.options.start.is_some() && self.failed.is_none()
    }

    /// Why files don't run when JavaScript data is on: no Node, or too old.
    pub fn missing(&self) -> Option<&JsNodeMissing> {
        match (&self.options.mode, &self.options.node) {
            (JsData::Node, Some(Err(m))) => Some(m),
            _ => None,
        }
    }

    fn runtime(&mut self) -> Option<&mut Box<dyn JsRuntime>> {
        if self.runtime.is_none() {
            if !self.on() {
                return None;
            }
            let start = self.options.start.as_ref()?;
            match start(self.run_mode) {
                Ok(mut rt) => match rt.set_argument(&self.argument) {
                    JsResult::Ok(()) => {
                        if let Some((names, f)) = &self.filters {
                            rt.set_filters(f.clone());
                            match rt.template_setup(
                                names,
                                &self.node_filters,
                                &self.bundle_this,
                                &self.twins,
                            ) {
                                JsResult::Ok(()) => {}
                                JsResult::Failed(f) => {
                                    self.stopped(&f, None);
                                    return None;
                                }
                                JsResult::Thrown(JsError { message: why, .. })
                                | JsResult::Refused(Refusal { why, .. }) => {
                                    self.failed = Some(worker_failed(&why));
                                    return None;
                                }
                            }
                        }
                        self.runtime = Some(rt);
                    }
                    JsResult::Thrown(JsError { message: why, .. })
                    | JsResult::Refused(Refusal { why, .. }) => {
                        self.failed = Some(worker_failed(&format!(
                            "Node refused the data argument: {why}"
                        )));
                        return None;
                    }
                    JsResult::Failed(f) => {
                        self.stopped(&f, None);
                        return None;
                    }
                },
                Err(why) => {
                    self.failed = Some(worker_failed(&why));
                    return None;
                }
            }
        }
        self.runtime.as_mut()
    }

    /// The runtime stopped (while it handled `shown`, if it did): nothing more is asked of it.
    /// Where it asks for the build to be run again (see [`RuntimeFailure::again`]), the build
    /// will be. Every request's failure comes here, so none can leave that out.
    fn stopped(&mut self, failure: &RuntimeFailure, shown: Option<&Path>) {
        if failure.again {
            self.again.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let problem = worker_failed_with(failure);
        self.failed = Some(match shown {
            Some(shown) => problem.with_path(shown),
            None => problem,
        });
        self.runtime = None;
    }

    /// Record what happened to `shown`: a later state replaces an earlier
    /// one only when it says more (a throw over a run, a comparison over a
    /// bare port).
    pub fn record(&mut self, shown: &Path, state: JsFileState) {
        match self.files.iter_mut().find(|(f, _)| f == shown) {
            Some((_, s)) => {
                let better = matches!(
                    (&*s, &state),
                    (JsFileState::Ran, JsFileState::Threw)
                        | (
                            JsFileState::Ported,
                            JsFileState::PortedIdentical | JsFileState::PortedDiffers(_),
                        )
                );
                if better {
                    *s = state;
                }
            }
            None => self.files.push((shown.to_path_buf(), state)),
        }
    }

    /// Import `full` (shown as `shown`); call its export when it is a
    /// function and `call` is set.
    pub fn load(&mut self, full: &Path, shown: &Path, call: bool) -> JsLoad {
        let r = self.load_inner(full, shown, call);
        let state = match &r {
            JsLoad::Value(_) => JsFileState::Ran,
            JsLoad::Thrown(_) => JsFileState::Threw,
            JsLoad::Unavailable => JsFileState::NotRun,
        };
        self.record(shown, state);
        r
    }

    /// Where `full` waited as it was loaded ([`JsRuntime::waited`]).
    pub fn waited(&mut self, full: &Path) -> DataWait {
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        self.runtime().map_or(DataWait::None, |rt| rt.waited(&full))
    }

    /// See [`JsRuntime::made_anew`].
    pub fn made_anew(&mut self, full: &Path) -> bool {
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        self.runtime().is_some_and(|rt| rt.made_anew(&full))
    }

    /// Compare a ported file with the value of its port (doctor only).
    pub fn check_port(&mut self, full: &Path, shown: &Path, port: Option<&Value>) {
        if !self.check_ports || !self.on() {
            self.record(shown, JsFileState::Ported);
            return;
        }
        let state = match (self.load_inner(full, shown, true), port) {
            (JsLoad::Value(d), Some(port)) => match first_inexact(&d) {
                Some((at, _)) => JsFileState::PortedDiffers(path_text(&at)),
                None => match first_difference(&d.value, port, &mut Vec::new()) {
                    None => JsFileState::PortedIdentical,
                    Some((at, how)) => {
                        JsFileState::PortedDiffers(format!("{} ({how})", path_text(&at)))
                    }
                },
            },
            _ => JsFileState::Ported,
        };
        self.record(shown, state);
    }

    fn load_inner(&mut self, full: &Path, shown: &Path, call: bool) -> JsLoad {
        let Some(rt) = self.runtime() else {
            return JsLoad::Unavailable;
        };
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        let r = rt.load(&full, call);
        self.loads += 1;
        match r {
            JsResult::Ok(d) => JsLoad::Value(d),
            JsResult::Thrown(e) => JsLoad::Thrown(thrown_problem(&e, shown, &self.root)),
            JsResult::Refused(r) => {
                JsLoad::Thrown(Problem::error(codes::JS_DATA_VALUE, r.why).with_path(shown))
            }
            JsResult::Failed(f) => {
                self.stopped(&f, Some(shown));
                JsLoad::Unavailable
            }
        }
    }

    /// Evaluate the `---js` front matter `code` of `full` (shown as `shown`), as 11ty does.
    /// `None`: JavaScript can't run.
    pub fn front_matter(
        &mut self,
        code: &str,
        full: &Path,
        shown: &Path,
        input_path: &str,
    ) -> Option<Result<crate::frontmatter::Data, Problem>> {
        let rt = self.runtime()?;
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        let r = rt.front_matter(code, &full, input_path);
        self.loads += 1;
        match r {
            JsResult::Ok(d) => Some(match d.value {
                Value::Object(map) => Ok(Arc::unwrap_or_clone(map)),
                _ => Ok(crate::frontmatter::Data::new()),
            }),
            JsResult::Thrown(e) => Some(Err(thrown_problem(&e, shown, &self.root)
                .with_help("11ty stops the whole build on front matter that throws"))),
            JsResult::Refused(r) => Some(Err(
                Problem::error(codes::JS_DATA_VALUE, r.why).with_path(shown)
            )),
            JsResult::Failed(f) => {
                self.stopped(&f, Some(shown));
                None
            }
        }
    }

    /// Parse the YAML front matter `text` of `full` (shown as `shown`) with the config's
    /// `engines.yaml.parse`. `None`: JavaScript can't run.
    pub fn front_matter_yaml(
        &mut self,
        text: &str,
        full: &Path,
        shown: &Path,
        input_path: &str,
    ) -> Option<Result<crate::frontmatter::Data, Problem>> {
        let rt = self.runtime()?;
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        let r = rt.front_matter_yaml(text, &full, input_path);
        self.loads += 1;
        match r {
            JsResult::Ok(d) => Some(match d.value {
                Value::Object(map) => Ok(Arc::unwrap_or_clone(map)),
                _ => Ok(crate::frontmatter::Data::new()),
            }),
            JsResult::Thrown(e) => Some(Err(thrown_problem(&e, shown, &self.root).with_help(
                "11ty stops the whole build when the config's yaml front matter parser throws",
            ))),
            JsResult::Refused(r) => Some(Err(
                Problem::error(codes::JS_DATA_VALUE, r.why).with_path(shown)
            )),
            JsResult::Failed(f) => {
                self.stopped(&f, Some(shown));
                None
            }
        }
    }

    /// Load the JavaScript template or layout `full` (shown as `shown`):
    /// its instance stays in the runtime, its data comes back.
    pub fn load_template(&mut self, full: &Path, shown: &Path, layout: bool) -> JsTemplateLoad {
        self.load_template_as(full, shown, layout, None)
    }

    /// [`JsSession::load_template`] for a file of a custom extension (`addExtension`): the
    /// extension and the file's content without its front matter.
    pub fn load_custom_template(
        &mut self,
        full: &Path,
        shown: &Path,
        ext: &str,
        content: &str,
        layout: bool,
    ) -> JsTemplateLoad {
        self.load_template_as(full, shown, layout, Some((ext, content)))
    }

    fn load_template_as(
        &mut self,
        full: &Path,
        shown: &Path,
        layout: bool,
        custom: Option<(&str, &str)>,
    ) -> JsTemplateLoad {
        let Some(rt) = self.runtime() else {
            return JsTemplateLoad::Unavailable;
        };
        let full = full.canonicalize().unwrap_or_else(|_| full.to_path_buf());
        let r = match custom {
            Some((ext, content)) => rt.load_custom_template(&full, ext, content, layout),
            None => rt.load_template(&full, layout),
        };
        self.loads += 1;
        match r {
            JsResult::Ok(t) => JsTemplateLoad::Loaded(t),
            JsResult::Thrown(e) if e.invalid => JsTemplateLoad::Failed(
                Problem::error(codes::JS_TEMPLATE_INVALID, e.message)
                    .with_path(shown)
                    .with_help("11ty stops the whole build here. Export a function, a class with `render`, or an object with `render` and `data`."),
            ),
            JsResult::Thrown(e) => JsTemplateLoad::Failed(
                thrown_problem(&e, shown, &self.root)
                    .with_help(format!(
                        "11ty stops the whole build on this template.{}",
                        stack_help(&e, &self.root)
                    )),
            ),
            JsResult::Refused(r) => JsTemplateLoad::Failed(
                Problem::error(codes::JS_DATA_VALUE, r.why).with_path(shown),
            ),
            JsResult::Failed(f) => {
                self.stopped(&f, Some(shown));
                JsTemplateLoad::Unavailable
            }
        }
    }

    /// The global data files' values a later file changed, as they are now
    /// (absolute file, value): what 11ty's pages see.
    pub fn loads_changed(&mut self) -> Vec<(PathBuf, Decoded)> {
        let Some(rt) = self.runtime.as_mut() else {
            return Vec::new();
        };
        match rt.loads_changed() {
            JsResult::Ok(list) => list,
            JsResult::Failed(f) => {
                self.stopped(&f, None);
                Vec::new()
            }
            JsResult::Thrown(e) => {
                self.failed = Some(worker_failed(&e.message));
                Vec::new()
            }
            JsResult::Refused(r) => {
                self.failed = Some(worker_failed(&r.why));
                Vec::new()
            }
        }
    }

    /// Start the runtime now, when no data file has: the JS config's
    /// functions are in it, and pages call them.
    pub fn start(&mut self) {
        let _ = self.runtime();
    }

    /// Set up the config's markdown library before any page's call (see
    /// [`JsRuntime::markdown_setup`]).
    pub fn set_up_markdown(&mut self, library: FnHandle) {
        let Some(rt) = self.runtime() else {
            return;
        };
        match rt.markdown_setup(library) {
            JsResult::Ok(()) => {}
            JsResult::Failed(f) => self.stopped(&f, None),
            JsResult::Thrown(JsError { message: why, .. })
            | JsResult::Refused(Refusal { why, .. }) => self.failed = Some(worker_failed(&why)),
        }
    }

    /// Hand the runtime over for the pages to call the functions in the
    /// data: `None` when no file ran.
    pub fn take_calls(&mut self) -> Option<Arc<JsCalls>> {
        let mut runtime = self.runtime.take()?;
        match runtime.begin_calls() {
            JsResult::Ok(()) => {}
            JsResult::Failed(f) => {
                self.stopped(&f, None);
                return None;
            }
            JsResult::Refused(Refusal { why, .. }) => {
                self.failed = Some(
                    Problem::error(codes::JS_DATA_IMPURE, why).with_help(
                        "Change a copy instead: a data file that sorts, adds to or sets something on another file's value gives pages that depend on the order 11ty loads files. Nothing was written.",
                    ),
                );
                return None;
            }
            JsResult::Thrown(JsError { message: why, .. }) => {
                self.failed = Some(worker_failed(&why));
                return None;
            }
        }
        Some(Arc::new(JsCalls {
            runtime: Mutex::new(Some(runtime)),
            root: self.root.clone(),
            failed: Mutex::new(None),
            impure: Mutex::new(Vec::new()),
            filters: Mutex::new(None),
            again: self.again.clone(),
            next_page: Default::default(),
            pure: Default::default(),
            asking: Default::default(),
            waiting: Default::default(),
            stage: Default::default(),
            checks_order: Default::default(),
            safe_strings: Default::default(),
            kept: Default::default(),
            prints: Default::default(),
        }))
    }

    /// Every file the data's code read or loaded, relative to the project
    /// folder where it is inside it.
    pub fn reads(&mut self) -> Vec<PathBuf> {
        let hooks = matches!(&self.options.node, Some(Ok(n)) if n.load_hooks);
        let root = self.root.clone();
        let Some(rt) = self.runtime.as_mut() else {
            return Vec::new();
        };
        reads_of(rt.as_mut(), &root, hooks)
    }
}

fn reads_of(rt: &mut dyn JsRuntime, root: &Path, hooks: bool) -> Vec<PathBuf> {
    {
        let root_dir = root.to_path_buf();
        let root = root_dir.canonicalize().unwrap_or_else(|_| root_dir.clone());
        let mut out: Vec<PathBuf> = match rt.reads() {
            JsResult::Ok(paths) => paths
                .into_iter()
                .map(|p| p.strip_prefix(&root).map(Path::to_path_buf).unwrap_or(p))
                .collect(),
            _ => Vec::new(),
        };
        // A Node without module load hooks (before 22.15) can't say which ES
        // modules loaded: then `node_modules` and every project script count.
        if !hooks {
            out.extend(coarse_reads(&root_dir));
        }
        out
    }
}

/// The runtime once the data files have run: the pages call the functions
/// in the data through it, from any render thread, one request at a time.
pub(crate) struct JsCalls {
    runtime: Mutex<Option<Box<dyn JsRuntime>>>,
    root: PathBuf,
    /// The runtime stopped: the build stops with this.
    failed: Mutex<Option<Problem>>,
    /// Functions that gave different results for the same data: every
    /// page's result from them may differ from 11ty's, so nothing is
    /// written.
    impure: Mutex<Vec<Problem>>,
    /// The filters a JavaScript template calls on `this`, by name.
    filters: Mutex<Option<JsFilters>>,
    /// The runtime asked for the build to be run again (see
    /// [`RuntimeFailure::again`]).
    again: Arc<std::sync::atomic::AtomicBool>,
    /// The next page id for [`JsCalls::open_page`].
    next_page: std::sync::atomic::AtomicU64,
    /// What pure functions returned for plain arguments (see [`PureMemo`]).
    pure: Mutex<PureMemo>,
    /// The calls being made whose answer goes to [`PureMemo::tried`].
    asking: Asking,
    /// How many calls are waiting for their answer.
    waiting: std::sync::atomic::AtomicU32,
    /// The pages being rendered.
    stage: Mutex<Stage>,
    /// See [`JsRuntime::checks_order`].
    checks_order: std::sync::OnceLock<bool>,
    safe_strings: std::sync::OnceLock<bool>,
    /// What proven functions gave in the builds before, where that is kept.
    kept: std::sync::OnceLock<Option<KeptCalls>>,
    /// See [`JsRuntime::print_of`]: a hash of it for each function asked about, and for its calls with
    /// a `Date`.
    prints: Mutex<HashMap<(FnHandle, bool), Option<kept::Print>>>,
}

/// Calls being made, by [`hash_of`]. The pages go through the orders they are tried in side by side,
/// so many ask the same at once: one makes the call, and the others wait for what it gives.
#[derive(Default)]
struct Asking {
    now: Mutex<HashSet<u64>>,
    done: Condvar,
}

/// A call noted in [`Asking`] until this is dropped, however the call ends.
struct AskingGuard<'a>(&'a Asking, u64);

impl Asking {
    /// Note the call `key`. When another thread is making it, wait for that instead: `None`.
    fn start(&self, key: u64) -> Option<AskingGuard<'_>> {
        let mut now = lock(&self.now);
        if now.insert(key) {
            return Some(AskingGuard(self, key));
        }
        // Only so long: should that thread have to wait for this one, the call is made twice.
        let most = std::time::Duration::from_secs(2);
        drop(
            self.done
                .wait_timeout_while(now, most, |now| now.contains(&key)),
        );
        None
    }
}

impl Drop for AskingGuard<'_> {
    fn drop(&mut self) {
        lock(&self.0.now).remove(&self.1);
        self.0.done.notify_all();
    }
}

/// Results of functions known to be pure (see [`Purity`]), by function and arguments: the same
/// call gives the same result and changes nothing, so it isn't sent to the runtime again.
#[derive(Default)]
struct PureMemo {
    /// What is known of each function asked about.
    known: HashMap<FnHandle, Purity>,
    /// The calls of those that are [`Purity::Unproven`].
    unproven: HashMap<FnHandle, Unproven>,
    /// One of those has been looked at, so the debugger has been on.
    looked_at_one: bool,
    /// Those looked at: what came of it is in `known`.
    looked_at: HashSet<FnHandle>,
    /// What answering at once would have saved on the calls of all of them.
    trips: Trips,
    /// Whether the order check leaves each transform asked about out.
    skipped: HashMap<FnHandle, bool>,
    results: HashMap<PureCall, Decoded>,
    /// What calls that read the clock gave, and when each was made. Only where no order check follows
    /// the times they read (see [`SAME_TIME`]).
    timed: HashMap<PureCall, (Instant, Decoded)>,
    /// What the large values among the arguments and results hold.
    looks: ByAddress<Look>,
    /// The ids the keys name the large values among the arguments by.
    ids: ContentIds,
    /// What each function asked about reads of its `this` (see [`JsRuntime::reads_of_this`]).
    of_this: HashMap<FnHandle, Option<Arc<ThisReads>>>,
    /// Which of a template's variables each function asked about reads (see
    /// [`JsRuntime::reads_of_ctx`]).
    of_ctx: HashMap<FnHandle, Option<Vec<String>>>,
    /// The computed functions asked about that Brrrty can work out by itself.
    plain: HashMap<FnHandle, Option<Arc<super::plain::Body>>>,
    /// Whether each proven function asked about only gives its argument as JSON (see
    /// [`JsRuntime::only_gives_json`]).
    only_json: HashMap<FnHandle, bool>,
    /// What calls gave while pages were tried with several `collections`
    /// (see [`brrrty_js::traps::TryGuard`]), with the arguments, which stay alive so that
    /// no other value takes their address.
    tried: HashMap<SameCall, (Vec<Value>, Decoded)>,
    /// The last different lists and objects each function gave in those calls. A menu sorted from a
    /// list in many orders is mostly the same: the renders then have the same one, and what they do
    /// with it needn't be done again.
    gave: HashMap<FnHandle, VecDeque<Value>>,
}

/// For how long a proven function's answer that follows the time is given again to the same call: today's
/// date in the header of every page. The time a page is made at differs by far more from one build to the
/// next, and on a fast machine all pages are made within as long.
const SAME_TIME: Duration = Duration::from_millis(10);

impl PureMemo {
    /// What the call `key` gave before, where it would give the same now. Renders of one page that are
    /// compared all get the time that the one they are compared with did.
    fn answer(&self, key: &PureCall) -> Option<&Decoded> {
        let timed = || {
            if traps::trying().is_some() {
                return None;
            }
            let (made, d) = self.timed.get(key)?;
            (made.elapsed() < SAME_TIME).then_some(d)
        };
        self.results.get(key).or_else(timed)
    }
}

/// How many of them are kept of each function.
const MOST_GAVE: usize = 8;

/// `v`, which a function gave, or the same it `gave` before. Only a render that is compared is handed
/// that one (`compared`): the kept one is to tell two lists apart where 11ty does.
fn given_before(gave: &mut VecDeque<Value>, v: Value, compared: bool) -> Value {
    if !matches!(v, Value::Array(_) | Value::Object(_)) {
        return v;
    }
    if let Some(before) = gave.iter().find(|b| traps::identical(b, &v)) {
        return if compared { before.clone() } else { v };
    }
    if gave.len() == MOST_GAVE {
        gave.pop_front();
    }
    gave.push_back(v.clone());
    v
}

/// A call of a pure function as a key: the function, what becomes of its promise and of a
/// `SafeString` it gives ([`This::safe_string`]), its arguments, and which of them are
/// `SafeString`s.
type PureCall = (FnHandle, Settle, &'static str, Vec<PlainArg>, Vec<usize>);

/// `JSON.stringify` of the first of `args`, a text, a number, a boolean or `null`. `None` for any
/// other, or where another argument isn't one of those.
fn json_of(args: &[Value]) -> Option<String> {
    let bare = |v: &Value| {
        matches!(
            v,
            Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null
        )
    };
    if !args.iter().all(bare) {
        return None;
    }
    brrrty_js::json_of_bare(args.first()?)
}

/// What a call gave before, for the template that makes it again.
fn given_again(d: &Decoded) -> Value {
    if d.safe {
        brrrty_js::functions::mark_safe_result();
    }
    d.value.clone()
}

/// The calls so far of a function that is [`Purity::Unproven`].
#[derive(Default)]
struct Unproven {
    /// Hashes of the different ones.
    seen: HashSet<u64>,
    /// How many were made before, which the proof would have saved.
    repeats: u32,
    /// What the quickest call took.
    quickest: Option<Duration>,
    /// What answering its calls at once would have saved.
    trips: Trips,
    /// What its calls gave: answers to keep once it is proven.
    gave: Vec<Given>,
}

/// What a call gave before its function was proven.
struct Given {
    call: PureCall,
    /// How many `Date`s it was given.
    dates: usize,
    answer: kept::Answer,
}

/// What calls that aren't proven cost over ones that are. Where the order check is off, those are
/// answered at once, with nothing looked at before or after them, whatever their arguments. Where it
/// is on, a call that was made before isn't made at all, nor run again by the check. One that wasn't is
/// made all the same, but what a proven function gives it is kept for the next build.
#[derive(Clone, Copy, Default)]
struct Trips {
    /// On all calls so far.
    saves: Duration,
    /// On those since the pages of `stage` began.
    here: Duration,
    stage: u32,
}

/// The pages being rendered: their content, then their layouts.
#[derive(Clone, Copy, Default)]
struct Stage {
    number: u32,
    pages: usize,
    begun: usize,
}

/// A call that took longer than this found Node busy with something else.
const LONGEST_TRIP: Duration = Duration::from_micros(100);

/// With fewer pages begun, they say little about the others.
const LEAST_PAGES: usize = 16;

impl Trips {
    /// Note a call that took `trip`. About half of it is what an answer at once does without. With
    /// `replayed`, the call is one that was made before, and the order check runs it again: that is
    /// all of the trip, and in each of the check's two Nodes about half of one.
    fn note(&mut self, trip: Duration, replayed: bool, stage: Stage) {
        let trip = trip.min(LONGEST_TRIP);
        let saves = if replayed { trip * 2 } else { trip / 2 };
        self.saves += saves;
        if self.stage != stage.number {
            (self.stage, self.here) = (stage.number, Duration::ZERO);
        }
        self.here += saves;
    }

    /// Whether a proof that takes `proof` pays: it would have by now, or it will twice over if the
    /// pages still to come make as many calls as those before.
    fn pay(&self, proof: Duration, stage: Stage) -> bool {
        let to_come = stage.pages.saturating_sub(stage.begun) as f64;
        self.saves >= proof
            || self.stage == stage.number
                && stage.begun >= LEAST_PAGES
                && self.here.as_secs_f64() * to_come / stage.begun as f64
                    >= 2.0 * proof.as_secs_f64()
    }
}

/// With fewer calls made again the proof waits, however long they took: the first of a build find
/// Node busy with much else.
const LEAST_REPEATS: u32 = 16;

impl Unproven {
    /// Note a call. Whether the proof, which takes `proof`, would have paid by now: the calls it
    /// would have saved took as long.
    /// Also whether the call was made before.
    fn pays(&mut self, call: &PureCall, proof: Duration) -> (bool, bool) {
        let again = !self.seen.insert(hash_of(call));
        if !again {
            return (proof.is_zero(), again);
        }
        self.repeats += 1;
        let pays = proof.is_zero()
            || self.repeats >= LEAST_REPEATS
                && self.quickest.is_some_and(|q| q * self.repeats >= proof);
        (pays, again)
    }

    /// Note that a call was answered after `waited`, with `at_once` calls on their way. Node runs
    /// one at a time, so it waited for the others too. What the call itself took of that.
    fn took(&mut self, waited: Duration, at_once: u32) -> Duration {
        let call = waited / at_once.max(1);
        self.quickest = Some(self.quickest.map_or(call, |q| q.min(call)));
        call
    }
}

/// About what a proof that needs a function's file takes: V8's debugger goes over every script Node
/// has loaded. It does that for the first one only (not `later`): the rest is parsing the file, if it
/// is another. `BRRRTY_JS_PROOF_MS` is for the tests.
fn proof_takes(later: bool) -> Duration {
    static TAKES: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    let first = *TAKES.get_or_init(|| {
        let ms = std::env::var("BRRRTY_JS_PROOF_MS").ok();
        Duration::from_millis(ms.and_then(|ms| ms.parse().ok()).unwrap_or(40))
    });
    if later { first / 20 } else { first }
}

/// A call as a key: another with an equal one gets the very same values.
#[derive(Hash, PartialEq, Eq)]
struct SameCall {
    f: FnHandle,
    settle: Settle,
    safe_args: Vec<usize>,
    /// What the function reads of its `this`: the values of `this.page` it names.
    this: Vec<(String, SameValue)>,
    args: Vec<SameValue>,
}

/// A value as a key: a list or an object by its address.
#[derive(Hash, PartialEq, Eq)]
enum SameValue {
    Plain(PlainArg),
    At(usize),
}

fn hash_of(key: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(key)
}

fn same_value(v: &Value) -> Option<SameValue> {
    match v {
        Value::Array(a) => Some(SameValue::At(Arc::as_ptr(a) as usize)),
        Value::Object(o) => Some(SameValue::At(Arc::as_ptr(o) as usize)),
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            plain_key(v, &ByAddress::default(), &mut ContentIds::default()).map(SameValue::Plain)
        }
        Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => None,
    }
}

/// Whether `v` is a function or an instance of a class of the site's, or holds one `depth` lists
/// or objects down.
fn holds_code(v: &Value, depth: u8) -> bool {
    match v {
        Value::Function(_) | Value::Printable(_) => true,
        Value::Refused(r) => r.kept.is_some(),
        Value::Array(a) => depth > 0 && a.iter().any(|v| holds_code(v, depth - 1)),
        Value::Object(o) => depth > 0 && o.values().any(|v| holds_code(v, depth - 1)),
        Value::Map(m) => depth > 0 && m.iter().any(|(_, v)| holds_code(v, depth - 1)),
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_)
        | Value::Url(_) => false,
    }
}

/// Whether `v` is something JavaScript tells from another that holds the same: anything but a
/// text, a number, a boolean, `null` and `undefined`.
fn has_identity(v: &Value) -> bool {
    !matches!(
        v,
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

/// A plain argument as a key: numbers by their bits, so `-0` and `NaN` stay themselves.
#[derive(Hash, PartialEq, Eq)]
pub(super) enum PlainArg {
    Undefined,
    Null,
    Bool(bool),
    Number(u64),
    String(Arc<str>),
    /// A `Date` by its time, which is all of it that crosses.
    Date(u64),
    /// An array of plain values, in order.
    Array(Vec<PlainArg>),
    /// An object of plain values, in key order.
    Object(Vec<(Arc<str>, PlainArg)>),
    /// A [`LARGE`] array or object of plain values, by the id of what it holds (see
    /// [`ContentIds`]).
    Large(u64),
}

/// An id for what each large value in a key holds: equal values have one id, wherever they are.
/// Every item of a collection holds the site's whole data, which is too much to copy into each
/// key, so a value is copied once for each content, its large children by their ids, and read
/// once for each address.
#[derive(Default)]
struct ContentIds {
    /// The ids given, by content: an [`PlainArg::Array`] or a [`PlainArg::Object`].
    of: HashMap<PlainArg, u64>,
    /// The id of each live value asked about.
    at: ByAddress<u64>,
}

#[cfg(test)]
thread_local! {
    /// How many values the checks of a call's arguments and result looked at.
    static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a value holds.
#[derive(Clone, Copy)]
struct Look {
    /// How many values, itself included; one held twice counts twice.
    values: usize,
    /// How many of them are `Date`s.
    dates: usize,
    /// Whether all of them are plain or `Date`s. The counts end at the first that isn't.
    plain: bool,
}

impl Look {
    const NOTHING: Look = Look {
        values: 0,
        dates: 0,
        plain: true,
    };

    fn and(self, other: Look) -> Look {
        Look {
            values: self.values.saturating_add(other.values),
            dates: self.dates.saturating_add(other.dates),
            plain: self.plain && other.plain,
        }
    }
}

/// Look through `v`, and only once through each large value in it for as long as that lives.
fn look(v: &Value, looks: &mut ByAddress<Look>) -> Look {
    #[cfg(test)]
    VISITS.with(|n| n.set(n.get() + 1));
    let one = Look {
        values: 1,
        ..Look::NOTHING
    };
    match v {
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            one
        }
        Value::Date(_) => Look { dates: 1, ..one },
        Value::Array(items) => look_inside(v, items.iter(), looks),
        // Reading a key it lacks is refused, and one that holds the same and lacks none isn't: a call
        // with the one says nothing of a call with the other.
        Value::Object(map) if traps::withheld_keys(map).is_some() => Look {
            plain: false,
            ..one
        },
        Value::Object(map) => look_inside(v, map.values(), looks),
        Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => Look {
            plain: false,
            ..one
        },
    }
}

fn look_inside<'a>(
    v: &Value,
    values: impl Iterator<Item = &'a Value>,
    looks: &mut ByAddress<Look>,
) -> Look {
    if let Some(known) = address(v).and_then(|at| looks.get(at)) {
        return *known;
    }
    let mut all = Look {
        values: 1,
        ..Look::NOTHING
    };
    for x in values {
        all = all.and(look(x, looks));
        if !all.plain {
            break;
        }
    }
    if all.values >= LARGE {
        looks.keep(v, all);
    }
    all
}

fn look_through(args: &[Value], looks: &mut ByAddress<Look>) -> Look {
    args.iter()
        .fold(Look::NOTHING, |all, a| all.and(look(a, looks)))
}

/// `a` as a key, its large parts (those [`look`] kept an answer for) by the id of what they hold.
/// `None` when it isn't plain or a `Date`.
fn plain_key(a: &Value, looks: &ByAddress<Look>, ids: &mut ContentIds) -> Option<PlainArg> {
    #[cfg(test)]
    VISITS.with(|n| n.set(n.get() + 1));
    let Some(at) = address(a).filter(|at| looks.get(*at).is_some()) else {
        return content_key(a, looks, ids);
    };
    if let Some(id) = ids.at.get(at) {
        return Some(PlainArg::Large(*id));
    }
    let content = content_key(a, looks, ids)?;
    let next = ids.of.len() as u64;
    let id = *ids.of.entry(content).or_insert(next);
    ids.at.keep(a, id);
    Some(PlainArg::Large(id))
}

/// What `a` holds, as [`plain_key`] has it.
fn content_key(a: &Value, looks: &ByAddress<Look>, ids: &mut ContentIds) -> Option<PlainArg> {
    match a {
        Value::Undefined => Some(PlainArg::Undefined),
        Value::Null => Some(PlainArg::Null),
        Value::Bool(b) => Some(PlainArg::Bool(*b)),
        Value::Number(n) => Some(PlainArg::Number(n.to_bits())),
        Value::String(s) => Some(PlainArg::String(s.clone())),
        Value::Array(items) => items
            .iter()
            .map(|v| plain_key(v, looks, ids))
            .collect::<Option<Vec<_>>>()
            .map(PlainArg::Array),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| Some((Arc::from(k.as_str()), plain_key(v, looks, ids)?)))
            .collect::<Option<Vec<_>>>()
            .map(PlainArg::Object),
        Value::Date(d) => Some(PlainArg::Date(d.millis().to_bits())),
        Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => None,
    }
}

/// The variable that a [`Purity::LooksUp`] function gives when called with `this` and `args`.
/// `None` when the call may do something else: it isn't a Nunjucks filter's with the variables
/// at hand, or reading that name there refuses or finds more than the variables.
fn looked_up(this: This<'_>, args: &[Value]) -> Option<Value> {
    let This::Nunjucks(n) = this else {
        return None;
    };
    let vars = n
        .vars
        .sent()
        .filter(|_| n.kind == VarsThis::NunjucksFilter)?;
    let Some(Value::String(name)) = args.first() else {
        return None;
    };
    // `collections` is followed by what reads it, and these an object has without being set.
    let other = matches!(
        &**name,
        "collections" | "constructor" | "toString" | "toLocaleString" | "valueOf"
    ) || matches!(
        &**name,
        "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable"
    ) || name.starts_with("__");
    if other || vars.withheld().iter().any(|(n, _)| **n == **name) {
        return None;
    }
    Some(
        vars.values()
            .get(&**name)
            .cloned()
            .unwrap_or(Value::Undefined),
    )
}

/// Whether a result is plain data (text, a `SafeString`'s too, numbers, booleans, null, and arrays and objects of those):
/// `looks` keeps what its large parts hold.
fn plain_result(d: &Decoded, looks: &mut ByAddress<Look>) -> bool {
    if !d.is_exact() || d.buffer || matches!(d.value, Value::Undefined) {
        return false;
    }
    let found = look(&d.value, looks);
    found.plain && found.dates == 0
}

/// A runtime winding down (see [`JsCalls::close`]); dropping it waits.
pub(crate) struct Closing(Option<std::thread::JoinHandle<()>>);

impl Drop for Closing {
    fn drop(&mut self) {
        if let Some(t) = self.0.take() {
            let _ = t.join();
        }
    }
}

/// Runs one of Brrrty's filters for a JavaScript template: `(name,
/// arguments)`, the first argument the filter's input. `Err` is why the
/// render is refused.
pub(crate) type JsFilters = brrrty_js::runtime::Filters;

thread_local! {
    static CALLS: RefCell<Option<Arc<JsCalls>>> = const { RefCell::new(None) };
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The runtime the pages on this thread call functions through, if any.
pub(crate) fn calls() -> Option<Arc<JsCalls>> {
    CALLS.with(|c| c.borrow().clone())
}

/// The pages of a stage of the build, `pages` of them, are about to render.
pub(crate) fn pages_begin(pages: usize) {
    if let Some(c) = calls() {
        // Only the first stage: none of the pages' calls has been made.
        if lock(&c.stage).number == 0
            && let Some(rt) = lock(&c.runtime).as_mut()
        {
            rt.pages_begin();
        }
        let mut stage = lock(&c.stage);
        *stage = Stage {
            number: stage.number + 1,
            pages,
            begun: 0,
        };
    }
}

/// One of them begins.
pub(crate) fn page_begins() {
    if let Some(c) = calls() {
        lock(&c.stage).begun += 1;
    }
}

impl JsCalls {
    /// Make `calls` the runtime for this thread's pages (and its template
    /// engines), or none.
    pub fn install_here(calls: Option<Arc<JsCalls>>) {
        brrrty_js::functions::set(Some(match &calls {
            Some(c) => c.clone() as Arc<dyn Caller>,
            None => Arc::new(NoCalls),
        }));
        let before = CALLS.with(|c| std::mem::replace(&mut *c.borrow_mut(), calls));
        drop(before);
    }

    /// Why the build must stop: the runtime stopped, or a function kept
    /// state between calls.
    pub fn stop_problems(&self) -> Vec<Problem> {
        let mut out: Vec<Problem> = lock(&self.failed).iter().cloned().collect();
        out.extend(lock(&self.impure).iter().cloned());
        out
    }

    /// Stops the build where a computed function's list or object changed after its call and a page
    /// shows its key, as `shown` tells (see [`JsRuntime::returned_changed`]).
    pub fn check_returned(&self, shown: impl FnOnce(&[(String, String)]) -> Option<String>) {
        let JsResult::Ok(changed) = self.with(|rt| rt.returned_changed()) else {
            return;
        };
        if changed.is_empty() {
            return;
        }
        if let Some(why) = shown(&changed) {
            self.note_refusal(&Refusal { why, impure: true });
        }
    }

    /// Run the replay check (see [`JsRuntime::verify`]): when a call's
    /// result depended on the calls before it, the build stops.
    ///
    /// `texts` are the templates the build loaded, which may name what a call
    /// added to a built-in prototype; `hooks` is [`Self::reads`]'s.
    /// `left` and the result are as in [`JsRuntime::verify_with`].
    pub fn verify(&self, left: &[u64], texts: Option<&TemplateTexts>, hooks: bool) -> Vec<u64> {
        let root = self
            .root
            .canonicalize()
            .unwrap_or_else(|_| self.root.clone());
        let r = self.with(|rt| {
            rt.verify_with(left, &|added, reads| {
                let mut reads = reads.to_vec();
                if !hooks {
                    reads.extend(coarse_reads(&root));
                }
                crate::texts::who_names(texts, &root, added, &reads)
            })
        });
        match r {
            JsResult::Ok(other) => return other,
            JsResult::Refused(r) => {
                self.note_refusal(&Refusal { impure: true, ..r });
            }
            JsResult::Thrown(_) | JsResult::Failed(_) => {}
        }
        left.to_vec()
    }

    /// See [`JsRuntime::data_done`].
    pub fn data_done(&self) {
        if let Some(rt) = lock(&self.runtime).as_mut() {
            rt.data_done();
        }
    }

    /// See [`JsRuntime::item_write_seen`].
    pub fn item_write_seen(&self, why: &str) {
        self.with(|rt| rt.item_write_seen(why));
    }

    /// See [`JsRuntime::contents_done`].
    pub fn contents_done(&self) {
        if let Some(rt) = lock(&self.runtime).as_mut() {
            rt.contents_done();
        }
    }

    /// See [`JsRuntime::can_plan`].
    pub fn can_plan(&self, units: &[u64]) -> bool {
        (lock(&self.runtime).as_mut()).is_some_and(|rt| rt.can_plan(units))
    }

    /// See [`JsRuntime::check_planned`].
    pub fn check_planned(&self) -> Option<Vec<u64>> {
        lock(&self.runtime).as_mut()?.check_planned()
    }

    /// See [`JsRuntime::waited`].
    pub fn computed_waited(&self) -> bool {
        lock(&self.runtime)
            .as_ref()
            .is_some_and(|rt| rt.computed_waited())
    }

    /// See [`JsRuntime::computed_read_late`].
    pub fn computed_read_late(&self) -> bool {
        lock(&self.runtime)
            .as_ref()
            .is_some_and(|rt| rt.computed_read_late())
    }

    /// See [`JsRuntime::starts_again`].
    pub fn starts_again(&self, orders: Vec<Vec<usize>>) {
        if let Some(rt) = lock(&self.runtime).as_mut() {
            rt.starts_again(orders);
        }
    }

    /// See [`JsRuntime::starts`].
    pub fn starts(&self, orders: Vec<Vec<usize>>) {
        if let Some(rt) = lock(&self.runtime).as_mut() {
            rt.starts(orders);
        }
    }

    /// Every file the data's code read so far.
    pub fn reads(&self, hooks: bool) -> Vec<PathBuf> {
        match lock(&self.runtime).as_mut() {
            Some(rt) => reads_of(rt.as_mut(), &self.root, hooks),
            None => Vec::new(),
        }
    }

    /// See [`JsRuntime::loaded`].
    pub fn loaded(&self) -> Option<Vec<PathBuf>> {
        lock(&self.runtime).as_mut()?.loaded()
    }

    /// Stop the runtime, on a thread of its own: nothing more is asked of
    /// it, and the build goes on (writing the pages) while it winds down.
    /// The guard waits for it.
    pub fn close(&self) -> Closing {
        let rt = lock(&self.runtime).take();
        Closing(rt.and_then(|rt| {
            std::thread::Builder::new()
                .name("brrrty-js-close".into())
                .spawn(move || drop(rt))
                .ok()
        }))
    }

    /// The runtime, for one request. A request takes tens of microseconds
    /// and the render threads queue for it, so one of them looks for its
    /// turn a little while before it sleeps: waking a sleeping thread
    /// costs more than most requests take.
    fn take_turn(&self) -> MutexGuard<'_, Option<Box<dyn JsRuntime>>> {
        static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        use std::sync::atomic::Ordering;
        if let Ok(rt) = self.runtime.try_lock() {
            return rt;
        }
        if LOOKING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            let start = std::time::Instant::now();
            let found = loop {
                if let Ok(rt) = self.runtime.try_lock() {
                    break Some(rt);
                }
                if start.elapsed() > std::time::Duration::from_micros(200) {
                    break None;
                }
                std::hint::spin_loop();
            };
            LOOKING.store(false, Ordering::Release);
            if let Some(rt) = found {
                return rt;
            }
        }
        lock(&self.runtime)
    }

    /// One request, or the problem for a runtime that already stopped.
    fn with<T>(&self, f: impl FnOnce(&mut dyn JsRuntime) -> JsResult<T>) -> JsResult<T> {
        traps::count_made();
        traps::note_asked(None);
        let mut rt = self.take_turn();
        let Some(r) = rt.as_mut() else {
            return JsResult::Failed(RuntimeFailure {
                message: "JavaScript data stopped earlier in this build".into(),
                stderr_tail: Vec::new(),
                stopped: false,
                again: false,
            });
        };
        let out = f(r.as_mut());
        if let JsResult::Failed(failure) = &out {
            if failure.again {
                self.again.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            *rt = None;
            let mut failed = lock(&self.failed);
            if failed.is_none() {
                *failed = Some(worker_failed_with(failure));
            }
        }
        out
    }

    fn note_refusal(&self, r: &Refusal) -> Problem {
        let code = if r.impure {
            codes::JS_DATA_IMPURE
        } else {
            codes::JS_DATA_FUNCTION
        };
        let p = Problem::error(code, r.why.clone());
        if r.impure {
            let p = p.clone().with_help(IMPURE_HELP);
            let mut list = lock(&self.impure);
            if !list.iter().any(|q| q.message == p.message) {
                list.push(p);
            }
        }
        p
    }

    fn problem<T>(&self, r: JsResult<T>, shown: &Path) -> Result<T, Problem> {
        match r {
            JsResult::Ok(v) => Ok(v),
            JsResult::Thrown(e) => Err(thrown_problem(&e, shown, &self.root).with_help(format!(
                "11ty stops the whole build here. Fix the function in your data.{}",
                stack_help(&e, &self.root)
            ))),
            JsResult::Refused(r) => Err(self.note_refusal(&r).with_path(shown)),
            JsResult::Failed(f) => Err(worker_failed_with(&f).with_path(shown)),
        }
    }

    /// Keep `data` in the runtime as the page's data object, and ask what
    /// each of `functions` reads of it, as 11ty's computed data proxy
    /// finds it (see [`JsRuntime::page_open_with_vars`]).
    pub fn page_with_vars<'a>(
        &'a self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
        functions: &[FnHandle],
        shown: &'a Path,
    ) -> Result<(JsPage<'a>, Vec<Vec<String>>), Problem> {
        let (results, page) = self.run(Op::PageOpenWithVars {
            data,
            traps,
            defaults,
            functions,
            keys: defaults,
        });
        let mut found = Vec::with_capacity(functions.len());
        let mut results = results.into_iter();
        // The open's own reply, then one list per function.
        let opened = match results.next() {
            Some(r) => self.problem(r, shown).map(|_| ()),
            None => Err(worker_failed("a page's data gave no reply").with_path(shown)),
        };
        let page = match (opened, page) {
            (Ok(()), Some(id)) => JsPage {
                calls: self,
                id,
                shown,
                pending: Vec::new(),
            },
            (Err(problem), _) => return Err(problem),
            (Ok(()), None) => {
                return Err(worker_failed("a page's data gave no page").with_path(shown));
            }
        };
        for r in results {
            let d = self.problem(r, shown)?;
            match &d.value {
                Value::Array(list) => found.push(
                    list.iter()
                        .filter_map(|s| match s {
                            Value::String(s) => Some(s.to_string()),
                            _ => None,
                        })
                        .collect(),
                ),
                other => {
                    return Err(worker_failed(&format!(
                        "a computed function's reads came as {other:?}"
                    ))
                    .with_path(shown));
                }
            }
        }
        if found.len() != functions.len() {
            return Err(
                worker_failed("fewer lists of reads than computed functions").with_path(shown),
            );
        }
        Ok((page, found))
    }

    /// Call the permalink function `f` with `data` as a page's data (see
    /// [`JsRuntime::page_once`]).
    pub fn page_once(
        &self,
        data: &Value,
        traps: &[(String, String)],
        f: FnHandle,
        hook: Option<Hook<'_>>,
        shown: &Path,
    ) -> Result<Value, Problem> {
        let (mut results, _) = self.run(Op::PageOnce {
            data,
            traps,
            defaults: &[],
            f,
            hook,
        });
        let r = results
            .pop()
            .unwrap_or_else(|| JsResult::Failed(gone("a permalink function gave no reply")));
        let d = self.problem(r, shown)?;
        returned_value(d, shown)
    }

    /// Call `f` (a page's `eleventyDataSchema`) with the page's data and
    /// await it, as 11ty's `runDataSchemas` does: what it returns is
    /// dropped, and a throw is the build's error, naming the page.
    pub fn data_schema(
        &self,
        data: &Value,
        traps: &[(String, String)],
        f: FnHandle,
        shown: &Path,
    ) -> Result<(), Problem> {
        let (mut results, _) = self.run(Op::PageOnce {
            data,
            traps,
            defaults: &[],
            f,
            hook: None,
        });
        let r = results
            .pop()
            .unwrap_or_else(|| JsResult::Failed(gone("a data schema gave no reply")));
        self.problem(r, shown).map(|_| ()).map_err(|mut p| {
            p.message = format!(
                "Error in the data schema for: {} (via `eleventyDataSchema`): {}",
                shown.display(),
                p.message
            );
            p
        })
    }

    /// One operation of a page: sent while the runtime is held, waited
    /// for without it (so the other render threads send theirs meanwhile
    /// and Node runs them back to back), then settled with it held again.
    fn run(&self, op: Op<'_>) -> (Vec<JsResult<Decoded>>, Option<PageId>) {
        traps::count_made();
        traps::note_asked(None);
        self.send(op)
    }

    /// [`JsCalls::run`], for a call that notes itself what a try may be answered.
    fn send(&self, op: Op<'_>) -> (Vec<JsResult<Decoded>>, Option<PageId>) {
        self.send_in_turn(op, None)
    }

    fn send_in_turn(
        &self,
        op: Op<'_>,
        mut turn: Option<Turn>,
    ) -> (Vec<JsResult<Decoded>>, Option<PageId>) {
        let filters = lock(&self.filters).clone();
        let mut filters = |name: &str, args: &[Value]| match &filters {
            Some(f) => f(name, args),
            None => Err(format!("calls `this.{name}`, which Brrrty can't run here")),
        };
        let stopped = || {
            (
                vec![JsResult::Failed(gone(
                    "JavaScript data stopped earlier in this build",
                ))],
                None,
            )
        };
        // The runtime asks for an operation again when it lost the values
        // it referred to before running it; that ends.
        // Building a request takes the call's context: one built again needs it back.
        let context = brrrty_js::functions::peek_context();
        for _ in 0..32 {
            brrrty_js::functions::restore_context(&context);
            let begun = in_turn(turn.take(), || {
                let mut rt = self.take_turn();
                rt.as_mut().map(|r| r.begin(op, &mut filters))
            });
            let Some(begun) = begun else {
                return stopped();
            };
            let finished = match begun {
                Begun::Done(f) => f,
                Begun::Sent(pending) => {
                    let waited = pending.wait(&mut filters);
                    let mut rt = self.take_turn();
                    match rt.as_mut() {
                        Some(r) => r.finish(waited),
                        None => return stopped(),
                    }
                }
            };
            let Finished::Results { results, page } = finished else {
                continue;
            };
            if let Some(JsResult::Failed(failure)) = results.last() {
                self.runtime_failed(failure);
            }
            return (results, page);
        }
        let failure = gone("JavaScript data kept losing the values a request referred to");
        self.runtime_failed(&failure);
        (vec![JsResult::Failed(failure)], None)
    }

    /// The runtime stopped: nothing more is asked of it.
    fn runtime_failed(&self, failure: &RuntimeFailure) {
        if failure.again {
            self.again.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        *lock(&self.runtime) = None;
        let mut failed = lock(&self.failed);
        if failed.is_none() {
            *failed = Some(worker_failed_with(failure));
        }
    }
}

fn gone(message: &str) -> RuntimeFailure {
    RuntimeFailure {
        message: message.into(),
        stderr_tail: Vec::new(),
        stopped: false,
        again: false,
    }
}

/// A function's result as a page can use it, or the problem with it.
fn returned_value(d: Decoded, shown: &Path) -> Result<Value, Problem> {
    match returned_problem(&d) {
        Some(why) => Err(Problem::error(codes::JS_DATA_VALUE, why)
            .with_path(shown)
            .with_help(
                "Return plain values: objects, arrays, strings, numbers, booleans, null or Dates.",
            )),
        None => Ok(d.value),
    }
}

impl JsCalls {
    /// The filters JavaScript templates call on `this`.
    pub fn set_filters(&self, filters: JsFilters) {
        *lock(&self.filters) = Some(filters);
    }

    /// Render the JavaScript template `t` with `data` (see
    /// [`JsRuntime::render`]) for the page `shown`: what its `render` gave,
    /// (and whether that was a Buffer's text), or why the page is refused.
    pub fn render(
        &self,
        t: TemplateId,
        data: &Value,
        first: Option<&Value>,
        traps: &[(String, String)],
        shown: &Path,
    ) -> Result<(Value, bool), Problem> {
        self.finish_render(
            Op::Render {
                template: t,
                data,
                first,
                traps,
            },
            shown,
        )
    }

    /// Render `content`, an `eleventyComputed` string of a page of the custom extension `ext`,
    /// with that extension's `compile` (see [`JsRuntime::render_string`]).
    pub fn render_string(
        &self,
        ext: &str,
        file: &Path,
        content: &str,
        data: &Value,
        traps: &[(String, String)],
        shown: &Path,
    ) -> Result<Value, Problem> {
        self.render_extension_string(
            ext,
            file,
            Contents::Text(content),
            data,
            traps,
            false,
            shown,
        )
    }

    /// Render `content`, the text of `file`, for `renderFile`.
    pub fn render_file(
        &self,
        ext: &str,
        file: &Path,
        content: &str,
        data: &Value,
        shown: &Path,
    ) -> Result<Value, Problem> {
        let content = Contents::File(content);
        self.render_extension_string(ext, file, content, data, &[], false, shown)
    }

    /// [`Self::render_string`] for a permalink: the extension's `compileOptions.permalink`
    /// function decides how it renders.
    pub fn render_permalink(
        &self,
        ext: &str,
        file: &Path,
        content: &str,
        data: &Value,
        traps: &[(String, String)],
        shown: &Path,
    ) -> Result<Value, Problem> {
        self.render_extension_string(ext, file, Contents::Text(content), data, traps, true, shown)
    }

    /// The extension's `compileOptions.permalink` for a page with no `permalink` (`content` is
    /// `Undefined`, or `False` for `permalink: false`). The result `Undefined` is the default
    /// permalink; a string or `false` is the permalink as it is.
    pub fn default_permalink(
        &self,
        ext: &str,
        file: &Path,
        content: Contents<'_>,
        data: &Value,
        traps: &[(String, String)],
        shown: &Path,
    ) -> Result<Value, Problem> {
        self.render_extension_string(ext, file, content, data, traps, true, shown)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_extension_string(
        &self,
        ext: &str,
        file: &Path,
        content: Contents<'_>,
        data: &Value,
        traps: &[(String, String)],
        permalink: bool,
        shown: &Path,
    ) -> Result<Value, Problem> {
        self.finish_render(
            Op::RenderString {
                ext,
                file,
                content,
                data,
                traps,
                permalink,
            },
            shown,
        )
        .map(|(value, _)| value)
    }

    fn finish_render(&self, op: Op<'_>, shown: &Path) -> Result<(Value, bool), Problem> {
        let (mut results, _) = self.run(op);
        let r = results
            .pop()
            .unwrap_or_else(|| JsResult::Failed(gone("a JavaScript template gave no reply")));
        let d = match r {
            JsResult::Ok(d) => d,
            JsResult::Thrown(e) => {
                return Err(thrown_problem(&e, shown, &self.root).with_help(format!(
                    "11ty stops the whole build here. Fix the template.{}",
                    stack_help(&e, &self.root)
                )));
            }
            JsResult::Refused(r) => {
                let p = self.note_refusal(&r).with_path(shown);
                return Err(if r.impure {
                    p
                } else if r.why.contains(crate::render::GAP_TRAP) {
                    // The collections can't be built: the page waits on the
                    // problem that says why.
                    p.following("Fix the problems reported above.")
                } else {
                    p.with_help(RENDER_REFUSED_HELP)
                });
            }
            JsResult::Failed(f) => return Err(worker_failed_with(&f).with_path(shown)),
        };
        if let Some(why) = returned_problem(&d) {
            return Err(Problem::error(
                codes::JS_TEMPLATE_VALUE,
                why.replacen(
                    "a function from JavaScript data",
                    "this template's `render`",
                    1,
                ),
            )
            .with_path(shown)
            .with_help("Return a string."));
        }
        if let Some((at, _)) = d.functions.first() {
            let place = if at.is_empty() {
                String::new()
            } else {
                format!(" at {}", path_text(at).replacen("data", "its result", 1))
            };
            return Err(Problem::error(
                codes::JS_TEMPLATE_VALUE,
                format!("this template's `render` returns a function{place}, which 11ty would print as JavaScript's own text for it"),
            )
            .with_path(shown)
            .with_help("Return a string."));
        }
        Ok((d.value, d.buffer))
    }
}

impl JsCalls {
    /// Keep `data` in the runtime as one page's data, for its WebC
    /// expressions: the page's id, and how it ends (see
    /// [`JsCalls::close_page`]). It is sent once per page render.
    pub fn open_page(&self, data: &Value) -> Result<u64, String> {
        let id = self
            .next_page
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.run_page(|rt| rt.scope_open(id, data)).map(|()| id)
    }

    /// Forget a page's data.
    pub fn close_page(&self, id: u64) {
        let _ = self.run_page(|rt| rt.scope_close(id));
    }

    fn run_page(&self, f: impl FnOnce(&mut dyn JsRuntime) -> JsResult<()>) -> Result<(), String> {
        match self.with(f) {
            JsResult::Ok(()) => Ok(()),
            JsResult::Thrown(e) => Err(format!("it threw: {}", e.message)),
            JsResult::Refused(r) => {
                self.note_refusal(&r);
                Err(r.why)
            }
            JsResult::Failed(f) => Err(worker_failed_with(&f).message),
        }
    }

    /// Run a component's `webc:setup` script for page `id` (see [`JsCalls::open_page`]); what
    /// it declares is read by that component's expressions (`setup` of
    /// [`JsCalls::eval_expression`]). `Err` is why it can't.
    pub fn eval_setup(&self, id: u64, key: &str, file: &str, code: &str) -> Result<(), String> {
        match self.with(|rt| rt.eval_setup(id, key, file, code)) {
            JsResult::Ok(d) => match returned_problem(&d) {
                Some(why) => Err(why),
                None => Ok(()),
            },
            JsResult::Thrown(e) => Err(format!("it threw: {}", e.message)),
            JsResult::Refused(r) => {
                self.note_refusal(&r);
                Err(r.why)
            }
            JsResult::Failed(f) => Err(worker_failed_with(&f).message),
        }
    }

    /// Evaluate the JavaScript expression `code` for page `id` (see
    /// [`JsCalls::open_page`]) with `local`'s keys as its variables, over the
    /// page's data (a WebC component's `@text`, `:attr`, `webc:if`...). `Err`
    /// is why it can't: the expression threw, Brrrty can't follow it, or the
    /// runtime stopped (which also stops the build).
    pub fn eval_expression(
        &self,
        id: u64,
        mode: brrrty_js::runtime::ExprMode,
        code: &str,
        local: &Value,
        under: &Value,
        setup: Option<&str>,
    ) -> Result<Value, String> {
        match self.with(|rt| rt.eval_expression(id, mode, code, local, under, setup)) {
            JsResult::Ok(d) => match returned_problem(&d) {
                Some(why) => Err(why),
                None => Ok(d.value),
            },
            JsResult::Thrown(e) => Err(format!("it threw: {}", e.message)),
            JsResult::Refused(r) => {
                self.note_refusal(&r);
                Err(r.why)
            }
            JsResult::Failed(f) => Err(worker_failed_with(&f).message),
        }
    }
}

const RENDER_REFUSED_HELP: &str = "11ty runs this in its own JavaScript, where Brrrty can't follow it; the rest of the site still builds.";

const IMPURE_HELP: &str = "Brrrty loads files and builds pages in a different order than 11ty, so code whose result depends on what ran before it gives different pages. Nothing was written. Make each function, render and module return the same thing for the same input: move counters, registries and random values out of code that pages share (a helper several templates or data files import), and out of functions pages call.";

/// The stack frames of a thrown error worth showing, as a help line.
fn stack_help(e: &JsError, root: &Path) -> String {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let prefix = format!("{}/", root.display());
    let url_prefix = format!("file://{prefix}");
    let frames: Vec<String> = e
        .stack
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with("at ")
                && !l.contains("node:")
                && !l.contains("[eval")
                && !l.contains("brrrty-worker-source.mjs")
        })
        .take(5)
        .map(|l| l.replace(&url_prefix, "").replace(&prefix, ""))
        .collect();
    if frames.is_empty() {
        String::new()
    } else {
        format!("\nStack:\n  {}", frames.join("\n  "))
    }
}

/// A runtime for threads with no JavaScript data: a call can't happen.
struct NoCalls;

impl Caller for NoCalls {
    fn call(&self, _: FnHandle, _: This<'_>, _: &[Value], _: Settle) -> Result<Value, String> {
        Err("this page calls a function from JavaScript data, which isn't running".into())
    }

    fn call_chain(
        &self,
        _: &[FnHandle],
        _: This<'_>,
        _: &[Value],
        _: Option<Turn>,
    ) -> Result<Value, (usize, ChainStop)> {
        Err((
            0,
            ChainStop::Failed("this page runs a transform where Node isn't running".into()),
        ))
    }

    fn plan_chain(&self, _: &[FnHandle], _: This<'_>, _: &[Value]) {}

    fn plans_chain(&self, _: &[FnHandle]) -> bool {
        false
    }
}

/// The operation that calls `fns` one after another.
fn together<'a>(fns: &'a [FnHandle], this: This<'a>, args: &'a [Value]) -> Op<'a> {
    match fns {
        [f] => Op::Call {
            f: *f,
            this,
            args,
            settle: Settle::Await,
        },
        _ => Op::Chain { fns, this, args },
    }
}

/// What a page's template can't use of a value a function returned.
fn returned_problem(d: &Decoded) -> Option<String> {
    let (at, what) = d.refused.first()?;
    let place = if at.is_empty() {
        String::new()
    } else {
        format!(" at {}", path_text(at).replacen("data", "its result", 1))
    };
    let promise = if at.is_empty() && what == "a Promise object" {
        " (Nunjucks doesn't wait for a promise, so 11ty prints `[object Promise]`)"
    } else {
        ""
    };
    Some(format!(
        "a function from JavaScript data returned {what}{place}, which can't cross from JavaScript to Brrrty exactly{promise}"
    ))
}

impl Caller for JsCalls {
    fn call(
        &self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
    ) -> Result<Value, String> {
        if traps::is_discarded() {
            return Err("this render lacks a collection and is made again".to_string());
        }
        // A pure function called with plain arguments gives the same result every time.
        // One with a `SafeString` among them is another call than one with its text. In a chain (`x | a | b`)
        // a list or an object is handed on as the very one the filter before made, so those calls
        // are all made. A text or a number has no such identity: the runtime keeps nothing for it.
        let context = brrrty_js::functions::peek_context();
        let linked = context.link != Default::default();
        let takes_one = context.link.owned.is_some() && args.first().is_some_and(has_identity);
        let safe = &context.safe_args;
        let purity = if takes_one {
            Purity::Unknown
        } else {
            self.purity(f, args)
        };
        // (Only the proof is known to hold for one.)
        let proof = matches!(
            purity,
            Purity::Proven | Purity::ProvenDates | Purity::Unproven
        );
        let purity = if safe.is_empty() || proof && self.proof_takes_safe_strings() {
            purity
        } else {
            Purity::Unknown
        };
        if matches!(purity, Purity::Proven | Purity::ProvenDates)
            && safe.is_empty()
            && let Some(text) = json_of(args)
            && self.only_gives_json(f)
        {
            // As the call does when it takes its request.
            drop(brrrty_js::functions::take_context());
            return Ok(Value::String(text.into()));
        }
        // A page tried in several orders has a limit on the calls of an unproven function, so
        // whether it is proven mustn't follow from how long calls took: it is asked for at once.
        let tried = !matches!(traps::trying(), None | Some(Trying::First));
        let (purity, unproven) = match purity {
            Purity::Unproven => {
                // By the widest of what the proof may allow.
                let (call, dates) =
                    self.pure_call(f, Purity::ProvenDates, this, args, safe, settle);
                let (purity, unproven) = self.prove_if_it_pays(f, call, linked, tried);
                (purity, unproven.map(|(call, again)| (call, dates, again)))
            }
            known => (known, None),
        };
        let (key, dates) = self.pure_call(f, purity, this, args, safe, settle);
        if let Some(key) = &key
            && let Some(d) = lock(&self.pure).answer(key)
            && !(linked && has_identity(&d.value))
        {
            // As the call does when it takes its request.
            drop(brrrty_js::functions::take_context());
            return Ok(given_again(d));
        }
        let keep_as = match purity {
            Purity::Proven | Purity::ProvenDates => key
                .as_ref()
                .and_then(|key| self.kept_key(f, key, dates > 0)),
            _ => None,
        };
        if let Some(as_key) = &keep_as
            && let Some(d) = self.kept().and_then(|k| k.answer(as_key, args))
        {
            // As the call does when it takes its request.
            drop(brrrty_js::functions::take_context());
            let given = given_again(&d);
            lock(&self.pure).results.extend(key.map(|key| (key, d)));
            return Ok(given);
        }
        // The answer follows these arguments alone, and is remembered. In a chain that shows only
        // once the call is made: until then it is one like any other.
        let remembers = key.is_some();
        let pure = remembers && !linked;
        // One of several renders of a page, all but one of which are only compared. A function known
        // to keep nothing gives the same call on the very same values the same answer, whatever was
        // called in between. The render that is kept makes all of its calls, so the order check sees
        // a function that would answer the second one differently.
        let link = context.link;
        let trying = traps::trying();
        let same = trying.and_then(|_| self.same_call(f, this, args, settle, &context.safe_args));
        let reuses = matches!(trying, Some(Trying::Follows | Trying::Compared));
        if let Some((key, _)) = &same {
            // An answer that is remembered makes no call that would say so.
            if key.this.iter().any(|(name, _)| name == "date") {
                traps::note_vars_read(traps::PAGE_DATE);
            }
            traps::count_known(hash_of(key));
        }
        // Held until the answer is stored.
        let mut _asking = None;
        if reuses {
            let look = |(key, _): &(SameCall, Vec<Value>)| {
                let pure = lock(&self.pure);
                pure.tried.get(key).map(|(_, d)| (d.value.clone(), d.safe))
            };
            let mut known = same.as_ref().and_then(look);
            if let (None, Some(same)) = (&known, &same) {
                _asking = self.asking.start(hash_of(&same.0));
                known = look(same);
            }
            let known = match (known, trying) {
                (None, Some(Trying::Follows)) if same.is_none() && !pure => {
                    let asked = self.asked(f, this, args, settle, &context);
                    let answer = asked.and_then(|a| traps::follow(&a));
                    if answer.is_none() {
                        traps::note_asked(None);
                        return Err("this render asks for another call and is made again".into());
                    }
                    answer
                }
                (known, _) => known,
            };
            if let Some((value, safe)) = known {
                if let Some(keep) = link.keep {
                    traps::note_reused(keep);
                }
                // As the call does when it takes its request.
                drop(brrrty_js::functions::take_context());
                if safe {
                    brrrty_js::functions::mark_safe_result();
                }
                return Ok(value);
            }
            // The runtime was to hand over what the call before this one made, which wasn't made. A
            // function known to change nothing it is given does as well with the value itself; for
            // another, the render is made again with every call.
            if link.owned.is_some_and(traps::was_reused) {
                if same.is_none() && !pure {
                    return Err("this render reused a call and is made again".to_string());
                }
                let mut without = context.clone();
                without.link.owned = None;
                brrrty_js::functions::restore_context(&without);
            }
        }
        // What the renders compared with this one may be answered. One made to see whether the
        // function reads the template's variables is made again with them.
        let keeps = same.is_none() && !pure;
        let noted = (keeps && trying == Some(Trying::Kept))
            .then(|| self.asked(f, this, args, settle, &context))
            .flatten();
        if keeps && trying.is_some() {
            traps::count_made();
        }
        let before = traps::recorded();
        let reorders = traps::reorders_noted();
        let unsettled = brrrty_js::functions::unsettled();
        let timed = brrrty_js::functions::timed();
        // (A site's own promise isn't a proof: it answers for the time zone itself.)
        brrrty_js::functions::set_remembers_date(
            remembers && purity == Purity::ProvenDates && dates > 0,
        );
        // (The order check makes a call with a `Date` again, so it has to see it made.)
        let at_once = match purity {
            Purity::ProvenDates => dates == 0 || !self.checks_order(),
            Purity::Proven => dates == 0,
            _ => false,
        };
        brrrty_js::functions::set_proven(pure && at_once);
        // Pages that ask for the same at once: one makes the call, and the others have its answer. (Not
        // for a function the site only says is pure: it may ask for a render, which makes calls too.)
        let shares =
            pure && trying.is_none() && matches!(purity, Purity::Proven | Purity::ProvenDates);
        if shares && let Some(key) = &key {
            _asking = self.asking.start(hash_of(key));
            // (Another may have had its answer just before this one asked.)
            if let Some(d) = lock(&self.pure).answer(key) {
                drop(brrrty_js::functions::take_context());
                return Ok(given_again(d));
            }
        }
        let sent = Instant::now();
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        let before_it = self.waiting.fetch_add(1, relaxed);
        let (mut results, _) = self.send(Op::Call {
            f,
            this,
            args,
            settle,
        });
        let after_it = self.waiting.fetch_sub(1, relaxed);
        let mut to_note = None;
        if let Some((call, dates, again)) = unproven {
            to_note = (!again).then_some((call, dates));
            let at_once = after_it.max(before_it + 1);
            let (checks_order, repeats_only) = (self.checks_order(), self.counts_repeats_only());
            let mut pure = lock(&self.pure);
            let pure = &mut *pure;
            let of_it = pure.unproven.entry(f).or_default();
            let trip = of_it.took(sent.elapsed(), at_once);
            // One in a chain isn't answered at once, proven or not.
            if !linked && (again || !repeats_only) {
                let stage = *lock(&self.stage);
                let replayed = checks_order && again;
                of_it.trips.note(trip, replayed, stage);
                pure.trips.note(trip, replayed, stage);
            }
        }
        let r = results
            .pop()
            .unwrap_or_else(|| JsResult::Failed(gone("a data function gave no reply")));
        let d = match self.called(r) {
            Ok(d) => d,
            Err(why) => {
                if keeps && !why.contains(brrrty_js::functions::NEEDS_CTX) {
                    traps::note_asked(None);
                }
                return Err(why);
            }
        };
        // A call that reordered a list does so again each time: its result isn't all it gives.
        let reordered = reorders != traps::reorders_noted();
        let exact = d.is_exact() && !d.buffer && !reordered && before == traps::recorded();
        if d.safe {
            brrrty_js::functions::mark_safe_result();
        }
        // What the function keeps may change yet: the next call is made too.
        // (What the site says is pure is remembered whatever it reads.)
        let settled = purity == Purity::Declared || unsettled == brrrty_js::functions::unsettled();
        // Nothing but the time it read.
        let only_timed = unsettled + 1 == brrrty_js::functions::unsettled()
            && timed + 1 == brrrty_js::functions::timed()
            && matches!(purity, Purity::Proven | Purity::ProvenDates)
            && !self.checks_order();
        let mut remembered = false;
        if !reordered
            && (settled || only_timed)
            && let Some(key) = key
        {
            let mut pure = lock(&self.pure);
            // A variable that isn't set is looked up as `undefined`, and that is the answer.
            let unset =
                purity == Purity::LooksUp && d.is_exact() && matches!(d.value, Value::Undefined);
            // Looking a variable up may meet a trap, which each call has to say.
            let trapped = purity == Purity::LooksUp && before != traps::recorded();
            let kept_apart = linked && (has_identity(&d.value) || !exact);
            if !trapped && !kept_apart && (unset || plain_result(&d, &mut pure.looks)) {
                if !settled {
                    // (Not `remembered`: it isn't there for long.)
                    pure.timed.insert(key, (sent, d.clone()));
                } else {
                    pure.results.insert(key, d.clone());
                    remembered = true;
                    if let (Some(as_key), Some(kept)) = (keep_as, self.kept())
                        && let Some(answer) = kept::encode(&d, args)
                    {
                        kept.learn(f, as_key, answer);
                    }
                }
            }
        }
        if !reordered
            && settled
            && exact
            && let Some((call, dates)) = to_note
            && self.kept().is_some()
            && let Some(answer) = kept::encode(&d, args)
            && let Some(of_it) = lock(&self.pure).unproven.get_mut(&f)
        {
            of_it.gave.push(Given {
                call,
                dates,
                answer,
            });
        }
        // A render that follows this one finds a remembered answer there, and doesn't ask.
        if keeps && !remembered {
            traps::note_asked(noted.filter(|_| exact).map(|asked| Noted {
                asked,
                answer: d.value.clone(),
                safe: d.safe,
            }));
        }
        // A call that read a page's content, or met a trap, says so again each time. The first of
        // two pages to make a call gives both their value, so that what they hand it to next is
        // the same call too, whichever was first.
        if let Some((key, held)) = same
            && exact
        {
            let mut pure = lock(&self.pure);
            let PureMemo { tried, gave, .. } = &mut *pure;
            let (_, known) = tried.entry(key).or_insert_with(|| {
                let value = given_before(gave.entry(f).or_default(), d.value.clone(), reuses);
                (held, Decoded { value, ..d.clone() })
            });
            if traps::identical(&known.value, &d.value) {
                return Ok(known.value.clone());
            }
        }
        Ok(d.value)
    }

    fn call_chain(
        &self,
        fns: &[FnHandle],
        this: This<'_>,
        args: &[Value],
        mut turn: Option<Turn>,
    ) -> Result<Value, (usize, ChainStop)> {
        let mut args = args.to_vec();
        let mut from = 0;
        let alone = self.calls_alone();
        while from < fns.len() {
            // One the order check leaves out goes alone: among others it would be run again.
            let run = if alone || self.skips_check(fns[from]) {
                1
            } else {
                1 + fns[from + 1..]
                    .iter()
                    .take_while(|f| !self.skips_check(**f))
                    .count()
            };
            traps::count_made();
            traps::note_asked(None);
            let op = together(&fns[from..from + run], this, &args);
            let (mut results, _) = self.send_in_turn(op, turn.take());
            let at = from + results.len().saturating_sub(1);
            let r = results
                .pop()
                .unwrap_or_else(|| JsResult::Failed(gone("a transform gave no reply")));
            match self.called(r) {
                Ok(d) if matches!(d.value, Value::String(_)) => args[0] = d.value,
                Ok(d) => return Err((at, ChainStop::NotText(d.value))),
                Err(why) => return Err((at, ChainStop::Failed(why))),
            }
            args.truncate(2);
            from += run;
        }
        Ok(args.swap_remove(0))
    }

    fn plan_chain(&self, fns: &[FnHandle], this: This<'_>, args: &[Value]) {
        if self.plans_chain(fns)
            && let Some(rt) = lock(&self.runtime).as_mut()
        {
            rt.plan(together(fns, this, args));
        }
    }

    fn plans_chain(&self, fns: &[FnHandle]) -> bool {
        // Only a chain that goes out as one request can be told ahead.
        !self.calls_alone() && fns.iter().all(|f| !self.skips_check(*f))
    }

    fn render_over(&self, unit: u64) -> Result<(), String> {
        let (results, _) = self.send_in_turn(Op::RenderOver { unit }, None);
        results
            .into_iter()
            .try_for_each(|r| self.called(r).map(|_| ()))
    }
}

impl JsCalls {
    /// Whether each function of a chain is called by itself. Rendering one page at a time, a call
    /// whose result follows the order is refused by its function's name: each goes alone, so the
    /// check can tell which it is.
    fn calls_alone(&self) -> bool {
        brrrty_js::functions::times_each_function()
            || brrrty_js::serial::requested(
                &self
                    .root
                    .canonicalize()
                    .unwrap_or_else(|_| self.root.clone()),
            )
    }

    /// The key of a call for [`Pure::tried`], and what it must keep alive. `None` when it is given
    /// something that has no key, and for a function that may keep something between calls or read
    /// what another keeps: a page can show the order through that, so those calls are all made.
    fn same_call(
        &self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
        safe_args: &[usize],
    ) -> Option<(SameCall, Vec<Value>)> {
        // A call handed code of the site's may run it, so none is answered from before.
        if args.iter().any(|a| holds_code(a, 2)) {
            return None;
        }
        let base = match this {
            This::Nunjucks(n) if n.vars.sent().is_none() => n.base,
            This::Guarded(v, _) => v,
            This::Nunjucks(_) | This::Value(_) | This::JavascriptFunctions | This::Opaque(_) => {
                return None;
            }
        };
        let known = lock(&self.pure).of_this.get(&f).cloned();
        let reads = known.unwrap_or_else(|| {
            let reads = lock(&self.runtime)
                .as_mut()
                .and_then(|r| r.reads_of_this(f))
                .map(Arc::new);
            lock(&self.pure).of_this.insert(f, reads.clone());
            reads
        });
        let Value::Object(base) = base else {
            return None;
        };
        let page = base.get("page");
        let of_page = |name: &String| page.map_or(Value::Undefined, |p| p.get(name));
        let reads = reads?;
        // A key that could name code of the site's, or be something else than it looks.
        let named = |&at: &usize| matches!(args.get(at), Some(Value::String(k)) if !reads.not.contains(&**k));
        if !reads.keys.iter().all(named) {
            return None;
        }
        let seen: Vec<(String, Value)> = reads
            .names
            .iter()
            .map(|n| (n.clone(), of_page(n)))
            .collect();
        let mut held = args.to_vec();
        held.extend(seen.iter().map(|(_, v)| v.clone()));
        let this = seen
            .into_iter()
            .map(|(k, v)| Some((k, same_value(&v)?)))
            .collect::<Option<_>>()?;
        let key = SameCall {
            f,
            settle,
            safe_args: safe_args.to_vec(),
            this,
            args: args.iter().map(same_value).collect::<Option<_>>()?,
        };
        Some((key, held))
    }

    /// A call of a function that may keep something, as [`traps::follow`] compares it. `None` when
    /// what it hands the function isn't known here.
    fn asked(
        &self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
        context: &brrrty_js::functions::CallContext,
    ) -> Option<Asked> {
        let (this, vars) = match this {
            This::Nunjucks(n) => {
                let read = |vars: &brrrty_js::TemplateVars| -> Option<Vec<(String, Value)>> {
                    let names = self.reads_of_ctx(f)?.into_iter();
                    let value = |name: String| {
                        let known = vars.withheld().iter().all(|(n, _)| *n != name);
                        let value = vars.values().get(&name).cloned();
                        known.then(|| (name, value.unwrap_or(Value::Undefined)))
                    };
                    names.map(value).collect()
                };
                let vars = match n.vars.sent() {
                    // The names a function reads are only known for `this.ctx.name`.
                    Some(_) if n.kind == VarsThis::LiquidFilter => return None,
                    Some(vars) => Some(read(vars)?),
                    None => None,
                };
                ((n.kind.name(), n.base.clone()), vars)
            }
            This::Guarded(v, _) => (("guarded", v.clone()), None),
            This::Value(v) => (("value", v.clone()), None),
            This::JavascriptFunctions | This::Opaque(_) => return None,
        };
        Some(Asked {
            f,
            settle,
            safe_args: context.safe_args.clone(),
            linked: (context.link.keep.is_some(), context.link.owned.is_some()),
            args: args.to_vec(),
            this,
            vars,
        })
    }

    /// See [`JsRuntime::reads_of_ctx`].
    fn reads_of_ctx(&self, f: FnHandle) -> Option<Vec<String>> {
        if let Some(known) = lock(&self.pure).of_ctx.get(&f) {
            return known.clone();
        }
        let reads = lock(&self.runtime).as_mut().and_then(|r| r.reads_of_ctx(f));
        lock(&self.pure).of_ctx.insert(f, reads.clone());
        reads
    }

    /// The computed function `f`, when Brrrty can work it out by itself (see [`super::plain`]).
    /// Asked once per function.
    pub(crate) fn plain_body(&self, f: FnHandle) -> Option<Arc<super::plain::Body>> {
        if let Some(known) = lock(&self.pure).plain.get(&f) {
            return known.clone();
        }
        let tree = lock(&self.runtime).as_mut().and_then(|r| r.plain_tree(f));
        let body = tree
            .and_then(|t| super::plain::Body::from_tree(&t))
            .map(Arc::new);
        lock(&self.pure).plain.insert(f, body.clone());
        body
    }

    /// See [`JsRuntime::purity`]. Asked once per function, at its first call whose arguments
    /// could be remembered.
    fn purity(&self, f: FnHandle, args: &[Value]) -> Purity {
        if let Some(known) = lock(&self.pure).known.get(&f) {
            return *known;
        }
        if !look_through(args, &mut lock(&self.pure).looks).plain {
            return Purity::Unknown;
        }
        let purity = lock(&self.runtime)
            .as_mut()
            .map_or(Purity::Unknown, |r| r.purity(f, false));
        // Another page may have had it proven since.
        *lock(&self.pure).known.entry(f).or_insert(purity)
    }

    /// See [`JsRuntime::only_gives_json`]. Asked once per function.
    fn only_gives_json(&self, f: FnHandle) -> bool {
        if let Some(known) = lock(&self.pure).only_json.get(&f) {
            return *known;
        }
        let only = lock(&self.runtime)
            .as_mut()
            .is_some_and(|r| r.only_gives_json(f));
        lock(&self.pure).only_json.insert(f, only);
        only
    }

    /// The results kept from the builds before.
    fn kept(&self) -> Option<&KeptCalls> {
        let read = || {
            let at = brrrty_js::order_check::kept_calls(&self.root)?;
            Some(KeptCalls::read(at))
        };
        self.kept.get_or_init(read).as_ref()
    }

    /// See [`JsRuntime::print_of`].
    fn print_of(&self, f: FnHandle, dated: bool) -> Option<kept::Print> {
        (lock(&self.runtime).as_mut())
            .and_then(|r| r.print_of(f, dated))
            .map(|print| kept::print(&print))
    }

    /// The name that `call`, one of the proven function `f`, has in another build too. `dated`: it is
    /// given a `Date`.
    fn kept_key(&self, f: FnHandle, call: &PureCall, dated: bool) -> Option<kept::Key> {
        self.kept()?;
        let known = lock(&self.prints).get(&(f, dated)).copied();
        let print = match known {
            Some(known) => known,
            None => {
                let print = self.print_of(f, dated);
                *lock(&self.prints).entry((f, dated)).or_insert(print)
            }
        };
        let (_, settle, safe_string, args, safe) = call;
        kept::key(&print?, *settle, safe_string, args, safe)
    }

    /// Keep what proven functions gave for the next build, on a thread of its own: the guard waits for
    /// it. For before the runtime is closed.
    pub fn keep_calls(&self) -> Option<Closing> {
        let kept = self.kept.get()?.as_ref()?;
        self.prove_for_the_next_build();
        // (The site's code may have changed since what a function goes by.)
        let same = |f| {
            let now = self.print_of(f, false);
            let prints = lock(&self.prints);
            let then = [false, true].map(|dated| prints.get(&(f, dated)).copied());
            now.is_some() && then.into_iter().flatten().all(|then| then == now)
        };
        let looked_at = {
            let pure = lock(&self.pure);
            let proven = |f| {
                matches!(
                    pure.known.get(f),
                    Some(Purity::Proven | Purity::ProvenDates)
                )
            };
            pure.looked_at.iter().map(|f| (*f, proven(f))).collect()
        };
        let write = kept.to_write(looked_at, same)?;
        let thread = std::thread::Builder::new().name("brrrty-kept-calls".into());
        Some(Closing(thread.spawn(write).ok()))
    }

    /// See [`JsRuntime::proof_takes_safe_strings`].
    fn proof_takes_safe_strings(&self) -> bool {
        let ask = || (lock(&self.runtime).as_mut()).is_some_and(|r| r.proof_takes_safe_strings());
        *self.safe_strings.get_or_init(ask)
    }

    /// See [`JsRuntime::checks_order`]. Not for where [`PureMemo`] is locked.
    fn checks_order(&self) -> bool {
        let ask = || (lock(&self.runtime).as_ref()).is_none_or(|r| r.checks_order());
        *self.checks_order.get_or_init(ask)
    }

    /// Whether a proof saves only the calls that were made before: the order check is on, and nothing is
    /// kept for the next build.
    fn counts_repeats_only(&self) -> bool {
        self.checks_order() && self.kept().is_none()
    }

    /// For a call of a function that is [`Purity::Unproven`]: its purity, asked for with the proof
    /// if that pays by now, a build before made it, or the call is of a page `tried` in several
    /// orders. When this call counts towards that, also whether it was made before.
    fn prove_if_it_pays(
        &self,
        f: FnHandle,
        call: Option<PureCall>,
        linked: bool,
        tried: bool,
    ) -> (Purity, Option<(PureCall, bool)>) {
        let Some(call) = call else {
            return (Purity::Unproven, None);
        };
        let counts_repeats_only = self.counts_repeats_only();
        let before = self.kept().and_then(|k| k.proved(f));
        if before == Some(false) && !tried {
            return (Purity::Unproven, None);
        }
        let known_to_pay = tried || before == Some(true);
        {
            let mut pure = lock(&self.pure);
            let pure = &mut *pure;
            let (later, takes) = (proof_takes(true), proof_takes(pure.looked_at_one));
            let of_it = pure.unproven.entry(f).or_default();
            let (saves_calls, again) = of_it.pays(&call, takes);
            // What only the first proof takes, all of them share.
            let saves_trips = || {
                let stage = *lock(&self.stage);
                of_it.trips.pay(later, stage) && pure.trips.pay(takes, stage)
            };
            // (Where only calls made before count, this may be another.)
            if !known_to_pay
                && !saves_calls
                && (counts_repeats_only && !again || linked || !saves_trips())
            {
                return (Purity::Unproven, Some((call, again)));
            }
        }
        (self.prove(f), None)
    }

    /// The purity of `f`, asked for with the proof. What its calls gave until now is kept for the next
    /// build where it is proven: the proof holds for them as well.
    fn prove(&self, f: FnHandle) -> Purity {
        let purity = lock(&self.runtime)
            .as_mut()
            .map_or(Purity::Unknown, |r| r.purity(f, true));
        let gave = {
            let mut pure = lock(&self.pure);
            pure.looked_at_one = true;
            pure.known.insert(f, purity);
            pure.looked_at.insert(f);
            pure.unproven.remove(&f).map(|of_it| of_it.gave)
        };
        if let Some(kept) = self.kept()
            && matches!(purity, Purity::Proven | Purity::ProvenDates)
        {
            for given in gave.into_iter().flatten() {
                if (given.dates == 0 || purity == Purity::ProvenDates)
                    && let Some(key) = self.kept_key(f, &given.call, given.dates > 0)
                {
                    kept.learn(f, key, given.answer);
                }
            }
        }
        purity
    }

    /// Prove the functions whose calls were too quick, or too few, for a proof to pay in this build, where
    /// it pays in the next ones: those needn't make the calls.
    fn prove_for_the_next_build(&self) {
        let to_prove: Vec<FnHandle> = {
            let pure = lock(&self.pure);
            let saves = |of_it: &Unproven| LONGEST_TRIP / 2 * of_it.gave.len() as u32;
            let worth: Vec<_> = (pure.unproven.iter())
                .map(|(f, of_it)| (*f, saves(of_it)))
                .filter(|(_, saves)| !saves.is_zero() && *saves >= proof_takes(true))
                .collect();
            let all: Duration = worth.iter().map(|(_, saves)| *saves).sum();
            if all < proof_takes(pure.looked_at_one) {
                return;
            }
            worth.into_iter().map(|(f, _)| f).collect()
        };
        for f in to_prove {
            self.prove(f);
        }
    }

    /// The key of a call of a function of this `purity`, when what it gives may be remembered, and
    /// how many `Date`s the arguments hold.
    fn pure_call(
        &self,
        f: FnHandle,
        purity: Purity,
        this: This<'_>,
        args: &[Value],
        safe: &[usize],
        settle: Settle,
    ) -> (Option<PureCall>, usize) {
        if matches!(purity, Purity::Unknown | Purity::Unproven) {
            return (None, 0);
        }
        // What it looks up is as much an argument as the name it is given.
        let with_variable;
        let args = if purity == Purity::LooksUp {
            let Some(variable) = looked_up(this, args) else {
                return (None, 0);
            };
            with_variable = [args, &[variable]].concat();
            &with_variable
        } else {
            args
        };
        let mut pure = lock(&self.pure);
        let found = look_through(args, &mut pure.looks);
        let dates_ok = match purity {
            Purity::Unknown | Purity::Unproven => false,
            Purity::Proven | Purity::LooksUp => found.dates == 0,
            // Two `Date`s of the same time may be one object or two, which the key doesn't say.
            Purity::ProvenDates => found.dates < 2,
            Purity::Declared => true,
        };
        let PureMemo { looks, ids, .. } = &mut *pure;
        let key = (found.plain && dates_ok)
            .then(|| args.iter().map(|a| plain_key(a, looks, ids)).collect())
            .flatten()
            .map(|args| (f, settle, this.safe_string(), args, safe.to_vec()));
        (key, found.dates)
    }

    /// See [`JsRuntime::skips_check`].
    fn skips_check(&self, f: FnHandle) -> bool {
        if let Some(known) = lock(&self.pure).skipped.get(&f) {
            return *known;
        }
        let skips = lock(&self.runtime)
            .as_mut()
            .is_some_and(|r| r.skips_check(f));
        lock(&self.pure).skipped.insert(f, skips);
        skips
    }

    /// What a page can use of a call's result, or why it can't.
    fn called(&self, r: JsResult<Decoded>) -> Result<Decoded, String> {
        match r {
            JsResult::Ok(d) => match returned_problem(&d) {
                Some(why) => Err(why),
                None => Ok(d),
            },
            JsResult::Thrown(e) => {
                let place = match (&e.file, e.line) {
                    (Some(file), Some(line)) => {
                        let root = self
                            .root
                            .canonicalize()
                            .unwrap_or_else(|_| self.root.clone());
                        let file = file.canonicalize().unwrap_or_else(|_| file.clone());
                        let shown = file.strip_prefix(&root).unwrap_or(&file);
                        format!(" ({}:{line}:{})", shown.display(), e.column.unwrap_or(1))
                    }
                    _ => String::new(),
                };
                let head = if e.name.is_empty() {
                    e.message.clone()
                } else {
                    format!("{}: {}", e.name, e.message)
                };
                Err(format!(
                    "{FUNCTION_THREW} {head}{place}; 11ty stops the whole build here"
                ))
            }
            JsResult::Refused(r) => {
                self.note_refusal(&r);
                Err(r.why)
            }
            JsResult::Failed(f) => Err(format!("JavaScript data stopped: {}", f.message)),
        }
    }
}

/// What a computed entry gave.
#[derive(Debug)]
pub(crate) struct Gave {
    pub value: Value,
    /// It is the very list or object the key already held: only the runtime can tell.
    pub kept: bool,
}

impl Gave {
    /// A value Brrrty worked out: a list or object it made is a new one.
    pub(crate) fn made(value: Value) -> Gave {
        Gave { value, kept: false }
    }
}

/// A page's data object in the runtime, while its computed values and
/// permalink run. Forgotten when dropped.
pub(crate) struct JsPage<'a> {
    calls: &'a JsCalls,
    id: PageId,
    shown: &'a Path,
    /// Keys set in Brrrty, not yet in the runtime.
    pending: Vec<(String, Value)>,
}

impl JsPage<'_> {
    /// Call `f` with the page's data, storing the result at `set`.
    pub fn call(&mut self, f: FnHandle, set: Option<&str>) -> Result<Value, Problem> {
        self.run_steps(&[PageStep::Call(f, set)])
            .map_err(|(_, problem)| problem)?
            .pop()
            .map(|gave| gave.value)
            .ok_or_else(|| worker_failed("a call gave no result").with_path(self.shown))
    }

    /// Call the permalink function `f` with the page's data, as 11ty's `renderPermalink` does:
    /// the extension's `compileOptions.permalink` gets the function first.
    pub fn call_permalink(&mut self, f: FnHandle, hook: Hook<'_>) -> Result<Value, Problem> {
        self.run_steps(&[PageStep::Permalink(f, hook)])
            .map_err(|(_, problem)| problem)?
            .pop()
            .map(|gave| gave.value)
            .ok_or_else(|| worker_failed("a call gave no result").with_path(self.shown))
    }

    /// Call each function with the page's data, in order, storing each
    /// result at its key before the next runs: one round trip for them
    /// all, and for the keys [`JsPage::set`] is holding. `Err` is the
    /// first problem, and which call it came from (none: a key that
    /// couldn't be set).
    pub fn run(
        &mut self,
        calls: &[(FnHandle, Option<&str>)],
    ) -> Result<Vec<Gave>, (Option<usize>, Problem)> {
        let steps: Vec<PageStep<'_>> = calls
            .iter()
            .map(|(f, set)| PageStep::Call(*f, *set))
            .collect();
        self.run_steps(&steps)
    }

    /// [`JsPage::run`] for calls with values Brrrty has set between them.
    pub fn run_steps(
        &mut self,
        calls: &[PageStep<'_>],
    ) -> Result<Vec<Gave>, (Option<usize>, Problem)> {
        let id = self.id;
        let pending = std::mem::take(&mut self.pending);
        let mut steps: Vec<PageStep<'_>> = pending
            .iter()
            .map(|(key, value)| PageStep::Set(key, value))
            .collect();
        steps.extend(calls.iter().copied());
        if steps.is_empty() {
            return Ok(Vec::new());
        }
        let (results, _) = self.calls.run(Op::PageRun {
            page: id,
            steps: &steps,
        });
        let mut values = Vec::with_capacity(calls.len());
        let answered = results.len();
        for (n, r) in results.into_iter().enumerate() {
            let which = n.checked_sub(pending.len());
            let d = self
                .calls
                .problem(r, self.shown)
                .map_err(|problem| (which, problem))?;
            if which.is_some() {
                let kept = d.kept;
                let value = returned_value(d, self.shown).map_err(|problem| (which, problem))?;
                values.push(Gave { value, kept });
            }
        }
        if answered < steps.len() {
            return Err((
                None,
                worker_failed("a page's calls gave fewer results than calls").with_path(self.shown),
            ));
        }
        Ok(values)
    }

    /// Set a dotted key of the page's data. It goes with the next call,
    /// or with [`JsPage::finish`]: that is where a key that can't be set
    /// shows.
    pub fn set(&mut self, key: &str, value: &Value) {
        self.pending.push((key.to_string(), value.clone()));
    }

    /// Set what [`JsPage::set`] is holding, and close the page.
    pub fn finish(mut self) -> Result<(), Problem> {
        self.run(&[]).map(|_| ()).map_err(|(_, problem)| problem)
    }
}

impl Drop for JsPage<'_> {
    fn drop(&mut self) {
        let id = self.id;
        let mut rt = lock(&self.calls.runtime);
        if let Some(r) = rt.as_mut() {
            r.page_close(id);
        }
    }
}

/// The first path where two values differ, and how: `key order`, `keys`,
/// `length` or `value` (type, number with `-0` and `NaN`, string, date to the
/// millisecond).
pub(crate) fn first_difference(
    a: &Value,
    b: &Value,
    at: &mut Vec<PathPart>,
) -> Option<(Vec<PathPart>, &'static str)> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x.iter() {
                at.push(PathPart::Key(k.clone()));
                let found = match y.get(k) {
                    None => Some((at.clone(), "keys")),
                    Some(w) => first_difference(v, w, at),
                };
                at.pop();
                if found.is_some() {
                    return found;
                }
            }
            if x.len() != y.len() {
                return Some((at.clone(), "keys"));
            }
            (!x.keys().eq(y.keys())).then(|| (at.clone(), "key order"))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (v, w)) in x.iter().zip(y.iter()).enumerate() {
                at.push(PathPart::Index(i));
                let found = first_difference(v, w, at);
                at.pop();
                if found.is_some() {
                    return found;
                }
            }
            (x.len() != y.len()).then(|| (at.clone(), "length"))
        }
        (Value::Number(x), Value::Number(y)) => {
            let same = (x.is_nan() && y.is_nan())
                || (x == y && x.is_sign_negative() == y.is_sign_negative());
            (!same).then(|| (at.clone(), "value"))
        }
        (Value::Date(x), Value::Date(y)) => (x != y).then(|| (at.clone(), "value")),
        (x, y) => (x != y).then(|| (at.clone(), "value")),
    }
}

/// `node_modules` and every `.js`, `.cjs` and `.mjs` file in the project
/// outside it and outside dot folders, relative to `root`.
fn coarse_reads(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("node_modules")];
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let path = rel.join(&*name);
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if name != "node_modules" && !name.starts_with('.') {
                        stack.push(path);
                    }
                }
                Ok(t) if t.is_file() && super::rhai::is_js(&name) => out.push(path),
                _ => {}
            }
        }
    }
    if !root.join("node_modules").exists() {
        out.remove(0);
    }
    out
}

/// The problem for a runtime that stopped: the build can't go on.
pub(crate) fn worker_failed(why: &str) -> Problem {
    Problem::error(codes::JS_WORKER_FAILED, format!("JavaScript data stopped: {why}"))
        .with_help("Brrrty stopped the build. This is a bug in Brrrty when your data files did nothing unusual; please report it.")
}

fn worker_failed_with(f: &RuntimeFailure) -> Problem {
    let mut p = worker_failed(&f.message);
    if f.stopped {
        p.help = Some("Brrrty stopped the build on a signal (Ctrl-C or SIGTERM).".into());
        return p;
    }
    if !f.stderr_tail.is_empty() {
        p.message.push_str("\nNode's last lines:\n");
        p.message.push_str(&f.stderr_tail.join("\n"));
    }
    p.help = Some(
        "A data file that calls process.exit(), or closes descriptors it didn't open, stops the build; otherwise this is a bug in Brrrty, please report it."
            .into(),
    );
    p
}

/// How the message for a call of the site's code that threw starts.
const FUNCTION_THREW: &str = "a function from JavaScript data threw";

/// Whether `p` is the site's own code throwing, which stops 11ty too: a function a template calls,
/// or a JavaScript template.
pub(crate) fn site_code_threw(p: &Problem) -> bool {
    p.code == codes::JS_DATA_ERROR || p.message.contains(FUNCTION_THREW)
}

/// The problem for a data file that threw, at the place the error names
/// (relative to the project) when it has one, else at the data file.
pub(crate) fn thrown_problem(e: &JsError, shown: &Path, root: &Path) -> Problem {
    let mut head = if e.name.is_empty() {
        e.message.clone()
    } else {
        format!("{}: {}", e.name, e.message)
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let place = e.file.as_ref().map(|f| {
        let f = f.canonicalize().unwrap_or_else(|_| f.clone());
        f.strip_prefix(&root).map(Path::to_path_buf).unwrap_or(f)
    });
    let p = match (&place, e.line) {
        (Some(file), Some(line)) => {
            if file != shown {
                head.push_str(&format!(" (loading {})", shown.display()));
            }
            Problem::error(codes::JS_DATA_ERROR, head)
                .with_path(file)
                .at(line as usize, e.column.unwrap_or(1) as usize)
        }
        _ => Problem::error(codes::JS_DATA_ERROR, head).with_path(shown),
    };
    // Node's and the worker's own frames say nothing to the site's author;
    // the rest do, with paths inside the project shown relative to it.
    let prefix = format!("{}/", root.display());
    let url_prefix = format!("file://{prefix}");
    let frames: Vec<String> = e
        .stack
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with("at ")
                && !l.contains("node:")
                && !l.contains("[eval")
                && !l.contains("brrrty-worker-source.mjs")
        })
        .take(5)
        .map(|l| l.replace(&url_prefix, "").replace(&prefix, ""))
        .collect();
    let mut help = String::from("11ty stops the whole build on this file. Fix the data file.");
    if !frames.is_empty() {
        help.push_str("\nStack:\n  ");
        help.push_str(&frames.join("\n  "));
    }
    p.with_help(help)
}

/// The problem for a page that reads a key whose JavaScript value can't
/// cross exactly.
pub(crate) fn value_problem(keys: &str, file: &Path, at: &[PathPart], what: &str) -> Problem {
    Problem::error(
        codes::JS_DATA_VALUE,
        format!(
            "this page uses {keys} from {}, whose {} is {what}, which can't cross from JavaScript to Brrrty exactly",
            file.display(),
            path_text(at)
        ),
    )
    .with_help("Give the data file plain values there: objects, arrays, strings, numbers, booleans, null or Dates. For a luxon DateTime, use .toJSDate() or a formatted string.")
}

/// The first part of a decoded data file's value a build can't use, and
/// what it is: a refused value, or a function where 11ty would read it as a
/// value. Functions are fine elsewhere: under `eleventyComputed`, as
/// `permalink`, and anywhere outside the keys that change how a page is
/// built, where templates call them.
pub(crate) fn first_unusable(d: &Decoded) -> Option<(Vec<PathPart>, String)> {
    first_unusable_in(d, &[], false)
}

/// [`first_unusable`] for a global data file whose key is `file_key`; with `lazy`, a refused part
/// that doesn't change how pages are built is left to the pages that read it. The
/// file `eleventyDataSchema` has its schema function at the root, and every
/// function in `eleventyComputed` is allowed, wherever its file puts it
/// (`eleventyComputed.js` exporting `date` is the key `eleventyComputed.date`).
pub(crate) fn first_unusable_in(
    d: &Decoded,
    file_key: &[String],
    lazy: bool,
) -> Option<(Vec<PathPart>, String)> {
    let whole = file_key == ["eleventyDataSchema"];
    let computed = file_key.first().map(String::as_str) == Some("eleventyComputed");
    // A refused part of a global data file is an opaque value a page can still avoid: only the
    // ones that change how pages are built (the file's own key, or a key like `layout` or `tags`
    // inside it) stop every page.
    let file_builds = file_key.first().is_some_and(|k| {
        super::BUILD_KEYS.contains(&k.strip_prefix(super::OVERRIDE_PREFIX).unwrap_or(k))
    });
    let refused = d
        .refused
        .iter()
        .find(|(p, _)| {
            !lazy
                || file_builds
                || match p.first() {
                    None => true,
                    Some(PathPart::Key(k)) => super::BUILD_KEYS
                        .contains(&k.strip_prefix(super::OVERRIDE_PREFIX).unwrap_or(k)),
                    Some(_) => false,
                }
        })
        .cloned()
        .or_else(|| handed_back(d, file_builds));
    let function = d
        .functions
        .iter()
        .find(|(p, _)| !(computed || function_allowed(p) || whole && p.is_empty()))
        .map(|(p, _)| (p.clone(), "a function".to_string()));
    match (refused, function) {
        (Some(r), Some(f)) => Some(if r.0.len() <= f.0.len() { r } else { f }),
        (r, f) => r.or(f),
    }
}

/// The first part of other data that can't cross ([`brrrty_js::StandsFor`]) which a data file gives
/// under a key that changes how pages are built, or anywhere if its own key is one
/// (`file_builds`), and what it is. Anywhere else, the page that reads it is refused.
pub(crate) fn handed_back(d: &Decoded, file_builds: bool) -> Option<(Vec<PathPart>, String)> {
    match &d.value {
        v if file_builds => {
            let mut path = Vec::new();
            withheld_in(v, &mut path).map(|what| (path, what))
        }
        Value::Object(o) => shaping_withheld(o.iter()),
        // value-wildcard-ok: only an object has keys that change how pages are built
        _ => None,
    }
}

/// The first part that can't cross of the `entries` whose keys change how a page is built, and what
/// it is.
pub(crate) fn shaping_withheld<'v>(
    entries: impl Iterator<Item = (&'v String, &'v Value)>,
) -> Option<(Vec<PathPart>, String)> {
    entries
        .filter(|(k, _)| {
            super::BUILD_KEYS.contains(&k.strip_prefix(super::OVERRIDE_PREFIX).unwrap_or(k))
        })
        .find_map(|(k, v)| {
            let mut path = vec![PathPart::Key(k.clone())];
            withheld_in(v, &mut path).map(|what| (path, what))
        })
}

/// What the first part of `v` that can't cross is; `path` then leads to it.
fn withheld_in(v: &Value, path: &mut Vec<PathPart>) -> Option<String> {
    let mut inside = |part: PathPart, v: &Value| {
        path.push(part);
        let found = withheld_in(v, path);
        if found.is_none() {
            path.pop();
        }
        found
    };
    match v {
        // One with a handle is among [`Decoded::refused`].
        Value::Refused(r) => r
            .kept
            .is_none()
            .then(|| format!("a value whose {}", r.what)),
        Value::Object(o) => o
            .iter()
            .find_map(|(k, v)| inside(PathPart::Key(k.clone()), v)),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, v)| inside(PathPart::Index(i), v)),
        Value::Map(m) => m
            .iter()
            .enumerate()
            .find_map(|(i, (_, v))| inside(PathPart::Entry(format!(".get(<key {i}>)")), v)),
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_) => None,
    }
}

/// A template's own `data` with each Buffer the worker kept named by its key and file, and `d`
/// without those refusals, for [`first_unusable`] to judge the rest. A Buffer under a key that
/// changes how pages are built, or in a `Map`, stays one of the rest.
pub(crate) fn keep_in_node(d: &Decoded, file: &Path) -> (Value, Decoded) {
    let mut value = d.value.clone();
    let mut rest = d.clone();
    rest.refused.retain(|(path, _)| {
        let builds = matches!(path.first(), Some(PathPart::Key(k))
            if super::BUILD_KEYS.contains(&k.strip_prefix(super::OVERRIDE_PREFIX).unwrap_or(k)));
        let Some(Value::Refused(refused)) = part_mut(&mut value, path) else {
            return true;
        };
        if builds || refused.kept.is_none() {
            return true;
        }
        refused.what = refused_text(path, file, refused).into();
        false
    });
    (value, rest)
}

/// How a page that reads a refused part is told what it is.
fn refused_text(path: &[PathPart], file: &Path, what: &str) -> String {
    format!("{} (from {}) is {what}", path_text(path), file.display())
}

/// The part of `v` at `path`, when the path leads into it.
fn part_mut<'v>(v: &'v mut Value, path: &[PathPart]) -> Option<&'v mut Value> {
    let Some((first, rest)) = path.split_first() else {
        return Some(v);
    };
    match (first, v) {
        (PathPart::Key(k), Value::Object(o)) => part_mut(Arc::make_mut(o).get_mut(k)?, rest),
        (PathPart::Index(i), Value::Array(a)) => part_mut(Arc::make_mut(a).get_mut(*i)?, rest),
        // value-wildcard-ok: a path that doesn't lead into the value there can't be followed
        _ => None,
    }
}

/// A global data file's value with each refused part (which [`first_unusable_in`] let through,
/// with `lazy`) as an opaque [`Value::Refused`]: a page that never touches it builds, and one that
/// does is refused. `None` when a path can't be followed, so the caller refuses as before.
///
/// `stand_ins`: whether JavaScript can be handed something to copy for it
/// ([`brrrty_js::StandsFor`]). Not for a data file, which often holds one instance in several places:
/// each would get its own, and comparing them would be wrong with no error.
pub(crate) fn lazy_value(d: &Decoded, file: &Path, stand_ins: bool) -> Option<Value> {
    let mut value = d.value.clone();
    for (path, what) in &d.refused {
        let mut refused = brrrty_js::Refused::from(refused_text(path, file, what));
        // A Map holds no refused part: all of it is refused, naming the part.
        let map = path.iter().position(|p| matches!(p, PathPart::Entry(_)));
        refused.stands_for = match map {
            _ if !stand_ins => None,
            Some(_) => Some(brrrty_js::StandsFor::Object),
            None => brrrty_js::StandsFor::of(what),
        };
        let at = part_mut(&mut value, &path[..map.unwrap_or(path.len())])?;
        // Another part of the same Map may have been refused already.
        if map.is_none() || !matches!(at, Value::Refused(_)) {
            *at = Value::Refused(refused);
        }
    }
    Some(value)
}

/// One `addGlobalData` value of a JavaScript config, with its refused parts (by their paths
/// inside it) as opaque [`Value::Refused`], as in a global data file: a page that never touches
/// one builds, and one that does is refused by name. The part and what it is when every page
/// has to be refused instead, as `name` or the part is a key that changes how pages are built.
pub fn config_global_value(
    name: &str,
    value: &Value,
    refused: Vec<(Vec<PathPart>, String)>,
    file: &Path,
) -> Result<Value, (String, String)> {
    let keys: Vec<String> = name.split('.').map(str::to_string).collect();
    // Rooted at the name's keys, so a refusal's path is where a page reads it.
    let root: Vec<PathPart> = keys.iter().cloned().map(PathPart::Key).collect();
    let mut nested = value.clone();
    for key in keys.iter().rev() {
        nested = Value::Object(Arc::new([(key.clone(), nested)].into_iter().collect()));
    }
    let decoded = Decoded {
        value: nested,
        functions: Vec::new(),
        refused: refused
            .into_iter()
            .map(|(p, what)| ([root.as_slice(), &p].concat(), what))
            .collect(),
        safe: false,
        buffer: false,
        kept: false,
    };
    let lazy = match first_unusable_in(&decoded, &keys, true) {
        Some(unusable) => Err(unusable),
        None => lazy_value(&decoded, file, true)
            .and_then(|mut v| part_mut(&mut v, &root).map(|v| std::mem::replace(v, Value::Null)))
            .ok_or_else(|| decoded.refused[0].clone()),
    };
    lazy.map_err(|(at, what)| (path_text(&at), what))
}

/// Whether a function at `path` of a data file's value is one a build can
/// call: not at the root, and not inside a key that changes how a page is
/// built, except a `permalink` function and the functions of
/// `eleventyComputed`.
pub(crate) fn function_allowed(path: &[PathPart]) -> bool {
    let Some(PathPart::Key(first)) = path.first() else {
        return false;
    };
    let key = first.strip_prefix(super::OVERRIDE_PREFIX).unwrap_or(first);
    if !super::BUILD_KEYS.contains(&key) {
        return true;
    }
    key == "eleventyComputed"
        || (key == "eleventyDataSchema" && path.len() == 1)
        || (key == "permalink" && path.len() == 1)
}

/// The first part of a decoded value that can't cross, and what it is: a
/// refused value, or a function read as a value.
pub(crate) fn first_inexact(d: &Decoded) -> Option<(Vec<PathPart>, String)> {
    let refused = d.refused.first().cloned();
    let function = d
        .functions
        .first()
        .map(|(p, _)| (p.clone(), "a function".to_string()));
    match (refused, function) {
        (Some(r), Some(f)) => Some(if r.0.len() <= f.0.len() { r } else { f }),
        (r, f) => r.or(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brrrty_js::runtime::*;

    #[test]
    fn arguments_that_hold_code_are_told_apart() {
        let list = |v: Value| Value::Array(Arc::new(vec![v]));
        let code = Value::Function(FnHandle(1, false));
        assert!(holds_code(&code, 2));
        assert!(holds_code(&list(list(code.clone())), 2));
        assert!(!holds_code(&list(list(list(code))), 2));
        assert!(!holds_code(&list(Value::Null), 2));
    }

    #[test]
    fn a_worker_brrrty_stopped_is_not_called_a_bug() {
        let mut f = RuntimeFailure {
            message: "Node exited with status 1".into(),
            stderr_tail: vec!["boom".into()],
            stopped: false,
            again: false,
        };
        let p = worker_failed_with(&f);
        let help = p.help.unwrap_or_default();
        assert!(help.contains("bug in Brrrty"), "{help}");
        assert!(!help.contains("descriptor 1"), "{help}");
        f.stopped = true;
        let p = worker_failed_with(&f);
        let help = p.help.unwrap_or_default();
        assert!(!help.contains("bug"), "{help}");
        assert!(help.contains("signal"), "{help}");
    }

    #[test]
    fn differences_are_found_at_their_path() {
        let v = |j: serde_json::Value| Value::from_json(&j);
        let at = |a: &Value, b: &Value| {
            first_difference(a, b, &mut Vec::new())
                .map(|(p, how)| format!("{} {how}", path_text(&p)))
        };
        let a = v(serde_json::json!({"a": [1, {"b": 2}], "c": "x"}));
        assert_eq!(at(&a, &a.clone()), None);
        let b = v(serde_json::json!({"a": [1, {"b": 3}], "c": "x"}));
        assert_eq!(at(&a, &b), Some("data.a[1].b value".into()));
        let b = v(serde_json::json!({"c": "x", "a": [1, {"b": 2}]}));
        assert_eq!(at(&a, &b), Some("data key order".into()));
        let b = v(serde_json::json!({"a": [1], "c": "x"}));
        assert_eq!(at(&a, &b), Some("data.a length".into()));
        let b = v(serde_json::json!({"a": [1, {"b": 2}], "c": "x", "d": 1}));
        assert_eq!(at(&a, &b), Some("data keys".into()));
        let z = at(&Value::Number(-0.0), &Value::Number(0.0));
        assert_eq!(z, Some("data value".into()));
        assert_eq!(at(&Value::Number(f64::NAN), &Value::Number(f64::NAN)), None);
    }

    #[test]
    fn without_load_hooks_node_modules_and_every_project_script_count() {
        let t = tempfile::tempdir().unwrap();
        for f in [
            "a.js",
            "lib/b.mjs",
            "lib/c.cjs",
            "lib/d.json",
            "node_modules/x/index.js",
            ".git/hooks/e.js",
        ] {
            let p = t.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let mut got = coarse_reads(t.path());
        got.sort();
        assert_eq!(
            got,
            ["a.js", "lib/b.mjs", "lib/c.cjs", "node_modules"]
                .iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_proof_is_made_once_the_calls_it_would_have_saved_took_as_long() {
        let ms = Duration::from_millis;
        let call = |n: f64| {
            (
                FnHandle(1, false),
                Settle::AsIs,
                "keep",
                vec![PlainArg::Number(n.to_bits())],
                Vec::new(),
            )
        };
        // How many calls with the same argument are made until it is, when each takes `took`.
        let until = |took: Duration, at_once: u32| {
            let mut u = Unproven::default();
            (0..10_000)
                .position(|_| {
                    let (pays, _) = u.pays(&call(1.0), ms(40));
                    u.took(took, at_once);
                    pays
                })
                .unwrap()
        };
        assert_eq!(until(ms(1), 1), 40);
        // Eight at once: each waited for the other seven.
        assert_eq!(until(ms(8), 8), 40);
        assert_eq!(until(ms(500), 1), LEAST_REPEATS as usize);
        // Different calls: nothing would be saved.
        let mut u = Unproven::default();
        assert!(!(0..1000).any(|n| {
            u.took(ms(500), 1);
            u.pays(&call(f64::from(n)), ms(40)).0
        }));
    }

    #[test]
    fn a_proof_is_made_once_answering_at_once_pays_for_it() {
        let us = Duration::from_micros;
        let proof = Duration::from_millis(40);
        // How many of `pages` have begun when it is, with ten calls on each.
        let until_when = |trip: Duration, replayed: bool, pages: usize| {
            let mut trips = Trips::default();
            (1..=pages).find(|&begun| {
                let stage = Stage {
                    number: 1,
                    pages,
                    begun,
                };
                (0..10).for_each(|_| trips.note(trip, replayed, stage));
                trips.pay(proof, stage)
            })
        };
        let until = |trip, pages| until_when(trip, false, pages);
        // Half of 40 us, 200 us a page: the pages to come make up for it twice from 400 of them on.
        assert_eq!(until(us(40), 420), Some(LEAST_PAGES));
        // Fewer don't, and all of them don't make up for it once.
        assert_eq!(until(us(40), 150), None);
        // They do once, which shows when it has happened.
        assert_eq!(until(us(40), 300), Some(200));
        // With the order check, which runs each again, that is four times as much.
        assert_eq!(until_when(us(40), true, 120), Some(LEAST_PAGES));
        assert_eq!(until_when(us(40), true, 40), None);
        // A call that waited for something else says no more than a slow one.
        assert_eq!(until(us(50_000), 60), None);

        // Another stage's pages make calls of their own.
        let content = Stage {
            number: 1,
            pages: 1000,
            begun: 1000,
        };
        let mut trips = Trips::default();
        (0..1000).for_each(|_| trips.note(us(40), false, content));
        let layouts = Stage {
            number: 2,
            pages: 1000,
            begun: 20,
        };
        assert!(!trips.pay(proof, layouts));
        trips.note(us(40), false, layouts);
        assert!(!trips.pay(proof, layouts));
        (0..1000).for_each(|_| trips.note(us(40), false, layouts));
        assert!(trips.pay(proof, layouts));
    }

    /// A runtime whose functions have the purity `.0`, count their calls and return the last
    /// argument.
    struct Fake(Purity, Arc<std::sync::atomic::AtomicUsize>);

    impl JsRuntime for Fake {
        fn purity(&mut self, _: FnHandle, _: bool) -> Purity {
            self.0
        }
        fn call(&mut self, _: FnHandle, _: This<'_>, a: &[Value], _: Settle) -> JsResult<Decoded> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            JsResult::Ok(Decoded {
                value: a.last().cloned().unwrap_or(Value::Null),
                functions: Vec::new(),
                refused: Vec::new(),
                safe: false,
                buffer: false,
                kept: false,
            })
        }
        fn set_argument(&mut self, _: &Value) -> JsResult<()> {
            unreachable!()
        }
        fn load(&mut self, _: &Path, _: bool) -> JsResult<Decoded> {
            unreachable!()
        }
        fn page_open(
            &mut self,
            _: &Value,
            _: &[(String, String)],
            _: &[String],
        ) -> JsResult<PageId> {
            unreachable!()
        }
        fn page_vars(&mut self, _: PageId, _: FnHandle, _: &[String]) -> JsResult<Vec<String>> {
            unreachable!()
        }
        fn page_call(&mut self, _: PageId, _: FnHandle, _: Option<&str>) -> JsResult<Decoded> {
            unreachable!()
        }
        fn page_set(&mut self, _: PageId, _: &str, _: &Value) -> JsResult<()> {
            unreachable!()
        }
        fn page_close(&mut self, _: PageId) {
            unreachable!()
        }
        fn reads(&mut self) -> JsResult<Vec<PathBuf>> {
            unreachable!()
        }
        fn loads_changed(&mut self) -> JsResult<Vec<(PathBuf, Decoded)>> {
            unreachable!()
        }
        fn begin_calls(&mut self) -> JsResult<()> {
            unreachable!()
        }
        fn set_filters(&mut self, _: Filters) {
            unreachable!()
        }
        fn template_setup(
            &mut self,
            _: &[String],
            _: &[(String, u32)],
            _: &[String],
            _: &Twins,
        ) -> JsResult<()> {
            unreachable!()
        }
        fn markdown_setup(&mut self, _: FnHandle) -> JsResult<()> {
            unreachable!()
        }
        fn load_template(&mut self, _: &Path, _: bool) -> JsResult<LoadedTemplate> {
            unreachable!()
        }
        fn load_custom_template(
            &mut self,
            _: &Path,
            _: &str,
            _: &str,
            _: bool,
        ) -> JsResult<LoadedTemplate> {
            unreachable!()
        }
        fn render(
            &mut self,
            _: TemplateId,
            _: &Value,
            _: Option<&Value>,
            _: &[(String, String)],
            _: &mut FilterCall<'_>,
        ) -> JsResult<Decoded> {
            unreachable!()
        }
        fn render_string(
            &mut self,
            _: &str,
            _: &Path,
            _: Contents<'_>,
            _: &Value,
            _: &[(String, String)],
            _: bool,
            _: &mut FilterCall<'_>,
        ) -> JsResult<Decoded> {
            unreachable!()
        }
        fn verify_with(
            &mut self,
            _left: &[u64],
            _: &brrrty_js::runtime::WhoNames<'_>,
        ) -> JsResult<Vec<u64>> {
            unreachable!()
        }
    }

    struct Called {
        calls: JsCalls,
        made: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Called {
        fn new(purity: Purity) -> Called {
            let made = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let calls = JsCalls {
                runtime: Mutex::new(Some(Box::new(Fake(purity, made.clone())))),
                root: PathBuf::new(),
                failed: Mutex::new(None),
                impure: Mutex::new(Vec::new()),
                filters: Mutex::new(None),
                again: Default::default(),
                next_page: Default::default(),
                pure: Default::default(),
                asking: Default::default(),
                waiting: Default::default(),
                stage: Default::default(),
                checks_order: Default::default(),
                safe_strings: Default::default(),
                kept: Default::default(),
                prints: Default::default(),
            };
            Called { calls, made }
        }

        fn call(&self, args: &[Value]) -> Value {
            self.calls
                .call(
                    FnHandle(1, false),
                    This::Value(&Value::Undefined),
                    args,
                    Settle::Await,
                )
                .unwrap()
        }

        fn made(&self) -> usize {
            self.made.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    fn object(entries: Vec<(&str, Value)>) -> Value {
        Value::Object(Arc::new(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        ))
    }

    fn list(items: Vec<Value>) -> Value {
        Value::Array(Arc::new(items))
    }

    /// 100 pages, each holding the site's one global data (about 3,000 values), and `more`.
    fn pages(more: &Value) -> Vec<Value> {
        let global = list(
            (0..1000)
                .map(|i| {
                    object(vec![
                        ("id", Value::Number(f64::from(i))),
                        ("t", Value::String("x".into())),
                    ])
                })
                .collect(),
        );
        (0..100)
            .map(|i| {
                let data = vec![
                    ("title", Value::Number(f64::from(i))),
                    ("site", global.clone()),
                    ("more", more.clone()),
                ];
                object(vec![("data", object(data))])
            })
            .collect()
    }

    /// How many values 20 calls look at, each given a list of its own of the same pages.
    fn visits_of_calls(purity: Purity, more: Value) -> usize {
        let called = Called::new(purity);
        let pages = pages(&more);
        VISITS.with(|n| n.set(0));
        for _ in 0..20 {
            called.call(&[list(pages.clone())]);
        }
        VISITS.with(|n| n.get())
    }

    /// Every item of a collection holds the global data. Looking through it once per item and call
    /// is 6 million values here.
    #[test]
    fn a_call_looks_through_the_data_its_pages_share_once() {
        for purity in [
            Purity::Proven,
            Purity::ProvenDates,
            Purity::Declared,
            Purity::Unknown,
        ] {
            let visits = visits_of_calls(purity, Value::Null);
            assert!(visits < 60_000, "{purity:?}: {visits} visits");
        }
        // A function in the data: never plain, so nothing is known of the filter at any call.
        let visits = visits_of_calls(Purity::Proven, Value::Function(FnHandle(9, false)));
        assert!(visits < 60_000, "not plain: {visits} visits");
    }

    #[test]
    fn a_pure_function_given_the_same_large_list_is_called_once() {
        let called = Called::new(Purity::Proven);
        let same = list(pages(&Value::Null));
        for _ in 0..5 {
            assert!(called.call(std::slice::from_ref(&same)) == same);
        }
        assert_eq!(called.made(), 1);
        // One page of another list differs.
        let mut other = pages(&Value::Null);
        other[7] = Value::Null;
        let other = list(other);
        assert!(called.call(std::slice::from_ref(&other)) == other);
        assert_eq!(called.made(), 2);
    }

    /// A layout that builds a list anew on every page (`reverse`, a slice) hands the same content
    /// at another address each time.
    #[test]
    fn a_pure_function_given_equal_large_values_is_called_once() {
        let called = Called::new(Purity::Proven);
        for _ in 0..5 {
            called.call(&[list(pages(&Value::Null))]);
        }
        assert_eq!(called.made(), 1);
    }

    /// A list freed and another made in its place is another call, whatever its address.
    #[test]
    fn a_large_list_made_after_another_was_freed_is_another_call() {
        let called = Called::new(Purity::Proven);
        for i in 0..50 {
            let l = list((0..200).map(|n| Value::Number(f64::from(n + i))).collect());
            assert!(called.call(std::slice::from_ref(&l)) == l);
        }
        assert_eq!(called.made(), 50);
    }

    #[test]
    fn a_pure_function_given_equal_small_values_is_called_once() {
        let called = Called::new(Purity::Proven);
        for _ in 0..5 {
            called.call(&[object(vec![("a", list(vec![Value::Number(1.0)]))])]);
        }
        assert_eq!(called.made(), 1);
        called.call(&[object(vec![("a", list(vec![Value::Number(-0.0)]))])]);
        called.call(&[object(vec![("a", list(vec![Value::Number(0.0)]))])]);
        assert_eq!(called.made(), 3);
    }

    /// Two `Date`s of one time may be one object or two: a function only proven isn't answered
    /// from before, also where a large value holds them.
    #[test]
    fn two_dates_in_a_large_value_are_not_remembered_for_a_proven_function() {
        let date = Value::Date(brrrty_js::JsDate::INVALID);
        let large = |dates: usize| {
            let mut items: Vec<Value> = (0..200).map(|n| Value::Number(f64::from(n))).collect();
            items.extend((0..dates).map(|_| date.clone()));
            list(items)
        };
        for (purity, dates, made) in [
            (Purity::Proven, 0, 1),
            (Purity::Proven, 1, 3),
            (Purity::ProvenDates, 1, 1),
            (Purity::ProvenDates, 2, 3),
            (Purity::Declared, 2, 1),
        ] {
            let called = Called::new(purity);
            // The last one is what the call returns: a result with a `Date` isn't kept.
            let args = [large(dates), Value::String("x".into())];
            for _ in 0..3 {
                called.call(&args);
            }
            assert_eq!(called.made(), made, "{purity:?} with {dates} dates");
        }
    }
}
