// `addLiquidTag`: Liquid templates rendered by the site's own LiquidJS, in Node.
//
// A custom tag's `parse` and `render` are written against LiquidJS itself: the tag token, the
// tokens after it, `this.liquid` (its parser, renderer, loader and options) and the render's
// `Context`, whose scopes the tag may write. None of that can stand apart from the template
// around it, so a template that uses such a tag, itself or through a partial, renders here whole.
// So does one that uses a shortcode that reads `this.ctx`, which is that `Context`.
// (`Langs::liquid_in_node` decides); every other template stays with Brrrty's own Liquid.
//
// The engine is set up as 11ty 3.1.8's src/Engines/Liquid.js does (MIT, see NOTICE): the same
// options, `this.page` and `this.eleventy` on filters and shortcodes, the same reading of a
// shortcode's arguments. The LiquidJS is the copy the installed 11ty loads.

// The `liquidjs` the installed `@11ty/eleventy` loads: 3.x imports it, 1.x and 2.x require it
// (two builds of the package, with classes of their own). Null when there is none.
async function loadLiquidjs(major) {
  let dir;
  try {
    dir = path.dirname(requireHere.resolve("@11ty/eleventy"));
  } catch {
    dir = root;
  }
  try {
    const found = major < 3 ? createRequire(path.join(dir, "brrrty-resolve.js"))("liquidjs") : await importFrom(dir, "liquidjs");
    const lib = typeof found?.Liquid === "function" ? found : found?.default;
    return typeof lib?.Liquid === "function" ? lib : null;
  } catch {
    return null;
  }
}

// 11ty's `Liquid.argumentLexerOptions`, as the one sticky expression `moo` makes of them: the
// first rule that matches wins, and text no rule matches is an error.
const LIQUID_ARGUMENT = /([0-9]+\.*[0-9]*|"(?:\\["\\]|[^\n"\\])*"|'(?:\\['\\]|[^\n'\\])*'|[a-zA-Z0-9.\-_]+)|[, \t]+/y;

function liquidArguments(text) {
  const out = [];
  LIQUID_ARGUMENT.lastIndex = 0;
  for (let at = 0; at < text.length; at = LIQUID_ARGUMENT.lastIndex) {
    const m = LIQUID_ARGUMENT.exec(text);
    if (m === null) throw new Error(`invalid syntax in the arguments \`${text}\`, at \`${text.slice(at)}\``);
    if (m[1] !== undefined) out.push(m[1]);
  }
  return out;
}

// 11ty's `augmentObject`: `page` and `eleventy` of the template being rendered.
function withLiquidPage(target, context) {
  for (const key of ["page", "eleventy"]) {
    const value = context.get([key]);
    if (value) target[key] = value;
  }
  return target;
}

// What LiquidJS and the language ask any object for, which is no variable of the template's.
const NOT_VARIABLES = new Set(["toLiquid", "liquidMethodMissing", "then", "toJSON", "valueOf", "constructor"]);

// What 11ty 4 puts in LiquidJS's `globals` for each render: these of the template's data, which a
// `{% render %}` partial has nowhere else.
function eleventyGlobals(env) {
  const given = {};
  for (const key of ["page", "eleventy", "buildawesome", "collections"]) {
    // A key with nothing in it is an accessor here, which counts the read as missing.
    const d = Object.getOwnPropertyDescriptor(env, key);
    if (d && !d.get) given[key] = d.value;
  }
  return given;
}

// LiquidJS's `globals`, where it looks for a variable no scope and no data has: empty before 11ty 4,
// and an object that notes the names, as Brrrty's own Liquid does. It belongs to the engine, so in 11ty what a tag
// writes there is in every template rendered after it, whatever renders those here: refused.
function notingGlobals(missing, given = {}) {
  const note = (key) => {
    if (typeof key === "string" && !NOT_VARIABLES.has(key) && !Object.hasOwn(given, key)) missing.add(key);
  };
  const written = (t, key) => {
    throw refuse(`writes \`${String(key)}\` to LiquidJS's \`globals\`, which 11ty gives every template rendered after it`);
  };
  return new Proxy(given, {
    set: written,
    defineProperty: written,
    deleteProperty: written,
    setPrototypeOf: () => written(null, "__proto__"),
    get(t, key) {
      note(key);
      return Reflect.get(t, key);
    },
    getOwnPropertyDescriptor(t, key) {
      note(key);
      return Reflect.getOwnPropertyDescriptor(t, key);
    },
  });
}

// Refuses the site's changes to the engine: 11ty renders every Liquid template with this one, and
// those without a custom tag render in Brrrty's own. A filter or tag with a new name is no change to
// those: a template that uses it says that it is unknown. (LiquidJS 9 keeps both in `impls`.)
// Gives `ours(run)`: what `run` changes is Brrrty's own setup, and stays.
function guardEngine(engine) {
  let own = false;
  const guard = (target, refused) => {
    const check = (t, key) => {
      if (own) return;
      const why = refused(t, String(key));
      if (why) throw refuse(`${why} of the site's LiquidJS, which 11ty renders every Liquid template with`);
    };
    return new Proxy(target, {
      set(t, key, value) {
        check(t, key);
        t[key] = value;
        return true;
      },
      defineProperty(t, key, d) {
        check(t, key);
        return Reflect.defineProperty(t, key, d);
      },
      deleteProperty(t, key) {
        check(t, key);
        return Reflect.deleteProperty(t, key);
      },
    });
  };
  for (const [kind, holder] of [["filter", "filters"], ["tag", "tags"]]) {
    const replaced = (t, key) => (Object.hasOwn(t, key) ? `replaces the ${kind} \`${key}\`` : null);
    if (engine[holder].impls) engine[holder].impls = guard(engine[holder].impls, replaced);
    else engine[holder] = guard(engine[holder], replaced);
  }
  engine.options = guard(engine.options, (t, key) => (key === "globals" ? null : `sets the option \`${key}\``));
  return (run) => {
    own = true;
    try {
      run();
    } finally {
      own = false;
    }
  };
}

// The first key at the top level of `env` that isn't as it was in `before`, now: `topLevelChanges`
// without the list. Undefined when there is none.
function firstTopLevelChange(env, before) {
  for (const key of Reflect.ownKeys(env)) {
    const was = before.get(key);
    const now = Object.getOwnPropertyDescriptor(env, key);
    if (was === undefined || now.get !== was.get || !Object.is(now.value, was.value)) return String(key);
  }
  return [...before.keys()].find((key) => !Object.hasOwn(env, key));
}

// Every change a render made to the top level of the data it was given, whichever tag made it and
// however: `before` is each own property as it was. 11ty renders with the page's own data object, so
// its layouts, and the collections, have these after it.
function topLevelChanges(env, before) {
  const set = [];
  for (const key of Reflect.ownKeys(env)) {
    const now = Object.getOwnPropertyDescriptor(env, key);
    const was = before.get(key);
    if (was !== undefined && now.get === was.get && Object.is(now.value, was.value)) continue;
    if (typeof key === "symbol") throw refuse("writes a symbol key to the page's data, which Brrrty can't give the page's layouts");
    if (now.get || now.set) throw refuse(`defines \`${key}\` in the page's data with a getter or a setter, which Brrrty can't give the page's layouts`);
    set.push([key, now.value]);
  }
  const removed = [...before.keys()].filter((key) => !Object.hasOwn(env, key));
  return { set, removed };
}

// `collections` as a template here gets it: the same object, but `reads` says which names were read
// (`names`) or that all were listed (`all`), as Brrrty's own engines note.
function notingReads(collections, reads) {
  const note = (key) => {
    if (typeof key === "string") reads.names.add(key);
  };
  const view = new Proxy(collections, {
    get(t, key) {
      note(key);
      return Reflect.get(t, key);
    },
    has(t, key) {
      note(key);
      return Reflect.has(t, key);
    },
    getOwnPropertyDescriptor(t, key) {
      note(key);
      return Reflect.getOwnPropertyDescriptor(t, key);
    },
    ownKeys(t) {
      reads.all = true;
      return Reflect.ownKeys(t);
    },
  });
  // Handed back to Brrrty, it is the object it stands for.
  targetOf.set(view, unwrapProxy(collections));
  return view;
}

// The refusal behind an error LiquidJS wrapped, or null.
function refusalIn(e) {
  for (let i = 0; e && i < 100; i++, e = e.originalError) if (e.brrrtyRefusal) return e;
  return null;
}

// `run(source, data, file, host, ownKeys)` renders one template. `ownKeys` are the keys of `data`
// that only the page's own front matter gives. `host` is what Brrrty adds to the engine
// besides the config's own functions (`LiquidHost` in Rust): `filters` it runs itself, the
// `bundles`, whether it has the plugin's `{% highlight %}`, and the tags it can't run here.
//
// Gives `{ html, undefined, set, removed, readAll, reads }`: the variables read that nothing defined,
// what of `collections` was read (`notingReads`), what the render changed at the top level of its
// data, as `[key, value]` pairs and names, and `changed`, a key it had changed when it read content,
// also when it put it back, and what it wrote inside its data's objects (`objectWrites`); or
// `{ brrrtyThrew, line, column, file }` when the site's code or template threw: 11ty stops there.
function liquidRunner(lib, tags, functions, directories, major, timezoneOffset) {
  let engine = null;

  // `site`: a function of the config's, whose `catch` counts.
  const addFilter = (name, fn, site) => {
    engine.registerFilter(name, function (...args) {
      const self = typeof this.context?.get === "function" ? withLiquidPage(this, this.context) : this;
      return site ? noteInner(fn, () => fn.apply(self, args)) : fn.apply(self, args);
    });
  };
  const addShortcode = (name, paired, fn) => {
    engine.registerTag(name, {
      parse(token, remaining) {
        this.brrrtyArgs = token.args;
        if (!paired) return;
        this.brrrtyBody = [];
        const stream = engine.parser
          .parseStream(remaining)
          .on("template", (t) => this.brrrtyBody.push(t))
          .on(`tag:end${name}`, () => stream.stop())
          .on("end", () => {
            throw new Error(`tag ${token.raw ?? token.getText()} not closed`);
          });
        stream.start();
      },
      *render(ctx) {
        const args = [];
        const scope = major < 3 ? ctx.getAll() : ctx;
        for (const arg of liquidArguments(this.brrrtyArgs)) args.push(yield engine.evalValue(arg, scope));
        if (paired) args.unshift(yield engine.renderer.renderTemplates(this.brrrtyBody, ctx));
        return yield noteInner(fn, () => fn.apply(withLiquidPage({ ctx }, ctx), args));
      },
    });
  };
  // A filter Brrrty runs. 11ty's own `url`, `slug`, `slugify` and collection item filters have
  // twins here, unless something replaced them.
  const hostFilter = (name, i18n) => {
    const twin = twins.get(name);
    if (twin !== undefined) return twin;
    const modifier = i18n ? undefined : COLLECTION_ITEM_FILTERS[name];
    if (modifier !== undefined) return collectionItemFilter(name, AS_CALLED);
    if (name === "renderTransforms") {
      return function (...args) {
        return askRenderTransforms(this, args, AS_CALLED);
      };
    }
    return function (...args) {
      return askFilter(name, args, callerPage(this, AS_CALLED));
    };
  };
  const addBundles = (names) => {
    const single = customConfig.getShortcodes();
    for (const name of ["getBundle", "getBundleFileUrl"]) if (names.length > 0) addShortcode(name, false, single[name]);
    for (const name of names) {
      addShortcode(name, true, function (code, bucket, ...rest) {
        if (rest.length > 0) throw refuse(`gives \`{% ${name} %}\` a URL, which Brrrty doesn't support yet`);
        askFilter(`bundle:${name}`, [code, bucket, this.page?.url]);
        return "";
      });
    }
  };
  // The syntaxhighlight plugin's tag, which Brrrty runs: the code as written, up to its end tag.
  const addHighlight = () => {
    engine.registerTag("highlight", {
      parse(token, remaining) {
        this.brrrtyArgs = token.args;
        this.brrrtyCode = "";
        while (remaining.length > 0) {
          const next = remaining.shift();
          if (next.name === "endhighlight") return;
          this.brrrtyCode += next.getText();
        }
        throw new Error(`tag ${token.getText()} not closed`);
      },
      render() {
        return askFilter("{% highlight %}", [this.brrrtyArgs, this.brrrtyCode]);
      },
    });
  };
  const prepare = (host) => {
    engine = new lib.Liquid({
      root: [directories.includes, directories.input],
      extname: ".liquid",
      strictFilters: true,
      // 11ty's default from 4.0.0-alpha.5; Rust decides, as for its own Liquid.
      ...(process.env.BRRRTY_LIQUID_JS_TRUTHY ? { jsTruthy: true } : {}),
      ...(timezoneOffset === undefined ? {} : { timezoneOffset }),
    });
    // Also when a tag gets to them through the engine.
    const globals = notingGlobals(new Set());
    Object.defineProperty(engine.options, "globals", {
      get: () => globals,
      set() {
        throw refuse("replaces LiquidJS's `globals`, which 11ty gives every template rendered after it");
      },
      enumerable: true,
    });
    const ours = guardEngine(engine);
    ours(() => addFilters(host));
    // In 11ty's order: the custom tags, then the shortcodes, a later one of a name replacing it.
    for (const { name, fn } of tags) {
      const tag = fn(engine);
      ours(() => engine.registerTag(name, tag));
    }
    ours(() => addOwnTags(host));
  };
  const addFilters = (host) => {
    // The config's filters, then those Brrrty has under a name of their own or in their place.
    const ours = new Set(host.filters);
    for (const f of functions) {
      if (f.kind === "filter" && (f.engine === "all" || f.engine === "liquid") && !lostIn(f, "liquid") && !ours.has(f.name)) addFilter(f.name, f.fn, true);
    }
    for (const name of ours) addFilter(name, hostFilter(name, host.i18n));
  };
  const addOwnTags = (host) => {
    for (const kind of ["shortcode", "pairedShortcode"]) {
      for (const f of functions) {
        if (f.kind === kind && (f.engine === "all" || f.engine === "liquid")) addShortcode(f.name, kind === "pairedShortcode", f.fn);
      }
    }
    addBundles(host.bundles);
    if (host.highlight) addHighlight();
    for (const name of host.refused) {
      engine.registerTag(name, {
        parse() {
          throw refuse(`uses \`{% ${name} %}\` in a template that also uses a tag from \`addLiquidTag\` or a shortcode that reads \`this.ctx\`, itself or through a partial: Brrrty renders that template with the site's own LiquidJS, which doesn't have its \`${name}\` yet`);
        },
        render() {},
      });
    }
  };

  // 11ty compiles a template once and renders it for every page it has, or for every page of a
  // layout, so a tag's `parse` runs once too. The latest are kept, by file and source.
  const kept = new Map();
  const compiled = (source, file) => {
    const key = `${file ?? ""}\0${source}`;
    let t = kept.get(key);
    if (t === undefined) {
      if (kept.size >= 256) kept.delete(kept.keys().next().value);
      t = engine.parse(source, file);
      kept.set(key, t);
    }
    return t;
  };

  const run = async (source, data, file, host, ownKeys) => {
    const missing = new Set();
    const reads = { all: false, names: new Set() };
    // A copy of the top level for the template to write to (`increment` does, and a tag may): see
    // `topLevelChanges`. A key that refuses to be read keeps doing so, and one with nothing in it
    // counts as missing when it is read; writing either makes it a plain one.
    const env = {};
    const accessor = (key, get) =>
      Object.defineProperty(env, key, {
        get,
        set(v) {
          Object.defineProperty(env, key, { value: v, writable: true, enumerable: true, configurable: true });
        },
        enumerable: true,
        configurable: true,
      });
    for (const key of Object.keys(data)) {
      const d = Object.getOwnPropertyDescriptor(data, key);
      if (d && d.get && trapGetters.has(d.get)) {
        accessor(key, d.get);
        continue;
      }
      const value = data[key];
      if (value !== undefined) {
        env[key] = key === "collections" && isObject(value) ? notingReads(value, reads) : value;
        continue;
      }
      accessor(key, () => {
        missing.add(key);
      });
    }
    const before = new Map(Object.entries(Object.getOwnPropertyDescriptors(env)));
    // 11ty stops a render at content that isn't there yet and starts it again later, with the data
    // as the first try left it: so this looks at each such read. Once changed stays changed.
    let changed;
    const state = S();
    const outer = state.noteChanges;
    state.noteChanges = () => (changed ??= firstTopLevelChange(env, before));
    const written = writesTracked ? objectWrites(ownKeys) : null;
    const outerUnfollowed = state.unfollowed;
    state.unfollowed = writesFollowed && !writesTracked;
    const outerWrites = state.objectWrites;
    state.objectWrites = written;
    try {
      if (engine === null) {
        try {
          prepare(host);
        } catch (e) {
          // Not half an engine for the next template.
          engine = null;
          throw e;
        }
      }
      const templates = compiled(source, file === undefined ? undefined : eleventyInputPath(file));
      const html = await engine.render(templates, env, {
        // `jsTruthy` and these `globals` start at the same 11ty version.
        globals: notingGlobals(missing, process.env.BRRRTY_LIQUID_JS_TRUTHY ? eleventyGlobals(env) : {}),
      });
      const top = topLevelChanges(env, before);
      const wrote = written?.end(data, before, top.set.map(([, v]) => v));
      const result = { html, undefined: [...missing], readAll: reads.all, reads: [...reads.names], changed, ...top, ...wrote };
      // Unless the template wrote to the page's data, all of it was made here.
      if (top.set.length === 0 && !(wrote?.inside.length > 0)) ownResults.add(result);
      return result;
    } catch (e) {
      const refused = refusalIn(e);
      if (refused) throw refused;
      const [line, column] = typeof e?.token?.getPosition === "function" ? e.token.getPosition() : [];
      return { brrrtyThrew: String(e?.originalError?.message ?? e?.message ?? e), line, column, file: e?.token?.file };
    } finally {
      state.noteChanges = outer;
      state.objectWrites = outerWrites;
      state.unfollowed = outerUnfollowed;
      written?.close();
    }
  };
  // What a refusal says was running: a template of the site's, not this function.
  described.set(run, "this template, or a tag, filter or shortcode it uses,");
  return run;
}
