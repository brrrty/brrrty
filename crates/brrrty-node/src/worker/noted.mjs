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
  known = { names, cleared, tree: null };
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

// Whether the order of the entries of the `Map` or `Set` that `fn` knows as `name` can't show in what
// `fn` does: it asks for single entries or the size, sorts the entries as text, or does the same
// for each entry with nothing that another entry's turn sees. Anything not known to be so is not.
function orderFree(fn, name, insides) {
  const { tree } = namesReadBy(fn);
  if (tree === null) return false;
  const { found } = insides(fn);
  const entries = found.get(name);
  // Calls of a member: `x.name(...)`.
  const method = (node) => (node?.type === "CallExpression" && node.callee.type === "MemberExpression" && !node.callee.computed ? node.callee.property.name : null);
  const uses = (node, parents) => {
    if (node === null || typeof node !== "object") return true;
    if (Array.isArray(node)) return node.every((n) => uses(n, parents));
    if (node.type === "Identifier") return node.name !== name || free(node, parents);
    const up = [node, ...parents];
    return Object.entries(node).every(([key, value]) => {
      if (value === null || typeof value !== "object") return true;
      // Not a use: `x.name`, `{ name: 1 }`.
      if (key === "property" && !node.computed) return true;
      if (key === "key" && !node.computed && !node.shorthand) return true;
      return uses(value, up);
    });
  };
  // An expression that holds the entries in their order: how it is used.
  const list = (node, [parent, ...up]) => {
    if (parent.type === "ForOfStatement" && parent.right === node) {
      return eachAlone([parent.left, parent.body], found, insides, new Set([fn]));
    }
    if (parent.type === "SpreadElement" && up[0].type === "ArrayExpression" && up[0].elements.length === 1) return list(up[0], up.slice(1));
    if (parent.type === "CallExpression" && parent.callee.type === "MemberExpression" && parent.callee.object.name === "Array" && method(parent) === "from" && parent.arguments.length === 1) {
      return list(parent, up);
    }
    if (parent.type !== "MemberExpression" || parent.object !== node || parent.computed) return false;
    const does = parent.property.name;
    if (does === "length" || does === "size") return !["AssignmentExpression", "UpdateExpression"].includes(up[0].type);
    const call = up[0];
    if (call.type !== "CallExpression" || call.callee !== parent) return false;
    // Keys that are text are all different, so they have one order. Entries as text do too.
    if (["sort", "toSorted"].includes(does)) return call.arguments.length === 0 && [...entries.keys()].every((k) => typeof k === "string");
    if (["keys", "values", "entries"].includes(does)) return list(call, up.slice(1));
    if (!["map", "forEach"].includes(does) || call.arguments.length !== 1) return false;
    const [run] = call.arguments;
    // Its second and third parameters tell the entry's place.
    if (!["ArrowFunctionExpression", "FunctionExpression"].includes(run.type) || (run.params.length > 1 && node.type !== "Identifier") || run.params.length > 2) return false;
    if (run.params.some((q) => q.type === "RestElement") || !eachAlone([run], found, insides, new Set([fn]))) return false;
    if (does === "forEach") return true;
    // What each gave is in the entries' order: only waited for.
    const [all, wait, statement] = up.slice(1);
    return ["all", "allSettled"].includes(method(all)) && all.callee.object.name === "Promise" && wait.type === "AwaitExpression" && statement.type === "ExpressionStatement";
  };
  const free = (node, parents) => {
    const [parent, call, after] = parents;
    if (parent.type === "MemberExpression" && parent.object === node && !parent.computed) {
      const does = parent.property.name;
      if (does === "size") return true;
      if (call.type === "CallExpression" && call.callee === parent) {
        if (["get", "has", "delete", "clear"].includes(does)) return true;
        // They give the whole again.
        if (["set", "add"].includes(does)) return after.type === "ExpressionStatement";
      }
      // A `Map`'s `forEach` gives a value and its key.
      if (!["forEach", "keys", "values", "entries"].includes(does)) return false;
      // The values may be alike as text.
      if (does === "values" && utilTypes.isMap(entries) && ["sort", "toSorted"].includes(method(parents[5]))) return false;
    }
    return list(node, parents);
  };
  return uses(tree, []);
}

// What `fs` does to one file: the first argument says which.
const FILE_WORK_EACH = new Set("access copyFile existsSync accessSync copyFileSync mkdir mkdirSync readFile readFileSync rm rmSync stat statSync unlink unlinkSync writeFile writeFileSync".split(" "));
const WHOLE_MODULES = new Set(["path", "url", "crypto", "util"]);
const CHANGES_ITSELF = new Set("push unshift pop shift splice sort reverse fill copyWithin set add delete clear append write end emit next".split(" "));

// Whether code that runs once for each entry does nothing another entry's turn can see: it changes
// only what it declares, and calls only functions known not to do more. `within`: the functions
// looked at, one inside another.
function eachAlone(nodes, found, insides, within) {
  const own = new Set();
  const declare = (p) => {
    if (p === null) return;
    if (p.type === "Identifier") own.add(p.name);
    else if (p.type === "ObjectPattern") p.properties.forEach((q) => declare(q.type === "RestElement" ? q.argument : q.value));
    else if (p.type === "ArrayPattern") p.elements.forEach(declare);
    else if (p.type === "AssignmentPattern") declare(p.left);
    else if (p.type === "RestElement") declare(p.argument);
  };
  const each = (node, run) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach((n) => each(n, run));
    run(node);
    for (const key in node) if (typeof node[key] === "object") each(node[key], run);
  };
  each(nodes, (n) => {
    if (n.type === "VariableDeclarator") declare(n.id);
    if (n.params) n.params.forEach(declare);
    if (n.type === "FunctionDeclaration") declare(n.id);
  });
  // The same name inside and around: which one is meant isn't looked at.
  if ([...own].some((n) => found.has(n))) return false;
  const outer = (n) => (found.has(n) ? found.get(n) : ownDescriptor(globalThis, n)?.value);
  const rootOf = (n) => {
    while (n.type === "MemberExpression" || (n.type === "CallExpression" && n.callee.type === "MemberExpression")) n = n.type === "MemberExpression" ? n.object : n.callee.object;
    return n;
  };
  // Says which entry it is about.
  const tells = (node) => {
    let does = false;
    each(node, (n) => (does ||= n.type === "Identifier" && own.has(n.name)));
    return does;
  };
  const mayCall = (node) => {
    const { callee } = node;
    if (callee.type === "Identifier") {
      // One given to it may be anything, one it declares is looked at where it stands.
      if (own.has(callee.name)) return declared.has(callee.name);
      const value = outer(callee.name);
      if (typeof value !== "function") return false;
      if (isNodesOwn(value)) return ["String", "Number", "Boolean", "Array", "Object", "Date", "URL", "RegExp", "Error", "parseInt", "parseFloat", "encodeURIComponent", "encodeURI", "decodeURIComponent"].includes(callee.name);
      const { found: around, url } = insides(value);
      // It makes images from what it is given, and names their files after it.
      if (/\/node_modules\/(?:.*\/)?@11ty\/eleventy-img\//.test(url)) return node.arguments.some(tells);
      const { tree } = namesReadBy(value);
      if (tree === null || url.startsWith("node:") || url.includes("/node_modules/") || within.has(value)) return false;
      return eachAlone([tree], around, insides, new Set([...within, value]));
    }
    if (callee.type !== "MemberExpression" || callee.computed) return false;
    const does = callee.property.name;
    const root = rootOf(callee.object);
    // A value made here, or text.
    if (root.type !== "Identifier") return ["Literal", "TemplateLiteral", "ArrayExpression", "CallExpression", "NewExpression"].includes(root.type);
    if (own.has(root.name)) return !CHANGES_ITSELF.has(does) || made.has(root.name);
    if (["console", "JSON", "Math", "String", "Number", "Object", "Array", "Buffer", "Promise", "Date"].includes(root.name) && !found.has(root.name)) {
      return !["assign", "defineProperty", "defineProperties", "setPrototypeOf", "random", "now"].includes(does);
    }
    const value = outer(root.name);
    if (value === null || typeof value !== "object" && typeof value !== "function") return typeof value === "string";
    const is = (name) => value === requireHere(`node:${name}`) || (utilTypes.isModuleNamespaceObject(value) && value.default === requireHere(`node:${name}`));
    if (is("fs") || is("fs/promises")) return FILE_WORK_EACH.has(does) && (/^(?:mkdir|read|exists|stat|access)/.test(does) || (node.arguments.length > 0 && node.arguments.slice(does.startsWith("copy") ? 1 : 0, does.startsWith("copy") ? 2 : 1).every(tells)));
    return [...WHOLE_MODULES].some(is) && !/^random/.test(does);
  };
  // Functions declared here, and lists and objects made here.
  const declared = new Set();
  const made = new Set();
  each(nodes, (n) => {
    if (n.type === "FunctionDeclaration") declared.add(n.id.name);
    if (n.type !== "VariableDeclarator" || n.id.type !== "Identifier" || !n.init) return;
    if (["ArrowFunctionExpression", "FunctionExpression"].includes(n.init.type)) declared.add(n.id.name);
    // These give a new list, whatever they are called on.
    const does = n.init.type === "CallExpression" && n.init.callee.type === "MemberExpression" && !n.init.callee.computed ? n.init.callee.property.name : null;
    if (["ArrayExpression", "ObjectExpression", "NewExpression"].includes(n.init.type) || ["concat", "filter", "map", "slice", "split", "toSorted"].includes(does)) made.add(n.id.name);
  });
  // A function given by its name may be called: as if it were here, with what isn't known.
  const mayGive = (n) => n.type !== "Identifier" || own.has(n.name) || typeof outer(n.name) !== "function" || mayCall({ callee: n, arguments: [] });
  let alone = true;
  each(nodes, (n) => {
    if (!alone) return;
    if (n.type === "CallExpression") alone = mayCall(n) && n.arguments.every(mayGive);
    else if (n.type === "NewExpression") alone = n.callee.type === "Identifier" && ["Map", "Set", "Date", "URL", "Error", "Array", "RegExp"].includes(n.callee.name) && !own.has(n.callee.name);
    else if (n.type === "AssignmentExpression" || n.type === "UpdateExpression") {
      const to = n.left ?? n.argument;
      alone = to.type === "Identifier" ? own.has(to.name) : to.type === "MemberExpression" && to.object.type === "Identifier" && made.has(to.object.name);
    } else if ((n.type === "ForOfStatement" || n.type === "ForInStatement") && n.left.type !== "VariableDeclaration") alone = n.left.type === "Identifier" && own.has(n.left.name);
    else if (n.type === "UnaryExpression" && n.operator === "delete") alone = false;
    // They stop the turns that follow.
    else if (["TaggedTemplateExpression", "ImportExpression", "YieldExpression", "ThisExpression", "ThrowStatement", "BreakStatement"].includes(n.type)) alone = false;
  });
  // A `return` of the loop's own, not of a function in it, stops the turns that follow too.
  const returns = (node) => {
    if (node === null || typeof node !== "object") return false;
    if (Array.isArray(node)) return node.some(returns);
    if (/Function/.test(node.type)) return false;
    return node.type === "ReturnStatement" || Object.values(node).some(returns);
  };
  return alone && !returns(nodes);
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
      const property = GLOBALS_AT_START.has(name) && ownDescriptor(globalThis, name);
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
        const property = !found.has(name) && !GLOBALS_AT_START.has(name) && ownDescriptor(globalThis, name);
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

// The text of a value, as far as `budget` goes. `seen` numbers the objects, for cycles. `ordered`:
// the order of a `Map`'s or a `Set`'s entries counts.
function notedText(value, insides, seen, budget, depth, out, ordered = true) {
  if (budget.left-- <= 0 || depth > NOTED_DEPTH) return;
  if (typeof value === "function") value = standsFor.get(value) ?? value;
  if (value === null || (typeof value !== "object" && typeof value !== "function")) {
    out(`${typeof value}${typeof value === "string" ? JSON.stringify(value) : String(value)};`);
    return;
  }
  const keyed = !utilTypes.isProxy(value) && (utilTypes.isMap(value) || utilTypes.isSet(value));
  const at = seen.get(value);
  if (at !== undefined) return out(`@${at};${keyed && ordered ? entriesOf(value, insides, budget, depth).join() : ""}`);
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
        notedText(v, insides, seen, budget, depth + 1, out, !(utilTypes.isMap(v) || utilTypes.isSet(v)) || !orderFree(value, name, insides));
      }
    }
  } else if (utilTypes.isDate(value)) {
    out(`d${Date.prototype.getTime.call(value)}`);
  } else if (ArrayBuffer.isView(value)) {
    return out(`b${value.byteLength}:${Buffer.from(value.buffer, value.byteOffset, value.byteLength).toString("base64")};`);
  } else if (keyed) {
    const entries = entriesOf(value, insides, budget, depth);
    out(`m${value.size}(${(ordered ? entries : entries.sort()).join()}`);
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
    const property = ownDescriptor(value, key);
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

// Each entry of a `Map` or a `Set` as a hash, in their order.
function entriesOf(value, insides, budget, depth) {
  const entries = [];
  // Not by a method of a class of the site's.
  const each = utilTypes.isMap(value) ? Map.prototype.forEach : Set.prototype.forEach;
  each.call(value, (v, k) => {
    // By itself: the numbers of what others hold would follow the order.
    const seen = new Map([[value, 0]]);
    const hash = requireHere("node:crypto").createHash("sha256");
    for (const part of v === k ? [k] : [k, v]) notedText(part, insides, seen, budget, depth + 1, (text) => void hash.update(text));
    entries.push(hash.digest("hex"));
  });
  return entries;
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
      // The interlinker's prints the dead links it found, unless it is told to write them to a file.
      if (/\/node_modules\/(?:.*\/)?@photogabble\/eleventy-plugin-interlinker\//.test(url) && ["console", "none"].includes(found.get("opts")?.deadLinkReport)) return hashes;
      const budget = { left: NOTED_VALUES };
      for (const [name, value] of found) {
        if (of !== null && !of.some(([at, n]) => at === i && n === name)) continue;
        const hash = requireHere("node:crypto").createHash("sha256");
        const keyed = !utilTypes.isProxy(value) && (utilTypes.isMap(value) || utilTypes.isSet(value));
        notedText(value, insides, new Map(), budget, 0, (text) => void hash.update(text), !keyed || !orderFree(fn, name, insides));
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
