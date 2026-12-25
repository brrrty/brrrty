// 11ty's own `TemplateConfig` and `EleventyExtensionMap`, for a config that hands what
// `eleventy.config` and `eleventy.extensionmap` give it to 11ty's own classes: a plugin that calls
// `RenderPlugin.File(path, { templateConfig, extensionMap })` in a shortcode
// (eleventy-plugin-og-image) renders a template with 11ty itself, which takes no stand-in.
//
// The config isn't run again. The calls it made on Brrrty's recorder are made on 11ty's
// `UserConfig`, where 11ty would run them: the config's own when it reads the config file, the
// plugins' after 11ty's own plugins. So 11ty's engines have the config's filters, shortcodes,
// globals and options, and call the same functions the pages do.

// Calls that are Brrrty's to answer, or are given to 11ty another way (the folders, the prefix).
// The handlers of the events run on the recorder: here they would run twice.
const NOT_REPLAYED = new Set([
  "on", "once", "emit", "setEventEmitterMode", "namespace", "addPlugin", "resolvePlugin", "versionCheck",
  "getFilter", "getFilters", "getShortcode", "getShortcodes", "getPairedShortcode", "getPairedShortcodes",
  "getCollections", "getBundleManagers", ...Object.keys(CONFIG_DIRS),
]);

function callRecord() {
  const made = { config: [], plugins: [] };
  let now = made.config;
  // Once 11ty's config is made, a later call goes to it as it is made.
  let live = null;
  const push = (call) => {
    if (live !== null) live(call);
    else now.push(call);
  };
  return {
    made,
    add(method, args, namespace) {
      if (!NOT_REPLAYED.has(method)) push({ method, args, namespace });
    },
    // A plugin Brrrty has its own version of, so it never ran: 11ty's config runs it.
    native(plugin, options, namespace) {
      push({ plugin, options, namespace });
    },
    pluginsBegin() {
      now = made.plugins;
    },
    follow(apply) {
      live = apply;
    },
  };
}

// What is part of the page being built (its bundles, the site's content map) is Brrrty's: 11ty's
// own would answer from an empty one, so a template that uses it refuses.
function notInHere(what) {
  return function () {
    throw refuse(`renders a template with 11ty's own renderer that uses ${what}, which Brrrty can't give it yet`);
  };
}

function replayCall(userConfig, call, markdown) {
  const saved = userConfig.activeNamespace;
  userConfig.activeNamespace = call.namespace;
  try {
    if (call.plugin !== undefined) {
      const result = call.plugin(userConfig, call.options);
      // 11ty's i18n plugin: its filters look pages up in the content map.
      if (call.plugin.name === "eleventyI18nPlugin") {
        const names = { url: "locale_url", links: "locale_links", ...call.options?.filters };
        for (const name of [names.url, names.links, "locale_page"]) userConfig.addFilter(name, notInHere(`the filter \`${name}\``));
      }
      return result;
    }
    const { method, args } = call;
    if (method === "addBundle") return userConfig.addPairedShortcode(String(args[0]), notInHere(`the bundle \`${args[0]}\``));
    if (markdown !== null && args[0] === "md") {
      if (method === "amendLibrary") return;
      if (method === "setLibrary") return userConfig.setLibrary("md", { render: (source, env) => markdown().render(source, env) });
    }
    if (typeof userConfig[method] === "function") return userConfig[method](...args);
  } finally {
    userConfig.activeNamespace = saved;
  }
}

// `{ templateConfig, extensionMap }` of the installed 11ty 3, or `{ why }` there are none.
async function realConfig({ calls, returned, dirs, pathPrefix, logger, markdown, ownNunjucks }) {
  const version = installedEleventy(root);
  if (!/^3\./.test(String(version))) return { why: `Brrrty makes 11ty's own config object only for 11ty 3, and this site has ${version ?? "none it can find"}` };
  // 11ty would add its filters to the environment Brrrty renders the pages with.
  if (ownNunjucks) return { why: 'the config sets its own Nunjucks environment (`setLibrary("njk", ...)`)' };
  try {
    let dir = path.dirname(requireHere.resolve("@11ty/eleventy"));
    while (!fs.existsSync(path.join(dir, "package.json"))) dir = path.dirname(dir);
    const load = async (file) => (await import(pathToFileURL(path.join(dir, "src", file)).href)).default;
    const [TemplateConfig, ProjectDirectories, EleventyExtensionMap, TemplateEngineManager] = await Promise.all(
      ["TemplateConfig.js", "Util/ProjectDirectories.js", "EleventyExtensionMap.js", "Engines/TemplateEngineManager.js"].map(load),
    );
    // `false`: no config file. What reading it would have done is `requireLocalConfigFile` below.
    const templateConfig = new TemplateConfig(null, false);
    const directories = new ProjectDirectories();
    directories.setViaConfigObject(dirs);
    directories.freeze();
    templateConfig.setLogger(logger);
    templateConfig.setDirectories(directories);
    templateConfig.setRunMode(process.env.ELEVENTY_RUN_MODE || "build");
    let type;
    try {
      type = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).type;
    } catch {}
    templateConfig.setProjectUsingEsm(type === "module");
    templateConfig.setPathPrefix(pathPrefix);
    const { userConfig } = templateConfig;
    templateConfig.requireLocalConfigFile = async () => {
      for (const name of ["getBundle", "getBundleFileUrl"]) userConfig.addShortcode(name, notInHere(`the shortcode \`${name}\``));
      userConfig.addFilter("inputPathToUrl", notInHere("the filter `inputPathToUrl`"));
      for (const call of calls.made.config) await replayCall(userConfig, call, markdown);
      userConfig.addPlugin(async () => {
        for (const call of calls.made.plugins) await replayCall(userConfig, call, markdown);
      });
      return { localConfig: { ...returned }, exportedConfig: {} };
    };
    await templateConfig.init();
    calls.follow((call) => replayCall(userConfig, call, markdown));
    // As `Eleventy.init()`: only 11ty's own plugins listen here (see `NOT_REPLAYED`).
    await userConfig.events.emit("eleventy.config", templateConfig);
    const extensionMap = new EleventyExtensionMap(templateConfig);
    extensionMap.setFormats(templateConfig.getConfig().templateFormats);
    extensionMap.engineManager = new TemplateEngineManager(templateConfig);
    await userConfig.events.emit("eleventy.extensionmap", extensionMap);
    await userConfig.events.emit("eleventy.directories", directories.getUserspaceInstance());
    return { templateConfig, extensionMap };
  } catch (e) {
    return { why: `11ty's own config object could not be made from this config (${e?.message ?? e}${e?.originalError ? `: ${e.originalError.message}` : ""})` };
  }
}

// The real object as a handler gets it. `own` are the members Brrrty answers itself, and a member
// 11ty's doesn't have throws, as on a modelled one. Its private fields need the object as `this`.
function realStandIn(real, name, own) {
  const bound = new Map();
  return new Proxy(real, {
    get(t, key) {
      if (Object.hasOwn(own, key)) return own[key];
      const v = Reflect.get(t, key, t);
      if (v === undefined && typeof key !== "symbol" && key !== "then" && key !== "toJSON" && !(key in t)) {
        throw new Error(`${name}: \`${key}\` is not supported by Brrrty yet`);
      }
      if (typeof v !== "function" || key === "constructor") return v;
      if (bound.get(key)?.of !== v) bound.set(key, { of: v, fn: v.bind(t) });
      return bound.get(key).fn;
    },
    set: (t, key, value) => Reflect.set(t, key, value, t),
  });
}

// A modelled object that 11ty's own classes refuse (they look at its class's name) says why there
// is no real one.
function withoutReal(standIn, name, why) {
  return new Proxy(standIn, {
    get(t, key, receiver) {
      if (key === "constructor") throw new Error(`${name}: 11ty's own classes can't use this one: ${why}`);
      return Reflect.get(t, key, receiver);
    },
  });
}
