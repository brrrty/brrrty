// What an `eleventy.after` handler can reach of what the renders noted: a log, a list of urls, a
// registry of cards. Brrrty renders pages in parallel, and renders one again when it read content
// that wasn't ready, so such state may not be as 11ty's order leaves it, and a handler that writes
// it out writes another file than in 11ty. The order check compares what calls give, not what they
// leave. So what each handler reads from around it is noted before the pages render; where the
// renders changed it, the replays, which make the same calls in other orders, are asked for theirs.
// The same everywhere: no order shows. Otherwise the pages are rendered one at a time, in 11ty's
// order, and where even that doesn't settle it the handler isn't run (see `Noted` in replay.rs).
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
// The handler that must not run, and why: `{ event, fn, name }`.
let afterRefused = null;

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
  known = { names, cleared };
  namesRead.set(fn, known);
  const src = Function.prototype.toString.call(fn);
  const tree = functionTree(src);
  if (tree === null) {
    for (const [name] of src.matchAll(/[A-Za-z_$][\w$]*/g)) names.add(name);
    return known;
  }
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
    for (const name of Object.getOwnPropertyNames(globalThis)) {
      const property = GLOBALS_AT_START.has(name) && Object.getOwnPropertyDescriptor(globalThis, name);
      if (property && typeof property.value === "function") nodesOwn.add(property.value).add(property.value.prototype);
    }
  }
  return nodesOwn.has(value);
}

// Calls `use` with a reader of functions' insides, or does nothing without an inspector.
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
    let env;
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
      const { names, cleared } = namesReadBy(fn);
      const scopes = inner.find((p) => p.name === "[[Scopes]]");
      for (const { value: scope } of scopes ? own(scopes.value.objectId).result : []) {
        // The global object is the last, and large.
        if (!scope?.objectId || scope.description === "Global") break;
        for (const { name, value } of own(scope.objectId).result) {
          if (!(names.has(name) || cleared.has(name)) || found.has(name) || !value) continue;
          const held = valueOf(value);
          if (!names.has(name) && (utilTypes.isMap(held) || utilTypes.isSet(held)) && !Object.hasOwn(held, "clear")) continue;
          found.set(name, held);
        }
      }
      // What no scope declares may be on the global object: `log = []`, `global.log`.
      for (const name of names) {
        const property = !found.has(name) && !GLOBALS_AT_START.has(name) && Object.getOwnPropertyDescriptor(globalThis, name);
        if (property && "value" in property) found.set(name, property.value);
      }
      // The variables named so are Brrrty's, and a replay has others.
      if (names.has("process") && !found.has("process")) {
        env ??= Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("BRRRTY_")).sort());
        found.set("process.env", env);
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

// The text of a value, as far as `budget` goes. `seen` numbers the objects, for cycles.
function notedText(value, insides, seen, budget, depth, out) {
  if (budget.left-- <= 0 || depth > NOTED_DEPTH) return;
  if (value === null || (typeof value !== "object" && typeof value !== "function")) {
    out(`${typeof value}${typeof value === "string" ? JSON.stringify(value) : String(value)};`);
    return;
  }
  const at = seen.get(value);
  if (at !== undefined) return out(`@${at};`);
  seen.set(value, seen.size);
  const into = (v) => notedText(v, insides, seen, budget, depth + 1, out);
  // A proxy is Brrrty's stand-in for the config or for a value a call was given.
  if (utilTypes.isProxy(value) || isNodesOwn(value)) return out("p;");
  if (value instanceof nodeModule) return into(value.exports);
  if (typeof value === "function") {
    const { found, url } = insides(value);
    out("f(");
    if (url.startsWith("node:")) return;
    // A package's functions keep caches of their own.
    if (!url.includes("/node_modules/")) {
      for (const [name, v] of found) {
        out(`${name}=`);
        into(v);
      }
    }
  } else if (utilTypes.isDate(value)) {
    out(`d${Date.prototype.getTime.call(value)}`);
  } else if (ArrayBuffer.isView(value)) {
    return out(`b${value.byteLength}:${Buffer.from(value.buffer, value.byteOffset, value.byteLength).toString("base64")};`);
  } else if (utilTypes.isMap(value) || utilTypes.isSet(value)) {
    out(`m${value.size}(`);
    // Not by a method of a class of the site's.
    const each = utilTypes.isMap(value) ? Map.prototype.forEach : Set.prototype.forEach;
    each.call(value, (v, k) => {
      into(k);
      if (v !== k) into(v);
    });
  } else {
    out(Array.isArray(value) ? `a${value.length}(` : "o(");
  }
  // The methods of the site's own classes.
  const proto = Object.getPrototypeOf(value);
  if (proto !== null && !isNodesOwn(proto)) {
    out("^");
    into(proto);
  }
  for (const key of Object.getOwnPropertyNames(value)) {
    if (budget.left <= 0) break;
    const property = Object.getOwnPropertyDescriptor(value, key);
    // A function's own `length`, `name` and `prototype` are no state, but a class' methods read some.
    if (!property || (typeof value === "function" && ["length", "name", "arguments", "caller"].includes(key))) continue;
    if (key === "constructor" || (Array.isArray(value) && key === "length")) continue;
    out(`${key}:`);
    // A getter isn't run: what it reads is looked at.
    if ("value" in property) into(property.value);
    else if (property.get) into(property.get);
  }
  out(")");
}

// What each handler reads from around it now, one map of name to hash per handler. Of those in `of`
// (`[handler, name]`) only, if given.
function noteHandlers(of = null) {
  return withInsides((insides) => {
    let values = 0;
    const noted = afterHandlers.map(({ fn }, i) => {
      const hashes = new Map();
      if (of !== null && !of.some(([at]) => at === i)) return hashes;
      const { found, url } = insides(fn);
      // eleventy-img's own handler only logs how many images it made.
      if (/\/node_modules\/(?:.*\/)?@11ty\/eleventy-img\//.test(url)) return hashes;
      const budget = { left: NOTED_VALUES };
      for (const [name, value] of found) {
        if (of !== null && !of.some(([at, n]) => at === i && n === name)) continue;
        const hash = requireHere("node:crypto").createHash("sha256");
        notedText(value, insides, new Map(), budget, 0, (text) => void hash.update(text));
        hashes.set(name, hash.digest("hex"));
      }
      values += NOTED_VALUES - budget.left;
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
// as they are there.
async function notedNow(of) {
  if (afterHandlers.length === 0) return [];
  await filesWritten();
  const now = noteHandlers(of ?? null);
  // Nothing is known of any: none may run.
  if (now === null) return afterHandlers.map((_, i) => [i, "what is around it", "unknown"]);
  return now.flatMap((hashes, i) => [...hashes].filter(([name, hash]) => of !== undefined || notedBefore?.[i]?.get(name) !== hash).map(([name, hash]) => [i, name, hash]));
}

// The handler must not run: what it reads isn't known to be as in 11ty.
function refuseAfter(i, name) {
  afterRefused = { ...afterHandlers[i], name };
}

const GLOBALS_AT_START = new Set(Object.getOwnPropertyNames(globalThis));
