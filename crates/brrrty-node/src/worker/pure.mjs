// Whether a function from the site is provably pure, so Brrrty may remember what it returned for
// the same plain arguments instead of calling it again. The proof is from the function's own
// text and is deliberately narrow. Every name it uses is one of:
// - a local: a parameter, a `const`, an inner function;
// - a `const` from around it that holds a text, a number or the like (see outer.mjs): that is the same
//   value in every call;
// - a helper: a function from around it that is the same one for good, only to call it. It has to pass
//   the same proof, with all it calls (see `isPureFunction`);
// - a table: an object of plain values from around it that nothing changes, only to read a member;
// - a regex from around it that keeps nothing between two uses, only for `R.test(...)`;
// - Nunjucks's `SafeString`, by whatever name it has around it, only for `new`;
// - Luxon's `DateTime`, only to call its methods and read its formats. One that gives the time now shows
//   at the call (see `mayReadClock`);
// - its own name, only to call itself;
// - a built-in below, only in the forms listed there. The time now shows at the call too.
// A table, a helper, its own name and a built-in are the same object in every call, so any other use of them (a member of its own
// name, a built-in under another name) could reach state a call before left there. For the same
// reason it writes only to its locals and to members of an object or array it made itself: any
// other object could be a shared one (`text.trim` is). It never reads `this` or `arguments`. A
// function that fails any check, or whose text the scan below can't follow for certain, is not
// pure: it is called every time, in order.

// `call`: may be called (or constructed). `members`: members that may be called.
// `constants`: members that may be read. `value`: a constant itself.
const PURE_GLOBALS = new Map([
  ["String", { call: true, members: ["fromCharCode", "fromCodePoint"] }],
  ["Number", { call: true, members: ["isInteger", "isFinite", "isNaN", "isSafeInteger", "parseInt", "parseFloat"], constants: ["MAX_SAFE_INTEGER", "MIN_SAFE_INTEGER", "MAX_VALUE", "MIN_VALUE", "EPSILON", "POSITIVE_INFINITY", "NEGATIVE_INFINITY"] }],
  ["Boolean", { call: true }],
  ["Math", { members: ["abs", "ceil", "floor", "round", "trunc", "min", "max", "pow", "sqrt", "sign", "log", "log2", "log10", "exp"], constants: ["PI", "E"] }],
  ["JSON", { members: ["stringify", "parse"] }],
  ["Array", { call: true, members: ["isArray", "from", "of"] }],
  ["Object", { call: true, members: ["keys", "values", "entries", "fromEntries", "hasOwn", "is"] }],
  ["Set", { call: true }],
  // Only for a collection callback (see `keepsNothing`).
  ["Map", { call: true, callback: true }],
  // `RegExp.$1` is shared state.
  ["RegExp", { call: true }],
  ["parseInt", { call: true }],
  ["parseFloat", { call: true }],
  ["isNaN", { call: true }],
  ["isFinite", { call: true }],
  ["encodeURIComponent", { call: true }],
  ["decodeURIComponent", { call: true }],
  ["encodeURI", { call: true }],
  ["decodeURI", { call: true }],
  ["undefined", { value: true }],
  ["NaN", { value: true }],
  ["Infinity", { value: true }],
]);

// `Date` and `Intl` are allowed only as `datesFrom` says: of the forms that can read the clock, those
// where the call shows it.
const DATE_MEMBERS = ["UTC", "parse"];
// Without a date these give the time it is now.
const FORMATS_A_DATE = new Set(["format", "formatToParts"]);

// Luxon's own, which give a new object. A `Date` has no such method (`isPatched` sees one it was given).
const LUXON_SETS = new Set(["setZone", "setLocale"]);

// Functions Brrrty itself put in a built-in's place, which do what the built-in does.
const ownBuiltIns = new WeakSet();
const isBuiltIn = (f) => ownBuiltIns.has(f) || isNative(f);

// Dates are shown in the process's time zone, which is no argument: a proof about them holds while
// the zone is the one the config left. `timeZoneCounts` says one is relied on: a proven function
// builds dates, or a result is remembered for a `Date` it was given (`remembersDate` of a call).
// Then a change of the zone stops the build (see `checkTimeZone` in main.mjs).
let startTimeZone = process.env.TZ;
let timeZoneCounts = false;
// The same for Luxon's settings and classes (see `checkLuxon`).
let luxonCounts = false;

// The methods a built-in may be handed to by name: `list.map(String)`, `list.filter(Boolean)`.
const CALLBACK_METHODS = new Set(["map", "filter", "some", "every", "find", "findIndex", "flatMap"]);

const PURE_KEYWORDS = new Set([
  "typeof", "return", "if", "else", "for", "while", "do", "break", "continue", "new", "in", "of", "instanceof",
  "switch", "case", "default", "void", "throw", "try", "catch", "finally", "true", "false", "null", "const", "let", "var", "function",
]);

const BANNED_NAMES = new Set(["prototype", "constructor", "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__", "caller", "callee",
  "assign", "defineProperty", "defineProperties", "setPrototypeOf", "getPrototypeOf"]);

// Text that names a way to a built-in's shared objects, for a member read by a computed key.
const BANNED_TEXT = /constructor|prototype|__proto__/;
function bannedText(raw) {
  const plain = raw.replace(/\\(?:u\{([0-9a-f]+)\}|u([0-9a-f]{4})|x([0-9a-f]{2})|\r?\n|([^]))/gi, (_, a, b, c, d) => {
    const hex = a || b || c;
    return hex ? String.fromCodePoint(Math.min(parseInt(hex, 16), 0x10ffff)) : d || "";
  });
  return BANNED_TEXT.test(plain);
}

const ASSIGN_OPS = new Set(["=", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=", "||=", "??=", "++", "--"]);

const PUNCTS = [
  ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=",
  "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>",
];

// The words a `/` after which starts a regex. After one of the second set it could be either.
const REGEX_AFTER_WORDS = new Set(["return", "typeof", "in", "instanceof", "new", "delete", "void", "throw", "case", "do", "else"]);
const UNSURE_WORDS = new Set(["of", "let", "yield", "await", "async"]);
const LINE_END = /[\n\r\u2028\u2029]/;

// The tokens of `src` (`{ t: "id" | "p" | "x", v, nl, at, raw }`; `x` is a literal, `nl` says a line
// ended before it, `at` is where it starts, `raw` the text of a string or number), or null when something isn't followed: the caller then calls the function every
// time. A template is a literal, then `+ ( ... ) + literal` for each `${}` part.
function pureTokens(src) {
  const out = [];
  let nl = false;
  let start = 0;
  const push = (t, v, raw) => {
    out.push({ t, v, nl, at: start, raw });
    nl = false;
  };
  let i = 0;
  const n = src.length;
  const isIdStart = (c) => /[A-Za-z_$]/.test(c);
  const isId = (c) => /[A-Za-z0-9_$]/.test(c);
  // A template's text and its `${}` parts, from just after the opening backtick.
  const template = () => {
    push("x", "s");
    let from = i;
    while (i < n) {
      const c = src[i];
      if (c === "\\") i += 2;
      else if (c === "`") {
        return !bannedText(src.slice(from, i++));
      } else if (c === "$" && src[i + 1] === "{") {
        if (bannedText(src.slice(from, i))) return false;
        i += 2;
        push("p", "+");
        push("p", "(");
        for (let depth = 1; depth > 0; ) {
          if (i >= n) return false;
          if (src[i] === "}" && depth === 1) {
            i++;
            break;
          }
          const had = out.length;
          const brace = src[i];
          if (!step()) return false;
          if (out.length === had + 1 && out[had].t === "p") {
            if (brace === "{") depth++;
            else if (brace === "}") depth--;
          }
        }
        push("p", ")");
        push("p", "+");
        push("x", "s");
        from = i;
      } else i++;
    }
    return false;
  };
  function step() {
    const c = src[i];
    start = i;
    if (/\s/.test(c)) {
      if (LINE_END.test(c)) nl = true;
      i++;
      return true;
    }
    if (c === "/" && src[i + 1] === "/") {
      while (i < n && !LINE_END.test(src[i])) i++;
      return true;
    }
    if (c === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end < 0) return false;
      if (LINE_END.test(src.slice(i, end))) nl = true;
      i = end + 2;
      return true;
    }
    // Comments of old web pages, which hide the rest of the line.
    if (src.startsWith("<!--", i) || src.startsWith("-->", i)) return false;
    if (c === '"' || c === "'") {
      const from = ++i;
      while (i < n && src[i] !== c) {
        if (src[i] === "\\") i++;
        else if (src[i] === "\n") return false;
        i++;
      }
      if (i >= n || bannedText(src.slice(from, i))) return false;
      i++;
      push("x", "s", src.slice(from - 1, i));
      return true;
    }
    if (c === "`") {
      i++;
      return template();
    }
    if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isId(src[j])) j++;
      push("id", src.slice(i, j));
      i = j;
      return true;
    }
    if (/[0-9]/.test(c) || (c === "." && /[0-9]/.test(src[i + 1] || ""))) {
      const m = /^(?:0[xob][0-9a-f_]+n?|(?:(?:0|[1-9][0-9_]*)(?:n|\.[0-9_]*)?|\.[0-9_]+)(?:e[+-]?[0-9_]+)?)/i.exec(src.slice(i, i + 400));
      if (m === null || isId(src[i + m[0].length] || "")) return false;
      push("x", "n", m[0]);
      i += m[0].length;
      return true;
    }
    if (c === "/") {
      const at = out.length - 1;
      const prev = out[at];
      let regex = false;
      if (prev === undefined) regex = true;
      else if (prev.t === "p") {
        // After `if (x)`, a block or `++` it could be either.
        if (["}", "++", "--"].includes(prev.v)) return false;
        if (prev.v === ")") {
          const head = out[pureOpener(out, at) - 1];
          if (head && head.t === "id" && ["if", "while", "for", "with"].includes(head.v)) return false;
        } else regex = prev.v !== "]";
      } else if (prev.t === "id" && !isMember(out, at)) {
        if (UNSURE_WORDS.has(prev.v)) return false;
        regex = REGEX_AFTER_WORDS.has(prev.v);
      }
      if (regex) {
        let j = i + 1;
        let inClass = false;
        while (j < n) {
          const d = src[j];
          if (LINE_END.test(d)) return false;
          if (d === "\\") j++;
          else if (d === "[") inClass = true;
          else if (d === "]") inClass = false;
          else if (d === "/" && !inClass) break;
          j++;
        }
        if (j >= n) return false;
        j++;
        while (j < n && isId(src[j])) j++;
        if (bannedText(src.slice(i, j))) return false;
        push("x", "r");
        i = j;
        return true;
      }
    }
    for (const p of PUNCTS) {
      if (src.startsWith(p, i)) {
        if (p === "?." && /[0-9]/.test(src[i + 2] || "")) continue;
        push("p", p);
        i += p.length;
        return true;
      }
    }
    if ("{}()[];,.:?!~+-*/%<>=&|^".includes(c)) {
      push("p", c);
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

// Where the default value at `at` ends (exclusive) when it is a literal, which runs and reads
// nothing: a text, a number (or `-` one), `true`, `false` or `null`. -1 for anything else.
// (`undefined` is a name like any other, and can be declared as something else.)
function pastLiteral(tokens, at) {
  let k = at;
  const is = (t, v) => t !== undefined && t.t === "p" && t.v === v;
  const minus = is(tokens[k], "-");
  if (minus) k++;
  const t = tokens[k];
  const literal = t !== undefined && (t.t === "x" ? t.v === "n" || (!minus && t.v === "s") : !minus && t.t === "id" && ["true", "false", "null"].includes(t.v));
  return literal && (is(tokens[k + 1], ",") || is(tokens[k + 1], ")")) ? k + 1 : -1;
}

// The names in a parameter list `tokens[open..close]` that is only names, each with a literal as its
// default or none, commas, a rest `...` and, with `reads`, patterns (see `patternNames`): no other
// defaults, which could name something outside. Null otherwise.
function pureParams(tokens, open, close, reads = undefined) {
  const names = [];
  for (let k = open + 1; k < close; k++) {
    const t = tokens[k];
    if (t.t === "id" && !PURE_KEYWORDS.has(t.v)) {
      names.push(t.v);
      if (tokens[k + 1].t === "p" && tokens[k + 1].v === "=") {
        const past = pastLiteral(tokens, k + 2);
        if (past < 0) return null;
        k = past - 1;
      }
    } else if (t.t === "p" && (t.v === "," || t.v === "...")) continue;
    else if (reads && isPattern(t)) {
      const inside = patternNames(tokens, k, reads);
      if (inside === null) return null;
      names.push(...inside);
      k = pureClose(tokens, k);
    } else return null;
  }
  return names;
}

const isPattern = (t) => t !== undefined && t.t === "p" && (t.v === "{" || t.v === "[");

// The names that the pattern at `open` gives a value, as in `{ a, b: c, d: [e] }`, or null when it has
// a default, a computed or quoted key, or a key that `reads`, which is asked about each, says no to: a
// key reads a member, as a name after a dot does.
function patternNames(tokens, open, reads) {
  const close = pureClose(tokens, open);
  if (close < 0) return null;
  const is = (k, v) => tokens[k].t === "p" && tokens[k].v === v;
  const isName = (k) => tokens[k].t === "id" && !PURE_KEYWORDS.has(tokens[k].v) && !NEVER.includes(tokens[k].v);
  const names = [];
  const keyed = is(open, "{");
  let k = open + 1;
  while (k < close) {
    if (!keyed && is(k, ",")) {
      k++;
      continue;
    }
    const rest = is(k, "...");
    if (rest) k++;
    else if (keyed) {
      if (tokens[k].t !== "id" || !reads(k)) return null;
      if (is(k + 1, ":")) k += 2;
    }
    if (!rest && isPattern(tokens[k])) {
      const inside = patternNames(tokens, k, reads);
      if (inside === null) return null;
      names.push(...inside);
      k = pureClose(tokens, k) + 1;
    } else if (isName(k)) names.push(tokens[k++].v);
    else return null;
    if (k < close && !is(k++, ",")) return null;
  }
  return names;
}

const isOpen = (t) => t.t === "p" && (t.v === "(" || t.v === "[" || t.v === "{");
const isClose = (t) => t.t === "p" && (t.v === ")" || t.v === "]" || t.v === "}");

// Whether the word at `k` is a member's name (`a.of`), not a word of its own.
const isMember = (tokens, k) => k > 0 && tokens[k - 1].t === "p" && (tokens[k - 1].v === "." || tokens[k - 1].v === "?.");

// Whether the key in `tokens[from..to]` is a number for certain, which names no member that every object
// or list has: a number, or what `-`, `*`, `/` or `%` gives.
function numberKey(tokens, from, to) {
  if (to === from + 1) return tokens[from].t === "x" && tokens[from].v === "n";
  let counts = false;
  for (let k = from, depth = 0; k < to; k++) {
    const t = tokens[k];
    if (isOpen(t)) depth++;
    if (depth === 0) {
      if (t.t === "p" && ["-", "*", "/", "%"].includes(t.v)) counts = true;
      else if (t.t === "p" && t.v !== "." && t.v !== "?.") return false;
      else if (t.t === "id" && PURE_KEYWORDS.has(t.v)) return false;
    }
    if (isClose(t)) depth--;
    if (t.t === "p" && t.v === "{") return false;
  }
  return counts;
}

// Whether a value can end with the token at `k`.
function endsValue(tokens, k) {
  const t = tokens[k];
  if (t === undefined) return false;
  if (t.t === "p") return isClose(t) || t.v === "++" || t.v === "--";
  return t.t === "x" || isMember(tokens, k) || !REGEX_AFTER_WORDS.has(t.v);
}

// Whether the line break before the token at `k` may have ended the statement before it: a scope
// ends there at the latest, so that no name is taken for a local past its scope.
function startsStatement(tokens, k) {
  const t = tokens[k];
  return t.nl && endsValue(tokens, k - 1) && (t.t !== "p" || ["{", "++", "--", "!", "~"].includes(t.v));
}

// The index of the opener that the closer at `close` ends, or -1.
function pureOpener(tokens, close) {
  let depth = 0;
  for (let k = close; k >= 0; k--) {
    if (isClose(tokens[k])) depth++;
    else if (isOpen(tokens[k]) && --depth === 0) return k;
  }
  return -1;
}

// Where the expression that starts at `start` ends (exclusive): at a `,` `;` or unmatched closer,
// at the `:` of a `?` before it, or where a line break may end it.
function exprEnd(tokens, start) {
  let depth = 0;
  let choices = 0;
  for (let k = start; k < tokens.length; k++) {
    const t = tokens[k];
    if (depth === 0 && k > start && startsStatement(tokens, k)) return k;
    if (isOpen(t)) depth++;
    else if (isClose(t)) {
      if (depth === 0) return k;
      depth--;
    } else if (depth === 0 && t.t === "p") {
      if (t.v === "," || t.v === ";") return k;
      if (t.v === "?") choices++;
      else if (t.v === ":" && choices-- === 0) return k;
    }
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
        if (open > 0 && head.t === "id" && head.v === "for") {
          // Without braces, only a body that is an expression is followed.
          let at = j + 1;
          // `if (...)` before it: the loop reaches to the end of what that guards, when there is
          // no `else`.
          let guarded = false;
          while (tokens[at] && tokens[at].t === "id" && tokens[at].v === "if" && tokens[at + 1] && tokens[at + 1].v === "(") {
            const close = pureClose(tokens, at + 1);
            if (close < 0) return -1;
            guarded = true;
            at = close + 1;
          }
          const body = tokens[at];
          if (!body || (body.t === "id" && PURE_KEYWORDS.has(body.v))) return -1;
          const end = bodyEnd(tokens, at);
          if (guarded && end >= 0 && [tokens[end], tokens[end + 1]].some((t) => t && t.t === "id" && t.v === "else")) return -1;
          return end;
        }
      }
      return j;
    }
  }
  return tokens.length;
}

const NEVER = ["this", "arguments", "eval", "super", "with", "yield", "await", "async", "import", "class", "delete", "debugger", "static"];

// `src` is its text. `member` is asked about each member it names, when it may be given objects.
// `group` is one object for all the functions that are proven together, a function and its helpers: what
// one makes or gets, another may be handed, so what no single one of them may do, they may not do
// between them. `group.changesDates` is set unless they may be given a `Date` as well.
// `group.callback`: it is a collection callback, which `keepsNothing` asks about.
// `outer` gets the names it uses that nothing in it declares, each with the ways it is used (see
// `outerUse`): the proof then holds only if each is a constant. Without it, such a name ends the proof.
function analyzePure(fn, src = undefined, member = undefined, group = {}, outer = undefined) {
  if (typeof fn !== "function") return false;
  try {
    src ??= Function.prototype.toString.call(fn);
  } catch {
    return false;
  }
  const tokens = pureTokens(src);
  if (tokens === null || tokens.length === 0) return false;
  // Every declaration is a name with the token range it is visible in (`from` inclusive, `to`
  // exclusive): a use counts as the function's own only inside such a range, so a name that is
  // declared in one scope and used free in another is not mistaken for a local.
  const decls = [];
  // `self` is the function's own name; `made` a name for an object or array made right there.
  const declare = (name, from, to, kind = "local") => {
    decls.push({ name, from, to, kind });
  };
  const seenAt = (name, at) => decls.filter((d) => d.name === name && d.from <= at && at < d.to);
  // `seenAt` follows a name from where it is declared. These may stand for another variable before
  // that or after its block: `var`s and functions, which are hoisted, where the name is declared
  // twice, and names whose declaration isn't followed at all.
  const hoisted = new Set();
  const unplaced = new Set();
  const isAmbiguous = (name) => unplaced.has(name) || (hoisted.has(name) && decls.filter((d) => d.name === name).length > 1);
  // Whether all that `name` can be at `at` is of `kind`.
  const isOnly = (name, at, kind) => {
    const seen = seenAt(name, at);
    return seen.length > 0 && seen.every((d) => d.kind === kind) && !isAmbiguous(name) && !reassigned.has(name);
  };
  // Every member it reads by name, after a dot or as a pattern's key, goes through here. `members`
  // holds where each is, for the checks at the end.
  const members = [];
  const readsMember = (k) => {
    if (BANNED_NAMES.has(tokens[k].v) || isPatched(tokens[k].v) || borrows(tokens, k)) return false;
    if (member !== undefined && !member(tokens, k, isMade, isFresh)) return false;
    members.push(k);
    return true;
  };
  // (`member`: it is given pages, and what a pattern takes out of one isn't followed.)
  const patterns = member === undefined || group.callback ? readsMember : undefined;
  // Where the `=` or `of` after a declared pattern is.
  const afterPattern = new Set();
  const isDeclared = (name, at) => seenAt(name, at).some((d) => d.kind !== "self");
  let bodyStart;
  const first = tokens[0];
  // `name(text) { ... }`, as an object's function is often written: a function without a name of its
  // own inside. (A getter's text has another word before the name, and an async one's too.)
  const isMethod = member === undefined && !group.callback && first.t === "id" && first.v !== "function" && tokens[1]?.t === "p" && tokens[1].v === "(" && tokens[pureClose(tokens, 1) + 1]?.v === "{";
  if (first.t === "id" && (first.v === "function" || isMethod)) {
    let k = 1;
    if (tokens[k] && tokens[k].v === "*") return false;
    const nameAt = tokens[k] && tokens[k].t === "id" ? k++ : -1;
    if (!tokens[k] || tokens[k].v !== "(") return false;
    const close = pureClose(tokens, k);
    const names = close < 0 ? null : pureParams(tokens, k, close, patterns);
    if (names === null || !tokens[close + 1] || tokens[close + 1].v !== "{") return false;
    const end = bodyEnd(tokens, close + 1);
    if (end < 0) return false;
    if (nameAt >= 0) declare(tokens[nameAt].v, 0, end, "self");
    for (const nm of names) declare(nm, 0, end);
    bodyStart = close + 1;
  } else if (first.t === "id" && !PURE_KEYWORDS.has(first.v) && tokens[1] && tokens[1].v === "=>") {
    const end = bodyEnd(tokens, 2);
    if (end < 0) return false;
    declare(first.v, 0, end);
    bodyStart = 2;
  } else if (first.t === "p" && first.v === "(") {
    const close = pureClose(tokens, 0);
    const names = close < 0 ? null : pureParams(tokens, 0, close, patterns);
    if (names === null || !tokens[close + 1] || tokens[close + 1].v !== "=>") return false;
    const end = bodyEnd(tokens, close + 2);
    if (end < 0) return false;
    for (const nm of names) declare(nm, 0, end);
    bodyStart = close + 2;
  } else {
    // A class, a getter, `async`: not followed.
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
        const names = open < 0 ? null : pureParams(tokens, open, k - 1, patterns);
        if (names === null) return false;
        for (const nm of names) declare(nm, open, end);
      } else return false;
    } else if (t.t === "id" && t.v === "function") {
      let j = k + 1;
      if (tokens[j] && tokens[j].v === "*") return false;
      const nameAt = tokens[j] && tokens[j].t === "id" ? j++ : -1;
      if (!tokens[j] || tokens[j].v !== "(") return false;
      const close = pureClose(tokens, j);
      const names = close < 0 ? null : pureParams(tokens, j, close, patterns);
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
        if (statement) hoisted.add(tokens[nameAt].v);
      }
    } else if (t.t === "id" && (t.v === "const" || t.v === "let" || t.v === "var")) {
      const next = tokens[k + 1];
      const parts = patterns && isPattern(next) ? patternNames(tokens, k + 1, patterns) : null;
      if (parts === null && (!next || next.t !== "id" || PURE_KEYWORDS.has(next.v))) return false;
      const to = blockEnd(tokens, k);
      if (to < 0) return false;
      let from = k + 2;
      if (parts !== null) {
        from = pureClose(tokens, k + 1) + 1;
        const then = tokens[from];
        if (!then || !((then.t === "p" && then.v === "=") || (then.t === "id" && then.v === "of"))) return false;
        afterPattern.add(from);
        for (const nm of parts) {
          if (t.v === "var") hoisted.add(nm);
          declare(nm, k, to);
        }
      }
      const opens = tokens[k + 2] && tokens[k + 2].v === "=" && tokens[k + 3];
      const closes = opens && opens.t === "p" && (opens.v === "{" || opens.v === "[") ? pureClose(tokens, k + 3) : -1;
      const after = tokens[closes + 1];
      const made = closes > 0 && (after === undefined || (after.t === "p" && [";", ",", "}"].includes(after.v)) || (startsStatement(tokens, closes + 1) && !["in", "instanceof"].includes(after.v)));
      // `const day = new Date(value)`: always a date. (A `var` is `undefined` before that.)
      const builds = opens && t.v !== "var" && opens.v === "new" && tokens[k + 4] && tokens[k + 4].v === "Date" && tokens[k + 5] && tokens[k + 5].v === "(";
      const past = builds ? pureClose(tokens, k + 5) : -1;
      const date = past > 0 && (tokens[past + 1] === undefined || (tokens[past + 1].t === "p" && [";", ",", "}"].includes(tokens[past + 1].v)) || (startsStatement(tokens, past + 1) && !["in", "instanceof"].includes(tokens[past + 1].v)));
      if (parts === null) {
        if (t.v === "var") hoisted.add(next.v);
        // `const seen = new Set()`: what is put in it is in nothing else.
        const fills = group.callback && opens && t.v === "const" && opens.v === "new" && ["Map", "Set"].includes(tokens[k + 4]?.v) && tokens[k + 5]?.v === "(";
        const filled = fills ? pureClose(tokens, k + 5) : -1;
        const fresh = filled > 0 && (tokens[filled + 1]?.v === ";" || startsStatement(tokens, filled + 1));
        declare(next.v, k, to, made ? "made" : date ? "date" : fresh ? "fresh" : "local");
      }
      // `let a = 1, b = 2`: a name after a comma at this level is declared as well.
      let depth = 0;
      for (let j = from; j < tokens.length; j++) {
        const u = tokens[j];
        if (depth === 0 && startsStatement(tokens, j)) break;
        if (isOpen(u)) depth++;
        else if (isClose(u)) {
          if (depth === 0) break;
          depth--;
        } else if (depth === 0 && u.t === "p" && u.v === ";") break;
        else if (depth === 0 && u.t === "p" && u.v === ",") {
          const nx = tokens[j + 1];
          // `let a = 1, { b } = c`: the names in a pattern aren't followed.
          if (!nx || nx.t !== "id") return false;
          if (t.v === "var") hoisted.add(nx.v);
          if (tokens[j + 2] && (tokens[j + 2].v === "=" || tokens[j + 2].v === "," || tokens[j + 2].v === ";")) declare(nx.v, k, to);
          else unplaced.add(nx.v);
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
  // `r = r.concat(...)` for an `r` made as a list right there: `r` is then a new list again, which no
  // one else has. Not when any object in the function is given a method of that name.
  const remakesList = (k) => {
    const [name, same, dot, method] = [tokens[k - 1], tokens[k + 1], tokens[k + 2], tokens[k + 3]];
    if (!name || name.t !== "id" || isMember(tokens, k - 1) || !same || same.t !== "id" || same.v !== name.v || !dot || dot.v !== "." || !method || method.v !== "concat") return false;
    const seen = seenAt(name.v, k - 1);
    if (seen.length === 0 || isAmbiguous(name.v) || !seen.every((d) => d.kind === "made" && tokens[d.from + 3].v === "[")) return false;
    if (tokens.some((t, i) => t.v === "concat" && !(isMember(tokens, i) && tokens[i + 1] && tokens[i + 1].v === "("))) return false;
    if (!tokens[k + 4] || tokens[k + 4].v !== "(") return false;
    const close = pureClose(tokens, k + 4);
    const after = tokens[close + 1];
    return close > 0 && after !== undefined && after.t === "p" && (after.v === ";" || after.v === "}");
  };
  // The locals given a new value after their declaration: no longer surely the object made there.
  const reassigned = new Set();
  tokens.forEach((t, k) => {
    if (t.t !== "p" || !ASSIGN_OPS.has(t.v)) return;
    const before = tokens[k - 2];
    if (t.v === "=" && remakesList(k)) return;
    if (!(before && before.t === "id" && ["const", "let", "var"].includes(before.v))) reassigned.add(tokens[k - 1] && tokens[k - 1].v);
    if (t.v === "++" || t.v === "--") reassigned.add(tokens[k + 1] && tokens[k + 1].v);
  });
  const isMade = (k) => {
    const t = tokens[k];
    return t !== undefined && t.t === "id" && !isMember(tokens, k) && isOnly(t.v, k, "made");
  };
  const isFresh = (k) => {
    const t = tokens[k];
    return t !== undefined && t.t === "id" && !isMember(tokens, k) && isOnly(t.v, k, "fresh");
  };
  // Which argument `name` is, when it can only be what the call was given there: a plain parameter of
  // the function, which nothing declares again or assigns. -1 otherwise.
  group.argumentAt = (name) => {
    if (decls.filter((d) => d.name === name).length !== 1 || unplaced.has(name) || reassigned.has(name)) return -1;
    let open = 0;
    if (first.v === "function" || isMethod) while (tokens[open].v !== "(") open++;
    else if (first.v !== "(") return first.v === name ? 0 : -1;
    const close = pureClose(tokens, open);
    for (let k = open + 1, at = 0, depth = 0; k < close; k++) {
      const t = tokens[k];
      if (isOpen(t)) depth++;
      else if (isClose(t)) depth--;
      else if (depth === 0 && t.v === "," && t.t === "p") at++;
      else if (depth === 0 && t.t === "id" && t.v === name && ["(", ","].includes(tokens[k - 1].v)) return at;
    }
    return -1;
  };
  // Whether the `Date` or `Intl` at `k` is used in a form that never reads the clock:
  // `new Date(value)`, `Date.UTC(...)`, `value instanceof Date`, `new Intl.DateTimeFormat(...)`.
  // `new Date()` and `Date.now()` do, which shows at the call (see `mayReadClock`). Only who asks with
  // `outer` looks at that.
  const datesFrom = (k) => {
    const is = (at, v) => tokens[at] !== undefined && tokens[at].t === "p" && tokens[at].v === v;
    const before = tokens[k - 1] && tokens[k - 1].t === "id" && !isMember(tokens, k - 1) ? tokens[k - 1].v : "";
    const named = is(k + 1, ".") && tokens[k + 2] && tokens[k + 2].t === "id" && is(k + 3, "(") ? tokens[k + 2].v : "";
    if (tokens[k].v === "Intl") return before === "new" && named === "DateTimeFormat" && isBuiltIn(Intl.DateTimeFormat);
    if (!isBuiltIn(Date)) return false;
    if (before === "instanceof") return ![".", "?.", "[", "("].some((v) => is(k + 1, v)) && !Object.hasOwn(Date, Symbol.hasInstance);
    if (before !== "new" && named === "now" && outer !== undefined && isBuiltIn(Date.now)) return (group.tellsTime = true);
    if (before !== "new") return DATE_MEMBERS.includes(named) && isNative(Date[named]);
    if (!is(k + 1, "(")) return false;
    // With no argument, which `...none` can be too, it is the time now.
    const close = pureClose(tokens, k + 1);
    if (close === k + 2 && outer !== undefined) return (group.tellsTime = true);
    return close > k + 2 && !tokens.slice(k + 2, close).some((t) => t.t === "p" && t.v === "...");
  };
  // Whether the method at `k` is called with what is a date for certain: `new Date(...)`, or a name
  // that only ever holds one.
  const givenDate = (k) => {
    if (!tokens[k + 1] || tokens[k + 1].v !== "(") return false;
    const close = pureClose(tokens, k + 1);
    const arg = tokens[k + 2];
    if (close < 0 || arg.t !== "id") return false;
    if (close === k + 3) return isOnly(arg.v, k + 2, "date");
    return arg.v === "new" && tokens[k + 3].v === "Date" && tokens[k + 4].v === "(" && pureClose(tokens, k + 4) === close - 1;
  };
  let usesDate = false;
  let usesIntl = false;
  // Members read by a key only the call knows.
  let readsAnyKey = false;
  // The same of a name from outside.
  let looksUp = false;
  // Whether the name at `k` is one from outside, which no built-in has either.
  const isOuter = (k) => {
    const { t, v } = tokens[k];
    return outer !== undefined && t === "id" && !isMember(tokens, k) && !PURE_KEYWORDS.has(v) && !NEVER.includes(v) && v !== "of" && !unplaced.has(v) && !decls.some((d) => d.name === v) && !(v in globalThis);
  };
  // How the name from outside at `k` is used: "call" for `name(`, ".key" for `name.key`, ".key()" for
  // `name.key(`, "[number]" and "[key]" for a member by such a key, "new" and "new.a.b" for `new name(`
  // and `new name.a.b(`, "value" for anything else.
  const outerUse = (k) => {
    const is = (at, v) => tokens[at] !== undefined && tokens[at].t === "p" && tokens[at].v === v;
    const next = tokens[k + 1];
    const before = tokens[k - 1];
    if (next === undefined || next.t !== "p") return "value";
    if (before && before.t === "id" && before.v === "new" && !isMember(tokens, k - 1)) {
      let end = k + 1;
      while (is(end, ".") && tokens[end + 1]?.t === "id") end += 2;
      if (is(end, "(")) return ["new", ...tokens.slice(k + 1, end).filter((t) => t.t === "id").map((t) => t.v)].join(".");
      return "value";
    }
    if (next.v === "(") return "call";
    if (next.v === "." && tokens[k + 2].t === "id" && is(k + 3, "(")) return `.${tokens[k + 2].v}()`;
    if ((next.v === "." || next.v === "?.") && tokens[k + 2].t === "id") return `.${tokens[k + 2].v}`;
    if (next.v === "[") return numberKey(tokens, k + 2, pureClose(tokens, k + 1)) ? "[number]" : "[key]";
    return "value";
  };
  let writesMember = false;
  let passesBuiltIn = false;
  // Whether what ends at `end` may be written to: a local, or a member of an object made here.
  const writable = (end) => {
    const t = tokens[end];
    if (!t) return false;
    if (t.t === "id" && !isMember(tokens, end)) return isDeclared(t.v, end);
    writesMember = true;
    if (t.t === "id") return isMade(end - 2);
    return t.t === "p" && t.v === "]" && isMade(pureOpener(tokens, end) - 1);
  };
  for (const name of ["toString", "valueOf", "toJSON", "exec", Symbol.iterator, Symbol.toPrimitive]) if (isPatched(name)) return false;
  for (let k = bodyStart; k < tokens.length; k++) {
    const t = tokens[k];
    const prev = tokens[k - 1];
    const next = tokens[k + 1];
    const nextIs = (...vs) => next !== undefined && next.t === "p" && vs.includes(next.v);
    if (t.t === "p") {
      if (t.v === "++" || t.v === "--") {
        if (prev && prev.t === "p" && prev.v === ")") return false;
        const prefix = t.nl || !endsValue(tokens, k - 1) || prev.v === "}";
        if (!prefix) {
          if (!writable(k - 1)) return false;
        } else {
          const past = tokens[k + 2];
          if (!next || next.t !== "id" || !isDeclared(next.v, k + 1)) return false;
          if (past && past.t === "p" && [".", "?.", "[", "("].includes(past.v)) return false;
        }
      } else if (ASSIGN_OPS.has(t.v) && !afterPattern.has(k) && !writable(k - 1)) return false;
      if (t.v === "[" && prev && (prev.t === "x" || (prev.t === "id" && (isMember(tokens, k - 1) || !PURE_KEYWORDS.has(prev.v))) || (prev.t === "p" && (isClose(prev) || prev.v === "?.")))) {
        // Member access by a computed key: the key can name `constructor` without spelling it.
        // Only a number, or one local (a loop index), is followed; a local key may hold any
        // string, so its result is never indexed or called straight away.
        const close = pureClose(tokens, k);
        // `made[p.data.lang] = ...`: only a write, to an object made here. The key is read as any
        // other member is.
        const written = tokens[close + 1];
        // `TABLE[any.key]`: the key is followed as all else is.
        if (close > k + 1 && isOuter(k - 1)) {
          if (numberKey(tokens, k + 1, close)) continue;
          looksUp = true;
          if (written && written.t === "p" && ["[", "(", "?."].includes(written.v)) return false;
          continue;
        }
        if (close > k + 2 && isMade(k - 1) && written && written.t === "p" && written.v === "=" && next.t === "id" && isDeclared(next.v, k + 1) && tokens.slice(k + 2, close).every((u, i) => (i % 2 === 0 ? u.t === "p" && (u.v === "." || u.v === "?.") : u.t === "id")) && tokens[close - 1].t === "id") continue;
        if (close !== k + 2) return false;
        const numeric = next.t === "x" && next.v === "n";
        if (!numeric && !(next.t === "id" && isDeclared(next.v, k))) return false;
        if (!numeric) readsAnyKey = true;
        const after = tokens[close + 1];
        if (!numeric && after && after.t === "p" && (after.v === "[" || after.v === "(" || after.v === "?.")) return false;
      }
      continue;
    }
    if (t.t !== "id") continue;
    if (BANNED_NAMES.has(t.v)) return false;
    if (isMember(tokens, k)) {
      if (!readsMember(k)) return false;
      continue;
    }
    // A key of an object made here (`{ url: page.url }`) reads nothing. (`case a, b:` does.)
    if (nextIs(":") && prev && prev.t === "p" && (prev.v === "{" || (prev.v === "," && !tokens.some((u, i) => u.t === "id" && u.v === "case" && !isMember(tokens, i))))) {
      if (CALLBACK_METHODS.has(t.v)) writesMember = true;
      continue;
    }
    if (NEVER.includes(t.v)) return false;
    if (t.v === "of") {
      // A word of the language only in `for (const x of`; anywhere else it's a name.
      if (afterPattern.has(k)) continue;
      const word = tokens[k - 2];
      if (!word || word.t !== "id" || !["const", "let", "var"].includes(word.v) || tokens[k - 3].v !== "(") return false;
      continue;
    }
    if (t.v === "for") {
      // `for (a.b of list)` writes to `a.b`.
      const head = tokens[k + 2];
      if (!nextIs("(") || !head) return false;
      const plain = head.t === "id" && tokens[k + 3] && tokens[k + 3].v === "=";
      if (!["const", "let", "var", ";"].includes(head.v) && !plain) return false;
      continue;
    }
    if (PURE_KEYWORDS.has(t.v)) continue;
    if (isDeclared(t.v, k)) continue;
    if (seenAt(t.v, k).length > 0) {
      if (!nextIs("(") || (prev && prev.t === "id" && prev.v === "new")) return false;
      continue;
    }
    if (t.v === "Date" || t.v === "Intl") {
      // (`member`: it is given pages, not plain arguments.)
      if (member !== undefined || !datesFrom(k)) return false;
      if (t.v === "Date") usesDate = true;
      else usesIntl = true;
      continue;
    }
    const allowed = PURE_GLOBALS.get(t.v);
    if (allowed === undefined || (allowed.callback && !group.callback)) {
      // A name declared anywhere in it may be that one here (`var`), so only one that isn't is taken
      // to be from outside.
      if (!isOuter(k)) return false;
      if (!outer.has(t.v)) outer.set(t.v, new Set());
      outer.get(t.v).add(outerUse(k));
      continue;
    }
    if (allowed.value) continue;
    const builtIn = globalThis[t.v];
    if (typeof builtIn === "function" && !isNative(builtIn)) return false;
    let end = k;
    if (nextIs(".")) {
      const member = tokens[k + 2];
      if (!member || member.t !== "id") return false;
      end = k + 2;
      if (allowed.constants && allowed.constants.includes(member.v)) continue;
      if (!allowed.members || !allowed.members.includes(member.v) || !isNative(builtIn[member.v])) return false;
    } else if (!allowed.call) return false;
    const after = tokens[end + 1];
    if (after && after.t === "p" && after.v === "(") continue;
    // Otherwise only as the callback of a list's method.
    const method = tokens[k - 2];
    if (!(after && after.t === "p" && (after.v === ")" || after.v === ","))) return false;
    if (!(prev && prev.t === "p" && prev.v === "(" && method && method.t === "id" && CALLBACK_METHODS.has(method.v) && isMember(tokens, k - 2))) return false;
    passesBuiltIn = true;
  }
  const zoneHeld = process.env.TZ === startTimeZone;
  const usesZone = usesDate || usesIntl;
  if (usesZone && !zoneHeld) return false;
  const here = {
    passesBuiltIn,
    writesMember,
    usesIntl,
    usesZone,
    readsAnyKey,
    looksUp,
    namesDate: decls.some((d) => d.name === "Date"),
    // (`const { format } = new Intl.DateTimeFormat()` gives a function that reads the clock.)
    formatsAnything: members.some((k) => FORMATS_A_DATE.has(tokens[k].v) && !givenDate(k)),
    changesDates: !zoneHeld || readsAnyKey || members.some((k) => /^set[A-Z]/.test(tokens[k].v) && !LUXON_SETS.has(tokens[k].v)),
    changesAnything: outer !== undefined && members.some((k) => !harmlessMember(tokens, k, isMade)),
  };
  for (const [what, does] of Object.entries(here)) group[what] ||= does;
  // An object made here could have its own `map`, which would get the built-in to do as it likes.
  if (group.passesBuiltIn && group.writesMember) return false;
  if (group.usesIntl && (group.readsAnyKey || group.namesDate || group.formatsAnything)) return false;
  // `TABLE[key]` may give what every object has under that name, such as `constructor`: an object that
  // all code shares, which may be returned or looked at, but not changed or used to get at more.
  if (group.looksUp && (group.readsAnyKey || group.changesAnything)) return false;
  return true;
}

// Whether `f` is JavaScript's own function, not one the site put in its place.
function isNative(f) {
  return typeof f === "function" && /\{\s*\[native code\]\s*\}$/.test(Function.prototype.toString.call(f)) && !String(f.name).startsWith("bound ");
}

const BUILT_IN_PROTOTYPES = [Object, Function, String, Number, Boolean, Array, RegExp, Set, Symbol, BigInt].map((c) => c.prototype);

// Not in the list above, which also says what may be called on a page's values.
const DATE_PROTOTYPES = [Date.prototype, Intl.DateTimeFormat.prototype];

// Whether the site added a member called `name` to a built-in prototype, or replaced one: calling
// it runs code the function's text doesn't show.
function isPatched(name) {
  return [...BUILT_IN_PROTOTYPES, ...DATE_PROTOTYPES].some((proto) => {
    const d = Object.getOwnPropertyDescriptor(proto, name);
    if (d === undefined) return false;
    return [d.value, d.get].some((f) => typeof f === "function" && !isBuiltIn(f));
  });
}

// By function, whether it is proven, or `UNPROVEN`.
const pureCache = new WeakMap();

// It uses names from around it, and nobody has asked for the proof yet. That takes the debugger and a
// parse of its whole file, tens of milliseconds, so Brrrty asks once enough calls would have been saved.
const UNPROVEN = "unproven";

// Those proven since. Their calls touch no state only where the request says so (`proven`): a replay,
// which proves none of these, then takes each call as the build did.
const provenLate = new WeakSet();

// Whether each of these names is, for this function, a constant around it, given how it uses them: then
// the helpers among them, which have to be proven too, and null when one isn't. `helpersAround` of
// outer.mjs, which main.mjs puts here. `top` is the function the proof is for.
let outerHelpers = (_fn, _names, _top, _inside) => null;

// The `Map` a function keeps in what it reads from files, and its text without the statement that does
// (`keptAround` of kept.mjs, which main.mjs puts here), and what to do with it once all is proven.
let outerKept = (_fn, _top) => null;
let watchesKept = (_fn, _keeps) => {};
// Whether that is worth asking: the text has what it takes.
const mayKeepFiles = (fn) => ["readFileSync", ".has(", ".set("].every((s) => Function.prototype.toString.call(fn).includes(s));

// The functions of `pureCache` that may be given a `Date`.
const dateSafe = new WeakSet();

// The functions of `pureCache` that change nothing in a list or an object they are given either. The
// proof is about plain arguments: it lets `list.sort()` pass, as nothing plain has such a member.
const readsOnly = new WeakSet();

// Of each function of `pureCache` that is proven and keeps no files: it and its helpers, each with what the names around it hold (`holds` of `helpersAround`).
const provenParts = new WeakMap();

// What the Luxon that the proven functions use goes by (`luxonText` of outer.mjs, which main.mjs puts here).
let luxonPrint = () => null;

// The functions of `pureCache` whose calls may read the clock. Such a call's result isn't remembered.
const mayReadClock = new WeakSet();

// Those of them that use Luxon.
const usesLuxon = new WeakSet();

// The filters the site registered with `{ brrrtyPure: true }`, as they are called.
const declaredPure = new WeakSet();

// Of the proven ones, those that keep what they read from files (see kept.mjs, which main.mjs puts
// here), and whether something they kept isn't the same whatever the order of the calls.
let keepsFiles = (_fn) => false;
let keptUnsure = (_fn) => false;

// Whether the site promised that `fn`'s result follows from its arguments. What `this` holds (the
// page) isn't one of them, so a function that may read it is called every time all the same.
function isDeclaredPure(fn) {
  if (typeof fn !== "function" || !declaredPure.has(fn)) return false;
  return !/\b(?:this|eval)\b|\[native code\]/.test(Function.prototype.toString.call(fn.brrrtyUserFn ?? fn));
}

// Whether calling `fn` with `args` provably neither reads nor changes anything a call before or
// after it could: the order check then has nothing to learn from running the call again. Asked
// before each call. Not changing state isn't enough (a function that only reads a counter another
// one moves follows the order of the calls), so this is the proof above, which allows neither, on
// arguments that can't be changed or shared. Anything not proven is false: the call is replayed.
// `proven`: what the request says of a function in `provenLate`.
function touchesNoState(fn, args, proven) {
  if (args.some((a) => a !== null && (typeof a === "object" || typeof a === "function"))) return false;
  if (typeof fn !== "function") return false;
  // A transform runs in the worker's wrapper, which may hand it a Buffer the call before it left.
  if (fn.brrrtyTakesBuffer) return !fn.brrrtyTakesBuffer(...args) && isPureFunction(fn.brrrtyUserFn) === true && !keepsFiles(fn.brrrtyUserFn);
  if (keptUnsure(fn)) return false;
  const known = isPureFunction(fn);
  return known === UNPROVEN || provenLate.has(fn) ? proven : known;
}

// Only for arguments that are plain values: it lets any method be called on one, which for an object
// can be the site's own code. For the pages a collection callback gets, see `onlyListsPages`.
//
// `UNPROVEN` for one that uses names from around it, until it is asked for with `prove`.
function isPureFunction(fn, prove = false) {
  // A wrapper the config made adds behavior of its own: not followed.
  if (typeof fn !== "function" || fn.brrrtyUserFn) return false;
  let known = pureCache.get(fn);
  if (known === undefined || (known === UNPROVEN && prove)) {
    try {
      const group = {};
      // The function, then the helpers it calls, and theirs.
      const all = new Set([fn]);
      const parts = [];
      const keeps = [];
      known = true;
      for (const one of all) {
        const outer = new Map();
        let helpers = null;
        let kept = null;
        if (!one.brrrtyUserFn && mayKeepFiles(one)) {
          if (!prove) {
            pureCache.set(fn, UNPROVEN);
            return UNPROVEN;
          }
          kept = outerKept(one, fn);
          if (kept !== null) keeps.push([one, kept]);
        }
        if (!one.brrrtyUserFn && analyzePure(one, kept?.src, undefined, group, outer)) {
          // What it does with that `Map` is proven already.
          if (kept !== null) outer.delete(kept.name);
          if (outer.size > 0 && !prove) {
            pureCache.set(fn, UNPROVEN);
            return UNPROVEN;
          }
          helpers = outer.size === 0 ? [] : outerHelpers(one, outer, fn, kept?.holder);
        }
        if (helpers === null) {
          known = false;
          break;
        }
        if (helpers.usesLuxon === true) {
          // What it makes of a date is in the process's time zone.
          if (process.env.TZ !== startTimeZone) {
            known = false;
            break;
          }
          group.usesZone = true;
          group.usesLuxon = true;
        }
        for (const helper of helpers) all.add(helper);
        parts.push([one, helpers.holds ?? []]);
      }
      if (known && prove) provenLate.add(fn);
      // What it keeps from files would be from the first time it was called.
      if (group.tellsTime && keeps.length > 0) known = false;
      if (known && (group.usesLuxon || group.tellsTime)) mayReadClock.add(fn);
      if (known && group.usesLuxon) {
        usesLuxon.add(fn);
        luxonCounts = true;
      }
      if (known && keeps.length > 0) {
        // The proof is for plain arguments alone, and those of its own calls: no `Date`, no list.
        watchesKept(fn, keeps);
        if (group.usesZone) timeZoneCounts = true;
        pureCache.set(fn, known);
        return known;
      }
      if (known) provenParts.set(fn, parts);
      if (known && !group.changesDates) dateSafe.add(fn);
      if (known && !group.changesAnything && !group.readsAnyKey && !group.writesMember) readsOnly.add(fn);
      if (known && group.usesZone) timeZoneCounts = true;
    } catch {
      known = false;
    }
    pureCache.set(fn, known);
  }
  return known;
}

// The global names a proof takes to be JavaScript's own.
const BUILT_IN_NAMES = [...PURE_GLOBALS.keys(), "Date", "Intl"];

// The built-in objects a proven function can reach: what those names hold, the classes in `Intl`, what
// walks a list, a text, a `Set`, a `Map` and the matches of a regex, and the prototypes of them all.
function builtInObjects() {
  const isObject = (v) => v !== null && (typeof v === "object" || typeof v === "function");
  const roots = [
    ...BUILT_IN_NAMES.map((name) => globalThis[name]),
    ...Reflect.ownKeys(Intl).map((key) => Intl[key]),
    ...[[], "", new Set(), new Map()].map((v) => v[Symbol.iterator]()),
    "".matchAll(/a/g),
    ...BUILT_IN_PROTOTYPES,
    ...DATE_PROTOTYPES,
  ];
  const all = new Set(roots.filter(isObject));
  for (const one of all) for (const next of [one.prototype, Object.getPrototypeOf(one)]) if (isObject(next)) all.add(next);
  return [...all];
}

// What each of those names and of the objects `all` holds.
function builtInsNow(all) {
  const now = [];
  const note = (of, key) => {
    const d = Object.getOwnPropertyDescriptor(of, key);
    now.push(key, d?.value, d?.get, d?.set);
  };
  for (const name of BUILT_IN_NAMES) note(globalThis, name);
  for (const one of all) {
    now.push(one, Object.getPrototypeOf(one));
    for (const key of Reflect.ownKeys(one)) note(one, key);
  }
  return now;
}

// Those objects and what they held before any of the site's code ran, Brrrty's own stand-ins among them:
// main.mjs calls `noteBuiltIns` once those are in place.
let builtInsAtStart = null;
function noteBuiltIns() {
  const all = builtInObjects();
  builtInsAtStart = { all, held: builtInsNow(all) };
}

// Code that runs before Brrrty's own, and so before `noteBuiltIns`, may have changed them already.
const PRELOADS = /(?:^|[\s"])(?:-r|--(?:require|import|loader|experimental-loader))(?![\w-])/;
const mayPreload = () => PRELOADS.test([...process.execArgv, process.env.NODE_OPTIONS ?? ""].join(" "));

// Whether the site may have changed one of them: also where it put another of JavaScript's own in its
// place, which the proof takes for what it was.
function builtInsChanged() {
  if (builtInsAtStart === null || mayPreload()) return true;
  const { all, held } = builtInsAtStart;
  const now = builtInsNow(all);
  return held.length !== now.length || now.some((v, i) => !Object.is(v, held[i]));
}

// All that what a proven function gives follows from besides its arguments, as a text: two builds in which
// it is the same get the same answers, so Brrrty may keep them from one to the next. Null for one that
// isn't proven, or where something else may count. With `dated`, the answers are for a `Date` it is given.
function printOf(fn, dated) {
  if (isPureFunction(fn) !== true || keepsFiles(fn) || !provenParts.has(fn) || builtInsChanged()) return null;
  if (process.env.TZ !== startTimeZone) return null;
  const parts = provenParts.get(fn);
  const at = new Map(parts.map(([one], i) => [one, i]));
  const print = [];
  for (const [one, holds] of parts) {
    const text = Function.prototype.toString.call(one);
    const tokens = pureTokens(text);
    if (tokens === null || hidesBuiltIn(one, new Set(tokens.filter((t) => t.t === "id" && t.v in globalThis).map((t) => t.v)))) return null;
    print.push([text, holds.map(([name, held]) => [name, typeof held === "function" ? at.get(held) : held])]);
  }
  // (What a call gives that did read the clock isn't kept.)
  const luxon = usesLuxon.has(fn) ? luxonPrint() : "";
  if (luxon === null) return null;
  // (One that builds dates itself counts since its proof.)
  if (dated) timeZoneCounts = true;
  const { locale, timeZone } = new Intl.DateTimeFormat().resolvedOptions();
  return JSON.stringify([print, luxon, process.versions, process.arch, process.execArgv, process.env.NODE_OPTIONS, process.env.NODE_ICU_DATA, process.env.TZ, locale, timeZone]);
}

// `v => JSON.stringify(v)` in each way to write it, as its tokens with a space after each.
const ONLY_JSON = /^(?:(?:function (?:[\w$]+ )?\( ([\w$]+) \)|(?:\( ([\w$]+) \)|([\w$]+)) =>) \{ return JSON \. stringify \( ([\w$]+) \) (?:; )?\}|(?:\( ([\w$]+) \)|([\w$]+)) => JSON \. stringify \( ([\w$]+) \)) $/;

// Whether Brrrty answers calls of such a function itself, so that `JSON.stringify` has to stay what it is.
let jsonCounts = false;
// (Looked up so that no getter of the site's runs.)
const jsonReplaced = () => reflectOwnDescriptor(globalThis, "JSON")?.value !== globalJson || reflectOwnDescriptor(globalJson, "stringify")?.value !== JSON.stringify;

// Whether a name a function uses is the global object's (`meansGlobal` of outer.mjs, which main.mjs puts
// here).
let isGlobalTo = (_fn, _name) => false;

// Whether all `fn` does is give `JSON.stringify` of its first argument, JavaScript's own. Found out
// without calling it: where `JSON` is one of the site's, a call more than 11ty makes may change what the
// next ones give.
function onlyGivesJson(fn) {
  if (isPureFunction(fn) !== true || jsonReplaced()) return false;
  const tokens = pureTokens(Function.prototype.toString.call(fn));
  if (tokens === null || tokens.some((t) => t.t === "x")) return false;
  // (A `return` with nothing after it on its line gives `undefined`.)
  if (tokens.some((t, k) => t.nl && tokens[k - 1]?.v === "return")) return false;
  const m = ONLY_JSON.exec(tokens.map((t) => `${t.v} `).join(""));
  if (m === null) return false;
  const param = m[1] ?? m[2] ?? m[3] ?? m[5] ?? m[6];
  if (param !== (m[4] ?? m[7]) || param === "JSON" || !isGlobalTo(fn, "JSON")) return false;
  jsonCounts = true;
  return true;
}

// Whether the proof of `isPureFunction` holds for `Date`s among the arguments too.
function takesDates(fn) {
  return isPureFunction(fn) === true && dateSafe.has(fn);
}

// Whether the proof of `isPureFunction` holds for lists and objects of plain values among the
// arguments too, given as they are, with nothing to see a change to one.
function readsArgumentsOnly(fn) {
  return isPureFunction(fn) && readsOnly.has(fn);
}

// What `fn` can tell of the `this` it is called with: the names it reads as `this.page.name`, or null
// when its text may read anything else of it. (A `this` of a function inside it is another object, or
// this one: read the same way, it says no more.)
function readsOfThis(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn || isNative(fn)) return null;
  const names = new Set();
  const rest = Function.prototype.toString.call(fn).replace(/\bthis\.page\.([A-Za-z_$][\w$]*)(?![\w$]|\s*(?:\(|\?\.\(|`))/g, (_, name) => {
    names.add(name);
    return "";
  });
  // A bound function's text is only `[native code]`.
  return /\b(?:this|super|eval)\b|\[native code\]/.test(rest) ? null : [...names];
}

// The template's variables `fn` can tell of: the names it reads as `this.ctx.name`, or null when its
// text may read them another way. What it reads of `this.page` and `this.eleventy` doesn't matter here.
function readsOfCtx(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn || isNative(fn)) return null;
  const names = new Set();
  const rest = Function.prototype.toString.call(fn)
    .replace(/\bthis\.ctx\??\.([A-Za-z_$][\w$]*)(?![\w$]|\s*(?:\(|\?\.\(|`))/g, (_, name) => {
      names.add(name);
      return "";
    })
    .replace(/\bthis\.(?:page|eleventy)(?![\w$]|\s*(?:\(|\?\.\(|`))/g, "");
  return /\b(?:this|super|eval)\b|\[native code\]/.test(rest) ? null : [...names];
}

// Whether `fn` may read `this.page.date`, by its text: it names it, or uses its `this` in a way that
// may (`helper(this)`). What it reads of `this.ctx` is seen as it does (`traps::note_vars_read`).
const pageDateReaders = new WeakMap();
function mayReadPageDate(fn) {
  if (typeof fn !== "function") return false;
  let reads = pageDateReaders.get(fn);
  if (reads === undefined) {
    const own = fn.brrrtyUserFn ?? fn;
    const rest = Function.prototype.toString.call(own)
      .replace(/\bthis\s*\??\.\s*page\s*\??\.\s*(?!date\b)[A-Za-z_$][\w$]*/g, "")
      .replace(/\bthis\s*\??\.\s*(?:ctx|eleventy|getVariables)(?![\w$])/g, "");
    reads = /\b(?:this|super|eval)\b|\[native code\]/.test(rest);
    pageDateReaders.set(fn, reads);
  }
  return reads;
}

// Whether all `fn` does is look up the template's variable that its one parameter names:
// `function (p) { return this.ctx[p]; }`, or with `this.getVariables()[p]`. Its result is then
// that variable, which Brrrty has, so the call can be remembered by it.
function looksUpVariable(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn || isNative(fn)) return false;
  const tokens = pureTokens(Function.prototype.toString.call(fn));
  if (tokens === null) return false;
  let k = tokens[0]?.v === "function" ? 1 : 0;
  // A function's own name, or a method's.
  if (tokens[k]?.t === "id") k++;
  const p = tokens[k + 1];
  if (p?.t !== "id" || PURE_KEYWORDS.has(p.v) || NEVER.includes(p.v)) return false;
  const rest = tokens.slice(k);
  const is = (words) => {
    const text = rest.map((t) => t.v).join(" ");
    return text === words || text === words.replace(/ \}$/, " ; }");
  };
  // A line break after `return` ends it.
  const back = rest[rest.findIndex((t) => t.v === "return") + 1];
  return !back?.nl && ["ctx", "getVariables ( )"].some((from) => is(`( ${p.v} ) { return this . ${from} [ ${p.v} ] }`));
}

// The methods that change what they are called on, and those that give a list no one else has.
const CHANGES = new Set(["sort", "reverse", "push", "pop", "shift", "unshift", "splice", "fill", "copyWithin", "add", "set", "delete", "clear"]);
const MAKES_A_LIST = new Set(["map", "filter", "slice", "concat", "flat", "flatMap", "toSorted", "toReversed", "split", "from", "of", "keys", "values", "entries", "sort", "reverse"]);

// Whether the member at `k` could run a built-in on an object of the caller's choice: `call`,
// `apply` and `bind` say which, and a method that writes, read without being called there, can be
// given one, as in `list.map(other.push, shared)`. (One read by a key built at run time, `list[k]`,
// isn't seen: a known limit, as is the `constructor` of anything read that way.)
function borrows(tokens, k) {
  const name = tokens[k].v;
  if (name === "call" || name === "apply" || name === "bind") return true;
  if (!CHANGES.has(name)) return false;
  const at = tokens[k + 1]?.v === "?." ? k + 2 : k + 1;
  return tokens[at]?.v !== "(";
}

// Whether the member at `k` runs none of the site's code and changes nothing the function was given.
function harmlessMember(tokens, k, isMade) {
  const name = tokens[k].v;
  const called = tokens[k + 1] && tokens[k + 1].t === "p" && ["(", "?."].includes(tokens[k + 1].v);
  if (!called && !CHANGES.has(name)) return true;
  if (called && tokens[k + 1].v === "(" && !BUILT_IN_PROTOTYPES.some((p) => name in p)) return PURE_GLOBALS.get(tokens[k - 2].v)?.members?.includes(name) === true;
  if (!CHANGES.has(name)) return true;
  // `[...list].sort()`, `list.map(...).sort()`, or a list with a name of its own.
  const before = tokens[k - 2];
  if (tokens[k - 1].v !== "." || before === undefined) return false;
  if (before.t === "id") return isMade(k - 2);
  if (before.t !== "p" || (before.v !== "]" && before.v !== ")")) return false;
  const open = pureOpener(tokens, k - 2);
  const start = tokens[open - 1];
  if (open < 1) return false;
  if (before.v === "]") return !(start.t === "x" || (start.t === "id" && !PURE_KEYWORDS.has(start.v)) || (start.t === "p" && (isClose(start) || start.v === "?.")));
  if (start.t !== "id" || !isMember(tokens, open - 1) || !MAKES_A_LIST.has(start.v)) return false;
  // `sort` and `reverse` give the list they were called on.
  return !CHANGES.has(start.v) || harmlessMember(tokens, open - 1, isMade);
}

// What of the site's code had crossed when the pages began to render, which `repeatable` goes by.
// What crosses after that is what some page's call returned, and which calls were asked about by
// then changes from run to run: so did the calls a page was counted, and the pages refused for
// having too many. Brrrty itself keeps no answer for arguments that hold such code.
let settledCode = null;
function settleCode() {
  settledCode = { getters: getterKeys.size > 0, loose: looseCode, keys: new Set(codeKeys) };
}

// Whether a call of `fn` may be answered with what the same call gave before, though others came
// between them: then what it reads of its `this` (see `readsOfThis`), and null when it may not. Where
// that depends on the keys it is given, `{ names, keys, not }`: it may only when each argument at
// `keys` is a text that isn't in `not`.
// Nothing it does may depend on another call, or be seen by one, so it is asked for the proof of
// `isPureFunction`. That is about plain arguments; this one is given pages, which hold the site's own
// objects: none may have code of the site's under a name the function uses.
function repeatable(fn) {
  // As it was when the pages began, once they have: see `settleCode`.
  const code = settledCode ?? { getters: getterKeys.size > 0, loose: looseCode, keys: codeKeys };
  if (navigationFns.has(fn)) return !code.getters && navigationBuiltIns() ? [] : null;
  const names = readsOfThis(fn);
  if (names === null || code.getters || code.loose) return null;
  if (["toString", "valueOf", "toJSON", "then"].some((k) => code.keys.has(k))) return null;
  try {
    const src = Function.prototype.toString.call(fn).replace(/\bthis\.page\.[A-Za-z_$][\w$]*/g, "0");
    const group = {};
    if (!analyzePure(fn, src, harmlessMember, group)) return null;
    // A function in the data is reached by its name, or by going over an object's keys.
    if (code.keys.size === 0) return names;
    const tokens = pureTokens(src);
    if (tokens.some((t) => t.t === "id" && (code.keys.has(t.v) || t.v === "Object" || t.v === "in"))) return null;
    // The arguments it reads a member by.
    const keys = new Set();
    for (let k = 1; k < tokens.length; k++) {
      const [before, t] = [tokens[k - 1], tokens[k]];
      if (t.t !== "p" || t.v !== "[") continue;
      if (!(before.t === "x" || (before.t === "id" && !PURE_KEYWORDS.has(before.v)) || (before.t === "p" && (isClose(before) || before.v === "?.")))) continue;
      // (`made[key] = value` only writes.)
      const close = pureClose(tokens, k);
      const after = tokens[close + 1];
      if (after !== undefined && after.t === "p" && after.v === "=") continue;
      const at = close === k + 2 && tokens[k + 1].t === "id" ? group.argumentAt(tokens[k + 1].v) : -1;
      if (at < 0) return null;
      keys.add(at);
    }
    if (keys.size === 0) return names;
    return { names, keys: [...keys], not: [...code.keys, ...Object.getOwnPropertyNames(Object.prototype), "prototype"] };
  } catch {
    return null;
  }
}

// The list methods that keep nothing of the list they are called on, with the most parameters a
// callback of theirs may have before it gets the list itself.
const LETS_GO = new Map([
  ...["map", "filter", "forEach", "some", "every", "find", "findIndex", "findLast", "findLastIndex", "flatMap"].map((m) => [m, 2]),
  ...["reduce", "reduceRight"].map((m) => [m, 3]),
  ...["sort", "toSorted"].map((m) => [m, 2]),
  ...["slice", "join", "includes", "indexOf", "lastIndexOf", "at", "toReversed", "reverse"].map((m) => [m, 0]),
]);
const letsGoCache = new WeakMap();

// Whether `fn` provably keeps nothing of a list it is given as its argument `i`: not the list, that
// is, but maybe an element. All its text does with that parameter is
//   list.length, list.map((x) => ...), list.sort((a, b) => ...).slice(0, 3), return list
// so no other code gets it. What the function does besides doesn't matter: it can't reach the list.
function letsListsGo(fn, i) {
  if (typeof fn !== "function" || fn.brrrtyUserFn) return false;
  let known = letsGoCache.get(fn);
  if (known === undefined) letsGoCache.set(fn, (known = []));
  if (known[i] === undefined) {
    try {
      known[i] = letsParameterGo(fn, i);
    } catch {
      known[i] = false;
    }
  }
  return known[i];
}

function letsParameterGo(fn, i) {
  const source = Function.prototype.toString.call(fn);
  // The text of a bound function, a proxy or a built-in says nothing of what it does.
  if (source.includes("[native code]")) return false;
  const tokens = pureTokens(source);
  if (tokens === null || tokens.some((t) => t.t === "id" && ["arguments", "eval", "with"].includes(t.v))) return false;
  const is = (k, v) => tokens[k] !== undefined && tokens[k].t === "p" && tokens[k].v === v;
  const word = (k, v) => tokens[k] !== undefined && tokens[k].t === "id" && tokens[k].v === v;
  // `(a, b) =>`, `a =>` or `function name(a, b)`, maybe `async`. A method or a class isn't followed.
  let at = word(0, "async") && !tokens[1]?.nl ? 1 : 0;
  const params = [];
  let bodyAt;
  if (tokens[at]?.t === "id" && is(at + 1, "=>")) {
    params.push(at);
    bodyAt = at + 2;
  } else {
    const plain = word(at, "function");
    if (plain) {
      at++;
      if (tokens[at]?.t === "id") at++;
    }
    if (!is(at, "(")) return false;
    const close = pureClose(tokens, at);
    if (close < 0) return false;
    for (let k = at + 1; k < close; ) {
      params.push(k);
      // Past its default, to the next comma.
      for (let depth = 0; k < close && !(depth === 0 && is(k, ",")); k++) depth += isOpen(tokens[k]) ? 1 : isClose(tokens[k]) ? -1 : 0;
      k++;
    }
    if (!plain && !is(close + 1, "=>")) return false;
    bodyAt = close + (plain ? 1 : 2);
    if (plain && !is(bodyAt, "{")) return false;
  }
  const from = params[i];
  // One it has no name for isn't used; a pattern or `...rest` isn't followed.
  if (from === undefined) return !params.some((k) => is(k, "..."));
  if (tokens[from].t !== "id" || PURE_KEYWORDS.has(tokens[from].v)) return false;
  const name = tokens[from].v;
  const block = is(bodyAt, "{");
  // Whether the token at `k` is in a function inside this one: what that returns goes elsewhere.
  const inner = (k) => tokens.some((t, j) => {
    if (j < bodyAt || (block && j === bodyAt) || j >= k || !(is(j, "=>") || word(j, "function") || (is(j, "{") && is(j - 1, ")") && !["if", "for", "while", "switch", "catch"].includes(tokens[pureOpener(tokens, j - 1) - 1]?.v)))) return false;
    const open = word(j, "function") ? tokens.findIndex((u, n) => n > j && is(n, "{")) : is(j, "=>") ? j + 1 : j;
    const end = bodyEnd(tokens, open);
    return end < 0 || k < end;
  });
  // Whether the callback in the parentheses at `open` can't get the list as one more argument.
  const takesFew = (open, most) => {
    const close = pureClose(tokens, open);
    if (close < 0) return false;
    if (most === 0 || close === open + 1) return true;
    let k = open + 1;
    if (word(k, "async")) k++;
    if (tokens[k]?.t === "id" && is(k + 1, "=>")) return true;
    if (word(k, "function")) k += tokens[k + 1]?.t === "id" ? 2 : 1;
    else if (!(is(k, "(") && is(pureClose(tokens, k) + 1, "=>"))) return ["Boolean", "Number", "String", "parseFloat"].includes(tokens[k]?.v) && is(k + 1, ")") && isNative(globalThis[tokens[k].v]);
    const end = pureClose(tokens, k);
    let count = end > k + 1 ? 1 : 0;
    for (let j = k + 1, depth = 0; j < end; j++) {
      if (isOpen(tokens[j])) depth++;
      else if (isClose(tokens[j])) depth--;
      else if (depth === 0 && is(j, ",") && j + 1 < end) count++;
      else if (is(j, "...")) return false;
    }
    return end > 0 && count <= most;
  };
  // Whether the bare name at `k` is only looked at: `!list`, `if (list)`, `Array.isArray(list)`,
  // `...list` and `for (const x of list)`, which give its elements, or `list[0]`.
  const looked = (k) => {
    if (is(k + 1, "[")) return tokens[k + 2]?.v === "n" && tokens[k + 2].t === "x" && is(k + 3, "]");
    if (is(k - 1, "!") || is(k - 1, "...") || word(k - 1, "typeof")) return [",", ")", "]", "}", "&&", "||", "?", ";"].some((v) => is(k + 1, v));
    if (word(k - 1, "of")) return is(k + 1, ")") && word(pureOpener(tokens, k + 1) - 1, "for");
    if (!is(k - 1, "(") || !is(k + 1, ")")) return false;
    return word(k - 2, "if") || (word(k - 2, "isArray") && is(k - 3, ".") && word(k - 4, "Array") && !isMember(tokens, k - 4) && isNative(Array.isArray));
  };
  // Whether the list itself, as the value of what ends before `end` and starts at `start`, is only
  // returned to Brrrty or dropped.
  const returned = (start, end) => {
    const ends = end >= tokens.length || is(end, ";") || is(end, "}") || startsStatement(tokens, end);
    if (!ends || inner(start)) return false;
    const before = tokens[start - 1];
    if (!block) return start === bodyAt;
    // (`{ list }` is an object that holds it.)
    if (end === start + 1) return before.t === "id" && before.v === "return";
    return before.t === "p" ? [";", "{", "}"].includes(before.v) || (before.v === ")" && ["if", "for", "while"].includes(tokens[pureOpener(tokens, start - 1) - 1]?.v)) : before.v === "return" || before.v === "else";
  };
  for (let k = from; k < tokens.length; k++) {
    if (tokens[k].t !== "id" || tokens[k].v !== name || isMember(tokens, k)) continue;
    if (k === from) continue;
    // Along `list.sort(...).reverse()`, which is the list still.
    if (looked(k)) continue;
    let end = k + 1;
    for (;;) {
      if (!is(end, ".") && !is(end, "?.")) {
        if (!returned(k, end)) return false;
        break;
      }
      const method = tokens[end + 1];
      if (method?.t !== "id") return false;
      if (method.v === "length" && !is(end + 2, "=") && !is(end + 2, "(")) break;
      const most = LETS_GO.get(method.v);
      if (most === undefined || isPatched(method.v) || !is(end + 2, "(") || !takesFew(end + 2, most)) return false;
      if (method.v !== "sort" && method.v !== "reverse") break;
      end = pureClose(tokens, end + 2) + 1;
    }
  }
  return true;
}

// What a collection callback may call besides what `harmlessMember` knows: what 11ty hands it, and what
// reads a date or a `Map`.
const CALLBACK_READS = new Set(["getAll", "getAllSorted", "getFilteredByGlob", "getFilteredByTag", "getFilteredByTags", "getSortedByDate",
  "getTime", "getFullYear", "getMonth", "getDate", "getDay", "getUTCFullYear", "getUTCMonth", "getUTCDate", "toISOString", "get"]);

// Whether a collection callback provably leaves nothing behind that a later call could find, and gives
// the same for the same pages whatever was called before: Brrrty may then call it with other pages than
// 11ty does. It names nothing from outside but built-ins, changes only what it made itself, and no
// code of the site's is in the data under a name it uses.
function keepsNothing(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn) return false;
  if (getterKeys.size > 0 || looseCode) return false;
  if (["toString", "valueOf", "toJSON", "then"].some((k) => codeKeys.has(k))) return false;
  if (["get", "set", "has"].some((m) => !isNative(Map.prototype[m])) || !isNative(Map.prototype[Symbol.iterator])) return false;
  const member = (tokens, k, isMade, isFresh) => {
    const name = tokens[k].v;
    const called = tokens[k + 1]?.v === "(";
    if (called && CALLBACK_READS.has(name)) return true;
    // `seen.set(key, value)`, on what this call made.
    if (called && ["add", "set", "delete", "clear"].includes(name)) return tokens[k - 1].v === "." && isFresh(k - 2);
    return harmlessMember(tokens, k, isMade);
  };
  try {
    const src = Function.prototype.toString.call(fn);
    if (!analyzePure(fn, src, member, { callback: true })) return false;
    // A function in the data is reached by its name, by going over an object's keys, or by a key that
    // is only known as it runs.
    if (codeKeys.size === 0) return true;
    const tokens = pureTokens(src);
    return !tokens.some((t, k) => {
      if (t.t === "id") return codeKeys.has(t.v) || t.v === "Object" || t.v === "in";
      return t.v === "[" && t.t === "p" && k > 0 && endsValue(tokens, k - 1) && tokens[k + 1]?.v !== "n";
    });
  } catch {
    return false;
  }
}

// The list methods whose result no function they are given ever holds: `filter` and `slice` make a
// new list, and `sort`'s function gets only what is in the list.
const CHAINED_ON_A_LIST = new Set(["filter", "slice", "sort", "reverse"]);

// `tokens` without the `.filter(…)`, `.sort(…)` and the like called on what a call or a `[…]` gave,
// and what was left out. Null where one of those calls is the site's.
function withoutListChain(tokens) {
  const kept = [];
  const dropped = [];
  for (let k = 0; k < tokens.length; k++) {
    const method = tokens[k + 1]?.v;
    const before = kept.at(-1);
    if (tokens[k].v !== "." || tokens[k].t !== "p" || !CHAINED_ON_A_LIST.has(method) || tokens[k + 2]?.v !== "(" || !(before?.v === ")" || before?.v === "]")) {
      kept.push(tokens[k]);
      continue;
    }
    if (isPatched(method)) return null;
    let depth = 0;
    let end = k + 2;
    for (; end < tokens.length; end++) {
      if (isOpen(tokens[end])) depth++;
      else if (isClose(tokens[end]) && --depth === 0) break;
    }
    if (depth !== 0) return null;
    dropped.push(...tokens.slice(k + 3, end));
    k = end;
  }
  return { kept, dropped };
}

// Whether all a collection callback does is ask for a list, which 11ty makes for it, and return it:
//   (api) => api.getFilteredByGlob("posts/*.md")
// or the same in a block, by way of one name, or with its pages put in a new list (`[...LIST]`),
// each maybe filtered and sorted (`LIST.filter(…).sort(…)`). Then nothing of the site's holds the
// list.
function givesNewList(fn) {
  if (typeof fn !== "function") return false;
  const all = pureTokens(Function.prototype.toString.call(fn));
  if (all === null) return false;
  const chain = withoutListChain(all);
  if (chain === null) return false;
  const { kept: tokens, dropped } = chain;
  // A function in the chain mustn't reach the list by its name.
  const list = tokens.find((_, k) => ["const", "let", "var"].includes(tokens[k - 1]?.v))?.v;
  if (dropped.some(({ t, v }) => t === "id" && (v === list || v === "eval"))) return false;
  // Names as they come: the parameter is `$0`, the name of the list `$1`.
  const names = new Map();
  const words = new Set(["function", "return", "const", "let", "var"]);
  const text = tokens.map(({ t, v }, k) => {
    if (t === "x") return v === "s" ? "L" : "X";
    if (t !== "id" || words.has(v)) return v;
    const before = tokens[k - 1]?.v;
    if (before === "." || before === "function") return v;
    if (!names.has(v)) names.set(v, `$${names.size}`);
    return names.get(v);
  }).join(" ");
  const asks = String.raw`\$0 \. (?:getAll|getAllSorted|getFilteredByGlob|getFilteredByTag|getFilteredByTags|getSortedByDate) \( (?:\[ )?(?:L(?: , L)*(?: ,)? )?(?:\] )?\)`;
  const call = String.raw`(?:${asks}|\[ \.\.\. ${asks}(?: ,)? \])`;
  const body = String.raw`\{ (?:return ${call}(?: ;)?|(?:const|let|var) \$1 = ${call}(?: ;)? return \$1(?: ;)?) \}`;
  return new RegExp(String.raw`^(?:(?:\( \$0 \)|\$0) => (?:${call}|${body})|function (?:\w+ )?\( \$0 \) ${body})$`).test(text);
}

// The members a collection callback may call and still write nothing onto its pages: each gives a new
// list or a value, and changes nothing. `sort` and `reverse` change the list they are called on, so
// that has to be a new one.
const WRITES_NOTHING = new Set([
  "getAll", "getAllSorted", "getFilteredByGlob", "getFilteredByTag", "getFilteredByTags", "getSortedByDate",
  "filter", "map", "flatMap", "slice", "concat", "some", "every", "find", "findIndex", "forEach", "includes", "indexOf", "join",
  "startsWith", "endsWith", "localeCompare", "toLowerCase", "toUpperCase", "trim", "split", "getTime", "valueOf", "getFullYear", "getMonth", "getDate",
]);
const GIVES_NEW_LIST = new Set(["getAll", "getAllSorted", "getFilteredByGlob", "getFilteredByTag", "getFilteredByTags", "getSortedByDate", "filter", "map", "flatMap", "slice", "concat", "split", "sort", "reverse"]);
const TAKES_FUNCTION = new Set(["filter", "map", "flatMap", "some", "every", "find", "findIndex", "forEach", "sort"]);
const TAKES_PARENS = new Set(["if", "for", "while", "switch", "return", "typeof", "in", "of", "case", "else", "function"]);

// Whether a collection callback may write onto the pages it is given, as far as its text tells:
// false only when it assigns to nothing but plain names, deletes nothing, and calls nothing but the
// members above. (A getter of the site's that writes when it is read isn't looked for.)
function mayWriteOntoPages(fn) {
  if (typeof fn !== "function") return true;
  const text = Function.prototype.toString.call(fn);
  // A bound function's says nothing.
  if (/\{\s*\[native code\]\s*\}$/.test(text)) return true;
  const tokens = pureTokens(text);
  if (tokens === null) return true;
  const is = (k, v) => tokens[k] !== undefined && tokens[k].t === "p" && tokens[k].v === v;
  const word = (k, ...vs) => tokens[k] !== undefined && tokens[k].t === "id" && !isMember(tokens, k) && vs.includes(tokens[k].v);
  const plainName = (k) => tokens[k] !== undefined && tokens[k].t === "id" && !isMember(tokens, k);
  // Whether the value that ends at `k` is a list nothing else holds.
  const newList = (k) => {
    const open = pureOpener(tokens, k);
    if (open < 0) return false;
    if (is(k, "]")) return !endsValue(tokens, open - 1);
    return is(k, ")") && isMember(tokens, open - 1) && GIVES_NEW_LIST.has(tokens[open - 1].v);
  };
  for (let k = 0; k < tokens.length; k++) {
    const t = tokens[k];
    if (t.t === "id") {
      if (word(k, "delete", "eval", "import", "new", "with", "class", "super", "this", "arguments")) return true;
      // A loop may assign what it goes over to anything.
      if (word(k, "for") && !word(k + 2, "const", "let", "var")) return true;
      continue;
    }
    // A template with a tag is a call.
    if (t.t === "x") {
      if (t.v === "s" && k > 0 && !is(k - 1, "+") && endsValue(tokens, k - 1) && !(plainName(k - 1) && TAKES_PARENS.has(tokens[k - 1].v))) return true;
      continue;
    }
    if (ASSIGN_OPS.has(t.v)) {
      // `++` may belong to what comes after it.
      const steps = t.v === "++" || t.v === "--";
      if (plainName(k - 1) && !(steps && tokens[k + 1]?.t === "id")) continue;
      // The pattern of a declaration, unless a default or a member hides in it.
      const open = t.v === "=" && k > 0 && isClose(tokens[k - 1]) ? pureOpener(tokens, k - 1) : -1;
      if (open < 1 || !word(open - 1, "const", "let", "var")) return true;
      continue;
    }
    if (t.v !== "(" || k === 0) continue;
    // `a?.(b)`.
    if (is(k - 1, "?.")) return true;
    if (!endsValue(tokens, k - 1)) continue;
    if (!isMember(tokens, k - 1)) {
      if (tokens[k - 1].t === "id" && TAKES_PARENS.has(tokens[k - 1].v)) continue;
      // The parameters of a named function.
      if (word(k - 2, "function")) continue;
      return true;
    }
    const method = tokens[k - 1].v;
    if (isPatched(method)) return true;
    if (method === "sort" || method === "reverse") {
      if (!newList(k - 3)) return true;
    } else if (!WRITES_NOTHING.has(method)) return true;
    // A function that isn't written here is the site's, and gets the pages.
    if (TAKES_FUNCTION.has(method) && !is(k + 1, ")") && !word(k + 1, "function")) {
      const last = is(k + 1, "(") ? pureClose(tokens, k + 1) : k + 1;
      if (last < 0 || !is(last + 1, "=>")) return true;
    }
  }
  return false;
}

// What `onlyListsPages` lets a callback read of a page, all values Brrrty sets, besides its `data`.
// Those that are a text (or `false`, or nothing) are told from `date`, an object.
const PAGE_TEXTS = new Set(["url", "inputPath", "outputPath", "fileSlug", "filePathStem"]);
// The methods it may call on one of those texts.
const TEXT_TESTS = new Set(["startsWith", "endsWith", "includes", "indexOf"]);
const LITERALS = new Set(["true", "false", "null", "undefined"]);
const NOT_NAMES = new Set(["this", "arguments", "super", "import", "class", "await", "async", "yield", "delete", "eval", "let", ...LITERALS]);

// Whether all a collection callback does is return a list of the pages it is given. Those hold the
// site's own objects, so this proof doesn't look for what is wrong: the whole text has to be
//   (api) => api.getAll().filter((page) => TEST).slice(1).reverse()
// with `getAll` or `getSortedByDate`, and any number of the three list methods, which are then known
// to be called on a new array. A filter may name parts of its test first (`const url = TEST;`). TEST
// is made of literals, `page.url` and the like, `page.data.key`, and operators that never convert a
// value to text or a number (`==`, `<` and `+` can: that runs an object's `toString`). It calls
// nothing but a text's own `startsWith` and the like, and writes nothing.
//
// It may also read names from outside (`settings.menu`). They never get a page, nor anything made
// from one, so no code such a read runs can learn the order the pages are in.
//
// `page.data.key.deeper` reads an object of the site's, where a getter would run its code with the
// page's own object: `held(paths)` says whether each of those paths, on every page, is plain values.
//
// Gives "all" when there is no `slice`: which pages are in the list doesn't follow their order then,
// and it has them in that order (or its reverse). "some" when there is one.
function onlyListsPages(fn, held = () => false) {
  if (typeof fn !== "function" || fn.brrrtyUserFn) return false;
  const tokens = pureTokens(Function.prototype.toString.call(fn));
  if (tokens === null) return false;
  let at = 0;
  let cut = false;
  const deep = [];
  const is = (v, t = "p") => tokens[at] !== undefined && tokens[at].t === t && tokens[at].v === v;
  const take = (v, t) => is(v, t) && ++at > 0;
  const takeOne = (...vs) => vs.some((v) => take(v));
  const word = () => (tokens[at] && tokens[at].t === "id" ? tokens[at++].v : null);
  const name = () => (tokens[at] && (PURE_KEYWORDS.has(tokens[at].v) || NOT_NAMES.has(tokens[at].v)) ? null : word());
  // A function of one parameter whose body is one expression, which `body(parameter)` follows,
  // after the statements `before` takes.
  const lambda = (body, before = () => true) => {
    let param;
    let block = true;
    if (take("function", "id")) {
      if (!is("(")) name();
      if (!take("(") || (param = name()) === null || !take(")")) return false;
    } else {
      const parens = take("(");
      if ((param = name()) === null || (parens && !take(")")) || !take("=>")) return false;
      block = is("{");
    }
    if (!block) return body(param);
    if (!take("{") || !before(param) || !take("return", "id") || !body(param)) return false;
    take(";");
    return take("}");
  };
  let api = null;
  // The `const`s of the filter being followed, and whether each is a primitive for certain.
  let consts = new Map();
  // Each of these gives "text" for a value that is a primitive for certain, "any" for another, and
  // false for what it can't follow.
  const value = (page) => {
    let turned = false;
    while (take("!") || take("typeof", "id")) turned = true;
    const kind = operand(page);
    return kind && (turned ? "text" : kind);
  };
  const operand = (page) => {
    let kind;
    if (take("(")) {
      kind = test(page);
      if (!kind || !take(")")) return false;
    } else if (is("s", "x") || is("n", "x")) {
      at++;
      return "text";
    } else {
      const w = word();
      if (LITERALS.has(w)) return "text";
      if (w === null || w === api || PURE_KEYWORDS.has(w) || NOT_NAMES.has(w)) return false;
      if (w === page) {
        if (!takeOne(".", "?.")) return false;
        const member = word();
        if (member === "data") {
          const path = [];
          while (takeOne(".", "?.")) path.push(word());
          if (path.length === 0 || path.includes(null)) return false;
          if (path.length > 1) deep.push(path);
          return is("(") ? false : "any";
        }
        if (member === "date") return "any";
        if (!PAGE_TEXTS.has(member)) return false;
        kind = "text";
      } else if (consts.has(w)) kind = consts.get(w);
      else {
        while (takeOne(".", "?.")) if (word() === null) return false;
        return is("(") ? false : "any";
      }
    }
    if (!takeOne(".", "?.")) return is("(") ? false : kind;
    const method = word();
    if (kind !== "text" || !TEXT_TESTS.has(method) || isPatched(method) || !take("(")) return false;
    return test(page) === "text" && take(")") && !is(".") && !is("?.") && !is("(") ? "text" : false;
  };
  const test = (page) => {
    let kind = "text";
    do {
      const next = value(page);
      if (!next) return false;
      if (next === "any") kind = "any";
    } while (takeOne("&&", "||", "??", "===", "!=="));
    if (!take("?")) return kind;
    const yes = test(page);
    const no = yes && take(":") && test(page);
    return no && (yes === "text" && no === "text" ? "text" : "any");
  };
  const constants = (page) => {
    consts = new Map();
    while (take("const", "id")) {
      const called = name();
      if (called === null || called === page || !take("=")) return false;
      const kind = test(page);
      if (!kind) return false;
      consts.set(called, kind);
      take(";");
    }
    return true;
  };
  const list = (param) => {
    api = param;
    if (take("(")) return list(param) && take(")");
    if (word() !== api || !take(".") || !["getAll", "getSortedByDate"].includes(word()) || !take("(") || !take(")")) return false;
    while (take(".")) {
      const method = word();
      if (!["filter", "slice", "reverse"].includes(method) || isPatched(method) || !take("(")) return false;
      if (method === "filter") {
        consts = new Map();
        if (!lambda(test, constants)) return false;
        take(",");
      } else if (method === "slice") {
        cut = true;
        while (take("-") || take("n", "x") || take(","));
      }
      if (!take(")")) return false;
    }
    return true;
  };
  return lambda(list) && at === tokens.length && (deep.length === 0 || held(deep)) && (cut ? "some" : "all");
}

// Whether a collection callback's result follows the order of the pages only through one sort:
//   (api) => api.getAll().filter((page) => TEST).sort((a, b) => KEY(b) - KEY(a)).slice(0, 5)
//   (api) => { const out = []; for (const page of api.getAll()) { ...; out.push(page); }
//     return out.sort(...); }
// or null when its text doesn't prove it. Nothing else may see where a page is in a list: a test
// takes only the page, a loop only pushes onto the list, and neither ends early nor keeps anything
// in a variable of its own from one page to the next. The code they call is the site's, but it gets
// one page at a time. As for every trial of the orders, it is taken to give one page one answer.
//
// The sort compares by the difference of one number for each page, the same text for both. When no
// two of those are the same (`oneOrder` looks, as the callback runs), the sorted list is the same
// from any order, and so is what the callback makes of it, whatever that is.
//
// `cmp` is the comparison's text. When only the first pages of the sorted list are kept (the last,
// with `fromEnd`), `keep` is how many, and 0 when it may be all.
function sortsAll(fn) {
  if (typeof fn !== "function" || fn.brrrtyUserFn) return null;
  if (["sort", "filter", "push", Symbol.iterator].some((m) => isPatched(m))) return null;
  const src = Function.prototype.toString.call(fn);
  const tokens = pureTokens(src);
  if (tokens === null) return null;
  // `var` outlives a turn of its loop.
  const never = new Set(["arguments", "eval", "with", "this", "super", "async", "await", "yield", "var", "import"]);
  if (tokens.some((t, k) => t.t === "id" && never.has(t.v) && !isMember(tokens, k))) return null;
  const is = (k, v, t = "p") => tokens[k] !== undefined && tokens[k].t === t && tokens[k].v === v;
  const isName = (k) => tokens[k] !== undefined && tokens[k].t === "id" && !PURE_KEYWORDS.has(tokens[k].v) && !NOT_NAMES.has(tokens[k].v);
  let at = 0;
  const take = (...vs) => {
    if (!vs.every((v, n) => is(at + n, v, /^\w/.test(v) ? "id" : "p"))) return false;
    at += vs.length;
    return true;
  };
  // The callback's own names, which hold the pages in order: only what is followed here has them.
  const own = new Set();
  const free = (from, to) => {
    for (let k = from; k < to; k++) if (tokens[k].t === "id" && own.has(tokens[k].v) && !isMember(tokens, k)) return false;
    return true;
  };
  // Whether the code from `from` to `to` sets only names it declares itself.
  const setsOwn = (from, to) => {
    const declared = new Set();
    for (let k = from; k < to; k++) if ((is(k, "let", "id") || is(k, "const", "id")) && isName(k + 1)) declared.add(tokens[k + 1].v);
    const local = (k) => k >= from && k < to && isName(k) && !isMember(tokens, k) && declared.has(tokens[k].v);
    // `for (X of LIST)` and `for (X in LIST)` set `X` with no operator. A header with `;` sets
    // only with operators, which the loop below sees.
    const setsOwnHeader = (open) => {
      const close = pureClose(tokens, open);
      if (close < 0) return false;
      for (let k = open + 1, depth = 0; k < close; k++) {
        if (isOpen(tokens[k])) depth++;
        else if (isClose(tokens[k])) depth--;
        else if (depth === 0 && is(k, ";")) return true;
      }
      if (is(open + 1, "let", "id") || is(open + 1, "const", "id")) return isName(open + 2) || is(open + 2, "{") || is(open + 2, "[");
      return local(open + 1) && (is(open + 2, "of", "id") || is(open + 2, "in", "id"));
    };
    for (let k = from; k < to; k++) {
      if (is(k, "delete", "id") && !isMember(tokens, k)) return false;
      if (is(k, "for", "id") && !isMember(tokens, k) && is(k + 1, "(") && !setsOwnHeader(k + 1)) return false;
      if (tokens[k].t !== "p" || !ASSIGN_OPS.has(tokens[k].v)) continue;
      const before = ["++", "--"].includes(tokens[k].v) && !endsValue(tokens, k - 1) && local(k + 1) && ![".", "?.", "["].some((v) => is(k + 2, v));
      if (!local(k - 1) && !before) return false;
    }
    return true;
  };
  // The parameters and the body of the function that fills `from` to `to`, or null.
  const inline = (from, to) => {
    if (is(to - 1, ",")) to--;
    let k = from;
    const plain = is(k, "function", "id");
    if (plain) k += isName(k + 1) ? 2 : 1;
    if (!plain && isName(k) && is(k + 1, "=>")) return { params: [k, k + 1], body: [k + 2, to] };
    if (!is(k, "(")) return null;
    const close = pureClose(tokens, k);
    if (close < 0 || (plain ? !is(close + 1, "{") : !is(close + 1, "=>"))) return null;
    return { params: [k + 1, close], body: [close + (plain ? 1 : 2), to] };
  };
  // `api.getAll()` with any filters, or a list made before. A filter gets the page and no more.
  const source = () => {
    if (isName(at) && own.has(tokens[at].v) && tokens[at].v !== api) at++;
    else if (!take(api, ".", "getAll", "(", ")")) return false;
    while (take(".", "filter", "(")) {
      const close = pureClose(tokens, at - 1);
      const test = close < 0 ? null : inline(at, close);
      if (test === null || !free(at, close) || !setsOwn(at, close)) return false;
      for (let k = test.params[0], depth = 0; k < test.params[1]; k++) {
        if (isOpen(tokens[k])) depth++;
        else if (isClose(tokens[k])) depth--;
        else if (is(k, "...") || (depth === 0 && is(k, ","))) return false;
      }
      at = close + 1;
    }
    return true;
  };
  // `for (const page of LIST) { ... }`
  const loop = () => {
    if (!(take("for", "(", "const") || take("for", "(", "let")) || !isName(at) || own.has(tokens[at].v)) return false;
    at++;
    if (!take("of") || !source() || !take(")") || !is(at, "{")) return false;
    const close = pureClose(tokens, at);
    if (close < 0 || !setsOwn(at, close)) return false;
    for (let k = at + 1; k < close; k++) {
      if (tokens[k].t !== "id" || isMember(tokens, k)) continue;
      if (["break", "return"].includes(tokens[k].v)) return false;
      if (!own.has(tokens[k].v)) continue;
      // `out.push(...)` on its own: what it gives is how many there are so far.
      const statement = [";", "{", "}", ")"].some((v) => is(k - 1, v)) || is(k - 1, "else", "id") || startsStatement(tokens, k);
      const head = is(k - 1, ")") ? tokens[pureOpener(tokens, k - 1) - 1] : null;
      if (!statement || tokens[k].v === api || (head && !(head.t === "id" && ["if", "for", "while"].includes(head.v)))) return false;
      if (!is(k + 1, ".") || !is(k + 2, "push", "id") || !is(k + 3, "(")) return false;
      const end = pureClose(tokens, k + 3);
      if (end < 0 || !(is(end + 1, ";") || is(end + 1, "}") || startsStatement(tokens, end + 1))) return false;
    }
    at = close + 1;
    return true;
  };
  // `(a, b) => KEY(a) - KEY(b)`: one text, but for the name.
  const difference = (from, to) => {
    const f = inline(from, to);
    if (f === null || !free(from, to)) return false;
    let [k, end] = f.body;
    const [p] = f.params;
    const last = is(f.params[1] - 1, ",") ? f.params[1] - 1 : f.params[1];
    if (last - p !== 3 || !isName(p) || !is(p + 1, ",") || !isName(p + 2) || tokens[p].v === tokens[p + 2].v) return false;
    if (is(k, "{")) {
      if (pureClose(tokens, k) !== end - 1 || !is(k + 1, "return", "id")) return false;
      k += 2;
      end -= is(end - 2, ";") ? 2 : 1;
    }
    let minus = -1;
    for (let j = k, depth = 0; j < end; j++) {
      const { t, v } = tokens[j];
      if (isOpen(tokens[j])) {
        if (v === "{") return false;
        depth++;
      } else if (isClose(tokens[j])) depth--;
      else if (depth === 0 && t === "p" && v === "-" && minus < 0) minus = j;
      else if (depth === 0 && t === "p" && v !== "." && v !== "?.") return false;
      else if (depth === 0 && t === "id" && PURE_KEYWORDS.has(v) && v !== "new" && !isMember(tokens, j)) return false;
      if (t === "p" && (ASSIGN_OPS.has(v) || v === "=>")) return false;
      if (t === "x" && tokens[j].raw === undefined) return false;
      if (t === "id" && v === "function" && !isMember(tokens, j)) return false;
    }
    if (minus <= k || end - minus !== minus - k + 1) return false;
    let sides = null;
    for (let j = k; j < minus; j++) {
      const x = tokens[j];
      const y = tokens[j + minus - k + 1];
      if (x.t !== y.t) return false;
      const param = (n) => !isMember(tokens, n) && isName(n) && (tokens[n].v === tokens[p].v || tokens[n].v === tokens[p + 2].v);
      if (param(j) || param(j + minus - k + 1)) {
        if (!param(j) || !param(j + minus - k + 1) || x.v === y.v) return false;
        sides ??= x.v;
        if (sides !== x.v) return false;
      } else if (x.v !== y.v || x.raw !== y.raw) return false;
    }
    return sides !== null;
  };
  // Of the function itself: its one parameter, and its block or expression.
  const whole = inline(0, tokens.length);
  if (whole === null || whole.params[1] - whole.params[0] !== 1 || !isName(whole.params[0])) return null;
  const api = tokens[whole.params[0]].v;
  own.add(api);
  at = whole.body[0];
  if (take("{")) {
    if (pureClose(tokens, at - 1) !== tokens.length - 1) return null;
    while (!take("return")) {
      if (is(at, "for", "id")) {
        if (!loop()) return null;
        continue;
      }
      if (!(take("const") || take("let")) || !isName(at) || own.has(tokens[at].v)) return null;
      const name = tokens[at++].v;
      if (!take("=") || !(take("[", "]") || source())) return null;
      own.add(name);
      if (!take(";") && !tokens[at]?.nl) return null;
    }
  }
  if (!source() || !take(".", "sort", "(")) return null;
  const close = pureClose(tokens, at - 1);
  if (close < 0 || !difference(at, close)) return null;
  const cmp = src.slice(tokens[at].at, tokens[close].at).trim();
  at = close + 1;
  if (!free(at, tokens.length)) return null;
  const found = { cmp, keep: 0, fromEnd: false };
  if (isPatched("reverse") || isPatched("slice")) return found;
  while (take(".", "reverse", "(", ")")) found.fromEnd = !found.fromEnd;
  if (take(".", "slice", "(") && is(at, "n", "x") && tokens[at].raw === "0" && is(at + 1, ",") && is(at + 2, "n", "x") && is(at + 3, ")") && /^\d+$/.test(tokens[at + 2].raw)) {
    found.keep = Number(tokens[at + 2].raw);
  }
  if (found.keep === 0) found.fromEnd = false;
  return found;
}

// Whether the `keep` first pages of `list` (or last, or all: see `sortsAll`), which `cmp` sorted,
// are the same from any order: `cmp` gives the difference of two numbers, so they are when each is
// less than the next. Those not kept may tie, but one that is no number has no place at all.
function oneOrder(list, cmp, { keep, fromEnd }) {
  const n = list.length;
  // A sort puts these last without asking.
  if (list.includes(undefined)) return false;
  for (let i = 0; i + 1 < n; i++) {
    const d = Number(cmp(list[i], list[i + 1]));
    if (!(d <= 0)) return false;
    if (d === 0 && (keep === 0 || (fromEnd ? i + 1 >= n - keep : i < keep))) return false;
  }
  return true;
}

// Runs `call`, which runs a callback `sorts` tells of (see `sortsAll`), and gives what it gives and
// whether its sort settled the order.
function watchSort(sorts, call) {
  const { sort } = Array.prototype;
  if (!Object.getOwnPropertyDescriptor(Array.prototype, "sort").writable) return { result: call(), settled: false };
  // Of every sort by that text, should what the callback calls have one too.
  let settled = null;
  const watched = {
    sort(...args) {
      const list = Reflect.apply(sort, this, args);
      const [cmp] = args;
      if (typeof cmp === "function" && Function.prototype.toString.call(cmp) === sorts.cmp) settled = settled !== false && oneOrder(list, cmp, sorts);
      return list;
    },
  }.sort;
  ownBuiltIns.add(watched);
  // Set and put back by assignment: `Object.defineProperty` on a built-in prototype sends the build
  // back (see `definedOnWatched`), and this leaves the property as it was.
  Array.prototype.sort = watched;
  try {
    const result = call();
    return { result, settled: settled === true };
  } finally {
    Array.prototype.sort = sort;
  }
}
