// A small function of the site as a tree Brrrty can follow by itself, so that a page's computed
// value takes no trip to Node: `(data) => data.deleted || data.draft`. Brrrty's side is
// `data/plain.rs` in brrrty-core, which says what each part does.
//
// Whatever isn't in the subset becomes `["?"]`. Brrrty only asks Node to run the function where its
// evaluation comes to such a part, so one the page's data doesn't lead to costs nothing. The rest
// of the function can't change what the parts before it mean: names are followed only where they
// are declared, and a function that declares one twice isn't followed at all.

const PLAIN_METHODS = new Set(["replace", "startsWith", "endsWith", "includes"]);
const UNFOLLOWED = ["?"];
// Functions whose first step isn't in the subset, whatever comes after it: the tree would only say to
// ask Node. Told by the text, as the parser takes milliseconds to load. Any other goes to the parser.
//
// Nothing but a look up, by a name that is itself read: `(data) => data.languages[data.lang].dir`. An
// optional `?.` may end before it.
const LOOKS_UP = /^(?:\(\s*[\w$]+\s*\)|[\w$]+)\s*=>\s*(?:\{\s*return[ \t]+)?[A-Za-z_$][\w$]*(?:\s*\.\s*[\w$]+|\s*\[\s*(?:\d+|"[^"\\]*"|'[^'\\]*'|[A-Za-z_$][\w$.]*)\s*\])*\s*;?\s*\}?$/;
const BY_A_NAME_READ = /\[\s*[A-Za-z_$]/;
// One that starts with a name from around it: `(data) => helper(data.page.url) || other`. What an
// expression starts with is worked out first.
const STARTS_WITH = /^(?:\(\s*([\w$]+)\s*\)|([\w$]+))\s*=>\s*(?:\{\s*return[ \t]+)?([A-Za-z_$][\w$]*)/;
const FOLLOWED_NAMES = new Set(["undefined", "Boolean", "true", "false", "null"]);

function leavesAtOnce(text) {
  if (BY_A_NAME_READ.test(text) && LOOKS_UP.test(text)) return true;
  const start = STARTS_WITH.exec(text);
  return start !== null && start[3] !== (start[1] ?? start[2]) && !FOLLOWED_NAMES.has(start[3]);
}

function plainTree(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn || isNative(fn)) return null;
  const text = Function.prototype.toString.call(fn);
  // A method, a class or an `async` function isn't followed.
  if (text.length > 4000 || !/^(?:function\b|\(|[A-Za-z_$][\w$]*\s*=>)/.test(text)) return null;
  if (leavesAtOnce(text)) return null;
  const acorn = acornParser();
  if (acorn === null) return null;
  let root;
  try {
    root = acorn.parse(`(${text})`, { ecmaVersion: "latest", sourceType: "script" }).body[0].expression;
  } catch {
    return null;
  }
  if (root.async || root.generator || root.params.length !== 1 || root.params[0].type !== "Identifier") return null;
  const param = root.params[0].name;

  const declared = [param];
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n);
      return;
    }
    if (node.type === "VariableDeclarator") declaredNames(node.id, declared);
    if ((node.type === "FunctionDeclaration" || node.type === "ClassDeclaration") && node.id) declared.push(node.id.name);
    for (const k in node) visit(node[k]);
  };
  visit(root.body);
  if (new Set(declared).size !== declared.length || declared.includes("undefined") || declared.includes("Boolean")) return null;

  // Names a plain object or text has without the site giving it any.
  const inherited = (name) => name in Object.prototype;
  // The place of an item in a list, as the name it is read by.
  const index = (node) => node.type === "Literal" && Number.isInteger(node.value) && node.value >= 0 && node.value < 4294967295;
  const text_ = (node) => node.type === "Literal" && typeof node.value === "string" && wellFormed(node.value);

  const expression = (node, scope) => {
    const go = (n) => expression(n, scope);
    switch (node.type) {
      case "Literal":
        if (node.regex || node.bigint) return UNFOLLOWED;
        if (typeof node.value === "string" && !wellFormed(node.value)) return UNFOLLOWED;
        return ["value", node.value];
      case "Identifier":
        if (node.name === "undefined") return ["undefined"];
        return scope.has(node.name) ? ["name", node.name] : UNFOLLOWED;
      case "ChainExpression":
        return ["chain", go(node.expression)];
      case "MemberExpression": {
        const key = node.computed ? (text_(node.property) || index(node.property) ? String(node.property.value) : null) : node.property.type === "Identifier" ? node.property.name : null;
        if (key === null || inherited(key)) return UNFOLLOWED;
        // Whether a text, a number and a boolean have nothing of that name.
        const bare = !/^\d+$/.test(key) && ![String, Number, Boolean].some((c) => key in c.prototype) && key !== "length";
        return ["get", go(node.object), key, node.optional, bare];
      }
      case "UnaryExpression":
        return node.operator === "!" ? ["not", go(node.argument)] : UNFOLLOWED;
      case "LogicalExpression":
        return [node.operator, go(node.left), go(node.right)];
      case "ConditionalExpression":
        return ["if", go(node.test), go(node.consequent), go(node.alternate)];
      case "BinaryExpression":
        return ["===", "!==", "==", "!=", "+"].includes(node.operator) ? [node.operator, go(node.left), go(node.right)] : UNFOLLOWED;
      case "TemplateLiteral": {
        const texts = node.quasis.map((q) => q.value.cooked);
        return texts.every(wellFormed) ? ["text", texts, node.expressions.map(go)] : UNFOLLOWED;
      }
      case "CallExpression": {
        const { callee, arguments: args } = node;
        if (node.optional) return UNFOLLOWED;
        if (callee.type === "Identifier") return callee.name === "Boolean" && args.length === 1 && args[0].type !== "SpreadElement" && isNative(Boolean) ? ["not", ["not", go(args[0])]] : UNFOLLOWED;
        if (callee.type !== "MemberExpression" || callee.computed || callee.optional) return UNFOLLOWED;
        const name = callee.property.name;
        if (!PLAIN_METHODS.has(name) || isPatched(name) || args.length !== (name === "replace" ? 2 : 1) || !args.every(text_)) return UNFOLLOWED;
        // `$&` and the like stand for what was found.
        if (name === "replace" && args[1].value.includes("$")) return UNFOLLOWED;
        return ["call", name, go(callee.object), args.map((a) => a.value)];
      }
      default:
        return UNFOLLOWED;
    }
  };

  const block = (nodes, outer) => {
    const scope = new Set(outer);
    return nodes.map((node) => statement(node, scope));
  };
  const statement = (node, scope) => {
    switch (node.type) {
      case "EmptyStatement":
        return ["block", []];
      case "ExpressionStatement":
        return node.directive === undefined ? UNFOLLOWED : ["block", []];
      case "BlockStatement":
        return ["block", block(node.body, scope)];
      case "ReturnStatement":
        return ["return", node.argument === null ? ["undefined"] : expression(node.argument, scope)];
      case "IfStatement":
        return ["when", expression(node.test, scope), block([node.consequent], scope), node.alternate === null ? [] : block([node.alternate], scope)];
      case "VariableDeclaration": {
        if (node.kind !== "const" && node.kind !== "let") return UNFOLLOWED;
        const made = [];
        for (const d of node.declarations) {
          if (d.id.type !== "Identifier") return UNFOLLOWED;
          made.push(["let", d.id.name, d.init === null ? ["undefined"] : expression(d.init, scope)]);
          scope.add(d.id.name);
        }
        return ["block", made];
      }
      default:
        return UNFOLLOWED;
    }
  };
  const start = new Set([param]);
  const body = root.body.type === "BlockStatement" ? block(root.body.body, start) : [["return", expression(root.body, start)]];
  // Nothing before the first step it can't follow: Node may as well be asked each time.
  const first = body[0];
  if (first !== undefined && (first === UNFOLLOWED || first[1] === UNFOLLOWED)) return null;
  return [param, body];
}
