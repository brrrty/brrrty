// What an `eleventy.after` handler can reach of what the renders noted: a log, a list of urls, a
// registry of cards. Brrrty renders pages in parallel, and renders one again when it read content
// that wasn't ready, so such state may not be as 11ty's order leaves it, and a handler that writes
// it out writes another file than in 11ty. The order check compares what calls give, not what they
// leave. So what each handler reads from around it is noted before the pages render; where the
// renders changed it, the replays, which make the same calls in other orders, are asked for theirs
// (`Noted` in replay.rs). Where one has it otherwise, the handler runs all the same, with a warning:
// a pid or a timing differs in each of them too, and nothing tells that from the order.
//
// V8 knows what each name around a closure holds (`[[Scopes]]`); the function's text says which of
// them it reads. What a handler only passes to `console` changes no file, so it isn't looked at.

// How many values are looked at for one handler, and how deep. A longer value is compared as far as
// that, and by its length.
const NOTED_VALUES = 1000000;
const NOTED_DEPTH = 60;

// The handlers, as `{ event, fn }`: config.mjs adds to it.
const afterHandlers = [];
// What each held before the pages rendered, one map of name to hash per handler.
let notedBefore = null;
// What may not be as 11ty's order leaves it, as `{ event, fn, name }` each.
let afterUnsure = [];

// The parsed text of a function, or null.
function functionTree(src) {
  const acorn = acornParser();
  for (const text of acorn === null ? [] : [`(${src})`, `({${src}})`, `(class {${src}})`, `(class extends Object {${src}})`]) {
    try {
      return acorn.parse(text, { ecmaVersion: "latest", sourceType: "module" });
    } catch {
      // Another way to wrap it.
    }
  }
  return null;
}

// Methods that only make text or a number of a value, for what `console` is given.
const TELLING = new Set("at concat entries flat getTime includes indexOf join keys padEnd padStart repeat slice stringify toFixed toISOString toLocaleString toString trim values".split(" "));

// Whether an expression does nothing but read.
function onlyReads(node) {
  if (node === null || typeof node !== "object") return true;
  if (Array.isArray(node)) return node.every(onlyReads);
  if (["NewExpression", "AssignmentExpression", "UpdateExpression", "TaggedTemplateExpression", "AwaitExpression", "ImportExpression", "YieldExpression"].includes(node.type)) return false;
  if (node.type === "UnaryExpression" && node.operator === "delete") return false;
  if (node.type === "CallExpression") {
    const { callee } = node;
    const known =
      callee.type === "MemberExpression"
        ? !callee.computed && TELLING.has(callee.property.name) && onlyReads(callee.object)
        : ["String", "Number", "Boolean"].includes(callee.name);
    return known && onlyReads(node.arguments);
  }
  return Object.values(node).every((v) => typeof v !== "object" || onlyReads(v));
}

// The names `fn` reads that its own text doesn't declare, and more: a name declared inside it that
// is also one around it is looked up around it, which can only compare more. `cleared`: those it
// calls `clear()` on, which reads nothing where that is a Map's or a Set's own. Every name where the
// text can't be read.
const namesRead = new WeakMap();
function namesReadBy(fn) {
  let known = namesRead.get(fn);
  if (known !== undefined) return known;
  const names = new Set();
  const cleared = new Set();
  const required = new Set();
  known = { names, cleared, required, tree: null };
  namesRead.set(fn, known);
  const src = Function.prototype.toString.call(fn);
  const tree = functionTree(src);
  if (tree === null) {
    for (const [name] of src.matchAll(/[A-Za-z_$][\w$]*/g)) names.add(name);
    return known;
  }
  known.tree = tree;
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach(visit);
    if (node.type === "Identifier") return void names.add(node.name);
    if (node.type === "ExpressionStatement") {
      const e = node.expression;
      // `n = 0;` reads no `n`.
      if (e.type === "AssignmentExpression" && e.operator === "=" && e.left.type === "Identifier") return visit(e.right);
      const callee = e.type === "CallExpression" && e.arguments.length === 0 && e.callee.type === "MemberExpression" ? e.callee : null;
      if (callee !== null && !callee.computed && callee.property.name === "clear" && callee.object.type === "Identifier") {
        return void cleared.add(callee.object.name);
      }
    }
    if (node.type === "CallExpression" && node.callee.name === "require" && typeof node.arguments[0]?.value === "string") required.add(node.arguments[0].value);
    if (node.type === "CallExpression" && node.callee.type === "MemberExpression" && node.callee.object.name === "console" && onlyReads(node.arguments)) return;
    if (node.type === "MemberExpression") {
      // `global.log` and `global["log"]` are the name `log`.
      const key = !node.computed ? node.property.name : node.property.type === "Literal" ? String(node.property.value) : null;
      if (key !== null && ["globalThis", "global"].includes(node.object.name)) return void names.add(key);
      visit(node.object);
      if (node.computed) visit(node.property);
      return;
    }
    if ((node.type === "Property" || node.type === "MethodDefinition" || node.type === "PropertyDefinition") && !node.computed) return visit(node.value);
    for (const key in node) if (typeof node[key] === "object") visit(node[key]);
  };
  visit(tree);
  return known;
}

// Whether the order of `held`, the list, `Map` or `Set` that `fn` knows as `name`, can't show in what
// `fn` does: it asks for single entries or how many there are, or sorts a copy as text. Anything not
// known to be so is not.
function orderFree(fn, name, held) {
  const { tree } = namesReadBy(fn);
  if (tree === null) return false;
  const isText = (v) => typeof v === "string" || typeof v === "number";
  const called = (node, call) => call?.type === "CallExpression" && call.callee === node;
  // The nodes around one, from the inside out: whether it is a copy of the list that is only sorted.
  const sorted = (node, [parent, call, ...up], all) => {
    if (parent?.type === "SpreadElement" && call?.type === "ArrayExpression" && call.elements.length === 1) return sorted(call, up, all);
    if (parent?.type === "CallExpression" && parent.arguments.length === 1 && parent.arguments[0] === node && parent.callee.type === "MemberExpression" && parent.callee.object.name === "Array" && parent.callee.property.name === "from") {
      return sorted(parent, [call, ...up], all);
    }
    if (parent?.type !== "MemberExpression" || parent.object !== node || parent.computed || !called(parent, call) || call.arguments.length > 0) return false;
    const does = parent.property.name;
    if (does === "sort" || does === "toSorted") return entriesList(held, all).every(isText);
    // The keys of a `Map`, or its values.
    return node.type === "Identifier" && !Array.isArray(held) && ["keys", "values"].includes(does) && sorted(call, up, does);
  };
  const free = (node, parents) => {
    const [parent, call, after] = parents;
    if (parent.type === "MemberExpression" && parent.object === node && !parent.computed) {
      const does = parent.property.name;
      if (does === "size" || does === "length") return !["AssignmentExpression", "UpdateExpression"].includes(call.type);
      if (called(parent, call)) {
        if (["get", "has", "includes", "delete", "clear"].includes(does)) return true;
        // They give the whole again, or its length.
        if (["set", "add", "push"].includes(does)) return after.type === "ExpressionStatement";
      }
    }
    return sorted(node, parents, "keys");
  };
  // By its name at least once, and never as `global.name`, which isn't followed here.
  let named = false;
  const uses = (node, parents) => {
    if (node === null || typeof node !== "object") return true;
    if (Array.isArray(node)) return node.every((n) => uses(n, parents));
    if (node.type === "Identifier") {
      if (node.name !== name) return true;
      named = true;
      return free(node, parents);
    }
    if (node.type === "MemberExpression" && ["globalThis", "global"].includes(node.object.name)) return false;
    const up = [node, ...parents];
    return Object.entries(node).every(([key, value]) => {
      // Not a use: `x.name`, `{ name: 1 }`.
      if ((key === "property" || key === "key") && !node.computed && !node.shorthand) return true;
      return uses(value, up);
    });
  };
  return uses(tree, []) && named;
}

const isKeyed = (value) => !utilTypes.isProxy(value) && (utilTypes.isMap(value) || utilTypes.isSet(value));
const isListed = (value) => isKeyed(value) || (!utilTypes.isProxy(value) && Array.isArray(value));

// The values of a list or a `Set`, or the `keys` or the `values` of a `Map`: not by a method of a class
// of the site's.
function entriesList(held, all) {
  if (Array.isArray(held)) return Array.prototype.slice.call(held);
  const list = [];
  (utilTypes.isMap(held) ? Map : Set).prototype.forEach.call(held, (v, k) => void list.push(all === "keys" ? k : v));
  return list;
}

// What Node itself gives a site, which is no site's state and large: not looked into. Only the
// modules a config is likely to name; a function of another is known by its url.
let nodesOwn = null;
function isNodesOwn(value) {
  if (nodesOwn === null) {
    nodesOwn = new Set([globalThis, process, console, Buffer]);
    for (const name of ["assert", "buffer", "child_process", "crypto", "events", "fs", "fs/promises", "http", "https", "module", "os", "path", "perf_hooks", "stream", "timers", "url", "util", "worker_threads", "zlib"]) {
      try {
        nodesOwn.add(requireHere(`node:${name}`));
      } catch {
        // Not in this Node.
      }
    }
    for (const name of GLOBALS_AT_START) {
      const property = ownDescriptor(globalThis, name);
      if (property && typeof property.value === "function") nodesOwn.add(property.value).add(property.value.prototype);
    }
  }
  return nodesOwn.has(value);
}

// Calls `use` with a reader of functions' insides, or gives null without an inspector.
function withInsides(use) {
  let session;
  try {
    session = new InspectorSession();
    session.connect();
  } catch {
    return null;
  }
  // Answered before `post` returns, in the thread the session is for.
  const ask = (method, params) => {
    let reply = null;
    session.post(method, params, (e, r) => {
      reply = e ? null : r;
    });
    return reply;
  };
  const urls = new Map();
  try {
    session.on("Debugger.scriptParsed", (m) => urls.set(m.params.scriptId, m.params.url));
    ask("Debugger.enable");
    const own = (objectId) => ask("Runtime.getProperties", { objectId, ownProperties: true });
    // The value itself, not the inspector's account of it.
    const valueOf = (value) => {
      if (value.objectId) {
        ask("Runtime.callFunctionOn", { objectId: value.objectId, functionDeclaration: "function () { globalThis.__brrrtyValue = this; }" });
        return globalThis.__brrrtyValue;
      }
      return value.unserializableValue ?? value.value;
    };
    const looked = new Map();
    // The values around `fn` of the names it reads, or what it is bound to, and the file it is in.
    const insides = (fn) => {
      let known = looked.get(fn);
      if (known === undefined) looked.set(fn, (known = look(fn)));
      return known;
    };
    insides.looked = looked;
    const look = (fn) => {
      globalThis.__brrrtyFunction = fn;
      const { objectId } = ask("Runtime.evaluate", { expression: "globalThis.__brrrtyFunction" }).result;
      const inner = own(objectId).internalProperties;
      const location = inner.find((p) => p.name === "[[FunctionLocation]]")?.value.value;
      const url = location ? (urls.get(location.scriptId) ?? "") : "";
      const found = new Map();
      const bound = inner.filter((p) => ["[[TargetFunction]]", "[[BoundThis]]", "[[BoundArgs]]"].includes(p.name));
      for (const { name, value } of bound) if (value) found.set(name, valueOf(value));
      // Node's and the worker's own functions are no site's.
      if (bound.length > 0 || !location || url.startsWith("node:") || url.includes("brrrty-worker-source")) return { found, url };
      const { names, cleared, required } = namesReadBy(fn);
      const scopes = inner.find((p) => p.name === "[[Scopes]]");
      for (const { value: scope } of scopes ? own(scopes.value.objectId).result : []) {
        // The global object is the last, and large.
        if (!scope?.objectId || scope.description === "Global") break;
        for (const { name, value } of own(scope.objectId).result) {
          if (!(names.has(name) || cleared.has(name)) || found.has(name) || !value) continue;
          const held = valueOf(value);
          if (!names.has(name) && isKeyed(held) && !Object.hasOwn(held, "clear")) continue;
          found.set(name, held);
        }
      }
      // A module of the site's that it loads itself, once something has loaded it.
      const file = url.startsWith("file:") ? fileURLToPath(url) : url;
      for (const name of path.isAbsolute(file) ? required : []) {
        if (nodeModule.isBuiltin(name)) continue;
        try {
          const loaded = nodeModule._cache[createRequire(file).resolve(name)];
          if (loaded && !loaded.filename.includes("/node_modules/")) found.set(`require(${JSON.stringify(name)})`, loaded.exports);
        } catch {
          // It isn't there: the handler says so.
        }
      }
      // What no scope declares may be on the global object: `log = []`, `global.log`.
      for (const name of names) {
        const property = !found.has(name) && !GLOBALS_AT_START.has(name) && ownDescriptor(globalThis, name);
        if (property && "value" in property) found.set(name, property.value);
      }
      return { found, url };
    };
    return use(insides);
  } catch (e) {
    if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: what the after handlers read can't be looked at: ${e?.stack}\n`);
    return null;
  } finally {
    delete globalThis.__brrrtyFunction;
    delete globalThis.__brrrtyValue;
    try {
      session.disconnect();
    } catch {
      // Nothing to disconnect.
    }
  }
}

// Whether Node keeps something outside JavaScript for an object: a child process, a timer, a socket.
// Another process has another, whatever the order.
function isHeld(value, proto, insides) {
  const made = proto === null || isNodesOwn(proto) ? undefined : ownDescriptor(proto, "constructor")?.value;
  if (typeof made !== "function" || made.prototype !== proto) return false;
  const { EventEmitter } = requireHere("node:events");
  if (made === EventEmitter || !insides(made).url.startsWith("node:")) return false;
  return value instanceof EventEmitter || ["Timeout", "Immediate"].includes(made.name);
}

// Gives a value to `to.out` as text that is the same for the same value, as far as `to.left` goes.
// `seen` has the path each object was first met at, and whether its order counted there (`ordered`).
function notedText(value, insides, seen, to, depth, at, ordered = true) {
  const { out } = to;
  if (to.left-- <= 0 || depth > NOTED_DEPTH) return out("cut;");
  if (typeof value === "function") value = standsFor.get(value) ?? value;
  if (value === null || (typeof value !== "object" && typeof value !== "function")) {
    return out(`${JSON.stringify(`${value === null ? "null" : typeof value}:${Object.is(value, -0) ? "-0" : String(value)}`)};`);
  }
  const before = seen.get(value);
  if (before !== undefined) {
    out(`at ${JSON.stringify(before.at)};`);
    if (ordered && !before.ordered) {
      before.ordered = true;
      entriesOf(value, insides, to, depth, true);
    }
    return;
  }
  // A proxy is Brrrty's stand-in for the config or for a value a call was given.
  if (utilTypes.isProxy(value) || isNodesOwn(value)) return out("own;");
  if (value instanceof nodeModule) return notedText(value.exports, insides, seen, to, depth + 1, at);
  const proto = Object.getPrototypeOf(value);
  if (typeof value !== "function" && isHeld(value, proto, insides)) return out("held;");
  const listed = isListed(value);
  seen.set(value, { at, ordered: ordered || !listed });
  const part = (key, v, freely = true) => {
    out(`${JSON.stringify(key)}:`);
    notedText(v, insides, seen, to, depth + 1, `${at}/${key}`, freely);
  };
  if (ArrayBuffer.isView(value)) {
    out(`bytes ${value.byteLength} `);
    out(Buffer.from(value.buffer, value.byteOffset, value.byteLength));
    return out(";");
  }
  const inOrder = Array.isArray(value) && ordered;
  if (typeof value === "function") {
    const { found, url } = insides(value);
    out("function{");
    if (url.startsWith("node:")) return out("}");
    // A package's functions keep caches of their own.
    if (!url.includes("/node_modules/")) {
      for (const [name, v] of found) part(`(${name})`, v, !isListed(v) || !orderFree(value, name, v));
    }
  } else if (utilTypes.isDate(value)) {
    out(`date ${Date.prototype.getTime.call(value)}{`);
  } else if (listed && !inOrder) {
    entriesOf(value, insides, to, depth, ordered);
    out("{");
  } else out(inOrder ? `array ${value.length}{` : "object{");
  // The methods of the site's own classes.
  if (proto !== null && !isNodesOwn(proto)) part("(prototype)", proto);
  for (const key of Object.getOwnPropertyNames(value)) {
    if (to.left <= 0) break;
    const property = ownDescriptor(value, key);
    // A function's own `length`, `name` and `prototype` are no state, but a class' methods read some.
    if (!property || (typeof value === "function" && ["length", "name", "arguments", "caller"].includes(key))) continue;
    if (key === "constructor" || (Array.isArray(value) && (key === "length" || (!inOrder && /^\d+$/.test(key))))) continue;
    // A getter isn't run: what it reads is looked at.
    if ("value" in property) part(key, property.value);
    else if (property.get) part(key, property.get);
  }
  out("}");
}

// The same for the entries of a list, a `Map` or a `Set`, each by itself: where what others hold was
// first met would follow the order.
function entriesOf(value, insides, to, depth, ordered) {
  const values = utilTypes.isMap(value) ? entriesList(value, "values") : null;
  const { out } = to;
  const entries = entriesList(value, "keys").map((k, i) => {
    const seen = new Map([[value, { at: "", ordered: true }]]);
    const hash = nodeCrypto.createHash("sha256");
    to.out = (text) => void hash.update(text);
    notedText(k, insides, seen, to, depth + 1, "(key)");
    if (values !== null) notedText(values[i], insides, seen, to, depth + 1, "(value)");
    return hash.digest("hex");
  });
  to.out = out;
  out(`entries ${entries.length} ${(ordered ? entries : entries.sort()).join()};`);
}

// What each handler reads from around it now, one map of name to hash per handler, or null where
// that can't be looked at. Of those in `of` (`[handler, name]`) only, if given.
function noteHandlers(of = null) {
  return withInsides((insides) => {
    let values = 0;
    const noted = afterHandlers.map(({ fn }, i) => {
      const hashes = new Map();
      if (of !== null && !of.some(([at]) => at === i)) return hashes;
      const { found, url } = insides(fn);
      // eleventy-img's own handler only logs how many images it made.
      if (/\/node_modules\/(?:.*\/)?@11ty\/eleventy-img\//.test(url)) return hashes;
      // The interlinker's prints the dead links it found, unless it is told to write them to a file.
      if (/\/node_modules\/(?:.*\/)?@photogabble\/eleventy-plugin-interlinker\//.test(url) && ["console", "none"].includes(found.get("opts")?.deadLinkReport)) return hashes;
      const to = { left: NOTED_VALUES, out: null };
      for (const [name, value] of found) {
        if (of !== null && !of.some(([at, n]) => at === i && n === name)) continue;
        const hash = nodeCrypto.createHash("sha256");
        to.out = (text) => void hash.update(text);
        notedText(value, insides, new Map(), to, 0, "", !isListed(value) || !orderFree(fn, name, value));
        hashes.set(name, hash.digest("hex"));
      }
      values += NOTED_VALUES - to.left;
      return hashes;
    });
    if (process.env.BRRRTY_JS_TRACE) {
      process.stderr.write(`note: what the after handlers read was looked at (${REPLAY_ROLE ? "replay" : "worker"}): ${values} values, ${insides.looked.size} functions\n`);
    }
    return noted;
  });
}

// Before the pages render.
function noteBeforeRenders() {
  if (afterHandlers.length > 0) notedBefore = noteHandlers();
}

// What the handlers read that the renders changed, as `[handler, name, hash]`; in a replay, `of`'s
// as they are there. Empty where that can't be looked at.
async function notedNow(of) {
  if (afterHandlers.length === 0) return [];
  await filesWritten();
  const now = noteHandlers(of ?? null) ?? [];
  return now.flatMap((hashes, i) => [...hashes].filter(([name, hash]) => of !== undefined || notedBefore?.[i]?.get(name) !== hash).map(([name, hash]) => [i, name, hash]));
}

// `of`: `[handler, name, place]` each. They run with a warning. Gives the places, which are looked up
// where `place` is null: that takes the inspector a while where much code is loaded.
function unsureAfter(of) {
  const placeOf = (i) => placeText(afterHandlers[i]?.fn).slice(2, -1);
  const all = of.map(([i, name, place]) => ({ i, name, place: place ?? placeOf(i) }));
  afterUnsure = all.filter(({ i }) => i < afterHandlers.length).map(({ i, name, place }) => ({ event: afterHandlers[i].event, name, place }));
  return all.map(({ place }) => place);
}

// One text for all of them, however many there are, or undefined.
function unsureText() {
  if (afterUnsure.length === 0) return undefined;
  const all = (list) => [...new Set(list)].join(", ");
  const at = all(afterUnsure.map(({ place }) => place).filter(Boolean));
  return `${afterUnsure[0].event} handler${at === "" ? "" : ` (${at})`} reads ${all(afterUnsure.map(({ name }) => `\`${name}\``))}`;
}

const GLOBALS_AT_START = new Set(Object.getOwnPropertyNames(globalThis));
