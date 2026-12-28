//! Nodes beside the build's own that run the pages' transforms ([`Apart`]).
//!
//! What a site's transforms cost, 11ty and the build pay on Node's one thread. Another Node that has
//! loaded the same data gives the same for them, unless a transform uses what a page's other calls
//! left, or another page's transforms. So a build that runs the order check has all the transforms
//! it plans ahead made in one such Node: the replays, which make every call in one Node, must give
//! the same. Later builds, that go without the check, share them out over several.
//!
//! These Nodes change no file (`leaveFiles` in the worker). A call that would, or that does anything
//! else than give text, counts for nothing: the build's own Node makes it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};

use crate::client::{Frame, Role, Worker};
use crate::replay::{Boot, Loads, same_body};

/// A request may take this long, and a Node to load the site.
const PATIENCE: Duration = Duration::from_secs(120);

/// The most Nodes that share the transforms.
const MOST: usize = 3;

/// The transforms are worth another Node when they take this long: `BRRRTY_JS_APART_MS`, for the
/// tests, or as long as a few Nodes take to start.
pub(crate) fn worth(took: Duration) -> bool {
    took >= least()
}

fn least() -> Duration {
    static LEAST: std::sync::LazyLock<Duration> = std::sync::LazyLock::new(|| {
        std::env::var("BRRRTY_JS_APART_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_millis(1500))
    });
    *LEAST
}

/// How many Nodes there is room for beside the build's own.
pub(crate) fn room() -> usize {
    std::thread::available_parallelism().map_or(0, |n| (n.get() - 1).min(MOST))
}

/// One page's transforms, as sent to the build's own worker but for its id.
pub(crate) struct Call {
    pub text: Box<str>,
    /// The time the call's clock is stopped at.
    pub now: Option<f64>,
}

/// The reply, or why there is none that counts.
pub(crate) type Given = Result<Frame, String>;

/// What a Node found out by the end of the build.
#[derive(Default)]
pub(crate) struct Ended {
    pub loaded: Vec<PathBuf>,
    pub reads: Vec<PathBuf>,
}

enum Msg {
    Line(Arc<str>),
    Call(Call, Sender<Given>),
    End(Sender<Result<Ended, String>>),
}

struct Helper {
    tx: Sender<Msg>,
    /// It has loaded the site as the build did.
    ready: Arc<AtomicBool>,
    /// Whether it did, once.
    loaded: Receiver<Result<(), String>>,
    /// The calls it was given and hasn't ended.
    waiting: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
    /// Its process, until it is over.
    live: Arc<Mutex<Option<u32>>>,
    cancelled: Arc<AtomicBool>,
}

/// The Nodes, in one build.
pub(crate) struct Apart {
    helpers: Vec<Helper>,
    /// How many calls they were given.
    pub calls: usize,
}

impl Apart {
    /// `many` Nodes that load the site as `loads` says.
    pub fn start(boot: &Boot, loads: &Arc<Loads>, many: usize) -> Apart {
        let helpers = (0..many).filter_map(|_| Helper::start(boot.clone(), loads.clone()));
        Apart {
            helpers: helpers.collect(),
            calls: 0,
        }
    }

    /// The tests' sites would be done before the Nodes are there.
    pub fn wait_in_tests(&self) {
        if least().is_zero() {
            for h in &self.helpers {
                let _ = h.loaded.recv_timeout(PATIENCE);
            }
        }
    }

    pub fn many(&self) -> usize {
        self.helpers.len()
    }

    /// Wait until the first of them has loaded the site.
    pub fn wait(&self) -> Result<(), String> {
        let first = self.helpers.first().ok_or("no Node started")?;
        first
            .loaded
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| Err("its Node stopped".to_string()))
    }

    /// A value the build defined.
    pub fn line(&self, line: &Arc<str>) {
        for h in &self.helpers {
            let _ = h.tx.send(Msg::Line(line.clone()));
        }
    }

    /// Whether one of them can take a call now.
    pub fn ready(&self) -> bool {
        self.helpers.iter().any(|h| h.ready.load(Ordering::SeqCst))
    }

    /// Give the call to the one that has the least to do.
    pub fn call(&mut self, call: Call) -> Receiver<Given> {
        let (tx, rx) = mpsc::channel();
        let ready = (self.helpers.iter()).filter(|h| h.ready.load(Ordering::SeqCst));
        if let Some(h) = ready.min_by_key(|h| h.waiting.load(Ordering::SeqCst)) {
            h.waiting.fetch_add(1, Ordering::SeqCst);
            let _ = h.tx.send(Msg::Call(call, tx));
            self.calls += 1;
        }
        rx
    }

    /// The build makes no more calls: whether nothing speaks against those made here.
    pub fn end(&self) -> Result<Ended, String> {
        let ends: Vec<_> = (self.helpers.iter())
            .filter(|h| h.ready.load(Ordering::SeqCst))
            .map(|h| {
                let (tx, rx) = mpsc::channel();
                let _ = h.tx.send(Msg::End(tx));
                rx
            })
            .collect();
        let mut all = Ended::default();
        for rx in ends {
            let ended = rx.recv().map_err(|_| "a Node stopped".to_string())??;
            all.loaded.extend(ended.loaded);
            all.reads.extend(ended.reads);
        }
        Ok(all)
    }
}

impl Drop for Helper {
    /// Nothing of it is needed any more, and it wrote nothing: no waiting for Node to wind down.
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(pid) = *self.live.lock().unwrap_or_else(|e| e.into_inner()) {
            crate::client::stop_pid(pid);
        }
        self.tx = mpsc::channel().0;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Helper {
    fn start(boot: Boot, loads: Arc<Loads>) -> Option<Helper> {
        let (tx, rx) = mpsc::channel();
        let (told, loaded) = mpsc::channel();
        let ready = Arc::new(AtomicBool::new(false));
        let waiting = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("brrrty-node-apart".into())
            .stack_size(crate::client::REPLY_STACK)
            .spawn({
                let (ready, waiting, live) = (ready.clone(), waiting.clone(), live.clone());
                let cancelled = cancelled.clone();
                move || {
                    let started =
                        Worker::start_as(&boot.node, &boot.root, boot.run_mode, Role::Apart(&boot));
                    let mut w = match started {
                        Ok(w) => w,
                        Err(e) => return drop(told.send(Err(e.to_string()))),
                    };
                    *live.lock().unwrap_or_else(|e| e.into_inner()) = Some(w.pid());
                    let fit = match cancelled.load(Ordering::SeqCst) {
                        true => Err("the build is over".to_string()),
                        false => load(&mut w, &loads),
                    };
                    if let Err(why) = &fit
                        && !cancelled.load(Ordering::SeqCst)
                        && crate::client::trace()
                    {
                        eprintln!("note: another Node can't run the transforms: {why}");
                    }
                    let fits = fit.is_ok();
                    w.quiet(false);
                    ready.store(fits, Ordering::SeqCst);
                    let _ = told.send(fit);
                    if fits {
                        work(&mut w, &rx, &waiting);
                    }
                    // Its process id is no longer this worker's once it is dropped.
                    *live.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    w.stop();
                }
            })
            .ok()?;
        Some(Helper {
            tx,
            ready,
            loaded,
            waiting,
            thread: Some(thread),
            live,
            cancelled,
        })
    }
}

/// Load the site as the build did, in its order, each load with the clock and random values it read
/// there. `Err` when anything comes out otherwise.
fn load(w: &mut Worker, loads: &Loads) -> Result<(), String> {
    w.deadline = Some(PATIENCE);
    leaves_files(w)?;
    send(
        w,
        &json!({"op": "hideFiles", "missed": loads.missed}).to_string(),
    )?;
    for l in &loads.loads {
        let feed = l.clock.as_deref().unwrap_or("[]");
        let got = w
            .exchange(&l.text, Some(feed), "a load in another Node")
            .map_err(|f| f.message)?;
        if !same_body(&got.body, &l.body) {
            let thrown = got.head.get("thrown").and_then(|t| t.get("message"));
            let thrown = thrown.map_or_else(String::new, |m| format!(": {m}"));
            return Err(format!("{} loads otherwise there{thrown}", l.path));
        }
    }
    let begun = send(w, r#"{"op":"callsBegin"}"#)?;
    let is = |k: &str| begun.head.get(k).and_then(Json::as_bool) == Some(true);
    let changed = begun.head.get("changed").and_then(Json::as_array);
    let frozen = begun.head.get("exports").and_then(Json::as_str) == Some("frozen");
    if begun.head.get("handles").and_then(Json::as_u64) != Some(loads.load_handles)
        || changed.is_some_and(|c| !c.is_empty())
        || is("protos")
        || frozen != loads.plain
    {
        return Err("the data loads otherwise there".into());
    }
    if is("after") {
        return Err(
            "code of the site's runs after the pages, and may use what transforms left".into(),
        );
    }
    leaves_files(w)
}

fn send(w: &mut Worker, text: &str) -> Result<Frame, String> {
    let frame = w
        .exchange(text, None, "a request of the transforms' Node")
        .map_err(|f| f.message)?;
    match frame.head.get("again") {
        Some(why) => Err(why.to_string()),
        None => Ok(frame),
    }
}

/// From now on the site's code changes no file; `Err` when it tried to since this was last asked.
fn leaves_files(w: &mut Worker) -> Result<(), String> {
    let frame = send(w, r#"{"op":"leaveFiles","on":true}"#)?;
    match frame.head.get("why").and_then(Json::as_str) {
        Some(why) => Err(format!("the site's code may change files ({why})")),
        None => Ok(()),
    }
}

fn work(w: &mut Worker, rx: &Receiver<Msg>, waiting: &AtomicUsize) {
    // The first thing that went wrong: what comes after may follow from it.
    let mut wrong: Option<String> = None;
    for msg in rx {
        match msg {
            Msg::Line(line) => {
                if wrong.is_none()
                    && let Err(f) = w.write_line(&line)
                {
                    wrong = Some(f.message);
                }
            }
            Msg::Call(call, tx) => {
                let given = match &wrong {
                    Some(why) => Err(why.clone()),
                    None => run(w, &call),
                };
                if let Err(why) = &given {
                    wrong.get_or_insert_with(|| why.clone());
                }
                waiting.fetch_sub(1, Ordering::SeqCst);
                let _ = tx.send(given);
            }
            Msg::End(tx) => {
                // Calls that went wrong were made again: only what no call told counts here.
                // Of a Node that stopped nothing tells that.
                let _ = tx.send(end(w));
            }
        }
    }
}

fn run(w: &mut Worker, call: &Call) -> Given {
    let now = match call.now {
        Some(ms) => format!("{{\"now\":{ms},{}", call.text.trim_start_matches('{')),
        None => call.text.to_string(),
    };
    let frame = w
        .exchange(&now, None, "a page's transforms in another Node")
        .map_err(|f| f.message)?;
    if w.was_asked() {
        return Err("a transform asked for a filter".into());
    }
    if let Some(why) = frame.not_only_text() {
        return Err(why);
    }
    leaves_files(w)?;
    Ok(frame)
}

fn end(w: &mut Worker) -> Result<Ended, String> {
    let started = Instant::now();
    send(w, r#"{"op":"filesWritten"}"#)?;
    let last = send(w, r#"{"op":"exportsFinal"}"#)?;
    if !last.leaves_exports() {
        return Err("a transform changed the site's data".into());
    }
    let mut files = |op: &str| -> Result<Vec<PathBuf>, String> {
        let got = send(w, &json!({"op": op}).to_string())?;
        let list = got.value().and_then(crate::client::strings);
        Ok(list
            .ok_or_else(|| format!("{op} gave no list"))?
            .into_iter()
            .map(PathBuf::from)
            .collect())
    };
    let ended = Ended {
        loaded: files("loaded")?,
        reads: files("reads")?,
    };
    leaves_files(w)?;
    if crate::client::trace() {
        eprintln!(
            "note: another Node ended in {} ms",
            started.elapsed().as_millis()
        );
    }
    Ok(ended)
}
