//! Calling functions from JavaScript data while a page is built.
//!
//! A function in JavaScript data stays in the runtime that made it, and the
//! data holds a [`Value::Function`] handle to it. The build sets a
//! [`Caller`] on each thread that renders or places pages; a template that
//! calls the function goes through it. A page that uses a function any
//! other way (prints it, compares it, passes it to a filter) records a
//! trap, as a read of a withheld key does, and the build refuses the page:
//! 11ty's output there would be JavaScript's own text for the function.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::Value;
use crate::by_address::{ByAddress, LARGE, address};
use crate::value::FnHandle;

/// Prefix of a trap recorded for a function a page couldn't use: the rest
/// is the reason, to show as it is.
pub const FUNCTION_PREFIX: &str = "function.";
/// The trap prefix for a Map a filter can't follow (not a function).
pub const MAP_PREFIX: &str = "map.";
/// The prefix of a trap for a `URL` from a JavaScript function used as anything but printed text.
pub const URL_PREFIX: &str = "url.";
pub const PRINTABLE_PREFIX: &str = "printable.";
/// The prefix of a trap for a part of JavaScript data that can't cross ([`Value::Refused`]) a page used.
pub const REFUSED_PREFIX: &str = "refused.";

/// What `this` is inside a call.
#[derive(Debug, Clone, Copy)]
pub enum This<'a> {
    /// The object the function was read from (`fmt.money(1)`, and Liquid's
    /// `{{ fmt.who }}`), as the page sees it.
    Value(&'a Value),
    /// An object as the page sees it, but reading any of these keys (`key`, and what it is in
    /// 11ty) refuses the page: parts of 11ty's `this` Brrrty doesn't model.
    Guarded(&'a Value, &'a [(&'a str, &'a str)]),
    /// Nunjucks's `this` in a config filter or shortcode: an object as the page sees it, with
    /// `ctx` (the template's variables, read-only) and, for a filter, `getVariables()`.
    Nunjucks(&'a NunjucksThis<'a>),
    /// 11ty's `config.javascriptFunctions`: the filters and shortcodes by name, as
    /// `pagination.before` gets them. 11ty's is one object for the whole build, so
    /// a write to it refuses the page.
    JavascriptFunctions,
    /// Something Brrrty doesn't model (Nunjucks's render context, 11ty's
    /// filter collection): reading any property of it refuses the page.
    Opaque(&'static str),
}

/// What a refusal says when a function read `this.ctx` and none was sent.
pub const NEEDS_CTX: &str = "\u{1}needs-ctx";

/// Which function a [`NunjucksThis`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarsThis {
    /// A Nunjucks filter: 11ty's `this` is its whole `Context`, which has `ctx` and
    /// `getVariables()`.
    NunjucksFilter,
    /// A Nunjucks shortcode, whose small `this` has `ctx`.
    NunjucksShortcode,
    /// A Liquid filter: the variables are the render's data, as `this.context.environments`.
    LiquidFilter,
}

impl VarsThis {
    /// Its name in a request to Node.
    pub fn name(self) -> &'static str {
        match self {
            VarsThis::NunjucksFilter => "filter",
            VarsThis::NunjucksShortcode => "shortcode",
            VarsThis::LiquidFilter => "liquid",
        }
    }
}

/// What a call says of the template's variables.
#[derive(Debug, Clone, Copy)]
pub enum Vars<'a> {
    /// They can be had, but the function hasn't been seen to read them: nothing is sent, and one
    /// that may read them answers [`NEEDS_CTX`] before it runs, so the caller can retry with them.
    NotSent,
    /// Brrrty doesn't have them where the function is called: it runs, and a read refuses.
    Unavailable,
    Sent(&'a std::sync::Arc<crate::eleventy::TemplateVars>),
}

impl<'a> Vars<'a> {
    /// The variables, where the call has them.
    pub fn sent(self) -> Option<&'a std::sync::Arc<crate::eleventy::TemplateVars>> {
        match self {
            Vars::Sent(vars) => Some(vars),
            Vars::NotSent | Vars::Unavailable => None,
        }
    }
}

/// What `this` is for a function that may read the template's variables: one Nunjucks calls, or
/// a Liquid filter.
#[derive(Debug, Clone, Copy)]
pub struct NunjucksThis<'a> {
    /// `page` and `eleventy`.
    pub base: &'a Value,
    /// Keys whose read refuses: parts of 11ty's `this` Brrrty doesn't model.
    pub guard: &'a [(&'a str, &'a str)],
    /// The template's variables, as `this.ctx` (a Liquid filter's `this.context.environments`).
    pub vars: Vars<'a>,
    pub kind: VarsThis,
}

/// How a call's result is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Settle {
    /// Await a promise, as Liquid and 11ty's computed data do.
    Await,
    /// Await a promise, and where it rejects take the reason as the result, as Liquid filters do
    /// in LiquidJS 9.42.0 to 10.9.0 (see [`crate::liquidjs_keeps_rejections`]). A
    /// function that throws before it returns still fails.
    AwaitOrReason,
    /// Take the result as it is, as Nunjucks does: a promise can't cross.
    AsIs,
}

/// The runtime that calls functions for the pages on this thread.
pub trait Caller: Send + Sync {
    /// Call `f` with `this` and `args`. `Err` is why the page can't use
    /// the result: the function threw, kept state between calls, changed
    /// its arguments, or returned something that can't cross.
    fn call(
        &self,
        f: FnHandle,
        this: This<'_>,
        args: &[Value],
        settle: Settle,
    ) -> Result<Value, String>;

    /// Call each of `fns` in turn, awaiting it, with `this` and `args`: the first is handed
    /// `args[0]` and each one after it the text the one before gave, as 11ty runs a page's
    /// transforms (only the first gets what `args` holds after 11ty's two). `Err` is the first that didn't give text, by its place in `fns`, and why;
    /// the ones after it don't run. With `turn`, the first call goes out when that comes.
    fn call_chain(
        &self,
        fns: &[FnHandle],
        this: This<'_>,
        args: &[Value],
        turn: Option<Turn>,
    ) -> Result<Value, (usize, ChainStop)>;

    /// Tell the runtime that [`Caller::call_chain`] will be asked for this
    /// ([`crate::runtime::JsRuntime::plan`]). Nothing is called.
    fn plan_chain(&self, fns: &[FnHandle], this: This<'_>, args: &[Value]);

    /// The render `unit` ([`Unit::id`]) is over. `Err` is why its page can't be used: a call changed
    /// what the page was given before.
    fn render_over(&self, _unit: u64) -> Result<(), String> {
        Ok(())
    }
}

/// Why [`Caller::call_chain`] stopped at a function.
pub enum ChainStop {
    /// It gave this value, which isn't text.
    NotText(Value),
    /// Its call failed: see [`Caller::call`].
    Failed(String),
}

/// The order in which calls planned ahead ([`Caller::plan_chain`]) are sent: each waits for those before it.
#[derive(Default)]
pub struct Turns {
    /// The next to go, and those after it that need no turn any more.
    state: Mutex<(usize, BTreeSet<usize>)>,
    moved: std::sync::Condvar,
}

/// The place of one call in [`Turns`]: the next may go once it is dropped or [`Turn::pass`]ed.
pub struct Turn {
    turns: Arc<Turns>,
    place: usize,
}

impl Turn {
    pub fn new(turns: &Arc<Turns>, place: usize) -> Turn {
        Turn {
            turns: turns.clone(),
            place,
        }
    }

    fn wait(&self) {
        let mut state = self.turns.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.0 < self.place {
            state = (self.turns.moved.wait(state)).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn pass(&self) {
        let mut state = self.turns.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.place >= state.0 {
            state.1.insert(self.place);
        }
        loop {
            let next = state.0;
            if !state.1.remove(&next) {
                break;
            }
            state.0 += 1;
        }
        self.turns.moved.notify_all();
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.pass();
    }
}

/// Wait for the turn, make the call go out with `send`, and let the next one go.
pub fn in_turn<T>(turn: Option<Turn>, send: impl FnOnce() -> T) -> T {
    if let Some(t) = &turn {
        t.wait();
    }
    send()
}

static TIME_EACH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on this process calls the config's functions one at a time, also where a page's
/// could go to the runtime together, so that each one's time is its own (`brrrty doctor`).
pub fn time_each_function() {
    TIME_EACH.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether [`time_each_function`] was asked for.
pub fn times_each_function() -> bool {
    TIME_EACH.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static SAFE_RESULT: Cell<bool> = const { Cell::new(false) };
}

/// A key of a collection item that a config collection's callback wrote. When the callback fails,
/// Brrrty takes none of its writes, so it doesn't have the value 11ty's item holds there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostWrite {
    /// The item's index among those the callback was given.
    pub page: usize,
    /// A key of the item's `data`, not of the item.
    pub in_data: bool,
    pub key: String,
    /// The path, from the key's value, of each key inside it that was written, in the order their
    /// object lists them, when the rest of the value is as it was. Empty: the value isn't known.
    pub inside: Vec<Vec<String>>,
}

thread_local! {
    static LOST_WRITES: RefCell<Vec<LostWrite>> = const { RefCell::new(Vec::new()) };
}

pub fn note_lost_writes(lost: Vec<LostWrite>) {
    LOST_WRITES.with_borrow_mut(|l| l.extend(lost));
}

/// What the collection callbacks called on this thread wrote since this was last asked.
pub fn take_lost_writes() -> Vec<LostWrite> {
    LOST_WRITES.take()
}

/// A key of a page that a computed function wrote, or tried to. 11ty keeps it, and Brrrty takes it
/// only where every such function's call can be followed.
#[derive(Debug, Clone)]
pub struct WroteOnto {
    /// The item's `inputPath`, `url` and `outputPath`.
    pub page: [crate::Value; 3],
    /// A key of the item's `data`, not of the item.
    pub in_data: bool,
    pub key: String,
}

thread_local! {
    static WROTE_ONTO: RefCell<Vec<WroteOnto>> = const { RefCell::new(Vec::new()) };
}

pub fn note_wrote_onto(wrote: impl IntoIterator<Item = WroteOnto>) {
    WROTE_ONTO.with_borrow_mut(|w| w.extend(wrote));
}

/// What the computed functions called on this thread wrote onto pages since this was last asked.
pub fn take_wrote_onto() -> Vec<WroteOnto> {
    WROTE_ONTO.take()
}

thread_local! {
    static CALL_REFUSED: Cell<bool> = const { Cell::new(false) };
    static GOING_ON: Cell<bool> = const { Cell::new(false) };
    /// What the refused calls of the render changed: 11ty has the change, Brrrty the values before.
    static CHANGED: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    /// Whether the render that goes on read one of [`CHANGED`].
    static CHANGED_READ: Cell<bool> = const { Cell::new(false) };
}

/// Whether the render on this thread goes on after a refused call ([`GoneOn`]). No page shows what
/// a call gives from then on, so it can't differ from 11ty's.
pub fn going_on() -> bool {
    GOING_ON.get()
}

/// The call that just ended is refused, but its function ran to its end, as in 11ty, and `changed`
/// is all it changed of the data. 11ty goes on after it, and so may the render ([`GoneOn`]).
pub fn note_whole_refusal(changed: Vec<Value>) {
    CALL_REFUSED.set(true);
    CHANGED.with_borrow_mut(|c| c.extend(changed));
}

/// The render can't go on after the call that just ended.
pub fn forget_refused_call() {
    CALL_REFUSED.set(false);
}

/// The most values [`would_give_changed`] looks at.
const LOOKED_AT: usize = 20_000;

/// The render read `v`. What it makes of a value that a refused call changed isn't what 11ty makes
/// of it, so no later call may be made.
pub fn note_value_read(v: &Value) {
    if GOING_ON.get()
        && let Some(at) = address(v)
        && CHANGED.with_borrow(|c| c.iter().any(|c| address(c) == Some(at)))
    {
        CHANGED_READ.set(true);
    }
}

/// While it lives, what the render reads goes to its output alone, which no page shows.
pub struct OnlyShown(bool);

impl OnlyShown {
    #[allow(clippy::new_without_default)]
    pub fn new() -> OnlyShown {
        OnlyShown(CHANGED_READ.get())
    }
}

impl Drop for OnlyShown {
    fn drop(&mut self) {
        CHANGED_READ.set(self.0);
    }
}

/// Whether a later call of a render that goes on may be given something as it was before a refused
/// call changed it. Its function could keep that, and show it on other pages.
pub fn would_give_changed(this: This<'_>, args: &[Value]) -> bool {
    if !GOING_ON.get() {
        return false;
    }
    let changed: HashSet<usize> = CHANGED.with_borrow(|c| c.iter().filter_map(address).collect());
    if changed.is_empty() {
        return false;
    }
    // A function that may read the variables is called with them only after it asked, before it runs.
    if CHANGED_READ.get() || matches!(this, This::Nunjucks(n) if n.vars.sent().is_some()) {
        return true;
    }
    let of_this = match this {
        This::Value(v) | This::Guarded(v, _) => Some(v),
        This::Nunjucks(n) => Some(n.base),
        This::JavascriptFunctions | This::Opaque(_) => None,
    };
    let mut seen = HashSet::new();
    let mut todo: Vec<&Value> = args.iter().chain(of_this).collect();
    while let Some(v) = todo.pop() {
        let Some(at) = address(v) else { continue };
        if changed.contains(&at) || seen.len() > LOOKED_AT {
            return true;
        }
        if !seen.insert(at) {
            continue;
        }
        match v {
            Value::Array(l) => todo.extend(l.iter()),
            Value::Object(o) => todo.extend(o.values()),
            // value-wildcard-ok: `address` gives none for the others.
            _ => {}
        }
    }
    false
}

/// A render that goes on after a call that is refused. It gives nothing in the end but that error.
#[derive(Debug)]
pub struct GoneOn<E> {
    first: Option<Refused<E>>,
    /// What renders now is given to something else than the output, which must not get it without
    /// what the refused call gave.
    pub held: bool,
}

#[derive(Debug)]
struct Refused<E> {
    error: E,
    /// What had been read by then that isn't there: the error may come from it.
    undefined: BTreeSet<String>,
    /// How many reads of other pages' content were noted: the later ones aren't the page's.
    item_reads: usize,
    /// What [`going_on`] was: the render may be made by a call of another.
    going_on: bool,
}

impl<E> Default for GoneOn<E> {
    fn default() -> Self {
        // One from an earlier render on this thread says nothing of this one.
        forget_refused_call();
        if !GOING_ON.get() {
            CHANGED.take();
            CHANGED_READ.set(false);
        }
        GoneOn {
            first: None,
            held: false,
        }
    }
}

impl<E> GoneOn<E> {
    /// Keeps `error`, which a statement ended with, where the render can go on with the next one:
    /// a call that is known whole was refused, and `only_call` says that the statement does nothing
    /// that a later one could notice but make that call.
    pub fn after(
        &mut self,
        error: E,
        only_call: impl FnOnce() -> bool,
        undefined: impl FnOnce() -> BTreeSet<String>,
    ) -> Result<(), E> {
        // Whatever holds this statement ends too: the call isn't its only one.
        if !CALL_REFUSED.take() || self.held || !only_call() {
            return Err(error);
        }
        if self.first.is_none() {
            let mut undefined = undefined();
            undefined.extend(crate::traps::hits());
            self.first = Some(Refused {
                error,
                undefined,
                item_reads: crate::traps::recorded().0,
                going_on: GOING_ON.replace(true),
            });
        }
        Ok(())
    }

    /// Whether the render goes on and what runs now is only for the output, which no page shows.
    pub fn unseen(&self) -> bool {
        self.first.is_some() && !self.held
    }

    /// The error of the first refused call the render went on after, with what had been read by
    /// then that isn't there.
    pub fn end(self) -> Option<(E, Vec<String>)> {
        let first = self.first?;
        GOING_ON.set(first.going_on);
        crate::traps::forget_item_reads_after(first.item_reads);
        Some((first.error, first.undefined.into_iter().collect()))
    }
}

/// The call that just returned gave the text of a Nunjucks `SafeString`: its caller says so
/// to the filter's engine (see [`take_safe_result`]).
pub fn mark_safe_result() {
    SAFE_RESULT.with(|s| s.set(true));
}

/// Whether the last call returned a `SafeString`'s text; clears the mark.
pub fn take_safe_result() -> bool {
    SAFE_RESULT.with(|s| s.take())
}

thread_local! {
    static CALLER: RefCell<Option<Arc<dyn Caller>>> = const { RefCell::new(None) };
    static UNIT: RefCell<Option<Unit>> = const { RefCell::new(None) };
    static CALLING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// How the config's function a call on this thread runs is named (`the
/// filter \`by_date\``), while a [`CallingGuard`] is alive.
pub fn calling() -> Option<String> {
    CALLING.with(|c| c.borrow().clone())
}

/// Names the function whose call this thread is making, until it drops.
pub struct CallingGuard(Option<String>);

impl CallingGuard {
    pub fn enter(label: String) -> CallingGuard {
        CallingGuard(CALLING.with(|c| c.borrow_mut().replace(label)))
    }
}

impl Drop for CallingGuard {
    fn drop(&mut self) {
        CALLING.with(|c| *c.borrow_mut() = self.0.take());
    }
}

/// How two calls of one expression name the value one makes and the other takes (`a | f | g`):
/// a token the engine makes, carried by the requests themselves, so a replay of the calls in
/// another order, or in another worker, hands the same value to the same call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Link {
    /// The call keeps its result under this token, if no one else holds it.
    pub keep: Option<u64>,
    /// The call's first argument is the result kept under this token.
    pub owned: Option<u64>,
}

thread_local! {
    static CONTEXT: RefCell<CallContext> = RefCell::new(CallContext::default());
}

/// What the call being made carries beyond its arguments: its link, and which arguments are
/// Nunjucks `SafeString`s. One value, so a request built again gets all of it back or none.
#[derive(Clone, Debug, Default)]
pub struct CallContext {
    pub link: Link,
    /// The positions of the arguments that are `SafeString`s.
    pub safe_args: Vec<usize>,
    /// The result is remembered for arguments that hold a `Date`, so it must not follow from the
    /// time zone changing.
    pub remembers_date: bool,
}

static NEXT_LINK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A token no other link has.
pub fn new_link() -> u64 {
    NEXT_LINK.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static OPEN_LINKS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Run `f`, what an expression evaluates between the two calls that `token` links: the arguments
/// of the second (`a | f | g(x)` calls `f`, then evaluates `x`, then calls `g`).
pub fn between_links<T>(token: u64, f: impl FnOnce() -> T) -> T {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            OPEN_LINKS.with(|o| o.borrow_mut().pop());
        }
    }
    OPEN_LINKS.with(|o| o.borrow_mut().push(token));
    let _close = Close;
    f()
}

/// The links whose first call is made and whose second waits for the call being made.
pub fn open_links() -> Vec<u64> {
    OPEN_LINKS.with(|o| o.borrow().clone())
}

/// Run `f`, a call that is one end of a link: the call it makes is the one to carry it.
pub fn linked<T>(keep: Option<u64>, owned: Option<u64>, f: impl FnOnce() -> T) -> T {
    CONTEXT.with(|c| c.borrow_mut().link = Link { keep, owned });
    let out = f();
    CONTEXT.with(|c| c.borrow_mut().link = Link::default());
    out
}

/// Run `f`, a call whose arguments at `positions` are Nunjucks `SafeString`s: the call it makes
/// carries them, so the function is handed `SafeString` objects.
pub fn with_safe_args<T>(positions: Vec<usize>, f: impl FnOnce() -> T) -> T {
    CONTEXT.with(|c| c.borrow_mut().safe_args = positions);
    let out = f();
    CONTEXT.with(|c| c.borrow_mut().safe_args.clear());
    out
}

/// Say whether the call being made has its result remembered for a `Date` among its arguments.
pub fn set_remembers_date(yes: bool) {
    CONTEXT.with(|c| c.borrow_mut().remembers_date = yes);
}

/// The context of the call being made, left in place. An operation reads it once, before
/// building its request; a request built again (the worker answered `stale`) starts from this
/// copy through [`restore_context`].
pub fn peek_context() -> CallContext {
    CONTEXT.with(|c| c.borrow().clone())
}

/// Make `context` the call being made's, for a request that is built again.
pub fn restore_context(context: &CallContext) {
    CONTEXT.with(|c| *c.borrow_mut() = context.clone());
}

/// The context of the call being made, taken: the call that asks carries it, no other.
pub fn take_context() -> CallContext {
    CONTEXT.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

thread_local! {
    static OWN_PAGE: RefCell<Option<(crate::Value, Option<f64>)>> = const { RefCell::new(None) };
}

/// The page whose template is rendering on this thread: its `page`
/// object and, on a paginated page, its number. A function the template
/// calls is told, so that it finds the page's own data among the
/// collections' items as the same objects it was handed (in 11ty they
/// are: a collection item's `data` is the page's data).
pub fn own_page() -> Option<(crate::Value, Option<f64>)> {
    OWN_PAGE.with(|p| p.borrow().clone())
}

/// What a filter that JavaScript called finds at `this.page`.
#[derive(Debug, Clone)]
pub enum CallerPage {
    /// The page, or [`crate::Value::Undefined`] when its `this` has none.
    Page(crate::Value),
    /// The filter was called on nothing: reading `this.page` throws.
    Detached,
    /// Brrrty can't tell which page 11ty has there, and why.
    Unknown(String),
}

thread_local! {
    static CALLER_PAGE: RefCell<Option<CallerPage>> = const { RefCell::new(None) };
}

struct CallerPageGuard(Option<CallerPage>);

impl Drop for CallerPageGuard {
    fn drop(&mut self) {
        let before = self.0.take();
        CALLER_PAGE.with(|c| *c.borrow_mut() = before);
    }
}

/// Run `f`, a filter that JavaScript called, with `caller` as its `this.page`.
pub fn with_caller<T>(caller: CallerPage, f: impl FnOnce() -> T) -> T {
    let _before = CallerPageGuard(CALLER_PAGE.with(|c| c.borrow_mut().replace(caller)));
    f()
}

/// The caller's page while a filter that JavaScript called runs, else `None`.
pub fn js_caller() -> Option<CallerPage> {
    CALLER_PAGE.with(|c| c.borrow().clone())
}

/// `this.page` in one of 11ty's filters: the JavaScript caller's when there is one, else the
/// page rendering on this thread. `Err` where reading it throws in 11ty, or Brrrty can't tell
/// which page it is. Read it only where 11ty's filter does.
pub fn this_page() -> Result<crate::Value, String> {
    match js_caller() {
        None => Ok(own_page().map_or(crate::Value::Undefined, |(page, _)| page)),
        Some(CallerPage::Page(page)) => Ok(page),
        Some(CallerPage::Detached) => {
            Err("Cannot read properties of undefined (reading 'page')".to_string())
        }
        Some(CallerPage::Unknown(why)) => Err(format!(
            "{}can't tell which page the filter is for: the call {why}",
            crate::REFUSAL_PREFIX
        )),
    }
}

/// Marks the renders on this thread, until it drops, as the page's whose
/// data is `data`.
pub struct OwnPageGuard(Option<(crate::Value, Option<f64>)>);

impl OwnPageGuard {
    pub fn enter(data: &indexmap::IndexMap<String, crate::Value>) -> OwnPageGuard {
        let own = match data.get("page") {
            Some(page @ crate::Value::Object(_)) => {
                let number = match data.get("pagination") {
                    Some(crate::Value::Object(p)) => match p.get("pageNumber") {
                        Some(crate::Value::Number(n)) => Some(*n),
                        _ => None,
                    },
                    _ => None,
                };
                Some((page.clone(), number))
            }
            _ => None,
        };
        OwnPageGuard(OWN_PAGE.with(|p| std::mem::replace(&mut *p.borrow_mut(), own)))
    }
}

impl Drop for OwnPageGuard {
    fn drop(&mut self) {
        let before = self.0.take();
        OWN_PAGE.with(|p| *p.borrow_mut() = before);
    }
}

static NEXT_UNIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static COLLECTION: Cell<bool> = const { Cell::new(false) };
}

/// Marks the calls on this thread, until it drops, as a config collection's: 11ty runs each before
/// any page renders, so the order check keeps them where the build made them.
pub struct CollectionGuard(bool);

impl CollectionGuard {
    pub fn enter() -> CollectionGuard {
        CollectionGuard(COLLECTION.replace(true))
    }
}

impl Drop for CollectionGuard {
    fn drop(&mut self) {
        COLLECTION.set(self.0);
    }
}

/// Whether a [`CollectionGuard`] holds on this thread.
pub fn in_collection() -> bool {
    COLLECTION.get()
}

/// The render the calls on this thread belong to (a page's content, its
/// layouts, the placing of a template's pages): its id, and a name that
/// orders it among the build's renders the same way every build.
pub fn unit() -> Option<Unit> {
    UNIT.with(|u| u.borrow().clone())
}

/// One render: see [`unit`].
#[derive(Clone)]
pub struct Unit {
    pub id: u64,
    pub label: Arc<str>,
    /// The page's place in the build's list of pages, for a render of one
    /// page's content or layouts: the order a serial build renders pages in
    /// (11ty's), which a name doesn't give (`page 10` sorts before `page 2`).
    pub page: Option<usize>,
    /// It renders the page's layouts, not its content.
    pub layouts: bool,
    /// The lists the config's filters gave it.
    pub lists: GivenLists,
    /// Whether the runtime follows what it was given, until [`render_over`].
    given: Arc<AtomicBool>,
    /// It read content that isn't there yet, where 11ty stops the template.
    missed: Arc<AtomicBool>,
    /// It may not have stopped there: it made a call after that, or a function did the reading.
    ran_past: Arc<AtomicBool>,
}

impl Unit {
    /// Whose change to shared data a call of this render makes.
    pub fn writer(&self) -> crate::traps::Writer {
        match self.page {
            Some(page) => crate::traps::Writer::Page(page),
            None => crate::traps::Writer::Data,
        }
    }
}

/// For each list a render was given by the config's filters, whether the config is known to keep it
/// and to change its order: other pages' calls may tell so later ([`note_list`]).
#[derive(Clone, Default)]
pub struct GivenLists(Arc<Mutex<Vec<Arc<AtomicBool>>>>);

impl GivenLists {
    pub fn is_empty(&self) -> bool {
        self.0.lock().is_ok_and(|l| l.is_empty())
    }

    /// Whether one of them is kept and changes, as far as is known by now.
    pub fn any_unsteady(&self) -> bool {
        self.0
            .lock()
            .is_ok_and(|l| l.iter().any(|u| u.load(Ordering::Relaxed)))
    }
}

/// Note that the runtime follows what the render this thread is in was given.
pub fn note_given() {
    UNIT.with(|u| {
        if let Some(u) = &*u.borrow() {
            u.given.store(true, Ordering::Relaxed);
        }
    });
}

/// The render this thread is in shows nothing more of what it was given so far. The trap to record
/// when one of its calls changed that after the page had it: the page may show how it was before.
pub fn render_over() -> Option<String> {
    let u = unit().filter(|u| u.given.swap(false, Ordering::Relaxed))?;
    let why = installed()?.render_over(u.id).err()?;
    Some(format!("{FUNCTION_PREFIX}{why}"))
}

/// Note that the render this thread is in was given a list, with what is known of it.
pub fn note_list(unsteady: &Arc<AtomicBool>) {
    UNIT.with(|u| {
        if let Some(u) = &*u.borrow()
            && let Ok(mut lists) = u.lists.0.lock()
        {
            lists.push(unsteady.clone());
        }
    });
}

impl Unit {
    /// Note a call of this render, one the replay check makes again.
    pub fn note_call(&self) {
        if self.missed.load(Ordering::Relaxed) {
            self.ran_past.store(true, Ordering::Relaxed);
        }
    }

    /// Whether its calls may not be those of 11ty, which stops at content that isn't there: it made
    /// one after [`note_missed`], or a function read the content ([`Reader::Function`]).
    pub fn ran_past(&self) -> bool {
        self.ran_past.load(Ordering::Relaxed)
    }

    /// Calls named `label` that are made in several goes (see [`UnitGuard::resume`]).
    pub fn new(label: impl Into<Arc<str>>) -> Unit {
        Unit {
            id: NEXT_UNIT.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
            label: label.into(),
            page: None,
            layouts: false,
            lists: GivenLists::default(),
            given: Arc::default(),
            missed: Arc::default(),
            ran_past: Arc::default(),
        }
    }
}

/// Marks the calls made on this thread, until it drops, as one render
/// named `label`.
pub struct UnitGuard(Option<Unit>);

impl UnitGuard {
    /// A render that isn't one page's own (the data, the placing of pages).
    pub fn enter(label: impl Into<Arc<str>>) -> UnitGuard {
        Self::start(label.into(), None)
    }

    /// The render of the content of the page at `page` in the build's list of pages.
    pub fn enter_page(label: impl Into<Arc<str>>, page: usize) -> UnitGuard {
        Self::start(label.into(), Some(page))
    }

    /// The render of the layouts of the page at `page`.
    pub fn enter_layouts(label: impl Into<Arc<str>>, page: usize) -> UnitGuard {
        Self::resume(&Unit {
            page: Some(page),
            layouts: true,
            ..Unit::new(label)
        })
    }

    /// More calls of `unit`: they keep their order among all of its calls.
    pub fn resume(unit: &Unit) -> UnitGuard {
        UnitGuard(UNIT.with(|u| u.borrow_mut().replace(unit.clone())))
    }

    fn start(label: Arc<str>, page: Option<usize>) -> UnitGuard {
        Self::resume(&Unit {
            page,
            ..Unit::new(label)
        })
    }
}

impl Drop for UnitGuard {
    fn drop(&mut self) {
        let before = self.0.take();
        UNIT.with(|u| *u.borrow_mut() = before);
    }
}

static SUPERSEDED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// Note that nothing of the render `unit` ([`Unit::id`]) is used: its page is rendered again, and may
/// read something else then.
pub fn supersede(unit: u64) {
    if let Ok(mut s) = SUPERSEDED.lock() {
        s.insert(unit);
    }
}

/// Whether [`supersede`] was told of `unit`.
pub fn is_superseded(unit: u64) -> bool {
    SUPERSEDED.lock().is_ok_and(|s| s.contains(&unit))
}

/// What read an item's content.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A template: 11ty stops it at content that isn't there, and renders it again.
    Template,
    /// A JavaScript function. It may catch 11ty's error, and the worker may lack content that is
    /// there, so the calls of this try say nothing about 11ty's.
    Function,
}

/// Note that the render this thread is in read content that isn't there yet.
pub fn note_missed(by: Reader) {
    UNIT.with(|u| {
        if let Some(u) = &*u.borrow() {
            u.missed.store(true, Ordering::Relaxed);
            if by == Reader::Function {
                u.ran_past.store(true, Ordering::Relaxed);
            }
        }
    });
}

static RETRIES: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// Note that the render `unit` ([`Unit::id`]) is the second try at its page, which 11ty makes after
/// every other page's first: the first one stopped, as 11ty's does, at content that wasn't there.
pub fn note_retry(unit: u64) {
    if let Ok(mut s) = RETRIES.lock() {
        s.insert(unit);
    }
}

/// Whether [`note_retry`] was told of `unit`.
pub fn is_retry(unit: u64) -> bool {
    RETRIES.lock().is_ok_and(|s| s.contains(&unit))
}

static BESIDE_CONTENT: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// Note that the render `unit` ([`Unit::id`]) was given lists by the config's filters and shows the
/// content of other pages, so that 11ty may render its page again after every other.
pub fn beside_content(unit: u64) {
    if let Ok(mut s) = BESIDE_CONTENT.lock() {
        s.insert(unit);
    }
}

/// Whether [`beside_content`] was told of `unit`.
pub fn is_beside_content(unit: u64) -> bool {
    BESIDE_CONTENT.lock().is_ok_and(|s| s.contains(&unit))
}

/// Make `caller` this thread's caller from now on (none with `None`).
pub fn set(caller: Option<Arc<dyn Caller>>) {
    let before = CALLER.with(|c| std::mem::replace(&mut *c.borrow_mut(), caller));
    drop(before);
}

/// The caller installed on this thread, if any.
pub fn installed() -> Option<Arc<dyn Caller>> {
    CALLER.with(|c| c.borrow().clone())
}

/// Call `f`; when it can't be called or its result can't be used, record
/// the reason as a trap and give `undefined` (the page will be refused).
pub fn call(f: FnHandle, this: This<'_>, args: &[Value], settle: Settle) -> Value {
    let Some(caller) = installed() else {
        crate::traps::record(format!(
            "{FUNCTION_PREFIX}this page calls a function from JavaScript data where Brrrty can't call it yet"
        ));
        return Value::Undefined;
    };
    match caller.call(f, this, args, settle) {
        Ok(v) => v,
        Err(why) => {
            // No statement fails for it.
            forget_refused_call();
            crate::traps::record(format!("{FUNCTION_PREFIX}{why}"));
            Value::Undefined
        }
    }
}

/// Filters known to treat a function as 11ty's do: JSON leaves it out,
/// `default` keeps it.
const FILTERS_FOR_FUNCTIONS: &[&str] = &["dump", "json", "default", "d"];

/// Record a trap when the filter `name` would get a function from
/// JavaScript data as its input or an argument: each filter would need its
/// own probe against 11ty to say what it does with one.
pub fn check_filter_args<'a>(name: &str, values: impl IntoIterator<Item = &'a Value>) {
    check_filter_args_with(name, values, &[]);
}

#[cfg(test)]
thread_local! {
    /// How many values [`holds_map`] looked at.
    static VISITS: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    /// What [`holds_map`] said of the large values this thread was given: a layout hands a filter
    /// the same collection on every page.
    static MAP_ANSWERS: RefCell<ByAddress<bool>> = RefCell::default();
}

/// Whether `v` is a Map or holds one anywhere inside it: a filter reads
/// the items of an array, so a nested Map reaches it as well.
fn holds_map(v: &Value) -> bool {
    type Seen = std::collections::HashSet<usize>;

    fn walk(v: &Value, seen: &mut Seen, answers: &mut ByAddress<bool>) -> bool {
        #[cfg(test)]
        VISITS.with(|n| n.set(n.get() + 1));
        match v {
            Value::Map(_) => true,
            Value::Array(a) => inside(v, a.iter(), seen, answers),
            Value::Object(o) => inside(v, o.values(), seen, answers),
            Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Date(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_) => false,
        }
    }

    fn inside<'a>(
        v: &Value,
        mut values: impl Iterator<Item = &'a Value>,
        seen: &mut Seen,
        answers: &mut ByAddress<bool>,
    ) -> bool {
        let Some(at) = address(v) else { return false };
        if let Some(holds) = answers.get(at) {
            return *holds;
        }
        // Data can share parts (an array holding the same array ten times, nine
        // levels deep), so each allocation is looked at once.
        if !seen.insert(at) {
            return false;
        }
        let before = seen.len();
        let holds = values.any(|x| walk(x, seen, answers));
        if seen.len() - before >= LARGE {
            answers.keep(v, holds);
        }
        holds
    }

    MAP_ANSWERS.with(|m| walk(v, &mut Default::default(), &mut m.borrow_mut()))
}

/// Filters that give a Map's result as 11ty does, in every engine.
const FILTERS_FOR_MAPS: &[&str] = &["dump", "json", "jsonify", "default", "d", "length", "size"];

/// [`check_filter_args`], where the engine adds `map_ok`: filters of its
/// own that give a Map's result as 11ty does. A Map reaching any other
/// filter is a trap: each would need its own probe against 11ty, and a
/// filter that doesn't know a Map prints an empty or wrong value.
pub fn check_filter_args_with<'a>(
    name: &str,
    values: impl IntoIterator<Item = &'a Value>,
    map_ok: &[&str],
) {
    check_filter_args_live(name, values, map_ok, false);
}

/// [`check_filter_args_with`], where `live_objects` says the filter is a JavaScript function in
/// the same runtime that made an object with a `toString()`, so it is handed the object itself.
pub fn check_filter_args_live<'a>(
    name: &str,
    values: impl IntoIterator<Item = &'a Value>,
    map_ok: &[&str],
    live_objects: bool,
) {
    let mut function = false;
    let mut map = false;
    let mut url = false;
    let mut printable = false;
    for v in values {
        url |= matches!(v, Value::Url(_));
        printable |= matches!(v, Value::Printable(_));
        if let Value::Refused(what) = v {
            used_refused(what, &format!("passes to the `{name}` filter"));
        }
        function |= matches!(v, Value::Function(_));
        map |= holds_map(v);
    }
    if url {
        used_url(&format!("passes to the `{name}` filter"));
    }
    if printable && !live_objects {
        used_printable(&format!("passes to the `{name}` filter"));
    }
    if function && !FILTERS_FOR_FUNCTIONS.contains(&name) {
        crate::traps::record(format!(
            "{FUNCTION_PREFIX}this page passes a function from JavaScript data to the `{name}` filter, which Brrrty can't follow"
        ));
    }
    if map && !FILTERS_FOR_MAPS.contains(&name) && !map_ok.contains(&name) {
        crate::traps::record(format!(
            "{MAP_PREFIX}this page passes a Map from JavaScript data to the `{name}` filter, which Brrrty can't follow"
        ));
    }
}

/// Record that a page used a function from JavaScript data as a value:
/// `how` says how ("prints").
pub fn used_as_value(how: &str) {
    crate::traps::record(format!(
        "{FUNCTION_PREFIX}this page {how} a function from JavaScript data as a value, which 11ty shows as JavaScript's own text for it"
    ));
}

/// Record that a page used a `URL` a JavaScript function returned as anything but printed
/// text: only its `href` crosses, so a property, a filter or a comparison can't be followed.
/// `how` says how ("reads `pathname` of").
pub fn used_url(how: &str) {
    crate::traps::record(format!(
        "{URL_PREFIX}this page {how} a URL a JavaScript function returned, which Brrrty can only print as its `href`; return `url.href` or the part you need as text"
    ));
}

/// Record that a page used an object from JavaScript data that has a `toString()` (an instance
/// of a class of the site's own) as anything but printed text: only its text crosses, so a
/// property, a loop, a filter or a comparison can't be followed. `how` says how ("loops over").
pub fn used_printable(how: &str) {
    crate::traps::record(format!(
        "{PRINTABLE_PREFIX}this page {how} an object from JavaScript data that has a `toString()`, which Brrrty can only print as its text; give the page a string (`String(object)` or the part you need) instead"
    ));
}

/// Record that a page used a part of JavaScript data that can't cross ([`Value::Refused`]):
/// `what` says where it is and what it is, `how` says how ("prints").
pub fn used_refused(what: &str, how: &str) {
    crate::traps::record(format!(
        "{REFUSED_PREFIX}this page {how} a value from JavaScript data whose {what}, which can't cross from JavaScript to Brrrty exactly"
    ));
}

#[cfg(test)]
mod holds_map_tests {
    use super::*;

    fn list(n: usize) -> Value {
        Value::Array(Arc::new(
            (0..n)
                .map(|i| Value::Array(Arc::new(vec![Value::Number(i as f64)])))
                .collect(),
        ))
    }

    fn visits(f: impl FnOnce()) -> usize {
        let before = VISITS.with(std::cell::Cell::get);
        f();
        VISITS.with(std::cell::Cell::get) - before
    }

    /// A layout passes the same collection to a filter on every page.
    #[test]
    fn a_large_value_is_looked_through_once_however_many_calls_get_it() {
        let big = list(1000);
        let inside = Value::Array(Arc::new(vec![big.clone()]));
        let n = visits(|| {
            for _ in 0..100 {
                assert!(!holds_map(&big));
                assert!(!holds_map(&inside));
            }
        });
        assert!(n < 5000, "{n} values looked at for 200 calls");
    }

    #[test]
    fn a_map_in_a_large_value_is_found_by_every_call() {
        let Value::Array(mut items) = list(1000) else {
            unreachable!()
        };
        // Looked through without one, then given one in place.
        assert!(!holds_map(&Value::Array(items.clone())));
        Arc::make_mut(&mut items).push(Value::Map(Arc::new(vec![])));
        let big = Value::Array(items);
        for _ in 0..3 {
            assert!(holds_map(&big));
            assert!(holds_map(&Value::Array(Arc::new(vec![big.clone()]))));
        }
    }

    /// An address used again after its value is gone says nothing about the new value.
    #[test]
    fn a_value_that_is_gone_leaves_no_answer_behind() {
        for i in 0..200 {
            let Value::Array(mut items) = list(100) else {
                unreachable!()
            };
            if i % 2 == 1 {
                Arc::make_mut(&mut items).push(Value::Map(Arc::new(vec![])));
            }
            assert_eq!(holds_map(&Value::Array(items)), i % 2 == 1);
        }
    }
}
