// Brrrty's JavaScript data worker: the value encoding.
//
// Every value either crosses exactly or is refused with what it is. Wire forms:
//   plain object   {"$o": [[key, value], ...]}  (Object.keys order)
//   undefined      {"$u": 1}
//   array hole     {"$hole": 1}
//   -0, NaN, +-Inf {"$n": "-0" | "NaN" | "Infinity" | "-Infinity"}
//   Date           {"$d": <ms since 1970>}
//   Invalid Date   {"$D": 1}
//   Map            {"$m": [[key, value], ...]}  (insertion order)
//   function       {"$f": <handle>}  (plus "$c": 0 when it has its own valueOf, toString or Symbol.toPrimitive: callable, but a conversion of it refuses)
//   SafeString     {"$s": "<text>"}  (a Nunjucks filter's result only, never inside a value)
//   Buffer         {"$b": <the page's text>}  (a template render's reply only: the render resolved to a Buffer)
//   URL            {"$url": "<href>"}  (a Nunjucks or Liquid filter's result only: printed as its text, any other use refused)
//   class instance {"$f": <handle>, "$p": "<text>"}  (an instance of a class of the site's own with a `toString()`: printed as its text, any other use in a template refused; it is a handle like a function's, and handed to a function as `{"$f": <handle>}` it is the object itself)
//   seen again     {"$i": <n>}  (the n-th list, object, Map or class instance finished so far, counting from 0:
//                   the same value, so it keeps its identity)
//   site instance  {"$x": "<what it is>", "$own": [[key, value], ...], "$in": [name, ...]}  (in a Nunjucks filter's result: an instance of a class of the site's own with no `toString()`: a template reads its own properties, and the inherited names are refused)
//   sent apart     {"$P": <n>}  (in a computed function's result: a value of its own, whose encoding the
//                   worker sent before under that number, in a frame of its own)
//   named list     {"$x": "<what it is>", "$list": [item, ...], "$own": [[key, value], ...], "$in": [name, ...]}  (in a collection's result: an array with other properties; `$in` is what arrays inherit)
//   refused        {"$x": "<what it is>"}
//   stand-in       {"$x": "<what it is>", "$w": <0, or 1 for an object, 2 for an array>}  (a part of the data Brrrty has as one that can't cross, handed back: that part again, refused where it is read)
//   plain data     {"$j": <the value as JSON>}  (a data file's whole value only: see `plainText`)
//   the same, with  {"$J": <JSON with {"$i": n} and {"$u": 1} in it>}  (as above)
//   shared parts
//   kept Buffer    {"$x": "<what it is>", "$k": <handle>}  (in a JavaScript template's own `data`: refused in Brrrty, and handed back to JavaScript as {"$f": <handle>}, the Buffer itself)
// Strings, booleans, null, finite numbers and arrays are themselves.
//
// This file is concatenated ahead of the worker's main module, so it has no
// exports of its own.

import { types as utilTypes } from "node:util";

// Reflection as JavaScript has it, kept from before the worker's main
// module wraps these functions for the site's code (see "Freezing" there).
const ownDescriptor = Object.getOwnPropertyDescriptor;
const ownDescriptors = Object.getOwnPropertyDescriptors;
const ownNames = Object.getOwnPropertyNames;
const ownSymbols = Object.getOwnPropertySymbols;
// The worker's own code keeps the `Error` it started with: the site's
// code may put something else in the global one's place, or delete it.
// eslint-disable-next-line no-shadow-restricted-names, no-redeclare
const Error = globalThis.Error;
// JavaScript's own, whatever the site puts in its place: the replies to Brrrty are written with it.
const JSON = Object.freeze({ parse: globalThis.JSON.parse, stringify: globalThis.JSON.stringify });
const globalJson = globalThis.JSON;
const errorToString = Error.prototype.toString;
const reflectOwnDescriptor = Reflect.getOwnPropertyDescriptor;
const objectIsFrozen = Object.isFrozen;
const objectFreeze = Object.freeze;
const defineProperty = Object.defineProperty;
// The objects the worker froze itself, to see what a call changes: to the
// site's code and to 11ty's rules they are as they were.
const frozenByUs = new WeakSet();

// How many objects and arrays deep a value may nest. Brrrty's templates and
// filters walk values recursively, so a deeper one is refused, never a crash.
const MAX_DEPTH = 1000;

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;

// `String.prototype.isWellFormed` where Node has it (20 and later).
const wellFormed =
  typeof String.prototype.isWellFormed === "function"
    ? (s) => s.isWellFormed()
    : (s) => !LONE_SURROGATE.test(s);

const LONE_SURROGATES = new RegExp(LONE_SURROGATE.source, "g");

// `s` with each lone surrogate replaced by U+FFFD, so it can cross as
// JSON text Brrrty reads.
function toWellFormed(s) {
  return typeof s.toWellFormed === "function" ? s.toWellFormed() : s.replace(LONE_SURROGATES, "\uFFFD");
}

function article(word) {
  // "a Uint8Array", "a URL", "an Uncommon".
  const vowel = /^[AEIOaeio]/.test(word) || (/^[Uu]/.test(word) && !/^U(int|RL|rl|ni|s)/.test(word));
  return vowel ? "an" : "a";
}

// "a Map object", "a Foo object", "an object with a null-less prototype".
function describeObject(value) {
  let name;
  try {
    const proto = Object.getPrototypeOf(value);
    const ctor = proto && Object.prototype.hasOwnProperty.call(proto, "constructor") ? proto.constructor : undefined;
    name = typeof ctor === "function" && ctor.name ? ctor.name : undefined;
  } catch {
    name = undefined;
  }
  if (!name) {
    return Array.isArray(value) ? "an array that isn't a plain array" : "an object that isn't a plain object";
  }
  // (`Array.isArray` sees an instance of a class that extends Array as one.)
  if (Array.isArray(value)) return `an array of the class ${name}`;
  return `${article(name)} ${name} object`;
}

// Symbols that change how JavaScript reads an object: printing it, listing
// it, iterating it.
const WELL_KNOWN = new Set(
  Object.getOwnPropertyNames(Symbol)
    .map((name) => Symbol[name])
    .filter((v) => typeof v === "symbol"),
);

// What a template could see on `v` that its enumerable string keys don't
// carry: own non-enumerable string keys (other than an array's indexes and
// `length`) and own well-known symbols. 11ty hands some objects to
// templates as they are, where these stay readable.
// The functions a Map made from Brrrty's entries has of its own (the worker fills it), which are
// no property of the site's.
const sealedMethods = new Set();

function unseen(v, isArray) {
  const symbols = Object.getOwnPropertySymbols(v);
  const names = Object.getOwnPropertyNames(v);
  // The common case, quickly: every string key enumerable (an array's
  // `length` aside) and no symbols.
  if (!symbols.length && names.length === Object.keys(v).length + (isArray ? 1 : 0)) return [];
  const hidden = names.filter((k) => {
    if (isArray && (k === "length" || (String(k >>> 0) === k && (k >>> 0) !== 4294967295))) return false;
    const d = ownDescriptor(v, k);
    return d && !d.enumerable && !sealedMethods.has(d.value ?? d.get);
  });
  const known = symbols.filter((s) => WELL_KNOWN.has(s) && !sealedMethods.has(ownDescriptor(v, s).value)).map((s) => s.description);
  return [...hidden, ...known];
}

// Every name an array inherits.
let arrayNames = null;
function inheritedByArrays() {
  arrayNames ??= [...ownNames(Array.prototype).filter((k) => k !== "length"), ...ownNames(Object.prototype)];
  return arrayNames;
}

function convertsItsOwnWay(f) {
  try {
    return Symbol.toPrimitive in f || f.valueOf !== Object.prototype.valueOf || f.toString !== Function.prototype.toString;
  } catch {
    return true;
  }
}

// Whether every prototype of `v` below `Object.prototype` is a class written in JavaScript: a
// subclass of a built-in (a `String`, an `Array`, an `Error`) keeps its parts and its writing
// rules (a SafeString stays unescaped), which don't cross.
function isSiteInstance(v) {
  let proto = Object.getPrototypeOf(v);
  if (!proto || proto === Object.prototype) return false;
  for (; proto && proto !== Object.prototype; proto = Object.getPrototypeOf(proto)) {
    const ctor = ownDescriptor(proto, "constructor");
    if (!ctor || typeof ctor.value !== "function" || Function.prototype.toString.call(ctor.value).includes("[native code]")) return false;
  }
  return proto === Object.prototype;
}

// The names an instance of a site's class inherits, when a template can read its own
// properties exactly: they are all plain enumerable values, and neither it nor its classes
// change how JavaScript reads it (a well-known symbol). Undefined for any other object.
function inheritedNames(v) {
  try {
    if (!isSiteInstance(v) || unseen(v, false).length) return undefined;
    if (Object.keys(v).some((k) => !wellFormed(k) || ownDescriptor(v, k).get || ownDescriptor(v, k).set)) return undefined;
    const names = new Set();
    for (let proto = Object.getPrototypeOf(v); proto; proto = Object.getPrototypeOf(proto)) {
      if (proto !== Object.prototype && Object.getOwnPropertySymbols(proto).some((s) => WELL_KNOWN.has(s))) return undefined;
      for (const name of Object.getOwnPropertyNames(proto)) names.add(toWellFormed(name));
    }
    return [...names];
  } catch {
    return undefined;
  }
}

// The text `String(v)` gives for an instance of a class the site (or a package) wrote, whose
// `toString` is JavaScript code (not a built-in's), or undefined for any other object. A template
// can print it as 11ty does; every other use of it is refused, as its parts don't cross. An
// `Error` too, whose built-in `toString` gives its name and message.
function classInstanceText(v) {
  try {
    const error = utilTypes.isNativeError(v);
    if (!error && !isSiteInstance(v)) return undefined;
    const fn = v.toString;
    if (typeof fn !== "function" || fn === Object.prototype.toString) return undefined;
    if (!(error && fn === errorToString) && Function.prototype.toString.call(fn).includes("[native code]")) return undefined;
    // Each engine prints it its own way (LiquidJS with `String(v)`, which runs `Symbol.toPrimitive`
    // first; Nunjucks with `toString()` on every print): refuse unless all of them agree.
    const text = fn.call(v);
    if (typeof text !== "string" || !wellFormed(text)) return undefined;
    if (String(v) !== text || v.toString() !== text) return undefined;
    return text;
  } catch {
    return undefined;
  }
}

function pathText(path) {
  return toWellFormed(pathTextRaw(path));
}

// How a path names the value at a Map key: `.get("o")` for a string or an
// integer, `.get(<key 0>)` (the entry's position) for any other key.
function entryText(k, i) {
  if (typeof k === "string") return `.get(${JSON.stringify(k)})`;
  if (Number.isSafeInteger(k) && !Object.is(k, -0) && Math.abs(k) < 1e15) return `.get(${k})`;
  return `.get(<key ${i}>)`;
}

function pathTextRaw(path) {
  let out = "data";
  for (const part of path) {
    out += typeof part === "object" ? part.entry : typeof part === "number" ? `[${part}]` : /^[A-Za-z_$][\w$]*$/.test(part) ? `.${part}` : `[${JSON.stringify(part)}]`;
  }
  return out;
}

// What stands behind a value the worker wrapped to watch a call's writes;
// the worker sets it.
let unwrapHook = (v) => v;
// The prototypes of a plain `Date`: one of the worker's own may stand in for it (see `sentDate`).
const datePrototypes = new Set([Date.prototype]);

// The id Brrrty gave a list or object it defined for the worker, or -1:
// such a value crosses back as its id, not its contents (a collection
// item holds all the data of its page, and a function may return them
// all); the worker sets it.
let refHook = () => -1;
// Told of each plain object the site froze.
let frozenHook = () => {};

// The lists and objects the worker forgot when a call changed data (see `dropPersistent`):
// one a function kept and returns later is no longer the object Brrrty holds.
const forgotten = new WeakSet();

// The getters `trapKey` made, and the keys a trap of Brrrty's own may
// stand for: a value that holds one crosses with that key `undefined`,
// which Brrrty traps when a template reads it, as in a page of its own.
const trapGetters = new WeakSet();
// The values `trapOnUse` put under such a key: a copy of the object holds the value itself.
const useTraps = new WeakSet();
// The lists with an element that is a trap.
const trappedLists = new WeakSet();
// Of those two, the ones for a part of the data that can't cross: how that part crosses back.
const withheldParts = new WeakMap();
// Whether `v` is what a function is handed for such a part, which nothing may look inside.
let anyStandIn = false;
const isStandIn = (v) => anyStandIn && v !== null && typeof v === "object" && withheldParts.has(unwrapHook(v));
const withheldPart = (held) => ({ ...withheldParts.get(held) });
// `what` it is, and the kind of object that stands for it: none for a key that refuses to be read.
const withhold = (held, what, kind) => withheldParts.set(held, { $x: what, $w: kind });
// The keys the site's own data had a getter under, wherever: what comes back from Brrrty has the
// value it gave, and no longer shows that reading it ran code.
const getterKeys = new Set();

// While the results of collections are sent (`sending` in config.mjs): given an object and what
// one read of a getter of it gave, why a template that reads it only once would show something
// else, or null.
let readOnceProbe = null;
// The keys it had a function under, and whether it had one, or an object of a class, elsewhere.
// Those inside an `eleventyComputed` count as that one key, the only way to them; the objects in
// there are noted, since one the data holds elsewhere too is reached another way.
const codeKeys = new Set();
let looseCode = false;
const computedObjects = new WeakSet();
const TRAP_KEYS = new Set(["templateContent", "content", "template", "collections", "rawInput"]);

// Every list and object any encoding has covered: Brrrty holds a copy of each, and the
// worker's own code may hold the original (data a config added, a collection, a result), so
// none is any call's own to change.
//
// A mark on the object itself, that no code but this class can see: a private field, which copies
// don't have either. Large values are covered again on every page, and an entry in a `WeakSet` for
// each object in them costs several times as much, most of it in the garbage collector.
class Given {
  constructor(o) {
    return o;
  }
}
const RETURNED = 1;
const CROSSED = 2;
class SentMark extends Given {
  // All three in one field, as adding each costs about the same: 1 where it is part of what a
  // computed function returned (see `returnsWritten`), 2 where it crossed other than in a data
  // file's value (see `hasCrossed`), and 4 times the comparison that last met it (see `metBefore`).
  #is = 0;
  // Those that can't have the mark, where JavaScript doesn't add private fields to a frozen object.
  static #others = new WeakMap();
  static #othersReturned = new WeakSet();
  static #othersCrossed = new WeakSet();
  // While a global or directory data file's value is encoded (not a template's own data).
  static asData = false;

  static add(o) {
    if (!(#is in o)) {
      try {
        new SentMark(o);
      } catch {
        if (!SentMark.#others.has(o)) SentMark.#others.set(o, 0);
        if (!SentMark.asData) SentMark.#othersCrossed.add(o);
        return;
      }
    }
    if (!SentMark.asData) o.#is |= CROSSED;
  }

  // Whether `o` crossed in anything but a global or directory data file's value: from a function,
  // or in a template's own data. There a page can have the object itself and not 11ty's copy.
  static hasCrossed(o) {
    return #is in o ? (o.#is & CROSSED) !== 0 : SentMark.#othersCrossed.has(o);
  }

  static has(o) {
    return o !== null && typeof o === "object" && (#is in o || SentMark.#others.has(o));
  }

  // Whether the comparison `turn` met `o`, one of these, before; from now on it has.
  static metBefore(o, turn) {
    if (#is in o) {
      const is = o.#is;
      if (Math.floor(is / 4) === turn) return true;
      o.#is = turn * 4 + (is % 4);
      return false;
    }
    if (SentMark.#others.get(o) === turn) return true;
    SentMark.#others.set(o, turn);
    return false;
  }

  // The same for the lists and objects computed functions returned, whether they were sent or not.
  static addReturned(o) {
    if (#is in o) o.#is |= RETURNED;
    else SentMark.#othersReturned.add(o);
  }

  static hasReturned(o) {
    return (#is in o && (o.#is & RETURNED) !== 0) || SentMark.#othersReturned.has(o);
  }
}
const sentObjects = SentMark;
let comparisons = 0;

// Each list and object that crossed as one 11ty's pages hold themselves and not a copy of, while
// something may still change them before the pages render (`eleventy.contentMap` handlers, see
// `watchesGiven`); null otherwise. Those a data file gave aren't here: `loadedRoots` has them.
let heldByPages = null;

// The lists only filters of an expression (`a | f | g`) gave, each as a whole result, to a number
// of its own: the site's code may keep one, and Brrrty's copies of it are where Brrrty knows. One
// that crosses any other way (in data, in a collection, inside another value) isn't one any more.
const lentLists = new WeakMap();
// Those that aren't any more: a page may still have a copy of one from before.
const crossedLists = new WeakMap();
// Whether the value being encoded is such a result.
let lending = false;

// Whether a page can read inside `v` once it has crossed: a plain object, a list or a Map (a
// Date holds only its time). Any other object crosses as refused, or as its text.
function crossesOpen(v) {
  if (utilTypes.isProxy(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null || datePrototypes.has(proto) || proto === Map.prototype || (proto === Array.prototype && Array.isArray(v));
}

// The functions and class instances of the data roots recorded only by their surface (see
// `recordSurface` in the main module), with why they are refused. No change behind one can be
// seen, so none crosses, by whatever path an encoding reaches it.
const uncheckable = new WeakMap();

// Set when an encoding read a getter or met a Proxy: the value may read
// differently next time.
let encodedLive = false;

// The large values computed functions gave, with what each was encoded as (`wire`, `text`), and the
// number it was sent apart under once another value held it (`id`). Pages it is the same on share one.
const givenValues = new WeakMap();
let nextPiece = 0;

// Whether the text of an encoded value means the same in any reply: it refers to no other part of
// it, and nothing in it is a function or refused.
function standsAlone(text) {
  return !/\{"\$(?:i|f|x|P)":/.test(text);
}

// What `plainText` met in a value, for finding out later whether any of it changed: each list and
// object with its prototype, its keys (null for a list, which has its indexes) and its values.
class FlatRecord {
  parts = [];
  protos = [];
  keys = [];
  values = [];
  // Whether every property is as an assignment makes it. Otherwise this says too little.
  ordinary = true;

  add(part, proto, keys, values) {
    this.parts.push(part);
    this.protos.push(proto);
    this.keys.push(keys);
    this.values.push(values);
  }

  // Whether all of it is as it was. The parts are those the value leads to for as long as each of
  // them holds the same values, so nothing has to be followed.
  holds() {
    for (let n = 0; n < this.parts.length; n++) {
      const part = this.parts[n];
      const keys = this.keys[n];
      const values = this.values[n];
      if (Object.getPrototypeOf(part) !== this.protos[n] || ownSymbols(part).length !== 0) return false;
      const names = ownNames(part);
      if (keys === null) {
        // Its indexes, and `length`.
        if (part.length !== values.length || names.length !== values.length + 1 || !ownDescriptor(part, "length").writable) return false;
      } else if (names.length !== keys.length) {
        return false;
      }
      for (let i = 0; i < values.length; i++) {
        if (keys !== null && names[i] !== keys[i]) return false;
        const d = ownDescriptor(part, keys === null ? i : keys[i]);
        if (d === undefined || d.value !== values[i] || !isOrdinary(d)) return false;
      }
    }
    return true;
  }

  // What `completeRecord` asks of an object, as it was then.
  reader() {
    const at = new Map(this.parts.map((part, n) => [part, n]));
    return {
      proto: (x) => this.protos[at.get(x)],
      // Each key with its descriptor.
      properties: (x) => {
        const [keys, values] = [this.keys[at.get(x)], this.values[at.get(x)]];
        const all = new Map(values.map((value, i) => [keys === null ? String(i) : keys[i], { value, writable: true, enumerable: true, configurable: true }]));
        if (keys === null) all.set("length", { value: values.length, writable: true, enumerable: false, configurable: false });
        return all;
      },
    };
  }
}

function isOrdinary(d) {
  return d.writable === true && d.enumerable && d.configurable;
}

// The JSON text of `root` as `{"$j": root}` (`text`; `entries` is more than its record holds), where `root` is plain data: what its wire form would
// say, with no wire form to build. Undefined for anything else (`encodeValue` says what it is).
// Plain data is plain objects and lists of strings, booleans, null and finite numbers, with nothing
// JavaScript or `JSON.stringify` would read differently, and no key starting with `$` (so nothing in
// it reads as a wire form). It reads no getter and runs no code of the site's.
// Where it holds `undefined`, or a list or object that 11ty passes as it is in several places, the
// text is `{"$J": ...}`, with the wire forms of those in it: `{"$u": 1}`, and `{"$i": n}` for each
// place after the first.
// `parts`, empty, gets every object and list of `root` where it is plain data, and is left empty
// otherwise. `record`, a `FlatRecord`, gets what is in them.
function plainText(root, parts, record) {
  if (root === null || typeof root !== "object") return undefined;
  if (Object.prototype.toJSON !== undefined || Array.prototype.toJSON !== undefined) return undefined;
  let entries = 0;
  // What this walk met is marked with its number (see `metBefore`).
  const turn = ++comparisons;
  // The lists and objects around the one the walk is at.
  const around = [];
  // Whether each of `parts` was passed as it is there (see `enc`), and the place in `parts` of the
  // first `numbered` that were. Only a value with a part in a second place needs those.
  const asItIs = [];
  const places = new Map();
  let numbered = 0;

  function placeOf(v) {
    for (; numbered < parts.length; numbered++) {
      if (asItIs[numbered] && !places.has(parts[numbered])) places.set(parts[numbered], numbered);
    }
    return places.get(v);
  }

  // The text of `v`, or "" where that is what `JSON.stringify` gives. Undefined: it isn't plain.
  function plain(v, shared) {
    switch (typeof v) {
      case "string":
        return wellFormed(v) ? "" : undefined;
      case "number":
        return Number.isFinite(v) && !Object.is(v, -0) ? "" : undefined;
      case "boolean":
        return "";
      case "undefined":
        return '{"$u":1}';
      case "object":
        break;
      default:
        return undefined;
    }
    if (v === null) return "";
    if (around.length >= MAX_DEPTH || unwrapHook(v) !== v || utilTypes.isProxy(v) || computedObjects.has(v) || refHook(v) >= 0) return undefined;
    sentObjects.add(v);
    if (objectIsFrozen(v) && !frozenByUs.has(v)) return undefined;
    const proto = Object.getPrototypeOf(v);
    const isList = proto === Array.prototype && Array.isArray(v);
    if (!isList && proto !== Object.prototype && proto !== null) return undefined;
    const byReference = isList || shared;
    const again = sentObjects.metBefore(v, turn);
    if (again) {
      const place = byReference ? placeOf(v) : undefined;
      if (place !== undefined) return `{"$i":${place}}`;
      if (around.includes(v)) return undefined;
    }
    const names = ownNames(v);
    if (ownSymbols(v).length) return undefined;
    if (isList ? names.length !== v.length + 1 || lentLists.has(v) : false) return undefined;
    const count = isList ? v.length : names.length;
    const values = new Array(count);
    // The text of each item so far, once one isn't what `JSON.stringify` gives.
    let texts = null;
    around.push(v);
    for (let i = 0; i < count; i++) {
      const key = isList ? i : names[i];
      if (!isList && (key.charCodeAt(0) === 36 || key === "toJSON" || key === "eleventyComputed" || !wellFormed(key))) return undefined;
      const d = ownDescriptor(v, key);
      if (d === undefined || !d.enumerable || !("value" in d)) return undefined;
      if (!isList && useTraps.has(d.value) && TRAP_KEYS.has(key)) return undefined;
      if (!isOrdinary(d)) record.ordinary = false;
      values[i] = d.value;
      const text = plain(d.value, byReference);
      if (text === undefined) return undefined;
      if (text !== "" && texts === null) {
        texts = [];
        for (let j = 0; j < i; j++) texts.push(itemText(isList, names[j], values[j], ""));
      }
      if (texts !== null) texts.push(itemText(isList, key, d.value, text));
    }
    around.pop();
    if (isList && !ownDescriptor(v, "length").writable) record.ordinary = false;
    if (!again) record.add(v, proto, isList ? null : names, values);
    parts.push(v);
    asItIs.push(byReference);
    entries += 8 + 6 * names.length;
    if (texts === null) return "";
    return isList ? `[${texts.join(",")}]` : `{${texts.join(",")}}`;
  }

  const text = plain(root, false);
  if (text === undefined) {
    parts.length = 0;
    return undefined;
  }
  return { text: text === "" ? `{"$j":${JSON.stringify(root)}}` : `{"$J":${text}}`, entries };
}

function itemText(isList, key, value, text) {
  const item = text === "" ? JSON.stringify(value) : text;
  return isList ? item : `${JSON.stringify(key)}:${item}`;
}

// Encode `value`. `register(fn)` returns a handle for a function value.
// `keepBuffers` (a template's own `data`): a Buffer stays here under a handle, which Brrrty hands
// back where JavaScript reads it. `readInstances` (a Nunjucks filter's result): an instance of a
// site's class crosses with its own properties, for the template to read. `again`: an earlier
// encoding that stands alone (see `standsAlone`), given back itself where `value` encodes to the
// same. `sendApart`: sends the text of one of `givenValues` that `value` holds, which is named there.
// `holding`: which of its lists and objects 11ty's pages hold themselves (`heldByPages`): the `parts`
// its merge of the data doesn't copy, `all` (what a function of the config gave the data), or `none`
// (what a filter gave a template, which writes it as text).
// `later`: given an `add(key, value)`, which encodes `value` as one more key of the object `value` was,
// once that is encoded and the site's code has run since.
function encodeValue(value, register, keepBuffers = false, readInstances = false, again = null, sendApart = null, holding = "parts", namedLists = false, later = null) {
  const held = holding === "none" ? null : heldByPages;
  const whole = holding === "all";
  const stack = [];
  const stackPaths = [];
  const path = [];
  // Each list, object, Map and class instance finished so far gets an index (what Brrrty's
  // decoder counts). One that 11ty passes by reference is also kept in
  // `seen`, so a second by-reference path to it gets `{ $i }`: Brrrty decodes
  // one value, not two copies (`===` and `uniq` see identity).
  const seen = new Map();
  const kept = [];
  let finished = 0;
  // How many `eleventyComputed` keys the path goes through.
  let computed = 0;
  // The number of the comparison of the whole value with `again`, while it runs: what it met needs
  // no index, as an encoding that stands alone refers to none.
  let comparison = 0;

  function done(v, wire, byReference) {
    const id = finished++;
    if (byReference) {
      seen.set(v, { id });
      kept.push(v);
    }
    return wire;
  }

  // Forget what was finished after the first `count` values.
  function rewind(count) {
    while (kept.length && seen.get(kept[kept.length - 1]).id >= count) seen.delete(kept.pop());
    finished = count;
  }

  // Whether `v` would be encoded as `wire`, an encoding that stands alone, with what `enc` notes of
  // it noted. Far cheaper than encoding it; `false` where that isn't plain to see.
  function matches(v, wire, shared, depth = stack.length) {
    if (typeof v === "number") return v === wire && !Object.is(v, -0);
    if (v === undefined) return wire !== null && wire.$u === 1;
    if (v === null || typeof v !== "object") return v === wire;
    if (wire === null || typeof wire !== "object") return false;
    v = unwrapHook(v);
    if (utilTypes.isProxy(v) || computedObjects.has(v)) return false;
    const rid = refHook(v);
    if (rid >= 0) return wire.$R === rid;
    const proto = Object.getPrototypeOf(v);
    const list = proto === Array.prototype && Array.isArray(v);
    // Symbols, and what `Object.keys` doesn't list, make the two differ in length or order. Asked
    // before the object has its mark, which makes that several times as slow.
    const names = list ? Reflect.ownKeys(v) : ownNames(v);
    const plain = list || ownSymbols(v).length === 0;
    sentObjects.add(v);
    if (datePrototypes.has(proto) && held !== null) held.add(v);
    if (datePrototypes.has(proto)) return wire.$d === Date.prototype.getTime.call(v) && Object.keys(v).length === 0;
    if ((!list && proto !== Object.prototype && proto !== null) || depth >= MAX_DEPTH) return false;
    const byReference = list || shared || (objectIsFrozen(v) && !frozenByUs.has(v));
    if (held !== null && (byReference || whole)) held.add(v);
    if (byReference && (comparison !== 0 ? sentObjects.metBefore(v, comparison) : seen.has(v))) return false;
    if (!plain) return false;
    if (list) {
      if (!Array.isArray(wire) || wire.length !== v.length || names.length !== v.length + 1) return false;
      for (let i = 0; i < v.length; i++) {
        if (!Object.prototype.hasOwnProperty.call(v, i)) return false;
        const x = v[i];
        // (Most are texts: no call for those.)
        if (typeof x === "string" ? x !== wire[i] : !matches(x, wire[i], true, depth + 1)) return false;
      }
    } else {
      const entries = wire.$o;
      if (entries === undefined || entries.length !== names.length) return false;
      for (let i = 0; i < names.length; i++) {
        const key = names[i];
        const item = entries[i][1];
        if (key !== entries[i][0]) return false;
        const d = ownDescriptor(v, key);
        if (!d.enumerable) return false;
        const x = d.value;
        if (typeof x === "string" || typeof x === "boolean") {
          if (x !== item) return false;
        } else if (useTraps.has(d.value) && TRAP_KEYS.has(key)) {
          if (item === null || item.$u !== 1) return false;
        } else if (!("value" in d)) {
          if (d.get === undefined || !trapGetters.has(d.get) || !TRAP_KEYS.has(key) || item === null || item.$u !== 1) return false;
        } else if (key === "eleventyComputed") {
          // Its objects are noted by the way there: only one Brrrty has is known to be the same.
          const x = unwrapHook(d.value);
          if (x === null || typeof x !== "object" || item === null || utilTypes.isProxy(x) || refHook(x) < 0 || item.$R !== refHook(x)) return false;
        } else if (!matches(d.value, item, byReference, depth + 1)) {
          return false;
        }
      }
    }
    if (comparison === 0) done(v, null, byReference);
    return true;
  }

  function encodeString(s) {
    return wellFormed(s) ? s : { $x: "a string with a lone surrogate" };
  }

  // `shared`: 11ty hands this value to templates as it is rather than
  // copying its enumerable keys (`getMergedItem` in @11ty/eleventy-utils
  // keeps arrays, and frozen plain objects, by reference).
  function enc(v, shared) {
    switch (typeof v) {
      case "undefined":
        return { $u: 1 };
      case "boolean":
        return v;
      case "string":
        return encodeString(v);
      case "number":
        if (Object.is(v, -0)) return { $n: "-0" };
        if (Number.isNaN(v)) return { $n: "NaN" };
        if (v === Infinity) return { $n: "Infinity" };
        if (v === -Infinity) return { $n: "-Infinity" };
        return v;
      case "bigint":
        return { $x: "a BigInt" };
      case "symbol":
        return { $x: "a Symbol" };
      case "function":
        // `f == false` runs the function's own conversion (`Symbol.toPrimitive`, `valueOf`,
        // `toString`), which doesn't cross: such a function is still a callable handle, marked
        // `$c` so a conversion of it refuses. Only a plain one compares without converting.
        if (uncheckable.has(v)) return { $x: uncheckable.get(v) };
        if (convertsItsOwnWay(v)) return { $f: register(v), $c: 0 };
        return { $f: register(v) };
    }
    if (v === null) return null;
    // The worker's own view of data it handed a function is the data.
    v = unwrapHook(v);
    if (withheldParts.has(v)) return withheldPart(v);
    // A proxy can answer reads its own properties don't hold.
    if (utilTypes.isProxy(v)) {
      encodedLive = true;
      if (stack.some((x) => forgotten.has(x))) {
        return {
          $x: "a Proxy (an item an earlier call changed and kept: Brrrty can't hand a changed item back, so change a copy of it instead)",
        };
      }
      return { $x: "a Proxy" };
    }
    if (computed > 0) computedObjects.add(v);
    else if (computedObjects.has(v)) looseCode = true;
    const rid = refHook(v);
    if (rid >= 0) return { $R: rid };
    sentObjects.add(v);
    const at = stack.indexOf(v);
    if (at !== -1) {
      return { $x: `a circular reference to ${pathText(stackPaths[at])}` };
    }
    const proto = Object.getPrototypeOf(v);
    // Whether 11ty passes this occurrence as it is (a list, a Map, a frozen
    // object, or anything inside one of those) or copies it into a new `{}`.
    // Decided once, here: only a by-reference occurrence is recorded in `seen`
    // or looked up in it. A copy always encodes fresh, as 11ty's `{}` does.
    const plainObject = proto === Object.prototype || proto === null;
    const frozen = plainObject && objectIsFrozen(v) && !frozenByUs.has(v);
    if (frozen) frozenHook(v);
    const byReference = !plainObject || shared || frozen;
    if (held !== null && (byReference || whole)) held.add(v);
    const before = byReference ? seen.get(v) : undefined;
    if (before) return { $i: before.id };
    const given = sendApart === null || stack.length === 0 ? undefined : givenValues.get(v);
    if (given !== undefined) {
      const from = finished;
      if (matches(v, given.wire, shared)) {
        if (given.id === null) {
          given.id = nextPiece++;
          sendApart(given.id, given.text);
        }
        return { $P: given.id };
      }
      rewind(from);
    }
    if (datePrototypes.has(proto)) {
      const extra = Object.keys(v);
      if (extra.length) return { $x: `a Date with other properties (${extra.join(", ")})` };
      const ms = Date.prototype.getTime.call(v);
      return Number.isNaN(ms) ? { $D: 1 } : { $d: ms };
    }
    if (proto === Map.prototype && !Object.keys(v).length && !unseen(v, false).length) {
      if (stack.length >= MAX_DEPTH) {
        return { $x: `a value nested more than ${MAX_DEPTH} objects and arrays deep` };
      }
      stack.push(v);
      stackPaths.push(path.slice());
      const entries = [];
      let i = 0;
      for (const [k, x] of Map.prototype.entries.call(v)) {
        path.push({ entry: entryText(k, i++) });
        entries.push([enc(k, true), enc(x, true)]);
        path.pop();
      }
      stack.pop();
      stackPaths.pop();
      return done(v, { $m: entries }, true);
    }
    if (stack.length >= MAX_DEPTH) {
      return { $x: `a value nested more than ${MAX_DEPTH} objects and arrays deep` };
    }
    if (Array.isArray(v) && proto === Array.prototype) {
      if ((!lending || stack.length > 0) && lentLists.has(v)) {
        crossedLists.set(v, lentLists.get(v));
        lentLists.delete(v);
      }
      // Templates can read a property set on an array (`list.total`).
      const extra = Object.keys(v).filter((k) => !(String(k >>> 0) === k && (k >>> 0) !== 4294967295));
      const hidden = unseen(v, true);
      // Of a collection's array, properties that hold data cross; a function or a getter doesn't.
      const named = namedLists && hidden.length === 0 && extra.every((k) => {
        const d = ownDescriptor(v, k);
        return wellFormed(k) && "value" in d && typeof d.value !== "function";
      });
      if (extra.length && !named) return { $x: `an array with other properties (${extra.join(", ")})` };
      if (hidden.length) return { $x: `an array with properties Brrrty can't list (${hidden.join(", ")}), which 11ty passes to templates as they are` };
      stack.push(v);
      stackPaths.push(path.slice());
      const out = [];
      const trapped = trappedLists.has(v);
      for (let i = 0; i < v.length; i++) {
        if (!Object.prototype.hasOwnProperty.call(v, i)) {
          out.push({ $hole: 1 });
          continue;
        }
        const get = trapped ? ownDescriptor(v, i).get : undefined;
        if (get !== undefined && withheldParts.has(get)) {
          out.push(withheldPart(get));
          continue;
        }
        path.push(i);
        if (typeof v[i] === "function") looseCode = true;
        out.push(enc(v[i], true));
        path.pop();
      }
      // A collection's array with other properties: templates read both (`collections.x.total`).
      const own = [];
      for (const key of extra) {
        path.push(key);
        own.push([key, enc(ownDescriptor(v, key).value, true)]);
        path.pop();
      }
      stack.pop();
      stackPaths.pop();
      if (extra.length) {
        return done(v, { $x: `an array with other properties (${extra.join(", ")})`, $own: own, $in: inheritedByArrays(), $list: out }, true);
      }
      return done(v, out, true);
    }
    if (plainObject) {
      if (byReference) {
        const hidden = unseen(v, false);
        if (hidden.length) return { $x: `an object with properties Brrrty can't list (${hidden.join(", ")}), which 11ty passes to templates as they are` };
      }
      stack.push(v);
      stackPaths.push(path.slice());
      const entries = [];
      for (const key of Object.keys(v)) {
        path.push(key);
        let item;
        if (!wellFormed(key)) {
          item = { $x: "a key with a lone surrogate" };
        } else {
          const desc = ownDescriptor(v, key);
          if (desc && TRAP_KEYS.has(key) && (trapGetters.has(desc.get) || useTraps.has(desc.value))) {
            item = { $u: 1 };
          } else if (desc && desc.get && withheldParts.has(desc.get)) {
            item = withheldPart(desc.get);
          } else if (desc && desc.get) {
            getterKeys.add(key);
            encodedLive = true;
            // 11ty reads a getter as many times as it copies the data, so
            // one that changes between reads has no single value.
            // Each read is encoded from the same start, so the two agree on
            // which values they have seen.
            const beforeCount = finished;
            const got = v[key];
            const onceWhy = readOnceProbe?.(v, got) ?? null;
            const first = enc(got, byReference);
            rewind(beforeCount);
            const second = enc(v[key], byReference);
            item = JSON.stringify(first) === JSON.stringify(second) ? first : { $x: "a getter that returns a different value each time it is read" };
            // `item` is what two reads give; one read is refused.
            if (onceWhy !== null) item = { $twice: item, $what: onceWhy };
          } else {
            if (desc && typeof desc.value === "function") codeKeys.add(computed > 0 ? "eleventyComputed" : key);
            if (key === "eleventyComputed") computed++;
            item = enc(desc ? desc.value : v[key], byReference);
            if (key === "eleventyComputed") computed--;
          }
        }
        // A key with a lone surrogate is refused, under a name that can
        // cross.
        entries.push([wellFormed(key) ? key : toWellFormed(key), item]);
        path.pop();
      }
      stack.pop();
      stackPaths.pop();
      return done(v, { $o: entries }, byReference);
    }
    const text = classInstanceText(v);
    // 11ty passes an instance as it is, so a second path to it is the same object.
    if (text !== undefined) {
      looseCode = true;
      if (uncheckable.has(v)) return { $x: uncheckable.get(v) };
      return done(v, { $f: register(v), $p: text }, true);
    }
    if (keepBuffers && proto === Buffer.prototype) {
      return done(v, { $x: describeObject(v), $k: register(v) }, true);
    }
    const inherited = readInstances ? inheritedNames(v) : undefined;
    if (inherited !== undefined) {
      looseCode = true;
      if (uncheckable.has(v)) return { $x: uncheckable.get(v) };
      stack.push(v);
      stackPaths.push(path.slice());
      const own = [];
      for (const key of Object.keys(v)) {
        path.push(key);
        const x = ownDescriptor(v, key).value;
        if (typeof x === "function") codeKeys.add(key);
        own.push([key, enc(x, true)]);
        path.pop();
      }
      stack.pop();
      stackPaths.pop();
      return done(v, { $x: describeObject(v), $own: own, $in: inherited }, true);
    }
    return { $x: describeObject(v) };
  }

  if (again !== null) {
    comparison = ++comparisons;
    if (matches(value, again, false)) return again;
    comparison = 0;
  }
  const wire = enc(value, false);
  if (later !== null) {
    later.add = (key, more) => {
      // The object ends after its new key, so it gives its own index back. What was finished before
      // may have changed since, so nothing refers to it.
      finished--;
      seen.clear();
      kept.length = 0;
      path.push(key);
      wire.$o.push([key, enc(more, false)]);
      path.pop();
      finished++;
    };
  }
  return wire;
}
