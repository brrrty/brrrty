//! Brrrty's values in the worker's wire forms, written as JSON text, and
//! the table of the values the workers already have.
//!
//! A list or object that something else also holds (the data the pages
//! share, as 11ty shares it) crosses once per build: the first request
//! that mentions it defines it, in a line of its own
//! (`{"op":"def","id":n,"v":...}`), and every request after refers to it
//! (`{"$R": n}`). So a request costs what it adds, not what the page's
//! data weighs, and a shared value is one JavaScript object however many
//! pages hold it.
//!
//! A definition numbers the lists and objects inside it itself: the root
//! is `n`, and each list or object first met while reading the value in
//! order takes the next number. The worker counts the same way, so a
//! value inside a definition can be referred to later (`pagination.items`
//! holding an item of the list it pages over) and is the same object.
//!
//! A collection item's `data` may link to other items, and they back to it
//! ([`brrrty_js::traps::link`]). Its definition holds `undefined` under
//! those keys, and a line after the definitions sets them
//! (`{"op":"link","id":n,"v":[[key, value], ...]}`).
//!
//! An item made again, because a collection callback wrote onto it or its data
//! was completed, is in 11ty the object it was before, changed. So is its
//! `data`. Where the worker has the earlier one ([`brrrty_js::traps::stand_for`]),
//! the definition says which (`{"$as":id,"v":...}`) and the worker changes
//! that one: what a function kept of it is what the pages have.
//!
//! An object 11ty has one of for all pages, not one for each, is defined with `"s":1`
//! ([`brrrty_js::traps::is_everybodys`]), where the worker goes by that.
//!
//! A list or object nothing else holds (one a template made for a call)
//! goes in the request itself and is forgotten.
//!
//! Wire forms, for the worker's `fromWire`:
//!   plain object   `{...}` when no key starts with `$`, else
//!                  `{"$o": [[key, value], ...]}`
//!   guarded object `{"$o": [...], "$c": {"missing": why, "list": why}}`
//!   a kept value   `{"$R": id}`
//!   held as text   `{"$h": [n, key]}` (in a definition: see `Writer::held`)
//!   a trap         `{"$t": why}` (anywhere; reading it refuses)
//!   undefined, special numbers, dates and functions as `encode.mjs` has
//!   them.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use brrrty_js::Value;
use brrrty_js::by_address::{ByAddress, PtrMap, address};
use brrrty_js::copies::{self, Original};
use brrrty_js::traps::ByObject;

/// The value, or a value inside it, is an object a function may only be
/// handed whole by a render (`collections` when Brrrty can't answer every
/// question about it).
const GUARDED: u8 = 1;
/// The value, or a value inside it, is a function a call made: its handle
/// is the first run's, and a replay's worker has another.
const DYNAMIC: u8 = 2;
/// The value, or a value inside it, changes an object the worker had (`$as`).
const CHANGES: u8 = 4;
/// The value, or a value inside it, is a watched object ([`brrrty_js::traps::watch`]).
const WATCHED: u8 = 8;

/// Why a JavaScript template can't read a name an open `collections`
/// object doesn't have (`{key}` is the name).
const OPEN_MISSING: &str = "reads `collections.{key}`, which Brrrty doesn't have: the site's 11ty config may add it, or a page in it can't be built (see the other problems)";

/// Why a JavaScript template can't list an open `collections` object.
const OPEN_LIST: &str = "lists the names in `collections`, and the site's 11ty config may add collections Brrrty can't see";

/// Why a link to an item can't be read in a function: the replay check can't make the item.
const LINK_DYNAMIC: &str = "reads a page another page links to, whose data holds a function that a call made, which Brrrty can't check";

const WHOLE_COLLECTIONS: &str = "passes the whole `collections` object to a function, which Brrrty doesn't do yet; pass one collection, like `collections.post`";

/// Why a property Brrrty marks as unknown can't be handed to a function.
fn trap_reason(key: &str) -> String {
    match key {
        "templateContent" | "content" => format!(
            "reads `{key}` of a collection item, which 11ty fills in only as it renders pages"
        ),
        "template" => {
            "reads `template` of a collection item, 11ty's internal template object".to_string()
        }
        "rawInput" => {
            "reads `rawInput` of a JavaScript template's page, which in 11ty is its instance object, not text".to_string()
        }
        _ => format!("reads `{key}`, which Brrrty doesn't hand to JavaScript functions yet"),
    }
}

/// Whether a call was refused, as `why` says, for reading the `collections` of a collection item's
/// `data`, which in 11ty is `collections` itself.
pub(crate) fn stopped_at_collections(why: &str) -> bool {
    why.ends_with(&trap_reason("collections"))
}

fn ptr_of(v: &Value) -> Option<usize> {
    match v {
        Value::Object(o) => Some(Arc::as_ptr(o) as usize),
        Value::Array(a) => Some(Arc::as_ptr(a) as usize),
        _ => None,
    }
}

/// Whether something besides the caller holds the list or object.
fn shared(v: &Value) -> bool {
    match v {
        Value::Object(o) => Arc::strong_count(o) > 1,
        Value::Array(a) => Arc::strong_count(a) > 1,
        _ => false,
    }
}

/// A definition whose value holds a function a call made: kept as text,
/// for a replay to send with its own handles.
#[derive(Clone)]
pub(crate) struct DynamicDef {
    pub line: Arc<str>,
    /// The definitions like it that it refers to, by root.
    pub needs: Vec<u32>,
    /// The lines that set the links and the content of the values in it, to send after it.
    pub links: Vec<Arc<str>>,
}

#[cfg(test)]
thread_local! {
    /// How many content checks [`Table::send_content`] made.
    static CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times [`Writer::held`] wrote the text of a large value.
    static WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many values [`same`] compared.
    static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A line sent before the requests that need it.
#[derive(Clone)]
pub(crate) struct Line {
    pub text: Arc<str>,
    /// It is, or belongs to, a [`DynamicDef`].
    pub dynamic: bool,
    /// It changes objects the worker had, or refers to one that a line did: what
    /// [`brrrty_js::traps::stood`] was, so that a replay sends it when they changed.
    pub changes: Option<usize>,
}

impl Line {
    /// A replay gets it as it is made, before the calls.
    pub fn goes_ahead(&self) -> bool {
        !self.dynamic && self.changes.is_none()
    }

    fn new(text: Arc<str>, flags: u8) -> Line {
        Line {
            text,
            dynamic: flags & DYNAMIC != 0,
            changes: (flags & CHANGES != 0).then(brrrty_js::traps::stood),
        }
    }
}

/// A text of [`Table::own_object`] that another request may have too.
#[derive(Clone, Copy)]
pub(crate) struct Again {
    watched: u8,
}

impl Again {
    /// Say of the request being made what writing the text would have.
    pub fn used(self) {
        note_watched(self.watched);
    }
}

/// What writing one request added.
#[derive(Default)]
pub(crate) struct Added {
    /// The definitions to send before the request, in order.
    pub lines: Vec<Line>,
    /// The roots of the dynamic definitions the request needs, each after
    /// the ones it needs itself.
    pub dynamic: Vec<u32>,
    /// The request itself holds a function a call made.
    pub made: bool,
}

/// The values the worker was defined, by id (see [`Table::refs`]).
pub(crate) type Refs = std::sync::Arc<std::sync::RwLock<Vec<Value>>>;

/// Which list of the site's own a copy is of (`lentLists` in the worker), and how often that list
/// had changed when the copy was made.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Copied {
    pub list: u64,
    pub changes: u64,
}

/// The lists and objects the workers have, by address. Each is held, so
/// its address stays its own.
#[derive(Default)]
pub(crate) struct Table {
    /// Every list and object a definition numbered, by id: what a reply's
    /// `{"$R": id}` stands for. Shared with the thread reading replies.
    pub refs: Refs,
    ids: PtrMap<u32>,
    /// Copies of lists the site's code may keep ([`Lent`]), by the list they are.
    lent: ByAddress<Copied>,
    /// What is being written is such a copy that the worker has the list itself for.
    pub on_its_own: bool,
    forgotten: u64,
    /// The root of each definition, held.
    holds: Vec<Value>,
    /// Per id: [`GUARDED`], [`DYNAMIC`], [`CHANGES`] and [`WATCHED`], of the value and what is in it.
    flags: Vec<u8>,
    /// Per id: the root of its definition.
    roots: Vec<u32>,
    /// Function handles from here on were made by calls.
    pub load_handles: Option<u32>,
    pub dynamic: HashMap<u32, DynamicDef>,
    /// Every definition's line, in order: a worker that must make its values afresh is sent them
    /// again.
    pub lines: Vec<Line>,
    /// The changed items the worker was told of: [`brrrty_js::traps::stood`] then.
    told: usize,
    /// The items defined without their content, by [`Item::ptr`].
    items: HashMap<usize, u32>,
    /// Those whose content the worker has.
    filled: HashMap<usize, u32>,
    /// How many of the items that got other content it was told of
    /// ([`brrrty_js::traps::content_changed_since`]).
    changed: usize,
    /// Items defined since the last send: their content may be ready
    /// already.
    fresh: Vec<usize>,
    /// The linked objects defined since the last send, by id: their links are not set yet.
    linked: Vec<(u32, brrrty_js::traps::Links)>,
    /// How many ready items the content source has reported.
    reported: usize,
    /// The values sent as text (see [`Writer::held`]), with the key of each.
    held: HashMap<Arc<str>, u32>,
    /// By key of the pages' data, the last value sent as text, when it was [`plain`].
    last_held: HashMap<String, Held>,
    /// The values the data files gave that the worker can make again by itself, with the key of
    /// the text it has of each (see [`Writer::own`]).
    pub own: ByAddress<u32>,
    /// A function read the content of an item, or every page's content has
    /// rendered: from now on, a request that refers to items sends the content
    /// the pages rendered so far have.
    pub wants_content: bool,
}

/// A [`plain`] value that was sent as text (see [`Writer::held`]).
#[derive(Clone)]
struct Held {
    value: Value,
    /// For [`check_as_written`].
    #[cfg(debug_assertions)]
    text: Arc<str>,
    /// The key of its text.
    key: u32,
    /// How many ids it takes.
    ids: usize,
    /// What the last page's was a copy of, if that is known.
    of: Option<Original>,
}

/// How long the text of a value is, at least, to be held as text (see [`Writer::held`]).
const HELD_MIN: usize = 4096;

/// Whether `o` is the data of a page, wherever it is met first: under an item's `data`, or in a list
/// a computed function made (`all.map((n) => ({ meta: n.data }))`).
fn is_page_data(o: &indexmap::IndexMap<String, Value>) -> bool {
    !o.contains_key("inputPath")
        && matches!(o.get("page"), Some(Value::Object(p)) if p.contains_key("inputPath"))
}

/// Whether `o` is a collection item, as the worker's `isItem` has it.
fn is_item(o: &indexmap::IndexMap<String, Value>) -> bool {
    ["inputPath", "url", "page"]
        .iter()
        .all(|k| o.contains_key(*k))
}

/// The keys of a page's data the worker itself reads.
const READ_OFTEN: [&str; 4] = ["page", "pagination", "collections", "eleventyComputed"];

/// Where a value is being written.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// In a request: a list or object nothing else holds goes in whole.
    Request,
    /// In a definition: each list and object in it takes the next id.
    Definition,
}

struct Writer<'t> {
    table: &'t mut Table,
    added: &'t mut Added,
    /// A render: a guarded `collections` object may cross.
    guard: bool,
    /// The root of the definition being written.
    root: Option<u32>,
    /// Dynamic definitions the one being written refers to.
    needs: Vec<u32>,
    /// The addresses the definition being written numbered.
    numbered: Vec<usize>,
    /// How many values written stand for text elsewhere: ones defined before, or held as text.
    referred: usize,
}

impl Table {
    /// A table whose definitions are also recorded in `refs`.
    pub fn with_refs(refs: Refs) -> Table {
        Table {
            refs,
            ..Table::default()
        }
    }

    /// What `v` is a copy of, where [`Table::note_copied`] was told.
    pub fn copied(&self, v: &Value) -> Option<Copied> {
        self.lent.get(address(v)?).copied()
    }

    /// Note that `v` is a copy of a list the site's code may keep. The worker is then sent it as a
    /// value with an id, by which it tells when a function may have kept the copy.
    pub fn note_copied(&mut self, v: &Value, of: Copied) {
        self.lent.keep(v, of);
    }

    /// Forget every value: a call changed one in the worker. Ids go on
    /// rising, so none is reused.
    pub fn forget(&mut self) {
        self.ids.clear();
        self.forgotten += 1;
    }

    /// How many ids there are.
    #[cfg(test)]
    pub fn len(&self) -> u32 {
        self.flags.len() as u32
    }

    /// A page's data for `pageOpen` or a render: the object itself is the
    /// page's own, written in place; what it holds is referred to.
    pub fn page_data(
        &mut self,
        data: &Value,
        guard: bool,
        out: &mut String,
        added: &mut Added,
    ) -> Result<(), String> {
        let mut w = Writer {
            table: self,
            added,
            guard,
            root: None,
            needs: Vec::new(),
            numbered: Vec::new(),
            referred: 0,
        };
        let r = match data {
            Value::Object(o) => w.object(o, Place::Request, out, guard),
            other => w.value(other, Place::Request, out),
        }
        .map(note_watched);
        self.send_links(r.is_ok(), added);
        self.send_content(added);
        r
    }

    /// A value handed to a call.
    pub fn argument(
        &mut self,
        v: &Value,
        guard: bool,
        out: &mut String,
        added: &mut Added,
    ) -> Result<(), String> {
        let mut w = Writer {
            table: self,
            added,
            guard,
            root: None,
            needs: Vec::new(),
            numbered: Vec::new(),
            referred: 0,
        };
        let r = w.value(v, Place::Request, out).map(note_watched);
        self.send_links(r.is_ok(), added);
        self.send_content(added);
        r
    }

    /// An object made for a call, written in place: what it holds is as in [`Table::argument`].
    /// `Some` when it is written the same way each time, until the table forgets
    /// ([`Table::forgotten`]) or an item changes ([`brrrty_js::traps::stood`]).
    pub fn own_object(
        &mut self,
        o: &indexmap::IndexMap<String, Value>,
        out: &mut String,
        added: &mut Added,
    ) -> Result<Option<Again>, String> {
        let mut w = Writer {
            table: self,
            added,
            guard: true,
            root: None,
            needs: Vec::new(),
            numbered: Vec::new(),
            referred: 0,
        };
        let r = w.object(o, Place::Request, out, false);
        if let Ok(flags) = r {
            note_watched(flags);
        }
        self.send_links(r.is_ok(), added);
        self.send_content(added);
        // The other flags each say something of the request that has the text.
        r.map(|flags| {
            (flags & (DYNAMIC | CHANGES) == 0).then_some(Again {
                watched: flags & WATCHED,
            })
        })
    }

    /// How often the values were forgotten.
    pub fn forgotten(&self) -> u64 {
        self.forgotten
    }

    /// Tell the worker what the objects it has are now, if some changed since the last request:
    /// before any function runs, as one may read an object it kept.
    pub fn send_changed(&mut self, added: &mut Added) {
        let now = brrrty_js::traps::stood();
        if now == self.told {
            return;
        }
        for item in brrrty_js::traps::standing_since(self.told) {
            if self.earlier(&item).is_some() {
                // One that can't be written is refused where a request refers to it.
                let _ = self.argument(&item, false, &mut String::new(), added);
            }
        }
        self.told = now;
    }

    /// The object the worker has that `v` stands for, by id.
    fn earlier(&self, v: &Value) -> Option<u32> {
        let earlier = brrrty_js::traps::stands_for(ptr_of(v)?)?;
        earlier.iter().find_map(|p| self.ids.get(p).copied())
    }

    /// Add, before the request, the links of the objects it defined. `written`: the request was.
    fn send_links(&mut self, written: bool, added: &mut Added) {
        if !written {
            // Its definitions aren't sent, or not whole.
            if !self.linked.is_empty() {
                self.linked.clear();
                self.forget();
            }
            return;
        }
        // Setting one may define more: a chain of links is followed here, not by recursion.
        while let Some((id, links)) = self.linked.pop() {
            let mut line = String::with_capacity(64);
            let _ = write!(line, "{{\"op\":\"link\",\"id\":{id},\"v\":[");
            let mut flags = self.flags[id as usize] & CHANGES;
            for (i, (k, v)) in links.iter().enumerate() {
                line.push_str(if i > 0 { ",[" } else { "[" });
                string(&mut line, k);
                line.push(',');
                let mut text = String::new();
                let mut w = Writer {
                    table: self,
                    added,
                    guard: false,
                    root: None,
                    needs: Vec::new(),
                    numbered: Vec::new(),
                    referred: 0,
                };
                match w.value(v, Place::Request, &mut text) {
                    Ok(of_v) if of_v & DYNAMIC == 0 => {
                        flags |= of_v & CHANGES;
                        line.push_str(&text);
                    }
                    Ok(_) => trap(&mut line, LINK_DYNAMIC),
                    Err(why) => trap(&mut line, &why),
                }
                line.push(']');
            }
            line.push_str("]}");
            let line: Arc<str> = Arc::from(line);
            let root = self.roots[id as usize];
            if let Some(d) = self.dynamic.get_mut(&root) {
                d.links.push(line.clone());
                flags |= DYNAMIC;
            }
            let line = Line::new(line, flags);
            self.lines.push(line.clone());
            added.lines.push(line);
        }
    }

    /// The id of the item at `ptr`, whose content the worker has.
    pub fn filled_id(&self, ptr: usize) -> Option<u32> {
        self.filled.get(&ptr).copied()
    }

    /// Add, before the request, the content of the items that pages have
    /// rendered since the last one (see [`Table::wants_content`]). An item
    /// is checked when it is defined and when the source reports it ready,
    /// never by scanning the pending ones.
    fn send_content(&mut self, added: &mut Added) {
        if !self.wants_content || !brrrty_js::traps::has_source() {
            return;
        }
        let ready = brrrty_js::traps::ready_since(self.reported);
        self.reported += ready.len();
        let fresh = std::mem::take(&mut self.fresh);
        let changed = brrrty_js::traps::content_changed_since(self.changed);
        self.changed += changed.len();
        for ptr in &changed {
            let Some(id) = self.filled.remove(ptr) else {
                continue;
            };
            self.items.entry(*ptr).or_insert(id);
            // Its page is rendering: a call that reads it must wait for the new content.
            if !matches!(
                brrrty_js::traps::peek_content(*ptr),
                Some(brrrty_js::traps::Content::Ready(_))
            ) {
                let text = format!("{{\"op\":\"content\",\"id\":{id}}}");
                self.content_line(id, text, added);
            }
        }
        for ptr in ready.into_iter().chain(fresh).chain(changed) {
            let Some(&id) = self.items.get(&ptr) else {
                continue;
            };
            #[cfg(test)]
            CHECKS.with(|c| c.set(c.get() + 1));
            let Some(brrrty_js::traps::Content::Ready(v)) = brrrty_js::traps::peek_content(ptr)
            else {
                continue;
            };
            self.items.remove(&ptr);
            self.filled.insert(ptr, id);
            let mut text = String::new();
            let _ = write!(text, "{{\"op\":\"content\",\"id\":{id},\"v\":");
            scalar(&mut text, &v);
            text.push('}');
            self.content_line(id, text, added);
        }
    }

    /// Add the line that gives the item `id` its content, or takes it back.
    fn content_line(&mut self, id: u32, text: String, added: &mut Added) {
        let text: Arc<str> = Arc::from(text);
        let mut flags = self.flags[id as usize] & CHANGES;
        // A replay defines the item when a call first needs it: its content goes after that.
        let root = self.roots[id as usize];
        if let Some(d) = self.dynamic.get_mut(&root) {
            d.links.push(text.clone());
            flags |= DYNAMIC;
        }
        let line = Line::new(text, flags);
        self.lines.push(line.clone());
        added.lines.push(line);
    }

    /// The object a worker's id stands for.
    pub fn object_at(&self, id: u32) -> Option<Value> {
        refs(&self.refs).get(id as usize).cloned()
    }

    /// Whether `h` is a function a call made.
    pub fn made_by_call(&self, h: u32) -> bool {
        self.load_handles.is_some_and(|n| h >= n)
    }
}

fn refs(r: &Refs) -> std::sync::RwLockWriteGuard<'_, Vec<Value>> {
    r.write().unwrap_or_else(|e| e.into_inner())
}

/// Say that a request was given a value with these flags, when a watched object is in it.
fn note_watched(flags: u8) {
    if flags & WATCHED != 0 {
        brrrty_js::traps::note_handed();
    }
}

fn is_trap(k: &str, x: &Value) -> bool {
    matches!(x, Value::Undefined) && brrrty_js::traps::TRAP_KEYS.contains(&k)
}

fn withheld_reason(k: &str) -> String {
    format!("reads `{k}` of another page's `data`, which Brrrty can't supply")
}

fn trap(out: &mut String, why: &str) {
    out.push_str("{\"$t\":");
    string(out, why);
    out.push('}');
}

/// A key that refuses a use of its value (a read of something in it, a
/// listing of it), not the read of the key: a copy (`{ ...data }`,
/// `Object.entries`) hands it on untouched. Only for a value 11ty also holds
/// as an object (`collections`); never for a late key, whose value Brrrty
/// doesn't have.
fn trap_on_use(out: &mut String, why: &str) {
    out.push_str("{\"$t\":");
    string(out, why);
    out.push_str(",\"u\":1}");
}

/// A key that is `""` while the config's collection callbacks run, and a trap after: a computed
/// function sets it once the collections are made. `at_start`: such functions may find it `""` too
/// (see [`brrrty_js::traps::LateReads`]).
fn trap_after_collections(out: &mut String, why: &str, at_start: bool) {
    out.push_str("{\"$t\":");
    string(out, why);
    let _ = write!(out, ",\"u\":{}}}", if at_start { 3 } else { 2 });
}

/// Why reading a [`Value::Refused`] refuses.
pub(crate) fn refused_reason(what: &str) -> String {
    // One that follows the order 11ty adds pages in says all there is to say.
    if what.starts_with("reads ") {
        return what.to_string();
    }
    format!("reads a value whose {what}, which can't cross from JavaScript to Brrrty exactly")
}

/// A [`Value::Refused`] the worker has nothing of, with what it is (`x`), for when it comes back.
/// One that is an object in 11ty too refuses on use (`u`), not when its key is read; `a`: an array.
pub(crate) fn refused(out: &mut String, what: &brrrty_js::Refused) {
    out.push_str("{\"$t\":");
    string(out, &refused_reason(what));
    out.push_str(",\"x\":");
    string(out, what);
    out.push_str(match what.stands_for {
        None => "}",
        Some(brrrty_js::StandsFor::Object) => ",\"u\":1}",
        Some(brrrty_js::StandsFor::Array) => ",\"u\":1,\"a\":1}",
    });
}

/// The `$c` of an object that traps a read or a listing, as JSON text.
fn guard_of(o: &indexmap::IndexMap<String, Value>) -> Option<String> {
    let open = brrrty_js::traps::is_open_object(o);
    // One with only some of the names it stands for: the same reason for a missing name as for a
    // listing, which says all there is to say.
    if let Some(why) = brrrty_js::traps::partial_reason(o) {
        let mut c = String::from("{\"missing\":");
        string(&mut c, &why);
        c.push_str(",\"list\":");
        string(&mut c, &why);
        c.push('}');
        return Some(c);
    }
    let unordered = brrrty_js::traps::unordered_reason(o);
    if !open && unordered.is_none() {
        return None;
    }
    let mut c = String::from("{");
    if open {
        c.push_str("\"missing\":");
        string(&mut c, OPEN_MISSING);
    }
    let list = match (&unordered, open) {
        (Some(why), _) if why.starts_with("reads ") => Some(why.to_string()),
        (Some(why), _) => Some(format!("lists the names in `collections`, {why}")),
        (None, true) => Some(OPEN_LIST.to_string()),
        (None, false) => None,
    };
    if let Some(list) = list {
        if open {
            c.push(',');
        }
        c.push_str("\"list\":");
        string(&mut c, &list);
    }
    c.push('}');
    Some(c)
}

/// Whether what the writer writes for `v` follows from what [`same`] compares, and from nothing
/// else: no key that is written in a way of its own, and no list or object that something is
/// `noted` of. `parts` gets its lists and objects, with their addresses, in the order the writer
/// gives them their ids. With `met`, one in several places is there once: the writer refers to it
/// in the others.
fn plain<'v>(
    v: &'v Value,
    noted: &ByObject,
    parts: &mut Vec<(usize, &'v Value)>,
    met: &mut Option<HashSet<usize>>,
) -> bool {
    // What nothing else holds can't be in a second place.
    if let Some(met) = met
        && shared(v)
        && ptr_of(v).is_some_and(|p| !met.insert(p))
    {
        return true;
    }
    match v {
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_) => true,
        Value::Array(a) => {
            let p = Arc::as_ptr(a) as usize;
            parts.push((p, v));
            !noted.has(p) && a.iter().all(|x| plain(x, noted, parts, met))
        }
        Value::Object(o) => {
            let p = Arc::as_ptr(o) as usize;
            parts.push((p, v));
            !noted.has(p)
                && o.iter().all(|(k, x)| {
                    !k.starts_with('$') && !is_trap(k, x) && plain(x, noted, parts, met)
                })
        }
        Value::Map(_)
        | Value::Url(_)
        | Value::Refused(_)
        | Value::Function(_)
        | Value::Printable(_) => false,
    }
}

/// Whether two [`plain`] values are the same in all that is written of them.
fn same(a: &Value, b: &Value) -> bool {
    #[cfg(test)]
    COMPARED.with(|c| c.set(c.get() + 1));
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        // `0` and `-0` are written apart.
        (Value::Number(a), Value::Number(b)) => a.to_bits() == b.to_bits(),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Date(a), Value::Date(b)) => {
            let ms = |d: &brrrty_js::JsDate| d.time().map(|t| t.timestamp_millis());
            ms(a) == ms(b)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| same(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((k, x), (l, y))| k == l && same(x, y))
        }
        // value-wildcard-ok: two kinds, or one that isn't plain, is written out instead
        _ => false,
    }
}

/// Panics unless the writer itself writes `v` as `text` and numbers `parts`, in that order.
#[cfg(debug_assertions)]
fn check_as_written(v: &Value, parts: &[(usize, &Value)], text: &str) {
    let (mut table, mut out) = (Table::default(), String::new());
    let mut w = Writer {
        table: &mut table,
        added: &mut Added::default(),
        guard: false,
        root: Some(0),
        needs: Vec::new(),
        numbered: Vec::new(),
        referred: 0,
    };
    let flags = w.value(v, Place::Definition, &mut out);
    let numbered = std::mem::take(&mut w.numbered);
    assert_eq!(flags, Ok(0), "a held value isn't plain");
    assert!(out == text, "a held value isn't written as the last page's");
    assert!(
        numbered.iter().eq(parts.iter().map(|(p, _)| p)),
        "a held value's ids aren't the writer's"
    );
}

impl Writer<'_> {
    /// Write `v`; what it holds, as [`GUARDED`], [`DYNAMIC`], [`CHANGES`] and
    /// [`WATCHED`].
    fn value(&mut self, v: &Value, place: Place, out: &mut String) -> Result<u8, String> {
        if let Value::Url(_) = v {
            // Only its `href` is known here: a function handed it would read a different object.
            return Err(String::from(
                "a URL a JavaScript function returned can't be handed to another function, because only its `href` crosses",
            ));
        }
        if let Value::Refused(what) = v {
            // Reading it in the function refuses the page, as reading a withheld key does,
            // wherever it sits.
            match what.kept {
                // The object stayed in the worker, which hands the function that.
                Some(h) => scalar(out, &Value::Function(h)),
                None => refused(out, what),
            }
            return Ok(0);
        }
        if let Value::Map(entries) = v {
            // A Map is rebuilt by the worker from its entries, each
            // written as any other value is.
            let mut flags = 0;
            out.push_str("{\"$m\":[");
            for (i, (k, x)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('[');
                flags |= self.value(k, place, out)?;
                out.push(',');
                flags |= self.value(x, place, out)?;
                out.push(']');
            }
            out.push_str("]}");
            return Ok(flags);
        }
        let Some(p) = ptr_of(v) else {
            // A live object stays in the worker, as a function does: it crosses as its handle.
            if let Value::Function(h) | Value::Printable(brrrty_js::Printable { handle: h, .. }) = v
                && self.table.made_by_call(h.0)
            {
                if self.root.is_none() {
                    self.added.made = true;
                }
                scalar(out, v);
                return Ok(DYNAMIC);
            }
            scalar(out, v);
            return Ok(0);
        };
        if let Some(&id) = self.table.ids.get(&p) {
            return self.refer(id, out);
        }
        match place {
            Place::Definition => self.container(v, p, out),
            Place::Request
                if shared(v) || (!self.table.on_its_own && self.table.copied(v).is_some()) =>
            {
                let id = self.define(v, p)?;
                self.refer(id, out)
            }
            Place::Request => match v {
                Value::Array(a) => self.array(a, Place::Request, out),
                Value::Object(o) => self.object(o, Place::Request, out, false),
                _ => Ok(0),
            },
        }
    }

    /// Write `x`, the value of a key of a page's data (see [`is_page_data`]). A large one (a graph of the site, a
    /// file tree: what a computed function gives every page) goes as text, in a line of its own
    /// that is sent once for all the pages it is the same on, and the worker makes the value when
    /// a function first reads it there (see the worker's `Held`): `{"$h":[n, key]}`, where `n` is
    /// how many ids it takes, in its place as if it were written here.
    ///
    /// `name` is its key: on most pages it is the same as on the page before, which is seen without
    /// writing it.
    fn held(&mut self, name: &str, x: &Value, out: &mut String) -> Result<u8, String> {
        // One the worker has already (a data file's, which the pages share) is referred to by its
        // id: nothing of it is compared or written.
        if ptr_of(x).is_some_and(|p| self.table.ids.contains_key(&p)) {
            return self.value(x, Place::Definition, out);
        }
        let ids = self.table.flags.len();
        let of = copies::original(x);
        if let Some(last) = self.table.last_held.get_mut(name)
            && ((of.is_some() && of == last.of) || same(x, &last.value))
        {
            last.of = of;
            let last = last.clone();
            let mut parts = Vec::with_capacity(last.ids);
            if plain(x, &ByObject::read(), &mut parts, &mut None)
                && parts.len() == last.ids
                && self.number(&parts)
            {
                #[cfg(debug_assertions)]
                check_as_written(x, &parts, &last.text);
                self.refer_held(ids, last.key, out);
                return Ok(0);
            }
        }
        let (referred, fresh, linked, needs) = (
            self.referred,
            self.table.fresh.len(),
            self.table.linked.len(),
            self.needs.len(),
        );
        let mut text = String::new();
        let flags = self.value(x, Place::Definition, &mut text)?;
        #[cfg(test)]
        if text.len() >= HELD_MIN {
            WRITTEN.with(|w| w.set(w.get() + 1));
        }
        // Only what stands for itself: no item in it, nothing defined elsewhere, nothing that
        // changes or is told apart later.
        if text.len() < HELD_MIN
            || flags != 0
            || self.referred != referred
            || self.table.fresh.len() != fresh
            || self.table.linked.len() != linked
            || self.needs.len() != needs
        {
            out.push_str(&text);
            return Ok(flags);
        }
        let text: Arc<str> = Arc::from(text);
        let key = match self.table.held.get(&text) {
            Some(key) => *key,
            None => {
                let key = self.table.held.len() as u32;
                let line = Line::new(
                    Arc::from(format!("{{\"op\":\"held\",\"key\":{key},\"v\":{text}}}")),
                    0,
                );
                self.table.lines.push(line.clone());
                self.added.lines.push(line);
                self.table.held.insert(text.clone(), key);
                key
            }
        };
        let (mut parts, written) = (Vec::new(), self.table.flags.len() - ids);
        if plain(x, &ByObject::read(), &mut parts, &mut None) && parts.len() == written {
            let last = Held {
                value: x.clone(),
                #[cfg(debug_assertions)]
                text,
                key,
                ids: written,
                of,
            };
            self.table.last_held.insert(name.to_string(), last);
        }
        self.refer_held(ids, key, out);
        Ok(flags)
    }

    /// Write that the value whose ids start at `ids` is the text `key`.
    fn refer_held(&mut self, ids: usize, key: u32, out: &mut String) {
        // One held in another would come into the worker's view out of the order of the ids (see
        // its `objectAt`): what holds this one is written in its place.
        self.referred += 1;
        let _ = write!(out, "{{\"$h\":[{},{key}]}}", self.table.flags.len() - ids);
    }

    /// Give `parts`, the lists and objects of a value in the order they are written, the next ids,
    /// as [`Writer::container`] does. `false`, with none given, where one has an id already (it is
    /// in there twice, or was defined before): it is referred to by that.
    fn number(&mut self, parts: &[(usize, &Value)]) -> bool {
        let start = self.table.flags.len();
        for (n, (p, _)) in parts.iter().enumerate() {
            match self.table.ids.entry(*p) {
                Entry::Vacant(free) => free.insert((start + n) as u32),
                Entry::Occupied(_) => {
                    for (p, _) in &parts[..n] {
                        self.table.ids.remove(p);
                    }
                    return false;
                }
            };
        }
        self.numbered.extend(parts.iter().map(|(p, _)| *p));
        let end = start + parts.len();
        let root = self.root;
        self.table.flags.resize(end, 0);
        self.table
            .roots
            .extend((start..end).map(|id| root.unwrap_or(id as u32)));
        refs(&self.table.refs).extend(parts.iter().map(|(_, v)| (*v).clone()));
        true
    }

    fn refer(&mut self, id: u32, out: &mut String) -> Result<u8, String> {
        self.referred += 1;
        let flags = self.table.flags[id as usize];
        if flags & GUARDED != 0 && !self.guard {
            return Err(WHOLE_COLLECTIONS.to_string());
        }
        if flags & DYNAMIC != 0 {
            let root = self.table.roots[id as usize];
            if Some(root) != self.root {
                self.need(root);
            }
        }
        let _ = write!(out, "{{\"$R\":{id}}}");
        Ok(flags)
    }

    /// Note that what is being written needs the dynamic definition `root`.
    fn need(&mut self, root: u32) {
        if !self.table.dynamic.contains_key(&root) {
            return;
        }
        if !self.needs.contains(&root) {
            self.needs.push(root);
        }
        let mut stack = vec![root];
        while let Some(r) = stack.pop() {
            if self.added.dynamic.contains(&r) {
                continue;
            }
            self.added.dynamic.push(r);
            if let Some(d) = self.table.dynamic.get(&r) {
                stack.extend(d.needs.iter().copied());
            }
        }
        self.added.dynamic.sort_unstable();
    }

    /// Define `v` (at address `p`), which a data file gave, as what the worker sent then:
    /// `{"op":"own","id":id,"n":n,"key":key}`. The worker makes the value when something first
    /// reads it there, and most of a site's data no function reads. `None` where it isn't such a
    /// value, or something is known of it that the text doesn't say.
    fn own(&mut self, v: &Value, p: usize) -> Option<u32> {
        let key = *self.table.own.get(address(v)?)?;
        let mut parts = Vec::new();
        if brrrty_js::traps::is_everybodys(p)
            || !plain(v, &ByObject::read(), &mut parts, &mut Some(HashSet::new()))
        {
            return None;
        }
        let id = self.table.flags.len() as u32;
        let root = self.root.replace(id);
        let numbered = self.number(&parts);
        self.root = root;
        if !numbered {
            return None;
        }
        self.table.holds.push(v.clone());
        let n = parts.len();
        let line = Line::new(
            Arc::from(format!(
                "{{\"op\":\"own\",\"id\":{id},\"n\":{n},\"key\":{key}}}"
            )),
            0,
        );
        self.table.lines.push(line.clone());
        self.added.lines.push(line);
        Some(id)
    }

    /// Define `v` (at address `p`) in a line of its own.
    fn define(&mut self, v: &Value, p: usize) -> Result<u32, String> {
        if let Some(id) = self.own(v, p) {
            return Ok(id);
        }
        let id = self.table.flags.len() as u32;
        let (root_before, needs_before) = (self.root, std::mem::take(&mut self.needs));
        self.root = Some(id);
        self.numbered.clear();
        let mut text = String::with_capacity(256);
        let _ = write!(text, "{{\"op\":\"def\",\"id\":{id},\"v\":");
        let start = self.table.flags.len();
        let r = self.container(v, p, &mut text);
        let needs = std::mem::replace(&mut self.needs, needs_before);
        self.root = root_before;
        let flags = match r {
            Ok(f) => f,
            Err(why) => {
                // Nothing of it was sent: forget what it numbered.
                for p in self.numbered.drain(..) {
                    self.table.ids.remove(&p);
                }
                self.table.flags.truncate(start);
                self.table.roots.truncate(start);
                self.table.linked.retain(|(id, _)| (*id as usize) < start);
                refs(&self.table.refs).truncate(start);
                return Err(why);
            }
        };
        let _ = write!(text, ",\"n\":{}", self.table.flags.len() - start);
        // The worker may get an element before the list it is in: it can't tell whose it is.
        if matches!(v, Value::Object(o) if !is_page_data(o)) && brrrty_js::traps::is_everybodys(p) {
            text.push_str(",\"s\":1");
        }
        text.push('}');
        self.table.holds.push(v.clone());
        let line: Arc<str> = Arc::from(text);
        let dynamic = flags & DYNAMIC != 0;
        if dynamic {
            self.table.dynamic.insert(
                id,
                DynamicDef {
                    line: line.clone(),
                    needs,
                    links: Vec::new(),
                },
            );
            self.need(id);
        }
        let line = Line::new(line, flags);
        self.table.lines.push(line.clone());
        self.added.lines.push(line);
        Ok(id)
    }

    /// A list or object of a definition: it takes the next id.
    fn container(&mut self, v: &Value, p: usize, out: &mut String) -> Result<u8, String> {
        let earlier = self.table.earlier(v);
        let id = self.table.flags.len() as u32;
        self.table.ids.insert(p, id);
        self.numbered.push(p);
        self.table.flags.push(0);
        self.table.roots.push(self.root.unwrap_or(id));
        refs(&self.table.refs).push(v.clone());
        if let Some(earlier) = earlier {
            let _ = write!(out, "{{\"$as\":{earlier}");
            if let Value::Object(o) = v
                && let Some(links) = brrrty_js::traps::links(o)
            {
                out.push_str(",\"l\":");
                strings(out, &links.keys().collect::<Vec<_>>());
            }
            out.push_str(",\"v\":");
        }
        let mut flags = match v {
            Value::Array(a) => self.array(a, Place::Definition, out)?,
            Value::Object(o) => self.object(o, Place::Definition, out, false)?,
            _ => 0,
        };
        if earlier.is_some() {
            out.push('}');
            flags |= CHANGES;
        }
        self.table.flags[id as usize] = flags;
        Ok(flags)
    }

    fn array(&mut self, a: &[Value], place: Place, out: &mut String) -> Result<u8, String> {
        let mut flags = 0;
        out.push('[');
        for (i, x) in a.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            flags |= self.value(x, place, out)?;
        }
        out.push(']');
        Ok(flags)
    }

    /// An object's own wire form. `top`: a render's own data, whose
    /// `content` (a layout's, given `undefined` by a template's render) is
    /// a value, not an item's marker.
    fn object(
        &mut self,
        o: &indexmap::IndexMap<String, Value>,
        place: Place,
        out: &mut String,
        top: bool,
    ) -> Result<u8, String> {
        if place == Place::Definition
            && !top
            && brrrty_js::traps::CONTENT_KEYS
                .iter()
                .any(|k| matches!(o.get(*k), Some(Value::Undefined)))
        {
            let id = (self.table.flags.len() - 1) as u32;
            let ptr = brrrty_js::traps::object_id(o);
            self.table.items.insert(ptr, id);
            self.table.fresh.push(ptr);
        }
        let links = brrrty_js::traps::links(o);
        if place == Place::Definition
            && let Some(links) = &links
        {
            let id = (self.table.flags.len() - 1) as u32;
            self.table.linked.push((id, links.clone()));
        }
        // A page is still passed by itself, and by all that holds it: only its names can't be given.
        let unlisted = is_item(o)
            .then(|| brrrty_js::traps::unordered_reason(o))
            .flatten();
        let guard = if unlisted.is_some() {
            None
        } else {
            guard_of(o)
        };
        if guard.is_some() && !self.guard {
            return Err(WHOLE_COLLECTIONS.to_string());
        }
        let mut flags = if guard.is_some() { GUARDED } else { 0 };
        if brrrty_js::traps::is_watched(o) {
            flags |= WATCHED;
        }
        let escaped = guard.is_some() || unlisted.is_some() || o.keys().any(|k| k.starts_with('$'));
        out.push_str(if escaped { "{\"$o\":[" } else { "{" });
        let holds = place == Place::Definition && is_page_data(o);
        let mut first = true;
        let mut entry = |out: &mut String, k: &str| {
            if !first {
                out.push(',');
            }
            first = false;
            if escaped {
                out.push('[');
                string(out, k);
                out.push(',');
            } else {
                string(out, k);
                out.push(':');
            }
        };
        for (k, x) in o.iter() {
            if k == brrrty_js::traps::UNPREPROCESSED || k == brrrty_js::traps::FRONT_MATTER {
                continue;
            }
            entry(out, k);
            if links.as_ref().is_some_and(|l| l.contains_key(k)) {
                scalar(out, &Value::Undefined);
            } else if let (true, "template", Some(Value::String(raw))) = (
                matches!(x, Value::Undefined),
                k.as_str(),
                o.get(brrrty_js::traps::UNPREPROCESSED)
                    .or_else(|| o.get("rawInput")),
            ) {
                // An item's `template`: only `read()` is supported, which
                // gives the raw source (see the worker's `$tpl`).
                out.push_str("{\"$tpl\":");
                string(out, raw);
                if let Some(front) = o.get(brrrty_js::traps::FRONT_MATTER) {
                    out.push_str(",\"$fm\":");
                    flags |= self.value(front, place, out)?;
                }
                out.push('}');
            } else if is_trap(k, x)
                && !(top && brrrty_js::traps::CONTENT_KEYS.contains(&k.as_str()))
            {
                if k == "collections" {
                    trap_on_use(out, &trap_reason(k));
                } else {
                    trap(out, &trap_reason(k));
                }
            } else if holds
                && matches!(x, Value::Object(_) | Value::Array(_))
                && !READ_OFTEN.contains(&k.as_str())
            {
                flags |= self.held(k, x, out)?;
            } else {
                flags |= self.value(x, place, out)?;
            }
            if escaped {
                out.push(']');
            }
        }
        if brrrty_js::traps::is_item_data(o) {
            brrrty_js::traps::note_item_data_handed();
        }
        if let Some(keys) = brrrty_js::traps::withheld_keys(o) {
            let empty = brrrty_js::traps::empty_until_run_keys(o);
            for k in keys.iter().filter(|k| !o.contains_key(k.as_str())) {
                entry(out, k);
                if let Some(e) = empty.as_ref().filter(|e| e.keys.contains(k)) {
                    trap_after_collections(out, &withheld_reason(k), e.at_start);
                } else {
                    trap(out, &withheld_reason(k));
                }
                if escaped {
                    out.push(']');
                }
            }
        }
        match guard {
            Some(c) => {
                out.push_str("],\"$c\":");
                out.push_str(&c);
                out.push('}');
            }
            None if unlisted.is_some() => {
                out.push_str("],\"$n\":");
                string(out, unlisted.as_deref().unwrap_or_default());
                out.push('}');
            }
            None => out.push_str(if escaped { "]}" } else { "}" }),
        }
        Ok(flags)
    }
}

/// A value that is no list or object, as JSON text.
fn scalar(out: &mut String, v: &Value) {
    match v {
        Value::Undefined => out.push_str("{\"$u\":1}"),
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(n) => number(out, *n),
        Value::String(s) => string(out, s),
        Value::Date(d) => match d.time() {
            Some(t) => {
                let _ = write!(out, "{{\"$d\":{}}}", t.timestamp_millis());
            }
            None => out.push_str("{\"$D\":1}"),
        },
        Value::Function(h) | Value::Printable(brrrty_js::Printable { handle: h, .. }) => {
            let _ = write!(out, "{{\"$f\":{}}}", h.0);
        }
        // Refused before it gets here (see `Writer::value`).
        Value::Array(_) | Value::Object(_) | Value::Map(_) | Value::Url(_) | Value::Refused(_) => {
            out.push_str("null")
        }
    }
}

/// A number as JSON text that reads back as the same number.
pub(crate) fn number(out: &mut String, n: f64) {
    if n.is_nan() {
        out.push_str("{\"$n\":\"NaN\"}");
    } else if n == f64::INFINITY {
        out.push_str("{\"$n\":\"Infinity\"}");
    } else if n == f64::NEG_INFINITY {
        out.push_str("{\"$n\":\"-Infinity\"}");
    } else if n == 0.0 {
        out.push_str(if n.is_sign_negative() {
            "{\"$n\":\"-0\"}"
        } else {
            "0"
        });
    } else if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        let _ = write!(out, "{}", n as i64);
    } else {
        // Rust's shortest text that reads back as `n`: `1.5`, `1e21`.
        let _ = write!(out, "{n:?}");
    }
}

/// A string as JSON text.
pub(crate) fn string(out: &mut String, s: &str) {
    out.push('"');
    let bytes = s.as_bytes();
    let mut from = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc: Option<&str> = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0..=0x1f => None,
            _ => continue,
        };
        out.push_str(&s[from..i]);
        match esc {
            Some(e) => out.push_str(e),
            None => {
                let _ = write!(out, "\\u{b:04x}");
            }
        }
        from = i + 1;
    }
    out.push_str(&s[from..]);
    out.push('"');
}

/// A list of strings as JSON text.
pub(crate) fn strings<S: AsRef<str>>(out: &mut String, list: &[S]) {
    out.push('[');
    for (i, s) in list.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(out, s.as_ref());
    }
    out.push(']');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn value(j: serde_json::Value) -> Value {
        Value::from_json(&j)
    }

    #[test]
    fn a_shared_value_is_defined_once_and_referred_to_after() {
        let mut t = Table::default();
        let big = value(json!({"a": [1, 2, {"b": "x"}], "c": null}));
        let page = Value::Object(Arc::new(
            [
                ("big".to_string(), big.clone()),
                ("n".to_string(), Value::Number(1.5)),
            ]
            .into_iter()
            .collect(),
        ));
        let (mut out, mut added) = (String::new(), Added::default());
        t.page_data(&page, false, &mut out, &mut added).unwrap();
        assert_eq!(out, r#"{"big":{"$R":0},"n":1.5}"#);
        assert_eq!(added.lines.len(), 1);
        assert_eq!(
            &*added.lines[0].text,
            r#"{"op":"def","id":0,"v":{"a":[1,2,{"b":"x"}],"c":null},"n":3}"#
        );
        // The list inside took id 1 and the object in it id 2.
        let Value::Object(o) = &big else { panic!() };
        let inner = o.get("a").unwrap().clone();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&inner, false, &mut out, &mut added).unwrap();
        assert_eq!(out, r#"{"$R":1}"#);
        assert!(added.lines.is_empty());
    }

    #[test]
    fn linked_objects_are_defined_once_and_a_long_chain_does_not_recurse() {
        use brrrty_js::traps;
        let n = 50_000;
        let datas: Vec<Value> = (0..n)
            .map(|i| value(json!({"n": i, "next": null, "list": null})))
            .map(|v| {
                let Value::Object(o) = v else { panic!() };
                let mut o = o.as_ref().clone();
                o.insert("next".into(), Value::Undefined);
                Value::Object(Arc::new(o))
            })
            .collect();
        let id = |v: &Value| {
            let Value::Object(o) = v else { panic!() };
            traps::object_id(o)
        };
        for (i, d) in datas.iter().enumerate() {
            let next = datas[(i + 1) % n].clone();
            traps::link(id(d), Arc::new([("next".to_string(), next)].into()));
        }
        let mut t = Table::default();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&datas[0], false, &mut out, &mut added).unwrap();
        for d in &datas {
            traps::unlink(id(d));
        }
        assert_eq!(out, r#"{"$R":0}"#);
        assert_eq!(t.len() as usize, n);
        assert_eq!(added.lines.len(), 2 * n);
        assert_eq!(
            &*added.lines[0].text,
            r#"{"op":"def","id":0,"v":{"n":0,"next":{"$u":1},"list":null},"n":1}"#
        );
        // The last leads back to the first.
        assert_eq!(
            &*added.lines[2 * n - 1].text,
            format!(
                r#"{{"op":"link","id":{},"v":[["next",{{"$R":0}}]]}}"#,
                n - 1
            )
        );
    }

    #[test]
    fn an_object_that_stands_for_one_the_worker_has_changes_it() {
        use brrrty_js::traps;
        let id = |v: &Value| ptr_of(v).unwrap();
        let (old, new) = (value(json!({"n": 1})), value(json!({"n": 2})));
        let other = value(json!({"n": 3}));
        // Held by a page's data, so defined.
        let _held = [old.clone(), new.clone(), other.clone()];
        traps::stand_for(id(&new), [id(&old)].into());
        let at = traps::all_stand(vec![new.clone()]);
        let mut t = Table::default();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&old, false, &mut out, &mut added).unwrap();
        t.argument(&other, false, &mut out, &mut added).unwrap();
        assert!(added.lines.iter().all(Line::goes_ahead));
        // Before any request refers to it, and once.
        let mut changed = Added::default();
        t.send_changed(&mut changed);
        t.send_changed(&mut changed);
        // A list that holds it waits for it too.
        let list = Value::Array(Arc::new(vec![new.clone()]));
        let _held_too = list.clone();
        t.argument(&list, false, &mut out, &mut changed).unwrap();
        traps::stand_down(id(&new));
        traps::forget_standing(at);
        let lines: Vec<&str> = changed.lines.iter().map(|l| &*l.text).collect();
        assert_eq!(
            lines,
            [
                r#"{"op":"def","id":2,"v":{"$as":0,"v":{"n":2}},"n":1}"#,
                r#"{"op":"def","id":3,"v":[{"$R":2}],"n":1}"#,
            ]
        );
        assert!(!changed.lines.iter().any(Line::goes_ahead));
    }

    #[test]
    fn a_value_nothing_else_holds_goes_in_the_request() {
        let mut t = Table::default();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&value(json!([1, {"k": "v"}])), false, &mut out, &mut added)
            .unwrap();
        assert_eq!(out, r#"[1,{"k":"v"}]"#);
        assert!(added.lines.is_empty());
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn keys_that_look_like_wire_forms_are_escaped() {
        let mut t = Table::default();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&value(json!({"$R": 3})), false, &mut out, &mut added)
            .unwrap();
        assert_eq!(out, r#"{"$o":[["$R",3]]}"#);
    }

    #[test]
    fn numbers_and_strings_read_back_as_themselves() {
        for n in [
            0.5,
            1e21,
            -1.25e-7,
            123456789.0,
            9.007199254740993e15,
            1e300,
        ] {
            let mut s = String::new();
            number(&mut s, n);
            assert_eq!(serde_json::from_str::<f64>(&s).unwrap(), n, "{s}");
        }
        let mut s = String::new();
        string(&mut s, "a\"b\\c\n\u{1}\u{2028}é");
        assert_eq!(
            serde_json::from_str::<String>(&s).unwrap(),
            "a\"b\\c\n\u{1}\u{2028}é"
        );
    }

    #[test]
    fn forgetting_defines_a_value_again_under_a_new_id() {
        let mut t = Table::default();
        let big = value(json!([1, 2]));
        let keep = big.clone();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&big, false, &mut out, &mut added).unwrap();
        assert_eq!(out, r#"{"$R":0}"#);
        t.forget();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&big, false, &mut out, &mut added).unwrap();
        assert_eq!(out, r#"{"$R":1}"#);
        assert_eq!(added.lines.len(), 1);
        drop(keep);
    }

    /// The `data` of page `n`, with `graph` in it.
    fn page_with(n: usize, graph: Value) -> Value {
        let page = value(json!({ "inputPath": format!("./n{n}.md") }));
        let entries = [("page".to_string(), page), ("graph".to_string(), graph)];
        Value::Object(Arc::new(entries.into_iter().collect()))
    }

    /// A value large enough to be held as text, with 42 lists and objects in it.
    fn graph() -> serde_json::Value {
        let nodes: Vec<_> = (0..40)
            .map(|i| json!({"id": i, "text": "word ".repeat(40), "none": null}))
            .collect();
        json!({ "nodes": nodes, "home": "/" })
    }

    /// What a request that hands `v` to a call sends before it.
    fn sent(t: &mut Table, v: &Value) -> Vec<String> {
        let _held = v.clone();
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(v, false, &mut out, &mut added).unwrap();
        added.lines.iter().map(|l| l.text.to_string()).collect()
    }

    #[test]
    fn a_large_value_that_is_the_same_on_every_page_is_written_once() {
        const PAGES: usize = 20;
        let mut t = Table::default();
        WRITTEN.with(|w| w.set(0));
        // Each page has a value of its own, as in 11ty.
        let pages: Vec<Value> = (0..PAGES).map(|n| page_with(n, value(graph()))).collect();
        let lines = sent(&mut t, &Value::Array(Arc::new(pages.clone())));
        assert_eq!(lines.len(), 2, "its text, then the list");
        assert_eq!(lines[1].matches("{\"$h\":[42,0]}").count(), PAGES);
        assert_eq!(WRITTEN.with(|w| w.get()), 1);
        // The ids are those the worker gives them when it reads the text: the list, then 44 for
        // each page (its data, its `page`, the value and what is in that).
        for (n, page) in pages.iter().enumerate() {
            let Value::Object(data) = page else { panic!() };
            let nodes = data["graph"].get("nodes");
            let Value::Array(list) = &nodes else { panic!() };
            for (v, at) in [(&data["graph"], 0), (&nodes, 1), (&list[39], 41)] {
                let (mut out, mut added) = (String::new(), Added::default());
                t.argument(v, false, &mut out, &mut added).unwrap();
                assert_eq!(out, format!("{{\"$R\":{}}}", 1 + n * 44 + 2 + at));
            }
        }
    }

    /// Pages that hold one list or object, as they hold what a data file gave: it crosses with the
    /// first of them, and the others only refer to it, without looking through it (a large one
    /// times many pages is the build).
    #[test]
    fn a_large_value_pages_share_crosses_once_and_is_not_looked_through_again() {
        const PAGES: usize = 20;
        let shared = value(graph());
        let pages: Vec<Value> = (0..PAGES).map(|n| page_with(n, shared.clone())).collect();
        COMPARED.with(|c| c.set(0));
        let lines = sent(&mut Table::default(), &Value::Array(Arc::new(pages)));
        assert_eq!(lines.len(), 2, "its text, then the list");
        assert_eq!(lines.concat().matches("\"id\":39,").count(), 1);
        assert_eq!(lines[1].matches("{\"$h\":[42,0]}").count(), 1);
        assert_eq!(lines[1].matches("\"graph\":{\"$R\":").count(), PAGES - 1);
        assert_eq!(COMPARED.with(|c| c.get()), 0);
    }

    /// The reader of Node's replies knows which values are copies of one another.
    #[test]
    fn copies_of_one_large_value_are_not_compared_on_every_page() {
        const PAGES: usize = 20;
        let first = value(graph());
        let of = brrrty_js::copies::Original::new();
        let copy = || {
            let v = value(graph());
            brrrty_js::copies::note(&v, of);
            v
        };
        let mut pages = vec![page_with(0, first)];
        pages.extend((1..PAGES).map(|n| page_with(n, copy())));
        let mut t = Table::default();
        COMPARED.with(|c| c.set(0));
        let lines = sent(&mut t, &Value::Array(Arc::new(pages)));
        assert_eq!(lines[1].matches("{\"$h\":[42,0]}").count(), PAGES);
        // The second page's with the first, which has 163 values in it.
        assert_eq!(COMPARED.with(|c| c.get()), 163);
        // One that is a copy of another value is compared.
        let other = value(graph());
        brrrty_js::copies::note(&other, brrrty_js::copies::Original::new());
        let lines = sent(&mut t, &page_with(PAGES, other));
        assert!(lines[0].contains("{\"$h\":[42,0]}"), "{}", lines[0]);
        assert_eq!(COMPARED.with(|c| c.get()), 2 * 163);
    }

    #[test]
    fn a_large_value_that_is_almost_the_last_pages_is_written_as_itself() {
        let after = |second: Value| after(&value(graph()), &second);
        let changed = |change: &dyn Fn(&mut indexmap::IndexMap<String, Value>)| {
            let Value::Object(mut o) = value(graph()) else {
                panic!()
            };
            change(Arc::make_mut(&mut o));
            Value::Object(o)
        };
        let number = |n: f64| {
            changed(&|o| {
                o.insert("home".into(), Value::Number(n));
            })
        };
        assert!(after(value(graph()))[0].contains("{\"$h\":[42,0]}"));
        let lines = after(changed(&|o| {
            o.insert("home".into(), Value::Undefined);
        }));
        assert!(lines[0].contains("\"home\":{\"$u\":1}"), "{}", lines[0]);
        // The same keys in another order.
        let lines = after(changed(&|o| o.reverse()));
        assert!(
            lines[0].contains("\"v\":{\"home\":\"/\",\"nodes\":"),
            "{}",
            lines[0]
        );
        // `0 === -0`, and a function can tell them apart.
        let lines = self::after(&number(0.0), &number(-0.0));
        assert!(lines[0].contains("{\"$n\":\"-0\"}"), "{}", lines[0]);
        // One object in two places stays one object.
        let node = value(json!({"id": 0, "text": "word ".repeat(40), "none": null}));
        let lines = after(changed(&|o| {
            let Some(Value::Array(nodes)) = o.get_mut("nodes") else {
                panic!()
            };
            let nodes = Arc::make_mut(nodes);
            nodes[0] = node.clone();
            nodes[1] = node.clone();
        }));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("{\"$R\":48},"), "{}", lines[0]);
        // One the worker has already is that one.
        let mut t = Table::default();
        let known = value(graph());
        sent(&mut t, &page_with(0, value(graph())));
        sent(&mut t, &known);
        let lines = sent(&mut t, &page_with(1, known.clone()));
        assert!(lines[0].contains("\"graph\":{\"$R\":44}"), "{}", lines[0]);
        // Brrrty is to know when a function is handed a watched object.
        let watched = value(graph());
        let Value::Object(o) = &watched else { panic!() };
        let id = brrrty_js::traps::object_id(o);
        brrrty_js::traps::watch(id);
        let lines = after(watched.clone());
        brrrty_js::traps::unwatch(id);
        assert!(!lines[0].contains("$h"), "{}", lines[0]);
    }

    /// What page 1 with `second` sends after page 0 with `first`. It must be what it sends when the
    /// last page's text isn't at hand, and take as many ids.
    fn after(first: &Value, second: &Value) -> Vec<String> {
        let (first, second) = (page_with(0, first.clone()), page_with(1, second.clone()));
        let send = |compare: bool| {
            let mut t = Table::default();
            sent(&mut t, &first);
            if !compare {
                t.last_held.clear();
            }
            (sent(&mut t, &second), t.len())
        };
        let compared = send(true);
        assert_eq!(compared, send(false));
        compared.0
    }

    /// [`graph`] with one more key.
    fn graph_with(key: &str, x: serde_json::Value) -> Value {
        let mut g = graph();
        g[key] = x;
        value(g)
    }

    #[test]
    fn a_key_the_worker_is_not_sent_takes_no_ids_on_the_next_page() {
        for key in [
            brrrty_js::traps::FRONT_MATTER,
            brrrty_js::traps::UNPREPROCESSED,
        ] {
            let g = || graph_with("extra", json!({ key: {"a": [1]} }));
            let lines = after(&g(), &g());
            // `extra`, and nothing for what is in it.
            assert!(lines[0].contains("{\"$h\":[43,0]}"), "{}", lines[0]);
        }
    }

    #[test]
    fn a_value_with_a_withheld_key_is_not_taken_for_one_without() {
        let withheld = value(graph());
        let Value::Object(o) = &withheld else {
            panic!()
        };
        let id = brrrty_js::traps::object_id(o);
        brrrty_js::traps::withhold(id, Arc::from(["gone".to_string()]));
        let lines = after(&withheld, &value(graph()));
        // Nor the other way round.
        let other = after(&value(graph()), &withheld);
        brrrty_js::traps::release(id);
        assert_eq!(lines.len(), 2, "its own text, then the page");
        assert!(!lines[0].contains("gone"), "{}", lines[0]);
        assert!(other[0].contains("gone"), "{}", other[0]);
    }

    /// A source whose items become ready one by one.
    struct Trickle {
        ptrs: Vec<usize>,
        ready: std::sync::atomic::AtomicUsize,
    }

    impl brrrty_js::traps::ContentSource for Trickle {
        fn content(&self, item: usize) -> Option<brrrty_js::traps::Content> {
            let i = self.ptrs.iter().position(|p| *p == item)?;
            Some(
                if i < self.ready.load(std::sync::atomic::Ordering::SeqCst) {
                    brrrty_js::traps::Content::Ready(Value::String("x".into()))
                } else {
                    brrrty_js::traps::Content::Pending
                },
            )
        }

        fn ready_since(&self, from: usize) -> Vec<usize> {
            let n = self.ready.load(std::sync::atomic::Ordering::SeqCst);
            self.ptrs
                .get(from..n)
                .map(<[usize]>::to_vec)
                .unwrap_or_default()
        }
    }

    #[test]
    fn item_content_checks_stay_within_items_plus_requests() {
        const N: usize = 200;
        let objects: Vec<_> = (0..N)
            .map(|_| {
                Arc::new(
                    [
                        ("templateContent".to_string(), Value::Undefined),
                        ("content".to_string(), Value::Undefined),
                    ]
                    .into_iter()
                    .collect::<indexmap::IndexMap<String, Value>>(),
                )
            })
            .collect();
        let ptrs: Vec<usize> = objects
            .iter()
            .map(|o| brrrty_js::traps::object_id(o))
            .collect();
        let items: Vec<Value> = objects.iter().map(|o| Value::Object(o.clone())).collect();
        let source = Arc::new(Trickle {
            ptrs,
            ready: std::sync::atomic::AtomicUsize::new(0),
        });
        let _g = brrrty_js::traps::install(source.clone());
        CHECKS.with(|c| c.set(0));
        let mut t = Table {
            wants_content: true,
            ..Table::default()
        };
        let list = Value::Array(Arc::new(items.clone()));
        let (mut out, mut added) = (String::new(), Added::default());
        t.argument(&list, false, &mut out, &mut added).unwrap();
        let mut sent = 0;
        for k in 1..=N {
            source.ready.store(k, std::sync::atomic::Ordering::SeqCst);
            let (mut out, mut added) = (String::new(), Added::default());
            t.argument(&Value::Number(1.0), false, &mut out, &mut added)
                .unwrap();
            sent += added.lines.len();
        }
        assert_eq!(sent, N, "every item's content is sent once");
        let checks = CHECKS.with(|c| c.get());
        assert!(checks <= 2 * N, "{checks} content checks");
    }
}
