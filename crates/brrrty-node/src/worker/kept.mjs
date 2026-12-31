// Functions that read a file the first time a key is asked for, and keep what they made of it in a `Map`:
//   if (!cache.has(name)) cache.set(name, readFileSync(`icons/${name}.svg`, "utf8").trim());
//   return cache.get(name).replace("<svg ", "<svg class=icon ");
// Such a function gives the same for the same arguments as long as
// - nothing else uses the `Map`, and what is kept under a key follows from that key alone. That is
//   proven from the text here, for one statement (the `if` above); pure.mjs then proves the rest of the
//   function as it does any other;
// - the files it reads are the same all through the build. No text says that, so each is looked at
//   once it is read, and again when the pages' calls are over.

const { has: mapHas, set: mapSet, get: mapGet, keys: mapKeys } = Map.prototype;

// The methods that give a text, called on one, with literals and other texts.
const TEXT_METHODS = new Set(["trim", "trimStart", "trimEnd", "replace", "replaceAll", "slice", "substring", "toLowerCase", "toUpperCase"]);
const TEXT_ENCODINGS = new Set(["utf8", "utf-8", "latin1", "ascii", "base64", "hex"]);
const DIGESTS = new Set(["hex", "base64", "base64url"]);

// The statement of `src`, a function's text, that fills the `Map`, or null when there is none it can
// follow: `{ map, at, src, uses, names }`. `at` is which parameter the key is, `src` the text without it. `names` are the names
// from outside it reads, each with what it takes it for: "const" (a text or the like), "readFileSync",
// "existsSync", "createHash", or "fs". `uses` is how often the function names the `Map`.
function fillOf(acorn, src) {
  let fn;
  try {
    const { body } = acorn.parse(`(${src}\n)`, SCRIPT);
    if (body.length !== 1 || body[0].type !== "ExpressionStatement") return null;
    fn = body[0].expression;
  } catch {
    return null;
  }
  if ((fn.type !== "FunctionExpression" && fn.type !== "ArrowFunctionExpression") || fn.async || fn.generator || fn.body.type !== "BlockStatement") return null;
  const { given } = usesIn(fn);
  const once = (name) => given.get(name) === 1;
  // `map.method(key, ...)`.
  const asks = (node, method, args) =>
    node?.type === "CallExpression" && !node.optional && node.callee.type === "MemberExpression" && !node.callee.computed && !node.callee.optional &&
    node.callee.object.type === "Identifier" && node.callee.property.name === method && node.arguments.length === args && node.arguments[0].type === "Identifier";
  const isFill = (s) => s.type === "IfStatement" && !s.alternate && s.test.type === "UnaryExpression" && s.test.operator === "!" && asks(s.test.argument, "has", 1);
  const fill = fn.body.body.find(isFill);
  if (fill === undefined) return null;
  const map = fill.test.argument.callee.object.name;
  const key = fill.test.argument.arguments[0].name;
  // The key is what the call was given, all through the function.
  const isKey = (p) => (p.type === "Identifier" ? p.name === key : p.type === "AssignmentPattern" && p.right.type === "Literal" && p.left.name === key);
  const at = fn.params.findIndex(isKey);
  if (given.has(map) || !once(key) || at < 0) return null;

  const names = new Map();
  const outside = (name, as) => {
    if (name === map || given.has(name) || (names.has(name) && names.get(name) !== as)) return false;
    names.set(name, as);
    return true;
  };
  const locals = new Map();
  // Which of Node's functions a call is of. `names` says how that has to be so.
  const builtIn = (callee) => {
    if (callee.type === "Identifier") return ["readFileSync", "existsSync", "createHash"].includes(callee.name) && outside(callee.name, callee.name) ? callee.name : null;
    if (callee.type !== "MemberExpression" || callee.computed || callee.optional || callee.object.type !== "Identifier" || callee.object.name !== "fs") return null;
    const { name } = callee.property;
    return ["readFileSync", "existsSync"].includes(name) && outside("fs", "fs") ? name : null;
  };
  const isText = (node, among) => node?.type === "Literal" && typeof node.value === "string" && (among === undefined || among.has(node.value));
  // What `node` gives, when that follows from the key alone: "text", "bytes" (a file's), "hash" (one
  // being made), "key", "plain" (any other value that is no object), or null when it isn't followed.
  // `-0` and `0` are one key of a `Map`, so the key may only be put in a text, which says `0` for both.
  const isPlain = (kind) => kind === "text" || kind === "plain";
  const kindOf = (node) => {
    switch (node.type) {
      case "Literal":
        if (node.regex || node.bigint) return null;
        return typeof node.value === "string" ? "text" : "plain";
      case "TemplateLiteral":
        return node.expressions.every((e) => ["text", "plain", "key"].includes(kindOf(e))) ? "text" : null;
      case "Identifier":
        if (node.name === key) return "key";
        if (locals.has(node.name)) return locals.get(node.name);
        return node.name === "undefined" || outside(node.name, "const") ? "plain" : null;
      case "UnaryExpression": {
        const kind = kindOf(node.argument);
        return (node.operator === "!" && kind !== null) || (node.operator === "-" && node.argument.type === "Literal" && kind === "plain") ? "plain" : null;
      }
      case "BinaryExpression": {
        const kinds = [kindOf(node.left), kindOf(node.right)];
        if (kinds.includes(null)) return null;
        if (node.operator === "+") return kinds.includes("text") && kinds.every((k) => isPlain(k) || k === "key") ? "text" : null;
        return node.operator === "===" || node.operator === "!==" ? "plain" : null;
      }
      case "LogicalExpression":
      case "ConditionalExpression": {
        const [a, b] = node.type === "LogicalExpression" ? [kindOf(node.left), kindOf(node.right)] : [kindOf(node.consequent), kindOf(node.alternate)];
        if (node.type === "ConditionalExpression" && kindOf(node.test) === null) return null;
        if (a === "text" && b === "text") return "text";
        return isPlain(a) && isPlain(b) ? "plain" : null;
      }
      case "CallExpression":
        return node.optional ? null : callOf(node);
      default:
        return null;
    }
  };
  const callOf = ({ callee, arguments: args }) => {
    if (args.some((a) => a.type === "SpreadElement")) return null;
    const called = builtIn(callee);
    if (called === "createHash") return args.length === 1 && isText(args[0]) ? "hash" : null;
    if (called !== null) {
      if (args.length === 0 || !isPlain(kindOf(args[0]))) return null;
      if (called === "existsSync") return args.length === 1 ? "plain" : null;
      if (args.length === 1) return "bytes";
      const [, how] = args;
      const encoding = how.type === "ObjectExpression" && how.properties.length === 1 && how.properties[0].type === "Property" && !how.properties[0].computed && how.properties[0].key.name === "encoding" ? how.properties[0].value : how;
      return args.length === 2 && isText(encoding, TEXT_ENCODINGS) ? "text" : null;
    }
    if (callee.type !== "MemberExpression" || callee.computed || callee.optional) return null;
    const on = kindOf(callee.object);
    const { name } = callee.property;
    if (on === "text") {
      const plain = (a) => (a.type === "Literal" && a.regex !== undefined) || isPlain(kindOf(a));
      return TEXT_METHODS.has(name) && args.every(plain) ? "text" : null;
    }
    if (on === "bytes") return name === "toString" && (args.length === 0 || (args.length === 1 && isText(args[0], TEXT_ENCODINGS))) ? "text" : null;
    if (on !== "hash") return null;
    if (name === "update") return args.length === 1 && ["text", "bytes"].includes(kindOf(args[0])) ? "hash" : null;
    return name === "digest" && args.length === 1 && isText(args[0], DIGESTS) ? "text" : null;
  };
  // `throw new Error(...)`: nothing is kept then, and the next call starts anew.
  const throws = (s) => {
    if (s.type === "BlockStatement") return s.body.length === 1 && throws(s.body[0]);
    return s.type === "ThrowStatement" && s.argument.type === "NewExpression" && s.argument.callee.name === "Error" && !given.has("Error") && s.argument.arguments.every((a) => kindOf(a) !== null);
  };
  const steps = fill.consequent.type === "BlockStatement" ? [...fill.consequent.body] : [fill.consequent];
  const last = steps.pop();
  for (const s of steps) {
    if (s.type === "VariableDeclaration" && s.kind !== "var") {
      for (const { id, init } of s.declarations) {
        const kind = id.type === "Identifier" && init && once(id.name) ? kindOf(init) : null;
        // (The hash and the bytes are objects, which another name could change.)
        if (!isPlain(kind) && kind !== "bytes") return null;
        locals.set(id.name, kind);
      }
    } else if (!(s.type === "IfStatement" && !s.alternate && kindOf(s.test) !== null && throws(s.consequent))) return null;
  }
  const keeps = last?.type === "ExpressionStatement" ? last.expression : null;
  if (!asks(keeps, "set", 2) || keeps.callee.object.name !== map || keeps.arguments[0].name !== key || kindOf(keeps.arguments[1]) !== "text") return null;
  // A name it uses before that is declared further down has no value yet, and throws: always.

  // All else the function does with the `Map` is to get what was kept under the key, after that.
  let uses = 2;
  const getsOnly = (node, hoisted) => {
    if (node === fill) return true;
    if (asks(node, "get", 1) && node.callee.object.name === map) {
      uses++;
      return node.arguments[0].name === key && node.start > fill.end && !hoisted;
    }
    if (node.type === "Identifier" && node.name === map) return false;
    return childNodes(node).every((c) => getsOnly(c, hoisted || node.type === "FunctionDeclaration"));
  };
  if (!getsOnly(fn.body, false)) return null;
  // (Less the parenthesis put before it.)
  const [from, to] = [fill.start - 1, fill.end - 1];
  return { map, at, uses, names, src: `${src.slice(0, from)};${src.slice(from, to).replace(/[^\n\r\u2028\u2029]/g, " ")}${src.slice(to)}` };
}

// Whether a name from outside holds what `fillOf` took it for. `noted`: the worker sees the files that
// function is asked for.
function holdsWhat(as, value, how) {
  if (as === "const") return how.kind === "const" && value === undefined;
  if (how.kind !== "const" && how.kind !== "import") return false;
  if (as === "createHash") return value === nodeCrypto.createHash;
  if (as === "fs") return value === fs || (utilTypes.isModuleNamespaceObject(value) && value.default === fs);
  return value === fs[as] && readsNoted.has(value);
}

// The functions of `fs` that tell `note` of main.mjs which file they are asked for.
const readsNoted = new WeakSet();

// The `Map` that `fn` keeps what it reads in, once that is proven: `{ map, src, name, holder, key }`, or
// null. `holder` is the part of the script that declares the `Map`: every function with this text that
// shares the `Map` has to mean the same by its other names too, so those are declared there or further
// out.
function keptAround(fn) {
  const acorn = acornParser();
  if (acorn === null) return null;
  const text = Function.prototype.toString.call(fn);
  const fill = fillOf(acorn, text);
  if (fill === null) return null;
  if (![mapHas, mapSet, mapGet].every(isBuiltIn) || Map.prototype.has !== mapHas || Map.prototype.set !== mapSet || Map.prototype.get !== mapGet) return null;
  return lookAround(fn, new Set([fill.map, ...fill.names.keys()]), ({ held, declared, script }) => {
    const how = declared.get(fill.map);
    const map = held.get(fill.map);
    if (how.kind !== "const" || !utilTypes.isMap(map) || Object.getPrototypeOf(map) !== Map.prototype) return null;
    if (Reflect.ownKeys(map).length > 0 && !keptIn.has(map)) return null;
    for (const [name, as] of fill.names) {
      const its = declared.get(name);
      if (!holdsWhat(as, held.get(name), its) || !encloses(its.holder, how.holder)) return null;
    }
    // Nothing else in the file names it, and no other file can.
    if (script.tree.body.some((s) => s.type === "ExportNamedDeclaration" && s.declaration && encloses(s, how.init))) return null;
    const count = (node) => (node.type === "Identifier" && node.name === fill.map ? 1 : 0) + childNodes(node).reduce((n, c) => n + count(c), 0);
    if (count(script.tree) !== fill.uses + 1) return null;
    return { map, name: fill.map, src: fill.src, holder: how.holder, key: fill.at };
  });
}

// --- The files behind what is kept. ---

// By `Map`: `{ unsure, unseen }`. `unsure`: something in it may not be what another order of the calls
// would have kept. `unseen`: the keys kept before the `Map` was watched.
const keptIn = new WeakMap();
// By function that is proven, those of it and of its helpers.
const mapsKeptBy = new WeakMap();
// What each file was when it was read, by path: they are to be the same when the calls are over.
const filesRelied = new Map();
// The files asked for since a `Map` had no value for a key, until it gets one.
let filesAsked = null;
// More than one key can need. (A call that threw leaves the list open.)
const MOST_ASKED = 64;
// When this process began, before any of the site's code: a file changed since may be the build's.
const BEGAN = BigInt(Math.floor(performance.timeOrigin)) * 1000000n;
const SECOND = 1000000000n;

// `note` of main.mjs, for each file the site's code asks for; `null` is what isn't a path.
function noteAsked(file) {
  if (filesAsked !== null && filesAsked.length <= MOST_ASKED) filesAsked.push(file);
}

const statsBig = { bigint: true, throwIfNoEntry: false };

// What tells whether a file is still as it was: for a link, of the link too.
function stampOf(file) {
  const seen = [lstatRaw(file, statsBig), statFollowed(file, statsBig)];
  if (seen.includes(undefined)) return "missing";
  return seen.map((s) => `${s.dev} ${s.ino} ${s.size} ${s.mtimeNs} ${s.ctimeNs}`).join();
}

// Whether this build can't have changed the file yet. One that isn't there could have been until
// now, which the nearest folder that is there tells.
function isUntouched(file) {
  const seen = [lstatRaw(file, statsBig), statFollowed(file, statsBig)];
  for (let at = file; seen.at(-1) === undefined; ) {
    const up = path.dirname(at);
    if (up === at) return false;
    at = up;
    seen.push(statFollowed(at, statsBig));
  }
  // Some file systems count whole seconds, or two.
  const old = ({ ctimeNs }) => (ctimeNs % SECOND === 0n ? ctimeNs + 2n * SECOND : ctimeNs) < BEGAN;
  return seen.every((s) => s === undefined || old(s));
}

// Whether the files in `asked` are for certain the same in the whole build. If so, they are relied on.
function areSettled(asked) {
  if (asked.length > MOST_ASKED || asked.includes(null)) return false;
  // What they were asked by has to be what tells of them, and from the folder it takes them to be in.
  if (!readsNoted.has(fs.readFileSync) || !readsNoted.has(fs.existsSync) || process.cwd() !== root) return false;
  try {
    const output = realPathOf(path.resolve(root, outputFolder()));
    return asked.every((file) => {
      if (within(file, output) || within(realPathOf(file), output)) return false;
      if (!isUntouched(file)) return false;
      if (!filesRelied.has(file)) filesRelied.set(file, stampOf(file));
      return true;
    });
  } catch {
    return false;
  }
}

// The path without links, as far as it is there.
function realPathOf(file) {
  try {
    return realpathRaw(file);
  } catch {
    const up = path.dirname(file);
    return up === file ? file : path.join(realPathOf(up), path.basename(file));
  }
}

// The build's output folder. Set by main.mjs.
let outputFolder = () => "_site";

// Watches what `keeper`, whose parameter `key` is the `Map`'s key, keeps in `map` from here on. The
// `Map` gets methods of its own for that, which only `keeper` can see.
function watchKept(keeper, map, key) {
  let state = keptIn.get(map);
  if (state !== undefined) return state;
  state = { unsure: false, unseen: new Set(mapKeys.call(map)) };
  keptIn.set(map, state);
  // A key that was kept before: whether its files are settled shows when it is made again, by the
  // function itself, which does nothing else. What it kept is put back whatever comes of that.
  const makeAgain = (k) => {
    const before = mapGet.call(map, k);
    const { paused } = fileMisses;
    fileMisses.paused = true;
    map.delete(k);
    try {
      keeper(...Array(key), k);
    } catch {
      // It may well need its other arguments, once the key has its value.
    } finally {
      fileMisses.paused = paused;
      filesAsked = null;
    }
    if (mapGet.call(map, k) !== before) state.unsure = true;
    mapSet.call(map, k, before);
  };
  const own = {
    has(k) {
      if (state.unseen.delete(k)) makeAgain(k);
      if (mapHas.call(map, k)) return true;
      filesAsked = [];
      return false;
    },
    set(k, value) {
      // (An object is another key each time, and may hold something else by then.)
      if (filesAsked === null || (k !== null && (typeof k === "object" || typeof k === "function")) || !areSettled(filesAsked)) state.unsure = true;
      filesAsked = null;
      return mapSet.call(map, k, value);
    },
  };
  for (const name of ["has", "set"]) Object.defineProperty(map, name, { value: own[name], configurable: true, writable: true });
  return state;
}

// Whether `fn` keeps what it reads from files, going by the proof.
keepsFiles = (fn) => mapsKeptBy.has(fn);

// Whether something `fn` has kept so far may follow the order of the calls: the proof then says nothing.
keptUnsure = (fn) => mapsKeptBy.get(fn)?.some((state) => state.unsure) === true;

watchesKept = (fn, keeps) => {
  mapsKeptBy.set(fn, keeps.map(([keeper, { map, key }]) => watchKept(keeper, map, key)));
};

// The first file relied on that isn't as it was, if there is one.
function reliedChanged() {
  for (const [file, stamp] of filesRelied) {
    let now = null;
    try {
      now = stampOf(file);
    } catch {
      // It can't be looked at any more.
    }
    if (now !== stamp) return file;
  }
  return undefined;
}
