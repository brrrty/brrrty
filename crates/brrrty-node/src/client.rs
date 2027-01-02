//! One Node process running the worker, and the requests Brrrty makes of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brrrty_js::Value;
use brrrty_js::copies::{self, Original};
use brrrty_js::functions::{
    Inside, KEPT_DATA_KEYS, KEPT_ITEM_KEYS, Link, MarkdownReloads, Moment, PrismLoad, PrismStep,
    Vars,
};
use brrrty_js::order_check::{self, Unsure};
use brrrty_js::runtime::{
    AddedMember, Begun, Contents, DataWait, Decoded, ExprMode, FilterCall, Filters, Finished,
    FnHandle, Hook, JsError, JsResult, JsRuntime, LoadTime, LoadedTemplate, Op, PageId, PageStep,
    PathPart, Pending, Purity, Refusal, RuntimeFailure, Settle, TemplateId, This, ThisReads,
    Waited,
};
use brrrty_js::traps::{FollowWrites, LateReads};
use serde_json::{Value as Json, json};

use crate::decode::{Piece, Pieces, decode_with, own_copy, plain_reply, whole};
use crate::find::NodeInfo;
use crate::held::{self, Held};
use crate::source_file::SourceFile;
use crate::walk_memo::{self, Walk, WalkMemo};
use crate::wire::{Added, Copied, Refs, Table};

/// The worker's source: the encoding, the computed data proxy, then the
/// protocol. Written to a file Node runs (see [`crate::source_file`]).
const WORKER_SOURCE: &str = concat!(
    include_str!("worker/encode.mjs"),
    "\n",
    include_str!("worker/proxy.mjs"),
    "\n",
    include_str!("worker/harmless.mjs"),
    "\n",
    include_str!("worker/config.mjs"),
    "\n",
    include_str!("worker/liquid.mjs"),
    "\n",
    include_str!("worker/template_config.mjs"),
    "\n",
    include_str!("worker/twin_tables.mjs"),
    "\n",
    include_str!("worker/twins.mjs"),
    "\n",
    include_str!("worker/pure.mjs"),
    "\n",
    include_str!("worker/outer.mjs"),
    "\n",
    include_str!("worker/kept.mjs"),
    "\n",
    include_str!("worker/noted.mjs"),
    "\n",
    include_str!("worker/plain.mjs"),
    "\n",
    include_str!("worker/navigation.mjs"),
    "\n",
    include_str!("worker/images.mjs"),
    "\n",
    include_str!("worker/encoded.mjs"),
    "\n",
    include_str!("worker/windows.mjs"),
    "\n",
    include_str!("worker/linker.mjs"),
    "\n",
    include_str!("worker/with_locals.mjs"),
    "\n",
    include_str!("worker/main.mjs"),
);

/// The config methods that never change the pages a build writes (`worker/harmless.mjs`, which
/// the worker reads as well).
pub fn harmless_methods() -> &'static [&'static str] {
    static NAMES: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        include_str!("worker/harmless.mjs")
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.strip_suffix("\","))
            .collect()
    });
    &NAMES
}

/// The file name of the worker's source. Stack frames in it are the
/// worker's own, not the site's: `[eval` in older Node, this now.
pub const SOURCE_FILE: &str = "brrrty-worker-source.mjs";

/// The worker's source as Node is handed it: without its comment lines,
/// which are a quarter of the file. Each one leaves its line behind,
/// empty, so a line number in a stack trace is the file's.
fn worker_source() -> std::borrow::Cow<'static, str> {
    #[cfg(test)]
    {
        let pad = tests_pad::PAD.with(|p| p.get());
        if pad > 0 {
            return format!("{}\n//{}\n", base_source(), "x".repeat(pad)).into();
        }
    }
    std::borrow::Cow::Borrowed(base_source())
}

#[cfg(test)]
mod tests_pad {
    thread_local! {
        /// Extra comment bytes a test adds to the worker's source.
        pub(super) static PAD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
}

fn base_source() -> &'static str {
    static SOURCE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut out = String::with_capacity(WORKER_SOURCE.len());
        for line in WORKER_SOURCE.split('\n') {
            if !line.trim_start().starts_with("//") {
                out.push_str(line);
            }
            out.push('\n');
        }
        out.pop();
        out
    });
    &SOURCE
}

/// Where a refusal's message lacks the place of the function it is about (see `refuserNamed` in the
/// worker).
const PLACE_MARK: &str = "\u{1}place\u{1}";
/// How a refusal for listing the names in `collections` starts (`LISTS_NAMES` in the worker).
const LISTS_NAMES: &str = "lists the names in `collections`";

/// The stack of the thread that parses replies.
pub(crate) const REPLY_STACK: usize = 32 * 1024 * 1024;

/// How many of Node's last stderr lines a failure shows.
const STDERR_TAIL: usize = 20;

/// How long a stopped worker's stderr may take to reach its end: past this,
/// a process Node started still holds it, and Brrrty stops reading.
const STDERR_GRACE: Duration = Duration::from_millis(200);

/// How often a request is sent again when the worker lost the values it
/// refers to before giving up.
const AGAIN: usize = 16;

/// What a call made again without content it read counts as
/// ([`brrrty_js::traps::without_content`]).
const WITHOUT_CONTENT: &str = "withoutContent";

/// Whether a request is one the replay check runs again.
fn logged(op: &str) -> bool {
    !matches!(
        op,
        WITHOUT_CONTENT
            | "reads"
            | "info"
            | "callsBegin"
            | "missedFiles"
            | "hideFiles"
            | "leaveFiles"
            | "filesWritten"
            | "loadsChanged"
            | "exportsFinal"
            | "describe"
            | "placeOf"
            | "isPure"
            | "noted"
            | "unsureAfter"
            | "renderOver"
    )
}

/// How many bytes of requests may be written behind one Node hasn't
/// answered: less than any pipe holds.
const PIPE_SAFE: usize = 4000;

/// How long a wait for a reply looks for it before sleeping, when no other request waits.
const SPIN: Duration = Duration::from_micros(60);

/// How often a wait for a reply checks that Node still runs.
const POLL: Duration = Duration::from_millis(100);

/// The first note about a slow request, then the gap between notes.
const FIRST_NOTE: Duration = Duration::from_secs(10);
const NEXT_NOTE: Duration = Duration::from_secs(30);

/// How 11ty was started, as `ELEVENTY_RUN_MODE` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Build,
    Serve,
}

impl RunMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RunMode::Build => "build",
            RunMode::Serve => "serve",
        }
    }
}

/// Node couldn't be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerError(pub String);

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One frame from the worker, or why there is none.
type Reply = Result<Frame, String>;

pub(crate) struct Frame {
    /// A question of the worker's own (a filter a JavaScript template
    /// calls on `this`), not a reply.
    pub question: bool,
    /// The request it answers.
    pub id: u64,
    /// The reply without its value.
    pub head: Json,
    /// The decoded `ok` value, when the reply has one.
    ok: Option<Result<Decoded, String>>,
    /// The reply as sent, without its id and clock: what the replay check
    /// compares.
    pub body: Arc<str>,
    /// How many bytes of it crossed: none where it repeats an earlier one.
    pub crossed: usize,
    /// The clock and random values the request read, as JSON text.
    pub clock: Option<Box<str>>,
    /// The reply mentions a function a call made.
    pub made: bool,
    /// The worker proved that the call neither read nor changed state other
    /// calls share: the replay check has nothing to learn from it.
    pub state_free: bool,
    /// The call was a page's pass of eleventy-img's transform and nothing
    /// else: the replay check has nothing to learn from it either, if the
    /// worker says so when the calls have ended (see `verify`).
    pub images: bool,
}

impl Frame {
    /// The decoded `ok` value, when it crossed exactly.
    pub fn value(&self) -> Option<&Value> {
        match &self.ok {
            Some(Ok(d)) => Some(&d.value),
            _ => None,
        }
    }
}

/// One request that loaded data or a template, with its reply, for the
/// replay check.
pub(crate) struct LoadRecord {
    /// The request as sent, without its id.
    pub text: Box<str>,
    /// Whether it loads a template (`templateLoad`), a data file (`load`)
    /// or neither.
    pub kind: LoadKind,
    pub path: String,
    /// The extension of the `addExtension` entry that takes the file, for a
    /// template of one.
    pub custom: Option<Box<str>>,
    pub body: Arc<str>,
    pub clock: Option<Box<str>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadKind {
    Data,
    Template,
    Other,
}

/// One request made after the data files loaded, with its reply, for the
/// replay check.
#[derive(Clone)]
pub(crate) struct Record {
    /// The render that made it ([`brrrty_js::functions::unit`]); a request
    /// made outside one is a unit of its own.
    pub unit: u64,
    pub label: Arc<str>,
    /// The page the render belongs to ([`brrrty_js::functions::Unit::page`]).
    pub page: Option<usize>,
    pub op: &'static str,
    /// The function called, when the request calls one.
    pub handle: Option<u32>,
    /// The request as sent, without its id. It refers to the values the
    /// workers keep by id, which are the same in every worker.
    pub text: Held,
    pub body: Held,
    pub clock: Option<Box<str>>,
    /// The reply mentions a function a call made.
    pub made: bool,
    /// The dynamic definitions the request needs (see [`crate::wire`]),
    /// and whether it names a function a call made itself.
    pub dynamic: Vec<u32>,
    pub names_made: bool,
    /// The questions the request asked Brrrty, with the answers it got,
    /// both as sent.
    pub answers: Vec<(Box<str>, Box<str>)>,
    /// Nothing came back from it, and nothing will.
    pub one_way: bool,
    /// It ran after a call sent with it changed a value the worker kept:
    /// what it gave isn't used, and a replay's won't be the same. Or its
    /// reply says so itself (`itemTraps`, `readsKept`).
    pub unchecked: bool,
    /// See [`Frame::images`].
    pub images: bool,
    /// The link of a call ([`brrrty_js::functions::Link`]).
    pub link: Link,
    /// It took or gave a list the config keeps (see [`LentLists`]).
    pub lent: bool,
    /// Where 11ty makes it ([`brrrty_js::functions::MomentGuard`]).
    pub moment: Moment,
    /// How it left the lists it reordered, where a replay gives them to it so once a render before
    /// it did the same (see [`left_lists`]). Empty for every other call.
    pub left: Vec<Json>,
    /// When Node started it: the request's id, as Node starts requests in
    /// the order they are sent. Replies come as calls end and threads take
    /// them in any order, so the log is put in this order before the replay
    /// check reads it.
    pub at: u64,
    /// Which changes of the collection items it came after ([`brrrty_js::traps::stood`]).
    pub stood: usize,
}

/// How far the build is, as the worker sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// The config and the data files load.
    Loading,
    /// The pages call the functions: see [`JsRuntime::begin_calls`]. Only here, and in the check
    /// that ends it, can the worker have the build made again.
    Calls,
    /// [`JsRuntime::verify_with`] accepted or refused the pages' calls. What still runs are the
    /// `eleventy.after` handlers, once the pages are written: making the build again would run
    /// them twice.
    Over,
}

/// The transforms' calls that are checked while the build makes them (see [`JsRuntime::plan`]).
struct Ahead {
    planned: Arc<crate::replay::Planned>,
    /// By render, the calls still to make: which of them it is, its request, and its place in the
    /// order they are to be made in.
    calls: HashMap<u64, (usize, Arc<str>, usize)>,
    /// When Node started those made ([`Record::at`]), by that place.
    made: std::collections::BTreeMap<usize, u64>,
    /// Why what the replays make of them says nothing.
    unsure: Option<String>,
}

/// Whether a request that read `clock` drew from `Math.random` or `crypto` (see `ambient` in the
/// worker).
fn drew_random(clock: &str) -> bool {
    ["random", "bytes", "uuid", "int"]
        .iter()
        .any(|kind| clock.contains(&format!("[\"{kind}\",")))
}

/// Where notes about a slow request go.
type Notes = Box<dyn Fn(&str) + Send>;

/// The requests of one operation, how its results are shaped, the page it
/// opens, and what to call it in a note.
type Planned = (Vec<Request<'static>>, Shape, Option<PageId>, &'static str);

/// What a worker's threads share: Node itself, and where its frames go.
pub(crate) struct Mux {
    child: Mutex<Child>,
    stdin: Mutex<Option<Requests>>,
    /// Where Brrrty answers the worker's questions (a filter a JavaScript
    /// template calls on `this`).
    answers: Mutex<Option<Box<dyn Write + Send>>>,
    /// The build's filters, for the questions that write to it ([`brrrty_js::runtime::ADD_TO_PAGE`]).
    writes: Mutex<Option<Filters>>,
    /// The requests whose replies a [`Ticket`] waits for, by id: where
    /// their frames go. Any other frame goes to the worker itself.
    routes: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    /// Where slow-request notes go; stderr unless a test replaces it.
    notes: Mutex<Notes>,
    /// When the first note comes, and then how often.
    note_times: Mutex<(Duration, Duration)>,
}

/// Node's stdin.
enum Requests {
    /// The build's own Node: a line is written when the call returns.
    Now(ChildStdin),
    /// A replay's: a thread that lives as long as its Node writes the lines. Node may stop reading
    /// requests while it waits for an answer to a question of its own, so who reads its frames
    /// must never wait for a request to be written.
    Queued {
        lines: mpsc::Sender<QueuedLine>,
        /// Nothing more is wanted of Node but what is [`Requests::keep`]t.
        over: Arc<AtomicBool>,
    },
}

struct QueuedLine {
    text: Arc<str>,
    /// Written even when the replay is over.
    keep: bool,
}

impl Requests {
    fn queued(mut stdin: ChildStdin) -> std::io::Result<Requests> {
        let (lines, rx) = mpsc::channel::<QueuedLine>();
        let over = Arc::new(AtomicBool::new(false));
        let is_over = over.clone();
        std::thread::Builder::new()
            .name("brrrty-node-requests".into())
            .spawn(move || {
                for line in rx {
                    if !line.keep && is_over.load(Ordering::SeqCst) {
                        continue;
                    }
                    let sent = stdin
                        .write_all(line.text.as_bytes())
                        .and_then(|()| stdin.write_all(b"\n"));
                    if sent.is_err() {
                        break;
                    }
                }
            })?;
        Ok(Requests::Queued { lines, over })
    }

    /// Send a line. `Err`: Node reads no more.
    fn send(&mut self, text: Arc<str>) -> std::io::Result<()> {
        self.put(text, false)
    }

    /// Send a line that Node needs even when the replay is over.
    fn keep(&mut self, text: Arc<str>) -> std::io::Result<()> {
        self.put(text, true)
    }

    fn put(&mut self, text: Arc<str>, keep: bool) -> std::io::Result<()> {
        match self {
            Requests::Now(stdin) => {
                let mut bytes = Vec::with_capacity(text.len() + 1);
                bytes.extend_from_slice(text.as_bytes());
                bytes.push(b'\n');
                stdin.write_all(&bytes).and_then(|()| stdin.flush())
            }
            Requests::Queued { lines, .. } => lines
                .send(QueuedLine { text, keep })
                .map_err(|_| std::io::ErrorKind::BrokenPipe.into()),
        }
    }

    /// Send several lines, each with its line end.
    fn send_all(&mut self, text: &str) -> std::io::Result<()> {
        match self {
            Requests::Now(stdin) => stdin
                .write_all(text.as_bytes())
                .and_then(|()| stdin.flush()),
            Requests::Queued { .. } => self.send(text.trim_end_matches('\n').into()),
        }
    }
}

impl Drop for Requests {
    /// Node's stdin closes, once what is being written is.
    fn drop(&mut self) {
        if let Requests::Queued { over, .. } = self {
            over.store(true, Ordering::SeqCst);
        }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Mux {
    /// The next frame on `rx`: a reply, or a question of Node's own. `Err`
    /// is why none will come.
    fn next(
        &self,
        rx: &Receiver<Reply>,
        what: &str,
        wait: &mut Wait,
        deadline: Option<Duration>,
    ) -> Result<Frame, String> {
        // Most replies come within microseconds: look for one a few times
        // before sleeping, which costs more than the wait. Not behind other requests: Node
        // answers those first, and looking takes the processor time it needs for that.
        let alone = locked(&self.routes).len() <= 1;
        let spun = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(r) => return r,
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) if alone && spun.elapsed() < SPIN => {
                    std::hint::spin_loop()
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        loop {
            match rx.recv_timeout(POLL) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if let Some(d) = deadline
                        && now.duration_since(wait.start) > d
                    {
                        return Err(format!(
                            "{what} took more than {} s, longer than the first run allows",
                            d.as_secs()
                        ));
                    }
                    if now >= wait.next_note {
                        // Node runs one request at a time: this one may be
                        // waiting its turn behind the others.
                        let waiting = locked(&self.routes).len();
                        let behind = if waiting > 1 {
                            format!(
                                " ({waiting} requests are waiting on Node, which runs one at a time)"
                            )
                        } else {
                            String::new()
                        };
                        (locked(&self.notes))(&format!(
                            "note: still waiting on {what}, {} s{behind}",
                            wait.start.elapsed().as_secs()
                        ));
                        wait.next_note = now + locked(&self.note_times).1;
                    }
                    match wait.exited_at {
                        Some(t) if now.duration_since(t) >= POLL => {
                            return Err("Node exited without replying".to_string());
                        }
                        Some(_) => {}
                        None => {
                            if matches!(locked(&self.child).try_wait(), Ok(Some(_))) {
                                wait.exited_at = Some(now);
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("Node closed its output".to_string());
                }
            }
        }
    }

    /// Start waiting for a frame.
    fn wait(&self) -> Wait {
        let start = Instant::now();
        Wait {
            start,
            next_note: start + locked(&self.note_times).0,
            exited_at: None,
        }
    }

    /// Run the filter a question names, and send Node the answer. The
    /// answer as sent, or why it couldn't be.
    fn answer(&self, frame: &Frame, filters: &mut FilterCall<'_>) -> Result<Box<str>, String> {
        let name = frame
            .head
            .get("filter")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        // The arguments, then what `this.page` is for the caller (`callerPage`).
        let args = match &frame.ok {
            Some(Ok(d)) if d.is_exact() => match &d.value {
                Value::Array(a) if !a.is_empty() => {
                    let mut args = a.to_vec();
                    let caller = caller_page(args.pop());
                    Ok((args, caller))
                }
                _ => Err("passes its filter something Brrrty can't read".to_string()),
            },
            Some(Ok(_)) => Err(format!(
                "passes `this.{name}` a function or a value that can't cross from JavaScript to Brrrty exactly"
            )),
            _ => Err("passes its filter something Brrrty can't read".to_string()),
        };
        let writes = locked(&self.writes)
            .clone()
            .filter(|_| name.starts_with(brrrty_js::runtime::ADD_TO_PAGE));
        let reply: Box<str> = match args.and_then(|(a, caller)| {
            brrrty_js::functions::with_caller(caller, || match &writes {
                Some(f) => f(&name, &a),
                None => filters(&name, &a),
            })
        }) {
            Ok(v) => json!({"ok": encode(&v)}),
            Err(why) => json!({"refused": why}),
        }
        .to_string()
        .into();
        self.deliver(frame, &reply)?;
        Ok(reply)
    }

    /// Send `reply` to the question `frame` asked: on the answers pipe, where Node blocks for
    /// it, or, for a question it goes on running beside ([`later`]), on its stdin.
    fn deliver(&self, frame: &Frame, reply: &str) -> Result<(), String> {
        let Some(seq) = later(frame) else {
            return self.send_answer(reply);
        };
        let line = format!(
            "{{\"op\":\"answer\",\"id\":{},\"seq\":{seq},{}",
            frame.id,
            reply.strip_prefix('{').unwrap_or(reply)
        );
        match locked(&self.stdin).as_mut() {
            Some(s) => s
                .keep(line.into())
                .map_err(|e| format!("cannot answer Node: {e}")),
            None => Err("Node stopped reading requests".to_string()),
        }
    }

    fn send_answer(&self, reply: &str) -> Result<(), String> {
        match locked(&self.answers).as_mut() {
            Some(w) => w
                .write_all(reply.as_bytes())
                .and_then(|_| w.write_all(b"\n"))
                .and_then(|_| w.flush())
                .map_err(|e| format!("cannot answer Node: {e}")),
            None => Err("Node asked a question it can't be answered on".to_string()),
        }
    }
}

/// The place in its request of a question Node doesn't block for (`renderTransforms`, whose
/// transforms run in Node).
fn later(frame: &Frame) -> Option<u64> {
    frame.head.get("seq").and_then(Json::as_u64)
}

/// What `callerPage` in the worker sent: `{page}`, `{unknown: why}`, or neither for a call on
/// nothing.
fn caller_page(sent: Option<Value>) -> brrrty_js::functions::CallerPage {
    use brrrty_js::functions::CallerPage;
    let sent = sent.unwrap_or(Value::Undefined);
    let page = sent.get("page");
    if matches!(page, Value::Object(_)) {
        CallerPage::Page(page)
    } else if matches!(page, Value::Null) {
        CallerPage::Page(Value::Undefined)
    } else if let Value::String(why) = sent.get("unknown") {
        CallerPage::Unknown(why.to_string())
    } else {
        CallerPage::Detached
    }
}

/// How the results of requests sent together are handed back.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// As they are: the list ends with the first that isn't a value.
    List,
    /// One request that calls several functions in turn: a result for each that ran, only the
    /// last with its value. The reply says which it was (`at`).
    Chain,
    /// A page opened, one function called, the page closed: the call's
    /// result.
    Once,
    /// A page opened, then what each function reads: all of them, or the
    /// first that failed (the page is then closed).
    OpenWithVars,
}

/// One request on its way.
struct Sent {
    id: u64,
    op: &'static str,
    handle: Option<u32>,
    text: String,
    path: Option<String>,
    /// See [`LoadRecord::custom`].
    custom: Option<Box<str>>,
    one_way: bool,
    /// From [`Added`]: the request holds a function a call made, and the
    /// dynamic definitions it needs.
    made: bool,
    dynamic: Vec<u32>,
    /// The collections whose lists a call was handed.
    on_collection: Vec<String>,
    /// See [`Request::lists`].
    lists: Vec<Option<Arc<Vec<Value>>>>,
    /// [`Record::stood`].
    stood: usize,
    /// Which call of its function this is, in one of several renders of a page
    /// ([`brrrty_js::traps::next_call`]).
    nth: Option<usize>,
    /// See [`Request::link`].
    link: Link,
}

/// Requests sent together, their replies still to come. Waiting for them
/// needs no hold on the worker, so other requests go out meanwhile and
/// Node runs them back to back.
pub(crate) struct Ticket {
    mux: Arc<Mux>,
    rx: Receiver<Reply>,
    sent: Vec<Sent>,
    what: String,
    shape: Shape,
    page: Option<PageId>,
    deadline: Option<Duration>,
}

/// The replies to a [`Ticket`]'s requests, for [`Worker::settle`].
pub(crate) struct Done {
    sent: Vec<Sent>,
    /// One per request that has a reply, in order; shorter when Node
    /// stopped.
    frames: Vec<Frame>,
    /// The questions each request asked, with the answers it got.
    asked: Vec<Vec<(Box<str>, Box<str>)>>,
    failure: Option<String>,
    what: String,
    shape: Shape,
    page: Option<PageId>,
    waited: Duration,
}

impl Ticket {
    /// Wait for the replies, answering Node's questions with `filters`.
    fn collect(self, filters: &mut FilterCall<'_>) -> Done {
        let started = Instant::now();
        let mut frames = Vec::with_capacity(self.sent.len());
        let mut asked = Vec::with_capacity(self.sent.len());
        let mut failure = None;
        'all: for sent in self.sent.iter().filter(|s| !s.one_way) {
            let mut wait = self.mux.wait();
            let mut questions = Vec::new();
            loop {
                match self
                    .mux
                    .next(&self.rx, &self.what, &mut wait, self.deadline)
                {
                    Ok(f) if f.question => match self.mux.answer(&f, filters) {
                        Ok(reply) => questions.push((Box::from(&*f.body), reply)),
                        Err(why) => {
                            failure = Some(why);
                            break 'all;
                        }
                    },
                    Ok(f) if f.id != sent.id => {
                        failure = Some(format!("a reply out of order: {}", f.head));
                        break 'all;
                    }
                    Ok(f) => {
                        frames.push(f);
                        asked.push(questions);
                        break;
                    }
                    Err(why) => {
                        failure = Some(why);
                        break 'all;
                    }
                }
            }
        }
        let mut routes = locked(&self.mux.routes);
        for sent in &self.sent {
            routes.remove(&sent.id);
        }
        drop(routes);
        Done {
            sent: self.sent,
            frames,
            asked,
            failure,
            what: self.what,
            shape: self.shape,
            page: self.page,
            waited: started.elapsed(),
        }
    }
}

impl Pending for Ticket {
    fn wait(self: Box<Self>, filters: &mut FilterCall<'_>) -> Waited {
        Waited(Box::new(self.collect(filters)))
    }
}

/// A running worker. Dropping it closes Node's stdin, waits up to 2 s for
/// it to exit, then kills it.
pub struct Worker {
    /// The file Node runs.
    _source: SourceFile,
    mux: Arc<Mux>,
    pid: u32,
    /// The replay check's answers, as the first run gave them, in order.
    pub(crate) answers_feed: Option<VecDeque<(Box<str>, Box<str>)>>,
    /// The most bytes one reply no ticket waited for had, as text (`BRRRTY_JS_TRACE`).
    pub(crate) largest_reply: usize,
    /// The questions the request in flight asked, with their answers.
    asked: Vec<(Box<str>, Box<str>)>,
    /// Brrrty's filters, for the questions a request asks.
    filters: Option<Filters>,
    replies: Receiver<Reply>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    stderr_thread: Option<JoinHandle<()>>,
    /// Node has said that only its own end is left (see `drain_stderr`).
    done: Arc<AtomicBool>,
    root: PathBuf,
    next_id: u64,
    next_page: u64,
    /// Set once the worker failed: every later request fails the same way.
    failed: Option<RuntimeFailure>,
    /// The value each load (by call mode and file) gave last.
    last_loaded: HashMap<(bool, PathBuf), Decoded>,
    /// The value a `same` reply to the request in flight stands for.
    earlier: Option<Decoded>,
    /// The loads whose value is the same every time, and whether the last
    /// load's reply said so.
    fixed: HashSet<(bool, PathBuf)>,
    last_fixed: bool,
    /// The key of the text the worker has kept of what the last load gave.
    last_own: Option<u32>,
    /// See [`JsRuntime::waited`].
    waited: HashMap<PathBuf, DataWait>,
    /// See [`JsRuntime::made_anew`].
    made_anew: HashSet<PathBuf>,
    /// The lists and objects the workers keep (see [`crate::wire`]).
    table: Table,
    /// The guard lists the worker has been sent, by id (see [`Worker::guard_value`]).
    guards: Vec<(Vec<(String, String)>, Value)>,
    /// Decode each reply's value. The replay check's workers don't: they
    /// compare replies as text.
    pub(crate) decode: Arc<AtomicBool>,
    /// The requests that loaded the data, in order, with their replies.
    load_log: Vec<LoadRecord>,
    /// How many of them loaded global data (the rest are template and
    /// directory data files and templates, which 11ty loads as their
    /// files finish loading).
    global_end: usize,
    /// The requests made since, with their replies.
    call_log: Vec<Arc<Record>>,
    /// By render, the last long text in it.
    last_texts: HashMap<u64, held::Last>,
    /// How many of them, and of the table's lines, the replays were sent when the contents had
    /// rendered (see [`JsRuntime::contents_done`]).
    replayed: usize,
    lines_sent: usize,
    /// The last request sent by then.
    contents_end: Option<u64>,
    /// The files loaded when the pages' calls had ended ([`JsRuntime::loaded`]), asked for while the
    /// order check ran.
    listed: Option<Option<Vec<PathBuf>>>,
    /// [`Record`]s without a reply, of the calls told of so far ([`JsRuntime::plan`]), or why one
    /// can't be.
    planning: Result<Vec<Record>, String>,
    ahead: Option<Ahead>,
    /// The renders whose last call the replay check leaves out.
    ends_free: HashSet<u64>,
    /// The functions proven after calls of theirs were made. Each request to call one says so, for
    /// the replays, which don't prove any.
    proven_late: HashSet<FnHandle>,
    /// [`Worker::missed_files`] the replays were sent with the calls so far.
    calls_missed: Vec<Json>,
    /// A call changed a value the worker kept.
    dropped: bool,
    /// That a file changed which a function had read and kept, in words (see `worker/kept.mjs`).
    relied_changed: Option<String>,
    phase: Phase,
    /// How many function handles the data files' values made.
    load_handles: u64,
    /// [`Worker::missed_files`] of the loads, for the replay check's workers.
    load_missed: Json,
    /// The images sharp wrote, as of the last [`Worker::missed_files`].
    encoded: Json,
    /// `--input` and `--output`: the directories a plugin reads from the config's `directories`.
    cli_dirs: (Option<String>, Option<String>),
    /// The replay check's two workers: their Node starts with this
    /// worker's, and they are sent how it loaded the data once it has.
    replays: Option<crate::replay::Replays>,
    /// Those that only start the calls of [`JsRuntime::starts`] in the orders the two don't.
    starters: Vec<crate::replay::Handle>,
    /// See [`JsRuntime::starts`].
    starts: Option<Arc<Vec<Vec<usize>>>>,
    /// See [`JsRuntime::starts_again`].
    starts_again: Option<Arc<Vec<Vec<usize>>>>,
    /// See [`JsRuntime::computed_waited`].
    computed_waited: bool,
    /// See [`JsRuntime::computed_read_late`].
    computed_read_late: bool,
    /// How to start one more replay, and what it is told of the loads.
    boot: Option<crate::replay::Boot>,
    loaded: Option<Arc<crate::replay::Loads>>,
    /// The replays have been sent how this worker loaded the data.
    replays_started: bool,
    /// The replay check runs (see [`Worker::start_with`]).
    order_check: bool,
    /// The build renders one page after another in input path order (see
    /// [`brrrty_js::serial`]): the calls' order is 11ty's, so only the
    /// replay in the order of the pages' names is run.
    serial: bool,
    /// Functions whose calls the replay check doesn't run again (see `skip_replay_of`).
    replay_exempt: HashSet<u32>,
    /// A call the replay check would run again drew a random number, where the corpus harness seeds
    /// them.
    drew_seeded: bool,
    /// The corpus harness seeds the random numbers.
    seeded: bool,
    /// The longest a request took.
    slowest: Duration,
    /// How long a request may take before the worker is given up on (the
    /// replay check's workers only).
    pub(crate) deadline: Option<Duration>,
    /// The template id of the last `templateLoad` reply, whether it said `ownText`, and its `load`.
    last_template: Option<(u64, bool, LoadTime)>,
    next_ticket: u64,
    sent_vars: SentVars,
    lent: LentLists,
    /// What the requests cost, for `BRRRTY_JS_TRACE`.
    stats: Stats,
    /// The worker froze the data files' values when the calls began.
    frozen: bool,
    /// Why it walks them instead, when it does.
    walks: Option<String>,
    /// Whether it was started walking.
    started_walking: bool,
    /// The thread that keeps the compile cache from growing without end (see [`empty_if_large`]).
    compiled: Option<std::thread::JoinHandle<()>>,
    /// Where the build's own worker notes that this folder's builds walk; `None` for the
    /// replay check's.
    memo: Option<Memo>,
}

/// A folder's entry in the [`WalkMemo`]: what it holds for, and where it is kept.
struct Memo {
    key: u64,
    folder: Option<PathBuf>,
}

/// What a worker's requests cost so far.
#[derive(Default)]
struct Stats {
    started: Option<Instant>,
    /// When `BRRRTY_JS_TRACE` last printed a progress line.
    last_trace: Option<Instant>,
    requests: u64,
    /// Bytes of requests, and of definitions.
    sent: u64,
    defined: u64,
    definitions: u64,
    /// Bytes of replies.
    received: u64,
    /// Replies of calls that touched no shared state (see [`Frame::state_free`]).
    state_free: u64,
    /// How often a request named a value the worker no longer had, and went again.
    lost: u64,
    /// Time between a request going out and its reply coming in.
    waited: Duration,
    /// The same, by the kinds of request a ticket held (`call`, `call+content`, ...):
    /// how many requests, the wait, and the bytes of the replies.
    by_kind: std::collections::BTreeMap<String, (u64, Duration, u64)>,
    /// The wait of the calls, by the function called (its handle): how many calls, and the
    /// wait, shared evenly over a ticket's requests.
    by_function: std::collections::BTreeMap<u32, (u64, Duration)>,
    /// How often a template's variables were written as text, and for how many calls.
    vars: (u64, u64),
}

/// One request of the first run: what to send, and what the replay check
/// needs to know of it.
struct Request<'a> {
    op: &'static str,
    /// The request as JSON text, without its id.
    text: String,
    /// The definitions it needs sent first.
    added: Added,
    /// The function it calls.
    handle: Option<u32>,
    /// The file it loads.
    path: Option<&'a Path>,
    /// The custom extension it loads that file with (see [`LoadRecord::custom`]).
    custom: Option<&'a str>,
    /// Nothing comes back from it (`pageClose`).
    one_way: bool,
    /// The collections whose lists a call was handed.
    on_collection: Vec<String>,
    /// The arguments that are lists, by place, for a call that may reorder one
    /// ([`brrrty_js::traps::Reorder`]).
    lists: Vec<Option<Arc<Vec<Value>>>>,
    /// Where in `text` the template's variables are (see [`SentVars`]).
    ctx: Option<Ctx>,
    /// The link of a call.
    link: Link,
}

/// The lists the config's filters keep and give again (`lentLists` in the worker, which numbers
/// them and counts how often each changed). A filter that sorts one in place sorts the site's own
/// list, as in 11ty. Whether what a page has of it is out of date by then, the worker tells; here
/// is what the site's code may have kept of Brrrty's copies.
#[derive(Default)]
struct LentLists {
    /// How often each list changed, as far as replies told.
    changes: HashMap<u64, u64>,
    /// The links' tokens a list was given under that the next call has yet to take, by the render
    /// that waits.
    handed: HashMap<u64, Option<u64>>,
    /// The lists of which the site's code may have kept a copy.
    held: HashSet<u64>,
    /// The site's code may hold a copy that isn't what 11ty has.
    clash: bool,
    /// The renders that made a call with a link, so that may have such a list.
    renders: HashSet<u64>,
    /// Whether each list is known to be kept and to change ([`brrrty_js::functions::note_list`]).
    unsteady: HashMap<u64, Arc<AtomicBool>>,
    /// Calls changed one while another waited with it.
    mixed: bool,
}

impl LentLists {
    /// Those of the links `open` that wait with a list in `unit`.
    fn waiting(&self, mut open: Vec<u64>, unit: Option<u64>) -> Vec<u64> {
        open.retain(|token| self.handed.get(token) == Some(&unit));
        open
    }

    /// The list has changed `changes` times. Replies are read in any order.
    fn changed(&mut self, list: u64, changes: u64) {
        let known = self.changes.entry(list).or_default();
        if changes > *known {
            *known = changes;
            self.clash |= self.held.contains(&list);
        }
    }

    fn unsteady(&mut self, list: &Lent) -> &Arc<AtomicBool> {
        let known = self.unsteady.entry(list.id).or_default();
        if list.unsteady {
            known.store(true, Ordering::Relaxed);
        }
        known
    }

    /// Whether what a page has of such a list may follow the order of the pages' calls, as far as
    /// replies told.
    fn follows_order(&self) -> bool {
        self.mixed || self.unsteady.values().any(|u| u.load(Ordering::Relaxed))
    }

    /// The site's code may have kept a copy.
    fn kept(&mut self, copy: Copied) {
        self.held.insert(copy.list);
        self.clash |= self.changes.get(&copy.list).copied().unwrap_or(0) != copy.changes;
    }
}

/// A list one of the config's filters gave, as a reply names it.
struct Lent {
    id: u64,
    /// How often it has changed.
    changes: u64,
    /// The config keeps it, and it changes.
    unsteady: bool,
}

/// What a reply says of the lists the config's filters keep (`lentCall` in the worker).
struct LentReply {
    /// The one the call gave.
    gave: Option<Lent>,
    /// It took the one the call before it gave, not a copy.
    took: bool,
    /// Those that changed.
    resorted: Vec<Lent>,
    /// What the render has of one of them isn't in the order the list is in now.
    outdated: bool,
    /// Another call changed one while this one waited with it.
    mixed: bool,
}

impl LentReply {
    fn of(frame: &Frame) -> LentReply {
        let list = |v: &Json| {
            Some(Lent {
                id: v.get(0)?.as_u64()?,
                changes: v.get(1)?.as_u64()?,
                unsteady: v.get(2)?.as_u64()? == 1,
            })
        };
        let head = &frame.head;
        LentReply {
            gave: head.get("lent").and_then(list),
            took: head.get("took").is_some(),
            resorted: head
                .get("resorted")
                .and_then(Json::as_array)
                .map(|l| l.iter().filter_map(list).collect())
                .unwrap_or_default(),
            outdated: head.get("outdated").and_then(Json::as_bool) == Some(true),
            mixed: head.get("mixed").and_then(Json::as_bool) == Some(true),
        }
    }
}

/// A template's variables in a request.
struct Ctx {
    at: std::ops::Range<usize>,
    /// What the text there was written from, where that gives the same text again.
    from: Option<Written>,
}

/// What a set of variables was written from. It is written the same while all of this is: the
/// `Arc` is held, so nothing in it changes and no other takes its address.
#[derive(Clone)]
struct Written {
    vars: Arc<brrrty_js::TemplateVars>,
    /// [`Table::forgotten`] then.
    forgotten: u64,
    /// [`brrrty_js::traps::stood`] then.
    stood: usize,
    again: crate::wire::Again,
}

impl Written {
    fn is(&self, vars: &Arc<brrrty_js::TemplateVars>, forgotten: u64, stood: usize) -> bool {
        Arc::ptr_eq(&self.vars, vars) && self.forgotten == forgotten && self.stood == stood
    }
}

/// The sets of a template's variables the worker was sent last, as text: a set is most of a call's
/// request, and a page's calls mostly have the same one. A request that has one of these names it
/// by its id. Only on the wire: the replay check keeps, and sends, the whole request.
#[derive(Default)]
struct SentVars {
    sets: VecDeque<SentSet>,
    next: u64,
}

struct SentSet {
    id: u64,
    text: Box<str>,
    /// What it was last written from.
    from: Option<Written>,
}

/// How many sets each side keeps, the first sent dropped first (`VARS_MAX` in the worker).
const VARS_MAX: usize = 64;

impl SentVars {
    /// The text that was written from `vars`, if writing them now gives the same, and from what.
    fn known(
        &self,
        vars: &Arc<brrrty_js::TemplateVars>,
        forgotten: u64,
        stood: usize,
    ) -> Option<(&SentSet, &Written)> {
        self.sets.iter().rev().find_map(|s| {
            let from = s.from.as_ref()?;
            from.is(vars, forgotten, stood).then_some((s, from))
        })
    }

    /// Write the set `text` to `out`: whole the first time, by its id after. `from` is what it was
    /// written from, where that gives it again.
    fn write(&mut self, text: &str, from: Option<Written>, out: &mut String) {
        let known = from
            .as_ref()
            .and_then(|f| self.known(&f.vars, f.forgotten, f.stood))
            .map(|(s, _)| s.id);
        let id = known.or_else(|| {
            let set = self.sets.iter_mut().rev().find(|s| *s.text == *text)?;
            if from.is_some() {
                set.from = from.clone();
            }
            Some(set.id)
        });
        if let Some(id) = id {
            let _ = write!(out, "{{\"$vars\":{id}}}");
            return;
        }
        self.next += 1;
        if self.sets.len() == VARS_MAX {
            self.sets.pop_front();
        }
        self.sets.push_back(SentSet {
            id: self.next,
            text: text.into(),
            from,
        });
        let _ = write!(out, "{{\"$vars\":{},\"v\":{text}}}", self.next);
    }
}

fn prism_steps(h: &Json) -> Vec<PrismStep> {
    let steps = h.get("steps").and_then(Json::as_array);
    steps
        .into_iter()
        .flatten()
        .map(|step| {
            let Some(id) = step.get(0).and_then(Json::as_str) else {
                return PrismStep::Block;
            };
            let how = match step.get(1).and_then(Json::as_str) {
                Some("once") => PrismLoad::Once,
                Some("always") => PrismLoad::Always,
                _ => PrismLoad::Maybe,
            };
            PrismStep::Load(id.to_string(), how)
        })
        .collect()
}

fn markdown_reloads(r: &Json) -> MarkdownReloads {
    let names = |list: &Json| -> Vec<String> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(|n| n.as_str().map(str::to_string))
            .collect()
    };
    let after = r.get("after").and_then(Json::as_object);
    MarkdownReloads {
        after: (after.into_iter().flatten())
            .map(|(id, list)| (id.clone(), names(list)))
            .collect(),
        first: r.get("first").map(names).unwrap_or_default(),
        times: r.get("times").and_then(Json::as_u64).unwrap_or(1) as usize,
    }
}

/// The list a reply's `reordered` is about, and the same in its new order.
#[allow(clippy::type_complexity)]
fn reordered(
    moved: &Json,
    lists: &[Option<Arc<Vec<Value>>>],
) -> Option<(Arc<Vec<Value>>, Arc<Vec<Value>>)> {
    let list = lists.get(moved.get("arg")?.as_u64()? as usize)?.clone()?;
    let after = in_order(&list, moved)?;
    Some((list, after))
}

/// The counts of several [`Worker::missed_files`], as one.
fn all_missed(several: &[Json]) -> Json {
    let mut counts = std::collections::BTreeMap::new();
    for missed in several.iter().filter_map(Json::as_array).flatten() {
        if let (Some(path), Some(n)) = (missed[0].as_str(), missed[1].as_u64()) {
            *counts.entry(path).or_insert(0) += n;
        }
    }
    json!(counts.into_iter().collect::<Vec<_>>())
}

/// Nothing of a render whose page was rendered again is in the site. Replayed, it would fill what the
/// site's code remembers just as it did here, and hide that the render which counts got something
/// 11ty, which renders the page once, never made.
fn drop_superseded(records: &mut Vec<Arc<Record>>) {
    records.retain(|r| !brrrty_js::functions::is_superseded(r.unit));
}

/// Has the replay give the renders of each unit in `units` the lists in the order the unit left them,
/// but for the first to reorder a list: 11ty gives that one the list as it was made, and code that
/// compares the orders it saw finds two.
/// Gives the units it can't: what they left isn't one order.
fn left_lists(records: &mut [Arc<Record>], units: &[u64]) -> Vec<u64> {
    let mut cant = Vec::new();
    for &unit in units {
        // By list.
        let mut left: Vec<Json> = Vec::new();
        let mut one = true;
        for r in records.iter().filter(|r| r.unit == unit && !r.unchecked) {
            let body = parse_reply(r.body.text().as_bytes()).unwrap_or(Json::Null);
            for moved in body
                .get("moves")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                match left.iter().find(|l| l.get("list") == moved.get("list")) {
                    Some(l) => one &= l == moved,
                    None => left.push(moved.clone()),
                }
            }
        }
        if !one || left.is_empty() {
            cant.push(unit);
            continue;
        }
        for r in records
            .iter_mut()
            .filter(|r| r.unit == unit && r.op == "render")
        {
            let r = Arc::make_mut(r);
            r.left = left.clone();
        }
    }
    cant
}

/// `list` in the `order` of `moved`.
fn in_order(list: &[Value], moved: &Json) -> Option<Arc<Vec<Value>>> {
    let after = moved
        .get("order")?
        .as_array()?
        .iter()
        .map(|i| list.get(i.as_u64()? as usize).cloned())
        .collect::<Option<Vec<Value>>>()?;
    (after.len() == list.len()).then(|| Arc::new(after))
}

impl<'a> Request<'a> {
    fn new(op: &'static str, text: String) -> Request<'a> {
        Request {
            op,
            text,
            added: Added::default(),
            handle: None,
            path: None,
            custom: None,
            one_way: false,
            on_collection: Vec::new(),
            lists: Vec::new(),
            ctx: None,
            link: Link::default(),
        }
    }
}

/// A wait for one frame: when it began, and when the next note is due.
pub(crate) struct Wait {
    start: Instant,
    next_note: Instant,
    /// Node exiting ends the wait even when a process it started keeps
    /// the replies' pipe open.
    exited_at: Option<Instant>,
}

/// V8 starts with half a megabyte or one for new objects and collects each time that is full, dozens
/// of times while a site loads. It grows to this by itself, only later. The worker takes it out of
/// `process.execArgv`, by this text.
const YOUNG_HEAP: &str = "--min-semi-space-size=8";

/// A Node that starts while Brrrty still finds out what its build is to do. It has been asked
/// nothing, so none of the site's code has run.
pub struct Waiting(Worker);

impl Waiting {
    /// The worker, for a build that runs the order check or leaves it out (see
    /// [`Worker::start_with`]).
    pub fn build(self, order_check: bool) -> Worker {
        let mut w = self.0;
        w.order_check = order_check;
        // One of the replay check's own has no `boot`.
        w.serial = w.boot.is_some() && brrrty_js::serial::requested(&w.root);
        if !order_check {
            w.boot = None;
        }
        // The replay check's Node starts now, while this one loads.
        w.replays = w
            .boot
            .as_ref()
            .map(|b| crate::replay::Handle::pair(b, w.serial));
        w
    }

    /// Stop it: nothing in it is worth waiting for, and it may not be Node at all (see
    /// [`crate::ask_node`]).
    pub fn discard(self) {
        let _ = locked(&self.0.mux.child).kill();
    }
}

impl Worker {
    /// Start Node with the worker, in `root` (the project folder), with
    /// 11ty's environment variables added to Brrrty's own.
    pub fn start(node: &NodeInfo, root: &Path, run_mode: RunMode) -> Result<Worker, WorkerError> {
        Worker::start_as(&node.path, root, run_mode, None)
    }

    /// [`Worker::start`]; `replay` for one of the replay check's workers.
    pub(crate) fn start_as(
        node: &Path,
        root: &Path,
        run_mode: RunMode,
        replay: Option<&crate::replay::Boot>,
    ) -> Result<Worker, WorkerError> {
        Worker::start_waiting(node, root, run_mode, replay, None, None).map(|w| w.build(true))
    }

    /// The `--input` and `--output` flags: the config sees them in `directories`, as 11ty's
    /// command line wins over the config for it.
    pub fn set_cli_dirs(&mut self, input: Option<String>, output: Option<String>) {
        self.cli_dirs = (input, output);
    }

    /// The replay check doesn't run calls of this function again: the site promised that its
    /// result follows from its arguments. (The markdown library's: see `markdown_setup`.)
    pub fn skip_replay_of(&mut self, handle: u32) {
        self.replay_exempt.insert(handle);
    }

    /// [`Worker::start`], with or without the replay check: without it
    /// the site's JavaScript runs once, in this worker's Node alone, and
    /// nothing is kept of the calls to run them again.
    pub fn start_with(
        node: &NodeInfo,
        root: &Path,
        run_mode: RunMode,
        order_check: bool,
    ) -> Result<Worker, WorkerError> {
        Worker::start_waiting(&node.path, root, run_mode, None, None, None)
            .map(|w| w.build(order_check))
    }

    /// [`Worker::start_with`], for a worker that will load the 11ty config `config`.
    ///
    /// A config with an `eleventy.before` handler can't have a file loaded as strict (see the
    /// worker's `hasBeforeWork`), and loads twice where one already was when it registers the
    /// handler. Where its text, or that of a file of the site's it loads, names the event, the
    /// worker starts walking, so it loads once.
    ///
    /// A small site's worker starts walking too (see [`crate::size`]), unless
    /// `BRRRTY_JS_EXPORTS=freeze`.
    /// Only the time depends on these guesses: the worker decides by what the config registers.
    ///
    /// It waits to be told whether the build runs the order check ([`Waiting::build`]).
    ///
    /// `node` is the program alone, which may not have said yet that it is Node (see
    /// [`crate::ask_node`]): wait for that before the first request.
    pub fn start_for_config(
        node: &Path,
        root: &Path,
        run_mode: RunMode,
        config: &Path,
    ) -> Result<Waiting, WorkerError> {
        let walk = config_names_before_event(config)
            .then(|| Walk::because("the config names an event that runs before the build"))
            .or_else(|| {
                let asked = std::env::var_os("BRRRTY_JS_EXPORTS").is_some_and(|v| v == "freeze");
                (!asked && crate::size::small_site(root))
                    .then(|| Walk::because("the site is small"))
            });
        Worker::start_waiting(node, root, run_mode, None, walk, Some(config))
    }

    fn start_waiting(
        node: &Path,
        root: &Path,
        run_mode: RunMode,
        replay: Option<&crate::replay::Boot>,
        walk: Option<Walk>,
        config: Option<&Path>,
    ) -> Result<Waiting, WorkerError> {
        // The build's own worker asks whether this folder's builds walk;
        // the replay check's workers do as it did.
        let memo = replay.is_none().then(|| Memo {
            key: walk_roots().key(node, root, run_mode, config),
            folder: walk_memo::folder(root),
        });
        let walk = match (replay, &memo) {
            (Some(boot), _) => boot.walk.clone(),
            (None, Some(m)) => walk_roots()
                .starting(root, m.key, m.folder.as_deref())
                .or(walk),
            (None, None) => walk,
        };
        let started_walking = walk.is_some();
        let cannot =
            |e: std::io::Error| WorkerError(format!("cannot start {}: {e}", node.display()));
        let source =
            SourceFile::new(&tempfile::env::temp_dir(), &worker_source()).map_err(cannot)?;
        let mut cmd = Command::new(node);
        // Someone who sets the size keeps theirs.
        let sized = std::env::var_os("NODE_OPTIONS").is_some_and(|o| {
            let o = o.to_string_lossy().replace('_', "-");
            o.contains("semi-space")
        });
        if !sized {
            cmd.arg(YOUNG_HEAP);
        }
        cmd.arg(source.path())
            .current_dir(root)
            .env("ELEVENTY_ROOT", root)
            .env("ELEVENTY_SOURCE", "cli")
            .env("ELEVENTY_RUN_MODE", run_mode.as_str())
            .env("ELEVENTY_VERSION", brrrty_js::eleventy_version(root).raw())
            .env(
                "BRRRTY_ELEVENTY_FILTERS",
                brrrty_js::eleventy_version(root).filter_names().join(" "),
            )
            .env(
                "BRRRTY_NJK_THIS",
                brrrty_js::eleventy_version(root)
                    .nunjucks_this_keys()
                    .map(|keys| keys.join(" "))
                    .join("|"),
            )
            .stdin(Stdio::piped());
        if brrrty_js::eleventy_version(root).disables_indented_code() {
            cmd.env_remove("BRRRTY_MARKDOWN_INDENTED_CODE");
        } else {
            cmd.env("BRRRTY_MARKDOWN_INDENTED_CODE", "1");
        }
        if brrrty_js::eleventy_version(root).liquid_uses_js_truthiness() {
            cmd.env("BRRRTY_LIQUID_JS_TRUTHY", "1");
        } else {
            cmd.env_remove("BRRRTY_LIQUID_JS_TRUTHY");
        }
        if let Some(walk) = &walk {
            cmd.env("BRRRTY_JS_EXPORTS", "walk");
            cmd.env("BRRRTY_JS_WALK_WHY", &walk.why);
            if walk.shared_lists {
                cmd.env("BRRRTY_JS_LISTS", "shared");
            }
            if walk.refuse_item_writes {
                cmd.env("BRRRTY_JS_ITEM_WRITES", "refuse");
            }
            if walk.each_call {
                cmd.env("BRRRTY_JS_GIVEN", "each");
            }
        } else {
            cmd.env_remove("BRRRTY_JS_WALK_WHY");
        }
        if brrrty_js::follow::requested(root) {
            cmd.env("BRRRTY_JS_TAG_WRITES", "follow");
        } else {
            cmd.env_remove("BRRRTY_JS_TAG_WRITES");
        }
        if replay.is_some() {
            cmd.env("BRRRTY_ROLE", "replay");
        }
        // Keep what V8 compiles, of the worker and of the site's code, for the next build:
        // compiling is most of what loading them costs. In the user's own cache folder, not Node's
        // default under the system's temporary one, where another user could make the folder first
        // and plant code. In the environment, as only that covers the worker's own source too; the
        // worker takes it out again before any of the site's code runs. The user's own variables
        // win (Node follows `NODE_DISABLE_COMPILE_CACHE` whatever is set here).
        cmd.env_remove("BRRRTY_COMPILE_CACHE");
        let mut compiled = None;
        if std::env::var_os("NODE_COMPILE_CACHE").is_none_or(|v| v.is_empty())
            && let Some(folder) = walk_memo::cache_folder(root, "node-compile-cache")
        {
            cmd.env("NODE_COMPILE_CACHE", &folder);
            cmd.env("BRRRTY_COMPILE_CACHE", "1");
            // Not for the replay check's workers, which start beside the build's own.
            if replay.is_none() {
                compiled = std::thread::Builder::new()
                    .name("brrrty-compile-cache".into())
                    .spawn(move || empty_if_large(&folder))
                    .ok();
            }
        }
        // What parsing the config's files found, for the next build. The build's own worker
        // writes it, so it alone is told where.
        cmd.env_remove("BRRRTY_PARSE_MEMO");
        if replay.is_none()
            && let Some(file) =
                walk_memo::file_of(walk_memo::cache_folder(root, "parse-memo").as_deref(), root)
        {
            cmd.env("BRRRTY_PARSE_MEMO", file);
            cmd.env(
                "BRRRTY_PARSE_MEMO_STAMP",
                walk_memo::stamp(node).to_string(),
            );
        }
        let (mut child, frames, stderr, answers) = spawn(cmd).map_err(cannot)?;
        let pid = child.id();
        live(pid, true);
        let (tx, replies) = mpsc::channel();
        let decode = Arc::new(AtomicBool::new(true));
        let decoding = decode.clone();
        let refs = Refs::default();
        let reader_refs = refs.clone();
        let stdin = match child.stdin.take() {
            Some(stdin) if replay.is_some() => Some(Requests::queued(stdin).map_err(cannot)?),
            stdin => stdin.map(Requests::Now),
        };
        let mux = Arc::new(Mux {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            answers: Mutex::new(answers),
            writes: Mutex::new(None),
            routes: Mutex::new(HashMap::new()),
            notes: Mutex::new(Box::new(|s| eprintln!("{s}"))),
            note_times: Mutex::new((FIRST_NOTE, NEXT_NOTE)),
        });
        let routing = mux.clone();
        // A reply nests up to three JSON levels per level of the value
        // (`encode.mjs` refuses values deeper than 1000), and parsing it
        // recurses once per level: a roomy stack, not serde's 128 limit.
        std::thread::Builder::new()
            .name("brrrty-node-replies".into())
            .stack_size(REPLY_STACK)
            .spawn(move || read_frames(frames, tx, decoding, reader_refs, &routing))
            .map_err(|e| {
                let mut child = locked(&mux.child);
                let _ = child.kill();
                let _ = child.wait();
                WorkerError(format!("cannot read Node's replies: {e}"))
            })?;
        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        let tail = stderr_tail.clone();
        let done = Arc::new(AtomicBool::new(false));
        let says = done.clone();
        let stderr_thread = std::thread::spawn(move || {
            if drain_stderr(stderr, tail) {
                says.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        let boot = replay.is_none().then(|| crate::replay::Boot {
            node: node.to_path_buf(),
            root: root.to_path_buf(),
            run_mode,
            walk,
        });
        Ok(Waiting(Worker {
            _source: source,
            mux,
            pid,
            answers_feed: None,
            largest_reply: 0,
            asked: Vec::new(),
            filters: None,
            replies,
            stderr_tail,
            stderr_thread: Some(stderr_thread),
            done,
            root: root.to_path_buf(),
            next_id: 0,
            next_page: 0,
            failed: None,
            last_loaded: HashMap::new(),
            earlier: None,
            fixed: HashSet::new(),
            last_fixed: false,
            last_own: None,
            waited: HashMap::new(),
            made_anew: HashSet::new(),
            table: Table::with_refs(refs),
            guards: Vec::new(),
            decode,
            load_log: Vec::new(),
            global_end: 0,
            call_log: Vec::new(),
            last_texts: HashMap::new(),
            replayed: 0,
            lines_sent: 0,
            contents_end: None,
            listed: None,
            planning: Ok(Vec::new()),
            ahead: None,
            ends_free: HashSet::new(),
            proven_late: HashSet::new(),
            calls_missed: Vec::new(),
            relied_changed: None,
            dropped: false,
            phase: Phase::Loading,
            load_handles: 0,
            load_missed: Json::Null,
            encoded: json!([]),
            cli_dirs: (None, None),
            replays: None,
            starters: Vec::new(),
            starts: None,
            starts_again: None,
            computed_waited: false,
            computed_read_late: false,
            boot,
            loaded: None,
            replays_started: false,
            order_check: false,
            serial: false,
            replay_exempt: HashSet::new(),
            drew_seeded: false,
            seeded: std::env::var_os("BRRRTY_JS_RANDOM_SEED").is_some(),
            slowest: Duration::ZERO,
            deadline: None,
            last_template: None,
            next_ticket: 0,
            sent_vars: SentVars::default(),
            lent: LentLists::default(),
            stats: Stats {
                started: Some(Instant::now()),
                ..Stats::default()
            },
            frozen: false,
            walks: None,
            started_walking,
            memo,
            compiled,
        }))
    }

    /// This build was sent back: it runs again as `walk` says, and this folder's next ones walk.
    fn sent_back(&self, walk: Walk) {
        if walk.follow_writes {
            brrrty_js::follow::request(&self.root);
            // A build that was already walking has to hear that again.
            if walk.only_follows_writes() && !self.started_walking {
                return;
            }
        }
        if let Some(m) = &self.memo {
            let walk = Walk {
                why: format!("this folder's last build was sent back: {}", walk.why),
                ..walk
            };
            walk_roots().sent_back(&self.root, m.key, m.folder.as_deref(), walk);
        }
    }

    /// Note how this Node left the files the site's code wrote (see [`order_check::stamped`]).
    pub(crate) fn note_stamps(&self, frame: &Frame) {
        let stamps = frame.head.get("stamps").and_then(Json::as_array);
        let stamps = stamps.into_iter().flatten().filter_map(|s| {
            let part = |i: usize| s.get(i)?.as_str();
            let stamp = order_check::Stamp {
                modified: part(1)?.parse().ok()?,
                size: part(2)?.parse().ok()?,
            };
            Some((PathBuf::from(part(0)?), stamp))
        });
        order_check::stamped(&self.root, stamps);
    }

    /// Note which files this build's own code wrote before anything read them.
    fn note_made(&mut self) {
        let text = op_text("filesWritten", |_| {});
        let Ok(frame) = self.exchange(&text, None, "the files the site's code wrote") else {
            return;
        };
        self.note_stamps(&frame);
        let made = frame.head.get("made").and_then(Json::as_array);
        let made = made.into_iter().flatten().filter_map(Json::as_str);
        order_check::set_made(&self.root, made.map(PathBuf::from).collect());
    }

    /// Have the files loaded listed while the replays run in Nodes of their own: before Node 22.15 it
    /// takes a while, and this Node has nothing else to do. What it loads after the pages' calls gave
    /// no page anything.
    fn list_loaded(&mut self) {
        self.listed = None;
        self.listed = Some(self.list_of_loaded());
    }

    /// Note whether this build froze the data files' values or had to walk them, for the
    /// next one. Not where it was started walking: it didn't find out.
    fn note_walk(&self) {
        let Some(m) = &self.memo else {
            return;
        };
        if self.frozen {
            walk_roots().froze(&self.root, m.folder.as_deref());
        } else if let Some(why) = &self.walks
            && !self.started_walking
            // The user's asking says nothing about the site.
            && std::env::var_os("BRRRTY_JS_EXPORTS").is_none_or(|v| v != "walk")
        {
            let why = format!("an earlier build of this folder walked: {why}");
            walk_roots().walked(&self.root, m.key, m.folder.as_deref(), why);
        }
    }

    /// The request that opens a page with `data`, and the page's number.
    fn open_request(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
        guard: bool,
    ) -> Result<(PageId, Request<'static>), String> {
        self.next_page += 1;
        let page = self.next_page;
        let mut added = Added::default();
        let mut text = String::with_capacity(1024);
        let _ = write!(text, "{{\"op\":\"pageOpen\",\"page\":{page},\"data\":");
        self.table.page_data(data, guard, &mut text, &mut added)?;
        text.push_str(",\"traps\":");
        pairs(&mut text, traps);
        text.push_str(",\"defaults\":");
        crate::wire::strings(&mut text, defaults);
        text.push('}');
        Ok((
            PageId(page),
            Request {
                added,
                ..Request::new("pageOpen", text)
            },
        ))
    }

    /// Send slow-request notes to `notes` instead of stderr, the first
    /// after `first` and then every `next` (tests).
    pub fn set_notes(
        &mut self,
        notes: impl Fn(&str) + Send + 'static,
        first: Duration,
        next: Duration,
    ) {
        *locked(&self.mux.notes) = Box::new(notes);
        *locked(&self.mux.note_times) = (first, next);
    }

    /// Whether the worker froze the data files' values when the pages'
    /// calls began (`Ok`), or walks them after every call, and why (`Err`).
    pub fn exports_frozen(&self) -> Result<(), String> {
        if self.frozen {
            Ok(())
        } else {
            Err(self.walks.clone().unwrap_or_default())
        }
    }

    /// One line of what the requests cost so far (`BRRRTY_JS_TRACE`).
    fn trace(&self, at: &str) {
        let s = &self.stats;
        eprintln!(
            "note: {at}, {:.3} s after Node started: {} requests ({:.1} MB) and {} definitions ({:.1} MB) sent, {:.1} MB of replies, {:.3} s waiting on Node",
            s.started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0),
            s.requests,
            s.sent as f64 / 1e6,
            s.definitions,
            s.defined as f64 / 1e6,
            s.received as f64 / 1e6,
            s.waited.as_secs_f64(),
        );
        let mut kinds: Vec<_> = s.by_kind.iter().collect();
        kinds.sort_by_key(|a| std::cmp::Reverse(a.1.1));
        for (kind, (n, wait, bytes)) in kinds {
            eprintln!(
                "note:   {kind}: {n} requests, {:.3} s waiting on Node, {:.1} MB of replies",
                wait.as_secs_f64(),
                *bytes as f64 / 1e6
            );
        }
        let mut fns: Vec<_> = s.by_function.iter().collect();
        fns.sort_by_key(|a| std::cmp::Reverse(a.1.1));
        for (h, (n, wait)) in fns.into_iter().take(10) {
            eprintln!(
                "note:   function #{h}: {n} calls, {:.3} s waiting on Node",
                wait.as_secs_f64()
            );
        }
        // Wall time against CPU time says whether Node is busy (its one JavaScript thread
        // or the pool beneath it) or idle (waiting on files, timers, the network).
        if let Some(cpu) = node_cpu_secs(self.pid) {
            eprintln!("note: Node has used {cpu:.2} s of CPU so far (all its threads)");
        }
    }

    /// Node's process id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The project folder the worker runs in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Send one request and wait for its reply. `what` names it in the
    /// notes about a slow reply.
    fn request(&mut self, req: Request<'_>, what: &str) -> JsResult<Decoded> {
        let filters = self.filters.clone();
        self.request_with(
            req,
            what,
            &mut |name: &str, args: &[Value]| match &filters {
                Some(f) => f(name, args),
                None => Err(format!(
                    "calls `this.{name}` where Brrrty has no filters to run it"
                )),
            },
        )
    }

    /// [`Worker::request`], answering the worker's filter questions with
    /// `filters`.
    fn request_with(
        &mut self,
        req: Request<'_>,
        what: &str,
        filters: &mut FilterCall<'_>,
    ) -> JsResult<Decoded> {
        self.requests(vec![req], what, filters)
            .pop()
            .unwrap_or_else(|| JsResult::Failed(self.fail("a request with no reply")))
    }

    /// Several requests sent together, and their replies in order: Node
    /// runs them one after another without Brrrty in between, so they cost
    /// one round trip. The list ends with the first reply that isn't a
    /// value; the requests after it still ran.
    fn requests(
        &mut self,
        reqs: Vec<Request<'_>>,
        what: &str,
        filters: &mut FilterCall<'_>,
    ) -> Vec<JsResult<Decoded>> {
        let mut out = Vec::with_capacity(reqs.len());
        let mut reqs = reqs.into_iter().peekable();
        while reqs.peek().is_some() {
            // As many as can go in one write. Node may stop reading while
            // it waits for an answer to a question of its own, so what is
            // written past the first request must fit in the pipe.
            let mut group = Vec::new();
            let mut ahead = 0;
            while let Some(next) = reqs.peek() {
                if !group.is_empty() && ahead + next.text.len() + 48 > PIPE_SAFE {
                    break;
                }
                if !group.is_empty() {
                    ahead += next.text.len() + 48;
                }
                group.extend(reqs.next());
            }
            let ticket = match self.send(group, what, Shape::List, None) {
                Ok(t) => t,
                Err(f) => {
                    out.push(JsResult::Failed(f));
                    return out;
                }
            };
            let done = ticket.collect(filters);
            match self.settle(done) {
                Finished::Results { results, .. } => {
                    let stop = results.iter().any(|r| !matches!(r, JsResult::Ok(_)));
                    out.extend(results);
                    if stop {
                        return out;
                    }
                }
                Finished::Again => {
                    out.push(JsResult::Failed(
                        self.fail("the worker lost the values a request referred to"),
                    ));
                    return out;
                }
            }
        }
        out
    }

    /// Whether the requests can go in one write (see [`PIPE_SAFE`]).
    fn fits(reqs: &[Request<'_>]) -> bool {
        reqs.iter()
            .skip(1)
            .map(|r| r.text.len() + 48)
            .sum::<usize>()
            <= PIPE_SAFE
    }

    /// Send the values `reqs` refer to for the first time.
    fn define(&mut self, reqs: &[Request<'_>]) -> Result<(), RuntimeFailure> {
        if let Some(f) = &self.failed {
            return Err(f.clone());
        }
        let mut changed = Added::default();
        self.table.send_changed(&mut changed);
        // Starting the replays hands them every definition so far, these
        // requests' own among them: they get each one once.
        let mut handed = false;
        if self.phase == Phase::Calls && !self.replays_started && reqs.iter().any(|r| logged(r.op))
        {
            self.start_replays();
            handed = true;
        }
        // The values the requests refer to for the first time, each in a
        // line of its own, to this worker and to the replay check's.
        let lines = reqs.iter().flat_map(|r| &r.added.lines);
        for line in lines.chain(&changed.lines) {
            self.stats.definitions += 1;
            self.stats.defined += line.text.len() as u64;
            self.write_line(line.text.clone())?;
            if line.goes_ahead()
                && !handed
                && let Some(replays) = &self.replays
            {
                for r in crate::replay::each(replays) {
                    r.line(line.text.clone());
                }
            }
        }
        Ok(())
    }

    /// Send requests together, in one write. Their replies come to the
    /// ticket, which is waited on without the worker.
    fn send(
        &mut self,
        reqs: Vec<Request<'_>>,
        what: &str,
        shape: Shape,
        page: Option<PageId>,
    ) -> Result<Ticket, RuntimeFailure> {
        self.define(&reqs)?;
        let (tx, rx) = mpsc::channel();
        // The requests of one ticket say so: when the worker has lost the
        // values one of them refers to, it runs none of the rest.
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let mut lines = String::new();
        let mut sent = Vec::with_capacity(reqs.len());
        // Made again to see what it does without this content: the replay check needn't.
        let gone: Vec<String> = brrrty_js::traps::gone()
            .iter()
            .filter_map(|&ptr| self.table.filled_id(ptr))
            .map(|id| id.to_string())
            .collect();
        {
            let mut routes = locked(&self.mux.routes);
            for req in reqs {
                self.next_id += 1;
                let id = self.next_id;
                let _ = write!(lines, "{{\"id\":{id},\"t\":{ticket},");
                // Not in the request's text: a replay is handed the times
                // the call read.
                if let Some(ms) = brrrty_js::clock::stopped() {
                    let _ = write!(lines, "\"now\":{ms},");
                }
                let mut op = req.op;
                if !gone.is_empty() {
                    op = WITHOUT_CONTENT;
                    let _ = write!(lines, "\"gone\":[{}],", gone.join(","));
                }
                let mut nth = None;
                if logged(op)
                    && let Some((n, handed)) =
                        brrrty_js::traps::next_call(req.op, req.handle.map_or(u64::MAX, u64::from))
                {
                    nth = Some(n);
                    if let Some(drew) = handed {
                        let _ = write!(lines, "\"feed\":{drew},");
                    }
                }
                match &req.ctx {
                    Some(Ctx { at, from }) => {
                        lines.push_str(&req.text[1..at.start]);
                        let set = &req.text[at.clone()];
                        self.sent_vars.write(set, from.clone(), &mut lines);
                        lines.push_str(&req.text[at.end..]);
                    }
                    None => lines.push_str(req.text.strip_prefix('{').unwrap_or(&req.text)),
                }
                lines.push('\n');
                if !req.one_way {
                    routes.insert(id, tx.clone());
                }
                sent.push(Sent {
                    id,
                    op,
                    handle: req.handle,
                    path: req.path.map(|p| p.to_string_lossy().into_owned()),
                    custom: req.custom.map(Box::from),
                    one_way: req.one_way,
                    made: req.added.made,
                    dynamic: req.added.dynamic,
                    on_collection: req.on_collection,
                    lists: req.lists,
                    text: req.text,
                    stood: brrrty_js::traps::stood(),
                    nth,
                    link: req.link,
                });
            }
        }
        self.stats.sent += lines.len() as u64;
        let written = locked(&self.mux.stdin).as_mut().map(|s| s.send_all(&lines));
        if !matches!(written, Some(Ok(()))) {
            return Err(self.fail("Node stopped reading requests"));
        }
        Ok(Ticket {
            mux: self.mux.clone(),
            rx,
            sent,
            what: what.to_string(),
            shape,
            page,
            deadline: self.deadline,
        })
    }

    /// What the replies to a ticket's requests mean: each is logged for
    /// the replay check, and the results shaped as the ticket asked.
    fn settle(&mut self, done: Done) -> Finished {
        let Done {
            sent,
            frames,
            asked,
            failure,
            what,
            shape,
            page,
            waited,
        } = done;
        self.slowest = self.slowest.max(waited);
        self.stats.waited += waited;
        {
            let mut ops: Vec<&str> = sent.iter().map(|r| r.op).collect();
            ops.sort_unstable();
            ops.dedup();
            let e = self.stats.by_kind.entry(ops.join("+")).or_default();
            e.0 += sent.len() as u64;
            e.1 += waited;
            e.2 += frames.iter().map(|f| f.crossed as u64).sum::<u64>();
            if !sent.is_empty() {
                let share = waited / sent.len() as u32;
                for h in sent
                    .iter()
                    .filter(|r| r.op == "call")
                    .filter_map(|r| r.handle)
                {
                    let e = self.stats.by_function.entry(h).or_default();
                    e.0 += 1;
                    e.1 += share;
                }
            }
        }
        let mut results: Vec<JsResult<Decoded>> = Vec::with_capacity(frames.len());
        // A call in the group changed a value the worker kept: the ones
        // after it ran on what it left, which a replay doesn't have.
        let mut unchecked = false;
        let mut frames = frames.into_iter();
        let mut asked = asked.into_iter();
        for req in sent {
            let on_collection = req.on_collection;
            let lists = req.lists;
            let mut frame = if req.one_way {
                None
            } else {
                match frames.next() {
                    Some(f) => Some(f),
                    // Node stopped before this one.
                    None => break,
                }
            };
            let answers = if req.one_way {
                Vec::new()
            } else {
                asked.next().unwrap_or_default()
            };
            if let Some(f) = &frame {
                self.stats.requests += 1;
                self.stats.received += f.crossed as u64;
                self.stats.state_free += u64::from(f.state_free);
                if f.head.get("stale").is_some() {
                    // The worker forgot the values this refers to (a call
                    // another page made changed one): it ran nothing of
                    // this request or the ones sent with it after it. They
                    // go again, the values with them.
                    self.stats.lost += 1;
                    if let Some(a) = &mut self.ahead {
                        a.unsure = Some("the worker lost the values of a call".to_string());
                    }
                    if results.iter().all(|r| matches!(r, JsResult::Ok(_))) {
                        self.table.forget();
                        self.sent_vars.sets.clear();
                        return Finished::Again;
                    }
                    break;
                }
                // A step of the page before this one failed: the worker
                // ran neither this nor the ones after it.
                if f.head.get("after").is_some() {
                    break;
                }
            }
            if req.op == "templateLoad" {
                self.last_template = frame.as_ref().and_then(|f| {
                    let id = f.head.get("template").and_then(Json::as_u64)?;
                    Some((
                        id,
                        f.head.get("ownText").is_some(),
                        match f.head.get("load").and_then(Json::as_str) {
                            None => LoadTime::Known,
                            Some("longer") => LoadTime::Longer,
                            Some(_) => LoadTime::Outside,
                        },
                    ))
                });
            }
            if req.op == "load" {
                self.last_fixed = frame
                    .as_ref()
                    .is_some_and(|f| f.head.get("fixed").is_some());
                self.last_own = frame
                    .as_ref()
                    .and_then(|f| f.head.get("own").and_then(Json::as_u64))
                    .and_then(|key| u32::try_from(key).ok());
                if let (Some(f), Some(path)) = (&frame, &req.path)
                    && let Some(at) = f.head.get("waited").and_then(Json::as_str)
                {
                    let wait = match at {
                        "load" => DataWait::Load,
                        _ => DataWait::Call,
                    };
                    let most = self.waited.entry(PathBuf::from(path)).or_default();
                    *most = wait.max(*most);
                }
                if let (Some(f), Some(path)) = (&frame, &req.path)
                    && f.head.get("anew").is_some()
                {
                    self.made_anew.insert(PathBuf::from(path));
                }
            }
            let body = frame
                .as_mut()
                .map(|f| std::mem::take(&mut f.body))
                .unwrap_or_default();
            let clock = frame.as_mut().and_then(|f| f.clock.take());
            let timed = clock.is_some();
            if let (Some(nth), Some(drew)) = (req.nth, &clock) {
                let f = req.handle.map_or(u64::MAX, u64::from);
                brrrty_js::traps::note_drawn(req.op, f, nth, drew);
            }
            // A replay has no refusal to repeat for a call that changed what its page was given:
            // the build fails on it as it is.
            let left_out = frame
                .as_ref()
                .is_some_and(|f| f.state_free || f.head.get("changedGiven").is_some())
                || (req.op == "call"
                    && req.handle.is_some_and(|h| self.replay_exempt.contains(&h)));
            // The replays have the text of a planned call: one copy is enough.
            let mut same_text = None;
            if let Some(u) = brrrty_js::functions::unit()
                && self.phase == Phase::Calls
                && self.order_check
                && logged(req.op)
            {
                if left_out {
                    self.ends_free.insert(u.id);
                } else {
                    self.ends_free.remove(&u.id);
                }
                if let (Some(a), Some(f)) = (&mut self.ahead, &frame)
                    && let Some((i, text, place)) = a.calls.remove(&u.id)
                {
                    let odd = |k: &str| f.head.get(k).is_some();
                    let why = if *text != *req.text {
                        "a call isn't the one it was to be"
                    } else if clock.is_some() {
                        "a call read the clock or drew a random number"
                    } else if f.made || req.made || !req.dynamic.is_empty() {
                        "a call made a function"
                    } else if !answers.is_empty() {
                        "a call asked for a filter"
                    } else if f.images {
                        "a call made images"
                    } else if odd("dropShared") || odd("itemTraps") {
                        "a call changed a value it was given"
                    } else {
                        ""
                    };
                    if !why.is_empty() {
                        a.unsure = Some(why.to_string());
                    }
                    a.made.insert(place, req.id);
                    same_text = (*text == *req.text).then_some(text);
                    if let Some(slot) = locked(&a.planned.replies).get_mut(i) {
                        *slot = Some(body.clone());
                    }
                }
            }
            if logged(req.op)
                && let Some(u) = brrrty_js::functions::unit()
            {
                u.note_call();
                brrrty_js::traps::note_ran_js();
            }
            if self.seeded && self.phase == Phase::Calls && !left_out && logged(req.op) {
                self.drew_seeded |= clock.as_deref().is_some_and(drew_random);
                // The corpus harness's seeded draws (see `seededStreams` in the worker) give
                // each call the next number, so which page gets which follows the order of the
                // calls, and 11ty's preload gives them in 11ty's. The replay check can't see this:
                // it hands each call the numbers it drew the first time. Nothing this run does
                // from here on is kept, so it ends at the first draw.
                if self.drew_seeded && !self.serial {
                    return Finished::Results {
                        results: vec![JsResult::Failed(self.again_serially(
                            "seeded random numbers were drawn",
                            brrrty_js::serial::Why::SeededDraws,
                        ))],
                        page: None,
                    };
                }
            }
            if logged(req.op) && self.phase == Phase::Loading {
                self.load_log.push(LoadRecord {
                    text: req.text.into_boxed_str(),
                    kind: match req.op {
                        "load" => LoadKind::Data,
                        "templateLoad" => LoadKind::Template,
                        _ => LoadKind::Other,
                    },
                    path: req.path.unwrap_or_default(),
                    custom: req.custom,
                    body,
                    clock,
                });
            } else if logged(req.op) && (!self.order_check || left_out || self.phase == Phase::Over)
            {
                // Nothing runs the calls again: nothing is kept of them.
                let dropped = frame
                    .as_ref()
                    .is_some_and(|f| f.head.get("dropShared").is_some());
                self.dropped |= dropped;
                unchecked |= dropped;
            } else if logged(req.op) {
                let (unit, label, page) = match brrrty_js::functions::unit() {
                    Some(u) => (u.id, u.label, u.page),
                    None => (u64::MAX - self.call_log.len() as u64, Arc::from(""), None),
                };
                let dropped = frame
                    .as_ref()
                    .is_some_and(|f| f.head.get("dropShared").is_some());
                self.dropped |= dropped;
                // The worker gave up on a promise nothing settles: a replay's needn't find that out.
                let never = frame
                    .as_ref()
                    .is_some_and(|f| f.head.get("never").is_some());
                // It didn't try a callback that may keep what it is given: nor does a replay's.
                let unproven = frame
                    .as_ref()
                    .is_some_and(|f| f.head.get("unproven").is_some());
                let mut last = self.last_texts.remove(&unit);
                let text = if never {
                    let text = req.text.replacen('{', "{\"never\":true,", 1);
                    held::request(text.into(), &mut last)
                } else if unproven {
                    let text = req.text.replacen('{', "{\"unproven\":true,", 1);
                    held::request(text.into(), &mut last)
                } else if let Some(text) = same_text {
                    text.into()
                } else {
                    held::request(req.text.into(), &mut last)
                };
                let body = held::reply(body, &mut last);
                if let Some(last) = last {
                    self.last_texts.insert(unit, last);
                }
                self.call_log.push(Arc::new(Record {
                    at: req.id,
                    stood: req.stood,
                    unit,
                    label,
                    page,
                    op: req.op,
                    handle: req.handle,
                    text,
                    body,
                    clock,
                    made: frame.as_ref().is_some_and(|f| f.made),
                    names_made: req.made || req.handle.is_some_and(|h| self.table.made_by_call(h)),
                    dynamic: req.dynamic,
                    answers,
                    one_way: req.one_way,
                    // A call that read content the worker lacked is a draft:
                    // the page renders again, and a replay's worker, which
                    // has the content by then, gives another reply. One refused
                    // for reading what the config kept read a value that lacks
                    // a refused change, and a replay has no such value.
                    unchecked: unchecked
                        || frame.as_ref().is_some_and(|f| {
                            ["itemTraps", "readsKept"]
                                .iter()
                                .any(|key| f.head.get(key).is_some())
                        }),
                    images: frame.as_ref().is_some_and(|f| f.images),
                    link: req.link,
                    lent: frame.as_ref().is_some_and(|f| {
                        ["lent", "took", "resorted"]
                            .iter()
                            .any(|key| f.head.get(key).is_some())
                    }),
                    moment: brrrty_js::functions::moment(),
                    left: Vec::new(),
                }));
                unchecked |= dropped;
            }
            let Some(frame) = frame else {
                continue;
            };
            if shape == Shape::Chain {
                let before = frame.head.get("at").and_then(Json::as_u64).unwrap_or(0);
                results.extend((0..before).map(|_| {
                    JsResult::Ok(Decoded {
                        value: Value::Undefined,
                        functions: Vec::new(),
                        refused: Vec::new(),
                        safe: false,
                        buffer: false,
                        kept: false,
                    })
                }));
            }
            let wrote = frame.head.get("wrote").cloned();
            let render = (req.op == "render").then(|| {
                (
                    frame.head.get("names").cloned(),
                    frame.head.get("moves").cloned(),
                )
            });
            // (A proven function that uses Luxon may give the time now.)
            if timed || frame.head.get("unsettled").is_some() {
                brrrty_js::functions::note_unsettled();
            }
            if let Some(h) = frame.head.get("highlighted") {
                let is = |key: &str| h.get(key).and_then(Json::as_bool) == Some(true);
                brrrty_js::functions::note_highlighted(brrrty_js::functions::Highlighted {
                    loaded_yaml: is("loaded"),
                    asked_yaml: is("asked"),
                    front_matter: (h.get("needs").and_then(Json::as_str))
                        .map(|language| (language.to_string(), is("yaml"))),
                    steps: prism_steps(h),
                    reloads: h.get("reloads").map(|r| Arc::new(markdown_reloads(r))),
                    more: is("more"),
                });
            }
            let moved = frame.head.get("reordered").cloned();
            let lent = LentReply::of(&frame);
            let mut r = self.interpret(frame, &what);
            if let Some(refused) = self.follow_lent(req.link, &lent, &r) {
                r = JsResult::Refused(refused);
            }
            if let Some(moved) = moved
                && let JsResult::Ok(d) = &mut r
            {
                match reordered(&moved, &lists) {
                    Some((list, after)) => {
                        if moved.get("same").and_then(Json::as_bool) == Some(true) {
                            d.value = Value::Array(after.clone());
                        }
                        brrrty_js::traps::note_reorder(brrrty_js::traps::Reorder {
                            list,
                            after,
                            function: brrrty_js::functions::calling(),
                            by_render: false,
                        });
                    }
                    None => r = JsResult::Failed(self.fail("a new order for a list never sent")),
                }
            }
            if let Some((names, moves)) = render {
                match names.as_ref().and_then(Json::as_array) {
                    Some(names) => brrrty_js::traps::note_reads(
                        names.iter().filter_map(Json::as_str).map(str::to_string),
                        false,
                    ),
                    None => brrrty_js::traps::note_unnamed(),
                }
                for moved in moves
                    .as_ref()
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                {
                    match self.moved_by_render(moved) {
                        Some((list, after)) => {
                            brrrty_js::traps::note_reorder(brrrty_js::traps::Reorder {
                                list,
                                after,
                                function: None,
                                by_render: true,
                            });
                        }
                        None => {
                            r = JsResult::Failed(self.fail("a new order for a list never sent"));
                        }
                    }
                }
            }
            // The call changed data 11ty shares, and was refused: the pages that could show the
            // change are refused too (see `build_once`). A computed function (which isn't a `call`)
            // and a collection's callback have no page here: their writes are followed, or refused,
            // on their own.
            // So is a call stopped before a change 11ty's may go on to make.
            if let JsResult::Refused(Refusal { why, .. }) = &r
                && let every_collection = crate::wire::stopped_at_collections(why)
                && (wrote.is_some() || every_collection)
                && let Some(by) = brrrty_js::functions::unit().map(|u| u.writer())
                && (by.page().is_some()
                    || req.op == "call"
                        && brrrty_js::functions::moment() == brrrty_js::functions::Moment::Any)
            {
                let required = wrote.as_ref().and_then(|w| w.get("required"));
                let required = required.and_then(Json::as_bool) == Some(true);
                let (values, dates, other) = match &wrote {
                    Some(wrote) => self.wrote_to(wrote),
                    None => (Vec::new(), Vec::new(), false),
                };
                brrrty_js::traps::note_shared_write(brrrty_js::traps::SharedWrite {
                    by,
                    why: why.clone(),
                    function: brrrty_js::functions::calling().filter(|_| req.op != "render"),
                    handed: on_collection,
                    collections: brrrty_js::traps::collections_among(&values),
                    values,
                    dates,
                    other,
                    required,
                    every_collection,
                });
            }
            let failed = matches!(r, JsResult::Failed(_));
            results.push(r);
            if failed {
                return Finished::Results {
                    results: vec![results.pop().expect("just pushed")],
                    page: None,
                };
            }
        }
        if let Some(why) = failure {
            return Finished::Results {
                results: vec![JsResult::Failed(self.fail(&why))],
                page: None,
            };
        }
        self.shape(shape, page, results)
    }

    /// The results of an operation whose requests went one part at a time.
    fn shaped(&mut self, done: Done, results: Vec<JsResult<Decoded>>) -> Finished {
        self.shape(done.shape, done.page, results)
    }

    fn shape(
        &mut self,
        shape: Shape,
        page: Option<PageId>,
        mut results: Vec<JsResult<Decoded>>,
    ) -> Finished {
        // The list ends with the first reply that isn't a value.
        let bad = results.iter().position(|r| !matches!(r, JsResult::Ok(_)));
        match shape {
            Shape::List | Shape::Chain => {
                if let Some(bad) = bad {
                    results.truncate(bad + 1);
                }
                Finished::Results { results, page }
            }
            Shape::Once => {
                let result = match bad {
                    Some(bad) => results.swap_remove(bad),
                    // Opened, then called.
                    None if results.len() == 2 => results.swap_remove(1),
                    None => JsResult::Failed(self.fail("a page's call gave no reply")),
                };
                Finished::Results {
                    results: vec![result],
                    page,
                }
            }
            Shape::OpenWithVars => match bad {
                Some(bad) => {
                    if bad > 0
                        && let Some(page) = page
                    {
                        self.page_close(page);
                    }
                    Finished::Results {
                        results: vec![results.swap_remove(bad)],
                        page: None,
                    }
                }
                None => Finished::Results { results, page },
            },
        }
    }

    /// The guard list a call names (the keys a function's `this` refuses to read) as a value.
    /// The lists are static per kind of function, so each is one value the table holds:
    /// defined for the worker once, and referred to after (see [`crate::wire`]).
    fn guard_value(&mut self, keys: &[(&str, &str)]) -> Value {
        let same = |g: &Vec<(String, String)>| {
            g.len() == keys.len() && g.iter().zip(keys).all(|(a, b)| a.0 == b.0 && a.1 == b.1)
        };
        if let Some((_, v)) = self.guards.iter().find(|(g, _)| same(g)) {
            return v.clone();
        }
        let v = Value::Array(Arc::new(
            keys.iter()
                .map(|(k, w)| {
                    Value::Array(Arc::new(vec![
                        Value::String(k.to_string().into()),
                        Value::String(w.to_string().into()),
                    ]))
                })
                .collect(),
        ));
        self.guards.push((
            keys.iter()
                .map(|(k, w)| (k.to_string(), w.to_string()))
                .collect(),
            v.clone(),
        ));
        v
    }

    /// The requests an operation makes, how its results are shaped, and
    /// the page it opens. `Err` when a value can't be handed over.
    fn op_requests(&mut self, op: Op<'_>) -> Result<Planned, String> {
        Ok(match op {
            Op::Call {
                f,
                this,
                args,
                settle,
            } => {
                let mut added = Added::default();
                let mut guard: Option<&[(&str, &str)]> = None;
                let mut ctx = None;
                let mut text = String::with_capacity(128);
                let _ = write!(
                    text,
                    "{{\"op\":\"call\",\"handle\":{},\"await\":{}",
                    f.0,
                    match settle {
                        Settle::Await => "true",
                        Settle::AwaitOrReason => "\"orReason\"",
                        Settle::AsIs => "false",
                        Settle::Printed => "\"printed\"",
                    }
                );
                let safe_string = this.safe_string();
                // Most calls are a Nunjucks template's: what is the same in all of them is left out,
                // as reading a request is a good part of what a small call costs.
                if safe_string != "keep" {
                    let _ = write!(text, ",\"safeString\":\"{safe_string}\"");
                }
                // A transform's page. Nothing compares the reply where the calls aren't run again.
                if !self.order_check && matches!(this, This::Value(_)) {
                    text.push_str(",\"raw\":true");
                }
                match this {
                    This::Value(v) => {
                        text.push_str(",\"this\":");
                        self.table.argument(v, false, &mut text, &mut added)?;
                    }
                    This::Guarded(v, keys) => {
                        text.push_str(",\"this\":");
                        self.table.argument(v, false, &mut text, &mut added)?;
                        guard = Some(keys);
                    }
                    This::Nunjucks(n) => {
                        text.push_str(",\"this\":");
                        match n.base {
                            Value::Object(o) => {
                                self.table.own_object(o, &mut text, &mut added)?;
                            }
                            _ => text.push_str("{}"),
                        }
                        if let Some(vars) = n.vars.sent() {
                            text.push_str(",\"ctx\":");
                            let start = text.len();
                            let forgotten = self.table.forgotten();
                            let stood = brrrty_js::traps::stood();
                            self.stats.vars.1 += 1;
                            let from = if let Some((set, from)) =
                                self.sent_vars.known(vars, forgotten, stood)
                            {
                                text.push_str(&set.text);
                                from.again.used();
                                Some(from.clone())
                            } else {
                                self.stats.vars.0 += 1;
                                // They may hold `collections`, which a function may be handed.
                                let again =
                                    self.table
                                        .own_object(vars.values(), &mut text, &mut added)?;
                                again.map(|again| Written {
                                    vars: vars.clone(),
                                    forgotten,
                                    stood,
                                    again,
                                })
                            };
                            ctx = Some(Ctx {
                                at: start..text.len(),
                                from,
                            });
                        }
                        guard = Some(n.guard);
                        match n.vars {
                            Vars::NotSent => {
                                let _ = write!(text, ",\"njk\":\"{}\"", n.kind.name());
                            }
                            Vars::Unavailable => {
                                let _ = write!(
                                    text,
                                    ",\"njk\":{{\"kind\":\"{}\",\"unavailable\":true}}",
                                    n.kind.name()
                                );
                            }
                            Vars::Sent(vars) => {
                                let _ = write!(
                                    text,
                                    ",\"njk\":{{\"kind\":\"{}\",\"withheld\":",
                                    n.kind.name()
                                );
                                pairs(&mut text, vars.withheld());
                                if let Some(name) = vars.unplaced() {
                                    text.push_str(",\"unplaced\":");
                                    crate::wire::string(&mut text, name);
                                }
                                text.push('}');
                            }
                        }
                    }
                    This::JavascriptFunctions => text.push_str(",\"javascriptFunctions\":true"),
                    This::Opaque(what) => {
                        text.push_str(",\"opaque\":");
                        crate::wire::string(&mut text, what);
                    }
                }
                // Which of a pagination's pages `this.page` is: a collection has another object there.
                if matches!(this, This::Nunjucks(_) | This::Guarded(..))
                    && let Some((_, Some(n))) = brrrty_js::functions::own_page()
                {
                    text.push_str(",\"paged\":");
                    crate::wire::number(&mut text, n);
                }
                let context = brrrty_js::functions::take_context();
                let link = context.link;
                text.push_str(",\"args\":[");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        text.push(',');
                    }
                    self.table.on_its_own = i == 0 && link.owned.is_some();
                    let written = self.table.argument(a, true, &mut text, &mut added);
                    self.table.on_its_own = false;
                    written?;
                }
                text.push(']');
                if let Some(t) = link.keep {
                    let _ = write!(text, ",\"keep\":{t}");
                }
                if let Some(t) = link.owned {
                    let _ = write!(text, ",\"owned\":{t}");
                }
                let unit = brrrty_js::functions::unit().map(|u| u.id);
                let open = self.lent.waiting(brrrty_js::functions::open_links(), unit);
                if !open.is_empty() {
                    let _ = write!(text, ",\"open\":{open:?}");
                }
                if let Some(unit) = unit
                    && (self.lent.renders.contains(&unit)
                        || (link.keep.is_some() || link.owned.is_some())
                            && self.lent.renders.insert(unit))
                {
                    let _ = write!(text, ",\"render\":{unit}");
                }
                // Whose lists and objects the call may change (`noteGiven` in the worker):
                // those of a page's content or layouts, which shows what it was given.
                if let Some(unit) = brrrty_js::functions::unit()
                    .filter(|u| u.page.is_some())
                    .map(|u| u.id)
                {
                    let _ = write!(text, ",\"unit\":{unit}");
                }
                if context.sealed_maps {
                    text.push_str(",\"sealedMaps\":true");
                }
                if context.remembers_date {
                    text.push_str(",\"remembersDate\":true");
                }
                if self.proven_late.contains(&f) {
                    text.push_str(",\"proven\":true");
                }
                if context.proven {
                    text.push_str(",\"atOnce\":true");
                    if !self.order_check {
                        text.push_str(",\"madeOnce\":true");
                    }
                }
                // A filter in a computed value's text: the worker says what it wrote onto pages.
                if brrrty_js::traps::computed_page().is_some() {
                    text.push_str(",\"computed\":true");
                }
                let safe = context.safe_args;
                if !safe.is_empty() {
                    text.push_str(",\"safe\":[");
                    for (i, p) in safe.iter().enumerate() {
                        if i > 0 {
                            text.push(',');
                        }
                        let _ = write!(text, "{p}");
                    }
                    text.push(']');
                }
                // Whose template is calling: the worker finds that page's
                // own data among the collections' items by it, where it is handed any.
                let plain = |a: &Value| {
                    matches!(
                        a,
                        Value::Undefined
                            | Value::Null
                            | Value::Bool(_)
                            | Value::Number(_)
                            | Value::String(_)
                    )
                };
                if !args.iter().all(plain)
                    && let Some((page, number)) = brrrty_js::functions::own_page()
                {
                    text.push_str(",\"own\":");
                    self.table.argument(&page, false, &mut text, &mut added)?;
                    if let Some(n) = number {
                        text.push_str(",\"ownAt\":");
                        crate::wire::number(&mut text, n);
                    }
                }
                if let Some(keys) = guard {
                    let list = self.guard_value(keys);
                    text.push_str(",\"guard\":");
                    self.table.argument(&list, false, &mut text, &mut added)?;
                }
                let follows = brrrty_js::traps::follows_reorders()
                    && args.iter().any(|a| matches!(a, Value::Array(_)));
                if follows {
                    text.push_str(",\"follows\":true");
                }
                text.push('}');
                let list_of = |a: &Value| {
                    if let Value::Array(l) = a {
                        Some(l.clone())
                    } else {
                        None
                    }
                };
                let lists = match follows {
                    true => args.iter().map(list_of).collect(),
                    false => Vec::new(),
                };
                let req = Request {
                    added,
                    lists,
                    ctx,
                    link,
                    handle: Some(f.0),
                    on_collection: args
                        .iter()
                        .filter_map(|a| {
                            if let Value::Array(l) = a {
                                Some(l)
                            } else {
                                None
                            }
                        })
                        .flat_map(brrrty_js::traps::collections_of)
                        .collect(),
                    ..Request::new("call", text)
                };
                (vec![req], Shape::List, None, "a data function")
            }
            Op::RenderOver { unit } => {
                let text = op_text("renderOver", |t| {
                    let _ = write!(t, ",\"unit\":{unit}");
                });
                let req = Request::new("renderOver", text);
                (vec![req], Shape::List, None, "what a page was given")
            }
            Op::Chain { fns, this, args } => {
                let mut added = Added::default();
                let mut text = String::with_capacity(256);
                text.push_str("{\"op\":\"chain\",\"handles\":[");
                for (i, f) in fns.iter().enumerate() {
                    let _ = write!(text, "{}{}", if i > 0 { "," } else { "" }, f.0);
                }
                text.push_str("],\"this\":");
                let This::Value(v) = this else {
                    return Err("a chain of calls needs a plain `this`".to_string());
                };
                self.table.argument(v, false, &mut text, &mut added)?;
                text.push_str(",\"args\":[");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        text.push(',');
                    }
                    self.table.argument(a, true, &mut text, &mut added)?;
                }
                text.push(']');
                if !self.order_check {
                    text.push_str(",\"raw\":true");
                }
                text.push('}');
                let req = Request {
                    added,
                    ..Request::new("chain", text)
                };
                (vec![req], Shape::Chain, None, "the config's transforms")
            }
            Op::PageOnce {
                data,
                traps,
                defaults,
                f,
                hook,
            } => {
                let (page, open) = self.open_request(data, traps, defaults, false)?;
                (
                    vec![
                        open,
                        call_request(page, f, None, hook, LateReads::No),
                        close_request(page),
                    ],
                    Shape::Once,
                    None,
                    "a permalink function",
                )
            }
            Op::PageOpenWithVars {
                data,
                traps,
                defaults,
                functions,
                keys,
            } => {
                // A computed function that reads the collections is run on
                // data that holds them, as a render is.
                let (page, open) = self.open_request(data, traps, defaults, true)?;
                let mut reqs = vec![open];
                reqs.extend(functions.iter().map(|f| vars_request(page, *f, keys)));
                (
                    reqs,
                    Shape::OpenWithVars,
                    Some(page),
                    "a computed data function",
                )
            }
            Op::PageRun { page, steps } => {
                let mut reqs = Vec::with_capacity(steps.len());
                let mut late = brrrty_js::traps::late_reads();
                for step in steps {
                    match step {
                        PageStep::Call(f, set) => {
                            reqs.push(call_request(page, *f, *set, None, late));
                            late = late.next();
                        }
                        PageStep::Permalink(f, hook) => {
                            reqs.push(call_request(page, *f, None, Some(*hook), LateReads::No));
                        }
                        PageStep::Set(key, value) => {
                            let mut added = Added::default();
                            let mut text = String::with_capacity(128);
                            let _ =
                                write!(text, "{{\"op\":\"pageSet\",\"page\":{},\"key\":", page.0);
                            crate::wire::string(&mut text, key);
                            text.push_str(",\"value\":");
                            self.table.argument(value, false, &mut text, &mut added)?;
                            text.push('}');
                            reqs.push(Request {
                                added,
                                ..Request::new("pageSet", text)
                            });
                        }
                    }
                }
                (reqs, Shape::List, None, "a computed data function")
            }
            Op::Render {
                template,
                data,
                first,
                traps,
            } => {
                let mut added = Added::default();
                let mut text = String::with_capacity(1024);
                let _ = write!(
                    text,
                    "{{\"op\":\"render\",\"template\":{},\"data\":",
                    template.0
                );
                // Its reply says what it read of the collections.
                let unnamed = brrrty_js::traps::swap_unnamed(false);
                let sent = self.table.page_data(data, true, &mut text, &mut added);
                brrrty_js::traps::swap_unnamed(unnamed);
                sent?;
                if brrrty_js::traps::follows_reorders() {
                    text.push_str(",\"follows\":true");
                }
                text.push_str(",\"traps\":");
                pairs(&mut text, traps);
                if let Some(first) = first {
                    text.push_str(",\"first\":");
                    self.table.argument(first, true, &mut text, &mut added)?;
                }
                text.push('}');
                let req = Request {
                    added,
                    ..Request::new("render", text)
                };
                (vec![req], Shape::List, None, "a JavaScript template")
            }
            Op::RenderString {
                ext,
                file,
                content,
                data,
                traps,
                permalink,
            } => {
                let mut added = Added::default();
                let mut text = String::with_capacity(1024);
                brrrty_js::traps::note_vars_read(brrrty_js::traps::EVERY_KEY);
                text.push_str("{\"op\":\"renderString\",\"ext\":");
                crate::wire::string(&mut text, ext);
                text.push_str(",\"path\":");
                crate::wire::string(&mut text, &file.to_string_lossy());
                match content {
                    Contents::Text(content) => {
                        text.push_str(",\"content\":");
                        crate::wire::string(&mut text, content);
                    }
                    Contents::File(content) => {
                        text.push_str(",\"file\":true,\"content\":");
                        crate::wire::string(&mut text, content);
                    }
                    Contents::Undefined => {}
                    Contents::False => text.push_str(",\"off\":true"),
                }
                text.push_str(",\"data\":");
                self.table.page_data(data, true, &mut text, &mut added)?;
                text.push_str(",\"traps\":");
                pairs(&mut text, traps);
                if permalink {
                    text.push_str(",\"permalink\":true");
                }
                text.push('}');
                let req = Request {
                    added,
                    ..Request::new("renderString", text)
                };
                (vec![req], Shape::List, None, "a custom extension's compile")
            }
        })
    }

    /// What a refused call wrote to, as its reply's `wrote` tells: lists and objects, the times the
    /// dates had, and whether that isn't all.
    fn wrote_to(&self, wrote: &Json) -> (Vec<Value>, Vec<f64>, bool) {
        let ids = wrote.get("ids").and_then(Json::as_array);
        let (mut values, mut other) = (Vec::new(), ids.is_none());
        for id in ids.into_iter().flatten() {
            let id = id.as_u64().and_then(|id| u32::try_from(id).ok());
            match id.and_then(|id| self.table.object_at(id)) {
                Some(v) => values.push(v),
                None => other = true,
            }
        }
        let mut dates = Vec::new();
        for time in wrote
            .get("dates")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            // `null`: an Invalid Date, which no time finds.
            match time.as_f64() {
                Some(time) => dates.push(time),
                None => other = true,
            }
        }
        (
            values,
            dates,
            other || wrote.get("other").and_then(Json::as_bool) != Some(false),
        )
    }

    /// The list one of a render's `moves` is about, and the same in its new order.
    #[allow(clippy::type_complexity)]
    fn moved_by_render(&self, moved: &Json) -> Option<(Arc<Vec<Value>>, Arc<Vec<Value>>)> {
        let id = u32::try_from(moved.get("list")?.as_u64()?).ok()?;
        let Some(Value::Array(list)) = self.table.object_at(id) else {
            return None;
        };
        let after = in_order(&list, moved)?;
        Some((list, after))
    }

    /// [`Worker::now`], for an operation with one result.
    fn one(&mut self, op: Op<'_>, filters: &mut FilterCall<'_>) -> JsResult<Decoded> {
        self.now(op, filters)
            .pop()
            .unwrap_or_else(|| JsResult::Failed(self.fail("a request with no reply")))
    }

    /// Run an operation and wait for it here.
    fn now(&mut self, op: Op<'_>, filters: &mut FilterCall<'_>) -> Vec<JsResult<Decoded>> {
        // Building the request takes the call's context: a request built again needs it back.
        let context = brrrty_js::functions::peek_context();
        for _ in 0..AGAIN {
            brrrty_js::functions::restore_context(&context);
            let finished = match self.begin(op, filters) {
                Begun::Done(f) => f,
                Begun::Sent(pending) => {
                    let waited = pending.wait(filters);
                    self.finish(waited)
                }
            };
            if let Finished::Results { results, .. } = finished {
                return results;
            }
        }
        vec![JsResult::Failed(self.fail(
            "the worker kept losing the values a request referred to",
        ))]
    }

    /// Write one line to Node's stdin, or have it written ([`Requests`]).
    pub(crate) fn write_line(&mut self, line: impl Into<Arc<str>>) -> Result<(), RuntimeFailure> {
        self.put_line(|s| s.send(line.into()))
    }

    /// [`Worker::write_line`], for a line that Node gets even after [`Worker::over`].
    pub(crate) fn keep_line(&mut self, line: impl Into<Arc<str>>) -> Result<(), RuntimeFailure> {
        self.put_line(|s| s.keep(line.into()))
    }

    fn put_line(
        &mut self,
        put: impl FnOnce(&mut Requests) -> std::io::Result<()>,
    ) -> Result<(), RuntimeFailure> {
        if let Some(f) = &self.failed {
            return Err(f.clone());
        }
        let sent = locked(&self.mux.stdin).as_mut().map(put);
        if !matches!(sent, Some(Ok(()))) {
            return Err(self.fail("Node stopped reading requests"));
        }
        Ok(())
    }

    /// The replay needs none of the requests it has sent ahead any more: those Node hasn't
    /// started are left out, and get no reply.
    pub(crate) fn over(&mut self) {
        if let Some(Requests::Queued { over, .. }) = locked(&self.mux.stdin).as_ref() {
            over.store(true, Ordering::SeqCst);
        }
        // One that is gone runs none of them either.
        let _ = self.keep_line(r#"{"op":"over"}"#);
    }

    /// The next request id, and the line that sends `text` under it, with
    /// the clock and random values `feed` when the replay check hands the
    /// first run's back.
    pub(crate) fn line_for(&mut self, text: &str, feed: Option<&str>) -> (u64, String) {
        self.next_id += 1;
        let id = self.next_id;
        let mut line = String::with_capacity(text.len() + 32);
        let _ = write!(line, "{{\"id\":{id},");
        if let Some(feed) = feed {
            line.push_str("\"feed\":");
            line.push_str(feed);
            line.push(',');
        }
        line.push_str(text.strip_prefix('{').unwrap_or(text));
        (id, line)
    }

    /// Send one request and wait for its reply frame.
    pub(crate) fn exchange(
        &mut self,
        text: &str,
        feed: Option<&str>,
        what: &str,
    ) -> Result<Frame, RuntimeFailure> {
        self.exchange_with(text, feed, what, &mut |name: &str, _: &[Value]| {
            Err(format!(
                "calls `this.{name}` where Brrrty has no filters to run it"
            ))
        })
    }

    /// Answer one of the worker's questions: run the filter it names, or,
    /// in the replay check, give the first run's answer.
    pub(crate) fn answer(
        &mut self,
        frame: &Frame,
        filters: &mut FilterCall<'_>,
    ) -> Result<(), String> {
        let reply: Box<str> = match self.answers_feed.as_mut() {
            Some(feed) => {
                let reply: Box<str> = match feed.pop_front() {
                    Some((q, a)) if *q == *frame.body => a,
                    _ => r#"{"refused":"asks for a filter the first run didn't ask for at this point"}"#
                        .into(),
                };
                self.mux.deliver(frame, &reply)?;
                reply
            }
            // This wait holds the worker, which what such a question runs would need.
            None if later(frame).is_some() => {
                let reply: Box<str> = r#"{"refused":"is called where Brrrty can't run the transforms while it waits"}"#.into();
                self.mux.deliver(frame, &reply)?;
                reply
            }
            None => self.mux.answer(frame, filters)?,
        };
        self.asked.push((Box::from(&*frame.body), reply));
        Ok(())
    }

    /// [`Worker::exchange`], answering the worker's filter questions with
    /// `filters` while it waits.
    pub(crate) fn exchange_with(
        &mut self,
        text: &str,
        feed: Option<&str>,
        what: &str,
        filters: &mut FilterCall<'_>,
    ) -> Result<Frame, RuntimeFailure> {
        let (id, line) = self.line_for(text, feed);
        self.write_line(&*line)?;
        let mut wait = self.wait();
        let frame = loop {
            match self.next_frame(what, &mut wait) {
                Ok(f) if f.question => {
                    if let Err(why) = self.answer(&f, filters) {
                        return Err(self.fail(&why));
                    }
                }
                Ok(f) => break f,
                Err(f) => return Err(f),
            }
        };
        let took = wait.start.elapsed();
        self.slowest = self.slowest.max(took);
        self.stats.requests += 1;
        self.stats.sent += line.len() as u64;
        self.stats.received += frame.crossed as u64;
        self.stats.waited += took;
        // A build that never ends still says where its time goes.
        if trace()
            && self
                .stats
                .last_trace
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.stats.last_trace = Some(Instant::now());
            self.trace("progress");
        }
        if frame.id != id {
            let head = frame.head.clone();
            return Err(self.fail(&format!("a reply out of order: {head}")));
        }
        Ok(frame)
    }

    /// Start waiting for a frame.
    pub(crate) fn wait(&self) -> Wait {
        self.mux.wait()
    }

    /// The next frame from Node that no ticket waits for: a reply, or a
    /// question of its own.
    pub(crate) fn next_frame(
        &mut self,
        what: &str,
        wait: &mut Wait,
    ) -> Result<Frame, RuntimeFailure> {
        if let Some(f) = &self.failed {
            return Err(f.clone());
        }
        let mux = self.mux.clone();
        let got = mux.next(&self.replies, what, wait, self.deadline);
        if let Ok(f) = &got {
            self.largest_reply = self.largest_reply.max(f.body.len()).max(f.crossed);
        }
        got.map_err(|why| self.fail(&why))
    }

    /// The collection items whose content the call read (`itemReads`: the
    /// worker had it; `itemTraps`: it didn't), as reads of the page that
    /// made the call.
    fn note_item_reads(&mut self, reply: &Json) {
        let ids = |key: &str| -> Vec<u32> {
            reply
                .get(key)
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_u64().map(|n| n as u32))
                        .collect()
                })
                .unwrap_or_default()
        };
        let (reads, traps) = (ids("itemReads"), ids("itemTraps"));
        // `[[id, name], ...]`
        let caught = reply.get("caught").and_then(Json::as_array);
        let caught = |id: u32| {
            let of = |x: &&Json| x.get(0).and_then(Json::as_u64) == Some(u64::from(id));
            caught?.iter().find(of)?.get(1)?.as_str()
        };
        for (list, filled) in [(reads, true), (traps, false)] {
            for id in list {
                if let Some(brrrty_js::Value::Object(o)) = self.table.object_at(id) {
                    let ptr = brrrty_js::traps::object_id(&o);
                    // The worker lacked this content when it made the call, so
                    // the page renders again once the content is sent. This
                    // doesn't depend on the table's state now: other replies
                    // may have changed it since the request went out.
                    brrrty_js::traps::note_function_read(ptr, filled, caught(id));
                }
            }
        }
        if reply.get("runner").is_some() {
            brrrty_js::traps::note_varies();
        }
        if reply.get("itemTraps").is_some() {
            self.table.wants_content = true;
        }
    }

    /// Follow the lists the config's filters keep and give again (`lentLists` in the worker)
    /// through a call's reply. Why the call is refused, where Brrrty's copies of one would show.
    fn follow_lent(
        &mut self,
        link: Link,
        lent: &LentReply,
        r: &JsResult<Decoded>,
    ) -> Option<Refusal> {
        if lent.took
            && let Some(token) = link.owned
        {
            self.lent.handed.remove(&token);
        }
        self.lent.mixed |= lent.mixed;
        for list in &lent.resorted {
            self.lent.changed(list.id, list.changes);
            self.lent.unsteady(list);
        }
        if let (Some(list), JsResult::Ok(d)) = (&lent.gave, r)
            && matches!(d.value, Value::Array(_))
        {
            brrrty_js::functions::note_list(self.lent.unsteady(list));
            if let Some(token) = link.keep {
                let unit = brrrty_js::functions::unit().map(|u| u.id);
                self.lent.handed.insert(token, unit);
            }
            let copied = Copied {
                list: list.id,
                changes: list.changes,
            };
            self.table.note_copied(&d.value, copied);
        }
        let name = brrrty_js::functions::calling()
            .map_or_else(|| "a function".to_string(), |f| format!("`{f}`"));
        let advice =
            "return a new list instead (to sort or reorder, do it on a copy: `[...arr].sort(...)`)";
        if std::mem::take(&mut self.lent.clash) {
            return Some(Refusal {
                why: format!(
                    "{name} is given a list that one function keeps and changes on later pages (it sorts it in place, say) and another function keeps too, so what that one shows follows 11ty's own page order; {advice}"
                ),
                impure: true,
            });
        }
        lent.outdated.then(|| Refusal {
            why: format!(
                "{name} changes a list the config keeps, which this page was given before: in 11ty what the page has of it changes too, which Brrrty can't follow, so {advice}"
            ),
            impure: false,
        })
    }

    /// What a reply means.
    fn interpret(&mut self, frame: Frame, what: &str) -> JsResult<Decoded> {
        let Frame {
            head: reply, ok, ..
        } = frame;
        // Whatever else the reply says.
        if let Some(lost) = reply.get("lost").and_then(Json::as_array) {
            let lost = lost.iter().filter_map(|w| {
                let (page, in_data, key, inside) = match w.as_array()?.as_slice() {
                    [page, in_data, key] => (page, in_data, key, None),
                    [page, in_data, key, inside] => (page, in_data, key, Some(inside)),
                    _ => return None,
                };
                let path = |p: &Json| -> Option<Vec<String>> {
                    let parts = p.as_array()?.iter();
                    parts.map(|k| Some(k.as_str()?.to_string())).collect()
                };
                let paths: Option<Vec<_>> =
                    inside.and_then(|i| i.as_array()?.iter().map(path).collect());
                let paths = paths.filter(|p| !p.is_empty());
                Some(brrrty_js::functions::LostWrite {
                    inside: paths.map_or(Inside::Whole, Inside::Paths),
                    page: usize::try_from(page.as_u64()?).ok()?,
                    in_data: in_data.as_bool()?,
                    key: key.as_str()?.to_string(),
                    unsure: false,
                })
            });
            let lost: Vec<_> = lost.collect();
            brrrty_js::functions::note_lost_writes(lost);
        }
        if let Some(names) = reply.get("changedLists").and_then(Json::as_array) {
            let names = names.iter().filter_map(|n| Some(n.as_str()?.to_string()));
            brrrty_js::functions::note_changed_lists(names);
        }
        if let Some(wrote) = reply.get("wroteOnto").and_then(Json::as_array) {
            // What the item lacks came as `null`.
            let name = |v: &Json| match v {
                Json::Null => Value::Undefined,
                v => Value::from_json(v),
            };
            brrrty_js::functions::note_wrote_onto(wrote.iter().filter_map(|w| {
                let [input, url, output, in_data, key] = w.as_array()?.as_slice() else {
                    return None;
                };
                Some(brrrty_js::functions::WroteOnto {
                    page: [name(input), name(url), name(output)],
                    in_data: in_data.as_bool()?,
                    key: key.as_str()?.to_string(),
                })
            }));
        }
        if reply.get("changedArgument").is_some() {
            return JsResult::Failed(self.fail(&format!(
                "{what} changes the data 11ty hands it (the config's global data and `eleventy`), which 11ty then merges into every page's data; Brrrty can't follow that, so return the data instead"
            )));
        }
        if let Some(p) = reply.get("protocol") {
            return JsResult::Failed(self.fail(&format!("the worker refused a request: {p}")));
        }
        self.note_item_reads(&reply);
        for key in reply
            .get("itemKeys")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(key) = key.as_str() {
                brrrty_js::traps::note_item_key(key);
            }
        }
        for key in reply
            .get("varKeys")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(key) = key.as_str() {
                brrrty_js::traps::note_vars_read(key);
            }
        }
        note_kept_writes(&reply);
        for id in reply
            .get("held")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let id = id.as_u64().and_then(|n| u32::try_from(n).ok());
            if let Some(Value::Array(l)) = id.and_then(|id| self.table.object_at(id)) {
                brrrty_js::traps::note_held_list(&l);
                if let Some(copy) = self.table.copied(&Value::Array(l)) {
                    self.lent.kept(copy);
                }
            }
        }
        for key in reply
            .get("itemWrites")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(key) = key.as_str() {
                brrrty_js::traps::note_item_write(key);
            }
        }
        for key in reply
            .get("pageWrites")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(key) = key.as_str() {
                brrrty_js::traps::note_page_write(key);
            }
        }
        if let Some(why) = reply.get("again") {
            // The worker froze the data files' values and can't vouch for
            // what it then saw: this folder's builds walk them from now on.
            let walk = Walk::asked(why, &reply);
            let again = walk.again();
            self.sent_back(walk);
            if trace() {
                eprintln!("note: the build is made again: {again}");
            }
            let mut f = self.fail(&again);
            f.again = true;
            self.failed = Some(f.clone());
            return JsResult::Failed(f);
        }
        if let Some(why) = reply.get("unchecked").and_then(Json::as_str) {
            // Only the first of the threads that hear it starts over.
            brrrty_js::order_check::needed(&self.root);
            return JsResult::Failed(self.again_with_check(why));
        }
        if reply.get("noted").is_some() {
            brrrty_js::functions::note_given();
        }
        if reply.get("waits").is_some() {
            self.computed_waited = true;
        }
        if reply.get("readLate").is_some() {
            self.computed_read_late = true;
        }
        if reply.get("dropShared").is_some() {
            // The worker forgot them; ids go on rising, so none is reused.
            self.table.forget();
            self.sent_vars.sets.clear();
        }
        if let Some(t) = reply.get("thrown") {
            return JsResult::Thrown(js_error(t, &self.root));
        }
        if let Some(m) = reply.get("invalid") {
            return JsResult::Thrown(JsError {
                message: m.as_str().unwrap_or("").to_string(),
                invalid: true,
                ..JsError::default()
            });
        }
        if let Some(r) = reply.get("refused") {
            let why = r.as_str().unwrap_or("");
            return JsResult::Refused(Refusal {
                why: match reply.get("refuser").and_then(Json::as_u64) {
                    Some(refuser) => {
                        // A draft is thrown away, message and all, but not what it wrote. So is
                        // the refusal of a first try that only says to try every order.
                        let wrote = reply.get("wrote").is_some_and(wrote_any);
                        let unseen = brrrty_js::traps::is_draft()
                            || (brrrty_js::traps::is_order_probe() && why.contains(LISTS_NAMES));
                        let shown = wrote || !unseen;
                        let place = shown.then(|| self.place_of(refuser));
                        why.replace(PLACE_MARK, &place.unwrap_or_default())
                    }
                    None => why.to_string(),
                },
                impure: reply.get("impure").and_then(Json::as_bool) == Some(true),
            });
        }
        let earlier = self.earlier.take();
        if reply.get("same").is_some() {
            return match earlier {
                Some(d) => JsResult::Ok(d),
                None => JsResult::Failed(self.fail("a reply that repeats a value never sent")),
            };
        }
        match ok {
            Some(Ok(d)) => JsResult::Ok(Decoded {
                kept: reply.get("kept").is_some(),
                ..d
            }),
            Some(Err(e)) => JsResult::Failed(self.fail(&format!("a value Brrrty can't read: {e}"))),
            None => JsResult::Failed(self.fail(&format!("a reply with no value: {reply}"))),
        }
    }

    /// The files the site's code looked for and didn't find since this was last asked, and that
    /// are there now: what the replay check's workers must not find either (see the worker's
    /// `fileMisses`).
    ///
    /// `left_out`: they don't run eleventy-img's passes, whose lookups then don't count. The
    /// second value is whether there were any such.
    fn missed_files(&mut self, left_out: bool) -> Result<(Json, bool), RuntimeFailure> {
        if self.replays.is_none() {
            return Ok((Json::Array(Vec::new()), false));
        }
        let text = op_text("missedFiles", |t| {
            if left_out {
                t.push_str(",\"leftOut\":true");
            }
        });
        let mut frame = self.exchange(&text, None, "the files")?;
        self.encoded = frame.head["encoded"].take();
        let passed = frame.head.get("passed").and_then(Json::as_bool) == Some(true);
        Ok((frame.head["missed"].take(), passed))
    }

    /// Have the replays run the calls made so far, and not run yet, while the build goes on. How
    /// many; `Err` is why they run them with the others, later.
    /// `planned` are calls the build is yet to make: gives which of them to make first, and so on.
    fn replay_so_far(&mut self, planned: Vec<Record>) -> Result<(usize, Vec<usize>), &'static str> {
        if self.failed.is_some()
            || !self.replays_started
            || self.call_log.len() == self.replayed && planned.is_empty()
        {
            return Err("there are none");
        }
        if self.call_log.iter().any(|r| r.images) {
            // Only the end of the build tells whether these are checked.
            return Err("one made images");
        }
        if self.drew_seeded {
            return Err("one drew a seeded random number");
        }
        let mut records = self.call_log.clone();
        // Those the replays have come first already.
        let mut rest = records.split_off(self.replayed);
        rest.sort_by_key(|r| r.at);
        // Of the pages' contents, none renders again once they are all done.
        drop_superseded(&mut rest);
        records.append(&mut rest);
        let mut calls = crate::replay::Calls {
            missed: Json::Null,
            encoded: Json::Null,
            feeds: Vec::new(),
            replayed: self.replayed,
            lines_sent: self.lines_sent,
            more: true,
            contents_end: self.contents_end,
            records,
            load_handles: self.load_handles,
            slowest: self.slowest,
            dynamic: HashMap::new(),
            lines: self.table.lines.clone(),
            dropped: self.dropped,
            serial: self.serial,
            starts: self.starts.clone(),
            starts_again: self.starts_again.clone(),
            read_late: self.computed_read_late,
            planned: None,
            noted: None,
        };
        let leaves = !planned.is_empty();
        let made = calls.records.clone();
        if leaves {
            calls.planned = Some(Arc::new(crate::replay::Planned {
                from: made.len(),
                replies: Mutex::new(vec![None; planned.len()]),
            }));
            calls.records.extend(planned.into_iter().map(Arc::new));
        }
        if !self.table.dynamic.is_empty() || !calls.plain() {
            return Err("one made a function or changed a value it was given");
        }
        let text = op_text("missedFiles", |t| {
            t.push_str(",\"contents\":true");
            if leaves {
                t.push_str(",\"leaves\":true");
            }
        });
        let mut frame = self
            .exchange(&text, None, "the files")
            .map_err(|_| "the worker stopped")?;
        if !leaves && frame.head.get("wrote").and_then(Json::as_bool) != Some(false) {
            // The replays would write it again while the layouts may read it. (The worker still
            // has the misses, for the end.)
            return Err("one wrote a file or ran a program");
        }
        calls.missed = frame.head["missed"].take();
        self.encoded = frame.head["encoded"].take();
        calls.encoded = self.encoded.clone();
        self.calls_missed.push(calls.missed.clone());
        calls.feeds = crate::replay::feeds(&calls.records);
        let before = std::mem::replace(&mut self.replayed, made.len());
        self.lines_sent = calls.lines.len();
        self.call_log = made;
        let order = calls.against();
        if let Some(planned) = &calls.planned {
            let mut ahead = Ahead {
                planned: planned.clone(),
                calls: HashMap::new(),
                made: Default::default(),
                unsure: None,
            };
            for (place, &i) in order.iter().enumerate() {
                let r = &calls.records[planned.from + i];
                (ahead.calls).insert(r.unit, (i, r.text.whole(), place));
            }
            self.ahead = Some(ahead);
        }
        let calls = Arc::new(calls);
        for r in self.replays.iter().flat_map(crate::replay::each) {
            r.run(calls.clone());
        }
        // The computed functions that start together are all among the first calls sent.
        if before == 0 {
            self.start_others(&calls);
        }
        Ok((self.replayed - before, order))
    }

    /// Why what the replays made of the planned calls says nothing, if so. `missed`
    /// and `passed` are [`Worker::missed_files`] now.
    fn unsure(&self, missed: &Json, passed: bool, left: &[u64]) -> Option<String> {
        let a = self.ahead.as_ref()?;
        let sent = || a.made.values();
        let why = if let Some(why) = &a.unsure {
            why
        } else if !a.calls.is_empty() {
            "not every call was made"
        } else if sent().zip(sent().skip(1)).any(|(a, b)| a >= b) {
            "the calls weren't made in their order"
        } else if passed || missed.as_array().is_none_or(|m| !m.is_empty()) {
            "a file was looked for before it was there"
        } else if !left.is_empty()
            || (self.call_log.iter()).any(|r| brrrty_js::functions::is_superseded(r.unit))
        {
            "a page was rendered again"
        } else {
            return None;
        };
        Some(why.to_string())
    }

    /// Replays that begin now: both, or a serial build's one.
    fn afresh(&self, why: &str) -> Option<crate::replay::Replays> {
        if trace() {
            eprintln!("note: the order check starts afresh: {why}");
        }
        let (boot, loads) = (self.boot.as_ref()?, self.loaded.as_ref()?);
        let replays = crate::replay::Handle::pair(boot, self.serial);
        for r in crate::replay::each(&replays) {
            r.loads(loads.clone());
            for line in self.table.lines.iter().filter(|l| l.goes_ahead()) {
                r.line(line.text.clone());
            }
        }
        Some(replays)
    }

    /// Whether what the functions that start together give is known to follow no order of the pages
    /// (see the worker's `linker.mjs`).
    fn starts_alike(&mut self, calls: &crate::replay::Calls) -> bool {
        let text = op_text("startsApart", |t| {
            let _ = write!(t, ",\"handles\":{}", json!(calls.started()));
        });
        let Ok(frame) = self.exchange(&text, None, "the order check's orders") else {
            return false;
        };
        let reply: Json = serde_json::from_str(&frame.body).unwrap_or_default();
        let alike = reply.get("ok").is_some_and(Json::is_null);
        if trace() {
            match reply["ok"].as_str() {
                Some(why) => eprintln!("note: every order is tried: {why}"),
                None if alike => eprintln!("note: two of the orders are enough"),
                None => {}
            }
        }
        alike
    }

    /// Start the replays for the orders of [`JsRuntime::starts`] that the two don't take.
    fn start_others(&mut self, calls: &Arc<crate::replay::Calls>) {
        // A serial build has only one of the two.
        let more = calls.starts.as_ref().is_some_and(|s| s.len() > 2);
        if more && !self.serial && self.starts_alike(calls) {
            return;
        }
        if let (Some(boot), Some(loads)) = (&self.boot, &self.loaded) {
            self.starters = crate::replay::Handle::start_others(boot, loads, calls);
        }
    }

    /// Start the replay check's two workers: they load the data again, in
    /// their own orders, while this one goes on, and are sent every value
    /// this one defines as it defines it.
    fn start_replays(&mut self) {
        if !self.order_check {
            return;
        }
        if self.replays_started {
            return;
        }
        self.replays_started = true;
        let Some(replays) = &self.replays else {
            return;
        };
        let loads = Arc::new(crate::replay::Loads {
            root: self.root.clone(),
            loads: std::mem::take(&mut self.load_log),
            global_end: self.global_end,
            load_handles: self.load_handles,
            missed: std::mem::take(&mut self.load_missed),
            encoded: self.encoded.clone(),
            plain: self.frozen,
            // The replays load every file again, several in one request:
            // none of it should take longer than all of it did here.
            took: self.stats.started.map(|t| t.elapsed()).unwrap_or_default(),
        });
        for r in crate::replay::each(replays) {
            r.loads(loads.clone());
        }
        self.loaded = Some(loads);
        for line in &self.table.lines {
            if line.goes_ahead() {
                for r in crate::replay::each(replays) {
                    r.line(line.text.clone());
                }
            }
        }
    }

    /// Where the function a refusal is about is written, as ` (file:line:column)`; nothing where
    /// Node can't say.
    fn place_of(&mut self, refuser: u64) -> String {
        let text = op_text("placeOf", |t| {
            let _ = write!(t, ",\"refuser\":{refuser}");
        });
        let frame = self.exchange(&text, None, "a function's place").ok();
        let Some(Value::String(place)) = frame.as_ref().and_then(Frame::value) else {
            return String::new();
        };
        place.to_string()
    }

    /// What to call the function of `handle` in a message about the replay check.
    fn function_name(&mut self, handle: Option<u64>) -> String {
        handle
            .and_then(|h| {
                let text = op_text("describe", |t| {
                    let _ = write!(t, ",\"handle\":{h}");
                });
                self.exchange(&text, None, "a function's name").ok()
            })
            .and_then(|f| match f.value() {
                Some(Value::String(s)) => Some(s.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| "a function from JavaScript data".to_string())
    }

    /// [`JsRuntime::verify_with`], which ends [`Phase::Calls`].
    fn check_calls(
        &mut self,
        left: &[u64],
        names: &brrrty_js::runtime::WhoNames<'_>,
    ) -> JsResult<Vec<u64>> {
        // What the calls changed of the data files' values comes first: it
        // explains whatever the replay would find.
        let (images_held, added) = match self.request(
            Request::new("exportsFinal", op_text("exportsFinal", |_| {})),
            "the data files' values",
        ) {
            JsResult::Ok(d) => exports_final(&d.value),
            other @ (JsResult::Refused(_) | JsResult::Failed(_)) => {
                return match other {
                    JsResult::Refused(r) => JsResult::Refused(r),
                    JsResult::Failed(f) => JsResult::Failed(f),
                    _ => JsResult::Ok(left.to_vec()),
                };
            }
            JsResult::Thrown(e) => return JsResult::Thrown(e),
        };
        if !added.is_empty() {
            let reads = match self.reads() {
                JsResult::Ok(r) => r,
                JsResult::Thrown(e) => return JsResult::Thrown(e),
                JsResult::Refused(r) => return JsResult::Refused(r),
                JsResult::Failed(f) => return JsResult::Failed(f),
            };
            if let Some(why) = names(&added, &reads) {
                return JsResult::Refused(Refusal { why, impure: true });
            }
        }
        // With the order check, what its replays did is said beside it below.
        if trace() && !self.order_check {
            self.trace("the pages' calls ended");
            note_made_ahead();
        }
        if trace() && self.stats.vars.1 > 0 {
            let (written, calls) = self.stats.vars;
            eprintln!(
                "note: the templates' variables were written {written} times for {calls} calls that read them"
            );
        }
        // Nothing to check: no page called a function, and no template or
        // template or directory data file loaded.
        self.note_walk();
        let (missed, passed) = match self.missed_files(images_held) {
            Ok(m) => m,
            Err(f) => return JsResult::Failed(f),
        };
        match self.kept_lists_change() {
            Ok(None) => {}
            Ok(Some((why, decides))) => {
                let lacking = brrrty_js::order_check::needed(&self.root);
                if decides {
                    brrrty_js::order_check::decided(&self.root);
                }
                if lacking {
                    return JsResult::Failed(self.again_with_check(&why));
                }
            }
            Err(f) => return JsResult::Failed(f),
        }
        // Calls that read it were left out of the check. In 11ty's order they are right as they are.
        if let Some(why) = self.relied_changed.take()
            && self.order_check
            && !self.serial
        {
            return JsResult::Failed(self.again_serially(&why, brrrty_js::serial::Why::State));
        }
        let Some(replays) = self.replays.take() else {
            // Nothing to compare with: what the last check found still holds.
            let mut unsure = brrrty_js::order_check::unsure_after(&self.root);
            return match self.warn_after(&mut unsure) {
                Ok(()) => JsResult::Ok(left.to_vec()),
                Err(f) => JsResult::Failed(f),
            };
        };
        let noted = match self.noted_by_renders() {
            Ok(n) => n,
            Err(f) => return JsResult::Failed(f),
        };
        if images_held {
            let all = self.call_log.len();
            self.call_log.retain(|r| !r.images);
            if trace() {
                eprintln!(
                    "note: the order check leaves out {} passes of eleventy-img's own transform",
                    all - self.call_log.len()
                );
            }
        }
        // Those checked while they were made aren't checked again, unless that says nothing.
        let unsure = self.unsure(&missed, passed, left);
        let ahead = self.ahead.take();
        let done: HashSet<u64> = ahead
            .into_iter()
            .flat_map(|a| a.made.into_values())
            .collect();
        // The order Node started them in, not the order the render threads
        // took their replies: the replay check's orders are made from this
        // one, and must differ from it.
        let all = std::mem::take(&mut self.call_log);
        self.last_texts.clear();
        let dynamic = std::mem::take(&mut self.table.dynamic);
        // The calls the replays haven't run: all of them for replays that begin now (`fresh`).
        let calls_left = |w: &Worker, fresh: bool, missed: Json| {
            let replayed = if fresh { 0 } else { w.replayed };
            let mut records = all.clone();
            // Those the replays have come first already.
            let mut rest = records.split_off(replayed);
            rest.retain(|r| fresh || !done.contains(&r.at));
            rest.sort_by_key(|r| r.at);
            drop_superseded(&mut rest);
            let other = left_lists(&mut rest, left);
            records.append(&mut rest);
            let calls = Arc::new(crate::replay::Calls {
                missed,
                encoded: w.encoded.clone(),
                replayed,
                lines_sent: if fresh { 0 } else { w.lines_sent },
                more: false,
                contents_end: w.contents_end,
                feeds: crate::replay::feeds(&records),
                records,
                load_handles: w.load_handles,
                slowest: w.slowest,
                dynamic: dynamic.clone(),
                lines: w.table.lines.clone(),
                dropped: w.dropped,
                serial: w.serial,
                starts: w.starts.clone(),
                starts_again: w.starts_again.clone(),
                read_late: w.computed_read_late,
                planned: None,
                noted: noted.clone(),
            });
            (calls, other)
        };
        // Every file missed since the calls began, for replays that begin now.
        let mut every = self.calls_missed.clone();
        every.push(missed.clone());
        let every = all_missed(&every);
        let mut replays = replays;
        let (calls, mut other) = match &unsure {
            None => calls_left(self, false, missed),
            Some(why) => {
                replays = match self.afresh(why) {
                    Some(r) => r,
                    None => {
                        return JsResult::Failed(self.fail("the order check can't start again"));
                    }
                };
                calls_left(self, true, every.clone())
            }
        };
        if trace() {
            self.trace("the pages' calls ended");
            note_made_ahead();
            eprintln!(
                "note: {} requests named a value the worker had lost, and went again",
                self.stats.lost
            );
            if self.stats.state_free > 0 {
                eprintln!(
                    "note: {} of {} calls neither read nor changed shared state, so the replay check leaves them out",
                    self.stats.state_free,
                    self.stats.state_free + calls.records.len() as u64
                );
            }
        }
        let checking = Instant::now();
        let (a, b) = replays;
        // A serial build made the calls in 11ty's order, and has only the replay in that order.
        let (a, b) = match a {
            None => {
                b.run(calls.clone());
                if self.replayed == 0 {
                    self.start_others(&calls);
                }
                self.list_loaded();
                let mut a = Ok(Vec::new());
                for r in self.starters.drain(..) {
                    a = a.and_then(|a| r.finish().map(|_| a));
                }
                (a, b.finish())
            }
            Some(a) => {
                a.run(calls.clone());
                b.run(calls.clone());
                if self.replayed == 0 {
                    self.start_others(&calls);
                }
                self.list_loaded();
                let mut a = a.finish();
                for r in self.starters.drain(..) {
                    // They make none of the renders `left` is about.
                    a = a.and_then(|a| r.finish().map(|_| a));
                }
                let doubt = |r: &Result<_, crate::replay::Failure>| match r {
                    Err(crate::replay::Failure::Unsure(why)) => Some(why.clone()),
                    _ => None,
                };
                let mut why = doubt(&a);
                let mut last = Ok(Vec::new());
                if why.is_some() {
                    drop(b);
                } else {
                    last = b.finish();
                    why = doubt(&last);
                }
                if let Some(why) = why
                    && let Some((Some(again), too)) = self.afresh(&why)
                {
                    let (calls, others) = calls_left(self, true, every);
                    other = others;
                    again.run(calls.clone());
                    too.run(calls);
                    (a, last) = (again.finish(), too.finish());
                }
                (a, last)
            }
        };
        if trace() {
            eprintln!(
                "note: the replay check took {:.3} s after the build's own calls",
                checking.elapsed().as_secs_f64()
            );
        }
        let found = a.and_then(|mut a| {
            a.extend(b?);
            Ok(a)
        });
        match found {
            Ok(found) => {
                let mut unsure = noted.map_or_else(Vec::new, |n| n.unlike());
                if let Err(f) = self.warn_after(&mut unsure) {
                    return JsResult::Failed(f);
                }
                brrrty_js::order_check::set_unsure_after(&self.root, unsure);
                other.extend(found);
                JsResult::Ok(other)
            }
            Err(crate::replay::Failure::Differs(why, handle)) if !self.serial => {
                if trace() {
                    let why = why.replace("{fn}", &self.function_name(handle));
                    eprintln!("note: the replay check found {why}");
                }
                JsResult::Failed(self.again_serially(
                    "a function's result depends on the order of the pages' calls",
                    brrrty_js::serial::Why::State,
                ))
            }
            Err(crate::replay::Failure::Differs(why, handle)) => {
                // A refusal ends the serial rendering: the next build tries
                // the parallel one again.
                brrrty_js::serial::clear(&self.root);
                let named = self.function_name(handle);
                JsResult::Refused(Refusal {
                    why: why.replace("{fn}", &named),
                    impure: true,
                })
            }
            Err(crate::replay::Failure::Late) => {
                brrrty_js::order_check::refuse_late_reads(&self.root);
                // Without the check nothing would have said so.
                brrrty_js::order_check::decided(&self.root);
                let why = "a computed function reads another page's key when that page's own function may be done";
                if trace() {
                    eprintln!("note: the build is made again: {why}");
                }
                let mut f = self.fail(why);
                f.again = true;
                self.failed = Some(f.clone());
                JsResult::Failed(f)
            }
            Err(crate::replay::Failure::Runtime(f)) => JsResult::Failed(f),
            Err(crate::replay::Failure::Unsure(why)) => JsResult::Failed(self.fail(&why)),
            Err(crate::replay::Failure::Again(walk)) => {
                self.sent_back(walk.clone());
                // Without the check nothing would have said so.
                brrrty_js::order_check::decided(&self.root);
                let again = walk.again();
                if trace() {
                    eprintln!("note: the build is made again: {again}");
                }
                let mut f = self.fail(&again);
                f.again = true;
                self.failed = Some(f.clone());
                JsResult::Failed(f)
            }
        }
    }

    /// End this run and have the build made again one page at a time, in 11ty's order:
    /// 11ty renders in one order and Brrrty in whichever its threads reach, and `why` says
    /// what follows that order, `kind` whether a function keeps something between calls.
    fn again_serially(&mut self, why: &str, kind: brrrty_js::serial::Why) -> RuntimeFailure {
        debug_assert_eq!(self.phase, Phase::Calls, "{why}");
        if trace() {
            eprintln!("note: the build is made again, one page at a time: {why}");
        }
        brrrty_js::serial::request(&self.root, kind);
        let mut f = self.fail(&format!(
            "{why}, so the pages are rendered one at a time in 11ty's order"
        ));
        f.again = true;
        self.failed = Some(f.clone());
        f
    }

    /// Why the order check has to say what the pages show of the lists the config keeps, if it
    /// has to: one changed, or the worker saw what the last check didn't (`unchecked`, in its words).
    /// With it, whether that is all it takes for no later build to leave the check out
    /// ([`brrrty_js::order_check::decided`]): only the check tells whether a page shows a change.
    /// It also keeps which functions were called, and what lists they gave, for the record.
    fn kept_lists_change(&mut self) -> Result<Option<(String, bool)>, RuntimeFailure> {
        // A call that was given none may have changed one, and no reply told. A list that only
        // loops show is followed by no render at all.
        let text = op_text("keptListsChange", |t| {
            let renders: Vec<u64> = self.lent.renders.iter().copied().collect();
            let _ = write!(t, ",\"renders\":{}", json!(renders));
        });
        // Not `request`, which has the replays make it too.
        let frame = self.exchange(&text, None, "the lists the config keeps")?;
        let changed = matches!(frame.value(), Some(Value::Bool(true)));
        let called = frame.head.get("called").and_then(Json::as_array);
        // Handles are small whole numbers.
        let called = called.into_iter().flatten().filter_map(Json::as_u64);
        let lists = frame.head.get("lists").and_then(Json::as_array);
        let lists = lists.into_iter().flatten().filter_map(Json::as_str);
        let calls = brrrty_js::order_check::Calls {
            functions: called.collect(),
            lists: lists.map(str::to_string).collect(),
        };
        brrrty_js::order_check::set_called(&self.root, calls);
        let new = frame.head.get("unchecked").and_then(Json::as_str);
        let relied = frame.head.get("relied").and_then(Json::as_str);
        self.relied_changed = relied.map(str::to_string);
        Ok(if self.lent.follows_order() || changed {
            let why = "a list that a filter of the config keeps between pages changes";
            Some((why.to_string(), true))
        } else {
            // The last call before this one, or one whose reply couldn't say so.
            new.map(|why| (why.to_string(), false))
        })
    }

    /// What the config's `eleventy.after` handlers read that the renders changed, if anything.
    fn noted_by_renders(&mut self) -> Result<Option<Arc<crate::replay::Noted>>, RuntimeFailure> {
        // Not `request`, which has the replays make it too.
        let what = "what the `eleventy.after` handlers read";
        let frame = self.exchange(&op_text("noted", |_| {}), None, what)?;
        let noted = crate::replay::Noted::new(&frame.body);
        Ok((!noted.names.is_empty()).then(|| Arc::new(noted)))
    }

    /// Have the `eleventy.after` handlers run with a warning that names what they read. Fills in the
    /// places that aren't known.
    fn warn_after(&mut self, of: &mut [Unsure]) -> Result<(), RuntimeFailure> {
        if of.is_empty() {
            return Ok(());
        }
        let text = op_text("unsureAfter", |t| {
            let of: Vec<_> = (of.iter())
                .map(|u| json!([u.handler, u.name, u.place]))
                .collect();
            let _ = write!(t, ",\"of\":{}", json!(of));
        });
        let frame = self.exchange(&text, None, "an `eleventy.after` handler")?;
        if let Some(Value::Array(places)) = frame.value() {
            for (u, place) in of.iter_mut().zip(places.iter()) {
                if let Value::String(place) = place {
                    u.place = Some(place.to_string());
                }
            }
        }
        Ok(())
    }

    /// The build left the order check out and needs it: it has to be made again.
    fn again_with_check(&mut self, why: &str) -> RuntimeFailure {
        if let Some(f) = self.failed.as_ref().filter(|f| f.again) {
            return f.clone();
        }
        debug_assert_eq!(self.phase, Phase::Calls, "{why}");
        if trace() {
            eprintln!("note: the build is made again with the order check: {why}");
        }
        let mut f = self.fail(&format!("{why}, so the order check has to run"));
        f.again = true;
        self.failed = Some(f.clone());
        f
    }

    /// The worker can't go on: say why, with Node's exit status when it
    /// exited, and the last lines of its stderr.
    pub(crate) fn fail(&mut self, why: &str) -> RuntimeFailure {
        // Once the build is to be made again, that is what every later failure says: a call that
        // was waiting finds Node gone, and whoever learned of the restart may not have passed it on.
        if let Some(f) = self.failed.as_ref().filter(|f| f.again) {
            return f.clone();
        }
        drop(locked(&self.mux.stdin).take());
        let deadline = Instant::now() + Duration::from_secs(2);
        let status = loop {
            let mut child = locked(&self.mux.child);
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => {
                    drop(child);
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    let _ = child.kill();
                    break child.wait().ok();
                }
            }
        };
        self.stop_group();
        self.finish_stderr();
        let message = match status {
            Some(s) => match (s.code(), signal_of(&s)) {
                (Some(code), _) => format!("Node exited with status {code} ({why})"),
                (None, Some(sig)) => format!("Node was killed by signal {sig} ({why})"),
                _ => why.to_string(),
            },
            None => why.to_string(),
        };
        let stopped = STOPPING.load(std::sync::atomic::Ordering::SeqCst);
        let message = if stopped {
            "Brrrty was stopped, and stopped Node with it".to_string()
        } else {
            message
        };
        let failure = RuntimeFailure {
            stopped,
            again: false,
            message,
            stderr_tail: self
                .stderr_tail
                .lock()
                .map(|t| t.iter().cloned().collect())
                .unwrap_or_default(),
        };
        self.failed = Some(failure.clone());
        failure
    }

    /// Stop Node at once (the replay check, at a difference).
    pub(crate) fn stop(&mut self) {
        {
            let mut child = locked(&self.mux.child);
            let _ = child.kill();
            let _ = child.wait();
        }
        self.stop_group();
        if self.failed.is_none() {
            self.failed = Some(RuntimeFailure {
                message: "the replay check stopped its Node".into(),
                stderr_tail: Vec::new(),
                stopped: false,
                again: false,
            });
        }
    }

    /// Kill what is left of Node's process group: processes the site's
    /// code started and left running. One started in a session of its
    /// own (`detached`) is out of reach and keeps running, as under 11ty.
    fn stop_group(&mut self) {
        #[cfg(unix)]
        kill_group(self.pid);
        live(self.pid, false);
    }

    /// Node has said it is done (see `lastWords` in the worker): kill it, and let a thread wait
    /// until the system has its memory back. Whether there is one.
    fn leave(&self) -> bool {
        #[cfg(unix)]
        kill_group(self.pid);
        let mux = self.mux.clone();
        let waits = std::thread::Builder::new()
            .name("brrrty-node-end".into())
            .spawn(move || drop(locked(&mux.child).wait()));
        if waits.is_ok() && std::env::var_os("BRRRTY_JS_TRACE").is_some() {
            eprintln!("note: Node was done, and wasn't waited for");
        }
        waits.is_ok()
    }

    /// Wait briefly for the rest of Node's stderr, then stop waiting: a
    /// process Node started may hold it open for as long as it runs.
    fn finish_stderr(&mut self) {
        if let Some(t) = self.stderr_thread.take() {
            let deadline = Instant::now() + STDERR_GRACE;
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }

    fn shown(&self, file: &Path) -> String {
        file.strip_prefix(&self.root)
            .unwrap_or(file)
            .display()
            .to_string()
    }
}

/// The filters for requests that run computed data: the worker's own.
fn no_filters() -> impl FnMut(&str, &[Value]) -> Result<Value, String> {
    |name: &str, _: &[Value]| {
        Err(format!(
            "calls `this.{name}` where Brrrty has no filters to run it"
        ))
    }
}

fn close_request(page: PageId) -> Request<'static> {
    let text = op_text("pageClose", |t| {
        let _ = write!(t, ",\"page\":{}", page.0);
    });
    Request {
        one_way: true,
        ..Request::new("pageClose", text)
    }
}

fn call_request(
    page: PageId,
    f: FnHandle,
    set: Option<&str>,
    hook: Option<Hook<'_>>,
    late: LateReads,
) -> Request<'static> {
    let text = op_text("pageCall", |t| {
        let _ = write!(t, ",\"page\":{},\"handle\":{},\"set\":", page.0, f.0);
        match set {
            Some(key) => crate::wire::string(t, key),
            None => t.push_str("null"),
        }
        match brrrty_js::traps::follows_writes() {
            FollowWrites::No => {}
            FollowWrites::Note => t.push_str(",\"writes\":\"note\""),
            FollowWrites::Send => t.push_str(",\"writes\":\"all\""),
            FollowWrites::Add => t.push_str(",\"writes\":\"add\""),
        }
        if let Some(page) = brrrty_js::traps::computed_page() {
            let _ = write!(t, "{}{page}", crate::replay::AT);
        }
        let mine = brrrty_js::traps::own_keys();
        if set.is_some() && !mine.is_empty() {
            t.push_str(",\"mine\":[");
            for (i, key) in mine.iter().enumerate() {
                if i > 0 {
                    t.push(',');
                }
                crate::wire::string(t, key);
            }
            t.push(']');
        }
        t.push_str(match late {
            LateReads::No => "",
            LateReads::Start => ",\"late\":\"start\"",
            LateReads::Steps => ",\"late\":\"steps\"",
            LateReads::Later => ",\"late\":\"later\"",
        });
        if let Some(h) = hook {
            t.push_str(",\"hook\":{\"ext\":");
            crate::wire::string(t, h.ext);
            t.push_str(",\"path\":");
            crate::wire::string(t, &h.file.to_string_lossy());
            t.push('}');
        }
    });
    Request {
        handle: Some(f.0),
        ..Request::new("pageCall", text)
    }
}

fn vars_request(page: PageId, f: FnHandle, keys: &[String]) -> Request<'static> {
    let text = op_text("pageVars", |t| {
        let _ = write!(t, ",\"page\":{},\"handle\":{},\"keys\":", page.0, f.0);
        crate::wire::strings(t, keys);
    });
    Request {
        handle: Some(f.0),
        ..Request::new("pageVars", text)
    }
}

/// `{"op":"<op>"` and the fields `rest` writes, closed.
fn op_text(op: &str, rest: impl FnOnce(&mut String)) -> String {
    let mut t = String::with_capacity(96);
    let _ = write!(t, "{{\"op\":\"{op}\"");
    rest(&mut t);
    t.push('}');
    t
}

/// Whether a refused call's `wrote` tells of any change (see [`Worker::wrote_to`]): a render's always
/// says, a change or not.
fn wrote_any(wrote: &Json) -> bool {
    let some = |key: &str| {
        let list = wrote.get(key).and_then(Json::as_array);
        list.is_none_or(|l| !l.is_empty())
    };
    !wrote.is_null()
        && (some("ids")
            || some("dates")
            || wrote.get("other").and_then(Json::as_bool) != Some(false))
}

/// `[[key, why], ...]` as JSON text.
fn pairs(out: &mut String, traps: &[(String, String)]) {
    out.push('[');
    for (i, (k, why)) in traps.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        crate::wire::string(out, k);
        out.push(',');
        crate::wire::string(out, why);
        out.push(']');
    }
    out.push(']');
}

fn unit(r: JsResult<Decoded>) -> JsResult<()> {
    match r {
        JsResult::Ok(_) => JsResult::Ok(()),
        JsResult::Thrown(e) => JsResult::Thrown(e),
        JsResult::Refused(r) => JsResult::Refused(r),
        JsResult::Failed(f) => JsResult::Failed(f),
    }
}

impl Worker {
    /// `templateLoad`: a JavaScript template or layout, or with `custom` (extension, content) a
    /// file of a custom extension.
    fn load_template_as(
        &mut self,
        file: &Path,
        layout: bool,
        custom: Option<(&str, &str)>,
    ) -> JsResult<LoadedTemplate> {
        let what = self.shown(file);
        let text = op_text("templateLoad", |t| {
            t.push_str(",\"path\":");
            crate::wire::string(t, &file.to_string_lossy());
            let _ = write!(t, ",\"layout\":{layout}");
            if let Some((ext, content)) = custom {
                t.push_str(",\"custom\":{\"ext\":");
                crate::wire::string(t, ext);
                t.push_str(",\"content\":");
                crate::wire::string(t, content);
                t.push('}');
            }
        });
        self.last_template = None;
        let r = self.request(
            Request {
                path: Some(file),
                custom: custom.map(|(ext, _)| ext),
                ..Request::new("templateLoad", text)
            },
            &what,
        );
        match r {
            JsResult::Ok(data) => match self.last_template {
                Some((id, own_text, load)) => JsResult::Ok(LoadedTemplate {
                    id: TemplateId(id),
                    data,
                    own_text,
                    load,
                }),
                None => JsResult::Failed(self.fail("templateLoad gave no template id")),
            },
            JsResult::Thrown(e) => JsResult::Thrown(e),
            JsResult::Refused(r) => JsResult::Refused(r),
            JsResult::Failed(f) => JsResult::Failed(f),
        }
    }
}

impl Worker {
    /// The names the worker says `f` reads of `what`.
    fn names_read(&mut self, f: FnHandle, what: &str) -> Option<Vec<String>> {
        texts(&self.what_read(f, what)?)
    }

    fn what_read(&mut self, f: FnHandle, what: &str) -> Option<Value> {
        let text = op_text("isPure", |t| {
            let _ = write!(t, ",\"handle\":{},\"{what}\":true", f.0);
        });
        let JsResult::Ok(d) = self.request(Request::new("isPure", text), "what a function reads")
        else {
            return None;
        };
        Some(d.value)
    }
}

/// The texts of `v`, a list of them.
fn texts(v: &Value) -> Option<Vec<String>> {
    let Value::Array(texts) = v else { return None };
    let text = |v: &Value| {
        let Value::String(s) = v else { return None };
        Some(s.to_string())
    };
    texts.iter().map(text).collect()
}

impl JsRuntime for Worker {
    fn set_argument(&mut self, arg: &Value) -> JsResult<()> {
        let text = op_text("setArg", |t| {
            let _ = write!(t, ",\"value\":{}", encode(arg));
        });
        unit(self.request(Request::new("setArg", text), "the data argument"))
    }

    fn load(&mut self, file: &Path, call: bool) -> JsResult<Decoded> {
        let what = self.shown(file);
        let key = (call, file.to_path_buf());
        // The worker says `same` when the value is the one it sent last
        // time for this file, and the decoded value is used again: equal
        // data, and the same objects, which Brrrty compares cheaply.
        self.earlier = self.last_loaded.get(&key).cloned();
        // What a module exports as it is (no function to call, no getter)
        // is the same every time: one request, however many templates the
        // file applies to.
        if self.fixed.contains(&key)
            && let Some(d) = self.earlier.take()
        {
            return JsResult::Ok(d);
        }
        let text = op_text("load", |t| {
            t.push_str(",\"path\":");
            crate::wire::string(t, &file.to_string_lossy());
            let _ = write!(t, ",\"call\":{call}");
            // (The replay check's workers have no such texts.)
            if !self.order_check {
                t.push_str(",\"keep\":true");
            }
        });
        let r = self.request(
            Request {
                path: Some(file),
                ..Request::new("load", text)
            },
            &what,
        );
        if let JsResult::Ok(d) = &r {
            if self.last_fixed {
                self.fixed.insert(key.clone());
            }
            if let Some(own) = self.last_own.take() {
                self.table.own.keep(&d.value, own);
            }
            self.last_loaded.insert(key, d.clone());
        }
        r
    }

    fn waited(&self, file: &Path) -> DataWait {
        self.waited.get(file).copied().unwrap_or_default()
    }

    fn made_anew(&self, file: &Path) -> bool {
        self.made_anew.contains(file)
    }

    /// Evaluate the `---js` front matter `code` of `file` the way 11ty 3 does.
    fn front_matter(&mut self, code: &str, file: &Path, input_path: &str) -> JsResult<Decoded> {
        let what = self.shown(file);
        let text = op_text("frontMatter", |t| {
            t.push_str(",\"code\":");
            crate::wire::string(t, code);
            t.push_str(",\"path\":");
            crate::wire::string(t, &file.to_string_lossy());
            t.push_str(",\"inputPath\":");
            crate::wire::string(t, input_path);
        });
        self.earlier = None;
        self.request(Request::new("frontMatter", text), &what)
    }

    fn scope_open(&mut self, id: u64, data: &Value) -> JsResult<()> {
        // The data goes the way a render's does: the page's own object in
        // place, what it holds (the collections, shared by every page) as
        // references the worker has seen; a guarded `collections` may cross.
        let mut added = Added::default();
        let mut text = String::with_capacity(1024);
        let _ = write!(text, "{{\"op\":\"scopeOpen\",\"sid\":{id},\"data\":");
        if let Err(why) = self.table.page_data(data, true, &mut text, &mut added) {
            return JsResult::Refused(Refusal::new(why));
        }
        text.push('}');
        self.earlier = None;
        let req = Request {
            added,
            ..Request::new("scopeOpen", text)
        };
        unit(self.request(req, "a page's data"))
    }

    fn scope_close(&mut self, id: u64) -> JsResult<()> {
        let text = op_text("scopeClose", |t| {
            let _ = write!(t, ",\"sid\":{id}");
        });
        self.earlier = None;
        unit(self.request(Request::new("scopeClose", text), "a page's data"))
    }

    fn eval_setup(&mut self, id: u64, key: &str, file: &str, code: &str) -> JsResult<Decoded> {
        let mut text = String::with_capacity(256);
        let _ = write!(text, "{{\"op\":\"evalSetup\",\"sid\":{id},\"key\":");
        crate::wire::string(&mut text, key);
        text.push_str(",\"file\":");
        crate::wire::string(&mut text, file);
        text.push_str(",\"code\":");
        crate::wire::string(&mut text, code);
        text.push('}');
        self.earlier = None;
        self.request(Request::new("evalSetup", text), "a webc:setup script")
    }

    fn eval_expression(
        &mut self,
        id: u64,
        mode: ExprMode,
        code: &str,
        local: &Value,
        under: &Value,
        setup: Option<&str>,
    ) -> JsResult<Decoded> {
        let mut added = Added::default();
        let mut text = String::with_capacity(256);
        let _ = write!(
            text,
            "{{\"op\":\"evalExpr\",\"sid\":{id},\"pageData\":{},\"typeJs\":{},\"code\":",
            mode.page_data, mode.type_js
        );
        crate::wire::string(&mut text, code);
        text.push_str(",\"scope\":");
        if let Err(why) = self.table.argument(local, false, &mut text, &mut added) {
            return JsResult::Refused(Refusal::new(why));
        }
        text.push_str(",\"under\":");
        if let Err(why) = self.table.argument(under, false, &mut text, &mut added) {
            return JsResult::Refused(Refusal::new(why));
        }
        if let Some(key) = setup {
            text.push_str(",\"setup\":");
            crate::wire::string(&mut text, key);
        }
        text.push('}');
        self.earlier = None;
        let req = Request {
            added,
            ..Request::new("evalExpr", text)
        };
        self.request(req, "an expression")
    }

    /// The YAML front matter `text` of `file`, parsed by the config's `engines.yaml.parse`.
    fn front_matter_yaml(
        &mut self,
        text: &str,
        file: &Path,
        input_path: &str,
    ) -> JsResult<Decoded> {
        let what = self.shown(file);
        let op = op_text("frontMatterYaml", |t| {
            t.push_str(",\"text\":");
            crate::wire::string(t, text);
            t.push_str(",\"path\":");
            crate::wire::string(t, &file.to_string_lossy());
            t.push_str(",\"inputPath\":");
            crate::wire::string(t, input_path);
        });
        self.earlier = None;
        self.request(Request::new("frontMatterYaml", op), &what)
    }

    fn load_config(&mut self, file: &Path) -> JsResult<Decoded> {
        let what = self.shown(file);
        let cli = self.cli_dirs.clone();
        let text = op_text("configLoad", |t| {
            t.push_str(",\"path\":");
            crate::wire::string(t, &file.to_string_lossy());
            // The replay check's workers are to find what this one compiled.
            let _ = write!(t, ",\"keep\":{}", self.boot.is_some());
            // Not when Node starts: it may start before the build knows this (see [`Waiting`]). The
            // replay check's workers are sent this same request.
            let keeps_state = brrrty_js::serial::keeps_state(&self.root);
            let _ = write!(t, ",\"keepsState\":{keeps_state}");
            let (item, data) = (KEPT_ITEM_KEYS, KEPT_DATA_KEYS);
            let _ = write!(t, ",\"kept\":[{item:?},{data:?}]");
            t.push_str(",\"cli\":{");
            let mut first = true;
            for (key, v) in [("input", &cli.0), ("output", &cli.1)] {
                if let Some(v) = v {
                    if !first {
                        t.push(',');
                    }
                    first = false;
                    crate::wire::string(t, key);
                    t.push(':');
                    crate::wire::string(t, v);
                }
            }
            t.push('}');
        });
        self.earlier = None;
        self.request(
            Request {
                path: Some(file),
                ..Request::new("configLoad", text)
            },
            &what,
        )
    }

    fn skips_check(&mut self, f: FnHandle) -> bool {
        // Without the check nothing is run again, so nothing is left out of it.
        if !self.order_check {
            return false;
        }
        let text = op_text("isPure", |t| {
            let _ = write!(t, ",\"handle\":{},\"transform\":true", f.0);
        });
        match self.request(Request::new("isPure", text), "a transform's purity") {
            JsResult::Ok(d) => matches!(d.value, Value::Bool(true)),
            _ => false,
        }
    }

    fn checks_order(&self) -> bool {
        self.order_check
    }

    fn pages_begin(&mut self) {
        let text = op_text("isPure", |t| t.push_str(",\"settle\":true"));
        // A worker that stopped says so at the next call.
        let _ = self.request(Request::new("isPure", text), "what code the pages may meet");
    }

    fn reads_of_this(&mut self, f: FnHandle) -> Option<ThisReads> {
        // The names alone, or with the arguments it takes keys from (see `repeatable` in pure.mjs).
        let value = self.what_read(f, "ofThis")?;
        let Value::Object(reads) = &value else {
            return Some(ThisReads {
                names: texts(&value)?,
                ..ThisReads::default()
            });
        };
        let Value::Array(keys) = reads.get("keys")? else {
            return None;
        };
        let at = |v: &Value| {
            let Value::Number(n) = v else { return None };
            Some(*n as usize)
        };
        Some(ThisReads {
            names: texts(reads.get("names")?)?,
            keys: keys.iter().map(at).collect::<Option<_>>()?,
            not: texts(reads.get("not")?)?.into_iter().collect(),
        })
    }

    fn reads_of_ctx(&mut self, f: FnHandle) -> Option<Vec<String>> {
        self.names_read(f, "ofCtx")
    }

    fn plain_tree(&mut self, f: FnHandle) -> Option<Value> {
        let text = op_text("isPure", |t| {
            let _ = write!(t, ",\"handle\":{},\"tree\":true", f.0);
        });
        let JsResult::Ok(d) = self.request(Request::new("isPure", text), "a function's text")
        else {
            return None;
        };
        matches!(d.value, Value::Array(_)).then_some(d.value)
    }

    fn only_gives_json(&mut self, f: FnHandle) -> bool {
        matches!(self.what_read(f, "onlyJson"), Some(Value::Bool(true)))
    }

    fn print_of(&mut self, f: FnHandle, dated: bool) -> Option<String> {
        let what = if dated { "datedPrint" } else { "print" };
        let Value::String(print) = self.what_read(f, what)? else {
            return None;
        };
        Some(print.to_string())
    }

    fn proof_takes_safe_strings(&mut self) -> bool {
        let text = op_text("isPure", |t| t.push_str(",\"safeStrings\":true"));
        let reply = self.request(Request::new("isPure", text), "Nunjucks's `SafeString`");
        matches!(reply, JsResult::Ok(d) if matches!(d.value, Value::Bool(true)))
    }

    fn purity(&mut self, f: FnHandle, prove: bool) -> Purity {
        let text = op_text("isPure", |t| {
            let _ = write!(t, ",\"handle\":{},\"prove\":{prove}", f.0);
        });
        let JsResult::Ok(d) = self.request(Request::new("isPure", text), "a function's purity")
        else {
            return Purity::Unknown;
        };
        if prove
            && (matches!(d.value, Value::Bool(true))
                || matches!(&d.value, Value::String(s) if &**s == "dates"))
        {
            self.proven_late.insert(f);
        }
        if matches!(d.value, Value::Bool(true)) {
            Purity::Proven
        } else if matches!(&d.value, Value::String(s) if &**s == "declared") {
            Purity::Declared
        } else if matches!(&d.value, Value::String(s) if &**s == "unproven") {
            Purity::Unproven
        } else if matches!(&d.value, Value::String(s) if &**s == "dates") {
            Purity::ProvenDates
        } else if matches!(&d.value, Value::String(s) if &**s == "lookup") {
            Purity::LooksUp
        } else {
            Purity::Unknown
        }
    }

    fn call(
        &mut self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
    ) -> JsResult<Decoded> {
        let op = Op::Call {
            f,
            this,
            args,
            settle,
        };
        self.one(op, &mut no_filters())
    }

    fn begin(&mut self, op: Op<'_>, filters: &mut FilterCall<'_>) -> Begun {
        let (reqs, shape, page, what) = match self.op_requests(op) {
            Ok(r) => r,
            Err(why) => {
                return Begun::Done(Finished::Results {
                    results: vec![JsResult::Refused(Refusal::new(why))],
                    page: None,
                });
            }
        };
        if !Worker::fits(&reqs) {
            // Too much to send ahead of the first reply: one part at a
            // time, here.
            let results = self.requests(reqs, what, filters);
            let done = Done {
                sent: Vec::new(),
                frames: Vec::new(),
                asked: Vec::new(),
                failure: None,
                what: what.to_string(),
                shape,
                page,
                waited: Duration::ZERO,
            };
            return Begun::Done(self.shaped(done, results));
        }
        match self.send(reqs, what, shape, page) {
            Ok(ticket) => Begun::Sent(Box::new(ticket)),
            Err(f) => Begun::Done(Finished::Results {
                results: vec![JsResult::Failed(f)],
                page: None,
            }),
        }
    }

    fn finish(&mut self, waited: Waited) -> Finished {
        match waited.0.downcast::<Done>() {
            Ok(done) => self.settle(*done),
            Err(_) => Finished::Results {
                results: vec![JsResult::Failed(
                    self.fail("replies that aren't this worker's"),
                )],
                page: None,
            },
        }
    }

    fn page_open(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
    ) -> JsResult<PageId> {
        let (page, open) = match self.open_request(data, traps, defaults, false) {
            Ok(r) => r,
            Err(why) => return JsResult::Refused(Refusal::new(why)),
        };
        match self.request(open, "a page's data") {
            JsResult::Ok(_) => JsResult::Ok(PageId(page.0)),
            JsResult::Thrown(e) => JsResult::Thrown(e),
            JsResult::Refused(r) => JsResult::Refused(r),
            JsResult::Failed(f) => JsResult::Failed(f),
        }
    }

    fn page_vars(&mut self, page: PageId, f: FnHandle, keys: &[String]) -> JsResult<Vec<String>> {
        let r = self.request(vars_request(page, f, keys), "a computed data function");
        match r {
            JsResult::Ok(d) => match strings(&d.value) {
                Some(list) => JsResult::Ok(list),
                None => JsResult::Failed(self.fail(&format!("pageVars gave {:?}", d.value))),
            },
            JsResult::Thrown(e) => JsResult::Thrown(e),
            JsResult::Refused(r) => JsResult::Refused(r),
            JsResult::Failed(f) => JsResult::Failed(f),
        }
    }

    fn page_call(&mut self, page: PageId, f: FnHandle, set: Option<&str>) -> JsResult<Decoded> {
        let late = brrrty_js::traps::late_reads();
        self.request(
            call_request(page, f, set, None, late),
            "a computed data function",
        )
    }

    fn page_set(&mut self, page: PageId, key: &str, value: &Value) -> JsResult<()> {
        let mut added = Added::default();
        let mut text = String::with_capacity(128);
        let _ = write!(text, "{{\"op\":\"pageSet\",\"page\":{},\"key\":", page.0);
        crate::wire::string(&mut text, key);
        text.push_str(",\"value\":");
        if let Err(why) = self.table.argument(value, false, &mut text, &mut added) {
            return JsResult::Refused(Refusal::new(why));
        }
        text.push('}');
        unit(self.request(
            Request {
                added,
                ..Request::new("pageSet", text)
            },
            "a page's data",
        ))
    }

    fn page_close(&mut self, page: PageId) {
        // Nothing comes back from it.
        let _ = self.requests(
            vec![close_request(page)],
            "a page's data",
            &mut no_filters(),
        );
    }

    fn page_once(
        &mut self,
        data: &Value,
        traps: &[(String, String)],
        defaults: &[String],
        f: FnHandle,
    ) -> JsResult<Decoded> {
        let op = Op::PageOnce {
            data,
            traps,
            defaults,
            f,
            hook: None,
        };
        self.one(op, &mut no_filters())
    }

    fn page_run(&mut self, page: PageId, steps: &[PageStep<'_>]) -> Vec<JsResult<Decoded>> {
        let filters = self.filters.clone();
        self.now(
            Op::PageRun { page, steps },
            &mut |name: &str, args: &[Value]| match &filters {
                Some(f) => f(name, args),
                None => Err(format!(
                    "calls `this.{name}` where Brrrty has no filters to run it"
                )),
            },
        )
    }

    fn loads_changed(&mut self) -> JsResult<Vec<(PathBuf, Decoded)>> {
        self.global_end = self.load_log.len();
        let d = match self.request(
            Request::new("loadsChanged", op_text("loadsChanged", |_| {})),
            "the data files",
        ) {
            JsResult::Ok(d) => d,
            JsResult::Thrown(e) => return JsResult::Thrown(e),
            JsResult::Refused(r) => return JsResult::Refused(r),
            JsResult::Failed(f) => return JsResult::Failed(f),
        };
        let Value::Array(items) = &d.value else {
            return JsResult::Failed(self.fail("loadsChanged gave something other than a list"));
        };
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let (Value::String(p), value) = (item.get("path"), item.get("value")) else {
                return JsResult::Failed(self.fail("loadsChanged gave an item without a path"));
            };
            let under = |at: &[PathPart]| -> Option<Vec<PathPart>> {
                match at {
                    [PathPart::Index(j), PathPart::Key(k), rest @ ..]
                        if *j == i && k == "value" =>
                    {
                        Some(rest.to_vec())
                    }
                    _ => None,
                }
            };
            out.push((
                PathBuf::from(&*p),
                Decoded {
                    value,
                    functions: d
                        .functions
                        .iter()
                        .filter_map(|(at, h)| under(at).map(|a| (a, *h)))
                        .collect(),
                    refused: d
                        .refused
                        .iter()
                        .filter_map(|(at, w)| under(at).map(|a| (a, w.clone())))
                        .collect(),
                    safe: false,
                    buffer: false,
                    kept: false,
                },
            ));
        }
        JsResult::Ok(out)
    }

    fn begin_calls(&mut self) -> JsResult<()> {
        self.load_missed = match self.missed_files(false) {
            Ok((m, _)) => m,
            Err(f) => return JsResult::Failed(f),
        };
        // Without the check there are no replays to compare the `eleventy.after` handlers' state with.
        let begin = op_text("callsBegin", |t| {
            let _ = write!(t, ",\"compares\":{}", self.order_check);
            if let Some(checked) = brrrty_js::order_check::checked(&self.root) {
                let _ = write!(t, ",\"checked\":{}", json!(checked.functions));
                let _ = write!(t, ",\"lists\":{}", json!(checked.lists));
            }
        });
        let frame = match self.exchange(&begin, None, "the data files") {
            Ok(f) => f,
            Err(f) => return JsResult::Failed(f),
        };
        let head = &frame.head;
        self.load_handles = head.get("handles").and_then(Json::as_u64).unwrap_or(0);
        self.frozen = head.get("exports").and_then(Json::as_str) == Some("frozen");
        self.walks = head.get("walks").and_then(Json::as_str).map(str::to_string);
        self.table.load_handles = Some(u32::try_from(self.load_handles).unwrap_or(u32::MAX));
        self.phase = Phase::Calls;
        if trace() {
            self.trace("the data files loaded");
            match self.exports_frozen() {
                Ok(()) => {
                    eprintln!("note: the data files' values are frozen while pages call functions")
                }
                Err(why) => {
                    eprintln!("note: the data files' values are walked after every call ({why})")
                }
            }
        }
        let changed: Vec<&str> = head
            .get("changed")
            .and_then(Json::as_array)
            .map(|a| a.iter().filter_map(Json::as_str).collect())
            .unwrap_or_default();
        if !changed.is_empty() {
            return JsResult::Refused(Refusal {
                why: format!(
                    "the data {} {} gave changed while template and directory data files loaded; 11ty's pages see it as it was when each page was placed, which depends on the order 11ty loads them",
                    if changed.len() == 1 { "file" } else { "files" },
                    changed.join(", ")
                ),
                impure: true,
            });
        }
        if head.get("protos").and_then(Json::as_bool) == Some(true) {
            return JsResult::Refused(Refusal {
                why: format!(
                    "{} changes one of JavaScript's built-in prototypes (`Array.prototype` and the like), which 11ty's templates use and Brrrty's don't",
                    match head.get("protoFile").and_then(Json::as_str) {
                        Some(f) => format!("the data file {f}"),
                        None => "a JavaScript data file".to_string(),
                    }
                ),
                impure: true,
            });
        }
        // Template and directory data files and templates load in an order
        // of 11ty's own: with any, the check runs even when no page calls
        // a function, so it starts now.
        // (The config's own setup requests are in the log too: they're not loads of those.)
        if self.load_log[self.global_end.min(self.load_log.len())..]
            .iter()
            .any(|r| matches!(r.kind, LoadKind::Template | LoadKind::Data))
        {
            self.start_replays();
        }
        JsResult::Ok(())
    }

    fn set_filters(&mut self, filters: Filters) {
        *locked(&self.mux.writes) = Some(filters.clone());
        self.filters = Some(filters);
    }

    fn template_setup(
        &mut self,
        filters: &[String],
        node: &[(String, u32)],
        bundles: &[String],
        twins: &brrrty_js::runtime::Twins,
    ) -> JsResult<()> {
        let text = op_text("templateSetup", |t| {
            t.push_str(",\"filters\":");
            crate::wire::strings(t, filters);
            // The config's own filters, which Node runs itself.
            t.push_str(",\"node\":[");
            for (i, (name, handle)) in node.iter().enumerate() {
                if i > 0 {
                    t.push(',');
                }
                t.push('[');
                crate::wire::string(t, name);
                let _ = write!(t, ",{handle}]");
            }
            t.push(']');
            t.push_str(",\"bundles\":");
            crate::wire::strings(t, bundles);
            t.push_str(",\"twins\":");
            crate::wire::strings(t, &twins.names);
            t.push_str(",\"pathPrefix\":");
            crate::wire::string(t, &twins.path_prefix);
        });
        unit(self.request(
            Request::new("templateSetup", text),
            "the JavaScript templates' setup",
        ))
    }

    fn markdown_setup(&mut self, library: FnHandle) -> JsResult<()> {
        let text = op_text("markdownSetup", |t| {
            let _ = write!(t, ",\"handle\":{}", library.0);
        });
        let set_up = unit(self.request(
            Request::new("markdownSetup", text),
            "the markdown library's setup",
        ));
        // The replay check's workers set their library up too, with this request. Only then can
        // they do without the renders, which 11ty makes as one library: a library that no request
        // sets up is set up by the first render, and a filter that shares it depends on that.
        if matches!(set_up, JsResult::Ok(())) {
            self.replay_exempt.insert(library.0);
        }
        set_up
    }

    fn load_template(&mut self, file: &Path, layout: bool) -> JsResult<LoadedTemplate> {
        self.load_template_as(file, layout, None)
    }

    fn load_custom_template(
        &mut self,
        file: &Path,
        ext: &str,
        content: &str,
        layout: bool,
    ) -> JsResult<LoadedTemplate> {
        self.load_template_as(file, layout, Some((ext, content)))
    }

    fn render(
        &mut self,
        template: TemplateId,
        data: &Value,
        first: Option<&Value>,
        traps: &[(String, String)],
        filters: &mut FilterCall<'_>,
    ) -> JsResult<Decoded> {
        let op = Op::Render {
            template,
            data,
            first,
            traps,
        };
        self.one(op, filters)
    }

    fn render_string(
        &mut self,
        ext: &str,
        file: &Path,
        content: Contents<'_>,
        data: &Value,
        traps: &[(String, String)],
        permalink: bool,
        filters: &mut FilterCall<'_>,
    ) -> JsResult<Decoded> {
        let op = Op::RenderString {
            ext,
            file,
            content,
            data,
            traps,
            permalink,
        };
        self.one(op, filters)
    }

    fn data_done(&mut self) {
        if self.serial || !self.order_check {
            return;
        }
        let early = self.replay_so_far(Vec::new()).map(|(n, _)| n);
        note_early(early, "pages");
    }

    fn computed_waited(&self) -> bool {
        self.computed_waited
    }

    fn computed_read_late(&self) -> bool {
        self.computed_read_late
    }

    fn starts_again(&mut self, orders: Vec<Vec<usize>>) {
        self.starts_again = Some(Arc::new(orders));
    }

    fn starts(&mut self, orders: Vec<Vec<usize>>) {
        if trace() {
            eprintln!(
                "note: the order check starts the computed functions in {} orders",
                orders.len()
            );
        }
        self.starts = Some(Arc::new(orders));
    }

    fn item_write_seen(&mut self, why: &str) -> JsResult<Decoded> {
        let text = op_text("dropSeen", |t| {
            let _ = write!(t, ",\"why\":{}", json!(why));
        });
        let what = "a property a function sets on a collection item";
        // Not `request`, which has the replays make it too.
        match self.exchange(&text, None, what) {
            Ok(frame) => self.interpret(frame, what),
            Err(f) => JsResult::Failed(f),
        }
    }

    fn returned_changed(&mut self) -> JsResult<Vec<(String, String)>> {
        let text = op_text("returnedChanged", |_| {});
        // Not `request`, which has the replays make it too.
        let what = "what the computed functions returned";
        let frame = match self.exchange(&text, None, what) {
            Ok(frame) => frame,
            Err(f) => return JsResult::Failed(f),
        };
        let text = |v: &Value| match v {
            Value::String(s) => Some(s.to_string()),
            // value-wildcard-ok: the worker sends text here.
            _ => None,
        };
        let pair = |v: &Value| match v {
            Value::Array(p) => Some((text(p.first()?)?, text(p.get(1)?)?)),
            // value-wildcard-ok: each entry is a pair.
            _ => None,
        };
        match frame.value() {
            Some(Value::Array(l)) => JsResult::Ok(l.iter().filter_map(pair).collect()),
            // value-wildcard-ok: the worker sends a list.
            _ => JsResult::Ok(Vec::new()),
        }
    }

    fn contents_done(&mut self) {
        // Every page's content is there, so a layout's call is sent it before it runs. A call
        // made without it would be made again, and 11ty makes one (brrrty#1454).
        self.table.wants_content = true;
        // Rendered one page after another, the replay takes a page's content and layouts
        // together.
        if self.serial || !self.order_check {
            return;
        }
        self.contents_end = Some(self.next_id);
        let early = self.replay_so_far(Vec::new()).map(|(n, _)| n);
        note_early(early, "layouts");
    }

    fn can_plan(&mut self, units: &[u64]) -> bool {
        let clean = |r: &Record| {
            !(r.images || r.made || r.names_made || r.unchecked)
                && r.clock.is_none()
                && r.answers.is_empty()
                && r.dynamic.is_empty()
        };
        if !self.order_check || self.serial || self.drew_seeded || self.dropped {
            return false;
        }
        let text = op_text("leaveFiles", |_| {});
        let Ok(frame) = self.exchange(&text, None, "the files") else {
            return false;
        };
        if units.is_empty() {
            return true;
        }
        let mut last: HashMap<u64, &Record> = HashMap::new();
        for r in &self.call_log {
            last.insert(r.unit, r);
        }
        self.replays_started
            && frame.head.get("why").is_none_or(Json::is_null)
            && (units.iter())
                .all(|u| !self.ends_free.contains(u) && last.get(u).is_some_and(|r| clean(r)))
    }

    fn plan(&mut self, op: Op<'_>) {
        if self.planning.is_err() {
            return;
        }
        let planned = self.op_requests(op).and_then(|(mut reqs, ..)| {
            let (Some(req), Some(unit)) = (reqs.pop(), brrrty_js::functions::unit()) else {
                return Err("a call has no request, or no page".to_string());
            };
            if !reqs.is_empty() || req.added.made || !req.added.dynamic.is_empty() {
                return Err("a call takes more than one request".to_string());
            }
            let reqs = [req];
            self.define(&reqs).map_err(|f| f.message)?;
            let [req] = reqs;
            Ok(Record {
                unit: unit.id,
                label: unit.label,
                page: unit.page,
                op: req.op,
                handle: req.handle,
                text: Arc::<str>::from(req.text).into(),
                body: Arc::<str>::from("").into(),
                clock: None,
                made: false,
                dynamic: Vec::new(),
                names_made: false,
                answers: Vec::new(),
                one_way: false,
                unchecked: false,
                images: false,
                link: req.link,
                lent: false,
                moment: Moment::Any,
                left: Vec::new(),
                // After every call made.
                at: self.next_id + 1,
                stood: brrrty_js::traps::stood(),
            })
        });
        match (planned, &mut self.planning) {
            (Ok(r), Ok(all)) => all.push(r),
            (Err(why), planning) => *planning = Err(why),
            _ => {}
        }
    }

    fn check_planned(&mut self) -> Option<Vec<u64>> {
        let planned = std::mem::replace(&mut self.planning, Ok(Vec::new()));
        let units: Vec<u64> = planned.iter().flatten().map(|r| r.unit).collect();
        let began = match planned {
            Ok(p) if p.is_empty() => Err("there are none".to_string()),
            Ok(p) => self.replay_so_far(p).map_err(str::to_string),
            Err(why) => Err(why),
        };
        match began {
            Ok((n, order)) => {
                if trace() {
                    eprintln!(
                        "note: the order check runs {n} calls and {} transforms while the build's own run",
                        order.len()
                    );
                }
                Some(order.into_iter().map(|i| units[i]).collect())
            }
            Err(why) => {
                if trace() {
                    eprintln!("note: the order check runs no transforms ahead: {why}");
                }
                None
            }
        }
    }

    fn verify_with(
        &mut self,
        left: &[u64],
        names: &brrrty_js::runtime::WhoNames<'_>,
    ) -> JsResult<Vec<u64>> {
        let checked = self.check_calls(left, names);
        self.phase = Phase::Over;
        checked
    }

    fn reads(&mut self) -> JsResult<Vec<PathBuf>> {
        match self.request(
            Request::new("reads", op_text("reads", |_| {})),
            "the list of files read",
        ) {
            JsResult::Ok(d) => match strings(&d.value) {
                Some(list) => JsResult::Ok(list.into_iter().map(PathBuf::from).collect()),
                None => JsResult::Failed(self.fail(&format!("reads gave {:?}", d.value))),
            },
            JsResult::Thrown(e) => JsResult::Thrown(e),
            JsResult::Refused(r) => JsResult::Refused(r),
            JsResult::Failed(f) => JsResult::Failed(f),
        }
    }

    fn loaded(&mut self) -> Option<Vec<PathBuf>> {
        // Now, not when the list was made: the pages' calls and the replays may have written since.
        self.note_made();
        match self.listed.take() {
            Some(listed) => listed,
            None => self.list_of_loaded(),
        }
    }
}

impl Worker {
    fn list_of_loaded(&mut self) -> Option<Vec<PathBuf>> {
        let text = op_text("loaded", |_| {});
        match self.request(Request::new("loaded", text), "the list of files loaded") {
            JsResult::Ok(d) => {
                strings(&d.value).map(|l| l.into_iter().map(PathBuf::from).collect())
            }
            _ => None,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // All at once, so that what they are still writing is waited for together.
        if let Some((a, b)) = &mut self.replays {
            a.iter_mut()
                .chain([b])
                .for_each(crate::replay::Handle::stop);
        }
        self.starters
            .iter_mut()
            .for_each(crate::replay::Handle::stop);
        if let Some(mut stdin) = locked(&self.mux.stdin).take() {
            let _ = stdin.keep(r#"{"op":"bye"}"#.into());
        }
        // Node finishes what a plugin left running (see the worker's `settled`) before it exits.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if self.done.load(std::sync::atomic::Ordering::Acquire) && self.leave() {
                break;
            }
            let mut child = locked(&self.mux.child);
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    drop(child);
                    std::thread::sleep(Duration::from_millis(1))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
        self.stop_group();
        self.finish_stderr();
        // Done long ago, unless it had something to remove.
        if let Some(t) = self.compiled.take() {
            let _ = t.join();
        }
    }
}

/// Node never removes what its compile cache keeps, and a site's own code may import a file under a
/// new URL each time (`./lib.js?t=<now>`), so past a limit a folder starts again. Each version of
/// Node has one of its own in `cache`.
///
/// Beside the build, as counting the files takes a while: only a cache, so a file may go while Node
/// looks for it.
fn empty_if_large(cache: &Path) {
    const MOST: usize = 20_000;
    let Ok(versions) = std::fs::read_dir(cache) else {
        return;
    };
    for version in versions.flatten() {
        // A link isn't Node's doing.
        if !version.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let files = || std::fs::read_dir(version.path()).into_iter().flatten();
        if files().count() > MOST {
            for file in files().flatten() {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

/// Whether a config's text names `eleventy.before` or its older name `beforeBuild` (and not only
/// `eleventy.beforeWatch`, which a build never emits).
fn names_before_event(text: &str) -> bool {
    text.contains("beforeBuild")
        || text
            .match_indices("eleventy.before")
            .any(|(at, name)| !text[at + name.len()..].starts_with("Watch"))
}

/// How many of the site's files [`config_names_before_event`] reads at most.
const MOST_CONFIG_FILES: usize = 100;

/// Whether the config, or a file it loads by a relative path, names an event that runs before the
/// build ([`names_before_event`]). Packages aren't read: many name it and are only used in part.
fn config_names_before_event(config: &Path) -> bool {
    let mut seen = HashSet::from([config.to_path_buf()]);
    let mut left = vec![config.to_path_buf()];
    while let Some(file) = left.pop() {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if names_before_event(&text) {
            return true;
        }
        let Some(folder) = file.parent() else {
            continue;
        };
        for path in relative_paths(&text) {
            let Some(found) = script_at(&folder.join(path)) else {
                continue;
            };
            // `a/../b.js` and `b.js` are one file.
            let found = found.canonicalize().unwrap_or(found);
            if seen.len() < MOST_CONFIG_FILES && seen.insert(found.clone()) {
                left.push(found);
            }
        }
    }
    false
}

/// The quoted strings in a script that start with `./` or `../`: what it may load by path.
fn relative_paths(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(['"', '\'', '`'])
        .filter_map(move |(at, quote)| {
            let rest = &text[at + 1..];
            if !rest.starts_with("./") && !rest.starts_with("../") {
                return None;
            }
            let path = &rest[..rest.find(quote)?];
            (!path.contains('\n')).then_some(path)
        })
}

/// The script Node would load for `path`: the file itself, with an extension added, or a folder's
/// `index.js`. `None` for anything else, a stylesheet for one.
fn script_at(path: &Path) -> Option<PathBuf> {
    let is_script = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e, "js" | "cjs" | "mjs" | "ts" | "cts" | "mts"))
    };
    if is_script(path) && path.is_file() {
        return Some(path.to_path_buf());
    }
    let mut with_js = path.as_os_str().to_owned();
    with_js.push(".js");
    [PathBuf::from(with_js), path.join("index.js")]
        .into_iter()
        .find(|p| p.is_file())
}

/// The builds that walk (see [`WalkMemo`]), as this process has them.
fn walk_roots() -> MutexGuard<'static, WalkMemo> {
    static ROOTS: std::sync::LazyLock<Mutex<WalkMemo>> =
        std::sync::LazyLock::new(|| Mutex::new(WalkMemo::default()));
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether to say on stderr what the JavaScript worker's requests cost
/// (`BRRRTY_JS_TRACE`, for whoever looks into a slow build).
/// User and system clock ticks from a `/proc/<pid>/stat` line. The name field is in
/// parentheses and may hold spaces, so the fields are counted from the last `)`.
fn cpu_ticks_from_stat(stat: &str) -> Option<(u64, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the name: state is field 3, utime and stime are 14 and 15.
    let mut f = rest.split_whitespace().skip(11);
    Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
}

/// What the worker's process has used of the CPU, in seconds (Linux; 100 ticks a second).
fn node_cpu_secs(pid: u32) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (u, s) = cpu_ticks_from_stat(&stat)?;
    Some((u + s) as f64 / 100.0)
}

pub(crate) fn trace() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("BRRRTY_JS_TRACE").is_some());
    *ON
}

/// The process ids of the workers running now. Each leads its own process
/// group, so a terminal's Ctrl-C doesn't reach it: [`stop_all`] does.
static LIVE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Set once [`stop_all`] ran: a worker failing after that was stopped.
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn live(pid: u32, running: bool) {
    let mut l = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    l.retain(|p| *p != pid);
    if running {
        l.push(pid);
    }
}

/// Kill every running worker and what it started, at once, and put back the files a build that
/// runs again had moved: for Ctrl-C, SIGTERM and a panic. Safe to call from a signal handler
/// thread.
pub fn stop_all() {
    STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    let l = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(unix)]
    for pid in l.iter() {
        kill_group(*pid);
    }
    drop(l);
    brrrty_js::rerun::end_all();
}

/// Kill the worker with this process id and what it started.
pub(crate) fn stop_pid(pid: u32) {
    #[cfg(unix)]
    kill_group(pid);
    // Elsewhere there is no group: Windows stops the tree by name.
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

#[cfg(unix)]
fn kill_group(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: killpg only sends a signal, to the group Node leads.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
}

/// The pages a reply says wrote to an object the site's code kept (`noteKept` in the worker).
pub(crate) fn note_kept_writes(reply: &Json) {
    let pages = reply.get("keptWrites").and_then(Json::as_array);
    for page in pages.into_iter().flatten().filter_map(Json::as_str) {
        brrrty_js::traps::note_kept_write(page);
    }
}

/// Start the worker. Its replies come on a pipe of their own, which Node
/// inherits under the descriptor number it has here, and its stdout joins
/// its stderr: a child process or logger writing to fd 1 is only noise, as
/// it is under 11ty.
#[cfg(unix)]
fn spawn(mut cmd: Command) -> std::io::Result<Spawned> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let (frames_r, frames_w) = std::io::pipe()?;
    // A copy is numbered 3 or above, clear of the standard three.
    let frames_w = frames_w.try_clone()?;
    let (answers_r, answers_w) = std::io::pipe()?;
    let answers_r = answers_r.try_clone()?;
    let (err_r, err_w) = std::io::pipe()?;
    let fd = frames_w.as_raw_fd();
    let answers_fd = answers_r.as_raw_fd();
    cmd.stdout(err_w.try_clone()?)
        .stderr(err_w)
        .env("BRRRTY_FRAMES_FD", fd.to_string())
        .env("BRRRTY_ANSWERS_FD", answers_fd.to_string())
        // A group of its own, so what Node starts can be stopped with it.
        .process_group(0);
    // SAFETY: fcntl is async-signal-safe, and the descriptor is this
    // process's own, open until after the spawn.
    unsafe {
        cmd.pre_exec(move || {
            // Keep it open across exec in Node only.
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1
                || libc::fcntl(answers_fd, libc::F_SETFD, 0) == -1
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn();
    // The parent's write ends close here, so the reads end when Node's do.
    drop(cmd);
    drop(frames_w);
    drop(answers_r);
    Ok((
        child?,
        Box::new(frames_r),
        Box::new(err_r),
        Some(Box::new(answers_w)),
    ))
}

/// A started Node: the process, its replies, its stderr, and where
/// Brrrty answers its questions (none where that pipe can't be passed).
type Spawned = (
    Child,
    Box<dyn Read + Send>,
    Box<dyn Read + Send>,
    Option<Box<dyn Write + Send>>,
);

/// Start the worker, its replies on stdout.
#[cfg(not(unix))]
fn spawn(mut cmd: Command) -> std::io::Result<Spawned> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("BRRRTY_FRAMES_FD", "1")
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    Ok((child, Box::new(stdout), Box::new(stderr), None))
}

#[cfg(unix)]
fn signal_of(s: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    s.signal()
}

#[cfg(not(unix))]
fn signal_of(_: &std::process::ExitStatus) -> Option<i32> {
    None
}

/// Where a reply's body is.
#[derive(Clone, Copy)]
enum BodyAt {
    /// After the header, so many bytes long; a large one is kept in a slot.
    Here(usize, Option<u32>),
    /// The one kept in the slot, again.
    Again(u32),
    /// The reply without its value, so many bytes long, then the value: text, as it is.
    Text(usize, usize),
}

impl BodyAt {
    /// `12`, `5000+3` (kept in slot 3), `=3` (what slot 3 has) or `2&5000` (text after it).
    fn parse(s: &str) -> Option<BodyAt> {
        if let Some(slot) = s.strip_prefix('=') {
            return Some(BodyAt::Again(slot.parse().ok()?));
        }
        if let Some((rest, text)) = s.split_once('&') {
            return Some(BodyAt::Text(rest.parse().ok()?, text.parse().ok()?));
        }
        Some(match s.split_once('+') {
            Some((len, slot)) => BodyAt::Here(len.parse().ok()?, Some(slot.parse().ok()?)),
            None => BodyAt::Here(s.parse().ok()?, None),
        })
    }
}

/// A value that is text and nothing else.
fn plain_text(text: String) -> Decoded {
    Decoded {
        value: Value::String(text.into()),
        functions: Vec::new(),
        refused: Vec::new(),
        safe: false,
        buffer: false,
        kept: false,
    }
}

/// A large reply, which a computed function may give again on the next page.
struct Large {
    body: Arc<str>,
    /// What it gave, when a copy of that is as good as reading the text again.
    read: Option<(Json, Value, Original)>,
    /// The copy for the next page, which is made while Node works on that page's reply.
    next: Option<std::thread::JoinHandle<Option<Value>>>,
}

/// A reply shorter than this is copied in less time than it takes to start a thread for it, or not
/// much more.
const COPIED_AHEAD: usize = 32 * 1024;

/// How many copies of large replies were made before the reply they were for came.
static MADE_AHEAD: AtomicUsize = AtomicUsize::new(0);

impl Large {
    fn new(body: &Arc<str>, head: &Json, ok: &Option<Result<Decoded, String>>) -> Large {
        // Not one that refers to a value Brrrty has, to one sent apart or to a part of itself.
        let own = ["{\"$R\":", "{\"$P\":", "{\"$i\":"]
            .iter()
            .all(|mark| !body.contains(mark));
        Large {
            body: body.clone(),
            read: match ok {
                Some(Ok(d)) if own && d.is_exact() && !d.safe && !d.buffer => {
                    Some((head.clone(), d.value.clone(), Original::new()))
                }
                _ => None,
            },
            next: None,
        }
    }

    /// What it gave, with lists and objects of its own, as each page has its own value in 11ty. The
    /// copy for the next page is then started.
    fn copy(&mut self) -> Option<(Json, Decoded)> {
        let (head, original, of) = self.read.as_ref()?;
        // Not waited for longer than making one here takes. Where its thread failed, one is.
        let ahead = self.next.take().and_then(|next| next.join().ok());
        if ahead.is_some() {
            MADE_AHEAD.fetch_add(1, Ordering::Relaxed);
        }
        let value = ahead.unwrap_or_else(|| own_copy(original, &HashSet::new(), &mut |_| {}))?;
        copies::note(&value, *of);
        // What came twice is likely to come again.
        if self.body.len() >= COPIED_AHEAD {
            let original = original.clone();
            self.next = std::thread::Builder::new()
                .name("brrrty-node-copies".into())
                .stack_size(REPLY_STACK)
                .spawn(move || own_copy(&original, &HashSet::new(), &mut |_| {}))
                .ok();
        }
        Some((
            head.clone(),
            Decoded {
                value,
                functions: Vec::new(),
                refused: Vec::new(),
                safe: false,
                buffer: false,
                kept: false,
            },
        ))
    }
}

/// Say how many of the pages' copies were ready before they were asked for (`BRRRTY_JS_TRACE`).
fn note_made_ahead() {
    eprintln!(
        "note: {} copies of large replies were made while Node worked on the next page",
        MADE_AHEAD.load(Ordering::Relaxed)
    );
}

/// Say what [`Worker::replay_so_far`] did (`BRRRTY_JS_TRACE`).
fn note_early(early: Result<usize, &'static str>, rendered: &str) {
    if !trace() {
        return;
    }
    match early {
        Ok(n) => eprintln!("note: the order check runs {n} calls while the {rendered} render"),
        Err(why) => {
            eprintln!("note: the order check runs no calls while the {rendered} render: {why}")
        }
    }
}

/// Read `\x1eBRRRTY <kind> <id> <clock length> <body length>\n<clock><body>`
/// (see [`BodyAt`] for the body's length)
/// frames until Node closes its output. Anything else is a protocol error,
/// sent once.
fn read_frames(
    stdout: impl Read,
    tx: mpsc::Sender<Reply>,
    decoding: Arc<AtomicBool>,
    refs: Refs,
    mux: &Mux,
) {
    read_frames_to(stdout, &tx, decoding, &refs, &mux.routes);
    // No more frames: whoever waits for one learns so.
    locked(&mux.routes).clear();
}

fn read_frames_to(
    stdout: impl Read,
    tx: &mpsc::Sender<Reply>,
    decoding: Arc<AtomicBool>,
    refs: &Refs,
    routes: &Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
) {
    let mut r = BufReader::with_capacity(1 << 16, stdout);
    // The large replies that may come again, by the slot the worker named (see its `frame`).
    let mut large: HashMap<u32, Large> = HashMap::new();
    // The values sent apart, and how many bytes of them since the last reply.
    let mut pieces = Pieces::new();
    let mut piece_bytes = 0;
    loop {
        let mut header = Vec::new();
        match r.read_until(b'\n', &mut header) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                let _ = tx.send(Err(format!("cannot read Node's output: {e}")));
                return;
            }
        }
        let fields = header
            .strip_prefix(b"\x1eBRRRTY ")
            .and_then(|h| h.strip_suffix(b"\n"))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| {
                let mut it = h.split(' ');
                let kind = it.next()?;
                let id = it.next()?.parse::<u64>().ok()?;
                let clock = it.next()?.parse::<usize>().ok()?;
                let body = BodyAt::parse(it.next()?)?;
                (it.next().is_none() && matches!(kind, "r" | "f" | "s" | "i" | "q" | "p"))
                    .then_some((kind, id, clock, body))
            });
        let Some((kind, id, clock_len, body_at)) = fields else {
            let shown = String::from_utf8_lossy(&header);
            let _ = tx.send(Err(format!(
                "something other than the worker wrote to its output: {:?}",
                shown.chars().take(80).collect::<String>()
            )));
            return;
        };
        let mut read = |len: usize| -> Result<String, String> {
            let mut bytes = vec![0; len];
            r.read_exact(&mut bytes)
                .map_err(|e| format!("a cut-off reply: {e}"))?;
            String::from_utf8(bytes).map_err(|_| "a reply that isn't UTF-8".to_string())
        };
        let mut plain = None;
        let parts = read(clock_len).and_then(|c| {
            let body: Arc<str> = match body_at {
                BodyAt::Here(len, _) => read(len)?.into(),
                BodyAt::Text(rest, text) => {
                    let rest = read(rest)?.into();
                    plain = Some(read(text)?);
                    rest
                }
                BodyAt::Again(slot) => match large.get(&slot) {
                    Some(l) => l.body.clone(),
                    None => return Err("a reply that repeats one never sent".to_string()),
                },
            };
            Ok((c, body))
        });
        let (clock, body) = match parts {
            Ok(p) => p,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        if kind == "p" {
            piece_bytes += body.len();
            let json = match parse_reply(body.as_bytes()) {
                Ok(json) => json,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let text = body.to_string();
            pieces.insert(id as u32, Piece::new(text, json));
            continue;
        }
        let decode_ok = decoding.load(std::sync::atomic::Ordering::Relaxed);
        // A copy of what the same text gave before, where that is the same as reading it again.
        let again = match body_at {
            BodyAt::Again(slot) => large.get_mut(&slot).and_then(Large::copy),
            BodyAt::Here(..) | BodyAt::Text(..) => None,
        };
        let read = match again {
            Some((head, ok)) => Ok((head, decode_ok.then_some(Ok(ok)))),
            // A replay compares the text.
            None if !decode_ok && kind != "q" => {
                parse_head(body.as_bytes()).map(|head| (head, None))
            }
            None => match plain_reply(body.as_bytes()) {
                Some((head, ok)) => parse_reply(&head).map(|head| (head, Some(ok))),
                None => parse_reply(body.as_bytes()).map(|mut head| {
                    let value = head.as_object_mut().and_then(|o| o.remove("ok"));
                    let ok = match plain.take() {
                        Some(text) => Some(Ok(plain_text(text))),
                        None => value.as_ref().map(|v| {
                            decode_with(v, &refs.read().unwrap_or_else(|e| e.into_inner()), &pieces)
                        }),
                    };
                    (head, ok)
                }),
            },
        };
        if let (BodyAt::Here(_, Some(slot)), Ok((head, ok))) = (body_at, &read) {
            large.insert(slot, Large::new(&body, head, ok));
        }
        // What the replay check compares has the pieces in it: another run numbers them its own way.
        let named = !pieces.is_empty() && body.contains("{\"$P\":");
        let full = match named.then(|| whole(&body, &pieces)).transpose() {
            Ok(full) => full.map(Arc::from),
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let crossed_before = std::mem::take(&mut piece_bytes);
        let parsed = read.map(|(head, ok)| Frame {
            question: kind == "q",
            id,
            head,
            ok,
            body: full.unwrap_or(body),
            crossed: crossed_before
                + match body_at {
                    BodyAt::Here(len, _) => len,
                    BodyAt::Again(_) => 0,
                    BodyAt::Text(rest, text) => rest + text,
                },
            clock: (!clock.is_empty()).then(|| clock.into_boxed_str()),
            made: kind == "f",
            state_free: kind == "s",
            images: kind == "i",
        });
        // A frame a ticket waits for goes to it; any other to the worker.
        let route = match &parsed {
            Ok(f) => locked(routes).get(&f.id).cloned(),
            Err(_) => None,
        };
        let sent = match route {
            Some(to) => to.send(parsed).is_ok(),
            None => tx.send(parsed).is_ok(),
        };
        if !sent && locked(routes).is_empty() {
            return;
        }
    }
}

/// The worker's answer to `exportsFinal`: whether the images were held, and
/// the members added to built-in prototypes.
fn exports_final(value: &Value) -> (bool, Vec<AddedMember>) {
    let Value::Object(o) = value else {
        return (matches!(value, Value::Bool(true)), Vec::new());
    };
    let mut added = Vec::new();
    if let Some(Value::Array(pairs)) = o.get("added") {
        for pair in pairs.iter() {
            if let Value::Array(p) = pair
                && let [Value::String(name), Value::String(label)] = p.as_slice()
            {
                added.push(AddedMember {
                    name: name.to_string(),
                    label: label.to_string(),
                });
            }
        }
    }
    (matches!(o.get("images"), Some(Value::Bool(true))), added)
}

/// A list of strings, as `reads` and `varsUsed` reply.
fn strings(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(a) => a
            .iter()
            .map(|s| match s {
                Value::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

#[cfg(test)]
thread_local! {
    /// How many times [`parse_reply`] read a whole body.
    static READ_WHOLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One reply body, without serde's nesting limit (see [`REPLY_STACK`]).
pub(crate) fn parse_reply(body: &[u8]) -> Result<Json, String> {
    #[cfg(test)]
    READ_WHOLE.with(|n| n.set(n.get() + 1));
    let mut de = serde_json::Deserializer::from_slice(body);
    de.disable_recursion_limit();
    let v = serde::Deserialize::deserialize(&mut de)
        .and_then(|v: Json| de.end().map(|()| v))
        .map_err(|e| format!("a reply that isn't JSON: {e}"))?;
    Ok(v)
}

/// The same without its `ok`, which is only checked to be JSON: far cheaper where that is large.
fn parse_head(body: &[u8]) -> Result<Json, String> {
    struct Head;
    impl<'de> serde::de::Visitor<'de> for Head {
        type Value = serde_json::Map<String, Json>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a reply")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut a: A,
        ) -> Result<Self::Value, A::Error> {
            let mut head = serde_json::Map::new();
            while let Some(key) = a.next_key::<String>()? {
                if key == "ok" {
                    a.next_value::<serde::de::IgnoredAny>()?;
                } else {
                    head.insert(key, a.next_value()?);
                }
            }
            Ok(head)
        }
    }
    let mut de = serde_json::Deserializer::from_slice(body);
    de.disable_recursion_limit();
    serde::Deserializer::deserialize_map(&mut de, Head)
        .and_then(|head| de.end().map(|()| Json::Object(head)))
        .map_err(|e| format!("a reply that isn't JSON: {e}"))
}

/// Pass Node's stderr through to Brrrty's, as it comes, keeping the last
/// lines for a failure report.
/// What the worker says last, on stderr (see `lastWords` there).
const LAST_WORDS: &[u8] = b"\x1eBRRRTY done\n";

/// Pass on what comes, until the worker says it is done (`true`) or no more comes.
fn drain_stderr(stderr: impl Read, tail: Arc<Mutex<VecDeque<String>>>) -> bool {
    let mut r = BufReader::new(stderr);
    let mut line = Vec::new();
    let mut err = std::io::stderr();
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {
                // The site's own last line may not have ended.
                let last = line.strip_suffix(LAST_WORDS).map(<[u8]>::len);
                if let Some(len) = last {
                    line.truncate(len);
                    let _ = err.write_all(&line);
                    return true;
                }
                let _ = err.write_all(&line);
                if let Ok(mut t) = tail.lock() {
                    if t.len() == STDERR_TAIL {
                        t.pop_front();
                    }
                    t.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
                }
            }
        }
    }
}

/// The site's error, placed: a SyntaxError at the header Node prints for
/// it, anything else at the first stack frame inside the project and
/// outside `node_modules`.
fn js_error(t: &Json, root: &Path) -> JsError {
    let s = |k: &str| t.get(k).and_then(Json::as_str).unwrap_or("").to_string();
    let stack = s("stack");
    let place = crate::stack::syntax_header(&s("inspect"))
        .or_else(|| crate::stack::pick(&crate::stack::frames(&stack), root));
    JsError {
        name: s("name"),
        message: s("message"),
        file: place.as_ref().map(|p| p.file.clone()),
        line: place.as_ref().map(|p| p.line),
        column: place.and_then(|p| p.column),
        stack,
        invalid: false,
    }
}

/// A Brrrty value in the worker's wire forms.
pub fn encode(v: &Value) -> Json {
    match v {
        Value::Undefined => json!({"$u": 1}),
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Number(n) => {
            if n.is_nan() {
                json!({"$n": "NaN"})
            } else if *n == f64::INFINITY {
                json!({"$n": "Infinity"})
            } else if *n == f64::NEG_INFINITY {
                json!({"$n": "-Infinity"})
            } else if *n == 0.0 && n.is_sign_negative() {
                json!({"$n": "-0"})
            } else {
                serde_json::Number::from_f64(*n).map_or(Json::Null, Json::Number)
            }
        }
        Value::String(s) => Json::String(s.to_string()),
        Value::Array(a) => Json::Array(a.iter().map(encode).collect()),
        Value::Object(o) => {
            json!({"$o": o.iter().map(|(k, v)| json!([k, encode(v)])).collect::<Vec<_>>()})
        }
        Value::Date(d) => match d.time() {
            Some(t) => json!({"$d": t.timestamp_millis()}),
            None => json!({"$D": 1}),
        },
        Value::Map(m) => {
            json!({"$m": m.iter().map(|(k, v)| json!([encode(k), encode(v)])).collect::<Vec<_>>()})
        }
        Value::Function(h) | Value::Printable(brrrty_js::Printable { handle: h, .. }) => {
            json!({"$f": h.0})
        }
        // The function that reads it is refused, as `wire::Writer` does.
        Value::Refused(what) => match what.kept {
            Some(h) => json!({"$f": h.0}),
            None => {
                let mut text = String::new();
                crate::wire::refused(&mut text, what);
                serde_json::from_str(&text).unwrap_or(Json::Null)
            }
        },
        Value::Url(_) => json!({"$u": 1}),
    }
}

#[cfg(test)]
mod encode_refused {
    use super::*;

    /// A reply to the worker traps where the value can't be handed over: `undefined` there would
    /// be read as the value.
    #[test]
    fn a_refused_value_is_a_trap_in_a_reply() {
        let refused = Value::Refused("data.nodes[0] is a N object".into());
        let wire = encode(&Value::Array(vec![refused].into()));
        let why = wire[0]["$t"].as_str().unwrap_or_default();
        assert!(why.contains("data.nodes[0] is a N object"), "{wire}");
    }
}

#[cfg(test)]
mod source {
    use std::process::{Command, Stdio};

    /// What 11ty does with a call made after its config is made is written down for every method of
    /// the recorder that registers something (`AFTER_MERGE` in `config.mjs`, or the list of
    /// harmless ones), never assumed, and in one place.
    #[test]
    fn every_registering_method_says_what_a_late_call_does() {
        if Command::new("node").arg("--version").output().is_err() {
            assert!(std::env::var_os("CI").is_none(), "CI needs Node");
            return;
        }
        let ask = "\nconst names = configRecorder().registering();\n\
                 fs.writeSync(1, JSON.stringify([names.length > 50, names.filter((n) => !Object.hasOwn(AFTER_MERGE, n) && !HARMLESS.has(n)), Object.keys(AFTER_MERGE).filter((n) => HARMLESS.has(n))]));\n\
                 process.exit(0);\n";
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("ask.mjs");
        std::fs::write(&file, format!("{}{ask}", super::worker_source())).unwrap();
        let out = Command::new("node")
            .arg(&file)
            .current_dir(t.path())
            .env("ELEVENTY_ROOT", t.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            said,
            "[true,[],[]]",
            "methods in neither AFTER_MERGE nor HARMLESS, then methods in both\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The comments are left out of what Node runs, each leaving its
    /// line behind, so a line number in a stack trace is the file's.
    #[test]
    fn the_worker_source_keeps_the_files_line_numbers() {
        let source = super::worker_source();
        // Line numbers are the file's.
        assert_eq!(source.lines().count(), super::WORKER_SOURCE.lines().count());
        assert!(!source.lines().any(|l| l.trim_start().starts_with("//")));
    }
}

#[cfg(test)]
mod replies {
    use super::*;

    /// The frames in `text`, read by a worker whose values are decoded or not, and how many bodies
    /// were read whole.
    fn frames(text: &str, decode: bool) -> (Vec<Frame>, usize) {
        let read = || {
            let (tx, rx) = mpsc::channel();
            read_frames_to(
                text.as_bytes(),
                &tx,
                Arc::new(AtomicBool::new(decode)),
                &Refs::default(),
                &Mutex::default(),
            );
            drop(tx);
            let frames = rx.iter().map(Result::unwrap).collect();
            (frames, READ_WHOLE.with(|n| n.get()))
        };
        // With the stack of the thread that reads them in a build.
        std::thread::scope(|s| {
            let reader = std::thread::Builder::new().stack_size(REPLY_STACK);
            reader.spawn_scoped(s, read).unwrap().join().unwrap()
        })
    }

    fn frame(kind: &str, id: u64, slot: &str, body: &str) -> String {
        format!("\x1eBRRRTY {kind} {id} 0 {}{slot}\n{body}", body.len())
    }

    #[test]
    fn a_replay_does_not_read_the_values_of_its_replies() {
        // Deeper than serde reads by itself.
        let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        let text = [
            frame(
                "r",
                1,
                "",
                r#"{"held":[4],"ok":{"$o":[["ok",[1,2]]]},"itemKeys":["k"]}"#,
            ),
            frame("r", 2, "+7", &format!("{{\"ok\":{deep}}}")),
            "\x1eBRRRTY r 3 0 =7\n".to_string(),
            frame("r", 4, "", r#"{"refused":"why"}"#),
            frame("q", 5, "", r#"{"ok":["shout","x"]}"#),
        ]
        .concat();
        let heads =
            |frames: &[Frame]| -> Vec<Json> { frames.iter().map(|f| f.head.clone()).collect() };
        let (build, _) = frames(&text, true);
        assert!(build[..3].iter().all(|f| f.value().is_some()));
        let (replay, whole) = frames(&text, false);
        // What is compared is the text, and what is read besides it is the same.
        assert_eq!(heads(&replay), heads(&build));
        assert_eq!(replay[0].head, json!({"held": [4], "itemKeys": ["k"]}));
        for (a, b) in replay.iter().zip(&build) {
            assert_eq!(a.body, b.body);
        }
        assert!(replay[..4].iter().all(|f| f.ok.is_none()));
        // A question is answered in a replay too.
        assert!(replay[4].question && replay[4].value().is_some());
        assert_eq!(whole, 1, "only the question's value is needed");
        // One cut short is still an error.
        let cut = frame("r", 1, "", r#"{"ok":[1,2"#);
        let (tx, rx) = mpsc::channel();
        read_frames_to(
            cut.as_bytes(),
            &tx,
            Arc::new(AtomicBool::new(false)),
            &Refs::default(),
            &Mutex::default(),
        );
        assert!(matches!(rx.try_recv(), Ok(Err(e)) if e.contains("isn't JSON")));
    }
}

#[cfg(test)]
mod source_size {
    use super::*;

    /// A worker whose source is past 128 KiB starts: Linux refuses one
    /// command-line argument that long, so the source goes by file.
    #[test]
    fn a_worker_larger_than_one_argument_starts() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        tests_pad::PAD.with(|p| p.set(200 * 1024));
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("h.js");
        std::fs::write(&file, "module.exports = { a() { return 'ok'; } };").unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        assert!(matches!(w.load(&file, true), JsResult::Ok(_)));
    }
}

#[cfg(test)]
mod before_event {
    use super::{config_names_before_event, names_before_event};

    #[test]
    fn a_file_the_config_loads_by_path_counts() {
        let t = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let p = t.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let config = t.path().join("eleventy.config.js");
        write(
            "eleventy.config.js",
            "require('./lib'); require('pkg'); x('./a.css')",
        );
        write(
            "lib/index.js",
            "require(\"../events\"); require('./index.js')",
        );
        write("events.js", "");
        write("a.css", "eleventy.before");
        write("node_modules/pkg/index.js", "eleventy.before");
        assert!(!config_names_before_event(&config));
        write("events.js", "c.on('eleventy.before', f)");
        assert!(config_names_before_event(&config));
    }

    #[test]
    fn a_config_that_names_the_event_is_known_by_its_text() {
        assert!(names_before_event("c.on('eleventy.before', f)"));
        assert!(names_before_event("c.on(\"beforeBuild\", f)"));
        assert!(names_before_event("eleventy.beforeWatch eleventy.before"));
        assert!(!names_before_event("c.on('eleventy.beforeWatch', f)"));
        assert!(!names_before_event("c.on('eleventy.after', f)"));
    }
}

#[cfg(test)]
mod skipped_definition {
    use super::*;

    /// A definition that refers to a value the worker forgot is skipped
    /// (Brrrty wrote it before it heard of the change), and so is all of
    /// it: the ids it had handed out before it met the forgotten value
    /// held objects half read, with wire markers still inside. A request
    /// that names one is told it is stale, like any forgotten value, and
    /// the worker goes on.
    #[test]
    fn a_skipped_definition_leaves_none_of_its_values_behind() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("h.js");
        std::fs::write(
            &file,
            "module.exports = { poke(o) { o.k = 2; return ''; }, show(v) { return JSON.stringify(v); } };",
        )
        .unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        assert!(matches!(w.load(&file, true), JsResult::Ok(_)));
        w.exchange(r#"{"op":"callsBegin"}"#, None, "the calls' start")
            .expect("begins");
        let call = |w: &mut Worker, handle: u32, arg: u32| {
            w.exchange(
                &format!(
                    r#"{{"op":"call","handle":{handle},"await":false,"safeString":"refuse","this":{{"$u":1}},"args":[{{"$R":{arg}}}]}}"#
                ),
                None,
                "a call",
            )
            .expect("answers")
        };
        // A kept value, which `poke` changes: the worker forgets it.
        w.write_line(r#"{"op":"def","id":50,"v":{"k":1},"n":1}"#)
            .unwrap();
        let poked = call(&mut w, 0, 50);
        assert!(poked.head.get("dropShared").is_some(), "{}", poked.body);
        // Written before Brrrty heard: it refers to the forgotten value,
        // after two values of its own.
        w.write_line(r#"{"op":"def","id":60,"v":{"a":{"x":1},"o":{"$R":50}},"n":2}"#)
            .unwrap();
        for id in [60, 61, 50] {
            let shown = call(&mut w, 1, id);
            assert_eq!(
                shown.head.get("stale"),
                Some(&Json::Bool(true)),
                "value {id}: {}",
                shown.body
            );
        }
        // And the worker is none the worse: the values sent again work.
        w.write_line(r#"{"op":"def","id":70,"v":{"a":{"x":1},"o":{"k":1}},"n":3}"#)
            .unwrap();
        let shown = call(&mut w, 1, 70);
        assert!(
            shown.body.contains(r#"{\"a\":{\"x\":1},\"o\":{\"k\":1}}"#),
            "{}",
            shown.body
        );
    }
}

#[cfg(test)]
mod kept_after_a_refusal {
    use super::*;

    /// After a refused change, a call that may keep what it is handed costs no more than before:
    /// the worker keeps the values Brrrty sent, and Brrrty needn't send them again for each call.
    #[test]
    fn a_call_that_may_keep_its_argument_forgets_no_value() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("h.js");
        std::fs::write(
            &file,
            "let kept; module.exports = { poke(o) { o.k = 2; return ''; }, keep(l) { kept = l; return String(l.length); }, read() { return String(kept.length); }, same(l) { return String(l === kept); } };",
        )
        .unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        assert!(matches!(w.load(&file, true), JsResult::Ok(_)));
        w.exchange(r#"{"op":"callsBegin"}"#, None, "the calls' start")
            .expect("begins");
        let call = |w: &mut Worker, handle: u32, arg: &str| {
            w.exchange(
                &format!(
                    r#"{{"op":"call","handle":{handle},"await":false,"safeString":"refuse","this":{{"$u":1}},"args":[{arg}]}}"#
                ),
                None,
                "a call",
            )
            .expect("answers")
        };
        w.write_line(r#"{"op":"def","id":50,"v":{"k":1},"n":1}"#)
            .unwrap();
        let poked = call(&mut w, 0, r#"{"$R":50}"#);
        assert!(poked.head.get("dropShared").is_some(), "{}", poked.body);
        w.write_line(r#"{"op":"def","id":60,"v":[{"a":1},{"a":2}],"n":3}"#)
            .unwrap();
        for _ in 0..3 {
            let kept = call(&mut w, 1, r#"{"$R":60}"#);
            assert_eq!(kept.head.get("stale"), None, "sent again: {}", kept.body);
            assert_eq!(kept.head.get("dropShared"), None, "{}", kept.body);
            assert!(kept.body.contains(r#""ok":"2""#), "{}", kept.body);
        }
        // What it keeps is still the very object a later call is handed.
        let same = call(&mut w, 3, r#"{"$R":60}"#);
        assert!(same.body.contains(r#""ok":"true""#), "{}", same.body);
        let read = call(&mut w, 2, "1");
        assert!(read.head.get("refused").is_some(), "{}", read.body);
    }
}

#[cfg(test)]
mod guard_once {
    use super::*;
    use brrrty_js::TemplateVars;
    use brrrty_js::functions::NunjucksThis;

    const GUARD: &[(&str, &str)] = &[
        ("env", "the Nunjucks environment"),
        ("blocks", "Nunjucks's template blocks"),
        ("exported", "Nunjucks's exported names"),
        ("lookup", "Nunjucks's variable lookup"),
        ("setVariable", "Nunjucks's variable setter"),
        ("addBlock", "Nunjucks's template blocks"),
        ("getBlock", "Nunjucks's template blocks"),
        ("getSuper", "Nunjucks's template blocks"),
        ("addExport", "Nunjucks's exported names"),
        ("getExported", "Nunjucks's exported names"),
    ];

    /// A lazy Nunjucks filter call, `this` guard and all, is no bigger on the wire than a
    /// `Guarded` call with a two-entry guard (the size before #366), whatever the guard's
    /// length: the worker is sent a guard list once and later calls name it.
    #[test]
    fn a_nunjucks_calls_request_does_not_repeat_the_guard_list() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        let t = tempfile::tempdir().unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
        let mut text = |this: This<'_>| {
            let (reqs, ..) = w
                .op_requests(Op::Call {
                    f: FnHandle(0, true),
                    this,
                    args: &[Value::String("a".into())],
                    settle: Settle::AsIs,
                })
                .expect("plans");
            reqs[0].text.clone()
        };
        let nunjucks = |guard| NunjucksThis {
            base: &base,
            guard,
            vars: Vars::NotSent,
            kind: brrrty_js::functions::VarsThis::NunjucksFilter,
        };
        let old_guarded = text(This::Guarded(&base, &GUARD[..2])).len();
        text(This::Nunjucks(&nunjucks(GUARD)));
        let later = text(This::Nunjucks(&nunjucks(GUARD)));
        assert!(!later.contains("setVariable"), "{later}");
        // The fixed extras: the guard id and `njk`.
        assert!(
            later.len() <= old_guarded + 100,
            "{} vs {old_guarded}: {later}",
            later.len()
        );
    }

    /// The text of a set of variables names the values the worker has by id: once it forgot
    /// them, the same variables are written again, with the ids they have then.
    #[test]
    fn variables_are_written_again_when_the_worker_forgot_the_values_in_them() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("d.cjs");
        std::fs::write(
            &file,
            "let n = 0;\nmodule.exports = { get: function (k) { n++; return this.ctx[k].a; }, spoil: function (o) { n++; o.a = 2; } };",
        )
        .unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let JsResult::Ok(d) = w.load(&file, true) else {
            panic!("the file loads")
        };
        let (Value::Function(get), Value::Function(spoil)) =
            (d.value.get("get"), d.value.get("spoil"))
        else {
            panic!("functions")
        };
        assert_eq!(w.begin_calls(), JsResult::Ok(()));
        let site = Value::from_json(&serde_json::json!({"a": 1}));
        let mut vars = TemplateVars::new(&Value::Undefined, &[]);
        vars.set("site", site.clone());
        let vars = Arc::new(vars);
        let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
        let read = |w: &mut Worker| {
            let this = NunjucksThis {
                base: &base,
                guard: &[],
                vars: Vars::Sent(&vars),
                kind: brrrty_js::functions::VarsThis::NunjucksFilter,
            };
            let args = [Value::String("site".into())];
            let JsResult::Ok(d) = w.call(get, This::Nunjucks(&this), &args, Settle::AsIs) else {
                panic!("the call works")
            };
            assert_eq!(d.value, Value::Number(1.0));
            w.stats.vars.0
        };
        assert_eq!(read(&mut w), 1);
        assert_eq!(read(&mut w), 1);
        let spoiled = w.call(spoil, This::Value(&base), &[site], Settle::AsIs);
        assert!(matches!(spoiled, JsResult::Refused(_)), "{spoiled:?}");
        assert_eq!(read(&mut w), 2);
        assert_eq!(read(&mut w), 2);
    }

    /// The variables of a template are most of a request that has them, and the same in each call
    /// a page makes: they go to Node once.
    #[test]
    fn a_templates_variables_are_sent_once_while_they_stay_the_same() {
        let node = match crate::find::find_node(None) {
            Ok(n) => n,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
                eprintln!("skipped: {e}");
                return;
            }
        };
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("d.cjs");
        std::fs::write(
            &file,
            "let n = 0;\nmodule.exports = { get: function (k) { n++; return this.ctx[k]; } };",
        )
        .unwrap();
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let JsResult::Ok(d) = w.load(&file, true) else {
            panic!("the file loads")
        };
        let Value::Function(get) = d.value.get("get") else {
            panic!("a function")
        };
        assert_eq!(w.begin_calls(), JsResult::Ok(()));
        let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
        let mut call = |vars: &TemplateVars, key: &str| {
            let vars = &Arc::new(vars.clone());
            let before = w.stats.sent;
            let this = NunjucksThis {
                base: &base,
                guard: &[],
                vars: Vars::Sent(vars),
                kind: brrrty_js::functions::VarsThis::NunjucksFilter,
            };
            let JsResult::Ok(d) = w.call(
                get,
                This::Nunjucks(&this),
                &[Value::String(key.into())],
                Settle::AsIs,
            ) else {
                panic!("the call works")
            };
            (d.value, w.stats.sent - before)
        };
        let mut vars = TemplateVars::new(&Value::Undefined, &[]);
        for i in 0..100 {
            vars.set(&format!("name{i}"), Value::Number(f64::from(i)));
        }
        let (value, first) = call(&vars, "name7");
        assert_eq!(value, Value::Number(7.0));
        let (value, second) = call(&vars, "name8");
        assert_eq!(value, Value::Number(8.0));
        assert!(second * 4 < first, "{second} bytes, after {first}");
        // Set again by the template: the function sees what they are now, and then before.
        let old = vars.clone();
        vars.set("name8", Value::String("new".into()));
        assert_eq!(call(&vars, "name8").0, Value::String("new".into()));
        assert_eq!(call(&old, "name8").0, Value::Number(8.0));
        // More sets of them than either side keeps.
        for i in 0..100 {
            vars.set("name8", Value::Number(f64::from(1000 + i)));
            assert_eq!(call(&vars, "name8").0, Value::Number(f64::from(1000 + i)));
        }
        assert_eq!(call(&old, "name8").0, Value::Number(8.0));
        assert_eq!(call(&vars, "name8").0, Value::Number(1099.0));
        assert_eq!(w.verify(), JsResult::Ok(()));
    }
}

#[cfg(test)]
mod cpu_time {
    #[test]
    fn stat_line_gives_user_and_system_ticks_even_with_spaces_in_the_name() {
        let stat =
            "123 (node (worker) x) S 1 123 123 0 -1 4194560 1000 0 0 0 250 70 0 0 20 0 11 0 5 1 2";
        assert_eq!(super::cpu_ticks_from_stat(stat), Some((250, 70)));
        assert_eq!(super::cpu_ticks_from_stat("garbage"), None);
    }
}
