// Whether a name a function reads from around it is a constant: a `const` that holds a text, a number,
// a boolean, `null` or `undefined`. Nothing can give such a name another value, nor change the one it
// has, so what the function reads there is the same in every call (see pure.mjs).
//
// Two things are needed for that. V8 knows what each name around a closure holds now (`[[Scopes]]`),
// but not how it was declared. The script's text says how, once it is known where in it the function is.

// Longer scripts aren't parsed: bundles, which are no site's own code.
const LONGEST_SCRIPT = 1 << 20;

const PRIMITIVES = new Set(["string", "number", "boolean", "bigint", "undefined"]);

// By a script's id: `{ text, tree, starts }`, or null for one that can't be read.
const scriptsRead = new Map();

// The names a declaration's pattern gives a value.
function namesIn(pattern, out = []) {
  switch (pattern?.type) {
    case "Identifier":
      out.push(pattern.name);
      break;
    case "ArrayPattern":
      for (const e of pattern.elements) namesIn(e, out);
      break;
    case "ObjectPattern":
      for (const p of pattern.properties) namesIn(p.type === "RestElement" ? p : p.value, out);
      break;
    case "AssignmentPattern":
      namesIn(pattern.left, out);
      break;
    case "RestElement":
      namesIn(pattern.argument, out);
      break;
  }
  return out;
}

const isFunctionNode = (node) => FUNCTIONS.has(node.type) || node.type === "ArrowFunctionExpression";

function childNodes(node) {
  return Object.values(node).flat().filter((c) => c !== null && typeof c === "object" && typeof c.type === "string");
}

// The names `node` declares for the code in it, each with whether it is a `const`.
const declaredIn = new WeakMap();
function declarationsOf(node) {
  let found = declaredIn.get(node);
  if (found !== undefined) return found;
  declaredIn.set(node, (found = new Map()));
  const add = (names, constant) => {
    // Declared twice, it is no `const` for certain.
    for (const name of names) found.set(name, constant && !found.has(name));
  };
  const statement = (s) => {
    if (s.type.startsWith("Export") && s.declaration) s = s.declaration;
    if (s.type === "VariableDeclaration") for (const d of s.declarations) add(namesIn(d.id), s.kind === "const");
    else if (s.type === "ImportDeclaration") add(s.specifiers.map((i) => i.local.name), false);
    else if (s.id) add([s.id.name], false);
  };
  // `var`s, and functions declared in a block, which are a name of the whole function too.
  const hoisted = (inside) => {
    for (const child of childNodes(inside)) {
      if (child.type === "VariableDeclaration" && child.kind === "var") for (const d of child.declarations) add(namesIn(d.id), false);
      if (child.type === "FunctionDeclaration" && child.id && inside !== node && inside !== node.body) add([child.id.name], false);
      if (!isFunctionNode(child)) hoisted(child);
    }
  };
  if (isFunctionNode(node)) {
    if (node.id) add([node.id.name], false);
    for (const p of node.params) add(namesIn(p), false);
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
    add(namesIn(node.param), false);
  } else if (node.type === "ClassDeclaration" || node.type === "ClassExpression") {
    if (node.id) add([node.id.name], false);
  }
  return found;
}

// Whether each of `names` is a `const` where the function that starts around `at` is, whose text is `src`.
function declaredConst({ text, tree }, at, src, names) {
  // What holds the function, from the whole script inwards.
  const around = [];
  let node = tree;
  while (node !== undefined) {
    if (node.type === "WithStatement") return false;
    around.push(node);
    node = childNodes(node).find((c) => c.start <= at && at < c.end);
  }
  while (around.length > 0 && !isFunctionNode(around.at(-1))) around.pop();
  const fn = around.pop();
  if (fn === undefined || text.slice(fn.start, fn.end) !== src) return false;
  around.reverse();
  return [...names].every((name) => {
    const nearest = around.find((n) => declarationsOf(n).has(name));
    return nearest !== undefined && declarationsOf(nearest).get(name);
  });
}

function areOuterConstants(fn, names) {
  const acorn = acornParser();
  if (acorn === null) return false;
  let session;
  try {
    const src = Function.prototype.toString.call(fn);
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
    const left = new Set(names);
    for (const { value: scope } of own(inner("[[Scopes]]").objectId).result) {
      // The global object is the last, and large.
      if (left.size === 0 || !scope?.objectId || scope.description === "Global") break;
      for (const { name, value } of own(scope.objectId).result) {
        if (!left.has(name)) continue;
        // (No value: a `const` the code hasn't come to yet.)
        if (!value || !(PRIMITIVES.has(value.type) || value.subtype === "null")) return false;
        left.delete(name);
      }
    }
    if (left.size > 0) return false;
    const { scriptId, lineNumber, columnNumber } = inner("[[FunctionLocation]]").value;
    if (!scriptsRead.has(scriptId)) {
      ask("Debugger.enable");
      const text = ask("Debugger.getScriptSource", { scriptId })?.scriptSource;
      ask("Debugger.disable");
      scriptsRead.set(scriptId, readScript(acorn, text));
    }
    const script = scriptsRead.get(scriptId);
    return script !== null && declaredConst(script, script.starts[lineNumber] + columnNumber, src, names);
  } catch {
    return false;
  } finally {
    delete globalThis.__brrrtyFunction;
    try {
      session?.disconnect();
    } catch {
      // Nothing to disconnect.
    }
  }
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
