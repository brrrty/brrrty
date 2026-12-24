// Whether a function from the site is provably pure, so Brrrty may remember what it returned for
// the same plain arguments instead of calling it again. The proof is from the function's own
// text and is deliberately narrow: every name it uses is one it declares itself (a parameter, a
// `const`, an inner function) or one of a few built-ins that keep no state, it never reads
// `this` or `arguments`, and it never assigns to a built-in. A function that fails any check,
// or whose text the scan below can't follow, is not pure: it is called every time, in order.

const PURE_GLOBALS = new Map([
  ["String", null],
  ["Number", null],
  ["Boolean", null],
  ["Math", new Set(["abs", "ceil", "floor", "round", "trunc", "min", "max", "pow", "sqrt", "sign", "log", "log2", "log10", "exp", "PI", "E"])],
  ["JSON", new Set(["stringify", "parse"])],
  ["Array", new Set(["isArray", "from", "of"])],
  ["Object", new Set(["keys", "values", "entries", "fromEntries", "hasOwn", "is"])],
  ["Set", null],
  ["RegExp", false],
  ["parseInt", null],
  ["parseFloat", null],
  ["isNaN", null],
  ["isFinite", null],
  ["encodeURIComponent", null],
  ["decodeURIComponent", null],
  ["encodeURI", null],
  ["decodeURI", null],
  ["undefined", null],
  ["NaN", null],
  ["Infinity", null],
]);

const PURE_KEYWORDS = new Set([
  "typeof", "return", "if", "else", "for", "while", "do", "break", "continue", "new", "in", "of", "instanceof",
  "switch", "case", "default", "void", "throw", "try", "catch", "finally", "true", "false", "null", "const", "let", "var", "function",
]);

const BANNED_NAMES = new Set(["prototype", "constructor", "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__"]);

const ASSIGN_OPS = new Set(["=", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=", "||=", "??=", "++", "--"]);

const PUNCTS = [
  ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=",
  "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>",
];

const REGEX_AFTER_WORDS = new Set(["return", "typeof", "in", "of", "instanceof", "new", "delete", "void", "throw", "case", "do", "else"]);

// The tokens of `src` (`{ t: "id" | "p" | "x", v }`; `x` is a literal), or null when something
// isn't followed: the caller then calls the function every time.
function pureTokens(src) {
  const out = [];
  let i = 0;
  const n = src.length;
  const isIdStart = (c) => /[A-Za-z_$]/.test(c);
  const isId = (c) => /[A-Za-z0-9_$]/.test(c);
  // A template's text and its `${}` parts, from just after the opening backtick.
  const template = () => {
    while (i < n) {
      const c = src[i];
      if (c === "\\") i += 2;
      else if (c === "`") {
        i++;
        return true;
      } else if (c === "$" && src[i + 1] === "{") {
        i += 2;
        let depth = 1;
        const saved = out.length;
        while (i < n && depth > 0) {
          const before = i;
          if (!step()) return false;
          const last = out[out.length - 1];
          if (out.length > saved && last.t === "p" && i > before) {
            if (last.v === "{") depth++;
            else if (last.v === "}") {
              depth--;
              if (depth === 0) out.pop();
            }
          }
        }
        if (depth !== 0) return false;
        out.push({ t: "p", v: "+" });
      } else i++;
    }
    return false;
  };
  function step() {
    const c = src[i];
    if (/\s/.test(c)) {
      i++;
      return true;
    }
    if (c === "/" && src[i + 1] === "/") {
      while (i < n && src[i] !== "\n") i++;
      return true;
    }
    if (c === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end < 0) return false;
      i = end + 2;
      return true;
    }
    if (c === '"' || c === "'") {
      i++;
      while (i < n && src[i] !== c) {
        if (src[i] === "\\") i++;
        else if (src[i] === "\n") return false;
        i++;
      }
      if (i >= n) return false;
      i++;
      out.push({ t: "x", v: "s" });
      return true;
    }
    if (c === "`") {
      i++;
      if (!template()) return false;
      out.push({ t: "x", v: "s" });
      return true;
    }
    if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isId(src[j])) j++;
      out.push({ t: "id", v: src.slice(i, j) });
      i = j;
      return true;
    }
    if (/[0-9]/.test(c) || (c === "." && /[0-9]/.test(src[i + 1] || ""))) {
      let j = i + 1;
      while (j < n && /[0-9A-Za-z_.]/.test(src[j])) j++;
      out.push({ t: "x", v: "n" });
      i = j;
      return true;
    }
    if (c === "/") {
      const prev = out[out.length - 1];
      const regex = prev === undefined || (prev.t === "p" && ![")", "]", "}"].includes(prev.v)) || (prev.t === "id" && REGEX_AFTER_WORDS.has(prev.v));
      if (regex) {
        let j = i + 1;
        let inClass = false;
        while (j < n) {
          const d = src[j];
          if (d === "\n") return false;
          if (d === "\\") j++;
          else if (d === "[") inClass = true;
          else if (d === "]") inClass = false;
          else if (d === "/" && !inClass) break;
          j++;
        }
        if (j >= n) return false;
        j++;
        while (j < n && isId(src[j])) j++;
        out.push({ t: "x", v: "r" });
        i = j;
        return true;
      }
    }
    for (const p of PUNCTS) {
      if (src.startsWith(p, i)) {
        if (p === "?." && /[0-9]/.test(src[i + 2] || "")) continue;
        out.push({ t: "p", v: p });
        i += p.length;
        return true;
      }
    }
    if ("{}()[];,.:?!~+-*/%<>=&|^".includes(c)) {
      out.push({ t: "p", v: c });
      i++;
      return true;
    }
    return false;
  }
  while (i < n) if (!step()) return null;
  return out;
}

// The index of the token that closes the bracket at `open`, or -1.
function pureClose(tokens, open) {
  const pairs = { "(": ")", "[": "]", "{": "}" };
  const stack = [];
  for (let k = open; k < tokens.length; k++) {
    const t = tokens[k];
    if (t.t !== "p") continue;
    if (pairs[t.v]) stack.push(pairs[t.v]);
    else if (t.v === ")" || t.v === "]" || t.v === "}") {
      if (stack.pop() !== t.v) return -1;
      if (stack.length === 0) return k;
    }
  }
  return -1;
}

// The names in a parameter list `tokens[open..close]` that is only names, commas and a rest
// `...`: no defaults and no patterns, which could name something outside. Null otherwise.
function pureParams(tokens, open, close) {
  const names = [];
  for (let k = open + 1; k < close; k++) {
    const t = tokens[k];
    if (t.t === "id" && !PURE_KEYWORDS.has(t.v)) names.push(t.v);
    else if (t.t === "p" && (t.v === "," || t.v === "...")) continue;
    else return null;
  }
  return names;
}

const isOpen = (t) => t.t === "p" && (t.v === "(" || t.v === "[" || t.v === "{");
const isClose = (t) => t.t === "p" && (t.v === ")" || t.v === "]" || t.v === "}");

// The index of the opener that the closer at `close` ends, or -1.
function pureOpener(tokens, close) {
  let depth = 0;
  for (let k = close; k >= 0; k--) {
    if (isClose(tokens[k])) depth++;
    else if (isOpen(tokens[k]) && --depth === 0) return k;
  }
  return -1;
}

// Where the expression that starts at `start` ends (exclusive): at a `,` `;` or unmatched closer.
function exprEnd(tokens, start) {
  let depth = 0;
  for (let k = start; k < tokens.length; k++) {
    const t = tokens[k];
    if (isOpen(t)) depth++;
    else if (isClose(t)) {
      if (depth === 0) return k;
      depth--;
    } else if (depth === 0 && t.t === "p" && (t.v === "," || t.v === ";")) return k;
  }
  return tokens.length;
}

// Where an arrow or function body that starts at `start` ends (exclusive).
function bodyEnd(tokens, start) {
  if (tokens[start] && tokens[start].t === "p" && tokens[start].v === "{") {
    const close = pureClose(tokens, start);
    return close < 0 ? -1 : close + 1;
  }
  return exprEnd(tokens, start);
}

// Where the block that holds the declaration at `k` ends (exclusive): at its closing brace. A
// `for (let ...)` head reaches through the loop's body.
function blockEnd(tokens, k) {
  let depth = 0;
  for (let j = k + 1; j < tokens.length; j++) {
    const t = tokens[j];
    if (isOpen(t)) depth++;
    else if (isClose(t)) {
      if (depth > 0) {
        depth--;
        continue;
      }
      if (t.v === ")") {
        const open = pureOpener(tokens, j);
        const head = tokens[open - 1];
        if (open > 0 && head.t === "id" && head.v === "for") return bodyEnd(tokens, j + 1) < 0 ? -1 : Math.max(bodyEnd(tokens, j + 1), j + 1);
      }
      return j;
    }
  }
  return tokens.length;
}

const NEVER = ["this", "arguments", "eval", "super", "with", "yield", "await", "async", "import", "class", "delete", "debugger", "static"];

function analyzePure(fn) {
  if (typeof fn !== "function") return false;
  let src;
  try {
    src = Function.prototype.toString.call(fn);
  } catch {
    return false;
  }
  const tokens = pureTokens(src);
  if (tokens === null || tokens.length === 0) return false;
  // Every declaration is a name with the token range it is visible in (`from` inclusive, `to`
  // exclusive): a use counts as the function's own only inside such a range, so a name that is
  // declared in one scope and used free in another is not mistaken for a local.
  const decls = [];
  const declare = (name, from, to) => {
    decls.push({ name, from, to });
    return to >= 0;
  };
  const isDeclared = (name, at) => decls.some((d) => d.name === name && d.from <= at && at < d.to);
  let bodyStart;
  const first = tokens[0];
  if (first.t === "id" && first.v === "function") {
    let k = 1;
    if (tokens[k] && tokens[k].v === "*") return false;
    const nameAt = tokens[k] && tokens[k].t === "id" ? k++ : -1;
    if (!tokens[k] || tokens[k].v !== "(") return false;
    const close = pureClose(tokens, k);
    const names = close < 0 ? null : pureParams(tokens, k, close);
    if (names === null || !tokens[close + 1] || tokens[close + 1].v !== "{") return false;
    const end = bodyEnd(tokens, close + 1);
    if (end < 0) return false;
    if (nameAt >= 0) declare(tokens[nameAt].v, 0, end);
    for (const nm of names) declare(nm, 0, end);
    bodyStart = close + 1;
  } else if (first.t === "id" && !PURE_KEYWORDS.has(first.v) && tokens[1] && tokens[1].v === "=>") {
    const end = bodyEnd(tokens, 2);
    if (end < 0) return false;
    declare(first.v, 0, end);
    bodyStart = 2;
  } else if (first.t === "p" && first.v === "(") {
    const close = pureClose(tokens, 0);
    const names = close < 0 ? null : pureParams(tokens, 0, close);
    if (names === null || !tokens[close + 1] || tokens[close + 1].v !== "=>") return false;
    const end = bodyEnd(tokens, close + 2);
    if (end < 0) return false;
    for (const nm of names) declare(nm, 0, end);
    bodyStart = close + 2;
  } else {
    // A method, a class, `async`: not followed.
    return false;
  }
  // Declarations in the body: arrow parameters, inner functions, `const`/`let`/`var`, `catch`.
  for (let k = bodyStart; k < tokens.length; k++) {
    const t = tokens[k];
    if (t.t === "p" && t.v === "=>") {
      const before = tokens[k - 1];
      const end = bodyEnd(tokens, k + 1);
      if (end < 0) return false;
      if (before.t === "id") declare(before.v, k - 1, end);
      else if (before.t === "p" && before.v === ")") {
        const open = pureOpener(tokens, k - 1);
        const names = open < 0 ? null : pureParams(tokens, open, k - 1);
        if (names === null) return false;
        for (const nm of names) declare(nm, open, end);
      } else return false;
    } else if (t.t === "id" && t.v === "function") {
      let j = k + 1;
      if (tokens[j] && tokens[j].v === "*") return false;
      const nameAt = tokens[j] && tokens[j].t === "id" ? j++ : -1;
      if (!tokens[j] || tokens[j].v !== "(") return false;
      const close = pureClose(tokens, j);
      const names = close < 0 ? null : pureParams(tokens, j, close);
      if (names === null || !tokens[close + 1] || tokens[close + 1].v !== "{") return false;
      const end = bodyEnd(tokens, close + 1);
      if (end < 0) return false;
      for (const nm of names) declare(nm, j, end);
      if (nameAt >= 0) {
        // A declaration names the function in its block; an expression only inside itself.
        const prev = tokens[k - 1];
        const statement = prev === undefined || (prev.t === "p" && (prev.v === ";" || prev.v === "{" || prev.v === "}"));
        const to = statement ? blockEnd(tokens, k) : end;
        if (to < 0) return false;
        declare(tokens[nameAt].v, k, Math.max(to, end));
      }
    } else if (t.t === "id" && (t.v === "const" || t.v === "let" || t.v === "var")) {
      const next = tokens[k + 1];
      if (!next || next.t !== "id" || PURE_KEYWORDS.has(next.v)) return false;
      const to = blockEnd(tokens, k);
      if (to < 0) return false;
      declare(next.v, k, to);
      // `let a = 1, b = 2`: a name after a comma at this level is declared as well.
      let depth = 0;
      for (let j = k + 2; j < tokens.length; j++) {
        const u = tokens[j];
        if (isOpen(u)) depth++;
        else if (isClose(u)) {
          if (depth === 0) break;
          depth--;
        } else if (depth === 0 && u.t === "p" && u.v === ";") break;
        else if (depth === 0 && u.t === "p" && u.v === ",") {
          const nx = tokens[j + 1];
          if (nx && nx.t === "id" && tokens[j + 2] && (tokens[j + 2].v === "=" || tokens[j + 2].v === "," || tokens[j + 2].v === ";")) declare(nx.v, k, to);
        }
      }
    } else if (t.t === "id" && t.v === "catch") {
      if (tokens[k + 1] && tokens[k + 1].v === "(") {
        const nm = tokens[k + 2];
        if (!nm || nm.t !== "id" || !tokens[k + 3] || tokens[k + 3].v !== ")" || !tokens[k + 4] || tokens[k + 4].v !== "{") return false;
        const end = bodyEnd(tokens, k + 4);
        if (end < 0) return false;
        declare(nm.v, k, end);
      }
    }
  }
  for (let k = bodyStart; k < tokens.length; k++) {
    const t = tokens[k];
    const prev = tokens[k - 1];
    if (t.t === "p") {
      if (t.v === "[" && prev && (prev.t === "x" || (prev.t === "id" && !PURE_KEYWORDS.has(prev.v)) || (prev.t === "p" && (prev.v === ")" || prev.v === "]" || prev.v === "?.")))) {
        // Member access by a computed key: the key can name `constructor` without spelling it.
        // Only a number, or one local (a loop index), is followed; a local key may hold any
        // string, so its result is never indexed or called straight away.
        const close = pureClose(tokens, k);
        if (close !== k + 2) return false;
        const key = tokens[k + 1];
        const numeric = key.t === "x" && key.v === "n";
        if (!numeric && !(key.t === "id" && isDeclared(key.v, k))) return false;
        const after = tokens[close + 1];
        if (!numeric && after && after.t === "p" && (after.v === "[" || after.v === "(" || after.v === "?.")) return false;
      }
      continue;
    }
    if (t.t !== "id") continue;
    if (prev && prev.t === "p" && (prev.v === "." || prev.v === "?.")) {
      if (BANNED_NAMES.has(t.v)) return false;
      continue;
    }
    if (BANNED_NAMES.has(t.v)) return false;
    if (NEVER.includes(t.v)) return false;
    if (PURE_KEYWORDS.has(t.v)) continue;
    if (isDeclared(t.v, k)) continue;
    if (!PURE_GLOBALS.has(t.v)) return false;
    const next = tokens[k + 1];
    if (prev && prev.t === "p" && (prev.v === "++" || prev.v === "--")) return false;
    const members = PURE_GLOBALS.get(t.v);
    if (next && next.t === "p" && next.v === "[") return false;
    if (next && next.t === "p" && ASSIGN_OPS.has(next.v)) return false;
    if (next && next.t === "p" && next.v === ".") {
      const member = tokens[k + 2];
      if (members === false || !member || member.t !== "id" || BANNED_NAMES.has(member.v)) return false;
      if (members !== null && !members.has(member.v)) return false;
      const after = tokens[k + 3];
      if (after && after.t === "p" && ASSIGN_OPS.has(after.v)) return false;
    }
    // `new RegExp(...)` and `RegExp(...)` make a new object; `RegExp.$1` is shared state.
  }
  return true;
}

const pureCache = new WeakMap();

// Whether calling `fn` with `args` provably neither reads nor changes anything a call before or
// after it could: the order check then has nothing to learn from running the call again. Asked
// before each call. Not changing state isn't enough (a function that only reads a counter another
// one moves follows the order of the calls), so this is the proof above, which allows neither, on
// arguments that can't be changed or shared. Anything not proven is false: the call is replayed.
function touchesNoState(fn, args) {
  if (args.some((a) => a !== null && (typeof a === "object" || typeof a === "function"))) return false;
  if (typeof fn !== "function") return false;
  // A transform runs in the worker's wrapper, which may hand it a Buffer the call before it left.
  if (fn.brrrtyTakesBuffer) return !fn.brrrtyTakesBuffer(...args) && isPureFunction(fn.brrrtyUserFn);
  return isPureFunction(fn);
}

function isPureFunction(fn) {
  // A wrapper the config made adds behavior of its own: not followed.
  if (typeof fn !== "function" || fn.brrrtyUserFn) return false;
  let known = pureCache.get(fn);
  if (known === undefined) {
    try {
      known = analyzePure(fn);
    } catch {
      known = false;
    }
    pureCache.set(fn, known);
  }
  return known;
}
