// Template functions made from text that read the page's data through `with (locals)`, as ejs makes
// them, compiled without the `with` where that changes nothing.
//
// Inside a `with`, V8 looks up every name the slow way, on every use: the data first, then what is
// outside. A template that searches a list for each of a site's posts can take most of a build that
// way, in 11ty too, and the order check runs it twice more. Which names the data has is known when
// the function is called, so those become variables of the block,
//
//   with (locals || {}) { ... title ... }   ->   { let {title} = locals; { ... title ... } }
//
// and every other name means what it means outside, where V8 finds it fast.
//
// That is the same only when nothing else can see the data or change it while the function runs, so:
// - the function has ejs's own four parameters, one `with (locals || {})` of its own, and names
//   `locals` nowhere else. ejs hands it a fresh copy of the data, an object without a prototype (from
//   3.1.7 on); any other object, or a proxy, gets the function as it was written;
// - nothing in the code may reach a name by its text (`eval`, `arguments`, another `with`);
// - a name the data has is only read: not assigned, declared with `var` or `function`, deleted, or
//   called (a call through the `with` has the data as its `this`).
const WITH_PARAMS = /^\s*(\w+)\s*,\s*escapeFn\s*,\s*include\s*,\s*rethrow\s*$/;
// Without a loop or a callback each name is looked up a few times: not worth reading the code.
const REPEATS = /\b(?:for|while|function)\b|=>/;

// Gives `make(args, real)`: for `real`, which `new Function(...args)` made, a function that gives the
// same and runs without the `with` when it can, or null when it never can. `parser` gives acorn or
// null, `Make` is the function constructor and `isProxy` Node's.
function withLocalsCompiler(parser, Make, isProxy, compiled = () => {}) {
  return (args, real) => {
    if (args.length !== 2 || typeof args[0] !== "string" || typeof args[1] !== "string") return null;
    const [params, body] = args;
    const locals = WITH_PARAMS.exec(params)?.[1];
    if (locals === undefined) return null;
    const at = body.search(/\bwith\s*\(/);
    if (at === -1 || !REPEATS.test(body.slice(at))) return null;
    const found = readWith(parser, params, body, locals);
    if (found === null) return null;
    // By the names the data has of those in the code: pages of one template mostly have the same.
    const made = new Map();
    const without = (data) => {
      if (data === null || typeof data !== "object" || isProxy(data) || Object.getPrototypeOf(data) !== null || Symbol.unscopables in data) return null;
      const names = [];
      for (const name of found.names) {
        const d = Object.getOwnPropertyDescriptor(data, name);
        if (d === undefined) continue;
        if (!("value" in d) || found.notOnlyRead.has(name)) return null;
        names.push(name);
      }
      const key = names.join();
      let fn = made.get(key);
      if (fn === undefined) {
        const open = body.slice(found.start, found.inside).replace(/[^\n]+/g, "");
        const text = `${body.slice(0, found.start)}{let {${key}}=${locals};{${open}${body.slice(found.inside, found.end)}}${body.slice(found.end)}`;
        try {
          fn = new Make(params, text);
          compiled();
        } catch {
          fn = null;
        }
        made.set(key, fn);
      }
      return fn;
    };
    const standIn = function (...given) {
      return Reflect.apply(without(given[0]) ?? real, this, given);
    };
    Object.defineProperty(standIn, "without", { value: without });
    return standIn;
  };
}

// Where the function's `with` is in `body`, the names in its code, and those of them that are not
// only read; or null when the `with` has to stay whatever the data.
function readWith(parser, params, body, locals) {
  // As `new Function` puts them together.
  const head = `(function anonymous(${params}\n) {\n`;
  let tree;
  try {
    tree = parser()?.parse(`${head}${body}\n})`, { ecmaVersion: "latest", sourceType: "script" });
  } catch {
    return null;
  }
  const fn = tree?.body[0]?.expression;
  if (tree?.body.length !== 1 || fn?.type !== "FunctionExpression") return null;
  let block = null;
  let stays = false;
  const names = new Set();
  // `let` can't be a variable of a `let`.
  const notOnlyRead = new Set(["let"]);
  const write = (target) => {
    switch (target?.type) {
      case "Identifier":
        notOnlyRead.add(target.name);
        break;
      case "ArrayPattern":
        target.elements.forEach(write);
        break;
      case "ObjectPattern":
        for (const p of target.properties) write(p.type === "Property" ? p.value : p);
        break;
      case "AssignmentPattern":
        write(target.left);
        break;
      case "RestElement":
        write(target.argument);
        break;
    }
  };
  const visit = (node, inside, nested) => {
    if (stays || node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n, inside, nested);
      return;
    }
    // Outside the `with` a write is to the function's own name.
    const wrote = inside ? write : () => {};
    switch (node.type) {
      case "Identifier":
        if (node.name === locals || node.name === "eval" || node.name === "arguments") stays = true;
        if (inside) names.add(node.name);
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
      case "AssignmentExpression":
      case "ForInStatement":
      case "ForOfStatement":
        wrote(node.left);
        break;
      case "UpdateExpression":
        wrote(node.argument);
        break;
      case "UnaryExpression":
        if (node.operator === "delete") wrote(node.argument);
        break;
      case "CallExpression":
        wrote(node.callee);
        break;
      case "TaggedTemplateExpression":
        wrote(node.tag);
        break;
      case "VariableDeclaration":
        if (node.kind === "var") for (const d of node.declarations) wrote(d.id);
        break;
      case "FunctionDeclaration":
        wrote(node.id);
        break;
    }
    const deeper = nested || /^(?:Function|ArrowFunction|Class)/.test(node.type);
    for (const k of Object.keys(node)) if (k !== "type") visit(node[k], inside, deeper);
  };
  visit(fn.body, false, false);
  if (stays || block === null) return null;
  return { start: block.start - head.length, inside: block.body.start + 1 - head.length, end: block.body.end - head.length, names, notOnlyRead };
}
