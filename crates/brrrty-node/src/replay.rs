//! The replay check: whether any call a build made to a function in the
//! JavaScript data gave a result that depended on the calls made before it.
//!
//! 11ty makes the calls one page after another, in an order of its own;
//! Brrrty makes them as its render threads reach them. When a function
//! keeps state between calls (a registry, a counter, a "seen" set), the two
//! orders give different pages, and Brrrty's order isn't even the same from
//! one build to the next. So every request made since the data files
//! loaded is run again in two more workers: the renders (each a unit whose
//! own calls keep their order) in the reverse of the order they first
//! called in, and in the order of their names (page and kind), which is the
//! same every build. Every reply must be the same as the first time. A
//! cache that only remembers what it would compute anyway gives the same
//! replies in any order and passes; a function whose results follow the
//! order of calls gives a different reply in one of the orders: whichever
//! order puts a write before a read the first run didn't, or the reverse.
//!
//! The data files load again first, in their own order, handed the clock
//! and random values they read the first time, so state they set up from
//! the time is the same.
//!
//! The two workers start as soon as the first run has something for them
//! to check, and load the data while it goes on. They are sent each value
//! the first run defines as it defines it (see [`crate::wire`]), so when
//! the first run ends they hold what it held, and a request is replayed by
//! sending its text again: it refers to the same values by the same ids.
//! Requests go ahead of their replies, so a replay takes the time the
//! site's own code takes, not a round trip per call.
//!
//! 11ty renders every page's content before the first layout, and so does the
//! build (see [`brrrty_js::runtime::JsRuntime::contents_done`]): no order puts a
//! layout's call before a content's, and neither do the replays. So the calls
//! made up to there can be replayed while the build renders the layouts.
//!
//! And once every layout has rendered, what each page's transforms will be asked is known, though
//! not what they give: the build says so ([`Planned`]), and the replays run them, and the layouts'
//! calls, while the build's own transforms run. A replay may then come to a call before the build
//! does, so meanwhile it leaves every file as it is (`leaveFiles` in the worker). Anything that
//! keeps such a replay from being sure ([`Failure::Unsure`]), a difference too, has the check made
//! again from the start, by replays that begin when the build's calls have ended.
//!
//! Where computed functions may write onto other pages' data and the order of
//! the pages isn't known, 11ty's way of calling them matters too: it starts
//! every page's at once, and each goes on while the others wait. The build
//! calls them one after another, so the replays start them all at once
//! ([`Together`]) in each of the orders 11ty may add the pages in, one order
//! to a worker: a worker that has made the calls keeps what they left. With
//! more than two orders, others make only these calls ([`Orders::only_start`]).
//! What a function takes from another page's call, by whatever way, differs in
//! one of them.
//!
//! A definition that changes a collection item the workers had (its `$as`)
//! waits for its moment: 11ty makes such a change between two phases (the
//! collections, the computed data, the renders), so the calls made before it
//! are replayed before it, in the replay's order, then those made after it.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brrrty_js::runtime::{MOST_STARTS, RuntimeFailure};
use serde_json::{Value as Json, json};

use crate::client::{Frame, LoadKind, LoadRecord, Record, RunMode, Worker, parse_reply};
use crate::wire::{DynamicDef, Line};

/// Precedes the page's number in the request of a call that 11ty starts at once with the other
/// pages' (see [`brrrty_js::traps::computed_page`]). A string can't hold it: its quotes would be
/// escaped there.
pub(crate) const AT: &str = r#","at":"#;

/// How many of them are tried at the same time, beside the two replays.
const STARTERS: usize = 3;

/// The orders one replay takes.
#[derive(Clone, Copy)]
pub(crate) struct Orders {
    /// The data files and the calls in the reverse of the build's order; otherwise the files rotated
    /// by one, and the calls by name.
    ///
    /// Where the build rendered one page at a time ([`Calls::serial`]), the reverse is of no use, as
    /// 11ty has one order. This replay then has the contents in that order and the layouts' calls in
    /// turn, one of each page: 11ty renders the layouts of all pages side by side.
    pub reverse: bool,
    /// Which of [`Calls::starts`], or the first when there is no such.
    pub start: usize,
    /// It is done once it has started those calls, with all that comes before them.
    pub only_start: bool,
    /// One of two in the same order, whose differences are the process's (see [`Noted`]).
    pub control: bool,
}

/// What a replay's worker needs to start Node, known before the first run
/// has loaded anything: its Node starts then, while the first run loads.
#[derive(Clone)]
pub(crate) struct Boot {
    pub node: PathBuf,
    pub root: PathBuf,
    pub run_mode: RunMode,
    /// Why the build's own worker walks, when Brrrty asked it to: the
    /// replays' workers do the same.
    pub walk: Option<crate::walk_memo::Walk>,
}

/// How the first run loaded the data.
pub(crate) struct Loads {
    pub root: PathBuf,
    pub loads: Vec<LoadRecord>,
    /// How many of `loads` loaded global data.
    pub global_end: usize,
    pub load_handles: u64,
    /// The files the loads looked for and didn't find, and how often (see [`hide`]).
    pub missed: Json,
    /// The images sharp wrote by then (see the worker's `encoded.mjs`).
    pub encoded: Json,
    /// The first run gave lists and items as frozen stand-ins: the replay does as it did.
    pub plain: bool,
    /// How long the first run's loads took, all of them.
    pub took: Duration,
}

/// The requests the first run made once the data had loaded.
pub(crate) struct Calls {
    /// All of them so far, the ones an earlier message had replayed among them.
    pub records: Vec<Arc<Record>>,
    /// How many of `records`, and of `lines`, an earlier message brought.
    pub replayed: usize,
    pub lines_sent: usize,
    /// More calls follow, in another message.
    pub more: bool,
    /// The last request sent before the layouts ([`Record::at`]), when it is known.
    pub contents_end: Option<u64>,
    /// See [`feeds`]: made once, for both replays.
    pub feeds: Vec<Option<usize>>,
    pub load_handles: u64,
    /// The files the calls looked for and didn't find, and how often (see [`hide`]).
    pub missed: Json,
    /// The images sharp wrote so far, the loads' among them.
    pub encoded: Json,
    /// The longest any request took the first time.
    pub slowest: Duration,
    /// Definitions holding functions calls made, by root.
    pub dynamic: HashMap<u32, DynamicDef>,
    /// Every definition, in order.
    pub lines: Vec<Line>,
    /// A call changed a value the worker kept.
    pub dropped: bool,
    /// The first run rendered one page after another (see
    /// [`brrrty_js::serial`]): the replay is in 11ty's order, a page's
    /// content and layouts together.
    pub serial: bool,
    /// The orders 11ty may start the calls of [`Together`] in, by the numbers of their pages, when
    /// one of them wrote (see [`brrrty_js::runtime::JsRuntime::starts`]).
    pub starts: Option<Arc<Vec<Vec<usize>>>>,
    /// The last of `records` aren't made yet.
    pub planned: Option<Arc<Planned>>,
    /// What to compare once every call is made.
    pub noted: Option<Arc<Noted>>,
}

/// What the config's `eleventy.after` handlers read that the renders changed, as the build's worker
/// has it (see the worker's `noted.mjs`). A replay of all the calls has the same, unless it follows
/// their order, or that the build made some twice, or it belongs to the process: a pid, a temporary
/// folder's name. Two replays in one order ([`Orders::control`]) tell which parts are the process's.
pub(crate) struct Noted {
    /// The handler's number, the name it reads and a hash of what that holds.
    pub names: Vec<(u64, String, String)>,
    /// One that another order leaves otherwise, by its place in `names`.
    pub differs: Mutex<Option<usize>>,
    /// What the replays hold whose hashes aren't the build's: by its place in `names`, whether a
    /// control has it, and what it is ([`Json::Null`] where that isn't known).
    pub others: Mutex<Vec<(usize, bool, Json)>>,
}

impl Noted {
    /// Ask a replay that has made every call for its own.
    fn compare(&self, w: &mut Worker, control: bool) -> Result<(), Failure> {
        let unlike: Vec<usize> = if control {
            self.unlike()
        } else {
            let of: Vec<_> = self.names.iter().map(|(i, name, _)| (i, name)).collect();
            let got = send(w, &json!({"op": "noted", "of": of}).to_string(), None)?;
            let got = parse(&got.body);
            let same = |n: &(u64, String, String)| {
                let is = |g: &Json| g[0] == n.0 && g[1] == *n.1 && g[2] == *n.2;
                got["ok"].as_array().is_some_and(|l| l.iter().any(is))
            };
            let unlike = |&i: &usize| !same(&self.names[i]) || self.names[i].2 == "unknown";
            (0..self.names.len()).filter(unlike).collect()
        };
        if unlike.is_empty() {
            return Ok(());
        }
        if crate::client::trace() && !control {
            for &i in &unlike {
                eprintln!("note: `{}` is not the same in a replay", self.names[i].1);
            }
        }
        let got = send(w, &self.whole(&unlike), None)?;
        let got = self.held(&unlike, &got.body);
        let mut others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        others.extend(got.into_iter().map(|(i, held)| (i, control, held)));
        Ok(())
    }

    /// The request for what `of` hold, by their places in `names`.
    pub fn whole(&self, of: &[usize]) -> String {
        let of: Vec<_> = (of.iter().map(|&i| (self.names[i].0, &self.names[i].1))).collect();
        json!({"op": "noted", "of": of, "whole": true}).to_string()
    }

    /// The reply to it.
    pub fn held(&self, of: &[usize], reply: &str) -> Vec<(usize, Json)> {
        let mut reply = parse(reply);
        let mut all = match reply["ok"].take() {
            Json::Array(all) => all,
            _ => Vec::new(),
        };
        let mut held = |i: usize| {
            let (handler, name, _) = &self.names[i];
            let it = all.iter_mut().find(|g| g[0] == *handler && g[1] == **name);
            let mut it = it.map_or(Json::Null, |g| g[2].take());
            in_one_order(&mut it);
            it
        };
        of.iter().map(|&i| (i, held(i))).collect()
    }

    /// Those that a replay has otherwise.
    pub fn unlike(&self) -> Vec<usize> {
        let others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        let all: BTreeSet<usize> = others.iter().map(|(i, ..)| *i).collect();
        all.into_iter().collect()
    }

    /// Whether nothing but the order can have made one of the differences from `build`, which has
    /// what [`Noted::held`] gives for the build's worker: a list has the same values, moved.
    pub fn moved(&self, build: &[(usize, Json)]) -> bool {
        let others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        let mut pairs = build.iter().flat_map(|(i, held)| {
            let same = others.iter().filter(move |(j, ..)| i == j);
            same.map(move |(.., other)| (held, other))
        });
        pairs.any(|(held, other)| moved(held, other))
    }

    /// Once the controls are done: notes the first that differs by more than what is the process's.
    pub fn settle(&self, build: &[(usize, Json)]) {
        let others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        let differs = build.iter().find(|(i, held)| {
            let of = |control: bool| {
                let its = others
                    .iter()
                    .filter(move |(j, c, _)| i == j && *c == control);
                its.map(|(.., held)| held).collect::<Vec<_>>()
            };
            let mut rest = of(false);
            rest.push(held);
            match of(true)[..] {
                [a, b] => rest.iter().any(|held| held.is_null()) || !alike(a, b, &rest),
                _ => true,
            }
        });
        if let Some((i, _)) = differs {
            self.differ(*i);
        } else if crate::client::trace() {
            eprintln!("note: what differs belongs to the process, not to the order");
        }
    }

    pub fn differ(&self, i: usize) {
        *self.differs.lock().unwrap_or_else(|e| e.into_inner()) = Some(i);
    }

    pub fn found(&self) -> Option<&(u64, String, String)> {
        let i = *self.differs.lock().unwrap_or_else(|e| e.into_inner());
        self.names.get(i?)
    }
}

/// Sorts the entries whose order doesn't count, from the inside out.
fn in_one_order(held: &mut Json) {
    match held {
        Json::Array(all) => all.iter_mut().for_each(in_one_order),
        Json::Object(o) => {
            o.values_mut().for_each(in_one_order);
            if o.contains_key("u")
                && let Some(Json::Array(entries)) = o.get_mut("e")
            {
                entries.sort_by_cached_key(Json::to_string);
            }
        }
        _ => {}
    }
}

/// The parts of an object under `field`, as `[key, value]` each.
fn parts<'a>(held: &'a Json, field: &str) -> &'a [Json] {
    held[field].as_array().map_or(&[], Vec::as_slice)
}

/// Whether a list, a `Map` or a `Set` somewhere in `a` has the values it has in `b` in another order.
fn moved(a: &Json, b: &Json) -> bool {
    if a == b || a["k"] != b["k"] || a["n"] != b["n"] {
        return false;
    }
    let texts = |held: &Json| -> Vec<String> {
        let entries = parts(held, "e").iter().map(Json::to_string);
        let list = (held["k"] == "array").then(|| parts(held, "p"));
        let values = list.into_iter().flatten().map(|p| p[1].to_string());
        entries.chain(values).collect()
    };
    let (mut x, mut y) = (texts(a), texts(b));
    if x != y {
        x.sort();
        y.sort();
        if x == y {
            return true;
        }
    }
    let within = |field: &str| {
        let (a, b) = (parts(a, field), parts(b, field));
        a.len() == b.len() && (a.iter().zip(b)).any(|(a, b)| a[0] == b[0] && moved(&a[1], &b[1]))
    };
    within("p") || within("e")
}

/// Whether each of `rest` is as the controls `a` and `b` are, but for what differs between those two,
/// which made the same calls in the same order.
fn alike(a: &Json, b: &Json, rest: &[&Json]) -> bool {
    if a == b {
        return rest.iter().all(|r| *r == a);
    }
    if let (Json::String(a), Json::String(b)) = (a, b) {
        let (a, b) = (words(a), words(b));
        return rest.iter().all(|r| {
            let Some(r) = r.as_str().map(words) else {
                return false;
            };
            // The first says what type it is, but for a name.
            (a.first() == r.first() || a.first() != b.first())
                && (a.len() != b.len()
                    || a.len() == r.len()
                        && (a.iter().zip(&b).zip(&r)).all(|((a, b), r)| a != b || a == r))
        });
    }
    let field = |f: &str| a[f] == b[f];
    if !field("k") {
        return true;
    }
    if rest.iter().any(|r| r["k"] != a["k"]) {
        return false;
    }
    // An instance of a package's class is one thing. But the same values in another order aren't the
    // process's, unless the controls have them so too.
    if a["w"] == 1 || !field("n") || !field("at") {
        return rest.iter().all(|r| !moved(a, r)) || moved(a, b);
    }
    if rest.iter().any(|r| r["n"] != a["n"] || r["at"] != a["at"]) {
        return false;
    }
    // The parts both controls have, by name. The others, which are named after something of the
    // process's, by their place, where that says anything.
    let named = |held: &'_ Json, field: &str| -> HashMap<String, Json> {
        let all = parts(held, field).iter();
        all.map(|p| (p[0].to_string(), p[1].clone())).collect()
    };
    let by_name = |field: &str| {
        let both: Vec<&Json> = [a, b].into_iter().chain(rest.iter().copied()).collect();
        let (a, b) = (named(a, field), named(b, field));
        let own = |held: &&Json| -> Vec<Json> {
            let known = |p: &&Json| {
                let name = p[0].to_string();
                !(a.contains_key(&name) && b.contains_key(&name))
            };
            parts(held, field).iter().filter(known).cloned().collect()
        };
        let own: Vec<Vec<Json>> = both.iter().map(own).collect();
        let many = own[0].len();
        let placed = own.iter().all(|o| o.len() == many) && (many == 1 || field == "p");
        let places = if placed { many } else { 0 };
        let same = (0..places).all(|n| {
            let of = |part: usize| -> Vec<&Json> { own[2..].iter().map(|o| &o[n][part]).collect() };
            (0..2).all(|part| alike(&own[0][n][part], &own[1][n][part], &of(part)))
        });
        let rest: Vec<_> = rest.iter().map(|r| named(r, field)).collect();
        same && a.iter().all(|(name, a)| {
            let Some(b) = b.get(name) else { return true };
            let rest: Option<Vec<&Json>> = rest.iter().map(|r| r.get(name)).collect();
            rest.is_some_and(|rest| alike(a, b, &rest))
        })
    };
    if !by_name("p") {
        return false;
    }
    if a["u"] == 1 {
        return by_name("e");
    }
    let entries: Vec<_> = rest.iter().map(|r| parts(r, "e")).collect();
    let (a, b) = (parts(a, "e"), parts(b, "e"));
    entries.iter().all(|r| r.len() == a.len())
        && a.iter().zip(b).enumerate().all(|(n, (a, b))| {
            let of = |part: usize| -> Vec<&Json> { entries.iter().map(|r| &r[n][part]).collect() };
            alike(&a[0], &b[0], &of(0)) && alike(&a[1], &b[1], &of(1))
        })
}

/// `text` in its words and numbers and what is between them, so that a pid in an url leaves the rest
/// to compare. `a12` is `a` and `12`; a word more mixed than that is likely random, and one.
fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let run = rest.find(|c: char| !c.is_alphanumeric());
        let run = run.unwrap_or(rest.len()).max(first.len_utf8());
        let (word, after) = rest.split_at(run);
        rest = after;
        let digit = |c: char| c.is_ascii_digit();
        let turn = word.find(|c| digit(c) != digit(first));
        match turn {
            Some(at) if !word[at..].contains(|c| digit(c) == digit(first)) => {
                out.extend([&word[..at], &word[at..]]);
            }
            _ => out.push(word),
        }
    }
    out
}

/// Calls that are replayed while the build makes them.
pub(crate) struct Planned {
    /// Where they begin in [`Calls::records`].
    pub from: usize,
    /// What the build's calls gave, as they give it.
    pub replies: Mutex<Vec<Option<Arc<str>>>>,
}

impl Planned {
    /// The reply to the call that is number `i` of [`Calls::records`], when it is one of these and
    /// was made.
    fn reply(&self, i: usize) -> Option<Arc<str>> {
        let replies = self.replies.lock().unwrap_or_else(|e| e.into_inner());
        replies.get(i.checked_sub(self.from)?)?.clone()
    }
}

/// What a replay got for calls the build hadn't made yet, by their number in [`Calls::records`].
type Early = Vec<(usize, Arc<str>)>;

pub(crate) enum Failure {
    /// A replay of [`Planned`] calls can't tell, and why: the check is made again.
    Unsure(String),
    /// A reply differed: why, for the build's problem, and the first run's
    /// handle of the function called, when it was a call, to name it.
    Differs(String, Option<u64>),
    /// A replay's Node couldn't run.
    Runtime(RuntimeFailure),
    /// A replay's worker asks for the build to be run again, walking (see
    /// the worker's "Freezing"): why.
    Again(crate::walk_memo::Walk),
}

/// The worker answers "not there" for these files as often as the first run was told so: the
/// first run wrote them after it had looked. `encoded` are the images it needn't make again.
fn hide(w: &mut Worker, missed: &Json, encoded: &Json) -> Result<(), Failure> {
    let text = json!({"op": "hideFiles", "missed": missed, "encoded": encoded}).to_string();
    send(w, &text, None).map(|_| ())
}

/// The reply, unless the worker asks for the build again.
fn heard(frame: Frame) -> Result<Frame, Failure> {
    match frame.head.get("again") {
        Some(why) => Err(Failure::Again(crate::walk_memo::Walk::asked(
            why,
            &frame.head,
        ))),
        None => Ok(frame),
    }
}

enum Msg {
    /// How the first run loaded the data: always the first message.
    Loads(Arc<Loads>),
    /// A value the first run defined.
    Line(Arc<str>),
    /// Replay the first run's calls: all of them, or those of the contents and then the rest.
    Run(Arc<Calls>),
}

/// One of the replay check's workers, on a thread of its own.
pub(crate) struct Handle {
    tx: Sender<Msg>,
    result: Receiver<Result<Vec<u64>, Failure>>,
    /// Its Node's process id while it runs, so a build that ends without
    /// the check stops it at once.
    live: Arc<Mutex<Option<u32>>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pid) = *live {
            crate::client::stop_pid(pid);
        }
    }
}

impl Handle {
    /// Start a worker that loads the data again with the template and
    /// directory data modules in the reverse of the build's order
    /// ([`Orders::reverse`]) or rotated by one, then waits for the calls.
    pub fn start(boot: Boot, orders: Orders) -> Handle {
        let (tx, rx) = mpsc::channel();
        Handle::spawn(tx, move |live, cancelled| {
            work(&boot, orders, rx, live, cancelled)
        })
    }

    /// The two that replay the whole build.
    pub fn pair(boot: &Boot) -> [Handle; 2] {
        let whole = |reverse, start| Orders {
            reverse,
            start,
            only_start: false,
            control: false,
        };
        [
            Handle::start(boot.clone(), whole(true, 1)),
            Handle::start(boot.clone(), whole(false, 0)),
        ]
    }

    /// Two in one order, with all the calls (see [`Orders::control`]).
    pub fn controls(boot: &Boot, loads: &Arc<Loads>, calls: &Arc<Calls>) -> [Handle; 2] {
        let orders = Orders {
            reverse: true,
            start: 1,
            only_start: false,
            control: true,
        };
        [(); 2].map(|()| {
            let control = Handle::start(boot.clone(), orders);
            control.loads(loads.clone());
            for line in calls.lines.iter().filter(|l| l.goes_ahead()) {
                control.line(line.text.clone());
            }
            control.run(calls.clone());
            control
        })
    }

    /// Start the replays for the orders in [`Calls::starts`] that the two of the whole build don't
    /// take, a few at a time. Each has a Node of its own: what a function keeps from one order would
    /// hide what it does in the next.
    pub fn start_others(boot: &Boot, loads: &Arc<Loads>, calls: &Arc<Calls>) -> Vec<Handle> {
        let many = calls.starts.as_ref().map_or(0, |s| s.len());
        if many > MOST_STARTS {
            return Vec::new();
        }
        // A serial build runs one of the two, and only to find what 11ty's orders of starting give:
        // the rest of its calls stay as they are.
        let first = if calls.serial { 1 } else { 2 };
        let next = Arc::new(AtomicUsize::new(first));
        let starter = |_| {
            let (boot, loads, calls) = (boot.clone(), loads.clone(), calls.clone());
            let next = next.clone();
            Handle::spawn(mpsc::channel().0, move |live, cancelled| {
                loop {
                    let start = next.fetch_add(1, Ordering::SeqCst);
                    if start >= many {
                        return Ok(Vec::new());
                    }
                    // All it is sent is known already.
                    let (tx, rx) = mpsc::channel();
                    let ahead = calls.lines.iter().filter(|l| l.goes_ahead());
                    let _ = tx.send(Msg::Loads(loads.clone()));
                    for line in ahead {
                        let _ = tx.send(Msg::Line(line.text.clone()));
                    }
                    let _ = tx.send(Msg::Run(calls.clone()));
                    let orders = Orders {
                        reverse: !calls.serial,
                        start,
                        only_start: true,
                        control: false,
                    };
                    let done = work(&boot, orders, rx, live, cancelled);
                    if done.is_err() {
                        // One is enough.
                        next.store(many, Ordering::SeqCst);
                        return done;
                    }
                }
            })
        };
        (0..many.saturating_sub(first).min(STARTERS))
            .map(starter)
            .collect()
    }

    fn spawn(
        tx: Sender<Msg>,
        work: impl FnOnce(&Mutex<Option<u32>>, &AtomicBool) -> Result<Vec<u64>, Failure>
        + Send
        + 'static,
    ) -> Handle {
        let (done, result) = mpsc::channel();
        let live = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        // Requests are parsed again here, and data may nest deep: a roomy
        // stack, as for replies.
        let spawned = std::thread::Builder::new()
            .name("brrrty-node-replay".into())
            .stack_size(crate::client::REPLY_STACK)
            .spawn({
                let done = done.clone();
                let (live, cancelled) = (live.clone(), cancelled.clone());
                move || {
                    let _ = done.send(work(&live, &cancelled));
                }
            });
        if let Err(e) = spawned {
            let _ = done.send(Err(runtime(format!(
                "the replay check couldn't start: {e}"
            ))));
        }
        Handle {
            tx,
            result,
            live,
            cancelled,
        }
    }

    pub fn loads(&self, loads: Arc<Loads>) {
        let _ = self.tx.send(Msg::Loads(loads));
    }

    pub fn line(&self, line: Arc<str>) {
        let _ = self.tx.send(Msg::Line(line));
    }

    pub fn run(&self, calls: Arc<Calls>) {
        let _ = self.tx.send(Msg::Run(calls));
    }

    /// The units with a [`Record::left`] that gave something else.
    pub fn finish(self) -> Result<Vec<u64>, Failure> {
        self.result.recv().unwrap_or_else(|_| {
            Err(Failure::Runtime(RuntimeFailure {
                message: "the replay check stopped".into(),
                stderr_tail: Vec::new(),
                stopped: false,
                again: false,
            }))
        })
    }
}

fn runtime(why: impl Into<String>) -> Failure {
    Failure::Runtime(RuntimeFailure {
        message: why.into(),
        stderr_tail: Vec::new(),
        stopped: false,
        again: false,
    })
}

/// A request of the replay check, and what a failure of it means.
fn send(w: &mut Worker, text: &str, feed: Option<&str>) -> Result<Frame, Failure> {
    w.exchange(text, feed, "a request of the replay check")
        .map_err(failed)
        .and_then(heard)
}

fn failed(f: RuntimeFailure) -> Failure {
    if f.message.contains("longer than the first run allows") {
        // Slow is not impure: nothing here shows a reply would differ.
        Failure::Runtime(RuntimeFailure {
            message: format!(
                "the replay check gave up waiting: {}. The data or a function may only be slow when it runs again (a busy machine, work the first run did once), not impure: Brrrty can't tell which, so it couldn't check the pages' calls",
                f.message
            ),
            ..f
        })
    } else {
        Failure::Runtime(f)
    }
}

/// How many floors a request is allowed at least. Running out ends a build
/// whose pages may all be right, and waiting longer only delays the error for
/// one that is stuck, so it is generous: a call has taken over 10 s the second
/// time on a site that was byte-identical without the check (a busy machine,
/// two replays at once, work queued ahead of it).
const PATIENCE: u32 = 12;

/// A request may take a while again, but not without end: the first run
/// finished. Nothing tells a stuck call from a slow one but the time it takes.
fn deadline(slowest: Duration) -> Duration {
    (slowest * 4).max(floor() * PATIENCE)
}

/// The unit of the least a replay's request is allowed (see [`PATIENCE`]):
/// 10 s, or `BRRRTY_JS_REPLAY_FLOOR_MS` (for the tests, which can't wait two
/// minutes for a stuck call).
fn floor() -> Duration {
    static FLOOR: std::sync::LazyLock<Duration> = std::sync::LazyLock::new(|| {
        std::env::var("BRRRTY_JS_REPLAY_FLOOR_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_secs(10))
    });
    *FLOOR
}

fn work(
    boot: &Boot,
    orders: Orders,
    rx: Receiver<Msg>,
    live: &Mutex<Option<u32>>,
    cancelled: &AtomicBool,
) -> Result<Vec<u64>, Failure> {
    if cancelled.load(Ordering::SeqCst) {
        return Ok(Vec::new());
    }
    let mut w = Worker::start_as(&boot.node, &boot.root, boot.run_mode, Some(boot))
        .map_err(|e| runtime(format!("the replay check couldn't start Node: {e}")))?;
    *live.lock().unwrap_or_else(|e| e.into_inner()) = Some(w.pid());
    // Node is starting; the first run's loads arrive when it has made them.
    let out = match rx.recv() {
        Ok(Msg::Loads(loads)) => {
            let out = work_with(&mut w, &loads, orders, rx, cancelled);
            // Stopped in the middle of a write, it would leave the file empty. A Node that can't
            // answer has nothing left to finish.
            if !cancelled.load(Ordering::SeqCst) {
                let _ = send(&mut w, r#"{"op":"filesWritten"}"#, None);
            }
            out
        }
        // The build ended without the check.
        _ => Ok(Vec::new()),
    };
    if crate::client::trace() {
        eprintln!(
            "note: the largest reply of a replay has {} bytes",
            w.largest_reply
        );
    }
    // Its process id is no longer this worker's once it is dropped.
    *live.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // Nothing of it is needed any more: no waiting for Node to wind down.
    w.stop();
    out
}

fn work_with(
    w: &mut Worker,
    loads: &Loads,
    orders: Orders,
    rx: Receiver<Msg>,
    cancelled: &AtomicBool,
) -> Result<Vec<u64>, Failure> {
    if cancelled.load(Ordering::SeqCst) {
        return Ok(Vec::new());
    }
    // Replies are compared as text.
    w.decode.store(false, std::sync::atomic::Ordering::Relaxed);
    // A replay's loads run in another order, several modules in one
    // request, so each request is allowed what all of the first run's
    // loads took together, four times over.
    w.deadline = Some(deadline(loads.took));
    // Files run as strict only so a write to a frozen value is seen.
    if !loads.plain {
        send(w, r#"{"op":"asWritten"}"#, None)?;
    }
    // The template and template/directory data modules run in the
    // reverse of the build's order in one worker, and rotated by one
    // (the first last) in the other: a rotation moves every module's
    // place, which the reverse leaves alone for the middle one.
    hide(w, &loads.missed, &loads.encoded)?;
    let mut early = loads_reordered(w, loads, orders.reverse, cancelled).and_then(|()| {
        let begun = send(
            w,
            if loads.plain {
                r#"{"op":"callsBegin","plain":true}"#
            } else {
                r#"{"op":"callsBegin"}"#
            },
            None,
        )?;
        if begun.head.get("handles").and_then(Json::as_u64) != Some(loads.load_handles) {
            return Err(Failure::Differs(
                "the JavaScript data gave different functions when it loaded again, so Brrrty can't check that the functions' results don't depend on the order pages call them".into(),
                None,
            ));
        }
        Ok(())
    });
    // Of the planned calls: what they are, and what this replay got before the build did.
    let mut waiting: Option<(Arc<Calls>, Early)> = None;
    loop {
        match rx.recv() {
            Ok(Msg::Line(line)) => {
                if early.is_ok()
                    && let Err(f) = w.write_line(&line)
                {
                    early = Err(Failure::Runtime(f));
                }
            }
            Ok(Msg::Loads(_)) => {}
            Ok(Msg::Run(calls)) => {
                early?;
                if calls.planned.is_some() && !orders.only_start {
                    let got = planned(w, &calls, orders).map_err(unsure)?;
                    waiting = Some((calls, got));
                    early = Ok(());
                    continue;
                }
                if let Some((calls, got)) = waiting.take() {
                    // The build has made them all.
                    compare_early(&calls, got)?;
                }
                let done = hide(w, &calls.missed, &calls.encoded)
                    .and_then(|()| replay(w, &calls, orders, &mut Vec::new()));
                if !calls.more || orders.only_start {
                    // Of a serial build's two, only the reverse has the contents of all pages before
                    // the first layout, as 11ty and the build do.
                    let counts = !orders.only_start && (orders.reverse || !calls.serial);
                    if let (Some(noted), Ok(_), true) = (&calls.noted, &done, counts) {
                        noted.compare(w, orders.control)?;
                    }
                    return done;
                }
                // The renders to compare from the order they left are the layouts': none so far.
                early = done.map(|_| ());
            }
            // The build ended without the check.
            Err(_) => return Ok(Vec::new()),
        }
    }
}

fn unsure(f: Failure) -> Failure {
    Failure::Unsure(match f {
        Failure::Unsure(why) | Failure::Differs(why, _) => why,
        Failure::Runtime(f) => f.message,
        Failure::Again(walk) => walk.why,
    })
}

/// Replay `calls`, the last of which the build is yet to make.
fn planned(w: &mut Worker, calls: &Calls, orders: Orders) -> Result<Early, Failure> {
    let leave = |w: &mut Worker, on: bool| {
        let text = json!({"op": "leaveFiles", "on": on}).to_string();
        let got = send(w, &text, None)?;
        match got.head.get("why").and_then(Json::as_str) {
            Some(why) => Err(Failure::Unsure(format!(
                "the site's code may change files ({why})"
            ))),
            None => Ok(()),
        }
    };
    let mut got = Vec::new();
    leave(w, true)?;
    hide(w, &calls.missed, &calls.encoded)?;
    replay(w, calls, orders, &mut got)?;
    leave(w, false)?;
    Ok(got)
}

/// Compare what a replay got for planned calls with what they gave the build since.
fn compare_early(calls: &Calls, got: Early) -> Result<(), Failure> {
    for (i, got) in got {
        let made = calls.planned.as_ref().and_then(|p| p.reply(i));
        if made.is_none_or(|made| !same_body(&got, &made)) {
            return Err(Failure::Unsure(difference(&calls.records[i], &got)));
        }
    }
    Ok(())
}

/// Load the data again with the template and directory data files and
/// the templates evaluated in another order (`reverse`, or the first
/// run's rotated by one), as 11ty evaluates each when its file finishes
/// loading, in an order of its own; then their loads in the first run's
/// order, each compared with the first run's reply. Each load gets the
/// clock and random values it read the first time.
///
/// Between the two orders every module's place changes (the rotation
/// moves each one), so a page that shows its own module's place (a
/// shared counter it read at load) differs in one of them. A
/// dependence that comes out the same in the build's order, its reverse
/// and its rotation is not seen.
fn loads_reordered(
    w: &mut Worker,
    log: &Loads,
    reverse: bool,
    cancelled: &AtomicBool,
) -> Result<(), Failure> {
    let feed = |r: &LoadRecord| r.clock.as_deref().unwrap_or("[]").to_string();
    // The build ended without the check (it failed, or was sent back):
    // nothing more is loaded for it.
    let send = |w: &mut Worker, text: &str, feed: Option<&str>| {
        if cancelled.load(Ordering::SeqCst) {
            return Err(runtime("the replay check was stopped".to_string()));
        }
        send(w, text, feed)
    };
    // A replay worker, handed no clock of its own: each load brings its own.
    send(w, r#"{"op":"feedClock","values":[]}"#, None)?;
    // The config, its argument and the setup before the first template or data file load run
    // first, in the build's order, as they do before any module code in the build: a loader
    // the config registers (`import "tsx/esm"`) must be in place when a template imports.
    let first_load = log
        .loads
        .iter()
        .position(|r| matches!(r.kind, LoadKind::Template | LoadKind::Data))
        .unwrap_or(log.loads.len());
    let split = log.global_end.max(first_load).min(log.loads.len());
    for r in &log.loads[..split] {
        send(w, &r.text, Some(&feed(r)))?;
    }
    let tail = &log.loads[split..];
    let mut items: Vec<(usize, Json)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for (i, r) in tail.iter().enumerate() {
        let kind = match r.kind {
            LoadKind::Template => "template",
            // A data file's module runs once, on its first load.
            LoadKind::Data if seen.insert(r.path.as_str()) => "data",
            _ => continue,
        };
        let clock: Json = parse_reply(feed(r).as_bytes()).unwrap_or(json!([]));
        items.push((i, json!({"kind": kind, "path": r.path, "feed": clock})));
    }
    if reverse {
        items.reverse();
    } else if !items.is_empty() {
        items.rotate_left(1);
    }
    let got = send(
        w,
        &json!({"op": "preload", "items": items.iter().map(|(_, j)| j.clone()).collect::<Vec<_>>()})
            .to_string(),
        None,
    )?;
    let consumed: Vec<usize> = got
        .head
        .get("consumed")
        .and_then(Json::as_array)
        .map(|a| a.iter().map(|n| n.as_u64().unwrap_or(0) as usize).collect())
        .unwrap_or_default();
    let mut used: HashMap<usize, usize> = HashMap::new();
    for ((i, _), n) in items.iter().zip(consumed) {
        used.insert(*i, n);
    }
    for (i, r) in tail.iter().enumerate() {
        // What its module code read ran already.
        let skip = used.get(&i).copied().unwrap_or(0);
        let rest = if skip == 0 {
            feed(r)
        } else {
            let all: Json = parse_reply(feed(r).as_bytes()).unwrap_or(json!([]));
            Json::Array(unread(all.as_array().map_or(&[], Vec::as_slice), skip)).to_string()
        };
        let got = send(w, &r.text, Some(&rest))?;
        if !same_body(&got.body, &r.body) {
            let shown = Path::new(&r.path)
                .strip_prefix(&log.root)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| {
                    if r.path.is_empty() {
                        "a file".to_string()
                    } else {
                        r.path.clone()
                    }
                });
            return Err(Failure::Differs(
                format!(
                    "{shown} gives different data when the templates and template and directory data files load in another order: 11ty runs each one's module code as its file finishes loading, in an order of its own, so module state they share (a counter, a registry) follows that order, which Brrrty can't know"
                ),
                None,
            ));
        }
    }
    Ok(())
}

/// The entries of a clock record (see `ambient` in the worker) after its
/// first `skip` reads. An entry is one read, or as many as its third item.
fn unread(entries: &[Json], mut skip: usize) -> Vec<Json> {
    let mut rest = Vec::new();
    for entry in entries {
        let reads = entry.get(2).and_then(Json::as_u64).unwrap_or(1) as usize;
        if skip >= reads {
            skip -= reads;
            continue;
        }
        let mut entry = entry.clone();
        if skip > 0 {
            entry[2] = json!(reads - skip);
            skip = 0;
        }
        rest.push(entry);
    }
    rest
}

/// See [`Calls::phases`].
#[derive(Default)]
struct Phase {
    /// By index into [`Calls::lines`].
    lines: Vec<usize>,
    /// By index into [`Calls::records`].
    records: Vec<usize>,
}

/// What `ahead` sends.
enum Step {
    /// By index into [`Calls::lines`].
    Line(usize),
    /// By index into [`Calls::records`].
    Call(usize),
    /// [`Together::calls`].
    Together(Vec<usize>),
    /// See [`Calls::unsteady`].
    Unsteady(String),
    /// Every call is made ([`Handed::end`]).
    End,
}

/// The calls of computed functions that 11ty starts all at once (see the worker's `together`), by
/// index into [`Calls::records`].
struct Together {
    /// What comes before them in their pages' units: it opens the pages.
    before: Vec<usize>,
    /// In the order they start in.
    calls: Vec<usize>,
}

impl Together {
    /// Those of `units`, which run in `order`, when one of them wrote or waited.
    fn of(calls: &Calls, units: &[Unit], order: &[usize], start: usize) -> Together {
        let mut out = Together {
            before: Vec::new(),
            calls: Vec::new(),
        };
        let Some(pages) = calls.starts.as_deref() else {
            return out;
        };
        let Some(pages) = pages.get(start).or(pages.first()) else {
            return out;
        };
        let place: HashMap<usize, usize> = pages.iter().enumerate().map(|(n, &p)| (p, n)).collect();
        for &u in order {
            let records = &units[u].records;
            let Some(last) = records.iter().rposition(|&i| calls.adds(i).is_some()) else {
                continue;
            };
            let (adds, before): (Vec<usize>, _) = records[..=last]
                .iter()
                .partition(|&&i| calls.adds(i).is_some());
            // Where the pages share a unit, one closes before the next opens: they all stay open
            // until the calls are made.
            (out.before).extend(
                before
                    .into_iter()
                    .filter(|&i| calls.records[i].op != "pageClose"),
            );
            out.calls.extend(adds);
        }
        let place = |&i: &usize| calls.adds(i).and_then(|page| place.get(&page));
        out.calls.sort_by_key(|i| (place(i), *i));
        out
    }

    /// `sequence` with these calls in one step, where the first of them or of what comes before
    /// them was.
    fn steps(self, sequence: Vec<usize>) -> Vec<Step> {
        let mine: HashSet<usize> = self.before.iter().chain(&self.calls).copied().collect();
        let mut group = Some(self);
        let mut steps = Vec::with_capacity(sequence.len());
        for i in sequence {
            if !mine.contains(&i) {
                steps.push(Step::Call(i));
            } else if let Some(group) = group.take() {
                steps.extend(group.before.into_iter().map(Step::Call));
                steps.push(Step::Together(group.calls));
            }
        }
        steps
    }
}

/// Calls on their way that the worker makes all at once (see its `together`). Each has a reply of its
/// own, which is compared as it comes and then dropped: together they may be more than fits in memory.
struct AtOnce<'a> {
    calls: &'a Calls,
    /// The id of the request that makes them: its reply comes last.
    id: u64,
    /// By id, those whose reply hasn't come: the place in the order they start in, and the index
    /// into [`Calls::records`].
    waiting: HashMap<u64, (usize, usize)>,
    /// What each added to pages in the first run, by its place.
    added: Vec<Vec<Json>>,
    /// The first run had no value from one of them.
    failed: bool,
}

impl<'a> AtOnce<'a> {
    /// The request for `order`, from the text of each, as a line to write.
    fn new(
        w: &mut Worker,
        calls: &'a Calls,
        order: &[usize],
        texts: impl Iterator<Item = String>,
    ) -> (AtOnce<'a>, String) {
        let mut waiting = HashMap::with_capacity(order.len());
        let mut text = String::from(r#"{"op":"together","calls":["#);
        for (n, (&i, call)) in order.iter().zip(texts).enumerate() {
            if n > 0 {
                text.push(',');
            }
            let (id, call) = w.line_for(&call, calls.feed(i));
            waiting.insert(id, (n, i));
            text.push_str(&call);
        }
        text.push_str("]}");
        let (id, line) = w.line_for(&text, None);
        let at_once = AtOnce {
            calls,
            id,
            waiting,
            added: vec![Vec::new(); order.len()],
            failed: false,
        };
        (at_once, line)
    }

    /// Reads every reply and compares it with the first run's, made one after another. `same`
    /// compares two replies to one call. Gives the last reply, the request's own.
    fn finish(
        mut self,
        w: &mut Worker,
        mut same: impl FnMut(&Json, &Json) -> bool,
    ) -> Result<Frame, Failure> {
        // A computed function asks nothing.
        w.answers_feed = None;
        let mut wait = w.wait();
        loop {
            let got = w
                .next_frame("a request of the replay check", &mut wait)
                .map_err(failed)?;
            if got.question {
                w.answer(&got, &mut |_: &str, _: &[brrrty_js::Value]| {
                    Err("asks for a filter in the replay check".to_string())
                })
                .map_err(runtime)?;
                continue;
            }
            let got = heard(got)?;
            if let Some((place, i)) = self.waiting.remove(&got.id) {
                self.compare(place, i, &got.body, &mut same)?;
            } else if got.id == self.id {
                self.compare_left(&got.body)?;
                return Ok(got);
            } else {
                return Err(runtime("the replay check got a reply out of order"));
            }
        }
    }

    fn compare(
        &mut self,
        place: usize,
        i: usize,
        got: &str,
        same: &mut impl FnMut(&Json, &Json) -> bool,
    ) -> Result<(), Failure> {
        let r = &self.calls.records[i];
        note_kept(got);
        // The very same text says all, and a large one takes long to read. One that names what the
        // call added is never the same: here that isn't in it.
        let gave = [r#"{"ok":"#, r#"{"waits":true,"ok":"#];
        if *r.body == *got && !r.made && gave.iter().any(|ok| got.starts_with(ok)) {
            return Ok(());
        }
        let first = result(&r.body);
        self.failed |= first.get("ok").is_none();
        // Its page isn't written, for a reason the build gives. Here it ran on, for the others to
        // find what it leaves.
        if first.get("refused").is_some() {
            return Ok(());
        }
        let (first, adds) = apart(first);
        self.added[place] = adds;
        if !r.unchecked && !same(&first, &result(got)) {
            return Err(Failure::Differs(
                difference(r, got),
                r.handle.map(u64::from),
            ));
        }
        Ok(())
    }

    /// Compares what they left on the pages, once each has been compared by itself.
    fn compare_left(&mut self, got: &str) -> Result<(), Failure> {
        let got = parse(got);
        if !self.waiting.is_empty() || got.get("ok").is_none() {
            return Err(runtime("the replay check got a reply it can't read"));
        }
        // Then no call that wrote was kept (the build follows none after one that failed), so what
        // they left on the pages here is only what the build has refused already.
        if self.failed {
            return Ok(());
        }
        if got["ok"]["running"] == true {
            return Err(Failure::Differs(
                "a computed function leaves something running that may still add to other pages' data"
                    .into(),
                None,
            ));
        }
        let (mut left, unordered) = left_by(std::mem::take(&mut self.added));
        let mut now = Left::new();
        for w in got["ok"]["written"].as_array().into_iter().flatten() {
            let on = Json::from(w.as_array().map_or(&[][..], |w| &w[..4])).to_string();
            now.insert(on, texts(&w[4]));
        }
        for on in &unordered {
            for all in [&mut left, &mut now] {
                if let Some(t) = all.get_mut(on) {
                    t.sort_unstable();
                }
            }
        }
        if left != now {
            let on = left
                .iter()
                .find(|(on, t)| now.get(*on) != Some(t))
                .map(|(on, _)| on)
                .or_else(|| now.keys().find(|on| !left.contains_key(*on)));
            return Err(Failure::Differs(
                format!(
                    "what computed functions add to other pages' data ({}) is different when the pages' functions run at the same time, as 11ty runs them",
                    on.map_or("", String::as_str)
                ),
                None,
            ));
        }
        Ok(())
    }
}

/// A reply's `ok` and what the call added to pages (see the worker's `pageAdds`), apart.
fn apart(mut reply: Json) -> (Json, Vec<Json>) {
    let mut added = Vec::new();
    let inner = reply.pointer_mut("/ok/$o").and_then(Json::as_array_mut);
    if let Some([value, writes]) = inner.map(Vec::as_mut_slice)
        && value[0] == "brrrty:result"
        && writes[0] == "brrrty:writes"
    {
        if let Json::Array(list) = writes[1].take() {
            added = list;
        }
        let value = value[1].take();
        reply["ok"] = value;
    }
    (reply, added)
}

/// What the calls left on the pages, by page and key: the texts of a value, or of a list's elements.
type Left = HashMap<String, Vec<String>>;

fn texts(list: &Json) -> Vec<String> {
    let text = |t: &Json| t.as_str().unwrap_or_default().to_string();
    list.as_array().into_iter().flatten().map(text).collect()
}

/// What `added`, by each call in the order they start in, leaves when no call takes anything from
/// another: each list in the order of the steps, then of the calls. The build puts its lists
/// together the same way (`put_together`). With the keys whose order can't be told, as a step isn't
/// known.
fn left_by(added: Vec<Vec<Json>>) -> (Left, HashSet<String>) {
    let mut parts: HashMap<String, Vec<(i64, Vec<String>)>> = HashMap::new();
    for w in added.into_iter().flatten() {
        let step = w[5].as_f64().unwrap_or(-1.0) as i64;
        let on = Json::from(w.as_array().map_or(&[][..], |w| &w[..4])).to_string();
        parts.entry(on).or_default().push((step, texts(&w[7])));
    }
    let mut unordered = HashSet::new();
    let left = parts.into_iter().map(|(on, mut parts)| {
        parts.sort_by_key(|(step, _)| *step);
        let adds = parts.iter().filter(|(_, t)| !t.is_empty()).count();
        if adds > 1 && parts.iter().any(|(step, _)| *step < 0) {
            unordered.insert(on.clone());
        }
        (on, parts.into_iter().flat_map(|(_, t)| t).collect())
    });
    (left.collect(), unordered)
}

/// One render's requests, in order.
struct Unit {
    label: Arc<str>,
    page: Option<usize>,
    records: Vec<usize>,
    /// Handles of functions made by calls that its requests use before its
    /// own replies made them: another unit must have made them.
    needs: HashSet<u64>,
    /// Its calls run with none of another's in between, in either replay: it has a list the config
    /// keeps ([`Record::lent`]). Calls in turn would never run one render's sort of it before
    /// another's first look at it.
    whole: bool,
}

impl Unit {
    /// Its calls are those of a page's layouts.
    fn layouts(&self) -> bool {
        self.label.starts_with("6 ")
    }
}

/// Every function handle in `j`: `{"$f": n}` forms, and with `fields`, a
/// request's `handle`.
fn handles_in(j: &Json, out: &mut Vec<u64>, fields: bool) {
    match j {
        Json::Array(a) => a.iter().for_each(|x| handles_in(x, out, false)),
        Json::Object(o) => {
            if let Some(n) = handle_form(j) {
                out.push(n);
                return;
            }
            for (k, v) in o {
                if fields && k == "handle" {
                    out.extend(v.as_u64());
                } else {
                    handles_in(v, out, false);
                }
            }
        }
        _ => {}
    }
}

/// The handle in a function's `{"$f": 3}` a class instance's `{"$f": 3, "$p": text}` or a function with its own conversion's `{"$f": 3, "$c": 0}`: the one
/// form a handle has, so every walker that finds, renames or compares handles reads both here.
fn handle_form(j: &Json) -> Option<u64> {
    let o = j.as_object()?;
    match o.len() {
        1 => {}
        2 if o.contains_key("$p") || o.contains_key("$c") => {}
        _ => return None,
    }
    o.get("$f")?.as_u64()
}

fn parse(text: &str) -> Json {
    parse_reply(text.as_bytes()).unwrap_or(Json::Null)
}

impl Calls {
    /// The clock and random values to hand record `i`'s replay.
    fn feed(&self, i: usize) -> Option<&str> {
        self.records[self.feeds[i]?].clock.as_deref()
    }

    /// The planned calls in the order the build should make them in, by their place among them: the
    /// reverse of the one the replay in the reverse order takes.
    pub(crate) fn against(&self) -> Vec<usize> {
        let Some(from) = self.planned.as_ref().map(|p| p.from) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for phase in self.phases().iter().rev() {
            let units = self.units(&phase.records, false);
            let sequence = sequence(&units, &order_of(self, &units, true), true);
            out.extend(sequence.iter().rev().filter_map(|i| i.checked_sub(from)));
        }
        out
    }

    /// Whether, of the calls still to replay, no request or reply names a
    /// function a call made, and none changed a kept value: every request
    /// can be sent again as it is, ahead of the replies.
    pub(crate) fn plain(&self) -> bool {
        !self.dropped
            && self.dynamic.is_empty()
            && self.records[self.replayed..]
                .iter()
                .all(|r| !r.made && !r.names_made && r.dynamic.is_empty())
    }

    /// The number of the page of record `i`, when it is one of the calls 11ty starts at once
    /// ([`Together`]).
    fn adds(&self, i: usize) -> Option<usize> {
        let r = &self.records[i];
        let (_, page) = r.text.split_once(AT).filter(|_| r.op == "pageCall")?;
        let end = page.find(|c: char| !c.is_ascii_digit());
        page[..end.unwrap_or(page.len())].parse().ok()
    }

    /// The functions that 11ty starts at once.
    pub(crate) fn started(&self) -> BTreeSet<Option<u32>> {
        (0..self.records.len())
            .filter(|&i| self.adds(i).is_some())
            .map(|i| self.records[i].handle)
            .collect()
    }

    /// The functions calls made that request `i` names: in itself, and in
    /// the dynamic definitions it needs.
    fn uses(&self, i: usize) -> Vec<u64> {
        let r = &self.records[i];
        let mut used = Vec::new();
        if r.names_made {
            handles_in(&parse(&r.text), &mut used, true);
        }
        for root in &r.dynamic {
            if let Some(d) = self.dynamic.get(root) {
                handles_in(&parse(&d.line), &mut used, false);
            }
        }
        used.retain(|h| *h >= self.load_handles);
        used
    }

    /// The calls between two changes of the collection items, in order: each with the lines
    /// that make the change before them. The layouts' calls are apart from the contents'.
    fn phases(&self) -> Vec<Phase> {
        let mut phases = vec![Phase::default()];
        let mut starts = vec![0];
        for (i, line) in self.lines.iter().enumerate().skip(self.lines_sent) {
            let Some(at) = line.changes.filter(|_| !line.dynamic) else {
                continue;
            };
            // Later lines never name an earlier change.
            if starts.last().is_some_and(|last| *last < at) {
                starts.push(at);
                phases.push(Phase::default());
            }
            if let Some(phase) = phases.last_mut() {
                phase.lines.push(i);
            }
        }
        for (i, r) in self.records.iter().enumerate().skip(self.replayed) {
            let phase = starts.partition_point(|at| *at <= r.stood) - 1;
            phases[phase].records.push(i);
        }
        let phases = self.renders_after_collections(phases);
        let Some(end) = self.contents_end else {
            return phases;
        };
        let mut split = Vec::with_capacity(phases.len() + 1);
        for mut phase in phases {
            let layouts: Vec<usize> = phase
                .records
                .extract_if(.., |i| self.records[*i].at > end)
                .collect();
            split.push(phase);
            if !layouts.is_empty() {
                split.push(Phase {
                    lines: Vec::new(),
                    records: layouts,
                });
            }
        }
        split
    }

    /// `phases` with the pages' renders that follow a config collection's call in ones of their
    /// own, so that no replay order takes a render's call ahead of it: 11ty runs every collection
    /// before any page renders. The other calls are still tried on both sides of it, as Brrrty
    /// doesn't make all of them where 11ty does.
    fn renders_after_collections(&self, phases: Vec<Phase>) -> Vec<Phase> {
        let mut out = Vec::with_capacity(phases.len());
        for mut phase in phases {
            let records = &mut phase.records;
            let last = records.iter().rposition(|&i| self.records[i].collection);
            let mut renders = Vec::new();
            if let Some(last) = last {
                let after = records.split_off(last + 1);
                let (pages, others): (Vec<_>, Vec<_>) = after
                    .into_iter()
                    .partition(|&i| self.records[i].page.is_some());
                records.extend(others);
                renders = pages;
            }
            out.push(phase);
            if !renders.is_empty() {
                out.push(Phase {
                    lines: Vec::new(),
                    records: renders,
                });
            }
        }
        out
    }

    /// The request that asks, once `records` are made, whether a list that a filter of the config
    /// gave a render that shows other pages' content is one the config keeps and changes. 11ty may
    /// try such a page again after all others, an order no replay runs.
    fn unsteady(&self, records: &[usize]) -> Option<String> {
        let renders: BTreeSet<u64> = records
            .iter()
            .map(|&i| &self.records[i])
            .filter(|r| r.lent && brrrty_js::functions::is_beside_content(r.unit))
            .map(|r| r.unit)
            .collect();
        (!renders.is_empty())
            .then(|| json!({"op": "unsteadyLists", "renders": renders}).to_string())
    }

    fn units_for(&self, records: &[usize], with_needs: bool, orders: Orders) -> Vec<Unit> {
        let mut units = self.units(records, with_needs);
        if self.serial && orders.reverse {
            // 11ty ends one page's content before it begins the next.
            for unit in &mut units {
                unit.whole |= !unit.layouts();
            }
        }
        units
    }

    fn units(&self, records: &[usize], with_needs: bool) -> Vec<Unit> {
        let mut index: HashMap<u64, usize> = HashMap::new();
        let mut units: Vec<Unit> = Vec::new();
        for &i in records {
            let r = &self.records[i];
            let u = *index.entry(r.unit).or_insert_with(|| {
                units.push(Unit {
                    label: r.label.clone(),
                    page: r.page,
                    records: Vec::new(),
                    needs: HashSet::new(),
                    whole: false,
                });
                units.len() - 1
            });
            units[u].records.push(i);
            units[u].whole |= r.lent;
        }
        if !with_needs {
            return units;
        }
        for unit in &mut units {
            let mut made: HashSet<u64> = HashSet::new();
            for &i in &unit.records {
                for h in self.uses(i) {
                    if !made.contains(&h) {
                        unit.needs.insert(h);
                    }
                }
                let r = &self.records[i];
                if r.made {
                    let mut out = Vec::new();
                    handles_in(&parse(&r.body), &mut out, false);
                    made.extend(out.into_iter().filter(|h| *h >= self.load_handles));
                }
            }
        }
        units
    }
}

/// What makes two records the same call: the function and what it was given. The rest of the
/// request says which page asks.
fn call_key(r: &Record) -> (Option<u32>, String) {
    let args = parse(&r.text).get("args").map(Json::to_string);
    (r.handle, args.unwrap_or_default())
}

/// The record whose clock and random values each record's replay is handed: its own, or, for a
/// call that read none, the same call's on another page. A function that remembers the time for
/// its arguments then remembers the same one whichever page calls it first.
///
/// Matching calls means reading their arguments, which can be large: only a function that read
/// the clock in some calls and not in others has any to match. An index into `records`.
pub(crate) fn feeds(records: &[Arc<Record>]) -> Vec<Option<usize>> {
    let handles = |read: bool| -> HashSet<Option<u32>> {
        records
            .iter()
            .filter(|r| r.op == "call" && r.clock.is_some() == read)
            .map(|r| r.handle)
            .collect()
    };
    let (read, not) = (handles(true), handles(false));
    let matched =
        |r: &Record| r.op == "call" && read.contains(&r.handle) && not.contains(&r.handle);
    let mut first: HashMap<(Option<u32>, String), usize> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        if r.clock.is_some() && matched(r) {
            first.entry(call_key(r)).or_insert(i);
        }
    }
    records
        .iter()
        .enumerate()
        .map(|(i, r)| match r.clock {
            Some(_) => Some(i),
            None if matched(r) => first.get(&call_key(r)).copied(),
            None => None,
        })
        .collect()
}

/// `early` takes what it got for the planned calls the build hasn't made yet.
fn replay(
    w: &mut Worker,
    calls: &Calls,
    orders: Orders,
    early: &mut Early,
) -> Result<Vec<u64>, Failure> {
    let interleave = orders.reverse;
    let start = if calls.serial && !orders.only_start {
        // The first is 11ty's order.
        0
    } else {
        orders.start
    };
    let orders = Orders { start, ..orders };
    if let Some(starts) = &calls.starts
        && (starts.is_empty() || starts.len() > MOST_STARTS)
    {
        return Err(Failure::Differs(
            "computed functions write onto other pages' data, and 11ty may run the pages in too many orders to try each".into(),
            None,
        ));
    }
    w.deadline = Some(deadline(calls.slowest));
    // The clock and random values the first run's calls read, by kind,
    // in the order it read them.
    let mut by_kind = serde_json::Map::new();
    for r in &calls.records {
        let Some(clock) = &r.clock else { continue };
        if let Json::Array(reads) = parse(clock) {
            for read in reads {
                if let Some(Json::String(kind)) = read.get(0)
                    && let Json::Array(list) = by_kind
                        .entry(kind.clone())
                        .or_insert_with(|| Json::Array(Vec::new()))
                {
                    list.push(read);
                }
            }
        }
    }
    send(
        w,
        &json!({"op": "feedCalls", "values": Json::Object(by_kind)}).to_string(),
        None,
    )?;
    let phases = calls.phases();
    if calls.plain() {
        let mut steps = Vec::with_capacity(calls.records.len());
        for phase in &phases {
            steps.extend(phase.lines.iter().map(|&i| Step::Line(i)));
            let units = calls.units_for(&phase.records, false, orders);
            let order = order_of(calls, &units, interleave);
            let together = Together::of(calls, &units, &order, orders.start);
            steps.extend(together.steps(sequence(&units, &order, interleave)));
            steps.extend(calls.unsteady(&phase.records).map(Step::Unsteady));
        }
        if orders.only_start {
            let end = steps.iter().rposition(|s| matches!(s, Step::Together(_)));
            steps.truncate(end.map_or(0, |end| end + 1));
        } else {
            steps.push(Step::End);
        }
        return ahead(w, calls, &steps, early, orders.reverse);
    }
    let mut st = State {
        calls,
        functions: HashMap::new(),
        defined: HashSet::new(),
        changed: calls.lines_sent,
        handed: Handed::default(),
        turns: calls.serial && orders.reverse,
        other: Vec::new(),
        moved: HashSet::new(),
    };
    for phase in &phases {
        for &i in &phase.lines {
            w.write_line(&calls.lines[i].text)
                .map_err(Failure::Runtime)?;
            st.changed = i + 1;
        }
        let units = calls.units_for(&phase.records, true, orders);
        let order = order_of(calls, &units, interleave);
        if stepped(w, &mut st, &units, &order, orders)? && orders.only_start {
            break;
        }
        if let Some(ask) = calls.unsteady(&phase.records).filter(|_| !st.turns) {
            steady(&send(w, &ask, None)?)?;
        }
    }
    // A replay of the start alone leaves out calls that take what others gave.
    if !orders.only_start {
        st.handed.end()?;
    }
    Ok(st.other)
}

/// The order a replay runs `units` in, by index.
fn order_of(calls: &Calls, units: &[Unit], interleave: bool) -> Vec<usize> {
    if interleave && calls.serial {
        let mut order: Vec<usize> = (0..units.len()).collect();
        order.sort_by_cached_key(|&i| (units[i].layouts(), page_major(&units[i]), i));
        order
    } else if interleave {
        (0..units.len()).rev().collect()
    } else {
        let mut named: Vec<usize> = (0..units.len()).collect();
        if calls.serial {
            named.sort_by_cached_key(|&i| (page_major(&units[i]), i));
        } else {
            named.sort_by(|a, b| units[*a].label.cmp(&units[*b].label).then(a.cmp(b)));
        }
        named
    }
}

/// The records of `units`, one after another in `order`.
fn sequence(units: &[Unit], order: &[usize], interleave: bool) -> Vec<usize> {
    let mut sequence = Vec::new();
    if interleave {
        // One request from each render in turn: renders that call
        // functions at the same time, as Brrrty's threads may, and as
        // 11ty never does.
        let mut active: Vec<(usize, usize)> = order.iter().map(|&u| (u, 0)).collect();
        while !active.is_empty() {
            for slot in active.iter_mut() {
                let unit = &units[slot.0];
                let to = if unit.whole {
                    unit.records.len()
                } else {
                    slot.1 + 1
                };
                sequence.extend_from_slice(&unit.records[slot.1..to]);
                slot.1 = to;
            }
            active.retain(|(u, at)| *at < units[*u].records.len());
        }
    } else {
        for &u in order {
            sequence.extend(units[u].records.iter().copied());
        }
    }
    sequence
}

/// How many requests may be on their way before their replies are read.
const AHEAD: usize = 512;

/// Send the first run's requests again, and the lines between them, in the
/// order of `steps`, ahead of their replies, and compare each reply as it comes. The result is as
/// [`Handle::finish`]'s, and `early` is [`replay`]'s.
fn ahead(
    w: &mut Worker,
    calls: &Calls,
    steps: &[Step],
    early: &mut Early,
    reverse: bool,
) -> Result<Vec<u64>, Failure> {
    let turns = calls.serial && reverse;
    let Some(mut stdin) = w.take_stdin() else {
        return Err(runtime("the replay check's Node stopped reading requests"));
    };
    let (tx, rx) = mpsc::channel::<String>();
    let (out, stdin) = std::thread::scope(|s| {
        // The requests go from a thread of their own: Node may stop
        // reading them while it waits for an answer to a question of its
        // own, and this thread must be free to answer.
        let writer = s.spawn(move || {
            for line in rx {
                if stdin
                    .write_all(line.as_bytes())
                    .and_then(|()| stdin.write_all(b"\n"))
                    .is_err()
                {
                    break;
                }
            }
            stdin
        });
        w.answer_on(Some(tx.clone()));
        let mut ids: VecDeque<u64> = VecDeque::new();
        let mut at_once: VecDeque<AtOnce> = VecDeque::new();
        let mut sent = 0;
        let mut handed = Handed::default();
        // What each kind of call cost this Node, which runs them one after another: the time
        // since the reply before (`BRRRTY_JS_TRACE`).
        let mut costs: HashMap<(&'static str, Option<u32>), (u64, Duration)> = HashMap::new();
        let mut last = Instant::now();
        let mut other = Vec::new();
        let mut moved = HashSet::new();
        // What the renders sent with a [`Record::left`] should give, in the order they were sent.
        let mut wants: VecDeque<Json> = VecDeque::new();
        let out = 'all: {
            for (done, step) in steps.iter().enumerate() {
                while sent < steps.len() && sent - done < AHEAD {
                    let line = match &steps[sent] {
                        &Step::Line(i) => calls.lines[i].text.to_string(),
                        Step::End => break,
                        Step::Together(order) => {
                            let texts = order.iter().map(|&i| calls.records[i].text.to_string());
                            let (group, line) = AtOnce::new(w, calls, order, texts);
                            at_once.push_back(group);
                            line
                        }
                        Step::Unsteady(ask) => {
                            let (id, line) = w.line_for(ask, None);
                            ids.push_back(id);
                            line
                        }
                        &Step::Call(i) => {
                            let r = &calls.records[i];
                            let own;
                            let text: &str = if !r.left.is_empty() {
                                let (t, want) = from_left(r, &mut moved);
                                wants.push_back(want);
                                own = t;
                                &own
                            } else {
                                &r.text
                            };
                            let (id, line) = w.line_for(text, calls.feed(i));
                            if !r.one_way {
                                ids.push_back(id);
                            }
                            line
                        }
                    };
                    if tx.send(line).is_err() {
                        break 'all Err(runtime(
                            "the replay check's Node stopped reading requests",
                        ));
                    }
                    sent += 1;
                }
                let r = match step {
                    Step::Line(_) => continue,
                    Step::End => match std::mem::take(&mut handed).end() {
                        Ok(()) => continue,
                        Err(f) => break 'all Err(f),
                    },
                    Step::Unsteady(_) => {
                        let mut wait = w.wait();
                        let got = match w.next_frame("a request of the replay check", &mut wait) {
                            Ok(got) => got,
                            Err(f) => break 'all Err(failed(f)),
                        };
                        if ids.pop_front() != Some(got.id) {
                            break 'all Err(runtime("the replay check got a reply out of order"));
                        }
                        match heard(got).and_then(|got| if turns { Ok(()) } else { steady(&got) }) {
                            Ok(()) => continue,
                            Err(e) => break 'all Err(e),
                        }
                    }
                    Step::Together(_) => {
                        let Some(group) = at_once.pop_front() else {
                            break 'all Err(runtime("the replay check lost a request"));
                        };
                        match group.finish(w, same_result) {
                            Ok(_) => continue,
                            Err(e) => break 'all Err(e),
                        }
                    }
                    &Step::Call(i) => &calls.records[i],
                };
                if r.one_way {
                    continue;
                }
                // The filters a JavaScript template asked for, answered as
                // the first time.
                w.answers_feed = Some(r.answers.iter().cloned().collect());
                let mut wait = w.wait();
                let got = loop {
                    match w.next_frame("a request of the replay check", &mut wait) {
                        Ok(f) if f.question => {
                            if let Err(why) =
                                w.answer(&f, &mut |_: &str, _: &[brrrty_js::Value]| {
                                    Err("asks for a filter in the replay check".to_string())
                                })
                            {
                                break 'all Err(runtime(why));
                            }
                        }
                        Ok(f) => break f,
                        Err(f) => break 'all Err(failed(f)),
                    }
                };
                if crate::client::trace() {
                    let now = Instant::now();
                    let e = costs.entry((r.op, r.handle)).or_default();
                    e.0 += 1;
                    e.1 += now - last;
                    last = now;
                }
                if ids.pop_front() != Some(got.id) {
                    break 'all Err(runtime("the replay check got a reply out of order"));
                }
                let got = match heard(got) {
                    Ok(got) => got,
                    Err(e) => break 'all Err(e),
                };
                let same = if let (Some(planned), &Step::Call(i)) = (&calls.planned, step)
                    && i >= planned.from
                {
                    // One that isn't the very same text is looked at when all are there.
                    if planned.reply(i).is_none_or(|made| *made != *got.body) {
                        early.push((i, got.body.clone()));
                    }
                    true
                } else if !r.left.is_empty() {
                    let want = wants.pop_front();
                    if !r.unchecked && want.as_ref() != Some(&result(&got.body)) {
                        other.push(r.unit);
                    }
                    true
                } else {
                    r.unchecked || same_body(&got.body, &r.body)
                };
                if !turns && let Err(f) = handed.judge(r, &got.body, same) {
                    break 'all Err(f);
                }
            }
            Ok(other)
        };
        w.answers_feed = None;
        w.answer_on(None);
        drop(tx);
        if crate::client::trace() {
            let mut costs: Vec<_> = costs.into_iter().collect();
            costs.sort_by_key(|c| std::cmp::Reverse(c.1.1));
            for ((op, handle), (n, took)) in costs.into_iter().take(20) {
                let of = handle
                    .map(|h| format!(" of function #{h}"))
                    .unwrap_or_default();
                eprintln!("note:   replay: {n} {op}{of}, {:.3} s", took.as_secs_f64());
            }
        }
        if out.is_err() {
            // The writer may be blocked on a Node that no longer reads.
            w.stop();
        }
        (out, writer.join().ok())
    });
    // For the calls still to come, if any.
    if let Some(stdin) = stdin {
        w.put_stdin(stdin);
    }
    out
}

/// The replies that differ from the first run's only in what the next filter of the expression
/// was handed (`a | f | g`): `f` gave a list it keeps, which another page's `g` has sorted since.
/// The template never sees that list. `g` has the site's own in either run, not a copy, so its
/// result tells whether the order of the pages shows. By the link's token, `f`'s call and reply.
#[derive(Default)]
struct Handed(HashMap<u64, (Arc<Record>, Box<str>)>);

impl Handed {
    /// Whether the replay may go on after a reply. `same`: it is the first run's.
    fn judge(&mut self, r: &Arc<Record>, got: &str, same: bool) -> Result<(), Failure> {
        note_kept(got);
        let both = |key: &str| {
            [&*r.body, got]
                .iter()
                .all(|body| parse(body).get(key).is_some_and(|v| !v.is_null()))
        };
        if let Some(before) = r.link.owned.and_then(|token| self.0.remove(&token))
            && !both("took")
        {
            return Err(differs(&before.0, &before.1));
        }
        if same {
            return Ok(());
        }
        // A function in the list is told apart by where it first appears (`State::same`).
        match r.link.keep {
            Some(token) if !r.made && both("lent") => {
                self.0.insert(token, (r.clone(), got.into()));
                Ok(())
            }
            _ => Err(differs(r, got)),
        }
    }

    /// Every call is made: one whose reply no other call took is a difference.
    fn end(self) -> Result<(), Failure> {
        match self.0.values().next() {
            Some((r, got)) => Err(differs(r, got)),
            None => Ok(()),
        }
    }
}

/// The reply to [`Calls::unsteady`].
fn steady(got: &Frame) -> Result<(), Failure> {
    let reply = parse(&got.body);
    match reply["ok"].as_array().map(Vec::as_slice) {
        Some([]) => Ok(()),
        Some(_) => Err(Failure::Differs(
            "a page shows the content of other pages (`templateContent`) and a list that a filter of the config keeps between pages, which the pages' calls sort in place: 11ty may render that page again after every other page, so the list's order follows them".into(),
            None,
        )),
        None => Err(runtime("the replay check got a reply it can't read")),
    }
}

/// See [`crate::client::note_kept_writes`].
fn note_kept(got: &str) {
    if got.contains("\"keptWrites\"") {
        crate::client::note_kept_writes(&parse(got));
    }
}

fn differs(r: &Record, got: &str) -> Failure {
    Failure::Differs(difference(r, got), r.handle.map(u64::from))
}

/// The first run's handles of functions calls made, to the replay's, and
/// what the replay's worker has been sent.
struct State<'c> {
    calls: &'c Calls,
    functions: HashMap<u64, u64>,
    /// The dynamic definitions the worker has.
    defined: HashSet<u32>,
    /// The lines that change items were sent up to here, by index into [`Calls::lines`].
    changed: usize,
    handed: Handed,
    /// What the calls give is of no account, only what they leave (see [`Orders::reverse`]).
    turns: bool,
    /// See [`Handle::finish`].
    other: Vec<u64>,
    /// The lists that renders of this replay have reordered (see [`from_left`]).
    moved: HashSet<u64>,
}

/// Replay one request at a time: for a build where requests name functions
/// that calls made (each worker numbers them as it makes them), or where a
/// call changed a kept value (the worker is then sent every value again). Gives whether it made the
/// calls of [`Together`], after which it stops when they are all that is asked for.
fn stepped(
    w: &mut Worker,
    st: &mut State,
    units: &[Unit],
    order: &[usize],
    orders: Orders,
) -> Result<bool, Failure> {
    let calls = st.calls;
    let unready = || {
        Failure::Differs(
            "a function made by one page's call is used by another in a way Brrrty can't check"
                .into(),
            None,
        )
    };
    let Together {
        before,
        calls: at_once,
    } = Together::of(calls, units, order, orders.start);
    let mine: HashSet<usize> = before.iter().chain(&at_once).copied().collect();
    let mut started = false;
    // Gives whether that was all.
    let mut step = |st: &mut State, w: &mut Worker, i: usize| {
        if !mine.contains(&i) {
            return st.step(w, i).map(|()| false);
        }
        if std::mem::replace(&mut started, true) {
            return Ok(false);
        }
        let known = |i: &usize| calls.uses(*i).iter().all(|h| st.functions.contains_key(h));
        if !mine.iter().all(known) {
            return Err(unready());
        }
        for &i in &before {
            st.step(w, i)?;
        }
        st.together(w, &at_once).map(|()| orders.only_start)
    };
    if orders.reverse {
        let mut active: Vec<(usize, usize)> = order.iter().map(|&u| (u, 0)).collect();
        while !active.is_empty() {
            let mut progressed = false;
            for slot in active.iter_mut() {
                let unit = &units[slot.0];
                while let Some(&i) = unit.records.get(slot.1) {
                    if !calls.uses(i).iter().all(|h| st.functions.contains_key(h)) {
                        break;
                    }
                    if step(st, w, i)? {
                        return Ok(true);
                    }
                    slot.1 += 1;
                    progressed = true;
                    if !unit.whole {
                        break;
                    }
                }
            }
            active.retain(|(u, at)| *at < units[*u].records.len());
            if !progressed && !active.is_empty() {
                return Err(unready());
            }
        }
    } else {
        let mut pending: Vec<usize> = order.to_vec();
        while !pending.is_empty() {
            let Some(pos) = pending
                .iter()
                .position(|&u| units[u].needs.iter().all(|h| st.functions.contains_key(h)))
            else {
                return Err(unready());
            };
            let u = pending.remove(pos);
            for &i in &units[u].records {
                if step(st, w, i)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(started)
}

impl State<'_> {
    fn function(&self, h: u64) -> u64 {
        if h < self.calls.load_handles {
            h
        } else {
            self.functions.get(&h).copied().unwrap_or(h)
        }
    }

    /// The first run's text with its functions renamed to the replay's.
    fn rewrite(&self, j: &Json, top: bool) -> Json {
        match j {
            Json::Array(a) => Json::Array(a.iter().map(|x| self.rewrite(x, false)).collect()),
            Json::Object(o) => {
                if let Some(h) = handle_form(j) {
                    let mut out = o.clone();
                    out.insert("$f".into(), json!(self.function(h)));
                    return Json::Object(out);
                }
                let mut out = serde_json::Map::with_capacity(o.len());
                for (k, v) in o {
                    let v = match (top, k.as_str(), v.as_u64()) {
                        (true, "handle", Some(h)) => json!(self.function(h)),
                        _ => self.rewrite(v, false),
                    };
                    out.insert(k.clone(), v);
                }
                Json::Object(out)
            }
            other => other.clone(),
        }
    }

    /// `text`, request `i`'s, in this worker's terms, once the worker has the dynamic definitions it
    /// needs.
    fn request(&mut self, w: &mut Worker, i: usize, text: &str) -> Result<String, Failure> {
        let r = &self.calls.records[i];
        for root in &r.dynamic {
            if self.defined.contains(root) {
                continue;
            }
            if let Some(d) = self.calls.dynamic.get(root) {
                let line = self.rewrite(&parse(&d.line), false).to_string();
                w.write_line(&line).map_err(Failure::Runtime)?;
                for link in &d.links {
                    w.write_line(link).map_err(Failure::Runtime)?;
                }
                self.defined.insert(*root);
            }
        }
        Ok(if r.names_made {
            self.rewrite(&parse(text), true).to_string()
        } else {
            text.to_string()
        })
    }

    /// Make `order`, calls 11ty starts at once, and compare what they give.
    fn together(&mut self, w: &mut Worker, order: &[usize]) -> Result<(), Failure> {
        let mut texts = Vec::with_capacity(order.len());
        for &i in order {
            texts.push(self.request(w, i, &self.calls.records[i].text)?);
        }
        let (group, line) = AtOnce::new(w, self.calls, order, texts.into_iter());
        w.write_line(&line).map_err(Failure::Runtime)?;
        let got = group.finish(w, |a, b| self.same(a, b) || same_result(a, b))?;
        self.forgotten(w, &got)
    }

    /// Send the first run's request `i` again, and compare the reply.
    fn step(&mut self, w: &mut Worker, i: usize) -> Result<(), Failure> {
        let r = &self.calls.records[i];
        let (plain, want) = if !r.left.is_empty() {
            let (text, want) = from_left(r, &mut self.moved);
            (Cow::Owned(text), want)
        } else {
            (Cow::Borrowed(&*r.text), Json::Null)
        };
        let text = &self.request(w, i, &plain)?;
        if r.one_way {
            let (_, line) = w.line_for(text, None);
            return w.write_line(&line).map_err(Failure::Runtime);
        }
        w.answers_feed = Some(r.answers.iter().cloned().collect());
        let got = send(w, text, self.calls.feed(i));
        w.answers_feed = None;
        let got = got?;
        // A function made by a call is matched up with the first run's as
        // it first appears.
        let same = if r.unchecked {
            // It ran on what a call sent with it had changed: the first
            // run made nothing of its reply.
            true
        } else if !r.left.is_empty() {
            // Functions it made still go by their places.
            let same = if r.made || got.made {
                self.same(&want, &result(&got.body))
            } else {
                want == result(&got.body)
            };
            if !same {
                self.other.push(r.unit);
            }
            true
        } else if r.made || got.made {
            self.same(&result(&r.body), &result(&got.body))
        } else {
            same_body(&got.body, &r.body)
        };
        if !self.turns {
            self.handed.judge(r, &got.body, same)?;
        }
        self.forgotten(w, &got)
    }

    /// Sends the worker every value again when `got` says it forgot them.
    fn forgotten(&mut self, w: &mut Worker, got: &Frame) -> Result<(), Failure> {
        if got.head.get("dropShared").is_some() {
            // The worker forgot its values: every one again, made afresh.
            send(w, r#"{"op":"resetDefs"}"#, None)?;
            for (i, line) in self.calls.lines.iter().enumerate() {
                if line.goes_ahead() || (!line.dynamic && i < self.changed) {
                    w.write_line(&line.text).map_err(Failure::Runtime)?;
                }
            }
            self.defined.clear();
        }
        Ok(())
    }

    /// Whether a replay's reply is the first run's, functions made by calls
    /// matched up as they first appear.
    fn same(&mut self, a: &Json, b: &Json) -> bool {
        match (a, b) {
            (Json::Array(x), Json::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| self.same(p, q))
            }
            (Json::Object(x), Json::Object(y)) => {
                if let (Some(m), Some(n)) = (handle_form(a), handle_form(b)) {
                    let handle = if m < self.calls.load_handles {
                        m == n
                    } else {
                        *self.functions.entry(m).or_insert(n) == n
                    };
                    return handle && x.get("$p") == y.get("$p");
                }
                x.len() == y.len()
                    && x.iter()
                        .all(|(k, v)| y.get(k).is_some_and(|w| self.same(v, w)))
            }
            (x, y) => x == y,
        }
    }
}

/// A reply without what only says which of this worker's objects a call read (`itemReads`,
/// `itemTraps`: ids each worker numbers as it meets them), which is no part of the result.
fn result(body: &str) -> Json {
    let mut j = parse(body);
    if let Json::Object(o) = &mut j {
        o.remove("itemReads");
        o.remove("itemTraps");
        o.remove("itemKeys");
        // What a call kept from an earlier one may spare it the wait; what it gives is compared.
        o.remove("waits");
        // Which list of the site's own a filter gave, and what the next did with it.
        o.remove("lent");
        o.remove("took");
        o.remove("resorted");
        // Told once each, by the build's worker alone.
        o.remove("held");
        o.remove("itemWrites");
        o.remove("noted");
        o.remove("keptWrites");
        // Said by the build's own calls only.
        o.remove("wroteOnto");
        // What a render read isn't what it gives: one that remembers a text reads less.
        o.remove("names");
    }
    j
}

/// The request of a call with a [`Record::left`], in a replay where renders reordered the lists
/// `moved` before it, and the reply it should get. Those lists are given as they were left, as in
/// 11ty, and the others as they were made: this call is then the first to reorder them.
fn from_left(r: &Record, moved: &mut HashSet<u64>) -> (String, Json) {
    let id = |m: &Json| m.get("list").and_then(Json::as_u64);
    let given: Vec<&Json> = r
        .left
        .iter()
        .filter(|m| id(m).is_some_and(|l| moved.contains(&l)))
        .collect();
    let text = match r.text.strip_prefix('{') {
        Some(rest) if !given.is_empty() => {
            format!("{{\"left\":{},{rest}", json!(given))
        }
        _ => r.text.to_string(),
    };
    let mut want = result(&r.body);
    if let Json::Object(o) = &mut want
        && let Some(Json::Array(mut moves)) = o.remove("moves")
    {
        moves.retain(|m| id(m).is_some_and(|l| !moved.contains(&l)));
        moved.extend(moves.iter().filter_map(id));
        if !moves.is_empty() {
            o.insert("moves".into(), Json::Array(moves));
        }
    }
    (text, want)
}

/// Whether two replies are the same. (A thrown error is its name and
/// message: its stack names positions in code each worker wraps its own
/// way, which says nothing about the order the code ran in.)
fn same_body(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    same_result(&result(a), &result(b))
}

/// [`same_body`] of two replies as [`result`] gives them.
fn same_result(x: &Json, y: &Json) -> bool {
    if x == y {
        return true;
    }
    let key = |j: &Json| {
        let t = j.get("thrown")?;
        Some((t.get("name").cloned(), t.get("message").cloned()))
    };
    match (key(x), key(y)) {
        (Some(p), Some(q)) => p == q,
        // A refusal is not order-dependent state: both runs refused, and the text names the
        // function by the file each worker loaded it from, which differs per worker.
        _ => x.get("refused").is_some() && y.get("refused").is_some(),
    }
}

/// The message for a reply that differs on the replay.
fn difference(r: &Record, got: &str) -> String {
    let full = |body: &str| {
        let j = parse(body);
        match (j.get("refused"), j.get("thrown"), j.get("ok")) {
            (Some(why), _, _) => format!("refused: {}", why.as_str().unwrap_or("")),
            (_, Some(t), _) => format!(
                "threw {}",
                t.get("message").and_then(Json::as_str).unwrap_or("")
            ),
            (_, _, Some(v)) => v.to_string(),
            _ => j.to_string(),
        }
    };
    let (mut first, mut second) = (full(&r.body), full(got));
    if first == second {
        // The values print the same, so the reply differs elsewhere: show all of each.
        (first, second) = (r.body.to_string(), got.to_string());
    }
    // Where the two first differ, in characters. A difference past the
    // short prefix shown for each would otherwise read as two equal texts.
    let at = first
        .chars()
        .zip(second.chars())
        .position(|(x, y)| x != y)
        .unwrap_or_else(|| first.chars().count().min(second.chars().count()));
    let (first, second, near) = if at < 60 {
        let cut = |t: &str| {
            let mut s: String = t.chars().take(80).collect();
            if t.chars().count() > 80 {
                s.push('…');
            }
            s
        };
        (cut(&first), cut(&second), String::new())
    } else {
        let window = |t: &str| {
            let from = at - 20;
            let mut s: String = t.chars().skip(from).take(60).collect();
            if t.chars().count() > from + 60 {
                s.push('…');
            }
            format!("…{s}")
        };
        (
            window(&first),
            window(&second),
            format!("; they first differ at character {}", at + 1),
        )
    };
    let what = match r.op {
        "call" => "{fn}, which a template calls,",
        "pageCall" | "pageVars" => "{fn}, a computed or permalink function,",
        "render" => "a JavaScript template's render",
        "renderString" => "a custom extension's compile",
        _ => "a function from JavaScript data",
    };
    let place = match where_(&r.label) {
        Some(w) => format!(" ({w})"),
        None => String::new(),
    };
    format!(
        "{what}{place} gives a different result when the pages' calls, or the templates' and data files' module code, run in another order ({} the first time, {} the second{near}): the first call changed state the code keeps (a library that loads a language or plugin on first use, a counter, a registry), so the result follows 11ty's own page order, which differs between 11ty and Brrrty",
        first, second
    )
}

/// The place of a render in 11ty's order: the data of every page first (the
/// labels' phases 1 to 4, by name), then each page's content and layouts
/// together, the pages in the build's order (not the order of their names).
fn page_major(unit: &Unit) -> (u8, usize, String, String) {
    let label = &unit.label;
    let (phase, rest) = label.split_once(' ').unwrap_or(("", label));
    match unit.page {
        Some(page) => (1, page, String::new(), phase.to_string()),
        None => (0, 0, phase.to_string(), rest.to_string()),
    }
}

/// A render's name as a message shows it: "in the content of src/a.njk".
fn where_(label: &str) -> Option<String> {
    let (kind, rest) = label.split_once(' ')?;
    let page = |rest: &str| match rest.rsplit_once(' ') {
        Some((file, n)) if n.parse::<usize>().is_ok() => format!("page {n} of {file}"),
        _ => rest.to_string(),
    };
    Some(match kind {
        "1" => format!("computing the data of {}", rest.strip_prefix("load ")?),
        "2" => format!("placing {}", page(rest.strip_prefix("place ")?)),
        "3" => format!(
            "computing the data of {}",
            page(rest.strip_prefix("page ")?)
        ),
        "4" => format!("in the data schema of {}", rest.strip_prefix("schema ")?),
        "5" => format!("in the content of {}", rest.strip_prefix("content ")?),
        "6" => format!("in the layouts of {}", rest.strip_prefix("layout ")?),
        _ => return None,
    })
}

#[cfg(test)]
mod difference_tests {
    use super::*;

    fn record(body: &str) -> Record {
        Record {
            unit: 0,
            label: Arc::from("5 content src/a.md"),
            page: None,
            op: "render",
            handle: None,
            text: "".into(),
            body: body.into(),
            clock: None,
            made: false,
            dynamic: Vec::new(),
            names_made: false,
            answers: Vec::new(),
            one_way: false,
            unchecked: false,
            images: false,
            link: Default::default(),
            lent: false,
            collection: false,
            left: Vec::new(),
            at: 0,
            stood: 0,
        }
    }

    #[test]
    fn late_difference_shows_where_and_both_sides() {
        let head = "x".repeat(300);
        let a = format!(r#"{{"ok":"{head}AAAA tail"}}"#);
        let b = format!(r#"{{"ok":"{head}BBBB tail"}}"#);
        let msg = difference(&record(&a), &b);
        assert!(msg.contains("first differ at character 302"), "{msg}");
        assert!(msg.contains("AAAA tail"), "{msg}");
        assert!(msg.contains("BBBB tail"), "{msg}");
    }

    #[test]
    fn names_the_cause_class() {
        let msg = difference(&record(r#"{"ok":"a"}"#), r#"{"ok":"b"}"#);
        assert!(
            msg.contains("first call changed state the code keeps"),
            "{msg}"
        );
        assert!(
            msg.contains("loads a language or plugin on first use"),
            "{msg}"
        );
        assert!(msg.contains("11ty's own page order"), "{msg}");
    }
}

#[cfg(test)]
mod noted_tests {
    use super::*;

    fn list(items: &[&str]) -> Json {
        let parts: Vec<_> = (items.iter().enumerate())
            .map(|(i, v)| json!([i.to_string(), format!("string:{v}")]))
            .collect();
        json!({"k": "array", "n": items.len(), "p": parts})
    }

    fn set(items: &[&str]) -> Json {
        let entries: Vec<_> = items
            .iter()
            .map(|v| json!([format!("string:{v}"), 0]))
            .collect();
        let mut set = json!({"k": "set", "n": items.len(), "u": 1, "e": entries, "p": []});
        in_one_order(&mut set);
        set
    }

    #[test]
    fn what_two_replays_in_one_order_have_otherwise_is_the_processs() {
        let same = |a: &Json, b: &Json, build: &Json| alike(a, b, &[build]);
        let n = |n: u32| json!(format!("number:{n}"));
        assert!(same(&n(11), &n(12), &n(13)));
        assert!(!same(&n(11), &n(12), &json!("null:null")));
        assert!(!same(&n(11), &n(11), &n(13)));
        let (a, b) = (list(&["/a/ 11", "/b/ 11"]), list(&["/a/ 12", "/b/ 12"]));
        assert!(same(&a, &b, &list(&["/a/ 13", "/b/ 13"])));
        assert!(!same(&a, &b, &list(&["/b/ 13", "/a/ 13"])));
        assert!(!same(&a, &b, &list(&["/a/ 13", "/b/ 13", "/a/ 13"])));
        let (a, b) = (list(&["a11", "t/x-A9b"]), list(&["a12", "t/x-cc1"]));
        assert!(same(&a, &b, &list(&["a13", "t/x-0Zq"])));
        assert!(!same(&a, &b, &list(&["b13", "t/x-0Zq"])));
        let (a, b) = (set(&["x", "11"]), set(&["x", "12"]));
        assert!(same(&a, &b, &set(&["x", "13"])));
        assert!(!same(&a, &b, &set(&["y", "13"])));
        // So is a name that is the process's, but not what it names.
        let by = |pid: &str, l: Json| json!({"k": "object", "p": [[pid, l]]});
        let (a, b) = (by("11", list(&["a", "b"])), by("12", list(&["a", "b"])));
        assert!(same(&a, &b, &by("13", list(&["a", "b"]))));
        assert!(!same(&a, &b, &by("13", list(&["b", "a"]))));
        // One a package made is one thing.
        let made =
            |v: &str| json!({"k": "object", "w": 1, "p": [["pid", v], ["urls", list(&[v])]]});
        assert!(same(&made("1"), &made("2"), &made("3")));
        assert!(!same(&made("1"), &made("1"), &made("3")));
        // Of an object, what only one of them has is left out, and what both have is compared.
        let held = |own: &str, u: &str| json!({"k": "object", "p": [["u", u], [own, 1]]});
        assert!(same(&held("a", "x"), &held("b", "x"), &held("c", "x")));
        assert!(!same(&held("a", "x"), &held("b", "x"), &held("c", "y")));
    }

    #[test]
    fn a_list_with_its_values_moved_follows_the_order() {
        assert!(moved(&list(&["a", "b"]), &list(&["b", "a"])));
        assert!(!moved(&list(&["a", "b"]), &list(&["a", "c"])));
        assert!(!moved(&set(&["a", "b"]), &set(&["b", "a"])));
        let within = |l: Json| json!({"k": "object", "p": [["log", l], ["pid", "number:1"]]});
        assert!(moved(
            &within(list(&["a", "b"])),
            &within(list(&["b", "a"]))
        ));
    }
}

#[cfg(test)]
mod handle_form_tests {
    use super::*;

    /// A function and a class instance are both handles in one form, so the walkers that find
    /// them (`handles_in`) read the same set, whichever a reply holds.
    #[test]
    fn a_class_instance_is_found_like_a_function() {
        let j: Json = serde_json::from_str(
            r#"{"$o":[["f",{"$f":7}],["i",{"$f":9,"$p":"4 min"}],["l",[{"$f":11,"$p":"x"}]]]}"#,
        )
        .unwrap();
        let mut out = Vec::new();
        handles_in(&j, &mut out, false);
        assert_eq!(out, [7, 9, 11]);
        assert_eq!(handle_form(&j), None);
    }
}

#[cfg(test)]
mod item_reads_tests {
    use super::*;

    /// Which collection items a call read is numbered by each worker as it meets them, so two
    /// workers that gave the same result in another order must not differ on it.
    #[test]
    fn the_ids_of_items_a_call_read_are_no_part_of_its_result() {
        let first = r#"{"itemReads":[5480],"ok":"4 min"}"#;
        assert!(same_body(first, r#"{"itemReads":[2981],"ok":"4 min"}"#));
        assert!(same_body(first, r#"{"ok":"4 min","itemTraps":[7]}"#));
        assert!(!same_body(first, r#"{"itemReads":[5480],"ok":"5 min"}"#));
    }
}

#[cfg(test)]
mod clock_record_tests {
    use super::*;

    #[test]
    fn the_unread_part_of_a_clock_record_counts_reads_not_entries() {
        let record = [
            json!(["now", 1, 3]),
            json!(["random", 0.5]),
            json!(["now", 2, 2]),
        ];
        let rest = |skip| Json::Array(unread(&record, skip));
        assert_eq!(rest(0), Json::Array(record.to_vec()));
        assert_eq!(
            rest(2),
            json!([["now", 1, 1], ["random", 0.5], ["now", 2, 2]])
        );
        assert_eq!(rest(3), json!([["random", 0.5], ["now", 2, 2]]));
        assert_eq!(rest(5), json!([["now", 2, 1]]));
        assert_eq!(rest(6), json!([]));
    }
}
