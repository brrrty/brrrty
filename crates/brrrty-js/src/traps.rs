//! Reads Brrrty can't answer from the data alone, noticed while a template
//! renders.
//!
//! An object can hold a property whose value is `undefined` as a marker for
//! "11ty has a value here that the data doesn't carry". Two kinds exist:
//!
//! - A collection item's `templateContent` and `content`. The build installs
//!   a [`ContentSource`] on the rendering thread; a read asks it for the
//!   item's rendered content and is recorded (see [`take_item_reads`]), so
//!   the build knows which pages each page read and can order them like
//!   11ty. Without a source (a permalink or computed value renders before
//!   any content exists) the read is a trap.
//! - Everything else in [`TRAP_KEYS`] (`template`, an item's own
//!   `data.collections`): reading it, or listing the object's properties,
//!   records a trap. The renderer collects the traps after each render, and
//!   the caller refuses the page instead of printing a wrong value.
//!
//! A registered ("open") object also traps a read of a property it doesn't
//! have: the `collections` object of a site whose 11ty config may add
//! collections Brrrty can't see.
//!
//! A registered ("withholding") object traps a read of the keys it was
//! registered with, and a listing of its properties: a collection item's
//! `data`, which lacks the keys whose value Brrrty can't supply (see
//! [`withhold`]).
//!
//! A linked object is a collection item's `data` whose value under some keys
//! holds other items (`nextPost`), and through them itself. A [`Value`] is a
//! tree, so the object holds `undefined` there and the values are kept beside
//! it (see [`link`]): a read gives them, so an item is one object however it
//! is reached.
//!
//! An object may stand for earlier ones: a collection item (or its `data`)
//! made again because its page's data changed (see [`stand_for`]). A runtime
//! that was given an earlier one keeps it, as it is now.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock, RwLockReadGuard};

use indexmap::IndexMap;

use crate::by_address::{ByAddress, PtrMap, address};
use crate::functions::Reader;
use crate::{FnHandle, Value};

/// Properties that are traps when they hold `undefined`.
pub const TRAP_KEYS: [&str; 5] = [
    "templateContent",
    "content",
    "template",
    "collections",
    "rawInput",
];

/// The key an item holds its body under before the preprocessors changed it, when they did.
/// Not an 11ty property: the worker's `template.read()` uses it and the item shows no such key.
pub const UNPREPROCESSED: &str = "$unpreprocessed";

/// The key an item holds its own front matter under (`template.frontMatter.data`).
/// Not an 11ty property: the worker's `template` uses it and the item shows no such key.
pub const FRONT_MATTER: &str = "$frontMatter";

/// How many keys `o` shows: its length, without the hidden keys a collection item carries for
/// the worker ([`UNPREPROCESSED`], [`FRONT_MATTER`]). A withholding object may show more than it
/// has, so counting it is a trap, whoever counts.
pub fn visible_len(o: &IndexMap<String, Value>) -> usize {
    note_item_listed(o);
    list_withheld(o);
    if UNCOUNTED.get(object_id(o), |_| ()).is_some() {
        list_unordered(o);
    }
    o.len()
        - [UNPREPROCESSED, FRONT_MATTER]
            .iter()
            .filter(|k| o.contains_key(**k))
            .count()
}

/// Whether `o` has no keys. One that looks empty may lack a withheld key, so that is counted as
/// [`visible_len`] does; one with a key isn't empty whatever else it lacks.
pub fn is_empty(o: &IndexMap<String, Value>) -> bool {
    o.is_empty() && visible_len(o) == 0
}

/// The property `key` of `o`, read as [`read`] does.
pub fn get(o: &IndexMap<String, Value>, key: &str) -> Option<Value> {
    read(o, key, o.get(key).cloned())
}

/// The properties that hold a collection item's rendered content.
pub const CONTENT_KEYS: [&str; 2] = ["templateContent", "content"];

/// The key a collection item's `template` object holds to say it carries
/// only `parsed`: any other member read or listed from it is a trap.
const TEMPLATE_GUARD: &str = "$template";

/// Prefix of a trap recorded for a marker property (`item.templateContent`).
pub const ITEM_PREFIX: &str = "item.";
/// Prefix of a trap recorded for a missing property of an open object.
pub const OPEN_PREFIX: &str = "collections.";

/// Prefix of a trap recorded for a read of a withheld key (`withheld.site`).
pub const WITHHELD_PREFIX: &str = "withheld.";

/// What is noted of some objects, by [`object_id`]. Every read of a property asks, on all threads at
/// once, and nearly always of an object nothing is noted of. So that is told without the lock, and
/// takes as long however many are noted: a site whose pages are tried in many orders has hundreds.
struct Notes<T> {
    of: LazyLock<RwLock<PtrMap<T>>>,
    /// A bit for each object noted, which others may share.
    may: [AtomicU64; 64],
}

impl<T> Notes<T> {
    const fn new() -> Notes<T> {
        Notes {
            of: LazyLock::new(RwLock::default),
            may: [const { AtomicU64::new(0) }; 64],
        }
    }

    fn bit(id: usize) -> (usize, u64) {
        let hash = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52;
        ((hash >> 6) as usize, 1 << (hash & 63))
    }

    /// Change what is noted of the object `id`, or note `first` of it.
    fn note(&self, id: usize, first: T, change: impl FnOnce(&mut T)) {
        if let Ok(mut of) = self.of.write() {
            let (word, bit) = Notes::<T>::bit(id);
            self.may[word].fetch_or(bit, Ordering::SeqCst);
            of.entry(id).and_modify(change).or_insert(first);
        }
    }

    /// Drop what is noted of `id` unless `keep` says otherwise.
    fn drop_unless(&self, id: usize, keep: impl FnOnce(&mut T) -> bool) {
        if let Ok(mut of) = self.of.write() {
            if of.get_mut(&id).is_some_and(|t| !keep(t)) {
                of.remove(&id);
            }
            if of.is_empty() {
                for word in &self.may {
                    word.store(0, Ordering::SeqCst);
                }
            }
        }
    }

    fn get<R>(&self, id: usize, read: impl FnOnce(&T) -> R) -> Option<R> {
        let (word, bit) = Notes::<T>::bit(id);
        if self.may[word].load(Ordering::Relaxed) & bit == 0 {
            return None;
        }
        self.of.read().ok()?.get(&id).map(read)
    }

    fn ids(&self) -> Vec<usize> {
        let of = self.of.read();
        of.map_or(Vec::new(), |of| of.keys().copied().collect())
    }
}

static OPEN: Notes<()> = Notes::new();

/// Objects whose names' order isn't known (the `collections` of a site
/// where 11ty orders templates by file-read timing), with why.
static UNORDERED: Notes<(Arc<str>, bool)> = Notes::new();

/// Of those in [`UNORDERED`], the ones whose names can't be counted either.
static UNCOUNTED: Notes<()> = Notes::new();

/// Prefix of a trap recorded for a listing of an object whose order isn't
/// known; the rest is why.
pub const ORDER_PREFIX: &str = "order.";

/// Watched objects, by [`object_id`]: any read of one, or a listing, is
/// noted on the reading thread (see [`touched`]). With how many times each is.
static WATCHED: Notes<usize> = Notes::new();

/// Withholding objects, by [`object_id`], with the keys they lack.
static WITHHELD: LazyLock<RwLock<PtrMap<Arc<[String]>>>> = LazyLock::new(RwLock::default);
/// How many objects are withholding, so a read can skip the lock when none.
static WITHHELD_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Of the withheld keys, those that hold `""` while the config's collection callbacks run.
static EMPTY_UNTIL_RUN: LazyLock<RwLock<PtrMap<EmptyKeys>>> = LazyLock::new(RwLock::default);

/// The linked objects, by [`object_id`], with the value of each linked key.
static LINKS: LazyLock<RwLock<PtrMap<Links>>> = LazyLock::new(RwLock::default);
/// How many objects are linked, so a read can skip the lock when none.
static LINKS_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The values of a linked object's keys that hold collection items.
pub type Links = Arc<IndexMap<String, Value>>;

/// What a [`ContentSource`] has for an item.
#[derive(Debug, Clone)]
pub enum Content {
    /// The rendered content.
    Ready(Value),
    /// Not rendered yet: the read gives `undefined`, and the render that
    /// made it is only a draft.
    Pending,
    /// It will never be there: the page failed, or 11ty doesn't render it.
    Refused,
}

/// How a read of an item's content went, as [`take_item_reads`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ready,
    Pending,
    Refused,
}

/// The rendered content of collection items, for the pages rendering on
/// this thread.
pub trait ContentSource: Send + Sync {
    /// The content of the item whose [`object_id`] is `item`, or `None` when
    /// `item` is not an item this source knows.
    fn content(&self, item: usize) -> Option<Content>;

    /// The items whose content became ready, in the order it did, from the
    /// `from`th on (`from` counts items this source has reported before).
    /// A source that can't say gives none.
    fn ready_since(&self, _from: usize) -> Vec<usize> {
        Vec::new()
    }
}

thread_local! {
    static HITS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    static SOURCE: RefCell<Option<Arc<dyn ContentSource>>> = const { RefCell::new(None) };
    static ITEM_READS: RefCell<Vec<(usize, Outcome)>> = const { RefCell::new(Vec::new()) };
    static TOUCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HANDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static READ_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static READ_NAMES: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// What a render read of the watched objects: some of their properties by
/// name, or all of them (a listing, or a render that may read anything).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reads {
    pub all: bool,
    pub names: BTreeSet<String>,
}

impl Reads {
    pub fn add(&mut self, other: Reads) {
        self.all |= other.all;
        self.names.extend(other.names);
    }

    /// Whether this read the property `name`, or may have.
    pub fn reads(&self, name: &str) -> bool {
        self.all || self.names.contains(name)
    }
}

/// Take what this thread read of the watched objects since the last take,
/// and start again from `to`.
pub fn swap_reads(to: Reads) -> Reads {
    Reads {
        all: READ_ALL.with(|a| a.replace(to.all)),
        names: READ_NAMES.with(|n| std::mem::replace(&mut *n.borrow_mut(), to.names)),
    }
}

/// Watch an object: a read of any of its properties, or a listing of them,
/// is noted on the thread that made it. `id` is [`object_id`] of the
/// object; call [`unwatch`] when done.
pub fn watch(id: usize) {
    WATCHED.note(id, 1, |times| *times += 1);
}

pub fn unwatch(id: usize) {
    WATCHED.drop_unless(id, |times| {
        *times -= 1;
        *times > 0
    });
}

/// Whether this thread read a watched object since the flag was last set,
/// and set it to `to`.
pub fn swap_touched(to: bool) -> bool {
    TOUCHED.with(|t| t.replace(to))
}

/// Whether `o` is a watched object (see [`watch`]).
pub fn is_watched(o: &IndexMap<String, Value>) -> bool {
    WATCHED.get(object_id(o), |_| ()).is_some()
}

/// Note that a request to the site's code holds a watched object, wherever in it: what the code
/// reads of that can't be seen (see [`swap_handed`]). For what writes the request, which meets
/// every value in it.
pub fn note_handed() {
    HANDED.with(|h| h.set(true));
    note_unnamed();
}

/// A copy of `o` to change. Reads of the copy aren't seen, so making it counts as reading all of
/// a watched object.
pub fn copy(o: &IndexMap<String, Value>) -> IndexMap<String, Value> {
    touch(o, None);
    note_item_data(o, None);
    o.clone()
}

/// Whether this thread handed a watched object to a function since the flag was last set, and set
/// it to `to`.
pub fn swap_handed(to: bool) -> bool {
    HANDED.with(|h| h.replace(to))
}

/// Note reads of the watched `collections` that code in Node made and reported: of these names, and
/// (`all`) of every one.
pub fn note_reads(names: impl IntoIterator<Item = String>, all: bool) {
    READ_NAMES.with(|n| {
        let mut n = n.borrow_mut();
        let before = n.len();
        n.extend(names);
        if all || n.len() > before {
            TOUCHED.with(|t| t.set(true));
        }
    });
    if all {
        READ_ALL.with(|a| a.set(true));
    }
}

/// A read of `o`: of the property `key`, or (`None`) of all of them.
fn touch(o: &IndexMap<String, Value>, key: Option<&str>) {
    if is_watched(o) {
        TOUCHED.with(|t| t.set(true));
        match key {
            Some(k) => READ_NAMES.with(|n| {
                n.borrow_mut().insert(k.to_string());
            }),
            None => READ_ALL.with(|a| a.set(true)),
        }
    }
}

/// What made a call that is refused for what it changed ([`SharedWrite`]). In 11ty's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Writer {
    /// Something that runs before any page renders, such as a computed value's text.
    Data,
    /// The render of the page at this place in the build's list.
    Page(usize),
}

impl Writer {
    pub fn page(self) -> Option<usize> {
        match self {
            Writer::Data => None,
            Writer::Page(page) => Some(page),
        }
    }
}

/// A call refused for changing data it didn't make, which 11ty keeps for what renders after it.
#[derive(Clone)]
pub struct SharedWrite {
    pub by: Writer,
    /// The refusal's text.
    pub why: String,
    /// What the function is called (`the filter \`by_date\``), when known.
    pub function: Option<String>,
    /// The collections whose lists the call was handed. It may have changed none of them.
    pub handed: Vec<String>,
    /// The collections whose lists it changed, as far as is known: those are made again after the
    /// computed data.
    pub collections: Vec<String>,
    /// The lists and objects it changed.
    pub values: Vec<Value>,
    /// The times of the dates it changed, as they were.
    pub dates: Vec<f64>,
    /// It changed something else too, and what isn't known.
    pub other: bool,
    /// The site's code may load a data file's module itself, so what it changed of one may show
    /// without being read from a page's data.
    pub required: bool,
    /// It was stopped where 11ty hands it `collections` itself, so what 11ty's goes on to change
    /// may be in any collection.
    pub every_collection: bool,
}

static SHARED_WRITES: std::sync::Mutex<Vec<SharedWrite>> = std::sync::Mutex::new(Vec::new());

pub fn note_shared_write(write: SharedWrite) {
    if let Ok(mut v) = SHARED_WRITES.lock() {
        v.push(write);
    }
}

/// What [`note_shared_write`] noted since [`clear_shared_writes`], in
/// 11ty's order.
pub fn shared_writes() -> Vec<SharedWrite> {
    let mut v = SHARED_WRITES.lock().map(|v| v.clone()).unwrap_or_default();
    v.sort_by_key(|w| w.by);
    v
}

/// What functions read of the data of the page they were called for (`this.ctx`), by the page (as
/// [`Writer::Page`]) and whether a layout's render called them.
static VARS_READ: LazyLock<RwLock<HashMap<(usize, bool), Reads>>> = LazyLock::new(RwLock::default);

/// Note that a function the page being rendered calls read `key` of the page's data, or
/// ([`EVERY_KEY`]) may have read any of it.
pub fn note_vars_read(key: &str) {
    let Some(unit) = crate::functions::unit() else {
        return;
    };
    let Some(page) = unit.page else { return };
    let at = (page, unit.layouts);
    let known = VARS_READ
        .read()
        .is_ok_and(|v| v.get(&at).is_some_and(|r| r.reads(key)));
    if !known && let Ok(mut v) = VARS_READ.write() {
        let reads = v.entry(at).or_default();
        if key == EVERY_KEY {
            reads.all = true;
        } else {
            reads.names.insert(key.to_string());
        }
    }
}

/// For [`note_vars_read`], a read of `this.page.date`: all else that `this.page` has is text, which
/// no call can change.
pub const PAGE_DATE: &str = "\0page.date";

/// What the functions called by the render of the page's content (or, with `layouts`, of its
/// layouts) read of its data.
pub fn vars_read(page: usize, layouts: bool) -> Reads {
    VARS_READ
        .read()
        .ok()
        .and_then(|v| v.get(&(page, layouts)).cloned())
        .unwrap_or_default()
}

/// The renders that ran the site's JavaScript, by page (as [`Writer::Page`]) and whether it was
/// a layout's.
static RAN_JS: LazyLock<RwLock<HashSet<(usize, bool)>>> = LazyLock::new(RwLock::default);

/// Note that the render this thread is in runs the site's JavaScript. What that reads of its own,
/// such as a module it requires, isn't seen.
pub fn note_ran_js() {
    let Some(unit) = crate::functions::unit() else {
        return;
    };
    let Some(page) = unit.page else { return };
    let at = (page, unit.layouts);
    if !RAN_JS.read().is_ok_and(|r| r.contains(&at))
        && let Ok(mut r) = RAN_JS.write()
    {
        r.insert(at);
    }
}

/// Whether the render of the page's content (or, with `layouts`, of its layouts) ran the site's
/// JavaScript (see [`note_ran_js`]).
pub fn ran_js(page: usize, layouts: bool) -> bool {
    RAN_JS.read().is_ok_and(|r| r.contains(&(page, layouts)))
}

/// Forget what [`note_shared_write`] noted: a build starts.
pub fn clear_shared_writes() {
    if let Ok(mut r) = RAN_JS.write() {
        r.clear();
    }
    if let Ok(mut v) = SHARED_WRITES.lock() {
        v.clear();
    }
    if let Ok(mut v) = VARS_READ.write() {
        v.clear();
    }
    if let Ok(mut r) = ITEM_VARS_READ.write() {
        *r = Reads::default();
    }
    if let Ok(mut v) = COLLECTION_LISTS.write() {
        v.clear();
    }
    if let Ok(mut v) = PLAIN_DATA.write() {
        v.clear();
    }
    if let Ok(mut v) = HELD_LISTS.write() {
        v.clear();
    }
    if let Ok(mut l) = ITEM_LOOKS.write() {
        *l = ItemLooks::default();
    }
}

/// What Brrrty's own templates looked at of collection items, and what the site's functions set on
/// them.
#[derive(Default)]
struct ItemLooks {
    /// The names looked for on an item that has no such property.
    missed: HashSet<String>,
    /// The names of an item's properties were listed or counted.
    listed: bool,
    /// The names of the properties that calls set on items, for the call alone.
    written: BTreeSet<String>,
    /// The same of the pages' `page` objects, where what a call sets stays for the page's other calls.
    pages: PageLooks,
    /// What was looked for in items' `data` that isn't there (see [`item_data_missed`]).
    data: Reads,
}

#[derive(Default)]
struct PageLooks {
    missed: HashSet<String>,
    listed: bool,
    written: BTreeSet<String>,
}

static ITEM_LOOKS: LazyLock<RwLock<ItemLooks>> = LazyLock::new(Default::default);

/// Whether `o` is a collection item, as the worker tells one (`isItem`).
fn is_item(o: &IndexMap<String, Value>) -> bool {
    ["inputPath", "url", "page"]
        .iter()
        .all(|k| o.contains_key(*k))
}

/// Whether `o` is a page's `page`, as the worker tells one (`isPageObject`).
pub fn is_page(o: &IndexMap<String, Value>) -> bool {
    ["inputPath", "fileSlug", "filePathStem"]
        .iter()
        .all(|k| o.contains_key(*k))
        && !o.contains_key("page")
}

/// Note that a template looked for `key` on `o`, which has no such property.
fn note_item_miss(o: &IndexMap<String, Value>, key: &str) {
    if is_page(o) {
        if !ITEM_LOOKS
            .read()
            .is_ok_and(|l| l.pages.missed.contains(key))
            && let Ok(mut l) = ITEM_LOOKS.write()
        {
            l.pages.missed.insert(key.to_string());
        }
        return;
    }
    if is_item_data(o) {
        note_data_missed(Some(key));
        return;
    }
    if !is_item(o) {
        return;
    }
    let known = |l: &ItemLooks| l.missed.contains(key);
    if !ITEM_LOOKS.read().is_ok_and(|l| known(&l))
        && let Ok(mut l) = ITEM_LOOKS.write()
    {
        l.missed.insert(key.to_string());
    }
}

/// Note that a template listed or counted the properties of `o`.
fn note_item_listed(o: &IndexMap<String, Value>) {
    if is_page(o)
        && !ITEM_LOOKS.read().is_ok_and(|l| l.pages.listed)
        && let Ok(mut l) = ITEM_LOOKS.write()
    {
        l.pages.listed = true;
    }
    if is_item_data(o) {
        note_data_missed(None);
    }
    if is_item(o)
        && !ITEM_LOOKS.read().is_ok_and(|l| l.listed)
        && let Ok(mut l) = ITEM_LOOKS.write()
    {
        l.listed = true;
    }
}

/// Note that an item's `data` was asked for `key`, which it lacks, or for everything in it (`None`).
fn note_data_missed(key: Option<&str>) {
    let known = |l: &ItemLooks| match key {
        Some(k) => l.data.reads(k),
        None => l.data.all,
    };
    if !ITEM_LOOKS.read().is_ok_and(|l| known(&l))
        && let Ok(mut l) = ITEM_LOOKS.write()
    {
        match key {
            Some(k) => {
                l.data.names.insert(k.to_string());
            }
            None => l.data.all = true,
        }
    }
}

/// Note that the site's code is handed an item's `data`: what it looks for there isn't seen here.
pub fn note_item_data_handed() {
    note_data_missed(None);
}

/// Whether anything in this build looked for `key` in the `data` of an item without one, or may
/// have.
pub fn item_data_missed(key: &str) -> bool {
    ITEM_LOOKS.read().map_or(true, |l| l.data.reads(key))
}

/// Note that a call set the property `key` on a collection item. Later pages see it in 11ty, and
/// don't in Brrrty (see [`item_write_seen`]).
pub fn note_item_write(key: &str) {
    if let Ok(mut l) = ITEM_LOOKS.write() {
        l.written.insert(key.to_string());
    }
}

/// Note that a call set the property `key` on `this.page`. 11ty's templates see it, and Brrrty's
/// don't (see [`item_write_seen`]).
pub fn note_page_write(key: &str) {
    if let Ok(mut l) = ITEM_LOOKS.write() {
        l.pages.written.insert(key.to_string());
    }
}

/// How a template of this build looked at a property that a call set on a collection item or on a
/// page's `page`, if one did: before the call or after it, on that one or another.
pub fn item_write_seen() -> Option<String> {
    let l = ITEM_LOOKS.read().ok()?;
    let pages = &l.pages;
    if let Some(key) = pages.written.iter().find(|k| pages.missed.contains(*k)) {
        return Some(format!("a template reads `page.{key}`"));
    }
    if pages.listed && !pages.written.is_empty() {
        return Some("a template lists the properties of a `page`".to_string());
    }
    if let Some(key) = l.written.iter().find(|k| l.missed.contains(*k)) {
        return Some(format!("a template reads `{key}`"));
    }
    (l.listed && !l.written.is_empty())
        .then(|| "a template lists the properties of an item".to_string())
}

/// The lists the site's code was handed and may have kept. Each is held here, so its address stays
/// its own.
static HELD_LISTS: LazyLock<RwLock<HashMap<usize, Arc<Vec<Value>>>>> =
    LazyLock::new(Default::default);

/// Note that the site's code was handed `list` where it may have kept it.
pub fn note_held_list(list: &Arc<Vec<Value>>) {
    if let Ok(mut v) = HELD_LISTS.write() {
        v.insert(Arc::as_ptr(list) as usize, list.clone());
    }
}

/// Whether the site's code may hold the list at `list` ([`Arc::as_ptr`]).
pub fn is_held_list(list: usize) -> bool {
    // Where that can't be known, it may.
    HELD_LISTS.read().map_or(true, |v| v.contains_key(&list))
}

thread_local! {
    static ITEM_DATA: RefCell<Option<Reads>> = const { RefCell::new(None) };
}

/// Note from now on which lists and objects this thread reads from a collection item's `data`
/// (`false`: stop). An item's data keeps a list in the order it was made in, whatever order the
/// pages' own data has it in. Gives those read since the last call.
pub fn swap_item_data(noted: bool) -> Reads {
    ITEM_DATA
        .with(|d| std::mem::replace(&mut *d.borrow_mut(), noted.then(Reads::default)))
        .unwrap_or_default()
}

/// In place of a key, that all of them may have been read (see [`note_item_key`] and
/// [`note_vars_read`]).
pub const EVERY_KEY: &str = "\0every";

/// Which build [`item_key_read`] is about, 0 for none.
static KEYS_BUILD: AtomicUsize = AtomicUsize::new(0);
static KEYS_READ: RwLock<Option<Reads>> = RwLock::new(None);

thread_local! {
    /// What this thread noted in [`KEYS_READ`], for the build it is of.
    static KEYS_NOTED: RefCell<(usize, Reads)> = RefCell::new((0, Reads::default()));
}

/// Note from now on what anything in the build reads from collection items' `data`, for
/// [`item_key_read`] (`false`: don't). A build starts.
pub fn follow_item_keys(on: bool) {
    static BUILDS: AtomicUsize = AtomicUsize::new(0);
    let mut read = KEYS_READ.write().unwrap_or_else(|e| e.into_inner());
    *read = on.then(Reads::default);
    let mut kept = KEPT_WRITES.write().unwrap_or_else(|e| e.into_inner());
    kept.clear();
    // What was noted of a value that is still there stays true.
    let mut own = OWN.write().unwrap_or_else(|e| e.into_inner());
    *own = if on {
        own.take().or_else(|| Some(ByAddress::default()))
    } else {
        None
    };
    let build = BUILDS.fetch_add(1, Ordering::Relaxed) + 1;
    KEYS_BUILD.store(if on { build } else { 0 }, Ordering::Relaxed);
}

/// The objects 11ty's merge makes for one page (see [`note_own`]); `None` where nothing asks.
static OWN: RwLock<Option<ByAddress<()>>> = RwLock::new(None);

/// Note the objects in `data`, a page's data as it was merged, that are the page's own in 11ty: the
/// plain ones reached through plain ones. A list is passed as it is, so what is in one is the same
/// object on every page, as are `eleventy` and `pkg`, which 11ty freezes.
pub fn note_own(data: &IndexMap<String, Value>) {
    let mut own = OWN.write().unwrap_or_else(|e| e.into_inner());
    let Some(own) = own.as_mut() else { return };
    let shared = ["eleventy", "pkg", "page", "collections"];
    let mut todo: Vec<&Value> = (data.iter())
        .filter(|(k, _)| !shared.contains(&k.as_str()))
        .map(|(_, v)| v)
        .collect();
    while let Some(v) = todo.pop() {
        if let (Value::Object(o), Some(at)) = (v, address(v))
            && own.get(at).is_none()
        {
            own.keep(v, ());
            todo.extend(o.values());
        }
    }
}

/// Whether the object at `at` is one for every page in 11ty, or may be: it isn't one that
/// [`note_own`] was told of. Never where nothing asks for those.
pub fn is_everybodys(at: usize) -> bool {
    let own = OWN.read().unwrap_or_else(|e| e.into_inner());
    own.as_ref().is_some_and(|own| own.get(at).is_none())
}

/// The pages (`page.inputPath`) with a write that [`kept_write_read`] is about.
static KEPT_WRITES: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Note that a tag of `page` wrote to an object of its data that the site's code kept, and read in a
/// call that wasn't given it.
pub fn note_kept_write(page: &str) {
    let mut kept = KEPT_WRITES.write().unwrap_or_else(|e| e.into_inner());
    kept.push(page.to_string());
}

/// Whether that is so of `page`, since [`follow_item_keys`].
pub fn kept_write_read(page: &str) -> bool {
    let kept = KEPT_WRITES.read().unwrap_or_else(|e| e.into_inner());
    kept.iter().any(|p| p == page)
}

/// Whether anything in the build read `key` from a collection item's `data`, at any time since
/// [`follow_item_keys`]: a template, a function, a config collection.
pub fn item_key_read(key: &str) -> bool {
    let read = KEYS_READ.read().unwrap_or_else(|e| e.into_inner());
    read.as_ref().is_none_or(|r| r.reads(key))
}

/// Note a read of `key`, or (`None`) of every key, for [`item_key_read`].
fn note_build_key(key: Option<&str>) {
    let build = KEYS_BUILD.load(Ordering::Relaxed);
    if build == 0 {
        return;
    }
    KEYS_NOTED.with(|n| {
        let mut n = n.borrow_mut();
        if n.0 != build {
            *n = (build, Reads::default());
        }
        let known = match key {
            Some(k) => n.1.names.contains(k),
            None => n.1.all,
        };
        if known {
            return;
        }
        let mut one = Reads::default();
        match key {
            Some(k) => {
                one.names.insert(k.to_string());
            }
            None => one.all = true,
        }
        n.1.add(one.clone());
        let mut read = KEYS_READ.write().unwrap_or_else(|e| e.into_inner());
        if let Some(read) = read.as_mut() {
            read.add(one);
        }
    });
}

/// What functions called by the pages' renders read of collection items' `data`.
static ITEM_VARS_READ: LazyLock<RwLock<Reads>> = LazyLock::new(RwLock::default);

/// Note [`note_item_key`]'s read for [`item_vars_read`], where a page's render made it.
fn note_item_var(key: &str) {
    if crate::functions::unit().is_none_or(|u| u.page.is_none())
        || ITEM_VARS_READ.read().is_ok_and(|r| r.reads(key))
    {
        return;
    }
    if let Ok(mut r) = ITEM_VARS_READ.write() {
        if key == EVERY_KEY {
            r.all = true;
        } else {
            r.names.insert(key.to_string());
        }
    }
}

/// Whether a function that a page's render called read `key` of a collection item's `data`, or may
/// have. Which page it was isn't told: a later one may be answered with what that call gave.
pub fn item_vars_read(key: &str) -> bool {
    ITEM_VARS_READ.read().map_or(true, |r| r.reads(key))
}

/// Note that the site's code read the list or object `key` of a collection item's `data`, for the
/// render on this thread.
pub fn note_item_key(key: &str) {
    note_item_var(key);
    note_build_key(Some(key).filter(|k| *k != EVERY_KEY));
    ITEM_DATA.with(|d| {
        if let Some(d) = d.borrow_mut().as_mut()
            && !d.names.contains(key)
        {
            d.names.insert(key.to_string());
        }
    });
}

/// Whether `o` may be a collection item's `data`: that has a marker for its `collections`.
pub fn is_item_data(o: &IndexMap<String, Value>) -> bool {
    matches!(o.get("collections"), Some(Value::Undefined))
}

/// A read of `key` from `o`, or of all it holds, when `o` may be a collection item's `data`.
fn note_item_data(o: &IndexMap<String, Value>, key: Option<&str>) {
    if KEYS_BUILD.load(Ordering::Relaxed) != 0 && is_item_data(o) {
        note_build_key(key);
    }
    ITEM_DATA.with(|d| {
        let mut d = d.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        if !is_item_data(o) {
            return;
        }
        match key {
            Some(k) if d.names.contains(k) => {}
            Some(k) => {
                d.names.insert(k.to_string());
            }
            None => d.all = true,
        }
    });
}

/// A list a call sorted or reversed in place, when that is all the call did to its arguments.
#[derive(Debug, Clone)]
pub struct Reorder {
    /// The list, in the order the call was given it.
    pub list: Arc<Vec<Value>>,
    pub after: Arc<Vec<Value>>,
    /// What the function is called (`the filter \`by_date\``), when known.
    pub function: Option<String>,
    /// A whole render did it, on lists of its own: what it read before and after is as in 11ty.
    pub by_render: bool,
}

thread_local! {
    static REORDERS: RefCell<Option<Vec<Reorder>>> = const { RefCell::new(None) };
}

/// Note the reorders that calls on this thread make in `to` from now on, or with `None` have
/// those calls refused. Gives what was noted before.
pub fn swap_reorders(to: Option<Vec<Reorder>>) -> Option<Vec<Reorder>> {
    REORDERS.with(|r| std::mem::replace(&mut *r.borrow_mut(), to))
}

/// Whether a call made now may reorder a list (see [`swap_reorders`]).
pub fn follows_reorders() -> bool {
    REORDERS.with(|r| r.borrow().is_some())
}

thread_local! {
    static UNNAMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Note that code in Node was handed all of `collections` and didn't say what it read of them
/// (what it says is noted with [`note_reads`]).
pub fn note_unnamed() {
    UNNAMED.with(|r| r.set(true));
}

/// Whether [`note_unnamed`] was called on this thread since the flag was last set, and set it to
/// `to`.
pub fn swap_unnamed(to: bool) -> bool {
    UNNAMED.with(|r| r.replace(to))
}

/// What a computed function may do with the data of the pages in its collections.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum FollowWrites {
    /// Read it: a write is refused.
    #[default]
    No,
    /// Write onto it. The worker keeps what is written, and says that something was.
    Note,
    /// The same, for the last such call: it sends back what they all wrote.
    Send,
    /// Write onto it, where the order 11ty makes the calls in isn't known: each sends back what it
    /// added itself, and the replay check makes them all at once.
    Add,
}

thread_local! {
    static COMPUTED_PAGE: Cell<Option<usize>> = const { Cell::new(None) };
}

/// The number of the page whose computed functions that read the collections this thread runs from
/// now on, for [`crate::runtime::JsRuntime::starts`]. Gives what it was.
pub fn swap_computed_page(to: Option<usize>) -> Option<usize> {
    COMPUTED_PAGE.with(|p| p.replace(to))
}

/// See [`swap_computed_page`].
pub fn computed_page() -> Option<usize> {
    COMPUTED_PAGE.with(Cell::get)
}

thread_local! {
    static FOLLOW_WRITES: Cell<FollowWrites> = const { Cell::new(FollowWrites::No) };
}

/// What computed functions called on this thread may do from now on. Gives what it was.
pub fn swap_follow_writes(to: FollowWrites) -> FollowWrites {
    FOLLOW_WRITES.with(|f| f.replace(to))
}

/// What a computed function called now may do (see [`swap_follow_writes`]).
pub fn follows_writes() -> FollowWrites {
    FOLLOW_WRITES.with(Cell::get)
}

/// Until when a computed function that reads the collections finds `""` under a key that another
/// page's sets ([`EmptyKeys::at_start`]). 11ty starts every page's first such function at once.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum LateReads {
    /// Not known: a read is refused.
    #[default]
    No,
    /// Until the function first waits: no other page's can be done.
    Start,
    /// As long as it waits for nothing but promises, too. The order check starts all the functions
    /// at once, and says whether the other page's was done by then.
    Steps,
    /// The same for a page's second and later functions. Others may be done before one of these
    /// starts, so each such read needs the order check, which hands over what 11ty has: the build
    /// stands when the function gives the same then.
    Later,
}

impl LateReads {
    /// What the page's next function finds.
    pub fn next(self) -> LateReads {
        match self {
            LateReads::Steps | LateReads::Later => LateReads::Later,
            LateReads::No | LateReads::Start => LateReads::No,
        }
    }
}

thread_local! {
    static OWN_KEYS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The keys of the page's data that no other page has any of, for the computed functions called
/// from now on: one that writes into an object under them is followed. Gives what they were.
pub fn swap_own_keys(to: Vec<String>) -> Vec<String> {
    OWN_KEYS.with(|k| k.replace(to))
}

/// See [`swap_own_keys`].
pub fn own_keys() -> Vec<String> {
    OWN_KEYS.with(|k| k.borrow().clone())
}

thread_local! {
    static LATE_READS: Cell<LateReads> = const { Cell::new(LateReads::No) };
}

/// What the first computed function called from now on finds there. Gives what it was.
pub fn swap_late_reads(to: LateReads) -> LateReads {
    LATE_READS.with(|l| l.replace(to))
}

/// See [`swap_late_reads`].
pub fn late_reads() -> LateReads {
    LATE_READS.with(Cell::get)
}

/// How many reorders are noted since [`swap_reorders`].
pub fn reorders_noted() -> usize {
    REORDERS.with(|r| r.borrow().as_ref().map_or(0, Vec::len))
}

pub fn note_reorder(r: Reorder) {
    REORDERS.with(|v| {
        if let Some(v) = v.borrow_mut().as_mut() {
            v.push(r);
        }
    });
}

/// What the site's plain data files (JSON) hold, by the key of the pages' data each is in: values
/// no code of the site's has.
static PLAIN_DATA: RwLock<Vec<(String, Value)>> = RwLock::new(Vec::new());

pub fn note_plain_data(key: &str, v: &Value) {
    if let Ok(mut d) = PLAIN_DATA.write() {
        d.push((key.to_string(), v.clone()));
    }
}

/// Whether a plain data file gives the pages' data `key`.
pub fn is_plain_key(key: &str) -> bool {
    PLAIN_DATA
        .read()
        .is_ok_and(|d| d.iter().any(|(k, _)| k == key))
}

/// The key of the plain data file that holds `list`, if one does.
pub fn plain_data_key(list: &Arc<Vec<Value>>) -> Option<String> {
    let data = PLAIN_DATA.read().ok()?;
    let holds = |v: &Value| {
        let mut todo = vec![v];
        while let Some(v) = todo.pop() {
            if let Value::Array(l) = v {
                if Arc::ptr_eq(l, list) {
                    return true;
                }
                todo.extend(l.iter());
            } else if let Value::Object(o) = v {
                todo.extend(o.values());
            }
        }
        false
    };
    data.iter().find(|(_, v)| holds(v)).map(|(k, _)| k.clone())
}

/// The collections' lists: pointer, and the collection's name.
static COLLECTION_LISTS: RwLock<Vec<(usize, String)>> = RwLock::new(Vec::new());

/// Register the lists of the `collections` object, so a call handed one
/// is known to work on a collection (see [`collections_of`]).
pub fn set_collection_lists(collections: &IndexMap<String, Value>) {
    if let Ok(mut v) = COLLECTION_LISTS.write() {
        *v = collections
            .iter()
            .filter_map(|(name, c)| {
                if let Value::Array(l) = c {
                    Some((Arc::as_ptr(l) as usize, name.clone()))
                } else {
                    None
                }
            })
            .collect();
        v.sort_unstable();
    }
}

/// Register more lists that the collection `name` may hold, besides those
/// of [`set_collection_lists`].
pub fn add_collection_lists(name: &str, lists: &[Value]) {
    if let Ok(mut v) = COLLECTION_LISTS.write() {
        for list in lists {
            if let Value::Array(l) = list {
                v.push((Arc::as_ptr(l) as usize, name.to_string()));
            }
        }
        v.sort_unstable();
    }
}

/// The names of the collections whose own list `list` is (not a copy).
pub fn collections_of(list: &Arc<Vec<Value>>) -> Vec<String> {
    let at = Arc::as_ptr(list) as usize;
    COLLECTION_LISTS
        .read()
        .map(|v| {
            v.iter()
                .filter(|(p, _)| *p == at)
                .map(|(_, n)| n.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The names of the collections whose own lists are among `values`.
pub fn collections_among(values: &[Value]) -> Vec<String> {
    let lists = values.iter().filter_map(|v| match v {
        Value::Array(l) => Some(collections_of(l)),
        // value-wildcard-ok: a collection is a list.
        _ => None,
    });
    lists.flatten().collect()
}

/// Register an object: reading a property it doesn't have is a trap.
/// `id` is [`object_id`] of the object. Call [`close`] when the build ends.
pub fn open(id: usize) {
    OPEN.note(id, (), |_| ());
}

pub fn close(id: usize) {
    OPEN.drop_unless(id, |_| false);
}

/// Register an object whose names' order isn't known: listing them is a
/// trap, recorded with `why` ("whose order 11ty decides by ..."). `id` is
/// [`object_id`] of the object; call [`ordered`] when the build ends.
pub fn unordered(id: usize, why: impl Into<Arc<str>>) {
    UNORDERED.note(id, (why.into(), false), |_| ());
}

/// Register an object holding only some of the names it stands for, which
/// ones depending on an order that isn't known: listing it, or reading a
/// name it doesn't have, is a trap recorded with `why`. Call [`ordered`]
/// when done.
pub fn partial(id: usize, why: impl Into<Arc<str>>) {
    UNORDERED.note(id, (why.into(), true), |_| ());
}

/// An [`unordered`] or [`partial`] object that doesn't have the names it stands for, so counting
/// them is a trap too. [`ordered`] undoes it.
pub fn uncounted(id: usize) {
    UNCOUNTED.note(id, (), |_| ());
}

pub fn ordered(id: usize) {
    UNCOUNTED.drop_unless(id, |_| false);
    UNORDERED.drop_unless(id, |_| false);
}

/// Why `o`'s names' order isn't known, when it was registered with
/// [`unordered`] or [`partial`].
pub fn unordered_reason(o: &IndexMap<String, Value>) -> Option<Arc<str>> {
    unordered_entry(o).map(|(why, _)| why)
}

fn unordered_entry(o: &IndexMap<String, Value>) -> Option<(Arc<str>, bool)> {
    UNORDERED.get(object_id(o), Clone::clone)
}

/// Why neither a name `o` doesn't have nor a listing of its names can be
/// given, when `o` was registered with [`partial`].
pub fn partial_reason(o: &IndexMap<String, Value>) -> Option<Arc<str>> {
    unordered_entry(o).and_then(|(why, partial)| partial.then_some(why))
}

/// Whether `o` traps a read or a listing ([`open`] or [`unordered`]).
pub fn is_guarded_object(o: &IndexMap<String, Value>) -> bool {
    is_open(o) || unordered_reason(o).is_some()
}

/// Record the trap for a listing of an object whose order isn't known.
fn list_unordered(o: &IndexMap<String, Value>) -> bool {
    match unordered_reason(o) {
        Some(why) => {
            hit(format!("{ORDER_PREFIX}{why}"));
            true
        }
        None => false,
    }
}

/// Register an object as lacking `keys`, whose value Brrrty can't supply:
/// reading one of them, or listing the object's properties, is a trap.
/// `id` is [`object_id`] of the object, which must stay alive until
/// [`release`].
pub fn withhold(id: usize, keys: Arc<[String]>) {
    if keys.is_empty() {
        return;
    }
    if let Ok(mut m) = WITHHELD.write()
        && m.insert(id, keys).is_none()
    {
        WITHHELD_COUNT.fetch_add(1, Ordering::SeqCst);
    }
}

/// Say which keys of an object registered with [`withhold`] hold `""` in 11ty while the config's
/// collection callbacks run, and whether they still do after. A callback reads that; anything later
/// traps, but for a computed function that [`LateReads`] lets read it.
pub fn withhold_empty_until_run(id: usize, empty: EmptyKeys) {
    if empty.keys.is_empty() {
        return;
    }
    if let Ok(mut m) = EMPTY_UNTIL_RUN.write() {
        m.insert(id, empty);
    }
}

/// See [`withhold_empty_until_run`].
#[derive(Clone)]
pub struct EmptyKeys {
    pub keys: Arc<[String]>,
    /// They still hold `""` when the computed functions that read the collections start, until the
    /// page's own are done.
    pub at_start: bool,
}

/// What `o` is registered with in [`withhold_empty_until_run`], if it is.
pub fn empty_until_run_keys(o: &IndexMap<String, Value>) -> Option<EmptyKeys> {
    EMPTY_UNTIL_RUN.read().ok()?.get(&object_id(o)).cloned()
}

pub fn release(id: usize) {
    if let Ok(mut m) = EMPTY_UNTIL_RUN.write() {
        m.remove(&id);
    }
    if let Ok(mut m) = WITHHELD.write()
        && m.remove(&id).is_some()
    {
        WITHHELD_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Register what an object that holds `undefined` under the keys of `links` has there, in place of
/// what was registered before. `id` is [`object_id`] of the object, which must stay alive until
/// [`unlink`].
pub fn link(id: usize, links: Links) {
    if let Ok(mut m) = LINKS.write()
        && m.insert(id, links).is_none()
    {
        LINKS_COUNT.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn unlink(id: usize) {
    // Dropped after the lock is free: it may hold the last of many values.
    let gone = LINKS.write().ok().and_then(|mut m| m.remove(&id));
    if gone.is_some() {
        LINKS_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The objects that stand for earlier ones, by [`object_id`], with the ids of those.
static STANDING: LazyLock<RwLock<PtrMap<Arc<[usize]>>>> = LazyLock::new(RwLock::default);
/// How many times objects were made to stand for others (see [`stood`]).
static STOOD: AtomicUsize = AtomicUsize::new(0);

/// Register that an object is what each of `earlier` is from now on: in 11ty they are one object
/// that changed. All are given by [`object_id`], and must stay alive until [`stand_down`].
pub fn stand_for(id: usize, earlier: Arc<[usize]>) {
    if let Ok(mut m) = STANDING.write() {
        m.insert(id, earlier);
    }
}

pub fn stand_down(id: usize) {
    if let Ok(mut m) = STANDING.write() {
        m.remove(&id);
    }
}

/// The earlier objects that `id` stands for (see [`stand_for`]).
pub fn stands_for(id: usize) -> Option<Arc<[usize]>> {
    if STOOD.load(Ordering::SeqCst) == 0 {
        return None;
    }
    STANDING.read().ok()?.get(&id).cloned()
}

/// What [`stood`] was from then on, and the objects made to stand for others.
type Newly = (usize, Vec<Value>);
/// The objects made to stand for others together, by when.
static NEWLY: LazyLock<RwLock<Vec<Newly>>> = LazyLock::new(|| RwLock::new(Vec::new()));

/// Say that `items` were made to stand for others, all of them, before any more calls are made.
/// Gives the name to take them back by, with [`forget_standing`].
pub fn all_stand(items: Vec<Value>) -> usize {
    let mut newly = NEWLY.write().unwrap_or_else(|e| e.into_inner());
    let at = STOOD.fetch_add(1, Ordering::SeqCst) + 1;
    newly.push((at, items));
    at
}

pub fn forget_standing(at: usize) {
    let gone: Vec<_> = {
        let mut newly = NEWLY.write().unwrap_or_else(|e| e.into_inner());
        newly.extract_if(.., |(n, _)| *n == at).collect()
    };
    drop(gone);
}

/// How many times [`all_stand`] was called: what an object is changes with it, and at no other
/// time.
pub fn stood() -> usize {
    STOOD.load(Ordering::SeqCst)
}

/// The items made to stand for others after `at`, as [`stood`] gave it.
pub fn standing_since(at: usize) -> Vec<Value> {
    let newly = NEWLY.read().unwrap_or_else(|e| e.into_inner());
    let since = newly.iter().filter(|(n, _)| *n > at);
    since.flat_map(|(_, items)| items.iter().cloned()).collect()
}

/// What `o` was registered with by [`link`], if it was.
pub fn links(o: &IndexMap<String, Value>) -> Option<Links> {
    if LINKS_COUNT.load(Ordering::SeqCst) == 0 {
        return None;
    }
    LINKS.read().ok()?.get(&object_id(o)).cloned()
}

/// The value `o` links to under `key`, where it holds `found`.
fn linked(o: &IndexMap<String, Value>, key: &str, found: Option<&Value>) -> Option<Value> {
    if !matches!(found, Some(Value::Undefined)) {
        return None;
    }
    links(o)?.get(key).cloned()
}

/// Whether what `o` has under `key` can hold no list or object: it is text, a number, a boolean, a
/// date or nothing. False when that isn't known. Looking isn't noted as a read.
pub fn is_plain(o: &IndexMap<String, Value>, key: &str) -> bool {
    match o.get(key) {
        Some(
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Date(_),
        ) => true,
        // What stands in for something else, or `undefined` itself.
        Some(Value::Undefined) => {
            !TRAP_KEYS.contains(&key) && links(o).is_none_or(|l| !l.contains_key(key))
        }
        Some(
            Value::Array(_)
            | Value::Object(_)
            | Value::Map(_)
            | Value::Function(_)
            | Value::Url(_)
            | Value::Printable(_)
            | Value::Refused(_),
        ) => false,
        None => !withholds(o, key) && partial_reason(o).is_none() && !is_open(o),
    }
}

/// The keys `o` was registered as lacking with [`withhold`], if it was.
pub fn withheld_keys(o: &IndexMap<String, Value>) -> Option<Arc<[String]>> {
    withheld(o)
}

/// Whether `o` was registered with [`open`].
pub fn is_open_object(o: &IndexMap<String, Value>) -> bool {
    is_open(o)
}

/// The keys `o` was registered as lacking, if it was.
fn withheld(o: &IndexMap<String, Value>) -> Option<Arc<[String]>> {
    if WITHHELD_COUNT.load(Ordering::SeqCst) == 0 {
        return None;
    }
    WITHHELD.read().ok()?.get(&object_id(o)).cloned()
}

fn withholds(o: &IndexMap<String, Value>, key: &str) -> bool {
    withheld(o).is_some_and(|keys| keys.iter().any(|k| k == key))
}

/// Record the trap for a listing of a withholding object. True when it was.
fn list_withheld(o: &IndexMap<String, Value>) -> bool {
    match withheld(o) {
        Some(keys) => {
            hit(format!("{WITHHELD_PREFIX}{}", keys[0]));
            true
        }
        None => false,
    }
}

/// An object's identity while its `Arc` lives.
pub fn object_id(o: &IndexMap<String, Value>) -> usize {
    o as *const IndexMap<String, Value> as usize
}

fn is_open(o: &IndexMap<String, Value>) -> bool {
    OPEN.get(object_id(o), |_| ()).is_some()
}

/// What is noted of lists and objects by address, read once to ask about many of them.
pub struct ByObject {
    standing: Option<RwLockReadGuard<'static, PtrMap<Arc<[usize]>>>>,
    links: Option<RwLockReadGuard<'static, PtrMap<Links>>>,
    withheld: Option<RwLockReadGuard<'static, PtrMap<Arc<[String]>>>>,
    /// The watched, the open and the unordered ones.
    others: PtrMap<()>,
}

impl ByObject {
    /// What is noted now. Nothing can be noted while this is held.
    pub fn read() -> ByObject {
        let others = [WATCHED.ids(), OPEN.ids(), UNORDERED.ids()];
        let others = others.into_iter().flatten().map(|id| (id, ())).collect();
        ByObject {
            standing: STANDING.read().ok().filter(|m| !m.is_empty()),
            links: LINKS.read().ok().filter(|m| !m.is_empty()),
            withheld: WITHHELD.read().ok().filter(|m| !m.is_empty()),
            others,
        }
    }

    /// Whether anything is noted of the list or object at `id`: that it stands for another
    /// ([`stand_for`]), links to items ([`link`]), lacks keys ([`withhold`]), or is watched, open or
    /// unordered.
    pub fn has(&self, id: usize) -> bool {
        self.standing.as_ref().is_some_and(|m| m.contains_key(&id))
            || self.links.as_ref().is_some_and(|m| m.contains_key(&id))
            || self.withheld.as_ref().is_some_and(|m| m.contains_key(&id))
            || self.others.contains_key(&id)
    }
}

/// Record a trap by name, as a read that hit one does.
pub fn record(name: String) {
    hit(name);
}

/// What the renders of one page share while it is tried with several `collections`.
#[derive(Default)]
pub struct Shared {
    /// What the calls of the render that is kept read of the clock and of random numbers, as the
    /// runtime words it: by the kind of call, the function, and which of the render's calls of it
    /// that was.
    draws: HashMap<(&'static str, u64, usize), Box<str>>,
    /// What the render that is kept asked of the site's code that may keep something between
    /// calls, in order. `None` for what can't be answered from here.
    log: Vec<Option<Noted>>,
    /// The calls made in any of the renders to functions known to keep nothing, by a hash of the
    /// function and what it was given.
    seen: HashSet<u64>,
    /// Those of them that the last render was the first to make.
    newly: Vec<u64>,
    /// What parts of the kept render gave and read, for the engine that rendered them, by an address
    /// in its template: see [`part_begins`].
    parts: HashMap<usize, Vec<Part>>,
}

/// A part of the kept render.
#[derive(Clone)]
struct Part {
    /// Where its calls are in [`Shared::log`].
    calls: std::ops::Range<usize>,
    what: Arc<dyn Any + Send + Sync>,
}

/// The most parts kept of one place in a template (a loop in a loop or in an include runs often).
const MOST_PARTS: usize = 16;

/// A call the render that is kept made, and what it gave.
pub struct Noted {
    pub asked: Asked,
    pub answer: Value,
    /// The answer is a `SafeString`'s text.
    pub safe: bool,
}

/// All that a call hands a function.
#[derive(Clone)]
pub struct Asked {
    pub f: FnHandle,
    pub settle: crate::functions::Settle,
    pub safe_args: Vec<usize>,
    /// Whether it keeps its result for another call, and whether it takes one.
    pub linked: (bool, bool),
    pub args: Vec<Value>,
    /// The function's `this`, and a word for what kind that is.
    pub this: (&'static str, Value),
    /// The template's variables it reads, when it was sent them. (When it wasn't, it read none.)
    pub vars: Option<Vec<(String, Value)>>,
}

impl Shared {
    /// The last render was given up and is made again: it counts for nothing, so that how far it
    /// came, which other pages have a part in, doesn't show.
    pub fn forget_last(&mut self) {
        for key in std::mem::take(&mut self.newly) {
            self.seen.remove(&key);
        }
    }
}

impl Asked {
    /// Whether this call hands its function just what the one made, `made`, did.
    fn is(&self, made: &Asked) -> bool {
        let same = |a: &[Value], b: &[Value]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| identical(x, y))
        };
        self.f == made.f
            && self.settle == made.settle
            && self.safe_args == made.safe_args
            && self.linked == made.linked
            && self.this.0 == made.this.0
            && identical(&self.this.1, &made.this.1)
            && same(&self.args, &made.args)
            && match (&made.vars, &self.vars) {
                // It gave its answer without them, so it would again.
                (None, _) => true,
                (Some(_), None) => false,
                (Some(a), Some(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|((k, x), (l, y))| k == l && identical(x, y))
                }
            }
    }
}

/// Whether no function can tell `a` from `b`: the same value, or one made again just as it was.
pub fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            Arc::ptr_eq(x, y)
                || x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| identical(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            Arc::ptr_eq(x, y)
                // What is registered of an object isn't in its values.
                || ![x, y].iter().any(|o| {
                    links(o).is_some() || withheld(o).is_some() || is_guarded_object(o)
                }) && x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|((k, p), (l, q))| k == l && identical(p, q))
        }
        (Value::Map(x), Value::Map(y)) => {
            Arc::ptr_eq(x, y)
                || x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|((k, p), (l, q))| identical(k, l) && identical(p, q))
        }
        // `-0` isn't `0`, and `NaN` is `NaN`.
        (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits(),
        // value-wildcard-ok: any other two values are compared whole
        _ => a == b,
    }
}

/// How a page is rendered while it is tried with several `collections`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trying {
    /// To see what it reads: no other render is compared with this one.
    First,
    /// The one that is kept: it makes all its calls, and the others are compared with it.
    Kept,
    /// Compared, as long as it asks functions that may keep something just what the kept one asked,
    /// in the same order. Until a call differs nothing has reached them that depends on the order,
    /// so they are where they were in the kept render, and would answer the same: none is made.
    /// At the first that differs the render is given up (see [`TryGuard::strayed`]).
    Follows,
    /// Compared: only a call to a function known to keep nothing may be answered from before.
    Compared,
    /// Compared, and makes all its calls.
    CallsAll,
}

/// One of several renders of a page, each with other lists in `collections`
/// (see [`TryGuard`]).
struct Try {
    /// The traps after which the render is thrown away.
    wanted: Arc<BTreeSet<String>>,
    /// Those that were hit.
    met: Vec<String>,
    how: Trying,
    /// The links of the calls that were answered from before ([`crate::functions::Link::keep`]).
    reused: Vec<u64>,
    shared: Arc<Mutex<Shared>>,
    /// How many of the kept render's calls were asked again.
    followed: usize,
    strayed: bool,
    /// How many calls of each function there were.
    calls: HashMap<(&'static str, u64), usize>,
    /// A function was handed the template's variables since [`part_begins`].
    vars_handed: bool,
    /// How many calls it asked for that have to be made each time.
    new_calls: usize,
    /// How many calls it asked of functions known to keep nothing that the page hadn't.
    known_calls: usize,
}

impl Try {
    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

thread_local! {
    static TRY: RefCell<Option<Try>> = const { RefCell::new(None) };
}

/// While it lives, this thread renders a page to see what it reads or gives
/// with one of several `collections`.
pub struct TryGuard(Option<Try>);

impl TryGuard {
    /// `wanted` are the traps whose hit means the render is thrown away and
    /// made again with what it asked for. A render that is compared with
    /// another is handed what that one drew, from `shared`: a random number
    /// that differs says nothing of the order.
    pub fn enter(
        wanted: Arc<BTreeSet<String>>,
        how: Trying,
        shared: Arc<Mutex<Shared>>,
    ) -> TryGuard {
        {
            let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            shared.newly.clear();
            if matches!(how, Trying::First | Trying::Kept) {
                shared.draws.clear();
                shared.log.clear();
                shared.parts.clear();
            }
        }
        let new = Try {
            wanted,
            met: Vec::new(),
            how,
            reused: Vec::new(),
            shared,
            followed: 0,
            strayed: false,
            calls: HashMap::new(),
            vars_handed: false,
            new_calls: 0,
            known_calls: 0,
        };
        TryGuard(TRY.with(|t| t.borrow_mut().replace(new)))
    }

    /// How many calls the render asked for that have to be made each time.
    pub fn new_calls(&self) -> usize {
        TRY.with(|t| t.borrow().as_ref().map_or(0, |t| t.new_calls))
    }

    /// How many calls to functions known to keep nothing the render asked for that its page hadn't
    /// asked before. What other pages asked doesn't change it.
    pub fn known_calls(&self) -> usize {
        TRY.with(|t| t.borrow().as_ref().map_or(0, |t| t.known_calls))
    }

    /// How much the kept render asked of code that may keep something between calls.
    pub fn kept_calls(&self) -> usize {
        TRY.with(|t| t.borrow().as_ref().map_or(0, |t| t.shared().log.len()))
    }

    /// Whether a render that [`Trying::Follows`] asked something else than the kept one, or less.
    pub fn strayed(&self) -> bool {
        TRY.with(|t| {
            t.borrow().as_ref().is_some_and(|t| {
                t.how == Trying::Follows && (t.strayed || t.followed != t.shared().log.len())
            })
        })
    }

    /// The wanted traps hit so far.
    pub fn met(&self) -> Vec<String> {
        TRY.with(|t| t.borrow().as_ref().map_or(Vec::new(), |t| t.met.clone()))
    }
}

impl Drop for TryGuard {
    fn drop(&mut self) {
        TRY.with(|t| *t.borrow_mut() = self.0.take());
    }
}

/// Whether what renders now is sure to be thrown away (see [`TryGuard`]): a
/// function of the site's isn't called with values that are missing only here.
pub fn is_discarded() -> bool {
    TRY.with(|t| t.borrow().as_ref().is_some_and(|t| !t.met.is_empty()))
}

/// How the page that renders now is tried, when it is.
pub fn trying() -> Option<Trying> {
    TRY.with(|t| t.borrow().as_ref().map(|t| t.how))
}

/// Count a call to a function known to keep nothing, `key` being a hash of all it is given.
pub fn count_known(key: u64) {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            let new = t.shared().seen.insert(key);
            if new {
                t.shared().newly.push(key);
                t.known_calls += 1;
            }
        }
    });
}

/// Count something asked of the site's code that has to be done each time.
pub fn count_made() {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            t.new_calls += 1;
        }
    });
}

/// What the kept render was answered to this same call, for a render that follows it. `None` when it
/// asked something else there, or can't be answered: the render is given up.
pub fn follow(asked: &Asked) -> Option<(Value, bool)> {
    TRY.with(|t| {
        let mut t = t.borrow_mut();
        let t = t.as_mut()?;
        let answer = if t.strayed {
            None
        } else {
            let shared = t.shared();
            let made = shared.log.get(t.followed).and_then(Option::as_ref);
            made.filter(|made| asked.is(&made.asked))
                .map(|made| (made.answer.clone(), made.safe))
        };
        match answer {
            Some(_) => t.followed += 1,
            None => t.strayed = true,
        }
        answer
    })
}

/// Note what the kept render asked and was answered: `None` for anything that isn't a call to a
/// function, or whose answer says more than its value.
pub fn note_asked(noted: Option<Noted>) {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            match t.how {
                Trying::Kept => t.shared().log.push(noted),
                Trying::Follows => t.strayed = true,
                Trying::First | Trying::Compared | Trying::CallsAll => {}
            }
        }
    });
}

/// A part of the kept render begins, such as a loop, that an engine can tell all the inputs of.
/// `None` when this isn't the kept render. The renders compared with it needn't run a part whose
/// inputs are what they were: it would write the same ([`kept_parts`]).
pub fn part_begins() -> Option<usize> {
    TRY.with(|t| {
        let mut t = t.borrow_mut();
        let t = t.as_mut().filter(|t| t.how == Trying::Kept)?;
        t.vars_handed = false;
        Some(t.shared().log.len())
    })
}

/// Note that a function is handed all of the template's variables: what it reads of them can't be
/// told here.
pub fn note_vars_handed() {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            t.vars_handed = true;
        }
    });
}

/// Keep `what` a part gave that began at `from` ([`part_begins`]), under the address `at`. Not when
/// it made a call that a render which follows this one couldn't be answered, or one that was handed
/// the template's variables.
pub fn keep_part(at: usize, from: usize, what: Arc<dyn Any + Send + Sync>) {
    TRY.with(|t| {
        if let Some(t) = t
            .borrow()
            .as_ref()
            .filter(|t| t.how == Trying::Kept && !t.vars_handed)
        {
            let mut shared = t.shared();
            let calls = from..shared.log.len();
            if shared.log[calls.clone()].iter().all(Option::is_some) {
                let parts = shared.parts.entry(at).or_default();
                if parts.len() < MOST_PARTS {
                    parts.push(Part { calls, what });
                }
            }
        }
    });
}

/// What the kept render gave for the part at `at`, each time it ran, where the render that runs now
/// may take one instead of running it. With each, what to hand [`take_part`].
pub fn kept_parts(at: usize) -> Vec<(std::ops::Range<usize>, Arc<dyn Any + Send + Sync>)> {
    TRY.with(|t| {
        let t = t.borrow();
        let Some(t) = t.as_ref().filter(|t| t.met.is_empty() && !t.strayed) else {
            return Vec::new();
        };
        let fits = |p: &&Part| match t.how {
            Trying::Follows => p.calls.is_empty() || p.calls.start == t.followed,
            Trying::Compared => p.calls.is_empty(),
            Trying::First | Trying::Kept | Trying::CallsAll => false,
        };
        let shared = t.shared();
        let parts = shared.parts.get(&at).into_iter().flatten().filter(fits);
        parts.map(|p| (p.calls.clone(), p.what.clone())).collect()
    })
}

/// The render that runs now takes a part of the kept one, with the `calls` it made.
pub fn take_part(calls: &std::ops::Range<usize>) {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            t.followed += calls.len();
        }
    });
}

type Drew = HashMap<(&'static str, u64, usize), Box<str>>;

/// What the calls of a page's render read of the clock and of random numbers, for when Brrrty
/// renders the page once more than 11ty does: it is to give the same but for what changed.
#[derive(Default)]
pub struct Draws(Drew);

struct Drawing {
    drew: Drew,
    /// The calls are handed what is in `drew`.
    again: bool,
    calls: HashMap<(&'static str, u64), usize>,
}

thread_local! {
    static DRAWING: RefCell<Option<Drawing>> = const { RefCell::new(None) };
}

/// Note what this thread's calls draw from now on, and with `Some` hand them what is in it.
pub fn start_draws(before: Option<Draws>) {
    let again = before.is_some();
    let drew = before.unwrap_or_default().0;
    DRAWING.with(|d| {
        *d.borrow_mut() = Some(Drawing {
            drew,
            again,
            calls: HashMap::new(),
        });
    });
}

/// What was drawn since [`start_draws`], which ends here.
pub fn finish_draws() -> Draws {
    DRAWING.with(|d| Draws(d.borrow_mut().take().map(|d| d.drew).unwrap_or_default()))
}

/// Which call of `f` of its kind the next one is among those of this render, when it is one of
/// several, and what it is to be handed as its clock and random numbers.
pub fn next_call(op: &'static str, f: u64) -> Option<(usize, Option<Box<str>>)> {
    let tried = TRY.with(|t| {
        let mut t = t.borrow_mut();
        let t = t.as_mut()?;
        let count = t.calls.entry((op, f)).or_default();
        let nth = *count;
        *count += 1;
        let handed = match t.how {
            Trying::First | Trying::Kept => None,
            Trying::Follows | Trying::Compared | Trying::CallsAll => {
                t.shared().draws.get(&(op, f, nth)).cloned()
            }
        };
        Some((nth, handed))
    });
    tried.or_else(|| {
        DRAWING.with(|d| {
            let mut d = d.borrow_mut();
            let d = d.as_mut()?;
            let count = d.calls.entry((op, f)).or_default();
            let nth = *count;
            *count += 1;
            let handed = d.again.then(|| d.drew.get(&(op, f, nth)).cloned());
            Some((nth, handed.flatten()))
        })
    })
}

/// Note what that call read of the clock and of random numbers.
pub fn note_drawn(op: &'static str, f: u64, nth: usize, drew: &str) {
    TRY.with(|t| {
        if let Some(t) = &*t.borrow()
            && matches!(t.how, Trying::First | Trying::Kept)
        {
            t.shared().draws.insert((op, f, nth), drew.into());
        }
    });
    DRAWING.with(|d| {
        if let Some(d) = &mut *d.borrow_mut() {
            d.drew.insert((op, f, nth), drew.into());
        }
    });
}

/// Note that the call that keeps its result under `link` wasn't made.
pub fn note_reused(link: u64) {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut() {
            t.reused.push(link);
        }
    });
}

/// Whether [`note_reused`] was told of `link`: the runtime has no result to
/// hand over under it.
pub fn was_reused(link: u64) -> bool {
    TRY.with(|t| {
        t.borrow()
            .as_ref()
            .is_some_and(|t| t.reused.contains(&link))
    })
}

/// How many item content reads and traps this thread has on record.
pub fn recorded() -> (usize, usize) {
    (
        ITEM_READS.with(|r| r.borrow().len()),
        HITS.with(|h| h.borrow().len()),
    )
}

fn hit(name: String) {
    TRY.with(|t| {
        if let Some(t) = &mut *t.borrow_mut()
            && t.wanted.contains(&name)
        {
            t.met.push(name.clone());
        }
    });
    HITS.with(|h| {
        h.borrow_mut().insert(name);
    });
}

/// Forget traps recorded so far on this thread.
pub fn clear() {
    HITS.with(|h| h.borrow_mut().clear());
}

/// The traps recorded on this thread since the last [`clear`], sorted.
pub fn take() -> Vec<String> {
    HITS.with(|h| std::mem::take(&mut *h.borrow_mut()).into_iter().collect())
}

/// Put back traps that [`take`] took.
pub fn put_back(traps: impl IntoIterator<Item = String>) {
    HITS.with(|h| h.borrow_mut().extend(traps));
}

/// Installs a content source on this thread until it is dropped, and
/// starts a new record of item reads.
pub struct SourceGuard(Option<Arc<dyn ContentSource>>);

/// Use `source` for item content read on this thread while the guard lives.
pub fn install(source: Arc<dyn ContentSource>) -> SourceGuard {
    ITEM_READS.with(|r| r.borrow_mut().clear());
    let previous = SOURCE.with(|s| s.borrow_mut().replace(source));
    SourceGuard(previous)
}

impl Drop for SourceGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        SOURCE.with(|s| *s.borrow_mut() = previous);
    }
}

/// The item content reads on this thread since [`install`]: each item's
/// [`object_id`] and what the read gave, in read order.
pub fn take_item_reads() -> Vec<(usize, Outcome)> {
    ITEM_READS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// Whether an item content read on this thread since [`install`] gave
/// nothing yet. What renders now is then a draft: it is thrown away, and the
/// page renders again once the content is there.
pub fn is_draft() -> bool {
    ITEM_READS.with(|r| {
        r.borrow()
            .iter()
            .any(|(_, o)| matches!(o, Outcome::Pending))
    })
}

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
}

/// While one lives, what renders on this thread is a first try of a page that may depend on the
/// order of the names in `collections`: its refusal for listing them is not what anyone sees, since
/// the page renders again in every order, or once more without this if it is refused after all.
pub struct OrderProbe(bool);

impl OrderProbe {
    pub fn enter() -> Self {
        Self(PROBING.replace(true))
    }
}

impl Drop for OrderProbe {
    fn drop(&mut self) {
        PROBING.set(self.0);
    }
}

/// Whether an [`OrderProbe`] lives on this thread.
pub fn is_order_probe() -> bool {
    PROBING.get()
}

/// Whether a content source is installed on this thread.
pub fn has_source() -> bool {
    SOURCE.with(|s| s.borrow().is_some())
}

/// What the installed source has for the item at `id`, without recording a
/// read.
pub fn peek_content(id: usize) -> Option<Content> {
    SOURCE.with(|s| s.borrow().as_ref().and_then(|src| src.content(id)))
}

static CONTENT_CHANGED: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// Note that the content the item at `id` ([`object_id`]) had is no longer its content: its page
/// renders again, or did.
pub fn note_content_changed(id: usize) {
    if let Ok(mut v) = CONTENT_CHANGED.lock() {
        v.push(id);
    }
}

/// The items noted by [`note_content_changed`], from the `from`th on.
pub fn content_changed_since(from: usize) -> Vec<usize> {
    CONTENT_CHANGED
        .lock()
        .ok()
        .and_then(|v| v.get(from..).map(<[usize]>::to_vec))
        .unwrap_or_default()
}

/// The items whose content the installed source made ready, from the
/// `from`th on (see [`ContentSource::ready_since`]).
pub fn ready_since(from: usize) -> Vec<usize> {
    SOURCE.with(|s| {
        s.borrow()
            .as_ref()
            .map_or_else(Vec::new, |src| src.ready_since(from))
    })
}

fn note_item_read(id: usize, outcome: Outcome, by: Reader) {
    if matches!(outcome, Outcome::Pending) {
        crate::functions::note_missed(by);
    }
    ITEM_READS.with(|r| r.borrow_mut().push((id, outcome)));
}

/// What a render does with the error 11ty throws for content it hasn't rendered, at one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// It goes on to 11ty, which renders the page again later, or stops.
    Passed,
    /// The function of this name gives a value all the same.
    Caught(String),
}

/// Whether 11ty may render the page on this thread before it has the content of an item.
pub type MayLack = Arc<dyn Fn(usize) -> bool + Send + Sync>;

thread_local! {
    static MISSING: RefCell<Vec<(usize, Missing)>> = const { RefCell::new(Vec::new()) };
    static HAD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static MAY_LACK: RefCell<Option<MayLack>> = const { RefCell::new(None) };
    static GONE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static VARIES: Cell<bool> = const { Cell::new(false) };
}

/// Until [`finish_missing`], note what the renders on this thread do without content that 11ty
/// `may_lack`.
pub fn start_missing(may_lack: MayLack) {
    MISSING.with(|m| m.borrow_mut().clear());
    HAD.with(|h| h.borrow_mut().clear());
    MAY_LACK.with(|m| *m.borrow_mut() = Some(may_lack));
}

/// What [`start_missing`] had noted, by item. A page that passes the error on for an item anywhere
/// passes it on.
pub fn finish_missing() -> Vec<(usize, Missing)> {
    MAY_LACK.with(|m| *m.borrow_mut() = None);
    HAD.with(|h| h.borrow_mut().clear());
    MISSING.with(|m| std::mem::take(&mut *m.borrow_mut()))
}

fn note_missing(id: usize, what: Missing) {
    if MAY_LACK.with(|m| m.borrow().is_some()) {
        MISSING.with(|m| m.borrow_mut().push((id, what)));
    }
}

/// What [`without_content`] leaves out is what calls read from here on.
pub fn forget_had() {
    HAD.with(|h| h.borrow_mut().clear());
}

/// What a function did each time it was called without content that it reads
/// ([`without_content`]).
#[derive(Debug, Default)]
pub struct Without {
    passed: usize,
    caught: usize,
    name: String,
    /// It runs other functions, by the template it is given.
    varies: bool,
}

impl Without {
    /// After this many of one kind and none of the other, a function is taken to do the same with
    /// every item. Each of these calls throws, which is slow in Node, and a feed makes one per page.
    const ENOUGH: usize = 8;

    fn known(&self) -> Option<Missing> {
        if self.varies {
            None
        } else if self.caught == 0 && self.passed >= Self::ENOUGH {
            Some(Missing::Passed)
        } else if self.passed == 0 && self.caught >= Self::ENOUGH {
            Some(Missing::Caught(self.name.clone()))
        } else {
            None
        }
    }
}

/// Makes the call that `call` makes once more without the content it just read, where 11ty may lack
/// that: whether the function then gives a value can't be told from its text. Nothing else of it is
/// kept. `of_it`: what the function did before, which may tell without a call.
pub fn without_content(of_it: &std::sync::Mutex<Without>, call: impl FnOnce()) {
    let had = HAD.with(|h| std::mem::take(&mut *h.borrow_mut()));
    if had.is_empty() {
        return;
    }
    let Some(may_lack) = MAY_LACK.with(|m| m.borrow().clone()) else {
        return;
    };
    let mut gone: Vec<usize> = had.into_iter().filter(|&id| may_lack(id)).collect();
    gone.sort_unstable();
    gone.dedup();
    if gone.is_empty() {
        return;
    }
    let of_it = || of_it.lock().unwrap_or_else(|e| e.into_inner());
    let known = of_it().known();
    if let Some(known) = known {
        for id in gone {
            note_missing(id, known.clone());
        }
        return;
    }
    let reads = ITEM_READS.with(|r| r.borrow().clone());
    let hits = HITS.with(|h| h.borrow().clone());
    let noted = MISSING.with(|m| m.borrow().len());
    VARIES.set(false);
    GONE.with(|g| *g.borrow_mut() = gone);
    call();
    GONE.with(|g| g.borrow_mut().clear());
    HAD.with(|h| h.borrow_mut().clear());
    ITEM_READS.with(|r| *r.borrow_mut() = reads);
    HITS.with(|h| *h.borrow_mut() = hits);
    let mut of_it = of_it();
    of_it.varies |= VARIES.replace(false);
    MISSING.with(|m| {
        let m = m.borrow();
        let new = m.get(noted..).unwrap_or_default();
        of_it.passed += usize::from(new.iter().any(|(_, what)| *what == Missing::Passed));
        if let Some(name) = new.iter().find_map(|(_, what)| match what {
            Missing::Caught(name) => Some(name),
            Missing::Passed => None,
        }) {
            of_it.caught += 1;
            of_it.name.clone_from(name);
        }
    });
}

/// What the call just made does follows from the template it was given.
pub fn note_varies() {
    VARIES.set(true);
}

/// The items whose content the call being made is not to get ([`without_content`]).
pub fn gone() -> Vec<usize> {
    GONE.with(|g| g.borrow().clone())
}

/// A function read the content of the item at `id`, in the worker.
/// `filled`: the worker had the content. An item whose content exists but
/// the worker lacks reads as not rendered yet: the page renders again, now
/// that the worker is sent content. `caught`: the function that gave a value without it.
pub fn note_function_read(id: usize, filled: bool, caught: Option<&str>) {
    if filled {
        HAD.with(|h| h.borrow_mut().push(id));
    } else {
        let what = caught.map_or(Missing::Passed, |name| Missing::Caught(name.to_string()));
        note_missing(id, what);
    }
    if GONE.with(|g| !g.borrow().is_empty()) {
        return;
    }
    let Some(content) = peek_content(id) else {
        return;
    };
    let outcome = match content {
        Content::Ready(_) if filled => Outcome::Ready,
        Content::Ready(_) => Outcome::Pending,
        Content::Pending => Outcome::Pending,
        Content::Refused => Outcome::Refused,
    };
    note_item_read(id, outcome, Reader::Function);
}

/// The content of `o`, an item, under `key`, when the installed source
/// knows the item. `None` when there's no source or `o` is not its item.
fn item_content(o: &IndexMap<String, Value>) -> Option<Content> {
    let id = object_id(o);
    let content = SOURCE.with(|s| s.borrow().as_ref().and_then(|src| src.content(id)))?;
    let outcome = match &content {
        Content::Ready(_) => Outcome::Ready,
        Content::Pending => Outcome::Pending,
        Content::Refused => Outcome::Refused,
    };
    note_missing(id, Missing::Passed);
    note_item_read(id, outcome, Reader::Template);
    Some(content)
}

/// A read of `key` from `o`, which has `found` there: the value the read
/// gives. An item's content comes from the installed source; other markers
/// and missing properties of an open object are recorded as traps.
pub fn read(o: &IndexMap<String, Value>, key: &str, found: Option<Value>) -> Option<Value> {
    touch(o, Some(key));
    let link = linked(o, key, found.as_ref());
    if matches!(
        link.as_ref().or(found.as_ref()),
        Some(Value::Array(_) | Value::Object(_))
    ) {
        note_item_data(o, Some(key));
    }
    if link.is_some() {
        return link;
    }
    if found.is_none() {
        note_item_miss(o, key);
    }
    match &found {
        Some(Value::Undefined) if CONTENT_KEYS.contains(&key) => match item_content(o) {
            Some(Content::Ready(v)) => Some(v),
            Some(Content::Pending | Content::Refused) => found,
            None => {
                hit(format!("{ITEM_PREFIX}{key}"));
                found
            }
        },
        Some(Value::Undefined) if key == "template" => match item_member(o, key) {
            Some(t) => Some(t),
            None => {
                hit(format!("{ITEM_PREFIX}{key}"));
                found
            }
        },
        Some(Value::Undefined) if TRAP_KEYS.contains(&key) => {
            hit(format!("{ITEM_PREFIX}{key}"));
            found
        }
        None if o.contains_key(TEMPLATE_GUARD) => {
            hit(format!("{ITEM_PREFIX}template"));
            found
        }
        None if withholds(o, key) => {
            hit(format!("{WITHHELD_PREFIX}{key}"));
            found
        }
        None if partial_reason(o).is_some() => {
            if let Some(why) = partial_reason(o) {
                hit(format!("{ORDER_PREFIX}{why}"));
            }
            found
        }
        None if is_open(o) => {
            hit(format!("{OPEN_PREFIX}{key}"));
            found
        }
        _ => found,
    }
}

/// An item's computed members that a top-level lookup (a sub-evaluation
/// over the item) and a property read both give, in one place: its content
/// under a content key, its `template` object. `None` when there is none to
/// give (no source, content not ready, no `inputPath`).
fn item_member(o: &IndexMap<String, Value>, key: &str) -> Option<Value> {
    if CONTENT_KEYS.contains(&key) {
        match item_content(o) {
            Some(Content::Ready(v)) => Some(v),
            _ => None,
        }
    } else if key == "template" {
        template_object(o)
    } else {
        None
    }
}

/// What an item's `template` gives when read: an object with `parsed`
/// (Node's `path.parse` of the item's `inputPath`) and `fileSlugStr` (the
/// item's `fileSlug`), which traps any other
/// member. `None` when `item` has no `inputPath`.
fn template_object(item: &IndexMap<String, Value>) -> Option<Value> {
    let Some(Value::String(input)) = item.get("inputPath") else {
        return None;
    };
    let input: &str = input;
    let root = if input.starts_with('/') { "/" } else { "" };
    let trimmed = input.trim_end_matches('/');
    let (dir, base) = match trimmed.rfind('/') {
        Some(0) => ("/", &trimmed[1..]),
        Some(n) => (&trimmed[..n], &trimmed[n + 1..]),
        None => ("", trimmed),
    };
    let dir = if dir.is_empty() && !root.is_empty() {
        root
    } else {
        dir
    };
    let ext = match base.rfind('.') {
        Some(n) if n > 0 && base != ".." => &base[n..],
        _ => "",
    };
    let name = &base[..base.len() - ext.len()];
    let mut parsed = IndexMap::new();
    for (k, v) in [
        ("root", root),
        ("dir", dir),
        ("base", base),
        ("ext", ext),
        ("name", name),
    ] {
        parsed.insert(k.to_string(), Value::String(v.into()));
    }
    let mut t = IndexMap::new();
    t.insert("parsed".to_string(), Value::Object(Arc::new(parsed)));
    if let Some(Value::String(slug)) = item.get("fileSlug") {
        t.insert("fileSlugStr".to_string(), Value::String(slug.clone()));
    }
    t.insert(TEMPLATE_GUARD.to_string(), Value::Bool(true));
    Some(Value::Object(Arc::new(t)))
}

/// A top-level read of `key` from `data`, the data of a sub-evaluation
/// (`where: "templateContent"` reads the item as its variables): the item's
/// content when `key` holds it, what its `data` links to, else `found`.
pub fn read_top(data: &Value, key: &str, found: Option<Value>) -> Option<Value> {
    let Value::Object(o) = data else {
        return found;
    };
    if found.is_none() {
        note_item_miss(o, key);
    }
    let link = linked(o, key, found.as_ref());
    if matches!(
        link.as_ref().or(found.as_ref()),
        Some(Value::Array(_) | Value::Object(_))
    ) {
        note_item_data(o, Some(key));
    }
    if link.is_none() && matches!(found, Some(Value::Undefined)) {
        return item_member(o, key).or(found);
    }
    link.or(found)
}

/// The property `key` of `data`, read as [`read_top`] does.
pub fn get_top(data: &Value, key: &str) -> Option<Value> {
    let Value::Object(o) = data else {
        return None;
    };
    read_top(data, key, o.get(key).cloned())
}

/// A top-level lookup of `key` in `item`, the data of a sub-evaluation,
/// that gave `undefined`.
pub fn read_item(item: &Value, key: &str) {
    if let Value::Object(o) = item {
        get(o, key);
    }
}

/// A listing of `o`'s property names (or a count of them), without their
/// values. An item's names are all there, so only an open object, which
/// may have more, is a trap. True when it recorded one.
pub fn keys(o: &IndexMap<String, Value>) -> bool {
    touch(o, None);
    note_item_listed(o);
    if o.contains_key(TEMPLATE_GUARD) {
        hit(format!("{ITEM_PREFIX}template"));
        return true;
    }
    if list_withheld(o) {
        return true;
    }
    if list_unordered(o) {
        return true;
    }
    if is_open(o) {
        hit(format!("{OPEN_PREFIX}*"));
        return true;
    }
    false
}

/// Whether `o` has `key` as an own property (`key in o`). A name an open
/// object doesn't have is a trap: the config may add it.
pub fn has(o: &IndexMap<String, Value>, key: &str) -> bool {
    touch(o, Some(key));
    if o.contains_key(key) {
        return true;
    }
    note_item_miss(o, key);
    if o.contains_key(TEMPLATE_GUARD) {
        hit(format!("{ITEM_PREFIX}template"));
    } else if withholds(o, key) {
        hit(format!("{WITHHELD_PREFIX}{key}"));
    } else if let Some(why) = partial_reason(o) {
        hit(format!("{ORDER_PREFIX}{why}"));
    } else if is_open(o) {
        hit(format!("{OPEN_PREFIX}{key}"));
    }
    false
}

/// A listing of all of `o`'s properties. True when it recorded a trap: the
/// caller's result will be refused, so a walk of the data can stop there.
pub fn entries(o: &IndexMap<String, Value>) -> bool {
    touch(o, None);
    note_item_data(o, None);
    note_item_listed(o);
    let mut trapped = false;
    if o.contains_key(TEMPLATE_GUARD) {
        hit(format!("{ITEM_PREFIX}template"));
        trapped = true;
    }
    let mut item_known = None;
    for key in TRAP_KEYS {
        if matches!(o.get(key), Some(Value::Undefined)) {
            // An item's content can be listed when a source has it; the
            // listing still trips on `template`.
            if CONTENT_KEYS.contains(&key) {
                let known = *item_known.get_or_insert_with(|| {
                    SOURCE.with(|s| {
                        s.borrow()
                            .as_ref()
                            .is_some_and(|src| src.content(object_id(o)).is_some())
                    })
                });
                if known {
                    continue;
                }
            }
            hit(format!("{ITEM_PREFIX}{key}"));
            trapped = true;
        }
    }
    if list_withheld(o) {
        trapped = true;
    }
    if list_unordered(o) {
        trapped = true;
    }
    if is_open(o) {
        hit(format!("{OPEN_PREFIX}*"));
        trapped = true;
    }
    trapped
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(usize, Content);

    impl ContentSource for One {
        fn content(&self, item: usize) -> Option<Content> {
            (item == self.0).then(|| self.1.clone())
        }
    }

    fn item() -> IndexMap<String, Value> {
        let mut o = IndexMap::new();
        o.insert("templateContent".to_string(), Value::Undefined);
        o.insert("content".to_string(), Value::Undefined);
        o.insert("template".to_string(), Value::Undefined);
        o
    }

    #[test]
    fn a_linked_object_reads_as_what_it_links_to_and_may_lead_back_to_itself() {
        let data = Arc::new(IndexMap::from([("next".to_string(), Value::Undefined)]));
        let item = Value::Object(Arc::new(IndexMap::from([(
            "data".to_string(),
            Value::Object(data.clone()),
        )])));
        let id = object_id(&data);
        link(
            id,
            Arc::new(IndexMap::from([("next".to_string(), item.clone())])),
        );
        clear();
        for found in [
            read(&data, "next", data.get("next").cloned()),
            read_top(&Value::Object(data.clone()), "next", Some(Value::Undefined)),
        ] {
            assert!(found.is_some_and(|v| v.strict_equals(&item)));
        }
        assert!(take().is_empty());
        unlink(id);
        assert_eq!(
            read(&data, "next", Some(Value::Undefined)),
            Some(Value::Undefined)
        );
    }

    #[test]
    fn a_watched_object_notes_reads_and_listings() {
        let mut o = IndexMap::new();
        o.insert("post".to_string(), Value::Array(Default::default()));
        let other = IndexMap::new();
        swap_touched(false);
        read(&o, "post", o.get("post").cloned());
        assert!(!swap_touched(false));
        watch(object_id(&o));
        read(&other, "post", None);
        assert!(!swap_touched(false));
        read(&o, "post", o.get("post").cloned());
        assert!(swap_touched(false));
        has(&o, "x");
        assert!(swap_touched(false));
        keys(&o);
        assert!(swap_touched(false));
        entries(&o);
        assert!(swap_touched(false));
        swap_reads(Reads::default());
        assert_eq!(copy(&o), o);
        assert!(swap_reads(Reads::default()).all && swap_touched(false));
        unwatch(object_id(&o));
        read(&o, "post", o.get("post").cloned());
        assert!(!swap_touched(false));
    }

    #[test]
    fn a_withholding_object_traps_its_keys_and_listings() {
        let mut o = IndexMap::new();
        o.insert("title".to_string(), Value::String("t".into()));
        let id = object_id(&o);
        withhold(id, Arc::from(vec!["site".to_string()]));
        clear();
        assert_eq!(
            read(&o, "title", o.get("title").cloned()),
            o.get("title").cloned()
        );
        assert_eq!(read(&o, "other", None), None);
        assert!(take().is_empty());
        assert_eq!(read(&o, "site", None), None);
        assert_eq!(take(), vec!["withheld.site".to_string()]);
        assert!(!has(&o, "site"));
        assert_eq!(take(), vec!["withheld.site".to_string()]);
        assert!(entries(&o));
        assert_eq!(take(), vec!["withheld.site".to_string()]);
        release(id);
        assert_eq!(read(&o, "site", None), None);
        assert!(!entries(&o));
        assert!(take().is_empty());
    }

    #[test]
    fn a_source_answers_content_reads_and_records_them() {
        let o = item();
        let id = object_id(&o);
        let ready = Value::String("<p>x</p>".into());
        {
            let _g = install(Arc::new(One(id, Content::Ready(ready.clone()))));
            clear();
            let got = read(&o, "content", o.get("content").cloned());
            assert_eq!(got, Some(ready.clone()));
            assert_eq!(take_item_reads(), vec![(id, Outcome::Ready)]);
            assert!(take().is_empty());
        }
        // Without a source, the same read is a trap.
        clear();
        let got = read(&o, "templateContent", o.get("templateContent").cloned());
        assert_eq!(got, Some(Value::Undefined));
        assert_eq!(take(), vec!["item.templateContent".to_string()]);
    }

    #[test]
    fn pending_and_refused_reads_give_undefined() {
        let o = item();
        let id = object_id(&o);
        for (content, outcome) in [
            (Content::Pending, Outcome::Pending),
            (Content::Refused, Outcome::Refused),
        ] {
            let _g = install(Arc::new(One(id, content)));
            clear();
            let got = read(&o, "templateContent", Some(Value::Undefined));
            assert_eq!(got, Some(Value::Undefined));
            assert_eq!(take_item_reads(), vec![(id, outcome)]);
            assert!(take().is_empty());
        }
    }

    #[test]
    fn listing_a_known_item_trips_only_on_template() {
        let o = item();
        let id = object_id(&o);
        let _g = install(Arc::new(One(id, Content::Ready(Value::String("x".into())))));
        clear();
        entries(&o);
        assert_eq!(take(), vec!["item.template".to_string()]);
    }
}
