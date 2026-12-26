// Regenerates grammars/prism.json: the Prism grammars that
// @11ty/eleventy-plugin-syntaxhighlight highlights with (the versions in
// pins.cjs), for the fence languages there and everything they load.
//
//   node tools/gen-grammars.cjs <node_modules> grammars/prism.json
//
// <node_modules> is a directory with the pinned prismjs and plugin
// installed. Run from crates/brrrty-prism with Node 20 or later. The file is
// written only once every check below passes.
//
// The languages are loaded the way the plugin loads them: `require("prismjs")`
// (core, markup, css, clike, javascript), then the plugin's own PrismLoader.js,
// which loads diff and the diff-highlight plugin and then, for each name,
// normalizes the alias and calls Prism's `loadLanguages`. So `require`
// dependencies, `extend` and `insertBefore` are resolved by Prism itself.
//
// Grammars are written as they stand once loaded, before any tokenizing (the
// tokenizer merges `rest` into its grammar on first use). Each grammar is
// {"tokens": [[name, [pattern, ...]], ...], "rest": id | null}, its tokens in
// Prism's `for...in` order, and each pattern is
// {"source", "flags", "lookbehind", "greedy", "alias": [..], "inside": id | null}.
// `inside` and `rest` are ids into "grammars", so shared and cyclic grammars
// stay shared and cyclic.
//
// Which grammar a language gets can depend on the order languages are loaded
// in (a later language can modify or reload an earlier one). Each fence
// language is therefore also loaded on its own, and all of them in three
// more orders, and every grammar compared with this one. "orderDependent"
// lists, per language, the patterns that differ. A pattern whose `inside` is
// there in one order and missing in another (markdown's front matter, which
// is YAML only once yaml is loaded) is recorded for the tokenizer to refuse
// where it matters, and so is a whole token a language's grammar has only in
// some orders (pug's filters for less, markdown and sass), whose patterns
// are marked "optional". Any other difference fails the generator.
//
// "baseKeys" are the grammars Prism.languages has before any language is
// loaded (Prism's core, then the plugin's diff), and "keysByLanguage" the
// ones it has once a fence language is loaded on its own: what a hook that
// looks a language up surely finds, whatever order 11ty renders pages in.
//
// "hooks" has the source of every hook Prism has once loaded, and
// "hooksByLanguage" how many of each a fence language adds alone; the
// tokenizer has to port them. "components" is Prism's components.json
// languages and aliases, for the plugin's alias normalization. "mutators"
// is described at `mutators` below.

'use strict';

const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const { FENCES, load } = require('./pins.cjs');

function isGrammar(v) {
  return v !== null && typeof v === 'object' && !(v instanceof RegExp) && !Array.isArray(v);
}

const PATTERN_KEYS = new Set(['pattern', 'lookbehind', 'greedy', 'alias', 'inside']);

// The grammars reachable from `roots` (objects), numbered in the order they
// are first reached, depth first.
function snapshot(roots) {
  const ids = new Map();
  const grammars = [];
  function visit(g) {
    if (!isGrammar(g)) throw new Error('not a grammar: ' + String(g));
    if (ids.has(g)) return ids.get(g);
    const id = grammars.length;
    ids.set(g, id);
    const out = { tokens: [], rest: null };
    grammars.push(out);
    for (const name in g) {
      // Exactly what Prism's matchGrammar skips.
      if (!Object.prototype.hasOwnProperty.call(g, name) || !g[name]) continue;
      if (name === 'rest') {
        out.rest = visit(g.rest);
        continue;
      }
      const list = Array.isArray(g[name]) ? g[name] : [g[name]];
      const patterns = list.map((p) => {
        const re = p instanceof RegExp ? p : p.pattern;
        if (!(re instanceof RegExp)) throw new Error(`token ${name}: no pattern`);
        if (!(p instanceof RegExp)) {
          for (const k of Object.keys(p)) {
            if (!PATTERN_KEYS.has(k)) throw new Error(`token ${name}: unknown key ${k}`);
          }
        }
        const alias = p instanceof RegExp || !p.alias ? [] : Array.isArray(p.alias) ? p.alias : [p.alias];
        for (const a of alias) if (typeof a !== 'string') throw new Error(`token ${name}: alias`);
        return {
          source: re.source,
          flags: re.flags,
          lookbehind: !(p instanceof RegExp) && !!p.lookbehind,
          greedy: !(p instanceof RegExp) && !!p.greedy,
          alias,
          inside: !(p instanceof RegExp) && p.inside ? p.inside : null,
        };
      });
      out.tokens.push([name, patterns]);
    }
    // Number nested grammars after this one's tokens are listed.
    for (const [, patterns] of out.tokens) {
      for (const p of patterns) if (p.inside) p.inside = visit(p.inside);
    }
    return id;
  }
  const rootIds = roots.map(visit);
  return { rootIds, grammars };
}

// The token names and aliases in `g` and every grammar it reaches.
function tokenNames(g, out = new Set(), seen = new Set()) {
  if (!isGrammar(g) || seen.has(g)) return out;
  seen.add(g);
  for (const name in g) {
    if (!Object.prototype.hasOwnProperty.call(g, name) || !g[name]) continue;
    if (name === 'rest') {
      tokenNames(g.rest, out, seen);
      continue;
    }
    out.add(name);
    for (const p of [].concat(g[name])) {
      if (p instanceof RegExp) continue;
      for (const a of [].concat(p.alias || [])) out.add(a);
      if (p.inside) tokenNames(p.inside, out, seen);
    }
  }
  return out;
}

// Whether `hook`, run on `env`, does anything but read the properties in
// `reads`: anything else it reads, writes or throws counts as acting.
function acts(hook, env, reads) {
  let acted = false;
  const proxy = new Proxy(env, {
    get(t, k) {
      if (!reads.includes(k)) acted = true;
      return t[k];
    },
    has(t, k) {
      if (!reads.includes(k)) acted = true;
      return k in t;
    },
    set() {
      acted = true;
      return true;
    },
    deleteProperty() {
      acted = true;
      return true;
    },
    defineProperty() {
      acted = true;
      return true;
    },
    ownKeys(t) {
      acted = true;
      return Reflect.ownKeys(t);
    },
  });
  try {
    hook(proxy);
  } catch {
    acted = true;
  }
  return acted;
}

// The Prism.languages keys that hooks `base` doesn't have can act on in
// Prism.highlight: a `before-tokenize` or `after-tokenize` hook that reads
// more than `env.language`, or a `wrap` hook that reads more than
// `env.language` and `env.type` for some token the key's grammar has
// (Prism.highlight runs no other hooks). A `diff-` name stands for the diff
// grammar. A hook with the same source as one in `base` is a component's
// hook added again when Prism reloads it: it does to a language what the
// one in `base` does, which Brrrty ports, so it can only change the
// languages of the components reloaded, which are counted already.
function hookKeys(Prism, base) {
  const known = new Set();
  for (const v of Object.values(base)) for (const src of v) known.add(src);
  const extra = [];
  for (const [k, v] of Object.entries(Prism.hooks.all)) {
    for (const f of v) if (!known.has(String(f))) extra.push([k, f]);
  }
  const out = new Set();
  const keys = Object.keys(Prism.languages).filter((k) => isGrammar(Prism.languages[k]));
  const probes = keys.map((k) => [k, k]);
  if (keys.includes('diff')) probes.push(['diff', 'diff-javascript']);
  for (const [key, language] of probes) {
    const grammar = Prism.languages[key];
    const types = [...tokenNames(grammar)];
    for (const [name, hook] of extra) {
      let hit = false;
      if (name === 'before-tokenize' || name === 'after-tokenize') {
        hit = acts(hook, { code: '', grammar, language, tokens: [] }, ['language']);
      } else if (name === 'wrap') {
        hit = types.some((type) =>
          acts(hook, { type, content: '', tag: 'span', classes: ['token', type], attributes: {}, language }, ['language', 'type']),
        );
      }
      if (hit) out.add(key);
    }
  }
  return [...out];
}

// Child: load `names` in order and print the state; with `baseHooks` (a
// file of another state's hooks), also the keys hooks beyond those act on.
function child(nm, names, baseHooks) {
  const { Prism, PrismLoader, normalize, components, versions } = load(nm);
  const hooksBefore = {};
  for (const [k, v] of Object.entries(Prism.hooks.all)) hooksBefore[k] = v.length;
  const baseKeys = Object.keys(Prism.languages).filter((k) => isGrammar(Prism.languages[k]));
  const fences = names.map((name) => {
    const id = normalize(name);
    PrismLoader(name);
    return [name, id, isGrammar(Prism.languages[id]) ? id : null];
  });
  const languages = Object.keys(Prism.languages).filter((k) => isGrammar(Prism.languages[k]));
  const snap = snapshot(languages.map((k) => Prism.languages[k]));
  const hooks = {};
  for (const [k, v] of Object.entries(Prism.hooks.all)) {
    hooks[k] = v.map((f) => String(f));
  }
  return {
    versions,
    hookKeys: baseHooks ? hookKeys(Prism, JSON.parse(fs.readFileSync(baseHooks, 'utf8'))) : null,
    fences,
    languages: languages.map((k, i) => [k, snap.rootIds[i]]),
    grammars: snap.grammars,
    hooks,
    hooksBefore,
    baseKeys,
    components: Object.entries(components.languages)
      .filter(([id]) => id !== 'meta')
      .map(([id, c]) => [id, c.alias === undefined ? [] : [].concat(c.alias)]),
  };
}

function run(nm, names, baseHooks) {
  const args = [__filename, '--child', nm, JSON.stringify(names)].concat(baseHooks ? [baseHooks] : []);
  const out = execFileSync(process.execPath, args, {
    maxBuffer: 1 << 30,
  });
  return JSON.parse(out);
}

// Where the grammars reachable from `a` in state `sa` and from `b` in `sb`
// differ, walking both in step: "token/index > token/index: field".
function differences(sa, a, sb, b) {
  const out = [];
  const seen = new Set();
  function walk(x, y, at) {
    const key = x + ',' + y;
    if (seen.has(key)) return;
    seen.add(key);
    const gx = sa.grammars[x];
    const gy = sb.grammars[y];
    const names = (g) => g.tokens.map(([n, ps]) => n + '*' + ps.length).join(' ');
    // `y` may lack whole tokens `x` has (pug's filters for the languages
    // loaded so far); anything else different in the tokens is one finding.
    const have = gy.tokens.map(([n, ps]) => n + '*' + ps.length);
    let next = 0;
    const pairs = [];
    for (const [n, ps] of gx.tokens) {
      if (have[next] === n + '*' + ps.length) pairs.push([n, ps, gy.tokens[next++][1]]);
      else out.push(`${at ? at + ' > ' : ''}${n}: optional`);
    }
    if (next !== have.length) return out.push(`${at || '(root)'}: tokens`);
    if ((gx.rest === null) !== (gy.rest === null)) return out.push(`${at || '(root)'}: rest`);
    if (gx.rest !== null) walk(gx.rest, gy.rest, at + ' > rest');
    pairs.forEach(([n, ps, qs]) => {
      ps.forEach((p, i) => {
        const q = qs[i];
        const here = (at ? at + ' > ' : '') + n + '/' + i;
        for (const k of ['source', 'flags', 'lookbehind', 'greedy', 'alias']) {
          if (JSON.stringify(p[k]) !== JSON.stringify(q[k])) out.push(`${here}: ${k}`);
        }
        if ((p.inside === null) !== (q.inside === null)) out.push(`${here}: inside`);
        else if (p.inside !== null) walk(p.inside, q.inside, here);
      });
    });
  }
  walk(a, b, '');
  return out;
}

function rootOf(state, lang) {
  const hit = state.languages.find(([k]) => k === lang);
  return hit ? hit[1] : null;
}

// A seeded shuffle, so the output is the same on every run.
function shuffled(xs, seed) {
  const out = xs.slice();
  let s = seed;
  for (let i = out.length - 1; i > 0; i--) {
    s = (s * 1103515245 + 12345) % 2147483648;
    const j = s % (i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

// Prism.languages is one object for the whole build in 11ty, so a page that
// loads a language Brrrty doesn't have can change the grammars of the ones
// it has, for every page 11ty renders after it. Which grammars a component
// changes comes from components.json, the way Prism's own loadLanguages
// reads it (dependencies.js): loading it reloads every loaded component it
// modifies or that depends on it, until nothing changes. A Prism.languages
// key is changed when its component is reloaded, or its grammar reaches the
// grammar of one that is. Every component is then loaded after the fence
// languages and before them, and every grammar compared: one that changes
// where components.json says it doesn't fails the generator, and so does a
// component that adds a hook, which Brrrty would have to port.
//
// "mutators" maps each component (and its aliases, as the plugin names
// them) that changes any grammar to the Prism.languages keys it changes.
function mutators(nm, state) {
  const { components, plugin } = load(nm);
  const getLoader = require(require.resolve('prismjs/dependencies', { paths: [plugin] }));
  const ids = Object.keys(components.languages).filter((id) => id !== 'meta');
  const alias = new Map();
  for (const id of ids) {
    alias.set(id, id);
    for (const a of [].concat(components.languages[id].alias || [])) alias.set(a, id);
  }
  const keys = state.languages.map(([k]) => k);
  const loadedIds = new Set(keys.filter((k) => alias.has(k)).map((k) => alias.get(k)));
  // Grammars reachable from each key.
  const reach = new Map();
  for (const [k, root] of state.languages) {
    const seen = new Set();
    const stack = [root];
    while (stack.length) {
      const g = stack.pop();
      if (seen.has(g)) continue;
      seen.add(g);
      const gr = state.grammars[g];
      if (gr.rest !== null) stack.push(gr.rest);
      for (const [, ps] of gr.tokens) for (const p of ps) if (p.inside !== null) stack.push(p.inside);
    }
    reach.set(k, seen);
  }
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'gen-grammars-'));
  const baseHooks = path.join(dir, 'hooks.json');
  fs.writeFileSync(baseHooks, JSON.stringify(state.hooks));
  const out = {};
  try {
    for (const c of ids) {
      if (loadedIds.has(c)) continue;
      // What components.json says: the components Prism reloads.
      const reloaded = getLoader(components, [c], keys).getIds().filter((id) => loadedIds.has(id));
      const roots = new Set(keys.filter((k) => reloaded.includes(alias.get(k))).map((k) => rootOf(state, k)));
      const changed = new Set(
        keys.filter((k) => reloaded.includes(alias.get(k)) || [...roots].some((r) => reach.get(k).has(r))),
      );
      // What loading it does, in either order. Some components change a
      // grammar components.json doesn't say they touch (cilkc's
      // insertBefore replaces Prism.languages.c).
      for (const order of [FENCES.concat([c]), [c].concat(FENCES)]) {
        const s = run(nm, order, baseHooks);
        for (const k of keys) {
          const r = rootOf(s, k);
          if (r === null) throw new Error(`loading ${c} removes ${k}`);
          if (differences(state, rootOf(state, k), s, r).length > 0) changed.add(k);
        }
        for (const k of s.hookKeys) if (keys.includes(k)) changed.add(k);
      }
      if (changed.size > 0) {
        const list = keys.filter((k) => changed.has(k));
        for (const [name, id] of alias) if (id === c) out[name] = list;
      }
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return out;
}

// JSON with one line for anything holding no array or object of more than
// scalars (a pattern, a fence, a list of names), so diffs stay small.
function pretty(v, indent) {
  const flat = (x) => x === null || typeof x !== 'object';
  const simple = (x) => flat(x) || Object.values(x).every((y) => flat(y) || (Array.isArray(y) && y.every(flat)));
  if (simple(v)) return JSON.stringify(v);
  const inner = indent + ' ';
  if (Array.isArray(v)) {
    return '[\n' + v.map((x) => inner + pretty(x, inner)).join(',\n') + '\n' + indent + ']';
  }
  const entries = Object.entries(v).map(([k, x]) => inner + JSON.stringify(k) + ': ' + pretty(x, inner));
  return '{\n' + entries.join(',\n') + '\n' + indent + '}';
}

function main(nm, outFile) {
  const state = run(nm, FENCES);
  const others = [run(nm, FENCES.slice().reverse()), run(nm, shuffled(FENCES, 7)), run(nm, shuffled(FENCES, 11))];
  const langs = state.languages.map(([k]) => k);
  // language -> the patterns whose grammar differs between load orders.
  const orderDependent = {};
  const alone = new Map();
  for (const [name] of state.fences) {
    if (!alone.has(name)) alone.set(name, run(nm, [name]));
  }
  for (const lang of langs) {
    const states = others.slice();
    // Each fence loaded alone, where it loads `lang`.
    for (const solo of alone.values()) {
      if (rootOf(solo, lang) !== null) states.push(solo);
    }
    for (const s of states) {
      const r = rootOf(s, lang);
      if (r === null) throw new Error(`${lang} is missing in another load order`);
      for (const d of differences(state, rootOf(state, lang), s, r)) {
        const list = (orderDependent[lang] = orderDependent[lang] || []);
        if (!list.includes(d)) list.push(d);
      }
    }
  }
  const hooksByLanguage = {};
  for (const [name, id] of state.fences) {
    const solo = alone.get(name);
    const added = {};
    for (const [k, v] of Object.entries(solo.hooks)) {
      const n = v.length - (solo.hooksBefore[k] || 0);
      if (n > 0) added[k] = n;
    }
    if (id !== null && !(id in hooksByLanguage)) hooksByLanguage[id] = added;
  }
  // What Prism.languages surely has once a fence language is loaded,
  // whatever was loaded before: its keys when loaded alone.
  const keysByLanguage = {};
  for (const [name, id] of state.fences) {
    if (id !== null && !(id in keysByLanguage)) {
      keysByLanguage[id] = alone.get(name).languages.map(([k]) => k);
    }
  }
  const out = {
    generator: 'tools/gen-grammars.cjs',
    prism: state.versions.prism,
    plugin: state.versions.plugin,
    fences: state.fences.map(([name, normalized, grammar]) => ({ name, normalized, known: grammar !== null })),
    languages: Object.fromEntries(state.languages),
    orderDependent,
    hooksByLanguage,
    baseKeys: state.baseKeys,
    keysByLanguage,
    mutators: mutators(nm, state),
    hooks: state.hooks,
    components: state.components,
    grammars: state.grammars,
  };
  // A pattern whose `inside` is there in one order and not in another (a
  // language that embeds an optional one) is recorded: the tokenizer can
  // refuse code where that pattern matches. Any other difference fails,
  // and nothing is written.
  // A whole token of the language's own grammar that another order lacks
  // is marked "optional": the tokenizer refuses code it matches.
  for (const [lang, ds] of Object.entries(orderDependent)) {
    for (const d of ds) {
      const optional = /^([^ >]+): optional$/.exec(d);
      if (optional) {
        const [, patterns] = state.grammars[rootOf(state, lang)].tokens.find(([n]) => n === optional[1]);
        for (const p of patterns) p.optional = true;
      } else if (!d.endsWith(': inside')) {
        console.error(`${lang} depends on load order: ${d}`);
        process.exit(1);
      }
    }
  }
  const tmp = outFile + '.tmp';
  fs.writeFileSync(tmp, pretty(out, '') + '\n');
  fs.renameSync(tmp, outFile);
}

if (process.argv[2] === '--child') {
  process.stdout.write(JSON.stringify(child(process.argv[3], JSON.parse(process.argv[4]), process.argv[5])));
} else if (process.argv.length === 4) {
  main(path.resolve(process.argv[2]), process.argv[3]);
} else {
  console.error('usage: node tools/gen-grammars.cjs <node_modules> <out-file>');
  process.exit(2);
}
