// A render of an `.ejs` template left out of the order check's replays.
//
// Such a template often assigns names it never declares, so each is a global that any other
// template can read. When its text shows that it sets every global before it reads it, and that it
// calls nothing but JavaScript's own functions, what it gives follows from the page's data alone,
// in any order of the calls. All it can do to another call is leave those globals behind. So a
// replay doesn't run it: it puts a trap in each of them (`leaveBehind`). A call that reads one
// before setting it may follow the order of the calls, so the check then starts over and leaves
// nothing out (see `Failure::Read` in replay.rs).
//
// The text says what runs only where:
// - the published plugin compiled it, straight with the published ejs and no option but its own;
// - ejs's two files and JavaScript's own functions are what they were before the site's code ran,
//   with nothing added to a built-in prototype, both when the template was compiled and now
//   (`asPublished`);
// - its data holds none of the names it sets;
// - no function, no `Map` and no instance of a class of the site's was ever part of the data;
// - no date in the data was changed (`datesChanged`).
// These are looked at in each worker, right before the render, so a call that changes one of them
// makes the renders after it run, in whichever order that is.
//
// A write to a list or an object of the data needs no proof: the build's worker sees it when it runs
// the render. Nothing sees one to a date, which may come after every render that reads it. So the
// worker looks at the dates again once all calls have ended, and if one was changed, the check
// leaves nothing out.

const EJS_FILES = new Map([
  ["ejs/lib/ejs.js", new Set(["654f258d33a5885a5699215e36fce008f0e3aaa765676fe8fb232e33e8e99f80"])], // 3.1.10
  ["ejs/lib/utils.js", new Set(["7c5d31f310884e33525c6f4def40871ff8d5a997547de4bb06814b5cd637815a"])],
  [
    "@11ty/eleventy-plugin-ejs/ejsConfig.js",
    new Set([
      "6ba6ba6eb9e9cf6cb18298cefa1b8c0cc4a7502690908457ba1edb6d87f53104", // 1.0.0-alpha.1
      "dea6bffd083a95594a29252ceb52453bbc8a147950163c05efb782af05752eb2", // 1.0.0
    ]),
  ],
]);
const EJS_FILE = /[\\/]node_modules[\\/]((?:ejs[\\/]lib[\\/](?:ejs|utils)|@11ty[\\/]eleventy-plugin-ejs[\\/]ejsConfig)\.js)$/;
// The published files that ran, by path.
const ejsFiles = new Set();
// By the function ejs compiled a template to: what it was compiled from.
const ejsCompiled = new WeakMap();

// What they run as, when they were made strict.
const ejsStrict = new Set();

// A file is about to run as `text`, which was `written` on disk.
function ejsText(file, written, text) {
  if (typeof file !== "string" || typeof written !== "string") return;
  const name = EJS_FILE.exec(file)?.[1].replaceAll("\\", "/");
  if (name === undefined) return;
  if (ejsStrict.has(written) || EJS_FILES.get(name).has(sha256(written))) {
    ejsFiles.add(file);
    if (text !== written) ejsStrict.add(text);
  }
  else ejsFiles.delete(file);
}

// What `ejs/lib/utils.js` gave, by path, with its shape right after it ran.
const ejsUtils = new Map();

// `m` has just run `file`, and no other code has run since.
function ejsLoaded(m, file) {
  if (!ejsFiles.has(file)) return;
  try {
    if (/[\\/]utils\.js$/.test(file)) {
      const uses = [];
      recordShape(m.exports, uses);
      ejsUtils.set(file, { lib: m.exports, uses });
      return;
    }
    if (!/[\\/]ejs\.js$/.test(file)) return;
    const utilsFile = path.join(path.dirname(file), "utils.js");
    const utils = ejsUtils.get(utilsFile);
    // What ejs was given for it: the site may have put something else in its place.
    if (utils === undefined || !ejsFiles.has(utilsFile) || nodeModule._cache[utilsFile]?.exports !== utils.lib) return;
    const lib = m.exports;
    const own = lib.compile;
    // Of a site that changed ejs's functions before it loaded ejs, this is what they were.
    const uses = [...utils.uses];
    const standIn = function compile(template, opts) {
      // The compiled function keeps what it found: a change that is taken back later still counts.
      const known = typeof template === "string" && asPublished(lib, uses) && calledByPlugin();
      const fn = own.apply(this, arguments);
      if (known) ejsCompiled.set(fn, { lib, uses, template, opts: { ...opts }, proof: undefined });
      return fn;
    };
    lib.compile = disguise(standIn, own);
    recordShape(lib, uses);
  } catch {
    // This runs inside the site's `require`, which must not see it fail.
  }
}

// Whether ejs, and all of JavaScript that it or a proven template runs, is as it was before the
// site's code ran. ejs's own code calls functions no template names (`replace` for every
// `<%= %>`), so this looks at all there are, not at those of one template.
function asPublished(lib, uses) {
  // ejs reads these of itself, when a site sets them.
  return EJS_SETTINGS.every((k) => lib[k] === undefined) && sameShape(uses) && sameShape(ejsBuiltIns) && ejsKeys.every(([proto, n]) => Reflect.ownKeys(proto).length === n);
}
const EJS_SETTINGS = ["delimiter", "openDelimiter", "closeDelimiter"];

// Whether the plugin's own code called the function that asks: not another library that a site
// put in its place (`eleventyLibraryOverride`), which may do more.
function calledByPlugin() {
  const prepare = Error.prepareStackTrace;
  if ((prepare !== nodePrepare && prepare !== ownPrepare) || !(Error.stackTraceLimit >= 4)) return false;
  // The error itself, this function, the stand-in, its caller.
  const caller = String(new Error().stack).split("\n")[3] ?? "";
  return [...ejsFiles].some((file) => /ejsConfig\.js$/.test(file) && (caller.includes(`(${file}:`) || caller.includes(`at ${file}:`)));
}

// The options the plugin sets itself, which don't change what a template's text means.
const EJS_OPTIONS = new Set(["root", "compileDebug", "async", "filename"]);

function proofOf(made) {
  if (made.proof !== undefined) return made.proof;
  made.proof = null;
  const { lib, template, opts } = made;
  if (opts.async || Reflect.ownKeys(opts).some((k) => !EJS_OPTIONS.has(k))) return null;
  const acorn = acornParser();
  if (acorn === null) return null;
  const parsed = new lib.Template(template, opts);
  parsed.generateSource();
  // As ejs runs it, in a block of its own.
  const tree = acorn.parse(`{${parsed.source}\n}`, { ecmaVersion: "latest", sourceType: "script" });
  made.proof = new Containment().prove(tree);
  return made.proof;
}

// Right before `fn` renders `data`: the globals the render sets, when they are all it can leave
// behind and its result follows from the data; else null.
function containedNames(fn, data) {
  const made = ejsCompiled.get(fn);
  if (made === undefined) return null;
  try {
    if (unseenInData || datesUnknown || made.proof === null || !asPublished(made.lib, made.uses) || process.env.TZ !== startTimeZone) return null;
    const proof = proofOf(made);
    if (proof === null) return null;
    for (const name of proof.given) if (!(name in data)) return null;
    for (const name of [...proof.sets, ...proof.uses, ...EJS_NAMES]) if (name in data) return null;
    for (const name of proof.sets) if (!isPlainGlobal(name)) return null;
    if (datesLookedAt + datesInData.size > MOST_DATE_LOOKS || datesChanged()) return null;
    return proof.sets;
  } catch {
    return null;
  }
}

// Whether a function, a `Map` or an instance of a class of the site's was part of a value Brrrty
// sent (see `fromMarker`): nothing sees a write to one, and a function is the site's code, however
// a template gets to it.
let unseenInData = false;

// The dates that were part of a value Brrrty sent, or that a callback of the site's put in one.
const datesInData = new Set();
// One was changed: its time, a property of its own, or its prototype.
let dateChanged = false;
// The dates are looked at before each render that is proven, so what a call changed and another put
// back is seen too. On a site with many of both, the renders after this many looks aren't left out.
const MOST_DATE_LOOKS = 2_000_000;
let datesLookedAt = 0;

function dateInData(d) {
  // Without ejs nothing is proven. The config loads the plugin, before Brrrty sends any data.
  if (ejsUtils.size > 0) datesInData.add(d);
  else datesUnknown = true;
  return d;
}
// A date was sent before ejs was loaded, so it isn't among them.
let datesUnknown = false;

function lookAtDate(d) {
  // Its time has setters, which say so themselves.
  if (Reflect.ownKeys(d).length !== 0 || Object.getPrototypeOf(d) !== Date.prototype) dateChanged = true;
}

function datesChanged() {
  if (dateChanged) return true;
  datesLookedAt += datesInData.size;
  for (const d of datesInData) lookAtDate(d);
  return dateChanged;
}

// What ejs declares around the template.
const EJS_NAMES = ["__append", "__line", "escapeFn", "__output", "include", "rethrow", "__lines", "__filename"];

const COLLECTION_PROTOTYPES = [Map.prototype, Set.prototype];

// JavaScript's own functions, as the site's code finds them: `[object, key, value or getter, setter]`.
const ejsBuiltIns = [];
// How many keys each built-in prototype has. None may be added: any read, write or call of a
// built-in may pass it, so it could run the site's code where the template's text shows none.
const ejsKeys = [];

// After the worker's own stand-ins are in place, and before any of the site's code runs.
function recordEjsBuiltIns() {
  const record = (o, k) => {
    const d = reflectOwnDescriptor(o, k);
    if (d !== undefined) ejsBuiltIns.push([o, k, "value" in d ? d.value : d.get, d.set]);
  };
  for (const name of [...NAMESPACES.keys(), ...CALLED, ...MADE, "Function", "RegExp"]) record(globalThis, name);
  for (const [name, keys] of NAMESPACES) for (const k of keys) record(globalThis[name], k);
  for (const k of ["create", "defineProperty"]) record(Object, k);
  record(Array, Symbol.species);
  // What decides which file `require` gives ejs.
  for (const k of ["_load", "_resolveFilename"]) record(nodeModule, k);
  record(nodeModule.prototype, "require");
  // How lists, maps, sets and texts are walked.
  const steps = [[], "", new Map(), new Set()].map((v) => Object.getPrototypeOf(v[Symbol.iterator]()));
  const seen = new Set();
  for (const proto of new Set([...BUILTIN_PROTOS, ...BUILT_IN_PROTOTYPES, ...DATE_PROTOTYPES, ...COLLECTION_PROTOTYPES, ...steps, Object.getPrototypeOf(steps[0])])) {
    recordPrototype(proto, ejsBuiltIns, seen);
    ejsKeys.push([proto, Reflect.ownKeys(proto).length]);
  }
}

// The globals there were before the site's code ran.
const firstGlobals = new Set(Reflect.ownKeys(globalThis));

// Whether an assignment to the undeclared `name` makes or changes a plain global.
function isPlainGlobal(name) {
  if (firstGlobals.has(name)) return false;
  const d = reflectOwnDescriptor(globalThis, name);
  if (d === undefined) return Object.isExtensible(globalThis) && !(name in globalThis);
  return leftBehind.has(d.get) || (d.writable === true && d.configurable === true && d.enumerable === true);
}

// The traps' getters, each with the global it is in.
const leftBehind = new WeakMap();

// The running call read the global `name`, or looked at how it is defined.
function readLeftBehind(name) {
  W().readLeft = name;
}

// In a replay, before the site's code runs: how a trap is defined shows that it is one, so a look
// at that is a read too, and so is defining it anew, which keeps what the site's code leaves out.
function watchLeftBehind() {
  const saw = (get) => {
    if (leftBehind.has(get)) readLeftBehind(leftBehind.get(get));
  };
  const sawIn = (d) => isObject(d) && saw(ownDescriptor(d, "get")?.value);
  const nothing = () => {};
  wrapFirst(Object, "getOwnPropertyDescriptor", nothing, (_target, _rest, d) => sawIn(d));
  wrapFirst(Reflect, "getOwnPropertyDescriptor", nothing, (_target, _rest, d) => sawIn(d));
  wrapFirst(Object, "getOwnPropertyDescriptors", nothing, (target, _rest, all) => {
    if (target === globalThis) for (const k of Reflect.ownKeys(all)) sawIn(all[k]);
  });
  const defines = (target, names) => {
    if (target !== globalThis) return;
    for (const name of names) if (typeof name === "string") saw(reflectOwnDescriptor(globalThis, name)?.get);
  };
  wrapFirst(Object, "defineProperty", (target, [name]) => defines(target, [name]));
  wrapFirst(Reflect, "defineProperty", (target, [name]) => defines(target, [name]));
  wrapFirst(Object, "defineProperties", (target, [all]) => defines(target, isObject(all) ? Reflect.ownKeys(all) : []));
  for (const name of ["__lookupGetter__", "__lookupSetter__"]) {
    const original = Object.prototype[name];
    const standIn = {
      [name](key) {
        const f = original.call(this, key);
        // Of either: the trap has both.
        if (typeof f === "function" && typeof key === "string") saw(reflectOwnDescriptor(globalThis, key)?.get);
        return f;
      },
    }[name];
    setFn(Object.prototype, name, disguise(standIn, original));
  }
}

// In a replay, instead of the render that sets `names`.
function leaveBehind(names) {
  for (const name of names) {
    const set = (value) => defineProperty(globalThis, name, { value, writable: true, enumerable: true, configurable: true });
    const get = () => readLeftBehind(name);
    leftBehind.set(get, name);
    defineProperty(globalThis, name, { get, set, enumerable: true, configurable: true });
  }
}

const NAMESPACES = new Map([
  ["JSON", ["stringify"]],
  ["Math", ["abs", "ceil", "floor", "round", "trunc", "min", "max", "pow", "sqrt", "sign"]],
  ["Object", ["keys", "values", "entries"]],
  ["Array", ["isArray"]],
]);
const CALLED = new Set(["Number", "String", "Boolean", "parseInt", "parseFloat", "isNaN"]);
const MADE = new Set(["Map", "Set", "Date", "Array"]);
const FIXED = new Set(["undefined", "NaN", "Infinity"]);
// Methods that change nothing but what they are called on, which must be the render's own.
const OWN_METHODS = new Set(["push", "pop", "shift", "unshift", "set", "add", "delete", "clear", "sort", "reverse",
  "setDate", "setMonth", "setFullYear", "setHours", "setMinutes", "setSeconds", "setMilliseconds", "setTime",
  "setUTCDate", "setUTCMonth", "setUTCFullYear", "setUTCHours", "setUTCMinutes", "setUTCSeconds", "setUTCMilliseconds"]);
const READ_METHODS = new Set(["split", "slice", "substring", "substr", "trim", "toLowerCase", "toUpperCase", "includes", "startsWith", "endsWith",
  "indexOf", "lastIndexOf", "join", "concat", "has", "get", "at", "charAt", "charCodeAt", "padStart", "padEnd", "toFixed", "toString", "keys", "values", "entries",
  "toISOString", "getTime", "getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes", "getSeconds",
  "getUTCFullYear", "getUTCMonth", "getUTCDate", "getUTCDay", "getUTCHours", "getUTCMinutes", "getUTCSeconds"]);
// Those that call the function they are given while they run, and never after.
const CALLING_METHODS = new Set(["map", "filter", "some", "every", "find", "findIndex", "findLast", "findLastIndex", "flatMap", "forEach", "reduce"]);
const GIVES_AN_INDEX = new Set(["indexOf", "lastIndexOf", "findIndex", "findLastIndex", "push", "unshift", "charCodeAt"]);
const GIVES_A_LIST = new Set(["split", "map", "filter", "flatMap", "sort", "reverse"]);
// What they give runs a callback only as it is walked (`list.keys().map(f)`), which may be later.
const GIVES_AN_ITERATOR = new Set(["keys", "values", "entries"]);

// Whether some value has a function or an object of JavaScript's own under this name.
function isBuiltInMember(name) {
  // Of a collection item's `template`: the worker's own function.
  if (name === "read") return true;
  return [...BUILT_IN_PROTOTYPES, ...DATE_PROTOTYPES, ...COLLECTION_PROTOTYPES].some((proto) => {
    if (!(name in proto)) return false;
    try {
      return Object(proto[name]) === proto[name];
    } catch {
      // A getter (`size`, `flags`), which gives a plain value of a real one.
      return false;
    }
  });
}

// What the proof gives up on, wherever it is.
class Unproven extends Error {}

// The proof: a walk of the syntax tree that follows, on every way through it, which names are set
// by then and what each holds: "list" (one the render made), "own" (an object, map or date it made,
// or such a list), "number", or "any". Whatever isn't listed here isn't proven.
//
// No value is ever a function: the data has none (`unseenInData`), and a template that may read
// one of JavaScript's own (`"".split`, `list[key]`) isn't proven. So all a render can call is
// written out in its text, and all it can write to is its own or the page's data.
class Containment {
  constructor() {
    // Undeclared names: set by the template, taken from the page's data, and JavaScript's own.
    this.sets = new Set();
    this.given = new Set();
    this.uses = new Set();
    // The names declared around the place the walk is at, innermost last, each with an object that
    // stands for it in `state`.
    this.scopes = [];
    this.state = new Map();
    // Where a `break`, `continue` or `return` leaves for: the states it left in.
    this.loop = null;
    this.body = null;
    // The call whose iterator a `for` walks there and then.
    this.walked = null;
    // In an optional chain: what holds at each `?.` that may end it.
    this.chain = null;
  }

  prove(tree) {
    try {
      this.statement(tree.body[0]);
    } catch (e) {
      if (e instanceof Unproven || e instanceof RangeError) return null;
      throw e;
    }
    if (tree.body.length !== 1) return null;
    // A name read where it isn't set yet is the page's own data, or not proven.
    if ([...this.sets].some((n) => this.given.has(n) || this.uses.has(n) || EJS_NAMES.includes(n))) return null;
    return { sets: [...this.sets], given: [...this.given], uses: [...this.uses] };
  }

  no() {
    throw new Unproven();
  }

  // The name's own object where a declaration is in sight, else the name.
  find(name) {
    for (let i = this.scopes.length - 1; i >= 0; i--) if (this.scopes[i].has(name)) return this.scopes[i].get(name);
    return name;
  }
  declare(name, kind) {
    if (EJS_NAMES.includes(name) || name === "arguments" || name === "eval") this.no();
    const local = this.scopes.at(-1).get(name);
    this.state.set(local, kind);
  }
  assign(name, kind) {
    const key = this.find(name);
    if (typeof key === "string") {
      if (name === "arguments" || name === "eval") this.no();
      this.sets.add(name);
    }
    this.state.set(key, kind);
  }

  // What a value is that is one of `kinds`.
  either(kinds) {
    if (kinds.every((k) => k === kinds[0])) return kinds[0];
    return kinds.every(isOwn) ? "own" : "any";
  }

  // What holds on each of several ways to one place.
  join(states) {
    const [first, ...rest] = states;
    const out = new Map();
    for (const [key, kind] of first) {
      if (rest.every((s) => s.has(key))) out.set(key, this.either([kind, ...rest.map((s) => s.get(key))]));
    }
    return out;
  }
  // `run` happens some number of times, or not at all: until what holds before it holds after it.
  // `exits` takes the states other ways out leave.
  repeat(run, exits = []) {
    for (;;) {
      const before = new Map(this.state);
      run();
      const after = this.join([before, this.state, ...exits.splice(0)]);
      this.state = after;
      if (after.size === before.size && [...after].every(([k, v]) => before.get(k) === v)) return;
    }
  }
  loops(run) {
    const outer = this.loop;
    this.loop = [];
    this.repeat(run, this.loop);
    this.loop = outer;
  }
  branches(...runs) {
    const before = this.state;
    const after = runs.map((run) => {
      this.state = new Map(before);
      const kind = run();
      return [this.state, kind];
    });
    this.state = this.join(after.map(([s]) => s));
    return this.either(after.map(([, kind]) => kind));
  }

  block(nodes) {
    const scope = new Map();
    for (const n of nodes) if (n.type === "VariableDeclaration") this.names(n, scope);
    this.scopes.push(scope);
    for (const n of nodes) this.statement(n);
    this.scopes.pop();
  }
  names(node, scope) {
    if (node.kind !== "let" && node.kind !== "const") this.no();
    for (const d of node.declarations) {
      if (d.id.type !== "Identifier") this.no();
      scope.set(d.id.name, { name: d.id.name });
    }
  }

  statement(node) {
    switch (node.type) {
      case "EmptyStatement":
        return;
      case "ExpressionStatement":
        // Where the template is, for ejs's errors.
        if (node.expression.type === "AssignmentExpression" && node.expression.left.name === "__line" && node.expression.right.type === "Literal") return;
        this.value(node.expression);
        return;
      case "BlockStatement":
        this.block(node.body);
        return;
      case "VariableDeclaration":
        for (const d of node.declarations) this.declare(d.id.name, d.init ? this.value(d.init) : "any");
        return;
      case "IfStatement":
        this.value(node.test);
        this.branches(
          () => this.block([node.consequent]),
          () => node.alternate && this.block([node.alternate]),
        );
        return;
      case "WhileStatement":
        this.loops(() => {
          this.value(node.test);
          this.block([node.body]);
        });
        return;
      case "ForStatement": {
        const scope = new Map();
        const declares = node.init?.type === "VariableDeclaration";
        if (declares) this.names(node.init, scope);
        this.scopes.push(scope);
        if (declares) this.statement(node.init);
        else if (node.init) this.value(node.init);
        this.loops(() => {
          if (node.test) this.value(node.test);
          this.block([node.body]);
          // After a `continue` too.
          this.state = this.join([this.state, ...this.loop]);
          if (node.update) this.value(node.update);
        });
        this.scopes.pop();
        return;
      }
      case "ForOfStatement":
      case "ForInStatement": {
        if (node.await) this.no();
        if (node.type === "ForOfStatement") this.walked = node.right;
        this.value(node.right);
        const scope = new Map();
        const declares = node.left.type === "VariableDeclaration";
        if (declares) this.names(node.left, scope);
        else if (node.left.type !== "Identifier") this.no();
        this.scopes.push(scope);
        this.loops(() => {
          if (declares) this.declare(node.left.declarations[0].id.name, "any");
          else this.assign(node.left.name, "any");
          this.block([node.body]);
        });
        this.scopes.pop();
        return;
      }
      case "BreakStatement":
      case "ContinueStatement":
        if (node.label || this.loop === null) this.no();
        this.loop.push(new Map(this.state));
        return;
      case "ReturnStatement":
        if (this.body === null) this.no();
        if (node.argument) this.value(node.argument);
        this.body.push(new Map(this.state));
        return;
      default:
        this.no();
    }
  }

  // A function handed to a method that calls it there and then.
  callback(node) {
    if ((node.type !== "ArrowFunctionExpression" && node.type !== "FunctionExpression") || node.async || node.generator || node.id) this.no();
    const scope = new Map();
    for (const p of node.params) {
      if (p.type !== "Identifier") this.no();
      scope.set(p.name, { name: p.name });
    }
    const { loop, body } = this;
    this.loop = null;
    this.body = [];
    this.scopes.push(scope);
    this.repeat(() => {
      for (const p of node.params) this.declare(p.name, "any");
      if (node.body.type === "BlockStatement") this.block(node.body.body);
      else this.value(node.body);
    }, this.body);
    this.scopes.pop();
    this.loop = loop;
    this.body = body;
  }

  // The name of a member that is written out.
  member(node) {
    const name = node.computed ? (node.property.type === "Literal" ? String(node.property.value) : null) : node.property.type === "Identifier" ? node.property.name : this.no();
    if (name !== null && BANNED_NAMES.has(name)) this.no();
    return name;
  }

  // What `node = ...` writes to: a name, or a member of something the render made.
  target(node) {
    if (node.type === "Identifier") return;
    if (node.type !== "MemberExpression" || node.optional) this.no();
    if (this.member(node) === null && this.value(node.property) !== "number") this.no();
    const on = node.object;
    // An element of the render's own list: its own too, or the page's data, which is watched.
    const element = on.type === "MemberExpression" && on.computed && !on.optional && isOwn(this.value(on.object)) && this.value(on.property) === "number";
    if (!element && !isOwn(this.value(on))) this.no();
  }

  values(nodes) {
    for (const n of nodes) this.value(n);
  }

  value(node) {
    switch (node.type) {
      case "Literal":
        if (node.regex) this.no();
        return typeof node.value === "number" ? "number" : "any";
      case "TemplateLiteral":
        this.values(node.expressions);
        return "any";
      case "Identifier": {
        const key = this.find(node.name);
        if (this.state.has(key)) return this.state.get(key);
        // Declared, and not set yet here.
        if (typeof key !== "string" || node.name === "arguments" || node.name === "eval") this.no();
        (FIXED.has(node.name) ? this.uses : this.given).add(node.name);
        return "any";
      }
      case "ArrayExpression":
        for (const n of node.elements) if (n !== null) this.value(n);
        return "list";
      case "ObjectExpression":
        for (const p of node.properties) {
          if (p.type !== "Property" || p.kind !== "init" || p.method || p.computed) this.no();
          const name = String(p.key.type === "Identifier" ? p.key.name : p.key.value);
          if (BANNED_NAMES.has(name)) this.no();
          this.value(p.value);
        }
        return "own";
      case "ChainExpression":
        return this.optionalChain(node.expression);
      case "MemberExpression": {
        const on = this.value(node.object);
        if (node.optional) this.mayEnd();
        const name = this.member(node);
        if (name === null ? this.value(node.property) !== "number" : isBuiltInMember(name)) this.no();
        // Of another object it is whatever the template put there.
        return name === "length" && on === "list" ? "number" : "any";
      }
      case "UnaryExpression":
        if (node.operator === "delete") this.no();
        this.value(node.argument);
        return ["-", "+", "~"].includes(node.operator) ? "number" : "any";
      case "BinaryExpression": {
        if (node.operator === "instanceof" || node.operator === "in") this.no();
        const [a, b] = [this.value(node.left), this.value(node.right)];
        if (node.operator === "+") return a === "number" && b === "number" ? "number" : "any";
        return ["-", "*", "/", "%", "**"].includes(node.operator) ? "number" : "any";
      }
      case "LogicalExpression": {
        const left = this.value(node.left);
        const right = this.branches(
          () => left,
          () => this.value(node.right),
        );
        return right;
      }
      case "ConditionalExpression":
        this.value(node.test);
        return this.branches(
          () => this.value(node.consequent),
          () => this.value(node.alternate),
        );
      case "SequenceExpression":
        return node.expressions.map((n) => this.value(n)).at(-1);
      case "AssignmentExpression": {
        if (["&&=", "||=", "??="].includes(node.operator)) this.no();
        this.target(node.left);
        const isName = node.left.type === "Identifier";
        const before = node.operator === "=" ? null : isName ? this.value(node.left) : "any";
        const right = this.value(node.right);
        let kind = right;
        if (before !== null) kind = node.operator !== "+=" || (before === "number" && right === "number") ? "number" : "any";
        if (isName) this.assign(node.left.name, kind);
        return kind;
      }
      case "UpdateExpression":
        this.target(node.argument);
        if (node.argument.type === "Identifier") {
          this.value(node.argument);
          this.assign(node.argument.name, "number");
        }
        return "number";
      case "NewExpression":
        if (node.callee.type !== "Identifier" || !MADE.has(node.callee.name) || typeof this.find(node.callee.name) !== "string") this.no();
        // Without a date it is the time now.
        if (node.callee.name === "Date" && node.arguments.length === 0) this.no();
        this.uses.add(node.callee.name);
        this.values(node.arguments);
        return node.callee.name === "Array" ? "list" : "own";
      case "CallExpression":
        return this.call(node);
      default:
        return this.no();
    }
  }

  // At a `?.` the rest of the chain, with its arguments and computed keys, may not run at all.
  optionalChain(node) {
    const outer = this.chain;
    this.chain = [];
    this.value(node);
    this.state = this.join([this.state, ...this.chain]);
    this.chain = outer;
    return "any";
  }
  mayEnd() {
    this.chain.push(new Map(this.state));
  }

  call(node) {
    const { callee } = node;
    if (callee.type === "Identifier") {
      if (node.optional) this.mayEnd();
      if (typeof this.find(callee.name) !== "string") this.no();
      if (callee.name !== "__append" && callee.name !== "escapeFn") {
        if (!CALLED.has(callee.name)) this.no();
        this.uses.add(callee.name);
      }
      this.values(node.arguments);
      return "any";
    }
    if (callee.type !== "MemberExpression" || callee.computed) this.no();
    const name = this.member(callee);
    const on = callee.object;
    if (on.type === "Identifier" && NAMESPACES.has(on.name) && typeof this.find(on.name) === "string") {
      if (!NAMESPACES.get(on.name).includes(name)) this.no();
      if (callee.optional || node.optional) this.mayEnd();
      this.uses.add(on.name);
      this.values(node.arguments);
      return on.name === "Object" ? "list" : on.name === "Math" ? "number" : "any";
    }
    const kind = this.value(on);
    if (callee.optional || node.optional) this.mayEnd();
    let args = node.arguments;
    if (OWN_METHODS.has(name)) {
      if (!isOwn(kind)) this.no();
      if (name === "sort" && args.length > 0) {
        this.callback(args[0]);
        args = [];
      }
    } else if (CALLING_METHODS.has(name)) {
      if (args.length === 0) this.no();
      // The arguments are worked out before the first call.
      this.values(args.slice(1));
      this.callback(args[0]);
      args = [];
    } else if (!READ_METHODS.has(name) || (GIVES_AN_ITERATOR.has(name) && this.walked !== node)) this.no();
    this.values(args);
    return GIVES_AN_INDEX.has(name) ? "number" : GIVES_A_LIST.has(name) ? "list" : "any";
  }
}

// Whether a value of this kind is one the render made.
function isOwn(kind) {
  return kind === "own" || kind === "list";
}
