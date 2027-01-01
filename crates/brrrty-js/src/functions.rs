//! Calling functions from JavaScript data while a page is built.
//!
//! A function in JavaScript data stays in the runtime that made it, and the
//! data holds a [`Value::Function`] handle to it. The build sets a
//! [`Caller`] on each thread that renders or places pages; a template that
//! calls the function goes through it. A page that uses a function any
//! other way (prints it, compares it, passes it to a filter) records a
//! trap, as a read of a withheld key does, and the build refuses the page:
//! 11ty's output there would be JavaScript's own text for the function.

use std::cell::RefCell;
use std::collections::BTreeSet;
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
    /// For a Nunjucks filter, what the other calls that have the same `this` may have kept there.
    pub shared: Option<&'a FilterThis>,
}

/// What a Nunjucks filter call says of the `this` it shares, and of the lists and objects it is
/// handed that the template made: 11ty's filters get the template's own, so one they keep on `this`
/// shows what the template does to it later.
#[derive(Debug, Default)]
pub struct FilterThis {
    pub this: std::sync::Arc<SharedThis>,
    /// The arguments the template made or that hold something it made, by their place.
    pub args: Vec<(usize, Made)>,
    /// What an earlier call was handed and the template changed since, as it is now.
    pub changed: Vec<(Value, Made)>,
}

/// Which list or object of the template's a value is, and which are in it, by index or key: the
/// value itself is a copy.
#[derive(Debug, Clone)]
pub struct Made {
    pub id: u64,
    pub parts: Vec<(String, Made)>,
}

/// The one `this` that all filter calls of a Nunjucks `Context` have in 11ty: a property one of them
/// sets is there for the next. Each `Context` has one of these, so calls of two never share.
#[derive(Debug)]
pub struct SharedThis {
    id: u64,
    /// A call set something on it, which the runtime keeps until this drops.
    kept: AtomicBool,
    /// What is kept may hold the template's variables, which a later call then needs whether or not
    /// its function names them.
    holds_vars: AtomicBool,
    /// The template can change what is kept without a call: the variables, or a list it made.
    follows_template: AtomicBool,
}

impl Default for SharedThis {
    fn default() -> SharedThis {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        SharedThis {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            kept: AtomicBool::new(false),
            holds_vars: AtomicBool::new(false),
            follows_template: AtomicBool::new(false),
        }
    }
}

impl SharedThis {
    /// What the runtime knows it by.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Note whether the runtime keeps this since the call just made on this thread
    /// ([`mark_this_kept`]).
    pub fn note_call(&self) {
        if let Some(holds_vars) = THIS_KEPT.get() {
            self.kept.store(true, Ordering::Relaxed);
            if holds_vars {
                self.holds_vars.store(true, Ordering::Relaxed);
                self.follow_template();
            }
        }
    }

    pub fn holds_vars(&self) -> bool {
        self.holds_vars.load(Ordering::Relaxed)
    }

    /// Note that a list or an object of the template's may be kept on it.
    pub fn follow_template(&self) {
        self.follows_template.store(true, Ordering::Relaxed);
    }

    /// Whether a call may answer differently from before for what the template did since.
    pub fn follows_template(&self) -> bool {
        self.follows_template.load(Ordering::Relaxed)
    }
}

impl Drop for SharedThis {
    fn drop(&mut self) {
        if *self.kept.get_mut()
            && let Some(caller) = installed()
        {
            caller.this_over(self.id);
        }
    }
}

thread_local! {
    static THIS_KEPT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Note that the runtime made the call that runs on this thread, and keeps its [`SharedThis`], with
/// the template's variables or not.
pub fn mark_this_kept(holds_vars: bool) {
    THIS_KEPT.set(Some(holds_vars));
}

/// Whether [`mark_this_kept`] was called on this thread since this was last asked.
pub fn take_this_kept() -> bool {
    THIS_KEPT.take().is_some()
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
    /// As a Nunjucks template calls a function from data: it doesn't wait, so all a page has of a
    /// promise is `[object Promise]` ([`crate::Refused::promise`]). The runtime still waits, so
    /// that one that rejects ends the build, as it does 11ty's.
    Printed,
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

    /// Whether [`Caller::plan_chain`] tells the runtime of a call of these.
    fn plans_chain(&self, fns: &[FnHandle]) -> bool;

    /// The render `unit` ([`Unit::id`]) is over. `Err` is why its page can't be used: a call changed
    /// what the page was given before.
    fn render_over(&self, _unit: u64) -> Result<(), String> {
        Ok(())
    }

    /// No call has the [`SharedThis`] of this id any more.
    fn this_over(&self, _id: u64) {}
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
    static SAFE_RESULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A key of a collection item that a config collection's callback wrote. When the callback fails,
/// Brrrty takes none of its writes, so it doesn't have the value 11ty's item holds there.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LostWrite {
    /// The item's index among those the callback was given.
    pub page: usize,
    /// A key of the item's `data`, not of the item.
    pub in_data: bool,
    pub key: String,
    pub inside: Inside,
    /// Only one of several pages has it, and it isn't known whether this one does: then its names
    /// aren't known either.
    pub unsure: bool,
}

/// What a [`LostWrite`] leaves unknown of the key's value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Inside {
    /// All of it.
    Whole,
    /// Only new keys inside it: the path of each from the value, in the order their object lists them.
    Paths(Vec<Vec<String>>),
    /// Only new keys of these names, on objects inside it that no function made: which page they were
    /// written on, and which of its objects, isn't known.
    Anywhere(BTreeSet<String>),
}

/// Keys of a collection item, and of its `data`, that a lost write leaves as they were: Brrrty
/// reads these itself to place and render the page. The Node worker is told of them, so that it
/// knows which lost writes nothing withholds.
///
/// `data` isn't one: it is lost where none of the item's data is known, and then the page isn't
/// rendered.
pub const KEPT_ITEM_KEYS: [&str; 2] = ["inputPath", "page"];
pub const KEPT_DATA_KEYS: [&str; 6] = [
    "collections",
    "eleventyComputed",
    "eleventyExcludeFromCollections",
    "page",
    "permalink",
    "templateEngineOverride",
];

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

thread_local! {
    static CHANGED_LISTS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Note earlier collections with a list or object that a callback changed in place.
pub fn note_changed_lists(names: impl IntoIterator<Item = String>) {
    CHANGED_LISTS.with_borrow_mut(|r| r.extend(names));
}

/// The collections with a list or object that the callbacks called on this thread changed since this was last
/// asked.
pub fn take_changed_lists() -> BTreeSet<String> {
    CHANGED_LISTS.take()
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

/// The call that just returned gave the text of a Nunjucks `SafeString`: its caller says so
/// to the filter's engine (see [`take_safe_result`]).
pub fn mark_safe_result() {
    SAFE_RESULT.with(|s| s.set(true));
}

thread_local! {
    static UNSETTLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The call that just returned is of a function proven to use only its arguments, but for what it
/// keeps from files, and such a file may be the build's own: its result isn't to be remembered.
pub fn note_unsettled() {
    UNSETTLED.with(|n| n.set(n.get() + 1));
}

/// How many such calls returned on this thread so far.
pub fn unsettled() -> usize {
    UNSETTLED.with(std::cell::Cell::get)
}

/// What one call into Node did in the Prism of the installed syntax highlighting plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlighted {
    /// It loaded YAML in Prism.
    pub loaded_yaml: bool,
    /// It found YAML there without the plugin, and might have loaded it otherwise.
    pub asked_yaml: bool,
    /// The language of the first code with Markdown's front matter that came before any YAML of the
    /// call's own, and whether Prism had YAML for it.
    pub front_matter: Option<(String, bool)>,
}

thread_local! {
    static HIGHLIGHTED: RefCell<Option<Vec<Highlighted>>> = const { RefCell::new(None) };
}

/// A call that no [`HighlightedGuard`] follows loaded YAML, or found it and may have.
static YAML_APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Note what the call that just returned highlighted.
pub fn note_highlighted(h: Highlighted) {
    HIGHLIGHTED.with(|n| match n.borrow_mut().as_mut() {
        Some(list) => list.push(h),
        None if h.loaded_yaml || h.asked_yaml => YAML_APART.store(true, Ordering::Relaxed),
        None => {}
    });
}

/// Whether a call outside every [`HighlightedGuard`] loaded YAML, or may have, since this was last asked.
pub fn take_yaml_apart() -> bool {
    YAML_APART.swap(false, Ordering::Relaxed)
}

/// Keeps what this thread's calls highlight, for [`take_highlighted`], until it is dropped.
pub struct HighlightedGuard(Option<Vec<Highlighted>>);

impl HighlightedGuard {
    pub fn start() -> Self {
        Self(HIGHLIGHTED.with(|n| n.borrow_mut().replace(Vec::new())))
    }
}

impl Drop for HighlightedGuard {
    fn drop(&mut self) {
        let before = self.0.take();
        HIGHLIGHTED.with(|n| *n.borrow_mut() = before);
    }
}

/// What the calls since the last [`HighlightedGuard::start`] or the last time this was asked did.
pub fn take_highlighted() -> Vec<Highlighted> {
    HIGHLIGHTED.with(|n| {
        n.borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    })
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
    /// The function is proven to use only its arguments, and these are plain values without a
    /// `Date`.
    pub proven: bool,
    /// An argument holds a Map inside an object: the function may be handed it, and is refused if
    /// it reads or changes it (see [`seals_maps`]).
    pub sealed_maps: bool,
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

/// Whether the call of a config filter or shortcode `name` with `values` is to refuse the
/// function any use of a Map in them: the one it is handed isn't the site's, so a change to it
/// would be lost.
pub fn seals_maps(name: &str, values: &[Value]) -> bool {
    !FILTERS_FOR_MAPS.contains(&name) && values.iter().any(holds_map)
}

/// Run `f`, a call that [`seals_maps`] or not.
pub fn with_sealed_maps<T>(yes: bool, f: impl FnOnce() -> T) -> T {
    CONTEXT.with(|c| c.borrow_mut().sealed_maps = yes);
    let out = f();
    CONTEXT.with(|c| c.borrow_mut().sealed_maps = false);
    out
}

/// Say whether the call being made has its result remembered for a `Date` among its arguments.
pub fn set_remembers_date(yes: bool) {
    CONTEXT.with(|c| c.borrow_mut().remembers_date = yes);
}

/// Say whether the call being made is of a function proven to use only its arguments, all plain.
pub fn set_proven(yes: bool) {
    CONTEXT.with(|c| c.borrow_mut().proven = yes);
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
    static MOMENT: std::cell::Cell<Moment> = const { std::cell::Cell::new(Moment::Any) };
}

/// Where in a build 11ty makes a call, as far as the order check must know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// It goes by the call's render.
    Any,
    /// A config collection's: before any page renders.
    Collection,
    /// The handlers of `eleventy.contentMap`: once every page's data is final, and before anything
    /// that 11ty calls after that.
    ContentMap,
}

/// Marks the calls on this thread, until it drops, as made at a [`Moment`]: the order check keeps
/// them where the build made them.
pub struct MomentGuard(Moment);

impl MomentGuard {
    pub fn enter(moment: Moment) -> MomentGuard {
        MomentGuard(MOMENT.replace(moment))
    }
}

impl Drop for MomentGuard {
    fn drop(&mut self) {
        MOMENT.set(self.0);
    }
}

/// The [`Moment`] of the calls on this thread.
pub fn moment() -> Moment {
    MOMENT.get()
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
    /// Whose change to shared data a call of this render makes.
    pub fn writer(&self) -> crate::traps::Writer {
        match self.page {
            Some(page) => crate::traps::Writer::Page(page),
            None => crate::traps::Writer::Data,
        }
    }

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
    static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// What [`holds_map`] said of the large values this thread was given: a layout hands a filter
    /// the same collection on every page. The second is [`is_bare_map`]'s.
    static MAP_ANSWERS: [RefCell<ByAddress<bool>>; 2] = Default::default();
}

/// Whether `v` is a Map or holds one anywhere inside it: a filter reads
/// the items of an array, so a nested Map reaches it as well.
fn holds_map(v: &Value) -> bool {
    find_map(v, true)
}

/// Whether `v` is a Map, or a list with one among its items, however deep in lists: not one
/// inside an object, which a filter that only takes items as they are never comes to.
fn is_bare_map(v: &Value) -> bool {
    find_map(v, false)
}

fn find_map(v: &Value, objects: bool) -> bool {
    type Seen = std::collections::HashSet<usize>;

    fn walk(v: &Value, objects: bool, seen: &mut Seen, answers: &mut ByAddress<bool>) -> bool {
        #[cfg(test)]
        VISITS.with(|n| n.set(n.get() + 1));
        match v {
            Value::Map(_) => true,
            Value::Array(a) => inside(v, a.iter(), objects, seen, answers),
            Value::Object(o) if objects => inside(v, o.values(), objects, seen, answers),
            Value::Object(_)
            | Value::Undefined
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
        objects: bool,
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
        let holds = values.any(|x| walk(x, objects, seen, answers));
        if seen.len() - before >= LARGE {
            answers.keep(v, holds);
        }
        holds
    }

    MAP_ANSWERS.with(|m| {
        let answers = &mut m[usize::from(!objects)].borrow_mut();
        walk(v, objects, &mut Default::default(), answers)
    })
}

/// Filters that give a Map's result as 11ty does, in every engine.
const FILTERS_FOR_MAPS: &[&str] = &["dump", "json", "jsonify", "default", "d", "length", "size"];

/// The filters that only read the items or the count of an array with other properties.
const FILTERS_FOR_NAMED_LISTS: &[&str] = &[
    "length",
    "size",
    "first",
    "last",
    "getCollectionItem",
    "getCollectionItemIndex",
    "getPreviousCollectionItem",
    "getNextCollectionItem",
];

/// [`check_filter_args`], where the engine adds `map_ok`: filters of its
/// own that give a Map's result as 11ty does. A Map reaching any other
/// filter is a trap: each would need its own probe against 11ty, and a
/// filter that doesn't know a Map prints an empty or wrong value.
pub fn check_filter_args_with<'a>(
    name: &str,
    values: impl IntoIterator<Item = &'a Value>,
    map_ok: &[&str],
) {
    check_filter_args_live(name, values, map_ok, false, false);
}

/// [`check_filter_args_with`], where `live_objects` says the filter is a JavaScript function in
/// the same runtime that made an object with a `toString()`, so it is handed the object itself.
/// `takes_items_as_they_are` says the filter never comes to what an object holds (or, like such a
/// JavaScript function, is refused when it does): a Map inside one doesn't trap.
pub fn check_filter_args_live<'a>(
    name: &str,
    values: impl IntoIterator<Item = &'a Value>,
    map_ok: &[&str],
    live_objects: bool,
    takes_items_as_they_are: bool,
) {
    let mut function = false;
    let mut map = false;
    let mut url = false;
    let mut printable = false;
    for v in values {
        url |= matches!(v, Value::Url(_));
        printable |= matches!(v, Value::Printable(_));
        if let Value::Refused(what) = v
            // These only read an item or the count, which an array with other properties gives.
            && !(what.list().is_some() && FILTERS_FOR_NAMED_LISTS.contains(&name))
        {
            used_refused(what, &format!("passes to the `{name}` filter"));
        }
        function |= matches!(v, Value::Function(_));
        map |= if takes_items_as_they_are {
            is_bare_map(v)
        } else {
            holds_map(v)
        };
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
    // A value that follows the order 11ty adds pages in says all there is to say.
    if what.starts_with("reads ") {
        crate::traps::record(format!("{}{what}", crate::traps::ORDER_PREFIX));
        return;
    }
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
