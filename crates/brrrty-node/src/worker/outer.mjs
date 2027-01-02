// Whether a name a function uses from around it is the same in every call (see pure.mjs):
// - a constant: a `const` that holds a text, a number, a boolean, `null` or `undefined`. Nothing can
//   give such a name another value, nor change the one it has. A `let` that only the code it is declared
//   in gives a value is one too, once that code is over (see `isSettled`);
// - a helper: a `const` that holds a function, or a function's own name that nothing in the file gives
//   another value. What that function does is for pure.mjs to prove;
// - a table: a `const` that holds an object or a list of such values, which nothing changes. Either it
//   is frozen, or it was written out right there and the file does no more with it than read a member,
//   so no other code can have it;
// - a regex: a `const` that is one written out right there, without a flag that has it remember where
//   it was, and with which the file only tests texts;
// - Nunjucks's `SafeString`, or an object it is reached through: what it makes holds the text alone;
// - Luxon's `DateTime`: what it makes never changes, and follows from what it is given, Luxon's settings,
//   the time zone and the clock (see `isLuxon`).
//
// Two things are needed for that. V8 knows what each name around a closure holds now (`[[Scopes]]`),
// but not how it was declared, nor what else is done with it. The script's text says that, once it is
// known where in it the function is.

// Longer scripts aren't parsed: bundles, which are no site's own code.
const LONGEST_SCRIPT = 1 << 20;

const PRIMITIVES = new Set(["string", "number", "boolean", "bigint", "undefined"]);

// By a script's id: `{ text, tree, starts, uses }`, or null for one that can't be read.
const scriptsRead = new Map();
// The texts of scripts, by id, that haven't been needed yet.
const scriptTexts = new Map();

// The text of a script. Only the debugger gives it, and turning that on goes over every script Node
// has loaded. So the texts of all the site's own scripts are taken at once: the next filter is
// likely in one of those.
function scriptText(session, ask, scriptId) {
  if (!scriptTexts.has(scriptId)) {
    if (process.env.BRRRTY_JS_TRACE) process.stderr.write("note: the debugger was turned on for the text of the filters' scripts\n");
    const wanted = new Set([scriptId]);
    const parsed = ({ params: { scriptId: id, url, length } }) => {
      if (url !== "" && length <= LONGEST_SCRIPT && !/^node:|[\\/]node_modules[\\/]|brrrty-worker-source/.test(url) && !scriptsRead.has(id)) wanted.add(id);
    };
    session.on("Debugger.scriptParsed", parsed);
    ask("Debugger.enable");
    for (const id of wanted) scriptTexts.set(id, ask("Debugger.getScriptSource", { scriptId: id })?.scriptSource);
    ask("Debugger.disable");
    session.off("Debugger.scriptParsed", parsed);
  }
  const text = scriptTexts.get(scriptId);
  scriptTexts.delete(scriptId);
  return text;
}

// What a pattern gives a value: names, and members (`[a, b.c] = list`).
function targetsIn(pattern, out = []) {
  switch (pattern?.type) {
    case "Identifier":
    case "MemberExpression":
      out.push(pattern);
      break;
    case "ArrayPattern":
      for (const e of pattern.elements) targetsIn(e, out);
      break;
    case "ObjectPattern":
      for (const p of pattern.properties) targetsIn(p.type === "RestElement" ? p : p.value, out);
      break;
    case "AssignmentPattern":
      targetsIn(pattern.left, out);
      break;
    case "RestElement":
      targetsIn(pattern.argument, out);
      break;
  }
  return out;
}

const namesIn = (pattern) => targetsIn(pattern).filter((t) => t.type === "Identifier").map((t) => t.name);

const isFunctionNode = (node) => FUNCTIONS.has(node.type) || node.type === "ArrowFunctionExpression";

function childNodes(node) {
  return Object.values(node).flat().filter((c) => c !== null && typeof c === "object" && typeof c.type === "string");
}

// The names `node` declares for the code in it, each with its `kind`, "const", "let", "function", "import" or "other", for
// `const name = ...` the `init`, and for a `const` where the declaration ends (`end`).
const declaredIn = new WeakMap();
function declarationsOf(node) {
  let found = declaredIn.get(node);
  if (found !== undefined) return found;
  declaredIn.set(node, (found = new Map()));
  const add = (names, kind = "other", init = undefined, end = undefined) => {
    // Declared twice, it is no `const` for certain.
    for (const name of names) found.set(name, found.has(name) ? { kind: "other" } : { kind, init, end });
  };
  const statement = (s) => {
    if (s.type.startsWith("Export") && s.declaration) s = s.declaration;
    if (s.type === "VariableDeclaration") for (const d of s.declarations) add(namesIn(d.id), s.kind === "var" ? "other" : s.kind, d.id.type === "Identifier" ? d.init : undefined, d.end);
    else if (s.type === "ImportDeclaration") add(s.specifiers.map((i) => i.local.name), "import");
    else if (s.id) add([s.id.name], s.type === "FunctionDeclaration" ? "function" : "other");
  };
  // `var`s, and functions declared in a block, which are a name of the whole function too.
  const hoisted = (inside) => {
    for (const child of childNodes(inside)) {
      if (child.type === "VariableDeclaration" && child.kind === "var") for (const d of child.declarations) add(namesIn(d.id));
      if (child.type === "FunctionDeclaration" && child.id && inside !== node && inside !== node.body && !inside.type.startsWith("Export")) add([child.id.name]);
      if (!isFunctionNode(child)) hoisted(child);
    }
  };
  if (isFunctionNode(node)) {
    if (node.id) add([node.id.name]);
    for (const p of node.params) add(namesIn(p));
    hoisted(node);
  } else if (node.type === "Program" || node.type === "BlockStatement" || node.type === "StaticBlock") {
    node.body.forEach(statement);
    if (node.type === "Program") hoisted(node);
  } else if (node.type === "SwitchStatement") {
    for (const c of node.cases) c.consequent.forEach(statement);
  } else if (node.type === "ForStatement") {
    if (node.init?.type === "VariableDeclaration") statement(node.init);
  } else if (node.type === "ForInStatement" || node.type === "ForOfStatement") {
    if (node.left.type === "VariableDeclaration") statement(node.left);
  } else if (node.type === "CatchClause") {
    add(namesIn(node.param));
  } else if (node.type === "ClassDeclaration" || node.type === "ClassExpression") {
    if (node.id) add([node.id.name]);
  }
  return found;
}

// What the script does with its names, wherever they are and whichever variable they mean there:
// - `given`: how many times each is declared or given a value;
// - `loose`: those used for more than to read a member of what they hold (`name.key`, `name[key]`), or
//   exported.
function usesIn(tree) {
  const given = new Map();
  const loose = new Set();
  // The `name.key`s that do more than read: `name.key = 1`, `delete name.key`, `name.key()`, which
  // hands the object over as `this`.
  const notRead = new Set();
  const gives = (pattern) => {
    for (const t of targetsIn(pattern)) {
      if (t.type === "MemberExpression") notRead.add(t);
      else given.set(t.name, (given.get(t.name) ?? 0) + 1);
    }
  };
  const visit = (node) => {
    switch (node.type) {
      case "Identifier":
        loose.add(node.name);
        return;
      case "MemberExpression":
        if (node.object.type !== "Identifier" || notRead.has(node)) visit(node.object);
        if (node.computed) visit(node.property);
        return;
      case "VariableDeclarator":
        gives(node.id);
        if (node.id.type !== "Identifier") visit(node.id);
        if (node.init) visit(node.init);
        return;
      case "Property":
      case "MethodDefinition":
      case "PropertyDefinition":
        if (node.computed) visit(node.key);
        if (node.value) visit(node.value);
        return;
      case "ExportNamedDeclaration":
        if (node.declaration?.type === "VariableDeclaration") for (const d of node.declaration.declarations) namesIn(d.id).forEach((name) => loose.add(name));
        break;
      case "AssignmentExpression":
      case "ForInStatement":
      case "ForOfStatement":
        gives(node.left);
        break;
      case "UpdateExpression":
      case "UnaryExpression":
        if (node.type === "UpdateExpression" || node.operator === "delete") gives(node.argument);
        break;
      case "CallExpression":
        notRead.add(node.callee);
        break;
      case "TaggedTemplateExpression":
        notRead.add(node.tag);
        break;
      // (`(name?.key)()`, `delete name?.key`.)
      case "ChainExpression":
        notRead.add(node.expression);
        break;
      case "CatchClause":
        gives(node.param);
        break;
      case "ImportSpecifier":
      case "ImportDefaultSpecifier":
      case "ImportNamespaceSpecifier":
        gives(node.local);
        break;
    }
    if (node.id && (isFunctionNode(node) || node.type.startsWith("Class"))) gives(node.id);
    if (isFunctionNode(node)) node.params.forEach(gives);
    childNodes(node).forEach(visit);
  };
  visit(tree);
  return { given, loose };
}

// Whether the `let` that `holder` declares as `name` has the value it has for good: nothing but the
// function it is declared in, or the script itself, gives a variable of that name a value, and that code
// doesn't wait for anything. Brrrty asks while none of the site's code runs, so it is over by then.
function isSettled(name, holder, tree) {
  let home = tree;
  for (let node = tree; node !== undefined; node = childNodes(node).find((c) => encloses(c, holder))) {
    if (isFunctionNode(node)) home = node;
    if (node === holder) break;
  }
  if (home.async || home.generator) return false;
  const gives = (node) => {
    if (node.type === "AssignmentExpression") return node.left;
    if (node.type === "UpdateExpression") return node.argument;
    return ["ForInStatement", "ForOfStatement"].includes(node.type) ? node.left : undefined;
  };
  const isFine = (node, isHome) => {
    if (node.type === "Identifier") return node.name !== "eval";
    // (A script that waits.)
    if (isHome && (node.type === "AwaitExpression" || (node.type === "ForOfStatement" && node.await))) return false;
    if (!isHome && targetsIn(gives(node)).some((t) => t.type === "Identifier" && t.name === name)) return false;
    // A field of a class gets its value when an object is made.
    return childNodes(node).every((c) => isFine(c, isFunctionNode(c) ? c === home : isHome && node.type !== "PropertyDefinition"));
  };
  return isFine(tree, home === tree);
}

// Whether a `const` of `node` whose declaration ends at `end` has got its value by the time anything
// can have the function that starts at `at` in `node`. False where that isn't certain.
function hasItsValue(node, end, at) {
  // A `case` can be jumped over.
  if (node.type === "SwitchStatement") return false;
  // (The list of `for (const x of list)` is worked out before there is an `x`.)
  if (node.type === "ForInStatement" || node.type === "ForOfStatement") return at >= node.body.start;
  if (node.type === "ForStatement") return at >= end;
  const declared = (s) => {
    while (s.type === "LabeledStatement") s = s.body;
    return s.type.startsWith("Export") && s.declaration ? s.declaration : s;
  };
  const isHoisted = (s) => declared(s).type === "FunctionDeclaration";
  // Code further down runs after it, and makes its functions then.
  const holder = node.body.find((s) => s.start <= at && at < s.end);
  if (holder === undefined) return false;
  if (!isHoisted(holder)) return at >= end;
  // But a function declaration is there from the start. Other code can have it early only by its name,
  // or by that of another one that uses it. (One in a block gets a second name outside it.)
  if (node.type !== "Program" && !node.isFunctionBody) return false;
  // A file that is imported can import this one back, and run first. A package has no way to.
  if (node.body.some((s) => s.source && !/^(?:node:|[@\w][^:]*$)/.test(s.source.value))) return false;
  const hoisted = new Set(node.body.filter(isHoisted).map((s) => declared(s).id?.name));
  const mentions = (n) => (n.type === "Identifier" && hoisted.has(n.name)) || childNodes(n).some(mentions);
  return !node.body.some((s) => s.start < end && !isHoisted(s) && mentions(s));
}

// How each of `names` is declared where the function that starts around `at` is, whose text is `src`
// (see `declarationsOf`) and what of the script does (`holder`), or null when that isn't known.
function declaredAround({ text, tree }, at, src, names) {
  // What holds the function, from the whole script inwards.
  const around = [];
  let node = tree;
  while (node !== undefined) {
    if (node.type === "WithStatement") return null;
    around.push(node);
    if (isFunctionNode(node)) node.body.isFunctionBody = true;
    node = childNodes(node).find((c) => c.start <= at && at < c.end);
  }
  while (around.length > 0 && !isFunctionNode(around.at(-1))) around.pop();
  const fn = around.pop();
  if (fn === undefined || text.slice(fn.start, fn.end) !== src) return null;
  around.reverse();
  const found = new Map();
  for (const name of names) {
    const nearest = around.find((n) => declarationsOf(n).has(name));
    if (nearest === undefined) return null;
    const how = declarationsOf(nearest).get(name);
    // Only asked for a name that holds `undefined`.
    found.set(name, { ...how, holder: nearest, hasItsValue: () => hasItsValue(nearest, how.end, fn.start) });
  }
  return found;
}

const isPrimitive = (value) => value === null || PRIMITIVES.has(typeof value);

// Whether `object` holds only plain values, and has nothing else but what every object or list has.
function holdsPlainValues(object) {
  const proto = Object.getPrototypeOf(object);
  if (Array.isArray(object) ? proto !== Array.prototype : proto !== Object.prototype && proto !== null) return false;
  return Reflect.ownKeys(object).every((key) => {
    const d = Object.getOwnPropertyDescriptor(object, key);
    return Object.hasOwn(d, "value") && isPrimitive(d.value);
  });
}

// Whether the object a function's outer name holds is a table to it. `uses` is what the function does
// with the name (`outerUse` of pure.mjs), `declared` how the name was.
function isTable(object, name, uses, declared, script) {
  if (declared.kind !== "const" || !holdsPlainValues(object)) return false;
  // What isn't its own comes from what every object or list has: a list's methods are more ways to
  // change something than pure.mjs looks for, so a list is only read by number.
  const reads = (use) => use === "[number]" || (use === "[key]" && !Array.isArray(object)) || (use.startsWith(".") && Object.hasOwn(object, use.slice(1)));
  if (![...uses].every(reads)) return false;
  if (Object.isFrozen(object)) return true;
  if (!["ObjectExpression", "ArrayExpression"].includes(declared.init?.type)) return false;
  script.uses ??= usesIn(script.tree);
  return !script.uses.loose.has(name);
}

// Whether all that the code in `node` does with `name`, whichever variable it means there, is to declare
// it and to call `name.test(...)`.
function onlyTests(node, name) {
  if (node.type === "Identifier") return node.name !== name;
  let left = childNodes(node);
  if (node.type === "VariableDeclarator" && node.id.name === name) left = node.init ? [node.init] : [];
  else if (node.type === "ExportNamedDeclaration" && node.declaration?.declarations?.some((d) => namesIn(d.id).includes(name))) return false;
  else if (node.type === "CallExpression" && isTest(node.callee, name)) left = node.arguments;
  else if (node.type === "MemberExpression" && !node.computed) left = [node.object];
  else if (["Property", "MethodDefinition", "PropertyDefinition"].includes(node.type) && !node.computed) left = node.value ? [node.value] : [];
  return left.every((c) => onlyTests(c, name));
}

const isTest = (callee, name) => callee.type === "MemberExpression" && !callee.computed && callee.object.type === "Identifier" && callee.object.name === name && callee.property.name === "test";

// Whether the regex a function's outer name holds is the same in every call (arguments as `isTable`'s).
// (`g` and `y` go on from the last match.)
function isSteadyRegex(regex, name, uses, declared, script) {
  if (declared.kind !== "const" || !declared.init?.regex || /[gy]/.test(declared.init.regex.flags)) return false;
  if (uses.size !== 1 || !uses.has(".test()")) return false;
  if (Object.getPrototypeOf(regex) !== RegExp.prototype || Reflect.ownKeys(regex).some((k) => k !== "lastIndex")) return false;
  return onlyTests(script.tree, name);
}

// The `SafeString` of the Nunjucks that 11ty loads (main.mjs puts it here).
let nunjucksSafeString = () => undefined;
// The members through which the functions proven so far reach it, with what each held: `[object, key,
// value]`. Another value put in the place of one is found after the call that does.
const safeStringsAt = [];
const safeStringReplaced = () => safeStringsAt.some(([object, key, value]) => Object.getOwnPropertyDescriptor(object, key)?.value !== value);

// Whether all a function does with its outer name is `new` of Nunjucks's `SafeString`, which is `value`
// or a member of it.
function makesSafeStrings(value, uses, declared) {
  const SafeString = nunjucksSafeString();
  if (declared.kind !== "const" || typeof SafeString !== "function") return false;
  const found = [];
  for (const use of uses) {
    const [made, ...keys] = use.split(".");
    if (made !== "new") return false;
    let at = value;
    for (const key of keys) {
      const d = at !== null && typeof at === "object" && !utilTypes.isProxy(at) ? Object.getOwnPropertyDescriptor(at, key) : undefined;
      if (d === undefined || !Object.hasOwn(d, "value")) return false;
      found.push([at, key, d.value]);
      at = d.value;
    }
    if (at !== SafeString) return false;
  }
  for (const [object, key, was] of found) if (!safeStringsAt.some((s) => s[0] === object && s[1] === key)) safeStringsAt.push([object, key, was]);
  return true;
}

// Luxon's `DateTime`, where a proof relies on it: `{ Settings, settings, members }`, what its settings
// and the members of its classes were then. Null for a class that isn't Luxon's own.
const luxons = new Map();
const LUXON_SETTINGS = ["now", "defaultZone", "defaultLocale", "defaultNumberingSystem", "defaultOutputCalendar", "defaultWeekSettings", "twoDigitCutoffYear", "throwOnInvalid"];
const LUXON_FILE = /[\\/]node_modules[\\/]luxon[\\/]/;

// What the module `DateTime` is from exports (`made`) and its `file`, if that is the site's Luxon.
function luxonOf(DateTime) {
  const isIt = (made) => made !== null && typeof made === "object" && !utilTypes.isProxy(made) && made.DateTime === DateTime;
  for (const [file, loaded] of Object.entries(nodeModule._cache)) if (LUXON_FILE.test(file) && isIt(loaded?.exports)) return { made: loaded.exports, file };
  // One that was imported. (Node before 22.12 has no way to ask for it here.)
  const require = createRequire(path.join(root, "brrrty-resolve.js"));
  const main = require.resolve("luxon");
  const dir = main.slice(0, main.search(LUXON_FILE)) + LUXON_FILE.exec(main)[0];
  const { exports } = JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8"));
  const file = path.join(dir, exports["."].import);
  const made = createRequire(main)(file);
  return isIt(made) ? { made, file } : undefined;
}

// The members of the class `made`, or null when one isn't from the class's own text.
function ownMembers(made) {
  const text = Function.prototype.toString.call(made);
  const found = [];
  for (const object of [made, made.prototype]) {
    for (const key of Reflect.ownKeys(object)) {
      const d = Object.getOwnPropertyDescriptor(object, key);
      for (const f of [d.value, d.get, d.set]) {
        if (typeof f === "function" && f !== made && !text.includes(Function.prototype.toString.call(f))) return null;
      }
      found.push([object, key, d]);
    }
  }
  return found;
}

function sameSetting(a, b) {
  if (a === b) return true;
  // (A fixed offset is made anew each time it is asked for.)
  return a !== null && b !== null && typeof a === "object" && typeof b === "object" && a.type === "fixed" && b.type === "fixed" && a.equals(b);
}

const sameSettings = ({ Settings, settings }) => LUXON_SETTINGS.every((key, i) => sameSetting(Settings[key], settings[i]));

// A script of the site's that names Luxon's settings may change them in any call.
const namesSettings = () => [...scriptTexts.values(), ...[...scriptsRead.values()].map((s) => s?.text)].some((text) => typeof text === "string" && /\bSettings\b/.test(text) && text.includes("luxon"));

function readLuxon(DateTime) {
  const found = luxonOf(DateTime);
  if (found === undefined) return null;
  const { made, file } = found;
  const { Settings } = made;
  // One that reads another clock.
  if (!/^\(\)\s*=>\s*Date\.now\(\)$/.test(Function.prototype.toString.call(Settings.now))) return null;
  const members = [];
  for (const one of Object.values(made)) {
    if (typeof one !== "function") continue;
    const own = ownMembers(one);
    if (own === null) return null;
    members.push(...own);
  }
  const luxon = { file, made, Settings, settings: LUXON_SETTINGS.map((key) => Settings[key]), members };
  return sameSettings(luxon) ? luxon : null;
}

// Whether `value` is the `DateTime` of the site's Luxon, and all a function does with that outer name is
// to call its methods and read its formats (`DateTime.DATE_MED`). Its objects can't be changed, and a
// call that reads the clock shows that it did (`ambient` of main.mjs), so its result isn't remembered.
function isLuxon(value, uses, declared) {
  if (typeof value !== "function" || value.name !== "DateTime" || !["const", "import"].includes(declared.kind)) return false;
  if (!luxons.has(value)) {
    let luxon = null;
    try {
      luxon = readLuxon(value);
    } catch {
      // Not as Luxon is.
    }
    luxons.set(value, luxon);
  }
  const luxon = luxons.get(value);
  if (luxon === null || !sameSettings(luxon) || namesSettings()) return false;
  return [...uses].every((use) => {
    const [, key, call] = /^\.([\w$]+)(\(\))?$/.exec(use) ?? [];
    const d = key === undefined ? undefined : Object.getOwnPropertyDescriptor(value, key);
    return d !== undefined && (call === undefined ? d.get !== undefined : typeof d.value === "function");
  });
}

// Luxon reads the clock for every text it is given: for what the text leaves out, and for the offset the
// zone has now, its first guess at the one of that date. A text with the whole date leaves nothing out.
const WHOLE_DATE = /^\d{4}-\d\d-\d\d/;
const FROM_TEXT = ["fromISO", "fromSQL"];

// Runs `run`, a call of a proven function that may use Luxon, with that guess made for the same time in
// every call: only what follows the time now counts as a read of the clock.
function withWholeDates(run) {
  const were = [];
  for (const [DateTime, luxon] of luxons) {
    if (luxon === null) continue;
    luxon.fromText ??= FROM_TEXT.filter((key) => Object.getOwnPropertyDescriptor(DateTime, key)?.writable).map((key) => {
      const real = DateTime[key];
      const standIn = function (...args) {
        const read = () => Reflect.apply(real, this, args);
        return typeof args[0] === "string" && WHOLE_DATE.test(args[0]) ? atFixedTime(read) : read();
      };
      return { key, real, standIn };
    });
    for (const { key, real, standIn } of luxon.fromText) {
      if (DateTime[key] !== real) continue;
      DateTime[key] = standIn;
      were.push([DateTime, key, real]);
    }
  }
  try {
    return run();
  } finally {
    for (const [DateTime, key, real] of were) DateTime[key] = real;
  }
}

// What of a Luxon a proof relies on isn't as it was, if anything. `all`: its classes' members too, which
// takes too long after every call.
function luxonChanged(all) {
  for (const luxon of luxons.values()) {
    if (luxon === null) continue;
    if (!sameSettings(luxon)) return "settings";
    if (!all) continue;
    for (const [object, key, was] of luxon.members) {
      const d = Object.getOwnPropertyDescriptor(object, key);
      if (d === undefined || d.value !== was.value || d.get !== was.get) return "classes";
    }
  }
  return null;
}

// All that can be reached from what the module `made` exports, as a hash: every member of every object,
// the code of every function, and which of them are one and the same. `Settings` is for `luxonText`.
function exportsHash(made, Settings) {
  const isObject = (v) => v !== null && (typeof v === "object" || typeof v === "function");
  const builtIn = new Map(builtInsAtStart.all.map((v, i) => [v, i]));
  const ids = new Map();
  const idOf = (v) => {
    if (!isObject(v)) return primitiveText(v);
    if (builtIn.has(v)) return `built-in ${builtIn.get(v)}`;
    if (!ids.has(v)) ids.set(v, ids.size);
    return ids.get(v);
  };
  idOf(made);
  const hash = nodeCrypto.createHash("sha256");
  for (const one of ids.keys()) {
    if (utilTypes.isProxy(one)) return null;
    const members = Reflect.ownKeys(one).map((key) => {
      const d = Object.getOwnPropertyDescriptor(one, key);
      // A class's own getters give its formats, which are in none of its members.
      const gives = d.get !== undefined && typeof one === "function" && one !== Settings ? idOf(one[key]) : "";
      return [String(key), idOf(d.value), idOf(d.get), idOf(d.set), gives];
    });
    hash.update(JSON.stringify([typeof one === "function" ? Function.prototype.toString.call(one) : "", idOf(Object.getPrototypeOf(one)), members]));
  }
  return hash.digest("hex");
}

// What each Luxon a proof relies on goes by, as a text: its code, what it holds and its settings. Null where that isn't
// known, or has changed since the proof.
function luxonText() {
  if (luxonChanged(true) !== null) return null;
  const all = [];
  for (const luxon of luxons.values()) {
    if (luxon === null) continue;
    // Its builds are one file each. Its sources, which older ones import, are many.
    if (!/[\\/]luxon[\\/]build[\\/]/.test(luxon.file)) return null;
    const settings = luxon.settings.map((v) => {
      if (typeof v === "function") return "function";
      if (v === null || typeof v !== "object") return primitiveText(v);
      if (["system", "iana", "fixed"].includes(v.type)) return `zone ${v.type} ${v.name}`;
      return Object.getPrototypeOf(v) === Object.prototype ? JSON.stringify(v) : null;
    });
    const holds = exportsHash(luxon.made, luxon.Settings);
    if (settings.includes(null) || holds === null) return null;
    all.push([nodeCrypto.createHash("sha256").update(fs.readFileSync(luxon.file)).digest("hex"), holds, settings]);
  }
  return JSON.stringify(all);
}

// Whether the inspector gives `undefined` for a `const` the code hasn't come to, as Node 18 and 20
// do, where later ones give no value. Found out the first time it matters.
let uninitializedReadsAsUndefined;
function readsAsUndefined(ask, own) {
  globalThis.__brrrtyFunction = (() => {
    let read;
    try {
      read = () => later;
      throw null;
      const later = null;
    } catch {
      // `later` is left uninitialized.
    }
    return read;
  })();
  const { objectId } = ask("Runtime.evaluate", { expression: "globalThis.__brrrtyFunction" }).result;
  const scopes = own(objectId).internalProperties.find((p) => p.name === "[[Scopes]]").value.objectId;
  for (const { value: scope } of own(scopes).result) {
    const later = own(scope.objectId).result.find((p) => p.name === "later");
    if (later !== undefined) return later.value !== undefined;
  }
  // Not found out: take it that it does.
  return true;
}

// The helpers among the names around `fn` in `names`, each with the ways `fn` uses it, or null when one
// of the names isn't the same in every call. With `inside`, a part of the script, also when one is
// declared in there: another function of the same text could then have another.
// `holds` says what each name holds, for `printOf` of pure.mjs: a helper itself, a text for all else.
function helpersAround(fn, names, inside = undefined) {
  return lookAround(fn, new Set(names.keys()), ({ held, plain, declared, script }) => {
    const helpers = [];
    helpers.usesLuxon = false;
    helpers.holds = [];
    for (const [name, uses] of names) {
      const how = declared.get(name);
      const value = held.get(name);
      if (inside !== undefined && !encloses(how.holder, inside)) return null;
      if (held.has(name) && makesSafeStrings(value, uses, how)) {
        helpers.holds.push([name, `SafeString ${Function.prototype.toString.call(nunjucksSafeString())}`]);
        continue;
      }
      if (held.has(name) && isLuxon(value, uses, how)) {
        helpers.usesLuxon = true;
        helpers.holds.push([name, "Luxon"]);
        continue;
      }
      if (typeof value === "function") {
        if (how.kind === "function") script.uses ??= usesIn(script.tree);
        const same = how.kind === "const" || (how.kind === "function" && script.uses.given.get(name) === 1);
        if (!same || uses.size !== 1 || !uses.has("call")) return null;
        helpers.push(value);
        helpers.holds.push([name, value]);
        continue;
      } else if (utilTypes.isRegExp(value)) {
        if (!isSteadyRegex(value, name, uses, how, script)) return null;
      } else if (held.has(name) ? !isTable(value, name, uses, how, script) : how.kind !== "const" && !(how.kind === "let" && isSettled(name, how.holder, script.tree))) return null;
      helpers.holds.push([name, held.has(name) ? tableText(value) : plain.get(name)]);
    }
    return helpers;
  });
}

const primitiveText = (v) => `${typeof v} ${Object.is(v, -0) ? "-0" : String(v)}`;

// All there is to a regex, or to a table (see `isTable`), as a text.
function tableText(value) {
  if (utilTypes.isRegExp(value)) return `regex ${RegExp.prototype.toString.call(value)}`;
  const kind = Array.isArray(value) ? "list" : Object.getPrototypeOf(value) === null ? "bare" : "object";
  return JSON.stringify([kind, ...Reflect.ownKeys(value).map((key) => [String(key), primitiveText(value[key])])]);
}

// Whether a name that `fn` uses for a built-in, one of `names`, may be one around it instead. True where
// that can't be told.
function hidesBuiltIn(fn, names) {
  // (Code of `node:vm` can have built-ins of its own.)
  if (Object.getPrototypeOf(fn) !== Function.prototype) return true;
  const none = inspectFunction(fn, ({ own, inner }) => {
    for (const { value: scope } of own(inner("[[Scopes]]").objectId).result) {
      if (!scope?.objectId) continue;
      if (scope.description === "Global") return true;
      if (scope.description.startsWith("With Block")) return false;
      if (own(scope.objectId).result.some((p) => names.has(p.name) || p.name === "arguments")) return false;
    }
    return false;
  });
  return none !== true;
}

// Whether the node `outer` is `inner` or holds it.
const encloses = (outer, inner) => outer.start <= inner.start && inner.end <= outer.end;

// What `then` makes of what the inspector knows of `fn`. It gets the `session`, `ask(method, params)`,
// `own(id)`, the properties of the object with that id, and `inner(name)`, an inside of `fn` such as
// `[[Scopes]]`.
// Null when it can't be asked. None of this runs code of the site.
function inspectFunction(fn, then) {
  let session;
  try {
    session = new InspectorSession();
    session.connect();
    // Answered before `post` returns, in the thread the session is for.
    const ask = (method, params) => {
      let reply = null;
      session.post(method, params, (e, r) => {
        reply = e ? null : r;
      });
      return reply;
    };
    globalThis.__brrrtyFunction = fn;
    const { objectId } = ask("Runtime.evaluate", { expression: "globalThis.__brrrtyFunction" }).result;
    const own = (id) => ask("Runtime.getProperties", { objectId: id, ownProperties: true });
    const inner = (name) => own(objectId).internalProperties.find((p) => p.name === name).value;
    return then({ session, ask, own, inner });
  } catch {
    return null;
  } finally {
    delete globalThis.__brrrtyFunction;
    try {
      session?.disconnect();
    } catch {
      // Nothing to disconnect.
    }
  }
}

// Whether `name`, which `fn` uses and doesn't declare, is a member of the global object to it. V8 keeps
// each name around a function that it uses, so one declared nearer is among those. False where that
// isn't certain.
function meansGlobal(fn, name) {
  // Code of `node:vm` can have another global object than this one, with a `Function` of its own.
  if (Object.getPrototypeOf(fn) !== Function.prototype) return false;
  const known = inspectFunction(fn, ({ own, inner }) => {
    for (const { value: scope } of own(inner("[[Scopes]]").objectId).result) {
      if (!scope?.objectId) continue;
      // The last.
      if (scope.description === "Global") return true;
      // (With the name of the function it is in.) The object may have `name`, now or later.
      if (scope.description.startsWith("With Block")) return false;
      // (`arguments` is kept for a function with an `eval` in it, which can declare the name later.)
      if (own(scope.objectId).result.some((p) => p.name === name || p.name === "arguments")) return false;
    }
    return false;
  });
  return known === true;
}

// What `then` makes of the names around `fn` in the set `names`: it gets the functions and objects they
// hold (`held`), the other values as texts (`plain`), how each is declared (`declared`, see `declaredAround`) and the script. Null when any
// of that isn't known.
function lookAround(fn, names, then) {
  const acorn = acornParser();
  if (acorn === null) return null;
  return inspectFunction(fn, ({ session, ask, own, inner }) => {
    const src = Function.prototype.toString.call(fn);
    // The functions and objects themselves, by name.
    const held = new Map();
    const plain = new Map();
    const left = new Set(names);
    // Those that hold `undefined`, or, on an older Node, nothing yet.
    const unsure = [];
    for (const { value: scope } of own(inner("[[Scopes]]").objectId).result) {
      // The global object is the last, and large.
      if (left.size === 0 || !scope?.objectId || scope.description === "Global") break;
      for (const { name, value } of own(scope.objectId).result) {
        if (!left.has(name)) continue;
        // (No value: a `const` the code hasn't come to yet.)
        if (!value) return null;
        if (value.type === "undefined" && (uninitializedReadsAsUndefined ??= readsAsUndefined(ask, own))) {
          // Any script can have the functions beside it.
          if (scope.description === "Script") return null;
          unsure.push(name);
        }
        left.delete(name);
        if (PRIMITIVES.has(value.type) || value.subtype === "null") {
          plain.set(name, `${value.type} ${value.unserializableValue ?? JSON.stringify(value.value)}`);
          continue;
        }
        // Other scripts see the names of the scope they share.
        if (value.subtype === "proxy" || scope.description === "Script") return null;
        ask("Runtime.callFunctionOn", { objectId: value.objectId, functionDeclaration: "function () { globalThis.__brrrtyFunction = this; }" });
        held.set(name, globalThis.__brrrtyFunction);
      }
    }
    if (left.size > 0) return null;
    const { scriptId, lineNumber, columnNumber } = inner("[[FunctionLocation]]").value;
    if (!scriptsRead.has(scriptId)) {
      scriptsRead.set(scriptId, readScript(acorn, scriptText(session, ask, scriptId)));
    }
    const script = scriptsRead.get(scriptId);
    const declared = script && declaredAround(script, script.starts[lineNumber] + columnNumber, src, names);
    if (!declared || !unsure.every((name) => declared.get(name).kind === "const" && declared.get(name).hasItsValue())) return null;
    return then({ held, plain, declared, script });
  });
}

function readScript(acorn, text) {
  // `eval` can declare a `var` nearer than the `const`.
  if (typeof text !== "string" || text.length > LONGEST_SCRIPT || /\beval\b/.test(text)) return null;
  // The likelier kind first.
  const kinds = /^\s*(?:import|export)\b/m.test(text) ? ["module", "script"] : ["script", "module"];
  for (const sourceType of kinds) {
    try {
      return { text, tree: acorn.parse(text, { ...SCRIPT, sourceType }), starts: lineStarts(text) };
    } catch {
      // The other kind, or not JavaScript acorn knows.
    }
  }
  return null;
}
