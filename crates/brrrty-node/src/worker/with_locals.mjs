// Template functions made from text that read the page's data through `with (locals)`, as ejs makes
// them, compiled without the `with` where that changes nothing.
//
// Inside a `with`, V8 looks up every name the slow way, on every use: the data first (through a
// proxy's traps here), then what is outside. A template that searches a list for each of a site's
// posts can take most of a build that way, in 11ty too, and the order check runs it twice more. Which
// names the data has is known when the function is called, so a read of one of those is written out,
//
//   with (locals || {}) { ... year ... title ... }   ->   { ... year ... locals.title ... }
//
// and every other name means what it means outside, where V8 finds it fast. A name of the data is
// still read when and as often as the code reads it, and a function called by one still has the data as
// its `this`.
//
// That is the same only while the data keeps its names and nothing else in the code goes by them, so:
// - the function has ejs's own four parameters and one `with (locals || {})` of its own, and names
//   `locals` nowhere else;
// - nothing in the code may reach a name by its text (`eval`, `arguments`, another `with`);
// - a name the data has is only read in it: not assigned, declared anywhere, or deleted;
// - `known` knows the data: the view of the page's data, where a write refuses the page, or the copy
//   ejs makes for an include. Anything else gets the function as it was written.
const WITH_PARAMS = /^\s*(\w+)\s*,\s*escapeFn\s*,\s*include\s*,\s*rethrow\s*$/;
// Without a loop or a callback each name is looked up a few times: not worth reading the code.
const REPEATS = /\b(?:for|while|function)\b|=>/;
// How many characters of text to keep what was read of, before starting over.
const KEPT_TEXT = 1 << 24;

// Gives `make(args, real)`: for `real`, which `new Function(...args)` made, a function that gives the
// same and runs without the `with` when it can, or null when it never can. `parser` gives acorn or
// null, `Make` is the function constructor.
function withLocalsCompiler(parser, Make, known, compiled = () => {}) {
  // By a function's text: its `without`, or null when its `with` has to stay. ejs makes an include's
  // function again on every call unless its cache is on, and reading one costs far more than calling it.
  const texts = new Map();
  let kept = 0;
  // Gives `without(data)`: the function to call for `data`, or null for the one with its `with`.
  const compilerOf = (params, body, locals) => {
    const at = body.search(/\bwith\s*\(/);
    if (at === -1 || !REPEATS.test(body.slice(at))) return null;
    let found = null;
    try {
      found = readWith(parser, params, body, locals);
    } catch {
      // Not JavaScript acorn knows: it stays as it is.
    }
    if (found === null) return null;
    // By the names the data has of those in the code: pages of one template mostly have the same.
    const made = new Map();
    return (data) => {
      if (data === null || typeof data !== "object" || !known(data) || Symbol.unscopables in data) return null;
      const names = [];
      for (const name of found.reads.keys()) if (name in data) names.push(name);
      for (const name of found.changed) if (name in data) return null;
      // A function called by its name has the data as its `this`, and could add a name to a copy.
      if (Object.getPrototypeOf(data) === null) for (const name of found.called) if (name in data) return null;
      // The message of an error the code catches would name `locals.title`.
      if (found.catches && names.length > 0) return null;
      const key = names.join();
      let fn = made.get(key);
      if (fn === undefined) {
        try {
          fn = new Make(params, withoutWith(body, locals, found, names));
          compiled();
        } catch {
          fn = null;
        }
        made.set(key, fn);
      }
      return fn;
    };
  };
  return (args, real) => {
    if (args.length !== 2 || typeof args[0] !== "string" || typeof args[1] !== "string") return null;
    const [params, body] = args;
    const locals = WITH_PARAMS.exec(params)?.[1];
    if (locals === undefined) return null;
    const text = `${params}\n) {\n${body}`;
    let without = texts.get(text);
    if (without === undefined) {
      without = compilerOf(params, body, locals);
      if (kept + text.length > KEPT_TEXT) {
        texts.clear();
        kept = 0;
      }
      texts.set(text, without);
      kept += text.length;
    }
    if (without === null) return null;
    const standIn = function (...given) {
      return Reflect.apply(without(given[0]) ?? real, this, given);
    };
    Object.defineProperty(standIn, "without", { value: without });
    return standIn;
  };
}

// `body` without its `with`, every line where it was.
function withoutWith(body, locals, found, names) {
  const reads = names.flatMap((name) => found.reads.get(name).map((r) => ({ ...r, name })));
  reads.sort((a, b) => a.start - b.start);
  let out = `${body.slice(0, found.start)}${body.slice(found.start, found.block).replace(/[^\n]+/g, "")}`;
  let from = found.block;
  for (const { start, end, name, short } of reads) {
    out += `${body.slice(from, start)}${short ? `${name}: ` : ""}${locals}.${name}`;
    from = end;
  }
  return out + body.slice(from);
}

// Of the function's `with`: where it is in `body` (`start`, and `block`, its code), where its code
// reads each name (`short`: as `{ name }`), the names it declares, assigns or deletes, those it
// calls, and whether it catches errors. Null when the `with` has to stay whatever the data.
function readWith(parser, params, body, locals) {
  // As `new Function` puts them together.
  const head = `(function anonymous(${params}\n) {\n`;
  const tree = parser()?.parse(`${head}${body}\n})`, { ecmaVersion: "latest", sourceType: "script" });
  const fn = tree?.body[0]?.expression;
  if (tree?.body.length !== 1 || fn?.type !== "FunctionExpression") return null;
  let block = null;
  let stays = false;
  let catches = false;
  const reads = new Map();
  const changed = new Set();
  const called = new Set();
  // The names a pattern binds or assigns.
  const change = (target) => {
    switch (target?.type) {
      case "Identifier":
        changed.add(target.name);
        break;
      case "ArrayPattern":
        target.elements.forEach(change);
        break;
      case "ObjectPattern":
        for (const p of target.properties) change(p.type === "Property" ? p.value : p);
        break;
      case "AssignmentPattern":
        change(target.left);
        break;
      case "RestElement":
        change(target.argument);
        break;
    }
  };
  const visit = (node, inside, nested) => {
    if (stays || node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n, inside, nested);
      return;
    }
    // A regular expression's value, the text in a template.
    if (typeof node.type !== "string") return;
    // Keys and labels, which are no variables.
    let skip = null;
    switch (node.type) {
      case "Identifier":
        if (node.name === locals || node.name === "eval" || node.name === "arguments") stays = true;
        if (inside) {
          if (!reads.has(node.name)) reads.set(node.name, []);
          reads.get(node.name).push({ start: node.start - head.length, end: node.end - head.length, short: false });
        }
        return;
      case "WithStatement": {
        const { object } = node;
        const ours =
          object.type === "LogicalExpression" && object.operator === "||" && object.left.type === "Identifier" && object.left.name === locals &&
          object.right.type === "ObjectExpression" && object.right.properties.length === 0;
        if (block !== null || nested || !ours || node.body.type !== "BlockStatement") {
          stays = true;
          return;
        }
        block = node;
        visit(node.body, true, nested);
        return;
      }
      case "MemberExpression":
        if (!node.computed) skip = "property";
        break;
      case "Property":
        if (node.shorthand && node.value.type === "Identifier") {
          visit(node.value, inside, nested);
          if (inside && !stays) reads.get(node.value.name).at(-1).short = true;
          return;
        }
        if (!node.computed) skip = "key";
        break;
      case "MethodDefinition":
      case "PropertyDefinition":
        if (!node.computed) skip = "key";
        break;
      case "LabeledStatement":
      case "BreakStatement":
      case "ContinueStatement":
        skip = "label";
        break;
      case "MetaProperty":
        return;
      case "TryStatement":
        if (inside) catches = true;
        break;
    }
    // Outside the `with`, the function's own names are not the data's.
    if (inside) {
      if (/^(?:Assignment|ForIn|ForOf)(?:Expression|Statement)$/.test(node.type)) change(node.left);
      else if (node.type === "UpdateExpression" || (node.type === "UnaryExpression" && node.operator === "delete")) change(node.argument);
      else if (node.type === "VariableDeclarator" || node.type.startsWith("Class")) change(node.id);
      else if (node.type === "CatchClause") change(node.param);
      else if (node.type === "CallExpression" && node.callee.type === "Identifier") called.add(node.callee.name);
      else if (node.type === "TaggedTemplateExpression" && node.tag.type === "Identifier") called.add(node.tag.name);
      else if (/Function/.test(node.type)) {
        change(node.id);
        node.params.forEach(change);
      }
    }
    const deeper = nested || /Function|^Class/.test(node.type);
    for (const k of Object.keys(node)) if (k !== "type" && k !== skip) visit(node[k], inside, deeper);
  };
  visit(fn.body, false, false);
  if (stays || block === null) return null;
  return { start: block.start - head.length, block: block.body.start - head.length, reads, changed, called, catches };
}
