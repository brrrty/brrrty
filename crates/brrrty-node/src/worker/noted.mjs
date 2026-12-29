// What an `eleventy.after` handler can reach of what the renders noted: a log, a list of urls, a
// registry of cards. Brrrty renders pages in parallel, and renders one again when it read content
// that wasn't ready, so such state may not be as 11ty's order leaves it, and a handler that writes
// it out writes another file than in 11ty. The order check compares what calls give, not what they
// leave. So what each handler reads from around it is noted before the pages render; where the
// renders changed it, the replays, which make the same calls in other orders, are asked for theirs.
// The same everywhere: no order shows. The same values in another order: the pages are rendered one at
// a time, in 11ty's order, and where even that doesn't settle it the handler isn't run. Anything else
// (a pid, a temporary folder, a counter) may be the process's: the handler runs, with a warning (see
// `Noted` in replay.rs).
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
// What may not be as 11ty's order leaves it, as `{ event, fn, name }` each.
let afterUnsure = [];

// Whether a call started what ends in its own time (a child process, a timer, a file read), in a
// replay that is to prove that what the handlers read follows the order of the calls. What is noted
// once that is done comes in an order of its own, which no replay can tell from the calls'. So this
// asks what the calls do, which is the same in every build, and not how it came out.
let ownTime = false;
function watchWaits() {
  const hook = createHook({
    init(_, type) {
      // Those run in the order they are made.
      if (workerWaits || ["PROMISE", "TickObject", "Microtask"].includes(type) || requestContext.getStore() === undefined) return;
      ownTime = true;
      hook.disable();
      if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: a call starts what ends in its own time (${type})\n`);
    },
  }).enable();
}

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
  // The name that holds the entry's key in what `pattern` declares, `as` the list gives the entries:
  // the `key`, a `pair` of it and its value, or the `value` alone.
  const keyIn = (pattern, as) => {
    const at = as === "pair" && pattern?.type === "ArrayPattern" ? pattern.elements[0] : as === "key" ? pattern : null;
    return new Map(at?.type === "Identifier" && filesOfTheirOwn(entries) ? [[at.name, "key"]] : []);
  };
  // An expression that holds the entries in their order: how it is used.
  const list = (node, [parent, ...up], as) => {
    if (parent.type === "ForOfStatement" && parent.right === node) {
      const keys = keyIn(parent.left.declarations?.[0].id, as);
      return eachAlone([parent.left, parent.body], found, insides, new Set([fn]), keys, entries);
    }
    if (parent.type === "SpreadElement" && up[0].type === "ArrayExpression" && up[0].elements.length === 1) return list(up[0], up.slice(1), as);
    if (parent.type === "CallExpression" && parent.callee.type === "MemberExpression" && parent.callee.object.name === "Array" && method(parent) === "from" && parent.arguments.length === 1) {
      return list(parent, up, as);
    }
    if (parent.type !== "MemberExpression" || parent.object !== node || parent.computed) return false;
    const does = parent.property.name;
    if (does === "length" || does === "size") return !["AssignmentExpression", "UpdateExpression"].includes(up[0].type);
    const call = up[0];
    if (call.type !== "CallExpression" || call.callee !== parent) return false;
    // Keys that are text are all different, so they have one order. Entries as text do too.
    if (["sort", "toSorted"].includes(does)) return call.arguments.length === 0 && [...entries.keys()].every((k) => typeof k === "string");
    if (["keys", "values", "entries"].includes(does)) {
      // A list's keys are the entries' places.
      if (node.type !== "Identifier") return does === "values" && list(call, up.slice(1), as);
      const gives = does === "entries" ? "pair" : does === "keys" || utilTypes.isSet(entries) ? "key" : "value";
      return list(call, up.slice(1), gives);
    }
    if (!["map", "forEach"].includes(does) || call.arguments.length !== 1) return false;
    const [run] = call.arguments;
    // Its second and third parameters tell the entry's place.
    if (!["ArrowFunctionExpression", "FunctionExpression"].includes(run.type) || (run.params.length > 1 && node.type !== "Identifier") || run.params.length > 2) return false;
    if (run.params.some((q) => q.type === "RestElement")) return false;
    // A `Map`'s own `forEach` gives the key second.
    const keys = node.type === "Identifier" && utilTypes.isMap(entries) ? keyIn(run.params[1], "key") : keyIn(run.params[0], as);
    if (!eachAlone([run], found, insides, new Set([fn]), keys, entries)) return false;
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
    return list(node, parents, utilTypes.isMap(entries) ? "pair" : "key");
  };
  return uses(tree, []);
}

// What `fs` does to one file: the first argument says which.
const FILE_WORK_EACH = new Set("access copyFile existsSync accessSync copyFileSync mkdir mkdirSync readFile readFileSync rm rmSync stat statSync unlink unlinkSync writeFile writeFileSync".split(" "));
const WHOLE_MODULES = new Set(["path", "url", "crypto", "util"]);
const CHANGES_ITSELF = new Set("push unshift pop shift splice sort reverse fill copyWithin set add delete clear append write end emit next".split(" "));

// Whether files named after the keys of `entries`, each with the whole key in its name, are all
// different ones.
function filesOfTheirOwn(entries) {
  const names = new Set();
  for (const key of entriesList(entries)) {
    if (!["string", "number"].includes(typeof key) || String(key).split(/[\\/]/).includes("..")) return false;
    // As a file system that ignores case, or a path that is tidied, has it.
    names.add(path.posix.normalize(`/${key}`).replace(/\/$/, "").toLowerCase());
  }
  return names.size === entries.size;
}
function entriesList(entries) {
  const keys = [];
  (utilTypes.isMap(entries) ? Map : Set).prototype.forEach.call(entries, (_, key) => void keys.push(key));
  return keys;
}

// Whether code that runs once for each entry does nothing another entry's turn can see: it changes
// only what it declares, and calls only functions known not to do more. `within`: the functions
// looked at, one inside another. `keys`: the names that hold the entry's key, which no other of
// `entries` has, or a text with it, and how that is made.
function eachAlone(nodes, found, insides, within, keys, entries) {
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
  // Whether `node` is a text with the whole key in it, and otherwise the same for every entry. So
  // two entries never give the same one.
  const keyed = (node) => {
    // One part has the key, the others tell nothing of the entry.
    const one = (parts) => parts.filter(keyed).length === 1 && parts.filter(tells).length === 1;
    if (node.type === "Identifier") return keys.has(node.name) || (constants.has(node.name) && keyed(constants.get(node.name)));
    if (node.type === "TemplateLiteral") return one(node.expressions);
    if (node.type === "BinaryExpression") return node.operator === "+" && one([node.left, node.right]);
    if (node.type !== "CallExpression") return false;
    const { callee } = node;
    if (callee.name === "String" && !found.has("String") && !own.has("String")) return node.arguments.length === 1 && keyed(node.arguments[0]);
    if (callee.type !== "MemberExpression" || callee.computed || !["join", "resolve"].includes(callee.property.name)) return false;
    return !own.has(callee.object.name) && isModule(outer(callee.object.name), "path") && one(node.arguments);
  };
  // The files that writes make, as text: two forms may meet where one key begins or ends another.
  // Those of the functions around this one count too.
  const forms = (within.forms ??= new Set());
  const formOf = (node) =>
    JSON.stringify(node, (k, v) => {
      if (k === "start" || k === "end") return undefined;
      if (typeof v === "bigint") return String(v);
      if (v?.type !== "Identifier") return v;
      return keys.get(v.name) ?? (constants.has(v.name) ? formOf(constants.get(v.name)) : v);
    });
  const ownFile = (node) => {
    if (!node || !keyed(node)) return false;
    forms.add(formOf(node));
    if (forms.size < 2) return true;
    const all = entriesList(entries).map(String);
    return all.length < 1000 && all.every((a) => all.every((b) => a === b || !(a.startsWith(b) || a.endsWith(b))));
  };
  // What eleventy-img names its files with: a hash of the image, or what `filenameFormat` gives. That
  // may also have the width and the format, each set apart by a text of its own.
  const ownImages = (node) => {
    const { arguments: [, options] } = node;
    if (options === undefined) return true;
    if (options.type !== "ObjectExpression" || options.properties.some((p) => p.type !== "Property" || p.computed)) return false;
    const format = options.properties.find((p) => (p.key.name ?? p.key.value) === "filenameFormat")?.value;
    if (format === undefined) return true;
    if (!/Function/.test(format.type)) return false;
    const { body } = format;
    const gives = body.type !== "BlockStatement" ? body : body.body.length === 1 && body.body[0].type === "ReturnStatement" ? body.body[0].argument : null;
    if (gives === null) return false;
    if (gives.type !== "TemplateLiteral") return keyed(gives);
    const given = new Set(format.params.filter((p) => p.type === "Identifier").map((p) => p.name));
    const rest = gives.expressions.filter((e) => !(e.type === "Identifier" && given.has(e.name)));
    const apart = rest.length === gives.expressions.length || gives.quasis.slice(1, -1).every((q) => q.value.raw !== "");
    return apart && rest.filter(keyed).length === 1 && rest.filter(tells).length === 1;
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
      if (/\/node_modules\/(?:.*\/)?@11ty\/eleventy-img\//.test(url)) return node.arguments.some(tells) && ownImages(node);
      const { tree } = namesReadBy(value);
      if (tree === null || url.startsWith("node:") || url.includes("/node_modules/") || within.has(value)) return false;
      // Which of its parameters are given the key.
      const params = tree.body[0].expression?.params ?? [];
      const given = params.filter((p, i) => p.type === "Identifier" && node.arguments[i] && node.arguments.slice(0, i + 1).every((a) => a.type !== "SpreadElement") && keyed(node.arguments[i]));
      return eachAlone([tree], around, insides, Object.assign(new Set([...within, value]), { forms }), new Map(given.map((p) => [p.name, formOf(node.arguments[params.indexOf(p)])])), entries);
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
    const is = (name) => isModule(value, name);
    if (is("fs") || is("fs/promises")) {
      if (!FILE_WORK_EACH.has(does)) return false;
      return /^(?:mkdir|read|exists|stat|access)/.test(does) || ownFile(node.arguments[does.startsWith("copy") ? 1 : 0]);
    }
    return [...WHOLE_MODULES].some(is) && !/^random/.test(does);
  };
  // Names that hold what they were declared with.
  const constants = new Map();
  each(nodes, (n) => {
    if (n.type !== "VariableDeclaration" || n.kind !== "const") return;
    for (const { id, init } of n.declarations) if (id.type === "Identifier" && init) constants.set(id.name, init);
  });
  // A name that something else sets, or that is declared twice, may hold another value.
  const times = new Map();
  const again = (p) => {
    if (p?.type === "Identifier") times.set(p.name, (times.get(p.name) ?? 0) + 1);
    else if (p?.type === "ObjectPattern") p.properties.forEach((q) => again(q.value ?? q.argument));
    else if (p?.type === "ArrayPattern") p.elements.forEach(again);
    else if (p?.type === "AssignmentPattern") again(p.left);
    else if (p?.type === "RestElement") again(p.argument);
  };
  each(nodes, (n) => {
    if (n.type === "VariableDeclarator" || n.type === "FunctionDeclaration") again(n.id);
    if (n.params) n.params.forEach(again);
    if (n.type === "AssignmentExpression") again(n.left);
    if (n.type === "UpdateExpression") again(n.argument);
    if ((n.type === "ForOfStatement" || n.type === "ForInStatement") && n.left.type !== "VariableDeclaration") again(n.left);
  });
  keys = new Map([...keys].filter(([name]) => times.get(name) === 1));
  for (const name of constants.keys()) if (times.get(name) !== 1) constants.delete(name);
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

function isModule(value, name) {
  const module = requireHere(`node:${name}`);
  return value === module || (utilTypes.isModuleNamespaceObject(value) && value.default === module);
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
      const { names, cleared, required } = namesReadBy(fn);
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

// Whose an object is: `held` for what Node keeps of something outside JavaScript (a child process, a
// timer, a socket), `package` for an instance of any other class of Node's or of a package's, or
// null for a plain object or an instance of the site's.
function makerOf(value, proto, insides) {
  if (proto === null || isNodesOwn(proto)) return null;
  const made = ownDescriptor(proto, "constructor")?.value;
  if (typeof made !== "function" || made.prototype !== proto) return null;
  const { EventEmitter } = requireHere("node:events");
  if (made === EventEmitter) return null;
  const { url } = insides(made);
  if (!url.startsWith("node:")) return url.includes("/node_modules/") ? "package" : null;
  return value instanceof EventEmitter || ["Timeout", "Immediate"].includes(made.name) ? "held" : "package";
}

// Writes a value as JSON to `to.out`, as far as `to.budget` goes; replay.rs compares it (`Noted`):
//   "string:a"                   a value that is no object
//   {"at": path}                 an object that was met before, there
//   {"k": kind, "n": length, "p": [[key, value], ...], "e": [[key, value], ...]}
// "e" are the entries of a `Map` or a `Set`; with "u" their order doesn't count (`ordered`). "w" is an
// instance of a package's class, whose insides are the package's own. `to.whole`: the entries are
// written out; otherwise as hashes. `seen` has the path each object was first met at: a number would
// follow how much came before it, which may be the process's.
function notedText(value, insides, seen, to, depth, at, ordered = true) {
  const { out } = to;
  if (to.budget.left-- <= 0 || depth > NOTED_DEPTH) {
    to.cut = true;
    return out('"cut"');
  }
  if (typeof value === "function") value = standsFor.get(value) ?? value;
  if (value === null || (typeof value !== "object" && typeof value !== "function")) {
    return out(JSON.stringify(`${value === null ? "null" : typeof value}:${Object.is(value, -0) ? "-0" : String(value)}`));
  }
  const keyed = !utilTypes.isProxy(value) && (utilTypes.isMap(value) || utilTypes.isSet(value));
  const before = seen.get(value);
  if (before !== undefined) {
    out(`{"at":${JSON.stringify(before)}`);
    if (keyed && ordered) entriesOf(value, insides, to, depth, true);
    return out("}");
  }
  // A proxy is Brrrty's stand-in for the config or for a value a call was given.
  if (utilTypes.isProxy(value) || isNodesOwn(value)) return out('"own"');
  if (value instanceof nodeModule) return notedText(value.exports, insides, seen, to, depth + 1, at);
  const proto = Object.getPrototypeOf(value);
  const owner = typeof value === "function" ? null : makerOf(value, proto, insides);
  if (owner === "held") return out('"held"');
  seen.set(value, at);
  if (to.whole) to.met.push([seen, value]);
  // What is first met inside an instance that may be the process's is looked at again outside it.
  const outermost = owner === "package" && to.inside === null;
  if (outermost) to.inside = [];
  else to.inside?.push([seen, value]);
  let parts = 0;
  // Written whole, each value of a list or an object is by itself: where two hold the same, which was
  // first would follow the order.
  const alone = to.whole && typeof value !== "function";
  const part = (key, v, freely = true) => {
    out(`${parts++ > 0 ? "," : ""}[${JSON.stringify(key)},`);
    const before = to.met.length;
    notedText(v, insides, seen, to, depth + 1, `${at}/${alone && Array.isArray(value) ? "*" : key}`, freely);
    if (alone) for (const [where, met] of to.met.splice(before)) where.delete(met);
    out("]");
  };
  const begin = (kind, n) => out(`{"k":${JSON.stringify(kind)}${n === undefined ? "" : `,"n":${n}`}${owner === "package" ? ',"w":1' : ""}`);
  const end = () => {
    out("]}");
    if (!outermost) return;
    for (const [where, met] of to.inside) where.delete(met);
    to.inside = null;
  };
  if (ArrayBuffer.isView(value)) {
    begin("bytes", value.byteLength);
    out(`,"p":[["",${JSON.stringify(`bytes:${Buffer.from(value.buffer, value.byteOffset, value.byteLength).toString("base64")}`)}]`);
    return end();
  }
  if (typeof value === "function") {
    const { found, url } = insides(value);
    begin("function");
    out(',"p":[');
    if (url.startsWith("node:")) return end();
    // A package's functions keep caches of their own.
    if (!url.includes("/node_modules/")) {
      for (const [name, v] of found) part(`(${name})`, v, !(utilTypes.isMap(v) || utilTypes.isSet(v)) || !orderFree(value, name, insides));
    }
  } else if (utilTypes.isDate(value)) {
    begin("date");
    out(',"p":[');
    part("(time)", Date.prototype.getTime.call(value));
  } else if (keyed) {
    begin(utilTypes.isMap(value) ? "map" : "set", value.size);
    entriesOf(value, insides, to, depth, ordered);
    out(',"p":[');
  } else {
    if (Array.isArray(value)) begin("array", value.length);
    else begin("object");
    out(',"p":[');
  }
  // The methods of the site's own classes.
  if (proto !== null && !isNodesOwn(proto)) part("(prototype)", proto);
  for (const key of Object.getOwnPropertyNames(value)) {
    if (to.budget.left <= 0) {
      to.cut = true;
      break;
    }
    const property = ownDescriptor(value, key);
    // A function's own `length`, `name` and `prototype` are no state, but a class' methods read some.
    if (!property || (typeof value === "function" && ["length", "name", "arguments", "caller"].includes(key))) continue;
    if (key === "constructor" || (Array.isArray(value) && key === "length")) continue;
    // A getter isn't run: what it reads is looked at.
    if ("value" in property) part(key, property.value);
    else if (property.get) part(key, property.get);
  }
  end();
}

// Writes the entries of a `Map` or a `Set`.
function entriesOf(value, insides, to, depth, ordered) {
  const entries = [];
  // Not by a method of a class of the site's.
  const each = utilTypes.isMap(value) ? Map.prototype.forEach : Set.prototype.forEach;
  each.call(value, (v, k) => {
    // By itself: where what others hold was first met would follow the order.
    const seen = new Map([[value, ""]]);
    const hash = to.whole ? null : requireHere("node:crypto").createHash("sha256");
    const texts = [];
    const { out } = to;
    to.out = hash === null ? (text) => void texts.push(text) : (text) => void hash.update(text);
    to.out("[");
    notedText(k, insides, seen, to, depth + 1, "(key)");
    to.out(",");
    if (utilTypes.isMap(value)) notedText(v, insides, seen, to, depth + 1, "(value)");
    else to.out("0");
    to.out("]");
    to.out = out;
    entries.push(hash === null ? texts.join("") : `"${hash.digest("hex")}"`);
  });
  to.out(`${ordered ? "" : ',"u":1'},"e":[${(ordered ? entries : entries.sort()).join()}]`);
}

// What each handler reads from around it now, one map of name to hash per handler. Of those in `of`
// (`[handler, name]`) only, if given. `whole`: the JSON itself, or null where it is too much to be
// looked at to its end.
function noteHandlers(of = null, whole = false) {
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
        const texts = [];
        const to = { budget, whole, inside: null, met: [], cut: false, out: whole ? (text) => void texts.push(text) : (text) => void hash.update(text) };
        const keyed = !utilTypes.isProxy(value) && (utilTypes.isMap(value) || utilTypes.isSet(value));
        notedText(value, insides, new Map(), to, 0, "", !keyed || !orderFree(fn, name, insides));
        hashes.set(name, !whole ? hash.digest("hex") : to.cut ? null : texts.join(""));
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

// The same whole, for `of`, as the text of `[[handler, name, value], ...]`: none where they can't prove
// anything (`ownTime`).
async function notedWhole(of) {
  if (ownTime) return "[]";
  await filesWritten();
  const now = noteHandlers(of, true) ?? [];
  const texts = now.flatMap((all, i) => [...all].map(([name, text]) => `[${i},${JSON.stringify(name)},${text}]`));
  return `[${texts.join()}]`;
}

// `of`: `[handler, name]` each.
const handlersOf = (of) => of.map(([i, name]) => ({ ...afterHandlers[i], name }));
// The handler must not run: the order of the calls changed what it reads.
function refuseAfter(of) {
  [afterRefused] = handlersOf(of);
}
// They run, with a warning.
function unsureAfter(of) {
  afterUnsure = handlersOf(of);
}

const GLOBALS_AT_START = new Set(Object.getOwnPropertyNames(globalThis));
