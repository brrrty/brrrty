// What `eleventyNavigation` gave for a collection, so a menu in a layout is made once and not once
// per page: the filter goes over every page of the site each time.
//
// Only for a function that is known to give the same every time: `findNavigationEntries` of a
// published @11ty/eleventy-navigation, told by the hash of the file and recorded as it finishes
// loading. It reads its arguments, JavaScript's own `Object`, `Boolean`, lists and texts, and
// nothing else, and it changes only what it made. And only while what it read is as it was: either the
// collection can't change (one Brrrty keeps, given as a frozen stand-in), or, where the data isn't
// frozen, what a version in `READS_KNOWN` reads of it is looked at again before each call
// (`navigationRead`). In both, the items' navigation data is texts, numbers and the like. The reply
// holds the items' `data` by its id, so it stands as long as the collection does: when the worker
// forgets what Brrrty sent (`dropPersistent`), the next request brings another list.
//
// The order check needs nothing of this: its workers run every call too, and remember as this does.

const NAVIGATION_FILES = new Set([
  "6cc02fb604cc519ba9928571ea5ca4b76df380be3586dcb28d9e388ac72b3f51", // 0.1.0
  "521805521c82aff25ab6357ef11442b986c162f5c5b18d3bf3f0345a29e009d8", // 0.1.1
  "36c8ae31f3b68c4af2ecbaa0f597a40cf9326a4bb206e7a803bde2a20e68c0d9", // 0.1.2
  "d0b1743a1af1510c7e404612207360fa1d4ba90e645c6223130aa9395016621f", // 0.1.3
  "5d530bcc7476e7ecf4d5e929199ed4cd7e9f19b64167132afc97b3238275f500", // 0.1.4, 0.1.5
  "7c1a145cb5c391074304f780290c8a318ffbe45fed6554be5dfaef4fd2f71248", // 0.1.6
  "4b01f4f1f6907272d1571346733ff4c6204f7fed325ecd16d86b6c942c6a6b8d", // 0.2.0
  "e59b50341a9dcc6a2ed0775eed744c24c4f7606ba80c46b1f9e2cbe05cbb09de", // 0.3.0 to 0.3.2
  "9b63fd1fe26521b6f0b6038da50db712009143cd14294c12f56a58f4c836446c", // 0.3.3
  "4dacb822ea93d4b6dad7765fc7bc3a10460752dad9447d1368cb4f961d9a5fb7", // 0.3.4
  "07dc2e70c84215a6df669861b4d1383efa2f224a6f9d4affd06b003c2477aecd", // 0.3.5
  "8292d73fec5f7460ba40ba174b457d9fcceff35865f4fad5919ff131235a5189", // 1.0.0
  "c61df0470ead9676b113d2b4ff3d5585ccbf5e26ae8c0211af80100ffd6c357a", // 1.0.1
  "8ec8be4fe35a0016491f995245f43f6926f54d7c77f9098cb475a0417e8de211", // 1.0.2
  "900940564f7bc276b6c6d7ac83ee4c13ce1b7e9748c6d64fcc476dc510e8a85b", // 1.0.3
  "2a74f023de2d26650b0de1a59d8b1d37b80e75c6efbe4247e0911f9d193526e2", // 1.0.4, 1.0.5
]);

// Those `callNavigation` and `navigationRead` know what they read of an item.
const READS_KNOWN = new Set([
  "2a74f023de2d26650b0de1a59d8b1d37b80e75c6efbe4247e0911f9d193526e2", // 1.0.4, 1.0.5
]);

// The functions such files made, with the hash of the file: only `navigationCompiled` adds one.
const navigationFns = new WeakMap();
// What a published file is run as, with its hash: its text, or that text made strict (see `asStrict`).
const navigationTexts = new Map();
// By the list: what was read of it (`navigationRead`), and the reply for each key, or null for those
// where its items aren't as above.
let navigationReplies = new WeakMap();
let navigationHits = 0;

const sha256 = (text) => nodeCrypto.createHash("sha256").update(text).digest("hex");
const isNavigationFile = (file) => typeof file === "string" && path.basename(file) === "eleventy-navigation.js";

// A file is about to run as `text`, which was `written` on disk.
function navigationText(file, written, text) {
  if (typeof written !== "string" || !isNavigationFile(file)) return;
  const hash = sha256(written);
  if (NAVIGATION_FILES.has(hash)) navigationTexts.set(text, hash);
}

// `m` has just run `text`, and no other code has run since: what it exports is still what the
// text made. Later the site's code can put any function there, so it is never looked up again.
function navigationCompiled(m, file, text) {
  if (!isNavigationFile(file) || !navigationTexts.has(text)) return;
  const fn = ownDescriptor(ownDescriptor(m, "exports")?.value ?? {}, "findNavigationEntries")?.value;
  if (typeof fn === "function") navigationFns.set(fn, navigationTexts.get(text));
}

// What the function uses of JavaScript is JavaScript's own.
const LIST_ITERATOR = Object.getPrototypeOf([][Symbol.iterator]());
const OBJECT_KEYS = Reflect.ownKeys(Object.prototype).length;
const NAVIGATION_USES = ["split", "filter", "includes", "push", "flat", "sort", "map", "valueOf", "toString", Symbol.iterator];
function navigationBuiltIns() {
  return (
    [Object.assign, Object.values, Boolean, LIST_ITERATOR.next].every(isNative) &&
    !NAVIGATION_USES.some(isPatched) &&
    // A key added to every object could be one it reads (`pinned`).
    Reflect.ownKeys(Object.prototype).length === OBJECT_KEYS
  );
}

const isPlainValue = (v) => v === null || (typeof v !== "object" && typeof v !== "function");

// The value of `o`'s own `k`, which must be a value and not a getter; undefined if it has none.
function heldValue(o, k) {
  const d = ownDescriptor(o, k);
  if (d !== undefined && !("value" in d)) throw new Error("a getter");
  return d && d.value;
}

function navigationHeldStill(list) {
  try {
    return list.every((item) => {
      if (!isPlainObject11ty(item) || !isItem(item)) return false;
      const data = heldValue(item, "data");
      if (isPlainValue(data)) return true;
      if (!isPlainObject11ty(data)) return false;
      const nav = heldValue(data, "eleventyNavigation");
      if (!nav) return true;
      if (!isPlainObject11ty(nav) || !Object.keys(nav).every((k) => isPlainValue(heldValue(nav, k)))) return false;
      // The result refers to `data`, by the id Brrrty gave it.
      const page = heldValue(data, "page");
      return idOf.has(data) && isPlainObject11ty(page) && isPlainValue(heldValue(page, "url"));
    });
  } catch {
    return false;
  }
}

// All that a version in `READS_KNOWN` reads of `list`, as one flat list, or null where it can't be told
// without running the site's code. It looks past the wrappers, whose every read costs more.
function navigationRead(list) {
  const out = [idOf, list.length];
  try {
    for (const item of list) {
      if (utilTypes.isProxy(item) || !isPlainObject11ty(item) || !isItem(item)) return null;
      const data = heldValue(item, "data");
      // The result refers to `data`, by the id Brrrty gave it.
      if (utilTypes.isProxy(data) || !isPlainObject11ty(data) || !idOf.has(data)) return null;
      const nav = heldValue(data, "eleventyNavigation");
      out.push(data, nav);
      if (!nav) continue;
      if (utilTypes.isProxy(nav) || !isPlainObject11ty(nav)) return null;
      const keys = Reflect.ownKeys(nav);
      const page = heldValue(data, "page");
      if (utilTypes.isProxy(page) || !isPlainObject11ty(page)) return null;
      const url = heldValue(page, "url");
      out.push(url, keys.length);
      if (!isPlainValue(url)) return null;
      for (const k of keys) {
        const v = heldValue(nav, k);
        if (typeof k !== "string" || !isPlainValue(v)) return null;
        out.push(k, v);
      }
    }
  } catch {
    return null;
  }
  return out;
}

// The replies for the collection this call is given and the key among them, or null where the
// call must be made.
function navigationReply(fn, args) {
  if (S().liveRoot !== null || !navigationFns.has(fn)) return null;
  const [list, key] = args;
  if (args.length > 2 || (key !== undefined && typeof key !== "string")) return null;
  if (!Array.isArray(list) || !idOf.has(list) || !navigationBuiltIns()) return null;
  // No key and an empty one are the same to it.
  const menu = (replies) => replies && { replies, key: key ?? "" };
  let known = navigationReplies.get(list);
  if (plainReads) {
    if (known === undefined) {
      known = { read: null, replies: plainStandIn(watch(list)) && navigationHeldStill(list) ? new Map() : null };
      navigationReplies.set(list, known);
    }
    return menu(known.replies);
  }
  // Where tags may write to a page's data, more is noted of a read than `itemKeys`.
  if (writesFollowed || S().itemKeys.size > 0 || !READS_KNOWN.has(navigationFns.get(fn))) return null;
  const read = navigationRead(list);
  if (read === null) return null;
  if (known === undefined || !sameList(known.read, read)) {
    known = { read, replies: new Map() };
    navigationReplies.set(list, known);
  }
  return menu(known.replies);
}

// What `navigationReply` gives for `text`, the reply to the call that has just been made. Brrrty is told
// what a call read of the items' data, which one answered from memory has read as well.
const navigationMade = (text) => ({ text, itemKeys: [...S().itemKeys] });
function navigationAgain({ text, itemKeys }) {
  navigationHits++;
  for (const k of itemKeys) S().itemKeys.add(k);
  return { okText: text };
}

// An item as `callNavigation` hands it over: `data` is read from it once, and so are the two keys
// of that the function reads.
class NavigationItem {
  #item;
  #data;
  #read = false;
  constructor(item) {
    this.#item = item;
  }
  get data() {
    if (!this.#read) {
      const data = this.#item.data;
      this.#data = isObject(data) && typeof data !== "function" ? new NavigationData(data) : data;
      this.#read = true;
    }
    return this.#data;
  }
}

class NavigationData {
  #data;
  #nav;
  #read = false;
  constructor(data) {
    this.#data = data;
  }
  get eleventyNavigation() {
    if (!this.#read) {
      const nav = this.#data.eleventyNavigation;
      // (Without a prototype, so that a key named `__proto__` is one like the others.)
      this.#nav = isObject(nav) && isPlainObject11ty(unwrapProxy(nav)) ? Object.assign(Object.create(null), nav) : nav;
      this.#read = true;
    }
    return this.#nav;
  }
  get page() {
    return this.#data.page;
  }
  static of(v) {
    return isObject(v) && #data in v ? v.#data : undefined;
  }
}

// `fn.apply(self, args)`. The function goes over the whole list again for each page in it, and each
// read of the site's data is watched, which made a menu of some hundred pages take a tenth of a
// second. So a published one is handed stand-ins that read each item once. The menu refers to the
// items' `data`, which is put back in it.
function callNavigation(fn, self, args) {
  const list = args[0];
  if (!READS_KNOWN.has(navigationFns.get(fn)) || !Array.isArray(list) || !navigationBuiltIns()) return fn.apply(self, args);
  const items = [];
  for (const item of list) items.push(isObject(item) ? new NavigationItem(item) : item);
  const putBack = (entries) => {
    for (const entry of entries) {
      const data = NavigationData.of(entry.data);
      if (data !== undefined) entry.data = data;
      // (Of an entry without a key, `children` is whatever the page has there.)
      if (entry.key) putBack(entry.children);
    }
    return entries;
  };
  return putBack(fn.apply(self, [items, ...args.slice(1)]));
}
