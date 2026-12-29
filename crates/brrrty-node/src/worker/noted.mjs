// What an `eleventy.after` handler can reach of what the renders noted: a log, a list of urls, a
// counter. Brrrty renders pages in parallel, and renders one again when it read content that wasn't
// ready, so such state isn't in 11ty's order and may hold a page twice, and a handler that writes
// it out writes another file than in 11ty. The replay check compares what calls give, not what they
// leave. So what each handler reads from around it is noted before the pages render, and the build
// is refused when the renders changed it.
//
// V8 knows what each name around a closure holds (`[[Scopes]]`); the function's text says which of
// them it reads. What a handler only passes to `console` changes no file, so it isn't looked at.

// How many values are looked at in all, and how deep. A longer value is compared as far as that.
const NOTED_VALUES = 200000;
const NOTED_DEPTH = 40;

// The handlers, as `{ event, fn }`: config.mjs adds to it.
const afterHandlers = [];
// What each held before the pages rendered, one map of name to text per handler.
let notedBefore = null;

// The names `fn` reads that its own text doesn't declare, and more: a name declared inside it that
// is also one around it is looked up around it, which can only refuse more. Nothing when the text
// can't be read.
const namesRead = new WeakMap();
function namesReadBy(fn) {
  let names = namesRead.get(fn);
  if (names !== undefined) return names;
  namesRead.set(fn, (names = new Set()));
  const src = Function.prototype.toString.call(fn);
  const acorn = acornParser();
  let tree = null;
  for (const text of acorn === null ? [] : [`(${src})`, `({${src}})`, `(class {${src}})`]) {
    try {
      tree = acorn.parse(text, { ecmaVersion: "latest", sourceType: "module" });
      break;
    } catch {
      // Another way to wrap it.
    }
  }
  if (tree === null) {
    for (const [name] of src.matchAll(/[A-Za-z_$][\w$]*/g)) names.add(name);
    return names;
  }
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) return node.forEach(visit);
    if (node.type === "Identifier") return void names.add(node.name);
    if (node.type === "CallExpression" && node.callee.type === "MemberExpression" && node.callee.object.name === "console") return;
    if (node.type === "MemberExpression") {
      // `global.log` is the name `log`.
      if (["globalThis", "global"].includes(node.object.name) && !node.computed) return void names.add(node.property.name);
      visit(node.object);
      if (node.computed) visit(node.property);
      return;
    }
    if ((node.type === "Property" || node.type === "MethodDefinition" || node.type === "PropertyDefinition") && !node.computed) return visit(node.value);
    for (const key in node) if (typeof node[key] === "object") visit(node[key]);
  };
  visit(tree);
  return names;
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
    // The values of `names` around `fn`, and the file it is in.
    const insides = (fn, names) => {
      globalThis.__brrrtyFunction = fn;
      const { objectId } = ask("Runtime.evaluate", { expression: "globalThis.__brrrtyFunction" }).result;
      const inner = own(objectId).internalProperties;
      const location = inner.find((p) => p.name === "[[FunctionLocation]]")?.value.value;
      const found = new Map();
      const scopes = inner.find((p) => p.name === "[[Scopes]]");
      for (const { value: scope } of scopes ? own(scopes.value.objectId).result : []) {
        // The global object is the last, and large.
        if (!scope?.objectId || scope.description === "Global") break;
        for (const { name, value } of own(scope.objectId).result) {
          if (!names.has(name) || found.has(name) || !value) continue;
          // The value itself, not the inspector's account of it.
          let held = value.value;
          if (value.objectId) {
            ask("Runtime.callFunctionOn", { objectId: value.objectId, functionDeclaration: "function () { globalThis.__brrrtyValue = this; }" });
            held = globalThis.__brrrtyValue;
          } else if (value.unserializableValue !== undefined) {
            held = value.unserializableValue;
          }
          found.set(name, held);
        }
      }
      return { found, url: location ? (urls.get(location.scriptId) ?? "") : "" };
    };
    return use(insides);
  } catch {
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
    out.push(typeof value, typeof value === "string" ? JSON.stringify(value) : String(value), ";");
    return;
  }
  const at = seen.get(value);
  if (at !== undefined) return void out.push("@", at, ";");
  seen.set(value, seen.size);
  const into = (v) => notedText(v, insides, seen, budget, depth + 1, out);
  // A proxy is Brrrty's stand-in for the config or for a value a call was given.
  if (utilTypes.isProxy(value) || value === globalThis || value === process) return void out.push("p;");
  if (value instanceof nodeModule) return into(value.exports);
  if (typeof value === "function") {
    const { found, url } = insides(value, namesReadBy(value));
    out.push("f(");
    // A package's functions keep caches of their own, and Node's and the worker's are no site's.
    if (!url.startsWith("node:") && !url.includes("brrrty-worker-source") && !url.includes("/node_modules/")) {
      for (const [name, v] of found) {
        out.push(name, "=");
        into(v);
      }
    }
  } else if (utilTypes.isDate(value)) {
    out.push("d", String(Date.prototype.getTime.call(value)));
  } else if (ArrayBuffer.isView(value)) {
    out.push("b", String(value.byteLength), Buffer.from(value.buffer, value.byteOffset, Math.min(value.byteLength, budget.left)).toString("base64"));
    return;
  } else if (utilTypes.isMap(value) || utilTypes.isSet(value)) {
    out.push("m(");
    for (const entry of value) into(entry);
  } else {
    out.push("o(");
  }
  for (const key of Object.getOwnPropertyNames(value)) {
    if (budget.left <= 0) break;
    const property = Object.getOwnPropertyDescriptor(value, key);
    // A getter isn't run, and a function's own `length`, `name` and `prototype` are no state.
    if (!property || !("value" in property) || (typeof value === "function" && ["length", "name", "prototype"].includes(key))) continue;
    out.push(key, ":");
    into(property.value);
  }
  out.push(")");
}

// What each handler reads from around it now.
function noteHandlers() {
  return withInsides((insides) => {
    const budget = { left: NOTED_VALUES };
    return afterHandlers.map(({ fn }) => {
      const names = namesReadBy(fn);
      const { found } = insides(fn, names);
      // What no scope declares may be on the global object: `log = []`, `global.log`.
      for (const name of names) {
        const property = !found.has(name) && !GLOBALS_AT_START.has(name) && Object.getOwnPropertyDescriptor(globalThis, name);
        if (property && "value" in property) found.set(name, property.value);
      }
      const texts = new Map();
      for (const [name, value] of found) {
        const out = [];
        notedText(value, insides, new Map(), budget, 0, out);
        texts.set(name, out.join(""));
      }
      return texts;
    });
  });
}

// Before the pages render.
function noteBeforeRenders() {
  if (afterHandlers.length > 0) notedBefore = noteHandlers();
}

// The first handler that reads a value the renders changed, as `{ fn, event, name }`.
function changedByRenders() {
  if (notedBefore === null) return null;
  const now = noteHandlers();
  for (let i = 0; now !== null && i < now.length; i++) {
    for (const [name, text] of now[i]) {
      if (notedBefore[i].get(name) !== text) return { ...afterHandlers[i], name };
    }
  }
  return null;
}

// Runs a collection's function, whose calls are 11ty's own: what it changes is as 11ty would.
function asCollection(run) {
  if (notedBefore === null || changedByRenders() !== null) return run();
  const after = () => void (notedBefore = noteHandlers());
  const result = run();
  if (!utilTypes.isPromise(result)) return (after(), result);
  return result.then((value) => (after(), value));
}

const GLOBALS_AT_START = new Set(Object.getOwnPropertyNames(globalThis));
